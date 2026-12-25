//! Codex App Server v2, newline-delimited JSON-RPC on a private stdio pipe.
use super::protocol::{parse_message, read_line_bounded};
use super::*;
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

#[cfg(not(test))]
const STARTUP_TIMEOUT: Duration = Duration::from_secs(45);
#[cfg(test)]
const STARTUP_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(not(test))]
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
#[cfg(test)]
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_millis(300);
const INTERRUPT_TIMEOUT: Duration = Duration::from_secs(3);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
const MAX_TOOL_OUTPUT_BYTES: usize = 64 * 1024;
const MAX_TEXT_DELTA_BYTES: usize = 64 * 1024;
const MAX_TRACKED_ITEMS: usize = 4096;
const MAX_APPROVAL_BYTES: usize = 32 * 1024;

pub(super) async fn run(prompt: Prompt, tx: &Events, cancel: oneshot::Receiver<()>) -> Result<()> {
    let (mut child, mut rpc) = launch(&prompt.directory)?;
    let result = rpc.chat(prompt, tx, cancel).await;
    drop(rpc);
    shutdown_child(&mut child).await;
    result
}

type Server = Rpc<tokio::process::ChildStdout, tokio::process::ChildStdin>;

fn launch(dir: &std::path::Path) -> Result<(tokio::process::Child, Server)> {
    launch_program("codex", dir)
}

fn launch_program(program: &str, dir: &std::path::Path) -> Result<(tokio::process::Child, Server)> {
    // Test fixtures are shell scripts and are interpreted as data rather than exec'd files,
    // avoiding transient ETXTBSY races when parallel tests launch neighboring fixtures.
    let mut command = if std::path::Path::new(program).is_absolute() {
        let mut command = Command::new("/bin/sh");
        command.arg(program);
        command
    } else {
        Command::new(program)
    };
    let mut child = command
        .args(["app-server", "--listen", "stdio://"])
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "Cannot launch codex: command not found on PATH".into(),
            _ => format!("Cannot launch codex: {}", e.kind()),
        })?;
    let rpc = Rpc {
        input: child.stdin.take().ok_or("Codex stdin unavailable")?,
        output: BufReader::new(child.stdout.take().ok_or("Codex stdout unavailable")?),
        next_id: 1,
    };
    Ok((child, rpc))
}

async fn shutdown_child(child: &mut tokio::process::Child) {
    // Drop happens by caller for RPC; this ensures the process does not linger.
    if !matches!(timeout(SHUTDOWN_TIMEOUT, child.wait()).await, Ok(Ok(_))) {
        let _ = child.kill().await;
        let _ = timeout(SHUTDOWN_TIMEOUT, child.wait()).await;
    }
}

pub(super) async fn probe() -> Result<bool> {
    let (mut child, mut rpc) = launch(std::path::Path::new("/"))?;
    let result = async {
        rpc.initialize().await?;
        let response = rpc
            .call("account/read", json!({"refreshToken":false}))
            .await?;
        Ok(response["account"].is_object() || response["requiresOpenaiAuth"] == false)
    }
    .await;
    drop(rpc);
    shutdown_child(&mut child).await;
    result
}

pub(super) async fn models() -> Result<Vec<helm_core::provider::Model>> {
    let (mut child, mut rpc) = launch(std::path::Path::new("/"))?;
    let result = async {
        rpc.initialize().await?;
        let mut cursor = Value::Null;
        let mut models = Vec::new();
        for _ in 0..20 {
            let page = rpc
                .call("model/list", json!({"cursor":cursor,"limit":100}))
                .await?;
            let data = page
                .get("data")
                .and_then(Value::as_array)
                .ok_or("Invalid Codex model list response")?;
            for item in data {
                if item.get("hidden").and_then(Value::as_bool) == Some(true) {
                    continue;
                }
                let Some(id) = item.get("model").and_then(Value::as_str) else {
                    continue;
                };
                if id.is_empty() || id.len() > 256 || models.len() >= 2000 {
                    continue;
                }
                models.push(helm_core::provider::Model {
                    id: id.into(),
                    vision: item
                        .get("inputModalities")
                        .and_then(Value::as_array)
                        .map(|xs| xs.iter().any(|v| v == "image")),
                    name: truncate_for_event(
                        item.get("displayName")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                        256,
                    ),
                    details: truncate_for_event(
                        item.get("description")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                        4096,
                    ),
                    default: item.get("isDefault").and_then(Value::as_bool) == Some(true),
                    efforts: item
                        .get("supportedReasoningEfforts")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.get("reasoningEffort").and_then(Value::as_str))
                        .take(32)
                        .map(|effort| truncate_for_event(effort, 64))
                        .collect(),
                    ..Default::default()
                });
            }
            cursor = page.get("nextCursor").cloned().unwrap_or(Value::Null);
            if cursor.is_null() {
                break;
            }
        }
        Ok(models)
    }
    .await;
    drop(rpc);
    shutdown_child(&mut child).await;
    result
}

struct Rpc<R, W> {
    input: W,
    output: BufReader<R>,
    next_id: u64,
}

impl<R: AsyncRead + Unpin, W: AsyncWrite + Unpin> Rpc<R, W> {
    async fn send(&mut self, value: Value) -> Result<()> {
        let mut data = serde_json::to_string(&value)
            .map_err(|_| "Failed to encode Codex request".to_owned())?;
        data.push('\n');
        self.input
            .write_all(data.as_bytes())
            .await
            .map_err(|_| "Codex write failed".to_owned())?;
        self.input
            .flush()
            .await
            .map_err(|_| "Codex write failed".to_owned())
    }

