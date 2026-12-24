use gpui_kit::App;
use helm_core::{ProviderKind, navigation::Activity};
use std::{collections::HashMap, time::Duration};
use zbus::{connection::Builder, zvariant::Value};

fn summary(activity: Activity, background: bool, stopping: bool) -> Option<&'static str> {
    if !background || stopping {
        return None;
    }
    match activity {
        Activity::Waiting => Some("Approval needed"),
        Activity::Completed => Some("Reply ready"),
        Activity::Failed => Some("Turn failed"),
        Activity::Idle | Activity::Running => None,
    }
}

pub(super) fn notify(
    provider: ProviderKind,
    activity: Activity,
    background: bool,
    stopping: bool,
    cx: &App,
) {
    let Some(title) = summary(activity, background, stopping) else {
        return;
    };
    // Keep user content out of desktop history and lock-screen previews.
    let body = match activity {
        Activity::Waiting => format!("{provider:?} · Open Agents in Helm (Ctrl+Shift+A)"),
        _ => format!("{provider:?} · Check your threads in Helm"),
    };
    cx.background_executor()
        .spawn(async move {
            // A notification daemon is optional. Delivery must never affect a turn.
            let _ = send(title, &body).await;
        })
        .detach();
}

async fn send(title: &str, body: &str) -> zbus::Result<()> {
    let bus = Builder::session()?
        .method_timeout(Duration::from_secs(3))
        .build()
        .await?;
    let hints = HashMap::from([("desktop-entry", Value::from("helm"))]);
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        &(
            "Helm",
            0u32,
            "helm",
            title,
            body,
            Vec::<&str>::new(),
            hints,
            -1i32,
        ),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Activity, summary};

    #[test]
    fn only_background_turns_that_need_attention_notify() {
        for activity in [Activity::Waiting, Activity::Completed, Activity::Failed] {
            assert!(summary(activity, true, false).is_some());
            assert_eq!(summary(activity, false, false), None);
            assert_eq!(summary(activity, true, true), None);
        }
        for activity in [Activity::Idle, Activity::Running] {
            assert_eq!(summary(activity, true, false), None);
        }
    }
}
