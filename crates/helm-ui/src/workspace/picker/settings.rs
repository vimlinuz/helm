use super::*;
use gpui_kit::component::menu::{DropdownMenu, PopupMenuItem};
impl Workspace {
    pub(in crate::workspace) fn provider_settings(&self, cx: &Context<Self>) -> impl IntoElement {
        let c = &cx.theme().colors;
        let mut body = v_flex()
            .max_w(px(860.))
            .w_full()
            .gap(px(14.))
            .child(
                h_flex()
                    .justify_between()
                    .child(
                        div()
                            .text_size(theme::scaled(19.))
                            .font_weight(FontWeight::MEDIUM)
                            .child("Providers & models"),
                    )
                    .child(
                        Button::new("settings-back")
                            .compact()
                            .label("Back to workspace")
                            .on_click(cx.listener(|s, _, w, cx| s.cancel(w, cx))),
                    ),
            )
            .child(theme::section_label(
                "Defaults apply to new threads. Existing conversations keep their model.",
                cx,
            ));
        for (i, health) in self.health.iter().enumerate() {
            let h = health.as_ref();
            let status = h.map_or("Discovering models…", |h| h.status);
            let version = h.and_then(|h| h.version.as_deref()).unwrap_or_default();
            let models = h
                .into_iter()
                .flat_map(|h| &h.models)
                .filter(|m| !m.disabled);
            let count = models.clone().count();
            let groups: std::collections::BTreeSet<_> = models
                .filter_map(|m| m.id.split_once('/').map(|v| v.0))
                .collect();
            body = body.child(
                v_flex()
                    .gap(theme::SECTION_GAP)
                    .rounded(theme::SURFACE_RADIUS)
                    .border_1()
                    .border_color(c.border)
                    .p(px(14.))
                    .bg(c.muted)
                    .shadow_sm()
                    .child(
                        h_flex()
                            .gap(theme::CONTROL_GAP)
                            .flex_wrap()
                            .child(
                                Icon::new(if i == 0 {
                                    IconName::Bot
                                } else {
                                    IconName::SquareTerminal
                                })
                                .size(px(16.)),
                            )
                            .child(div().font_weight(FontWeight::MEDIUM).child(TABS[i + 2]))
                            .child(theme::badge(
                                status,
                                if h.is_some_and(|h| h.ready) {
                                    c.success
                                } else {
                                    c.warning
                                },
                                if h.is_some_and(|h| h.ready) {
                                    c.success
                                } else {
                                    c.warning
                                },
                            ))
                            .child(div().flex_1())
                            .child(
                                Button::new(("recheck", i))
                                    .compact()
                                    .label("Refresh providers")
                                    .icon(IconName::RefreshCw)
                                    .on_click(cx.listener(|s, _, _, cx| s.refresh_health(cx))),
                            ),
                    )
                    .child(theme::section_label(
                        format!("CLI {version} · {count} available"),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .justify_between()
                            .flex_wrap()
                            .gap(theme::CONTROL_GAP)
                            .child("Default model")
                            .child(div().w(px(265.)).child(self.default_picker(i == 1, cx))),
                    )
                    .when(i == 0, |d| d.child(self.effort_settings(cx)))
                    .when(i == 1 && !groups.is_empty(), |d| {
                        d.child(theme::section_label(
                            groups.into_iter().collect::<Vec<_>>().join("  ·  "),
                            cx,
                        ))
                    }),
            );
        }
        v_flex()
            .id("model-settings-page")
            .flex_1()
            .h_full()
            .min_w_0()
            .items_center()
            .overflow_y_scroll()
            .p(px(20.))
            .child(body.child(self.model_settings(cx)))
    }
    fn effort_settings(&self, cx: &Context<Self>) -> Div {
        let prefs = &self.nav.prefs;
        let levels = self.health[0]
            .iter()
            .flat_map(|h| &h.models)
            .find(|m| {
                if prefs.codex_model.is_empty() {
                    m.default
                } else {
                    m.id == prefs.codex_model
                }
            })
            .map(|m| m.efforts.clone())
            .unwrap_or_default();
        let owner = cx.weak_entity();
        h_flex()
            .justify_between()
            .flex_wrap()
            .when(!levels.is_empty(), |d| {
                d.child("Default reasoning effort").child(
                    Button::new("default-effort")
                        .w(px(265.))
                        .compact()
                        .label(prefs.codex_effort.clone().unwrap_or_else(|| "Auto".into()))
                        .dropdown_menu(move |mut menu, _, _| {
                            for level in
                                std::iter::once(None).chain(levels.iter().cloned().map(Some))
                            {
                                let owner = owner.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(level.clone().unwrap_or("Auto".into()))
                                        .on_click(move |_, _, cx| {
                                            let _ = owner.update(cx, |s, cx| {
                                                s.nav.prefs.codex_effort = level.clone();
                                                s.save_session();
                                                cx.notify();
                                            });
                                        }),
                                );
                            }
                            menu
                        }),
                )
            })
    }
    fn model_settings(&self, cx: &Context<Self>) -> Div {
        let prefs = &self.nav.prefs;
        let c = &cx.theme().colors;
        let mut d = v_flex()
            .bg(c.muted)
            .rounded(theme::SURFACE_RADIUS)
            .border_1()
            .border_color(c.border)
            .p(px(14.))
            .gap(theme::CONTROL_GAP)
            .shadow_sm()
            .child(theme::section_label("Additional preferences", cx));
        for (i, (name, on)) in [
            ("Default to OpenCode", prefs.prefer_opencode),
            ("Remember last model", prefs.remember),
            ("Free badges", !prefs.hide_free),
            ("Context windows", !prefs.hide_context),
            ("Unavailable models", prefs.show_disabled),
        ]
        .into_iter()
        .enumerate()
        {
            d = d.child(
                Button::new(("model-pref", i))
                    .compact()
                    .ghost()
                    .child(
                        h_flex().w_full().justify_between().child(name).child(
                            div()
                                .w(px(30.))
                                .rounded_full()
                                .p(px(3.))
                                .bg(if on { c.primary } else { c.border })
                                .child(
                                    div()
                                        .size(px(12.))
                                        .rounded_full()
                                        .bg(if on {
                                            c.primary_foreground
                                        } else {
                                            c.foreground
                                        })
                                        .when(on, |d| d.ml(px(12.))),
                                ),
                        ),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let p = &mut s.nav.prefs;
                        let flag = match i {
                            0 => &mut p.prefer_opencode,
                            1 => &mut p.remember,
                            2 => &mut p.hide_free,
                            3 => &mut p.hide_context,
                            _ => &mut p.show_disabled,
                        };
                        *flag = !*flag;
                        s.save_session();
                        cx.notify();
                    })),
            );
        }
        d.child(self.clear_history(cx))
    }
}
