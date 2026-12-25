//! Explicit opt-in smoke test. Each invocation can incur provider charges.
use helm_core::{
    ProviderKind,
    provider::{Event, Prompt, Provider},
};
use helm_provider::Agents;
use std::{process::Command, time::Duration};

#[test]
#[ignore = "requires explicit authorization for a live provider request"]
fn live_edit() {
    let provider = match std::env::var("HELM_LIVE_PROVIDER").as_deref() {
        Ok("codex") => ProviderKind::Codex,
        Ok("opencode") => ProviderKind::OpenCode,
        _ => panic!("Set HELM_LIVE_PROVIDER to codex or opencode"),
    };
    let repo = tempfile::tempdir().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(repo.path())
            .status()
            .unwrap()
            .success()
    );
    let agents = Agents::new().unwrap();
    let (saved, receipt) = tokio::sync::oneshot::channel();
    saved.send(true).unwrap();
    let instruction = "Only create helm-smoke.txt in the current folder containing exactly HELM_OK and a newline. Do not run shell commands or use the network. Reply only HELM_OK.";
    let mut turn = agents.start(
        Prompt {
            permissions: Default::default(),
            images: vec![],
            provider,
            directory: repo.path().into(),
            session: None,
            model: std::env::var("HELM_LIVE_MODEL").ok(),
            effort: None,
            text: instruction.into(),
        },
        receipt,
    );
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let result = runtime.block_on(async {
        tokio::time::timeout(Duration::from_secs(100), async {
            let mut text = String::new();
            let mut connected = false;
            while let Some(event) = turn.events.recv().await {
                match event {
                    Event::Connected(_, ack) => {
                        connected = true;
                        ack.send(true).unwrap();
                    }
                    Event::Text(delta) => text.push_str(&delta),
                    Event::Approval(_, answer) => {
                        let _ = answer.send(false);
                    }
                    Event::Finished(result) => {
                        result?;
                        return Ok((connected, text.contains("HELM_OK")));
                    }
                    _ => {}
                }
            }
            Err(String::from("No completion event"))
        })
        .await
    });
    if result.is_err() {
        let _ = turn.stop.send(());
    }
    let (connected, replied) = result
        .expect("Live test timed out")
        .expect("Provider failed");
    assert!(
        connected && replied,
        "Expected connection and streamed confirmation"
    );
    assert!(
        std::fs::read(repo.path().join("helm-smoke.txt")).is_ok_and(|data| data == b"HELM_OK\n"),
        "Expected a file edit in the disposable project"
    );
}
