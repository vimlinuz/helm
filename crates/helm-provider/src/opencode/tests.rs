use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

#[test]
fn fragmented_utf8_and_multiple_frames() {
    let data = ": heartbeat\r\n\r\ndata: {\"text\":\r\ndata: \"λ\"}\r\n\r\ndata: {}\n\n";
    for split in 0..data.len() {
        let mut sse = Sse::default();
        let mut events = sse.feed(&data.as_bytes()[..split]).unwrap();
        events.extend(sse.feed(&data.as_bytes()[split..]).unwrap());
        assert_eq!(events, [json!({"text":"λ"}), json!({})]);
    }
    assert!(identifier("../session").is_err());
    assert!(model("unknown").is_err());
    assert_eq!(
        model("local/team/model").unwrap(),
        json!({"providerID":"local","id":"team/model"})
    );
}

// Close each finite response so request order and the SSE socket are explicit.
async fn request(server: &TcpListener, expected: &str) -> (TcpStream, Value) {
    let (socket, _) = timeout(Duration::from_secs(10), server.accept())
        .await
        .unwrap_or_else(|_| panic!("fixture request {expected} timed out"))
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim(), format!("{expected} HTTP/1.1"));
    let mut auth = false;
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
            length = n.trim().parse().unwrap();
        }
        auth |= line
            .to_ascii_lowercase()
            .starts_with("authorization: basic ");
    }
    assert!(auth);
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    (
        reader.into_inner(),
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&body).unwrap()
        },
    )
}
async fn reply(mut socket: TcpStream, body: &str) {
    socket
        .write_all(
            format!(
                "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn stream_and_deny_auto_approve_or_interrupt() {
    for (resume, auto) in [(false, false), (true, false), (false, true)] {
        timeout(Duration::from_secs(5), exercise(resume, auto))
            .await
            .unwrap();
    }
}

async fn exercise(resume: bool, auto: bool) {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    let dir = tempfile::tempdir().unwrap();
    if resume {
        let path = dir.path().join("fixture.png");
        std::fs::write(&path, b"abc").unwrap();
        p.images.push(path);
    }
    if auto {
        p.permissions = PermissionMode::OpenCodeApproveAll;
    }
    p.effort = resume.then(|| "medium".into());
    p.session = resume.then(|| "s".into());
    p.model = resume.then(|| "fixture/new".into());
    let (tx, mut events) = mpsc::channel(8);
    let (stop, cancel) = oneshot::channel();
    let task = tokio::spawn(async move { api.chat(p, &tx, cancel).await });
    if !resume {
        for body in [
            r#"{"data":null}"#,
            r#"{"data":{"id":"test","providerID":"fixture","enabled":true}}"#,
        ] {
            let (socket, _) = request(&server, "GET /api/model/default").await;
            reply(socket, body).await;
        }
    } else {
        let (socket, _) = request(&server, "GET /api/model").await;
        reply(
            socket,
            r#"{"data":[{"id":"new","providerID":"fixture","enabled":true,"variants":[{"id":"medium"}]}]}"#,
        )
        .await;
    }
    let (socket, body) = request(
        &server,
        if resume {
            "GET /api/session/s"
        } else {
            "POST /api/session"
        },
    )
    .await;
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/"}}}"#,
    )
    .await;
    if resume {
        let (socket, request_body) = request(&server, "POST /api/session/s/model").await;
        assert_eq!(
            request_body["model"],
            json!({"providerID":"fixture","id":"new","variant":"medium"})
        );
        reply(socket, "{}").await;
    } else {
        assert_eq!(body["model"], json!({"providerID":"fixture","id":"test"}));
    }
    let Some(Event::Connected(id, ack)) = events.recv().await else {
        panic!()
    };
    assert_eq!(id, "s");
    ack.send(true).unwrap();
    let (mut stream, _) = request(&server, "GET /api/event").await;
    stream
        .write_all(
            b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
        )
        .await
        .unwrap();
    let (socket, body) = request(&server, "POST /api/session/s/prompt").await;
    assert_eq!(body["text"], "test");
    if resume {
        assert_eq!(body["files"][0]["uri"], "data:image/png;base64,YWJj");
    } else {
        assert!(body.get("files").is_none());
    }
    reply(socket, "{}").await;
    for event in [
        json!({"type":"session.execution.succeeded","data":{"sessionID":"other"}}),
        json!({"type":"session.text.delta","data":{"sessionID":"s","assistantMessageID":"m","ordinal":0,"delta":"hello"}}),
        json!({"type":"session.text.ended","data":{"sessionID":"s","assistantMessageID":"m","ordinal":0,"text":"hello"}}),
        json!({"type":"session.tool.input.started","data":{"sessionID":"s","id":"tool","name":"bash"}}),
        json!({"type":"session.tool.called","created":1000,"data":{"sessionID":"s","id":"tool","input":{"command":"cargo test -p helm-db"}}}),
        json!({"type":"session.tool.failed","created":2314,"data":{"sessionID":"s","id":"tool","error":{"message":"denied"}}}),
        json!({"type":"session.usage.updated","data":{"sessionID":"s","cost":0.025,"tokens":{"input":12,"output":7}}}),
        json!({"type":"permission.asked","data":{"sessionID":"s","action":"read","resources":["file"],"id":"perm"}}),
    ] {
        stream
            .write_all(format!("data: {event}\n\n").as_bytes())
            .await
            .unwrap();
    }
    assert!(matches!(events.recv().await,Some(Event::Text(text)) if text=="hello"));
    assert!(
        matches!(events.recv().await,Some(Event::Tool {summary,failed:true,output,duration_ms:Some(1314),..}) if summary=="cargo test -p helm-db" && output=="denied")
    );
    assert!(
        matches!(events.recv().await,Some(Event::Usage(u)) if u.input==12 && u.output==7 && u.cost_usd==Some(0.025))
    );
    if !auto {
        let Some(Event::Approval(_, decision)) = events.recv().await else {
            panic!()
        };
        if resume {
            stop.send(()).unwrap();
            let (socket, _) = request(&server, "POST /api/session/s/interrupt").await;
            reply(socket, "{}").await;
            assert!(task.await.unwrap().unwrap_err().contains("stopped"));
            return;
        }
        decision.send(false).unwrap();
    }
    {
        let (socket, body) = request(&server, "POST /api/session/s/permission/perm/reply").await;
        assert_eq!(body["decision"], if auto { "once" } else { "reject" });
        reply(socket, "{}").await;
        stream.write_all(b"data: {\"type\":\"session.execution.succeeded\",\"data\":{\"sessionID\":\"s\"}}\n\n").await.unwrap();
        task.await.unwrap().unwrap();
    }
}

#[test]
fn rejected_model_names_the_choice_without_exposing_the_response() {
    let selected = model("fixture/chat").unwrap();
    let error = json!({
        "message":"Request failed",
        "response":{"body":r#"{"error":{"code":"model_not_supported","detail":"private"}}"#}
    });
    let message = execution_error(&error, &selected);
    assert!(message.contains("fixture/chat"));
    assert!(!message.contains("private"));
    assert_eq!(
        execution_error(&json!({"message":"Connection lost"}), &selected),
        "Connection lost"
    );
}

#[test]
fn catalog_preserves_variants_and_requires_explicit_zero_rates() {
    let mut data = json!({"providerID":"fixture","id":"test","name":"Fixture","enabled":false,
 "variants":[{"id":"high"}],"limit":{"context":128000},"capabilities":{"tools":true,"input":["image"]}});
    let m = catalog_model(&data).unwrap();
    assert!(m.disabled && !m.free);
    assert_eq!(m.context, Some(128000));
    assert_eq!(m.efforts, ["high"]);
    assert_eq!(m.id, "fixture/test");
    assert!(m.details.contains("Vision"));
    let zero = json!({"input":0,"output":0,"cache":{"read":0,"write":0}});
    data["cost"] = json!([zero]);
    assert!(catalog_model(&data).unwrap().free);
    data["cost"] = json!([zero,{"input":1,"output":2}]);
    assert!(!catalog_model(&data).unwrap().free);
}

#[test]
fn sse_rejects_invalid_and_oversized_events() {
    let mut sse = Sse::default();
    assert!(sse.feed(b"data: {not json}\n\n").is_err());
    let big = "a".repeat(MAX_EVENT_BYTES + 8);
    let mut sse = Sse::default();
    assert!(sse.feed(big.as_bytes()).is_err());
    let mut sse = Sse::default();
    assert!(sse.feed(b"data: {\"type\":\"x\"}\n").unwrap().is_empty());
}

#[tokio::test]
async fn child_is_killed_and_reaped_on_cleanup() {
    let mut child = Command::new("sh")
        .args(["-c", "exec sleep 60"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    stop_child(&mut child).await;
    assert!(child.try_wait().unwrap().is_some());
}

#[test]
fn parse_listen_port_accepts_loopback_only_line() {
    assert_eq!(
        parse_listen_port("server listening on http://127.0.0.1:43123"),
        Some(43123)
    );
    assert_eq!(
        parse_listen_port("server listening on http://0.0.0.0:43123"),
        None
    );
    assert_eq!(
        parse_listen_port("server listening on http://127.0.0.1:0"),
        None
    );
}

#[tokio::test]
async fn resolve_model_reports_disabled_and_missing() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let task = tokio::spawn(async move {
        let err = api
            .resolve_model(Some("fixture/test"), None)
            .await
            .unwrap_err();
        assert!(err.contains("disabled"));
    });
    let (socket, _) = request(&server, "GET /api/model").await;
    reply(
        socket,
        r#"{"data":[{"id":"test","providerID":"fixture","enabled":false}]}"#,
    )
    .await;
    task.await.unwrap();

    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let task = tokio::spawn(async move {
        let err = api.resolve_model(None, None).await.unwrap_err();
        assert!(err.contains("default model") || err.contains("No matching"));
    });
    let (socket, _) = request(&server, "GET /api/model/default").await;
    reply(socket, r#"{"data":{}}"#).await;
    task.await.unwrap();
}

#[tokio::test]
async fn session_resume_rejects_wrong_directory() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    p.effort = None;
    p.session = Some("s".into());
    p.directory = "/expected".into();
    let task = tokio::spawn(async move {
        let err = api
            .session(&p, &json!({"providerID":"fixture","id":"test"}))
            .await
            .unwrap_err();
        assert!(err.contains("different directory"));
    });
    let (socket, _) = request(&server, "GET /api/session/s").await;
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/other"}}}"#,
    )
    .await;
    task.await.unwrap();
}

async fn raw_reply(socket: &mut TcpStream, headers: &str) {
    socket.write_all(headers.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn stream_ignores_other_session_and_duplicate_events() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    p.effort = None;
    let (tx, mut events) = mpsc::channel(8);
    let (_stop, cancel) = oneshot::channel();
    let task = tokio::spawn(async move { api.chat(p, &tx, cancel).await });

    let (socket, _) = request(&server, "GET /api/model/default").await;
    reply(
        socket,
        r#"{"data":{"id":"test","providerID":"fixture","enabled":true}}"#,
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session").await;
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/"}}}"#,
    )
    .await;
    let Some(Event::Connected(_, ack)) = events.recv().await else {
        panic!()
    };
    ack.send(true).unwrap();
    let (mut stream, _) = request(&server, "GET /api/event").await;
    raw_reply(
        &mut stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session/s/prompt").await;
    reply(socket, "{}").await;
    let events_payload = [
        json!({"type":"session.text.delta","data":{"sessionID":"other","assistantMessageID":"m","ordinal":0,"delta":"nope"}}),
        json!({"type":"session.text.delta","data":{"sessionID":"s","assistantMessageID":"m","ordinal":0,"delta":"hi"}}),
        json!({"type":"session.text.delta","data":{"sessionID":"s","assistantMessageID":"m","ordinal":0,"delta":"hi"}}),
        json!({"type":"session.text.ended","data":{"sessionID":"s","assistantMessageID":"m","ordinal":0,"text":"hi"}}),
        json!({"type":"session.execution.succeeded","data":{"sessionID":"s"}}),
    ];
    for event in events_payload {
        stream
            .write_all(format!("data: {event}\n\n").as_bytes())
            .await
            .unwrap();
    }
    assert!(matches!(events.recv().await, Some(Event::Text(t)) if t == "hi"));
    task.await.unwrap().unwrap();
    assert!(events.recv().await.is_none());
}

#[tokio::test]
async fn stream_rejects_bad_content_type_and_disconnect() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    p.effort = None;
    let (tx, mut events) = mpsc::channel(8);
    let (_stop, cancel) = oneshot::channel();
    let task = tokio::spawn(async move { api.chat(p, &tx, cancel).await });
    let (socket, _) = request(&server, "GET /api/model/default").await;
    reply(
        socket,
        r#"{"data":{"id":"test","providerID":"fixture","enabled":true}}"#,
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session").await;
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/"}}}"#,
    )
    .await;
    let Some(Event::Connected(_, ack)) = events.recv().await else {
        panic!()
    };
    ack.send(true).unwrap();
    let (mut socket, _) = request(&server, "GET /api/event").await;
    raw_reply(&mut socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{}" ).await;
    let err = task.await.unwrap().unwrap_err();
    assert!(err.contains("event stream"));

    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    p.effort = None;
    let (tx, mut events) = mpsc::channel(8);
    let (_stop, cancel) = oneshot::channel();
    let task = tokio::spawn(async move { api.chat(p, &tx, cancel).await });
    let (socket, _) = request(&server, "GET /api/model/default").await;
    reply(
        socket,
        r#"{"data":{"id":"test","providerID":"fixture","enabled":true}}"#,
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session").await;
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/"}}}"#,
    )
    .await;
    let Some(Event::Connected(_, ack)) = events.recv().await else {
        panic!()
    };
    ack.send(true).unwrap();
    let (mut stream, _) = request(&server, "GET /api/event").await;
    raw_reply(
        &mut stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session/s/prompt").await;
    reply(socket, "{}").await;
    stream
        .write_all(b"data: {\"type\":\"session.execution.succeeded\"")
        .await
        .unwrap();
    drop(stream);
    let (interrupt, _) = request(&server, "POST /api/session/s/interrupt").await;
    reply(interrupt, "{}").await;
    let err = task.await.unwrap().unwrap_err();
    assert!(err.contains("incomplete event"));
}

#[tokio::test]
async fn stop_during_prompt_request_interrupts_after_active() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    p.effort = None;
    let (tx, mut events) = mpsc::channel(8);
    let (stop, cancel) = oneshot::channel();
    let task = tokio::spawn(async move { api.chat(p, &tx, cancel).await });
    let (socket, _) = request(&server, "GET /api/model/default").await;
    reply(
        socket,
        r#"{"data":{"id":"test","providerID":"fixture","enabled":true}}"#,
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session").await;
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/"}}}"#,
    )
    .await;
    let Some(Event::Connected(_, ack)) = events.recv().await else {
        panic!()
    };
    ack.send(true).unwrap();
    let (mut stream, _) = request(&server, "GET /api/event").await;
    raw_reply(
        &mut stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session/s/prompt").await;
    stop.send(()).unwrap();
    // Prompt request is in flight when stop arrives; adapter must still interrupt.
    let (interrupt_socket, _) = request(&server, "POST /api/session/s/interrupt").await;
    reply(interrupt_socket, "{}").await;
    reply(socket, "{}").await;
    let err = task.await.unwrap().unwrap_err();
    assert!(err.contains("stopped"));
}

#[tokio::test]
async fn authentication_failures_are_sanitized() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture-secret".into(),
    };
    let task = tokio::spawn(async move {
        let error = api
            .request(api.client.get(format!("{}/model", api.base)))
            .await
            .unwrap_err();
        assert!(error.contains("authentication"));
        assert!(!error.contains("private-response"));
    });
    let (mut socket, _) = request(&server, "GET /api/model").await;
    raw_reply(
        &mut socket,
        "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\nContent-Length: 16\r\n\r\nprivate-response",
    )
    .await;
    task.await.unwrap();
}

#[tokio::test]
async fn form_created_is_reported_as_unsupported() {
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let api = Api {
        client: Client::builder().no_proxy().build().unwrap(),
        base: format!("http://{}/api", server.local_addr().unwrap()),
        password: "fixture".into(),
    };
    let mut p = crate::tests::prompt();
    p.provider = ProviderKind::OpenCode;
    p.effort = None;
    let (tx, mut events) = mpsc::channel(8);
    let (_stop, cancel) = oneshot::channel();
    let task = tokio::spawn(async move { api.chat(p, &tx, cancel).await });
    let (socket, _) = request(&server, "GET /api/model/default").await;
    reply(
        socket,
        r#"{"data":{"id":"test","providerID":"fixture","enabled":true}}"#,
    )
    .await;
    let session_request = timeout(Duration::from_secs(3), server.accept()).await;
    let Ok(Ok((socket, _))) = session_request else {
        panic!(
            "chat ended before session creation: {:?}",
            task.await.unwrap()
        );
    };
    let mut reader = BufReader::new(socket);
    let mut line = String::new();
    reader.read_line(&mut line).await.unwrap();
    assert_eq!(line.trim(), "POST /api/session HTTP/1.1");
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length: ") {
            length = n.trim().parse().unwrap();
        }
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).await.unwrap();
    let socket = reader.into_inner();
    reply(
        socket,
        r#"{"data":{"id":"s","location":{"directory":"/"}}}"#,
    )
    .await;
    let Some(Event::Connected(_, ack)) = events.recv().await else {
        panic!()
    };
    ack.send(true).unwrap();
    let (mut stream, _) = request(&server, "GET /api/event").await;
    raw_reply(
        &mut stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
    )
    .await;
    let (socket, _) = request(&server, "POST /api/session/s/prompt").await;
    reply(socket, "{}").await;
    let event = json!({"type":"form.created","data":{"sessionID":"s","id":"f"}});
    stream
        .write_all(format!("data: {event}\n\n").as_bytes())
        .await
        .unwrap();
    let (interrupt, _) = request(&server, "POST /api/session/s/interrupt").await;
    reply(interrupt, "{}").await;
    let err = task.await.unwrap().unwrap_err();
    assert!(err.contains("interactive form"));
}
