use super::*;
use gpui_kit::{base::ScrollBounce, component::scroll::ScrollableElement};
use std::time::Instant;

pub(super) fn list_state(count: usize) -> ListState {
    let state = ListState::new(count, ListAlignment::Top, px(400.));
    state.set_follow_mode(FollowMode::Tail);
    state
}

#[derive(Default)]
pub(super) struct Wheel {
    remaining: f32,
    last: Option<Instant>,
    latest: bool,
}

impl Wheel {
    fn push(&mut self, distance: f32) {
        if self.latest || self.remaining.signum() != distance.signum() {
            self.remaining = 0.;
        }
        self.latest = false;
        self.remaining += distance;
    }

    fn step(&mut self, seconds: f32) -> f32 {
        let before = self.remaining;
        self.remaining *= (-seconds * 26.).exp();
        if self.remaining.abs() < 0.5 {
            self.remaining = 0.;
        }
        before - self.remaining
    }
}

impl TranscriptView {
    pub(super) fn reset_scroll(&mut self, count: usize) {
        self.wheel = Wheel::default();
        self.scroller.reset(count);
        self.scroller.set_follow_mode(FollowMode::Tail);
    }

    pub(super) fn jump_to(&mut self, index: usize, expand: bool) {
        self.wheel = Wheel::default();
        if expand {
            self.scroller.remeasure_items(index..index + 1);
        }
        self.scroller.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
    }

    pub(in crate::workspace) fn latest(
        &mut self,
        key: ThreadKey,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) {
        let distance = self.scroller.max_offset_for_scrollbar().y
            + self.scroller.scroll_px_offset_for_scrollbar().y;
        if cx.reduce_motion()
            || distance <= px(0.)
            || distance > self.scroller.viewport_bounds().size.height * 3.
        {
            self.wheel = Wheel::default();
            self.scroller.set_follow_mode(FollowMode::Tail);
            cx.notify();
            return;
        }
        self.wheel.remaining = distance.into();
        self.wheel.latest = true;
        self.schedule(key, w, cx);
    }

    fn schedule(&mut self, key: ThreadKey, w: &mut Window, cx: &Context<Workspace>) {
        if self.wheel.last.is_some() {
            return;
        }
        self.wheel.last = Some(Instant::now());
        cx.on_next_frame(w, move |s, w, cx| s.scroll_frame(key, w, cx));
    }
}

impl Workspace {
    fn scroll_frame(&mut self, key: ThreadKey, w: &mut Window, cx: &mut Context<Self>) {
        let visible = self.nav.selected_thread().is_some_and(|(k, _)| k == key);
        let Some(view) = self.transcripts.get_mut(&key) else {
            return;
        };
        let wheel = &mut view.wheel;
        let Some(last) = wheel.last.take() else {
            return;
        };
        let list = &view.scroller;
        if !visible || list.is_scrollbar_dragging() {
            *wheel = Wheel::default();
            return;
        }
        let now = Instant::now();
        let delta = px(wheel.step(now.duration_since(last).as_secs_f32()));
        let offset = -list.scroll_px_offset_for_scrollbar().y;
        let max = list.max_offset_for_scrollbar().y;
        let next = (offset + delta).clamp(px(0.), max);
        list.scroll_by(next - offset);
        if wheel.remaining == 0. || next == px(0.) || next == max {
            if wheel.latest || next == max {
                list.set_follow_mode(FollowMode::Tail);
            }
            *wheel = Wheel::default();
        } else {
            wheel.last = Some(now);
            cx.on_next_frame(w, move |s, w, cx| s.scroll_frame(key, w, cx));
        }
        cx.notify();
    }
}

pub(super) fn viewport(
    state: ListState,
    key: ThreadKey,
    provider: &'static str,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let owner = cx.entity();
    let rows = list(state.clone(), move |i, window, cx| {
        let view = &owner.read(cx).transcripts[&key];
        let is_tool = matches!(
            view.example
                .as_ref()
                .unwrap_or(&owner.read(cx).nav.thread_at(key).entries)
                .get(i),
            Some(Entry::Tool { .. })
        );
        let reveal = if is_tool {
            gpui_kit::base::transition(
                ElementId::from(("tool-reveal", i)),
                if view.expanded.contains(&i) {
                    1.0_f32
                } else {
                    0.0
                },
                gpui_kit::base::Transition::new(std::time::Duration::from_millis(150)),
                window,
                cx,
            )
        } else {
            0.
        };

        let workspace = owner.clone();
        div()
            .w_full()
            .min_w_0()
            .pl(px(super::timeline::CHAT_INSET))
            .pr(px(24.))
            .on_scroll(move |event, w, cx| {
                workspace.update(cx, |s, cx| {
                    let Some(view) = s.transcripts.get_mut(&key) else {
                        return;
                    };
                    let ScrollDelta::Lines(lines) = event.delta else {
                        view.wheel = Wheel::default();
                        return;
                    };
                    if cx.reduce_motion() || lines.y == 0. || event.modifiers.shift {
                        return;
                    }
                    view.wheel.push(-lines.y * 20.);
                    view.schedule(key, w, cx);
                    cx.stop_propagation();
                });
            })
            .child(transcript_row(&owner, key, provider, i, reveal, cx))
            .into_any_element()
    })
    .size_full()
    .min_h_0();
    let up = !state.is_following_tail()
        && state.max_offset_for_scrollbar().y > px(0.)
        && !state.is_scrolled_to_end().unwrap_or(false);
    div()
        .relative()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, _, _| {
                if let Some(view) = s.transcripts.get_mut(&key) {
                    view.wheel = Wheel::default();
                }
            }),
        )
        .flex_1()
        .min_h_0()
        .overflow_hidden()
        .child(
            div()
                .id("chat-scroll")
                .role(Role::Log)
                .size_full()
                .child(ScrollBounce::new("chat-bounce", &state, rows))
                .vertical_scrollbar(&state),
        )
        .when(up, |d| {
            d.child(
                div()
                    .absolute()
                    .bottom(px(14.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        Button::new("latest")
                            .compact()
                            .icon(IconName::ArrowDown)
                            .label("Latest")
                            .tooltip("Scroll to latest message")
                            .on_click(cx.listener(move |s, _, w, cx| {
                                if let Some(v) = s.transcripts.get_mut(&key) {
                                    v.latest(key, w, cx);
                                }
                            })),
                    ),
            )
        })
}

#[cfg(test)]
mod tests {
    use super::Wheel;
    #[test]
    fn wheel_preserves_distance_and_reverses_immediately() {
        let mut wheel = Wheel::default();
        wheel.push(60.);
        wheel.push(60.);
        let first = wheel.step(0.016);
        assert!(first > 0. && first < 120.);
        assert!((first + wheel.step(1.) - 120.).abs() < 0.01);
        wheel.push(-60.);
        wheel.push(20.);
        assert_eq!(wheel.step(1.), 20.);
    }
}