    async fn read(&mut self) -> Result<Value> {
        let line = read_line_bounded(&mut self.output).await?;
        parse_message(&line)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or("Codex request ID exhausted")?;
        self.send(json!({"id":id,"method":method,"params":params}))
            .await?;
        loop {
            let msg = self.read().await?;
            if msg.get("method").is_none() {
                let Some(response_id) = msg.get("id") else {
                    return Err("Invalid Codex JSON-RPC message: missing id/method".into());
                };
                if response_id != &json!(id) {
                    // Preserve JSON-RPC ID type equality; string "1" is not numeric 1.
                    continue;
                }
                if let Some(message) = rpc_error_message(&msg) {
                    return Err(format!("Codex {method} failed: {message}"));
                }
                if let Some(result) = msg.get("result") {
                    return Ok(result.clone());
                }
                return Err("Invalid Codex JSON-RPC response: missing result or error".into());
            }

            if msg.get("method").is_some() {
                if msg.get("id").is_some() {
                    self.unsupported(&msg).await?;
                }
                // Notification unrelated to this call; ignore.
                continue;
            }

            return Err("Invalid Codex JSON-RPC message: missing id/method".into());
        }
    }

    async fn unsupported(&mut self, msg: &Value) -> Result<()> {
        let Some(id) = msg.get("id").cloned() else {
            return Ok(());
        };
        self.send(json!({"id":id,"error":{"code":-32601,"message":"Unsupported Helm request"}}))
            .await
    }

    async fn initialize(&mut self) -> Result<()> {
        self.call(
            "initialize",
            json!({"clientInfo":{"name":"helm","version":env!("CARGO_PKG_VERSION")}}),
        )
        .await?;
        self.send(json!({"method":"initialized"})).await?;
        Ok(())
    }

    async fn start(&mut self, p: &Prompt, tx: &Events) -> Result<(String, String)> {
        self.initialize().await?;
        let thread_id = self.open_thread(p).await?;
        connected(tx, thread_id.clone()).await?;
        let mut input = vec![json!({"type":"text","text":p.text})];
        input.extend(
            p.images
                .iter()
                .map(|path| json!({"type":"localImage","path":path})),
        );
        let response = self
            .call(
                "turn/start",
                json!({"threadId":thread_id,"input":input,"model":p.model,"effort":p.effort}),
            )
            .await?;
        let turn_id = required_id(response.get("turn").and_then(|t| t.get("id")), "turn id")?;
        Ok((thread_id, turn_id))
    }

    async fn open_thread(&mut self, p: &Prompt) -> Result<String> {
        let (sandbox, approval) = match p.permissions {
            PermissionMode::ReadOnly => ("read-only", "never"),
            PermissionMode::Ask => ("workspace-write", "on-request"),
            PermissionMode::Auto => ("workspace-write", "never"),
            PermissionMode::FullAccess => ("danger-full-access", "never"),
            PermissionMode::OpenCodeApproveAll => {
                return Err("Unsupported Codex permission mode".into());
            }
        };
        let mut args = json!({
            "cwd":p.directory,
            "sandbox":sandbox,
            "approvalPolicy":approval
        });
        if let Some(session) = &p.session {
            args["threadId"] = json!(session);
            match self.call("thread/resume", args.clone()).await {
                Ok(response) => {
                    let id = required_id(
                        response.get("thread").and_then(|t| t.get("id")),
                        "thread id",
                    )?;
                    return Ok(id);
                }
                Err(err) if is_resume_not_found(&err) => {
                    // Session cannot be resumed (expired/unknown). Safe to start fresh because
                    // no turn was started for this prompt.
                    args.as_object_mut().map(|o| o.remove("threadId"));
                }
                Err(err) => return Err(err),
            }
        }
        let response = self.call("thread/start", args).await?;
        let id = required_id(
            response.get("thread").and_then(|t| t.get("id")),
            "thread id",
        )?;
        Ok(id)
    }

