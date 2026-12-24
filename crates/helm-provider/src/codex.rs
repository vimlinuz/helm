//! Codex App Server v2, newline-delimited JSON-RPC on a private stdio pipe.
use super::*;
use serde_json::{Value, json};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, Lines},
    process::Command,
    time::timeout,
};

pub(super) async fn run(prompt: Prompt, tx: &Events, cancel: oneshot::Receiver<()>) -> Result<()> {
    let (mut child, mut rpc) = launch(&prompt.directory)?;
    let result = rpc.chat(prompt, tx, cancel).await;
    drop(rpc);
    if timeout(Duration::from_secs(2), child.wait()).await.is_err() {
        let _ = child.kill().await;
    }
    result
}

type Server = Rpc<tokio::process::ChildStdout, tokio::process::ChildStdin>;
fn launch(dir: &std::path::Path) -> Result<(tokio::process::Child, Server)> {
    let mut child = Command::new("codex")
        .args(["app-server", "--listen", "stdio://"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Cannot launch codex: {e}"))?;
    let rpc = Rpc {
        input: child.stdin.take().ok_or("No Codex stdin")?,
        output: BufReader::new(child.stdout.take().ok_or("No Codex stdout")?).lines(),
    };
    Ok((child, rpc))
}

pub(super) async fn probe() -> Result<bool> {
    let (_child, mut rpc) = launch(std::path::Path::new("/"))?;
    rpc.initialize().await?;
    let response = rpc
        .call(2, "account/read", json!({"refreshToken":false}))
        .await?;
    Ok(response["account"].is_object() || response["requiresOpenaiAuth"] == false)
}

pub(super) async fn models() -> Result<Vec<helm_core::provider::Model>> {
    let (_child, mut rpc) = launch(std::path::Path::new("/"))?;
    rpc.initialize().await?;
    let mut cursor = Value::Null;
    let mut models = Vec::new();
    for id in 2..=21 {
        let page = rpc
            .call(id, "model/list", json!({"cursor":cursor,"limit":100}))
            .await?;
        for item in page["data"].as_array().ok_or("Invalid model response")? {
            if item["hidden"] == true {
                continue;
            }
            models.push(helm_core::provider::Model {
                id: field(item, "model")?.into(),
                vision: item["inputModalities"]
                    .as_array()
                    .map(|xs| xs.iter().any(|v| v == "image")),
                name: item["displayName"].as_str().unwrap_or_default().into(),
                details: item["description"].as_str().unwrap_or_default().into(),
                default: item["isDefault"] == true,
                efforts: item["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v["reasoningEffort"].as_str().map(String::from))
                    .collect(),
                ..Default::default()
            });
        }
        cursor = page["nextCursor"].clone();
        if cursor.is_null() {
            break;
        }
    }
    Ok(models)
}
struct Rpc<R, W> {
    input: W,
    output: Lines<BufReader<R>>,
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Rpc<R, W> {
    async fn send(&mut self, value: Value) -> Result<()> {
        let mut data = value.to_string();
        data.push('\n');
        self.input
            .write_all(data.as_bytes())
            .await
            .map_err(|e| format!("Codex write failed: {e}"))
    }
    async fn read(&mut self) -> Result<Value> {
        let line = self
            .output
            .next_line()
            .await
            .map_err(|e| e.to_string())?
            .ok_or("Codex disconnected before completion")?;
        serde_json::from_str(&line).map_err(|e| format!("Invalid Codex response: {e}"))
    }
    async fn call(&mut self, id: u32, method: &str, params: Value) -> Result<Value> {
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let msg = self.read().await?;
            if msg.get("method").is_some() {
                if msg.get("id").is_some() {
                    self.unsupported(&msg).await?;
                }
            } else if msg["id"] == id {
                if let Some(error) = msg["error"]["message"].as_str() {
                    return Err(format!("Codex {method}: {error}"));
                }
                return Ok(msg["result"].clone());
            }
        }
    }
    async fn unsupported(&mut self, msg: &Value) -> Result<()> {
        self.send(
            json!({"id":msg["id"],"error":{"code":-32601,"message":"Unsupported Helm request"}}),
        )
        .await
    }
    async fn initialize(&mut self) -> Result<()> {
        self.call(
            1,
            "initialize",
            json!({"clientInfo":{"name":"helm","version":env!("CARGO_PKG_VERSION")}}),
        )
        .await?;
        self.send(json!({"method":"initialized"})).await?;
        Ok(())
    }
    async fn start(&mut self, p: &Prompt, tx: &Events) -> Result<(String, String)> {
        self.initialize().await?;
        let mut args = json!({"cwd":p.directory,"sandbox":if p.read_only{"read-only"}else{"workspace-write"},"approvalPolicy":"on-request"});
        let method = if let Some(session) = &p.session {
            args["threadId"] = json!(session);
            "thread/resume"
        } else {
            "thread/start"
        };
        let response = self.call(2, method, args).await?;
        let id = field(&response["thread"], "id")?.to_owned();
        connected(tx, id.clone()).await?;
        let mut input = vec![json!({"type":"text","text":p.text})];
        input.extend(
            p.images
                .iter()
                .map(|path| json!({"type":"localImage","path":path})),
        );
        let response = self
            .call(
                3,
                "turn/start",
                json!({"threadId":id,"input":input,"model":p.model,"effort":p.effort}),
            )
            .await?;
        Ok((id, field(&response["turn"], "id")?.to_owned()))
    }
    async fn chat(
        &mut self,
        p: Prompt,
        tx: &Events,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<()> {
        let (thread, turn) = tokio::select! {
            biased;
            _=&mut cancel=>return Err("Stopped during Codex startup.".into()),
            start=timeout(Duration::from_secs(45),self.start(&p,tx))=>start.map_err(|_|"Codex startup timed out")??,
        };
        tokio::select! {
            biased;
            _=cancel=>{
                let request=self.call(4,"turn/interrupt",json!({"threadId":thread,"turnId":turn}));
                match timeout(Duration::from_secs(3),request).await {
                    Ok(Ok(_))=>Err("Codex turn stopped.".into()),
                    _=>Err("Codex did not confirm interruption. Check the project.".into())
                }
            }
            result=self.stream(tx,&thread,&turn)=>result,
        }
    }
    async fn stream(&mut self, tx: &Events, thread: &str, turn: &str) -> Result<()> {
        let mut streamed = std::collections::HashSet::new();
        loop {
            let msg = self.read().await?;
            let p = &msg["params"];
            let method = msg["method"].as_str().unwrap_or_default();
            if p["threadId"] != thread || (p["turnId"] != turn && p["turn"]["id"] != turn) {
                if msg.get("id").is_some() {
                    self.unsupported(&msg).await?;
                }
                continue;
            }
            match method {
                "thread/tokenUsage/updated" => {
                    let usage = &p["tokenUsage"];
                    let total = &usage["total"];
                    if let (Some(input), Some(output)) = (
                        total["inputTokens"].as_u64(),
                        total["outputTokens"].as_u64(),
                    ) {
                        emit(
                            tx,
                            Event::Usage(helm_core::provider::Usage {
                                input,
                                output,
                                cache_read: total["cachedInputTokens"].as_u64().unwrap_or_default(),
                                cache_write: total["cacheWriteInputTokens"]
                                    .as_u64()
                                    .unwrap_or_default(),
                                context: usage["last"]["totalTokens"]
                                    .as_u64()
                                    .zip(usage["modelContextWindow"].as_u64())
                                    .filter(|(_, limit)| *limit > 0),
                                cost_usd: None,
                            }),
                        )
                        .await?;
                    }
                }
                "item/agentMessage/delta" => {
                    streamed.insert(field(p, "itemId")?.to_owned());
                    emit(tx, Event::Text(field(p, "delta")?.into())).await?;
                }
                "item/completed" => {
                    let item = &p["item"];
                    let failed = matches!(
                        item["status"].as_str(),
                        Some("failed" | "declined" | "cancelled")
                    );
                    match item["type"].as_str() {
                        Some("agentMessage") if !streamed.remove(field(item, "id")?) => {
                            emit(tx, Event::Text(field(item, "text")?.into())).await?;
                        }
                        Some("reasoning") => {
                            let summary = item["summary"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter_map(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join("\n\n");
                            if !summary.is_empty() {
                                emit(tx, Event::Summary(summary)).await?;
                            }
                        }
                        Some("commandExecution") => {
                            emit(
                                tx,
                                Event::Tool {
                                    duration_ms: item["durationMs"].as_u64(),
                                    failed,
                                    summary: field(item, "command")?.into(),
                                    output: item["aggregatedOutput"]
                                        .as_str()
                                        .unwrap_or_default()
                                        .into(),
                                    exit: item["exitCode"].as_i64().and_then(|n| n.try_into().ok()),
                                },
                            )
                            .await?
                        }
                        Some("fileChange") => {
                            emit(
                                tx,
                                Event::Tool {
                                    duration_ms: item["durationMs"].as_u64(),
                                    failed,
                                    summary: "File changes".into(),
                                    output: item["changes"].to_string(),
                                    exit: None,
                                },
                            )
                            .await?
                        }
                        Some("mcpToolCall" | "dynamicToolCall") => {
                            emit(
                                tx,
                                Event::Tool {
                                    duration_ms: item["durationMs"].as_u64(),
                                    failed,
                                    summary: field(item, "tool")?.into(),
                                    output: item["status"].to_string(),
                                    exit: None,
                                },
                            )
                            .await?
                        }
                        _ => {}
                    }
                }
                "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                    let details = serde_json::to_string_pretty(p).map_err(|e| e.to_string())?;
                    let action = p["command"].as_str().unwrap_or_else(|| {
                        if method.contains("fileChange") {
                            "Apply file changes"
                        } else {
                            "Run command"
                        }
                    });
                    let location = p["cwd"]
                        .as_str()
                        .or_else(|| p["grantRoot"].as_str())
                        .unwrap_or_default();
                    let reason = p["reason"].as_str().unwrap_or_default();
                    let decision =
                        if approve(tx, format!("{action}\n{location}\n{reason}\n{details}")).await?
                        {
                            "accept"
                        } else {
                            "decline"
                        };
                    self.send(json!({"id":msg["id"],"result":{"decision":decision}}))
                        .await?;
                }
                "turn/completed" => {
                    return match p["turn"]["status"].as_str() {
                        Some("completed") => Ok(()),
                        Some("interrupted") => Err("Codex turn interrupted.".into()),
                        _ => Err(p["turn"]["error"]["message"]
                            .as_str()
                            .unwrap_or("Codex turn failed")
                            .into()),
                    };
                }
                _ if msg.get("id").is_some() => self.unsupported(&msg).await?,
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn resume_stream_approve_then_interrupt() {
        let (client, server) = tokio::io::duplex(8192);
        let (read, input) = tokio::io::split(client);
        let mut rpc = Rpc {
            input,
            output: BufReader::new(read).lines(),
        };
        let (read, input) = tokio::io::split(server);
        let mut fake = Rpc {
            input,
            output: BufReader::new(read).lines(),
        };
        let (tx, mut events) = mpsc::channel(4);
        let (stop, cancel) = oneshot::channel();
        let mut prompt = crate::tests::prompt();
        prompt.session = Some("s".into());
        prompt.read_only = true;
        prompt.images.push("/fixture.png".into());
        let task = tokio::spawn(async move { rpc.chat(prompt, &tx, cancel).await });
        assert_eq!(fake.read().await.unwrap()["method"], "initialize");
        fake.send(json!({"id":1,"result":{}})).await.unwrap();
        assert_eq!(fake.read().await.unwrap()["method"], "initialized");
        let resume = fake.read().await.unwrap();
        assert_eq!(resume["method"], "thread/resume");
        assert_eq!(resume["params"]["threadId"], "s");
        assert_eq!(resume["params"]["sandbox"], "read-only");
        fake.send(json!({"id":2,"result":{"thread":{"id":"s"}}}))
            .await
            .unwrap();
        let Some(Event::Connected(_, ack)) = events.recv().await else {
            panic!()
        };
        ack.send(true).unwrap();
        let turn = fake.read().await.unwrap();
        assert_eq!(turn["params"]["input"][0]["text"], "test");
        assert_eq!(
            turn["params"]["input"][1],
            json!({"type":"localImage","path":"/fixture.png"})
        );
        fake.send(json!({"id":3,"result":{"turn":{"id":"t"}}}))
            .await
            .unwrap();
        fake.send(json!({"method":"thread/tokenUsage/updated","params":{"threadId":"s","turnId":"t","tokenUsage":{"total":{"inputTokens":50,"outputTokens":4},"last":{"totalTokens":25},"modelContextWindow":100}}})).await.unwrap();
        assert!(
            matches!(events.recv().await,Some(Event::Usage(u)) if u.context==Some((25,100)) && u.cost_usd.is_none())
        );
        fake.send(json!({"method":"item/completed","params":{"threadId":"s","turnId":"t","item":{"type":"reasoning","content":["ignored"],"summary":[" ","First","Second"]}}})).await.unwrap();
        assert!(
            matches!(events.recv().await, Some(Event::Summary(text)) if text=="First\n\nSecond")
        );
        fake.send(json!({"method":"item/completed","params":{"threadId":"s","turnId":"t","item":{"type":"commandExecution","command":"ls","durationMs":246}}})).await.unwrap();
        assert!(matches!(
            events.recv().await,
            Some(Event::Tool {
                duration_ms: Some(246),
                ..
            })
        ));
        for id in ["other", "s"] {
            fake.send(json!({"method":"item/agentMessage/delta","params":{"threadId":id,"turnId":"t","itemId":"i","delta":id}})).await.unwrap();
        }
        assert!(matches!(events.recv().await,Some(Event::Text(t)) if t=="s"));
        fake.send(json!({"method":"item/commandExecution/requestApproval","id":55,"params":{"threadId":"s","turnId":"t","command":"ls"}})).await.unwrap();
        let Some(Event::Approval(_, reply)) = events.recv().await else {
            panic!()
        };
        reply.send(true).unwrap();
        assert_eq!(
            fake.read().await.unwrap(),
            json!({"id":55,"result":{"decision":"accept"}})
        );
        stop.send(()).unwrap();
        assert_eq!(fake.read().await.unwrap()["method"], "turn/interrupt");
        fake.send(json!({"id":4,"result":{}})).await.unwrap();
        assert!(task.await.unwrap().unwrap_err().contains("stopped"));
    }
}
