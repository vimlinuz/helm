use super::*;
use std::time::{Duration, Instant};

pub(in crate::workspace) struct TurnProgress {
    start: Instant,
    label: &'static str,
    tick: Option<Task<()>>,
}

impl TurnProgress {
    pub(in crate::workspace) fn new() -> Self {
        Self {
            start: Instant::now(),
            label: "Connecting",
            tick: None,
        }
    }

    pub(in crate::workspace) fn set_label(&mut self, label: &'static str, cx: &mut Context<Self>) {
        if self.label != label {
            self.label = label;
            cx.notify();
        }
    }
}

fn elapsed(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{}m {:02}s", seconds / 60, seconds % 60),
        _ => format!(
            "{}h {:02}m {:02}s",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        ),
    }
}

impl Render for TurnProgress {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let waiting = self.label == "Waiting for approval";
        let animate = !cx.reduce_motion() && !waiting && self.label != "Stopping";
        // Only a visible indicator schedules another tick. Never refresh the chat to animate it.
        if self.tick.is_none() {
            let interval = Duration::from_millis(if animate { 33 } else { 1000 });
            self.tick = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(interval).await;
                let _ = this.update(cx, |this, cx| {
                    this.tick = None;
                    cx.notify();
                });
            }));
        }
        let time = self.start.elapsed();
        let c = &cx.theme().colors;
        let color = if waiting { c.warning } else { c.primary };
        let dots = h_flex().gap(px(4.)).children((0..3).map(|i| {
            let phase = (time.as_secs_f32() / 1.25 - i as f32 * 0.16) * std::f32::consts::TAU;
            let opacity = if animate {
                0.62 + 0.38 * phase.cos()
            } else {
                0.8
            };
            div().size(px(5.)).rounded_full().bg(color.opacity(opacity))
        }));
        h_flex()
            .mt(px(12.))
            .h(px(24.))
            .gap(px(10.))
            .text_size(theme::scaled(13.))
            .text_color(c.muted_foreground)
            .child(dots)
            .child(self.label)
            .child(elapsed(time.as_secs()))
    }
}

#[cfg(test)]
mod tests {
    use super::elapsed;
    #[test]
    fn formats_turn_time() {
        assert_eq!(elapsed(0), "0s");
        assert_eq!(elapsed(61), "1m 01s");
        assert_eq!(elapsed(3602), "1h 00m 02s");
    }
}