    async fn chat(
        &mut self,
        p: Prompt,
        tx: &Events,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<()> {
        let (thread, turn) = tokio::select! {
            biased;
            _ = &mut cancel => return Err("Stopped during Codex startup.".into()),
            start = timeout(STARTUP_TIMEOUT, self.start(&p, tx)) => {
                start.map_err(|_| "Codex startup timed out".to_owned())??
            }
        };
        self.stream(tx, &thread, &turn, p.permissions, &mut cancel)
            .await
    }

    async fn stream(
        &mut self,
        tx: &Events,
        thread: &str,
        turn: &str,
        permissions: PermissionMode,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<()> {
        let mut streamed = HashSet::new();
        let mut completed = HashSet::new();
        let mut completed_order = VecDeque::new();
        loop {
            let msg = tokio::select! {
                biased;
                _ = &mut *cancel => {
                    let interrupt = timeout(
                        INTERRUPT_TIMEOUT,
                        self.call("turn/interrupt", json!({"threadId":thread,"turnId":turn})),
                    ).await;
                    return match interrupt {
                        Ok(Ok(_)) => Err("Codex turn stopped.".into()),
                        Ok(Err(_)) | Err(_) => Err("Codex did not confirm interruption. Check the project before retrying.".into()),
                    };
                }
                msg = timeout(STREAM_IDLE_TIMEOUT, self.read()) => match msg {
                    Ok(Ok(value)) => value,
                    Ok(Err(error)) => return Err(error),
                    Err(_) => return Err("Codex stopped responding. Check the project before retrying.".into()),
                },
            };

            let method = msg
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let has_id = msg.get("id").is_some();
            let params = msg.get("params").cloned().unwrap_or(Value::Null);

            if has_id && !method.is_empty() {
                // Server-initiated request. Handle only known approval requests for this turn.
                if is_approval_request(method) {
                    if !matches_turn(&params, thread, turn) {
                        self.unsupported(&msg).await?;
                        continue;
                    }
                    // Never grant an unexpected escalation outside the chosen sandbox.
                    if permissions != PermissionMode::Ask {
                        self.send(json!({"id":msg["id"],"result":{"decision":"decline"}}))
                            .await?;
                        continue;
                    }
                    self.handle_approval_request(tx, &msg, method, &params, cancel)
                        .await?;
                } else {
                    self.unsupported(&msg).await?;
                }
                continue;
            }

            // Ignore responses to our own calls (interrupt/approval replies etc.) that arrived late.
            if msg.get("method").is_none() {
                continue;
            }

            if !matches_turn(&params, thread, turn) {
                continue;
            }

            match method {
                "thread/tokenUsage/updated" => {
                    self.emit_usage(tx, &params).await?;
                }
                "item/agentMessage/delta" => {
                    let Some(item_id) = params.get("itemId").and_then(Value::as_str) else {
                        continue;
                    };
                    let Some(delta) = params.get("delta").and_then(Value::as_str) else {
                        continue;
                    };
                    if item_id.len() > 256 || item_id.chars().any(char::is_control) {
                        return Err("Codex returned an invalid streamed item ID".into());
                    }
                    if !delta.is_empty() {
                        if !streamed.contains(item_id) {
                            if streamed.len() >= MAX_TRACKED_ITEMS {
                                return Err(
                                    "Codex exceeded the limit for pending streamed items".into()
                                );
                            }
                            streamed.insert(item_id.to_owned());
                        }
                        emit(
                            tx,
                            Event::Text(truncate_for_event(delta, MAX_TEXT_DELTA_BYTES)),
                        )
                        .await?;
                    }
                }
                "item/completed" => {
                    let item_id = params
                        .get("item")
                        .and_then(|item| item.get("id"))
                        .and_then(Value::as_str);
                    if let Some(id) = item_id {
                        if id.len() > 256 || id.chars().any(char::is_control) {
                            return Err("Codex returned an invalid completed item ID".into());
                        }
                        if completed.contains(id) {
                            continue;
                        }
                        if completed.len() >= MAX_TRACKED_ITEMS
                            && let Some(expired) = completed_order.pop_front()
                        {
                            completed.remove(&expired);
                        }
                        completed.insert(id.to_owned());
                        completed_order.push_back(id.to_owned());
                    }
                    self.emit_completed_item(tx, &params, &mut streamed).await?;
                }
                "turn/completed" => {
                    return handle_turn_completed(&params);
                }
                "error" => {
                    // Some servers emit error notifications; fail clearly but without raw payloads.
                    let message = params
                        .get("message")
                        .and_then(Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or("Codex reported an error");
                    return Err(sanitize_provider_message(message));
                }
                _ => {
                    // Ignore unknown notifications to remain forward-compatible.
                }
            }
        }
    }

    async fn emit_usage(&self, tx: &Events, params: &Value) -> Result<()> {
        let usage = params.get("tokenUsage").unwrap_or(&Value::Null);
        let total = usage.get("total").unwrap_or(&Value::Null);
        let Some(input) = total.get("inputTokens").and_then(Value::as_u64) else {
            return Ok(());
        };
        let Some(output) = total.get("outputTokens").and_then(Value::as_u64) else {
            return Ok(());
        };
        let last = usage.get("last").unwrap_or(&Value::Null);
        let context = last
            .get("totalTokens")
            .and_then(Value::as_u64)
            .zip(usage.get("modelContextWindow").and_then(Value::as_u64))
            .filter(|(_, limit)| *limit > 0);
        emit(
            tx,
            Event::Usage(helm_core::provider::Usage {
                input,
                output,
                cache_read: total
                    .get("cachedInputTokens")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                cache_write: total
                    .get("cacheWriteInputTokens")
                    .and_then(Value::as_u64)
                    .unwrap_or_default(),
                context,
                cost_usd: None,
            }),
        )
        .await
    }

    async fn emit_completed_item(
        &self,
        tx: &Events,
        params: &Value,
        streamed: &mut HashSet<String>,
    ) -> Result<()> {
        let item = params.get("item").unwrap_or(&Value::Null);
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or_default();
        let failed = matches!(
            item.get("status").and_then(Value::as_str),
            Some("failed" | "declined" | "cancelled")
        );

        match item_type {
            "agentMessage" => {
                let Some(id) = item.get("id").and_then(Value::as_str) else {
                    return Ok(());
                };
                if streamed.remove(id) {
                    return Ok(());
                }
                if let Some(text) = item.get("text").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    emit(
                        tx,
                        Event::Text(truncate_for_event(text, MAX_TEXT_DELTA_BYTES)),
                    )
                    .await?;
                }
            }
            "reasoning" => {
                let summary = item
                    .get("summary")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n\n");
                if !summary.is_empty() {
                    emit(
                        tx,
                        Event::Summary(truncate_for_event(&summary, MAX_TEXT_DELTA_BYTES)),
                    )
                    .await?;
                }
            }
            "commandExecution" => {
                let summary = truncate_for_event(
                    item.get("command")
                        .and_then(Value::as_str)
                        .unwrap_or("Command execution"),
                    4096,
                );
                let output = truncate_for_event(
                    item.get("aggregatedOutput")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    MAX_TOOL_OUTPUT_BYTES,
                );
                emit(
                    tx,
                    Event::Tool {
                        duration_ms: item.get("durationMs").and_then(Value::as_u64),
                        failed,
                        summary,
                        output,
                        exit: item
                            .get("exitCode")
                            .and_then(Value::as_i64)
                            .and_then(|n| i32::try_from(n).ok()),
                    },
                )
                .await?;
            }
            "fileChange" => {
                let output = summarize_file_changes(item.get("changes"));
                emit(
                    tx,
                    Event::Tool {
                        duration_ms: item.get("durationMs").and_then(Value::as_u64),
                        failed,
                        summary: "File changes".into(),
                        output,
                        exit: None,
                    },
                )
                .await?;
            }
            "mcpToolCall" | "dynamicToolCall" => {
                let summary = truncate_for_event(
                    item.get("tool")
                        .and_then(Value::as_str)
                        .unwrap_or(item_type),
                    4096,
                );
                let output = truncate_for_event(
                    item.get("status")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                    MAX_TOOL_OUTPUT_BYTES,
                );
                emit(
                    tx,
                    Event::Tool {
                        duration_ms: item.get("durationMs").and_then(Value::as_u64),
                        failed,
                        summary,
                        output,
                        exit: None,
                    },
                )
                .await?;
            }
            _ => {}
        }
        Ok(())
    }

    async fn handle_approval_request(
        &mut self,
        tx: &Events,
        msg: &Value,
        method: &str,
        params: &Value,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<()> {
        let action = params
            .get("command")
            .and_then(Value::as_str)
            .unwrap_or_else(|| {
                if method.contains("fileChange") {
                    "Apply file changes"
                } else {
                    "Run command"
                }
            });
        let location = params
            .get("cwd")
            .and_then(Value::as_str)
            .or_else(|| params.get("grantRoot").and_then(Value::as_str))
            .unwrap_or_default();
        let reason = params
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let details = summarize_approval_details(params);
        let description = format_approval_description(action, location, reason, &details);
        let approved = tokio::select! {
            biased;
            _ = &mut *cancel => None,
            result = approve(tx, description) => Some(result?),
        };
        let cancelled = approved.is_none();
        let decision = if approved == Some(true) {
            "accept"
        } else {
            "decline"
        };
        let Some(id) = msg.get("id").cloned() else {
            return Err("Codex approval request missing id".into());
        };
        self.send(json!({"id":id,"result":{"decision":decision}}))
            .await?;
        if cancelled {
            let interrupted = timeout(
                INTERRUPT_TIMEOUT,
                self.call(
                    "turn/interrupt",
                    json!({
                        "threadId":params.get("threadId").and_then(Value::as_str).unwrap_or_default(),
                        "turnId":params.get("turnId").and_then(Value::as_str).unwrap_or_default()
                    }),
                ),
            )
            .await;
            return match interrupted {
                Ok(Ok(_)) => Err("Codex turn stopped during approval.".into()),
                Ok(Err(_)) | Err(_) => Err(
                    "Codex did not confirm interruption. Check the project before retrying.".into(),
                ),
            };
        }
        Ok(())
    }
}

fn required_id(value: Option<&Value>, name: &str) -> Result<String> {
    let id = value
        .and_then(Value::as_str)
        .ok_or_else(|| format!("Codex response missing {name}"))?;
    if id.is_empty() || id.len() > 256 || id.chars().any(char::is_control) {
        return Err(format!("Codex response contains invalid {name}"));
    }
    Ok(id.to_owned())
}

fn rpc_error_message(msg: &Value) -> Option<String> {
    let error = msg.get("error")?;
    if let Some(message) = error.get("message").and_then(Value::as_str) {
        let message = sanitize_provider_message(message);
        if !message.is_empty() {
            return Some(message);
        }
    }
    if let Some(code) = error.get("code").and_then(Value::as_i64) {
        return Some(format!("code {code}"));
    }
    Some("unknown error".into())
}

fn is_approval_request(method: &str) -> bool {
    matches!(
        method,
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval"
    )
}

fn matches_turn(params: &Value, thread: &str, turn: &str) -> bool {
    let Some(param_thread) = params.get("threadId").and_then(Value::as_str) else {
        return false;
    };
    if param_thread != thread {
        return false;
    }
    match params.get("turnId").and_then(Value::as_str) {
        Some(param_turn) => param_turn == turn,
        None => {
            params
                .get("turn")
                .and_then(|t| t.get("id"))
                .and_then(Value::as_str)
                == Some(turn)
        }
    }
}

fn handle_turn_completed(params: &Value) -> Result<()> {
    let turn = params.get("turn").unwrap_or(&Value::Null);
    match turn.get("status").and_then(Value::as_str) {
        Some("completed") => Ok(()),
        Some("interrupted") => Err("Codex turn interrupted.".into()),
        Some("failed") => Err(turn
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(Value::as_str)
            .map(sanitize_provider_message)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Codex turn failed".into())),
        Some("cancelled") => Err("Codex turn cancelled.".into()),
        Some(_) => Err("Codex turn ended with an unexpected status".into()),
        None => Err("Codex turn completed without status".into()),
    }
}

fn is_resume_not_found(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    (lower.contains("thread") || lower.contains("session") || lower.contains("resume"))
        && (lower.contains("not found")
            || lower.contains("unknown")
            || lower.contains("no such")
            || lower.contains("does not exist")
            || lower.contains("expired"))
}

fn sanitize_provider_message(message: &str) -> String {
    // Expose only common actionable categories; arbitrary provider text may echo prompts,
    // filesystem contents, credentials, or remote response bodies.
    let lower = message.to_ascii_lowercase();
    if lower.contains("not found")
        || lower.contains("no such")
        || lower.contains("does not exist")
        || lower.contains("expired")
        || lower.contains("unknown thread")
    {
        if lower.contains("thread") || lower.contains("session") || lower.contains("resume") {
            return "thread not found or expired".into();
        }
        return "resource not found".into();
    }
    if lower.contains("unauthorized") || lower.contains("authentication") || lower.contains("login")
    {
        return "authentication failed; run codex login and retry".into();
    }
    if lower.contains("permission denied") || lower.contains("forbidden") {
        return "permission denied".into();
    }
    if lower.contains("rate limit")
        || lower.contains("ratelimit")
        || lower.contains("too many requests")
        || lower.contains("serveroverloaded")
    {
        return "provider rate limit reached; retry later".into();
    }
    if lower.contains("timed out") || lower.contains("timeout") {
        return "provider request timed out".into();
    }
    if lower.contains("model") && (lower.contains("invalid") || lower.contains("unavailable")) {
        return "selected model is unavailable".into();
    }
    "provider returned an error".into()
}

fn truncate_for_event(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = text[..end].to_owned();
    out.push_str("\n...[truncated]...");
    out
}

fn summarize_file_changes(changes: Option<&Value>) -> String {
    let Some(changes) = changes else {
        return "File changes".into();
    };
    if let Some(arr) = changes.as_array() {
        let mut lines = Vec::new();
        for item in arr.iter().take(20) {
            if let Some(path) = item.get("path").and_then(Value::as_str) {
                let kind = item
                    .get("kind")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("type").and_then(Value::as_str))
                    .unwrap_or("change");
                lines.push(format!("{kind}: {path}"));
                continue;
            }
            // Unknown shape; keep a compact JSON snippet but bounded.
            let snippet = serde_json::to_string(item).unwrap_or_else(|_| "\"<change>\"".into());
            lines.push(truncate_for_event(&snippet, 200));
        }
        if arr.len() > 20 {
            lines.push(format!("... ({} more)", arr.len() - 20));
        }
        if lines.is_empty() {
            "File changes".into()
        } else {
            truncate_for_event(&lines.join("\n"), MAX_TOOL_OUTPUT_BYTES)
        }
    } else {
        truncate_for_event(
            &serde_json::to_string(changes).unwrap_or_else(|_| "File changes".into()),
            MAX_TOOL_OUTPUT_BYTES,
        )
    }
}

fn summarize_approval_details(params: &Value) -> String {
    // Avoid dumping full request payloads (can include patches/content). Extract key fields.
    let mut lines = Vec::new();
    for key in [
        "command",
        "cwd",
        "grantRoot",
        "reason",
        "itemId",
        "turnId",
        "threadId",
    ] {
        if let Some(value) = params.get(key) {
            let rendered = match value {
                Value::String(s) => s.clone(),
                _ => serde_json::to_string(value).unwrap_or_default(),
            };
            if !rendered.is_empty() {
                lines.push(format!("{key}: {}", truncate_for_event(&rendered, 500)));
            }
        }
    }
    if let Some(changes) = params.get("changes") {
        lines.push("changes:".into());
        lines.push(summarize_file_changes(Some(changes)));
    }
    let out = if lines.is_empty() {
        "Approval requested".into()
    } else {
        lines.join("\n")
    };
    truncate_for_event(&out, MAX_APPROVAL_BYTES)
}

fn format_approval_description(
    action: &str,
    location: &str,
    reason: &str,
    details: &str,
) -> String {
    let mut parts = Vec::new();
    if !action.trim().is_empty() {
        parts.push(action.trim().to_owned());
    }
    if !location.trim().is_empty() {
        parts.push(location.trim().to_owned());
    }
    if !reason.trim().is_empty() {
        parts.push(reason.trim().to_owned());
    }
    if !details.trim().is_empty() {
        parts.push(details.trim().to_owned());
    }
    truncate_for_event(&parts.join("\n"), MAX_APPROVAL_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codex::protocol::MAX_LINE_BYTES;
    use std::{
        fs,
        os::unix::fs::PermissionsExt,
        sync::atomic::{AtomicUsize, Ordering},
    };
    use tempfile::TempDir;

    fn write_fake_codex(dir: &TempDir, script: &str) -> std::path::PathBuf {
        static NEXT_FAKE: AtomicUsize = AtomicUsize::new(0);
        let unique = NEXT_FAKE.fetch_add(1, Ordering::Relaxed);
        let path = dir.path().join(format!("fake-codex-{unique}"));
        fs::write(&path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn fake_prompt(program: &std::path::Path) -> Prompt {
        let mut p = crate::tests::prompt();
        p.provider = ProviderKind::Codex;
        p.directory = program.parent().unwrap().to_path_buf();
        p
    }

    async fn run_with_program(
        program: &std::path::Path,
        prompt: Prompt,
        cancel: oneshot::Receiver<()>,
    ) -> (Result<()>, Vec<Event>) {
        let (mut child, mut rpc) =
            launch_program(program.to_str().unwrap(), &prompt.directory).unwrap();
        let (tx, mut rx) = mpsc::channel(32);
        let task = tokio::spawn(async move { rpc.chat(prompt, &tx, cancel).await });
        let mut events = Vec::new();
        while let Some(ev) = rx.recv().await {
            match ev {
                Event::Connected(id, ack) => {
                    let _ = ack.send(true);
                    let (placeholder, _receipt) = oneshot::channel();
                    events.push(Event::Connected(id, placeholder));
                }
                Event::Approval(description, decision) => {
                    let _ = decision.send(false);
                    let (placeholder, _answer) = oneshot::channel();
                    events.push(Event::Approval(description, placeholder));
                }
                other => events.push(other),
            }
        }
        let result = timeout(Duration::from_secs(8), task)
            .await
            .map_err(|_| "fake Codex task timed out".to_owned())
            .and_then(|joined| joined.map_err(|_| "fake Codex task panicked".to_owned()));
        shutdown_child(&mut child).await;
        (result.unwrap_or_else(Err), events)
    }

    fn text(events: &[Event]) -> String {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Text(t) => Some(t.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("")
    }

    #[tokio::test]
    async fn permissions_apply_to_new_and_resumed_threads() {
        use PermissionMode::*;
        for (mode, sandbox, policy) in [
            (ReadOnly, "read-only", "never"),
            (Ask, "workspace-write", "on-request"),
            (Auto, "workspace-write", "never"),
            (FullAccess, "danger-full-access", "never"),
        ] {
            for resume in [false, true] {
                let (client, server) = tokio::io::duplex(8192);
                let (read, input) = tokio::io::split(client);
                let mut rpc = Rpc {
                    input,
                    output: BufReader::new(read),
                    next_id: 1,
                };
                let (read, input) = tokio::io::split(server);
                let mut fake = Rpc {
                    input,
                    output: BufReader::new(read),
                    next_id: 99,
                };
                let mut prompt = crate::tests::prompt();
                prompt.permissions = mode;
                prompt.session = resume.then(|| "s".into());
                let task = tokio::spawn(async move { rpc.open_thread(&prompt).await });
                let msg = fake.read().await.unwrap();
                assert_eq!(
                    msg["method"],
                    if resume {
                        "thread/resume"
                    } else {
                        "thread/start"
                    }
                );
                assert_eq!(msg["params"]["sandbox"], sandbox);
                assert_eq!(msg["params"]["approvalPolicy"], policy);
                fake.send(json!({"id":msg["id"],"result":{"thread":{"id":"s"}}}))
                    .await
                    .unwrap();
                assert_eq!(task.await.unwrap().unwrap(), "s");
            }
        }
    }

    #[tokio::test]
    async fn resume_stream_approve_then_interrupt() {
        let (client, server) = tokio::io::duplex(8192);
        let (read, input) = tokio::io::split(client);
        let mut rpc = Rpc {
            input,
            output: BufReader::new(read),
            next_id: 1,
        };
        let (read, input) = tokio::io::split(server);
        let mut fake = Rpc {
            input,
            output: BufReader::new(read),
            next_id: 99,
        };
        let (tx, mut events) = mpsc::channel(8);
        let (stop, cancel) = oneshot::channel();
        let mut prompt = crate::tests::prompt();
        prompt.session = Some("s".into());
        prompt.permissions = PermissionMode::Ask;
        prompt.images.push("/fixture.png".into());
        let task = tokio::spawn(async move { rpc.chat(prompt, &tx, cancel).await });
        assert_eq!(fake.read().await.unwrap()["method"], "initialize");
        fake.send(json!({"id":1,"result":{}})).await.unwrap();
        assert_eq!(fake.read().await.unwrap()["method"], "initialized");
        let resume = fake.read().await.unwrap();
        assert_eq!(resume["method"], "thread/resume");
        assert_eq!(resume["params"]["threadId"], "s");
        assert_eq!(resume["params"]["sandbox"], "workspace-write");
        assert_eq!(resume["params"]["approvalPolicy"], "on-request");
        fake.send(json!({"id":2,"result":{"thread":{"id":"s"}}}))
            .await
            .unwrap();
        let Some(Event::Connected(_, ack)) = events.recv().await else {
            panic!("expected connected")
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
        let Some(Event::Approval(desc, reply)) = events.recv().await else {
            panic!("expected approval")
        };
        assert!(desc.contains("ls"));
        assert!(!desc.contains("secret")); // sanity
        reply.send(true).unwrap();
        assert_eq!(
            fake.read().await.unwrap(),
            json!({"id":55,"result":{"decision":"accept"}})
        );
        stop.send(()).unwrap();
        let interrupt = fake.read().await.unwrap();
        assert_eq!(interrupt["method"], "turn/interrupt");
        fake.send(json!({"id":interrupt["id"],"result":{}}))
            .await
            .unwrap();
        let err = task.await.unwrap().unwrap_err();
        assert!(err.contains("stopped"));
    }
    #[tokio::test]
    async fn cancellation_during_approval_declines_then_interrupts() {
        let (client, server) = tokio::io::duplex(8192);
        let (read, input) = tokio::io::split(client);
        let mut rpc = Rpc {
            input,
            output: BufReader::new(read),
            next_id: 1,
        };
        let (read, input) = tokio::io::split(server);
        let mut fake = Rpc {
            input,
            output: BufReader::new(read),
            next_id: 99,
        };
        let (tx, mut events) = mpsc::channel(8);
        let (stop, cancel) = oneshot::channel();
        let mut prompt = crate::tests::prompt();
        prompt.session = Some("s".into());
        let task = tokio::spawn(async move { rpc.chat(prompt, &tx, cancel).await });

        assert_eq!(fake.read().await.unwrap()["method"], "initialize");
        fake.send(json!({"id":1,"result":{}})).await.unwrap();
        assert_eq!(fake.read().await.unwrap()["method"], "initialized");
        assert_eq!(fake.read().await.unwrap()["method"], "thread/resume");
        fake.send(json!({"id":2,"result":{"thread":{"id":"s"}}}))
            .await
            .unwrap();
        let Some(Event::Connected(_, ack)) = events.recv().await else {
            panic!("expected connected")
        };
        ack.send(true).unwrap();
        assert_eq!(fake.read().await.unwrap()["method"], "turn/start");
        fake.send(json!({"id":3,"result":{"turn":{"id":"t"}}}))
            .await
            .unwrap();
        fake.send(json!({
            "id":55,
            "method":"item/fileChange/requestApproval",
            "params":{"threadId":"s","turnId":"t","itemId":"i","grantRoot":"/tmp/a"}
        }))
        .await
        .unwrap();
        assert!(matches!(
            events.recv().await,
            Some(Event::Approval(description, _)) if description.contains("Apply file changes")
        ));
        stop.send(()).unwrap();
        assert_eq!(
            fake.read().await.unwrap(),
            json!({"id":55,"result":{"decision":"decline"}})
        );
        assert_eq!(fake.read().await.unwrap()["method"], "turn/interrupt");
        fake.send(json!({"id":4,"result":{}})).await.unwrap();
        let error = task.await.unwrap().unwrap_err();
        assert!(error.contains("stopped during approval"));
    }

    #[tokio::test]
    async fn startup_initialize_failure_is_actionable() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
read line
printf '%s\n' '{"id":1,"error":{"message":"bad init"}}'
"#,
        );
        let prompt = fake_prompt(&program);
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        let err = result.unwrap_err();
        assert!(err.contains("initialize"));
        assert!(err.contains("provider returned an error"));
        assert!(!err.contains("bad init"));
    }

    #[tokio::test]
    async fn startup_timeout_kills_unresponsive_child() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
IFS= read -r line; printf '%s\n' '{"id":1,"result":{}}'
IFS= read -r line
exec sleep 30
"#,
        );
        let prompt = fake_prompt(&program);
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        assert_eq!(result.unwrap_err(), "Codex startup timed out");
    }

    #[tokio::test]
    async fn malformed_json_is_reported_without_panicking() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
read line
printf '%s\n' '{"id":1,"result":{}}'
read line # initialized
read line # thread/start
printf '%s\n' 'not-json'
"#,
        );
        let prompt = fake_prompt(&program);
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        let err = result.unwrap_err();
        assert!(
            err.contains("Invalid Codex JSON-RPC message"),
            "unexpected error: {err}"
        );
        assert!(!err.contains("not-json"));
    }

    #[tokio::test]
    async fn matching_response_requires_result_or_error() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
IFS= read -r line
printf '%s\n' '{"id":1}'
"#,
        );
        let prompt = fake_prompt(&program);
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        assert_eq!(
            result.unwrap_err(),
            "Invalid Codex JSON-RPC response: missing result or error"
        );
    }

    #[tokio::test]
    async fn silent_stream_times_out_and_reaps_process() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
IFS= read -r line; printf '%s\n' '{"id":1,"result":{}}'
IFS= read -r line
IFS= read -r line; printf '%s\n' '{"id":2,"result":{"thread":{"id":"s"}}}'
IFS= read -r line; printf '%s\n' '{"id":3,"result":{"turn":{"id":"t"}}}'
exec sleep 30
"#,
        );
        let mut prompt = fake_prompt(&program);
        prompt.session = Some("s".into());
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        let error = result.unwrap_err();
        assert!(error.contains("stopped responding"));
    }

    #[tokio::test]
    async fn unexpected_process_exit_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
read line
printf '%s\n' '{"id":1,"result":{}}'
read line
exit 0
"#,
        );
        let prompt = fake_prompt(&program);
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        let err = result.unwrap_err();
        assert!(err.contains("disconnected before completion"));
    }

    #[tokio::test]
    async fn ignores_mismatched_ids_and_duplicate_deltas() {
        // Script: init ok, resume ok, turn/start ok, emits mismatched response id, duplicate deltas, completed.
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
# initialize
IFS= read -r line
printf '%s\n' '{"id":1,"result":{}}'
# initialized notification
IFS= read -r line
# thread/resume
IFS= read -r line
printf '%s\n' '{"id":2,"result":{"thread":{"id":"s"}}}'
# wait for acks/turn/start; but script can't see our connected ack. turn/start comes next
IFS= read -r line
# mismatched type and stale numeric IDs must not match the outstanding request
printf '%s\n' '{"id":"3","result":{"turn":{"id":"wrong-type"}}}'
printf '%s\n' '{"id":999,"result":{"unexpected":true}}'
printf '%s\n' '{"id":3,"result":{"turn":{"id":"t"}}}'
# duplicate/out-of-order-ish deltas (same item)
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"s","turnId":"t","itemId":"m1","delta":"Hello"}}'
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"s","turnId":"t","itemId":"m1","delta":" world"}}'
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"s","turnId":"t","itemId":"m1","delta":" world"}}'
printf '%s\n' '{"method":"item/completed","params":{"threadId":"s","turnId":"t","item":{"id":"m1","type":"agentMessage","text":"must-not-repeat"}}}'
printf '%s\n' '{"method":"item/completed","params":{"threadId":"s","turnId":"t","item":{"id":"m1","type":"agentMessage","text":"duplicate-completion"}}}'
# completion for wrong turn ignored
printf '%s\n' '{"method":"turn/completed","params":{"threadId":"s","turn":{"id":"other","status":"failed","error":{"message":"boom"}}}}'
# real completion
printf '%s\n' '{"method":"turn/completed","params":{"threadId":"s","turn":{"id":"t","status":"completed"}}}'
# keep process alive briefly so Rust side can read
sleep 1
"#,
        );
        let mut prompt = fake_prompt(&program);
        prompt.session = Some("s".into());
        let (_stop, cancel) = oneshot::channel();
        let (result, events) = run_with_program(&program, prompt, cancel).await;
        assert!(result.is_ok(), "expected ok, got {result:?}");
        // Deltas preserve provider order; the item completion is not re-emitted, and
        // stale-turn terminal notifications do not end this turn.
        let joined = text(&events);
        assert_eq!(joined, "Hello world world");
        assert!(!joined.contains("must-not-repeat"));
        assert!(!joined.contains("duplicate-completion"));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Connected(id, _) if id == "s"))
        );
    }

    #[tokio::test]
    async fn cancel_during_startup_prevents_turn_start() {
        let dir = tempfile::tempdir().unwrap();
        // Script reads initialize then sleeps; gives us time to cancel.
        let program = write_fake_codex(
            &dir,
            r#"
IFS= read -r line
printf '%s\n' '{"id":1,"result":{}}'
IFS= read -r line
# Remain unresponsive after initialization; cleanup must kill this process.
exec sleep 30
"#,
        );
        let mut prompt = fake_prompt(&program);
        prompt.session = None;
        let (stop_tx, stop_rx) = oneshot::channel();
        let (tx, mut rx) = mpsc::channel(8);
        let (mut child, mut rpc) =
            launch_program(program.to_str().unwrap(), &prompt.directory).unwrap();
        let task = tokio::spawn(async move { rpc.chat(prompt, &tx, stop_rx).await });
        // wait until initialized consumed? give it a moment then cancel
        tokio::time::sleep(Duration::from_millis(100)).await;
        let _ = stop_tx.send(());
        let err = task.await.unwrap().unwrap_err();
        assert!(err.contains("Stopped during Codex startup") || err.contains("stopped"));
        shutdown_child(&mut child).await;
        assert!(child.try_wait().unwrap().is_some(), "child was not reaped");
        // no connected event should have been emitted because we canceled before start completed
        let mut saw_connected = false;
        while let Ok(ev) = rx.try_recv() {
            if matches!(ev, Event::Connected(_, _)) {
                saw_connected = true;
            }
        }
        assert!(!saw_connected);
    }

    #[tokio::test]
    async fn session_resume_not_found_falls_back_to_start() {
        let dir = tempfile::tempdir().unwrap();
        let program = write_fake_codex(
            &dir,
            r#"
# initialize
IFS= read -r line
printf '%s\n' '{"id":1,"result":{}}'
# initialized
IFS= read -r line
# thread/resume -> not found
IFS= read -r line
printf '%s\n' '{"id":2,"error":{"message":"thread not found"}}'
# thread/start
IFS= read -r line
printf '%s\n' '{"id":3,"result":{"thread":{"id":"new-thread"}}}'
# turn/start
IFS= read -r line
printf '%s\n' '{"id":4,"result":{"turn":{"id":"t1"}}}'
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"new-thread","turnId":"t1","itemId":"m1","delta":"ok"}}'
printf '%s\n' '{"method":"turn/completed","params":{"threadId":"new-thread","turn":{"id":"t1","status":"completed"}}}'
sleep 1
"#,
        );
        let mut prompt = fake_prompt(&program);
        prompt.session = Some("old-missing".into());
        let (_stop, cancel) = oneshot::channel();
        let (result, events) = run_with_program(&program, prompt, cancel).await;
        assert!(result.is_ok(), "resume fallback failed: {result:?}");
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::Connected(id, _) if id == "new-thread"))
        );
        assert_eq!(text(&events), "ok");
    }

    #[tokio::test]
    async fn non_not_found_resume_failure_does_not_start_or_replay() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("unexpected-next-request");
        let program = write_fake_codex(
            &dir,
            &format!(
                r#"
IFS= read -r line
printf '%s\n' '{{"id":1,"result":{{}}}}'
IFS= read -r line
IFS= read -r line
printf '%s\n' '{{"id":2,"error":{{"message":"temporary transport failure"}}}}'
if IFS= read -r line; then printf 'unexpected' > '{}'; fi
"#,
                marker.display()
            ),
        );
        let mut prompt = fake_prompt(&program);
        prompt.session = Some("session-with-uncertain-state".into());
        let (_stop, cancel) = oneshot::channel();
        let (result, _events) = run_with_program(&program, prompt, cancel).await;
        let error = result.unwrap_err();
        assert!(error.contains("thread/resume"));
        assert!(error.contains("provider returned an error"));
        assert!(!marker.exists(), "must not send a fallback start or prompt");
    }

    #[tokio::test]
    async fn oversized_message_is_rejected() {
        // Feed a line larger than MAX_LINE_BYTES through Rpc::read.
        let (mut client, server) = tokio::io::duplex(MAX_LINE_BYTES + 8192);
        let mut rpc = Rpc {
            input: tokio::io::sink(),
            output: BufReader::new(server),
            next_id: 1,
        };
        let big = "a".repeat(MAX_LINE_BYTES + 10);
        tokio::spawn(async move {
            use tokio::io::AsyncWriteExt;
            let _ = client.write_all(big.as_bytes()).await;
            let _ = client.write_all(b"\n").await;
        });
        let err = rpc.read().await.unwrap_err();
        assert!(err.contains("exceeded"));
    }

    #[tokio::test]
    async fn approval_details_are_bounded_and_redact_payload() {
        let params = json!({
            "threadId":"s","turnId":"t","command":"rm -rf /tmp/x",
            "cwd":"/tmp","reason":"needs access",
            "changes":[{"path":"secret.txt","kind":"update","patch":"SECRET_CONTENT"}]
        });
        let details = summarize_approval_details(&params);
        assert!(details.contains("command: rm -rf /tmp/x"));
        assert!(details.contains("secret.txt"));
        // patch content may appear if included as string value in change object; our summarizer prints kind/path only for known shape.
        assert!(!details.contains("SECRET_CONTENT"));
        let desc = format_approval_description("Apply", "/tmp", "why", &details);
        assert!(desc.len() <= MAX_APPROVAL_BYTES + 32); // includes truncation marker slack
    }

    #[tokio::test]
    async fn complete_conversation_resume_then_stop() {
        // First run: start new thread, receive text, complete.
        let dir = tempfile::tempdir().unwrap();
        let program1 = write_fake_codex(
            &dir,
            r#"
IFS= read -r line; printf '%s\n' '{"id":1,"result":{}}'
IFS= read -r line
IFS= read -r line; printf '%s\n' '{"id":2,"result":{"thread":{"id":"thread-1"}}}'
IFS= read -r line; printf '%s\n' '{"id":3,"result":{"turn":{"id":"turn-1"}}}'
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"thread-1","turnId":"turn-1","itemId":"m1","delta":"hi"}}'
printf '%s\n' '{"method":"item/completed","params":{"threadId":"thread-1","turnId":"turn-1","item":{"type":"agentMessage","id":"m1","text":"hi"}}}'
printf '%s\n' '{"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"turn-1","status":"completed"}}}'
sleep 1
"#,
        );
        let prompt1 = fake_prompt(&program1);
        let (_stop, cancel) = oneshot::channel();
        let (result1, events1) = run_with_program(&program1, prompt1, cancel).await;
        assert!(result1.is_ok(), "{result1:?}");
        assert_eq!(text(&events1), "hi");
        let connected = events1
            .iter()
            .find_map(|e| match e {
                Event::Connected(id, _) => Some(id.clone()),
                _ => None,
            })
            .unwrap();
        assert_eq!(connected, "thread-1");

        // Second run: resume same thread, then stop during streaming.
        let program2 = write_fake_codex(
            &dir,
            r#"
IFS= read -r line; printf '%s\n' '{"id":1,"result":{}}'
IFS= read -r line
IFS= read -r line; printf '%s\n' '{"id":2,"result":{"thread":{"id":"thread-1"}}}'
IFS= read -r line; printf '%s\n' '{"id":3,"result":{"turn":{"id":"turn-2"}}}'
printf '%s\n' '{"method":"item/agentMessage/delta","params":{"threadId":"thread-1","turnId":"turn-2","itemId":"m2","delta":"working"}}'
# wait for interrupt request then respond
while IFS= read -r line; do
  if printf '%s' "$line" | grep -q '"method":"turn/interrupt"'; then
    id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
    printf '%s\n' "{\"id\":$id,\"result\":{}}"
    break
  fi
done
sleep 1
"#,
        );
        let mut prompt2 = fake_prompt(&program2);
        prompt2.session = Some("thread-1".into());
        let (stop_tx, stop_rx) = oneshot::channel();
        let (tx, mut rx) = mpsc::channel(16);
        let (mut child, mut rpc) =
            launch_program(program2.to_str().unwrap(), &prompt2.directory).unwrap();
        let task = tokio::spawn(async move { rpc.chat(prompt2, &tx, stop_rx).await });
        // wait for some output then stop
        let mut saw_text = false;
        while let Some(ev) = rx.recv().await {
            if let Event::Text(t) = &ev
                && t.contains("working")
            {
                saw_text = true;
                break;
            }
            if let Event::Connected(_, ack) = ev {
                let _ = ack.send(true);
            }
        }
        assert!(saw_text);
        let _ = stop_tx.send(());
        let err = task.await.unwrap().unwrap_err();
        assert!(err.contains("stopped"));
        shutdown_child(&mut child).await;
    }
}
