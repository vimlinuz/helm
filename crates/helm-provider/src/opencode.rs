//! OpenCode 2.5 HTTP API. Each turn owns a private authenticated loopback server.
use super::*;
use reqwest::{Client, RequestBuilder, Response};
use serde_json::{Value, json};
use std::{collections::HashMap, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    time::timeout,
};

struct ToolCall {
    name: String,
    command: Option<String>,
}

fn tool_command(data: &Value) -> Option<String> {
    let command = data["input"]["command"]
        .as_str()
        .or_else(|| data["args"]["command"].as_str())
        .or_else(|| data["arguments"]["command"].as_str())
        .or_else(|| data["command"].as_str())
        .or_else(|| data["input"]["cmd"].as_str())
        .or_else(|| data["args"]["cmd"].as_str())
        .or_else(|| data["input"].as_str())?;
    (!command.trim().is_empty()).then(|| command.to_owned())
}

struct Api {
    client: Client,
    base: String,
    password: String,
}

pub(super) async fn run(p: Prompt, tx: &Events, mut cancel: oneshot::Receiver<()>) -> Result<()> {
    let (api, mut child) = tokio::select! {
        _=&mut cancel=>return Err("Stopped during OpenCode startup.".into()),
        result=launch(&p.directory)=>result?,
    };
    let result = api.chat(p, tx, cancel).await;
    let _ = child.kill().await;
    result
}

async fn launch(directory: &std::path::Path) -> Result<(Api, tokio::process::Child)> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let password = format!("{:032x}", u128::from_ne_bytes(bytes));
    let mut child = Command::new("opencode")
        .args(["serve", "--hostname", "127.0.0.1", "--port", "0"])
        .current_dir(directory)
        .env("OPENCODE_SERVER_PASSWORD", &password)
        .env("OPENCODE_SERVER_USERNAME", "opencode")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| format!("Cannot launch opencode: {e}"))?;
    let mut lines = BufReader::new(child.stdout.take().ok_or("No OpenCode stdout")?).lines();
    let startup = async {
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            if let Some(port) = line.strip_prefix("server listening on http://127.0.0.1:")
                && let Ok(port) = port.trim().parse::<u16>()
            {
                return Ok(port);
            }
        }
        Err("OpenCode exited before startup. Helm requires OpenCode 2.5.".to_owned())
    };
    let port = timeout(Duration::from_secs(30), startup)
        .await
        .map_err(|_| "OpenCode startup timed out")??;
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    let api = Api {
        client: Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?,
        base: format!("http://127.0.0.1:{port}/api"),
        password,
    };
    Ok((api, child))
}

pub(super) async fn models() -> Result<Vec<helm_core::provider::Model>> {
    let (api, mut child) = launch(std::path::Path::new("/")).await?;
    let data = api
        .request(api.client.get(format!("{}/model", api.base)))
        .await?
        .json::<Value>()
        .await
        .map_err(|_| "Invalid model list")?;
    let _ = child.kill().await;
    let models: Vec<_> = data["data"]
        .as_array()
        .ok_or("Missing models")?
        .iter()
        .filter_map(catalog_model)
        .collect();
    if !models.iter().any(|m| !m.disabled) {
        return Err("No models".into());
    }
    Ok(models)
}

fn catalog_model(m: &Value) -> Option<helm_core::provider::Model> {
    let id = format!("{}/{}", m["providerID"].as_str()?, m["id"].as_str()?);
    let costs = m["cost"].as_array().map(Vec::as_slice).unwrap_or_default();
    let free = !costs.is_empty()
        && costs.iter().all(|t| {
            ["/input", "/output", "/cache/read", "/cache/write"]
                .iter()
                .all(|p| t.pointer(p).and_then(Value::as_f64) == Some(0.))
        });
    let mut details = Vec::new();
    if let Some(n) = m["limit"]["output"].as_u64() {
        details.push(format!("{n} output tokens"));
    }
    if m["capabilities"]["tools"] == true {
        details.push("Tools".into());
    }
    if m["capabilities"]["input"]
        .as_array()
        .is_some_and(|v| v.iter().any(|x| x == "image"))
    {
        details.push("Vision".into());
    }
    if let [rate] = costs
        && let (Some(i), Some(o)) = (rate["input"].as_f64(), rate["output"].as_f64())
    {
        details.push(format!("Listed per 1M tokens · ${i} input · ${o} output"));
    }
    Some(helm_core::provider::Model {
        id,
        name: m["name"].as_str().unwrap_or_default().into(),
        disabled: m["enabled"] == false,
        context: m["limit"]["context"].as_u64(),
        free,
        vision: m["capabilities"]["input"]
            .as_array()
            .map(|xs| xs.iter().any(|v| v == "image")),
        details: details.join(" · "),
        efforts: m["variants"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v["id"].as_str().map(str::to_owned))
            .collect(),
        default: false,
    })
}

fn image_parts(paths: Vec<std::path::PathBuf>) -> Result<Value> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use std::io::Read;
    let mut files = Vec::new();
    let mut remaining = 16 * 1024 * 1024;
    for path in paths {
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mime = match ext.as_str() {
            "png" => "png",
            "jpg" | "jpeg" => "jpeg",
            "webp" => "webp",
            "gif" => "gif",
            _ => return Err("Unsupported image format".into()),
        };
        let mut bytes = vec![];
        let file = std::fs::File::open(&path).map_err(|_| "Cannot open image")?;
        if !file.metadata().is_ok_and(|m| m.is_file()) {
            return Err("Expected an image file".into());
        }
        file.take(remaining + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "Cannot read image")?;
        remaining = remaining
            .checked_sub(bytes.len() as u64)
            .ok_or("Images exceed 16 MiB")?;
        files.push(json!({"uri":format!("data:image/{mime};base64,{}",STANDARD.encode(bytes)),"name":path.file_name().unwrap_or_default().to_string_lossy()}));
    }
    Ok(Value::Array(files))
}

fn identifier(value: &str) -> Result<&str> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err("Invalid OpenCode identifier".into());
    }
    Ok(value)
}

fn model(value: &str) -> Result<Value> {
    let (provider, id) = value
        .split_once('/')
        .filter(|(p, id)| !p.is_empty() && !id.is_empty())
        .ok_or("Use provider/model for OpenCode, or leave the model blank.")?;
    Ok(json!({"providerID":provider,"id":id}))
}

fn execution_error(error: &Value, selected: &Value) -> String {
    let message = error["message"].as_str().unwrap_or("OpenCode turn failed");
    // Copilot can reject a model even when the OpenCode inventory enables it.
    // Read only the error code. Response bodies may contain private data.
    let rejected = error["response"]["body"]
        .as_str()
        .and_then(|body| serde_json::from_str::<Value>(body).ok())
        .is_some_and(|body| body["error"]["code"] == "model_not_supported");
    if rejected || message == "The requested model is not supported." {
        let provider = selected["providerID"].as_str().unwrap_or("unknown");
        let id = selected["id"].as_str().unwrap_or("unknown");
        return format!(
            "OpenCode: {provider}/{id} was rejected by the provider. Choose another model in the composer, then restore the prompt and send it again. Set a default for new threads in Settings."
        );
    }
    message.into()
}

impl Api {
    async fn request(&self, builder: RequestBuilder) -> Result<Response> {
        let response = builder
            .basic_auth("opencode", Some(&self.password))
            .send()
            .await
            .map_err(|e| format!("OpenCode request failed: {}", e.without_url()))?;
        if !response.status().is_success() {
            return Err(format!(
                "OpenCode returned {}. Check your session, model and provider configuration.",
                response.status()
            ));
        }
        Ok(response)
    }
    async fn post(&self, path: &str, body: Value) -> Result<Response> {
        self.request(
            self.client
                .post(format!("{}{path}", self.base))
                .json(&body)
                .timeout(Duration::from_secs(30)),
        )
        .await
    }
    // OpenCode can start listening before plugins publish the model catalog.
    // Check availability without ever retrying a submitted prompt.
    async fn resolve_model(&self, requested: Option<&str>, variant: Option<&str>) -> Result<Value> {
        let selected = requested.map(model).transpose()?;
        let path = if selected.is_some() {
            "/model"
        } else {
            "/model/default"
        };
        let check = async {
            loop {
                let snapshot = self
                    .request(self.client.get(format!("{}{path}", self.base)))
                    .await?
                    .json::<Value>()
                    .await
                    .map_err(|_| "Invalid OpenCode model inventory")?;
                let data = &snapshot["data"];
                let candidate = match &selected {
                    None => Some(data),
                    Some(wanted) => data.as_array().and_then(|items| {
                        items.iter().find(|m| {
                            m["id"] == wanted["id"] && m["providerID"] == wanted["providerID"]
                        })
                    }),
                };
                if let Some(m) = candidate
                    && m["enabled"] != false
                    && let (Some(provider), Some(id)) = (m["providerID"].as_str(), m["id"].as_str())
                    && !provider.is_empty()
                    && !id.is_empty()
                {
                    let mut reference = json!({"providerID":provider,"id":id});
                    if let Some(v) = variant
                        && !m["variants"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|item| item["id"] == v))
                    {
                        return Err(
                            "OpenCode no longer offers this variant. Select Auto or another model."
                                .into(),
                        );
                    }
                    if let Some(variant) = variant.or_else(|| m["variant"].as_str()) {
                        reference["variant"] = json!(variant);
                    }
                    return Ok(reference);
                }
                tokio::time::sleep(Duration::from_millis(300)).await;
            }
        };
        timeout(Duration::from_secs(8), check).await.map_err(|_| {
            "No matching OpenCode model is available. Check authentication or choose a different model. Nothing was sent."
        })?
    }

    async fn session(&self, p: &Prompt, selected: &Value) -> Result<String> {
        if let Some(id) = &p.session {
            let path = format!("/session/{}", identifier(id)?);
            let info = self
                .request(
                    self.client
                        .get(format!("{}{path}", self.base))
                        .timeout(Duration::from_secs(20)),
                )
                .await?
                .json::<Value>()
                .await
                .map_err(|_| "Invalid OpenCode session")?;
            if info["data"]["location"]["directory"] != json!(p.directory) {
                return Err("OpenCode session belongs to a different directory.".into());
            }
            if info["data"]["model"] != *selected {
                self.post(&format!("{path}/model"), json!({"model":selected}))
                    .await?;
            }
            return Ok(id.clone());
        }
        let info = self
            .post(
                "/session",
                json!({"model":selected,"location":{"directory":p.directory}}),
            )
            .await?
            .json::<Value>()
            .await
            .map_err(|_| "OpenCode 2.5 session API unavailable")?;
        Ok(identifier(field(&info["data"], "id")?)?.into())
    }

    async fn chat(
        &self,
        mut p: Prompt,
        tx: &Events,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<()> {
        let mut body = json!({"text":p.text});
        if !p.images.is_empty() {
            let paths = std::mem::take(&mut p.images);
            body["files"] = tokio::task::spawn_blocking(move || image_parts(paths))
                .await
                .map_err(|_| "Image processing failed")??;
        }
        let selected = tokio::select! {
            biased;
            _=&mut cancel=>return Err("Stopped before sending.".into()),
            model=self.resolve_model(p.model.as_deref(),p.effort.as_deref())=>model?,
        };
        let id = tokio::select! {
            biased;
            _=&mut cancel=>return Err("Stopped before sending.".into()),
            id=self.session(&p,&selected)=>id?,
        };
        connected(tx, id.clone()).await?;
        let mut active = false;
        let result = tokio::select! {
            biased;
            _=cancel=>Err("OpenCode turn stopped.".to_owned()),
            result=self.stream(&id,body,tx,&mut active,&selected)=>result,
        };
        if active && let Err(error) = &result {
            let path = format!("/session/{id}/interrupt");
            let interrupt = self.post(&path, json!({}));
            if !matches!(timeout(Duration::from_secs(3), interrupt).await, Ok(Ok(_))) {
                return Err(format!("{} OpenCode did not confirm interruption.", error));
            }
        }
        result
    }

    async fn stream(
        &self,
        id: &str,
        body: Value,
        tx: &Events,
        active: &mut bool,
        selected: &Value,
    ) -> Result<()> {
        let mut response = timeout(
            Duration::from_secs(15),
            self.request(self.client.get(format!("{}/event", self.base))),
        )
        .await
        .map_err(|_| "OpenCode event connection timed out")??;
        if !response
            .headers()
            .get("content-type")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|s| s.starts_with("text/event-stream"))
        {
            return Err("Expected an OpenCode 2.5 event stream.".into());
        }
        *active = true;
        self.post(&format!("/session/{id}/prompt"), body).await?;
        let mut sse = Sse::default();
        let mut tools = HashMap::new();
        let mut called = HashMap::new();
        let mut streamed = std::collections::HashSet::new();
        while let Some(chunk) = timeout(Duration::from_secs(90), response.chunk())
            .await
            .map_err(|_| "OpenCode heartbeat timed out")?
            .map_err(|_| "OpenCode stream failed")?
        {
            for event in sse.feed(&chunk)? {
                let data = &event["data"];
                if data["sessionID"] != id {
                    continue;
                }
                let kind = field(&event, "type")?;
                if kind.starts_with("session.execution.") && kind != "session.execution.started" {
                    *active = false;
                }
                match kind {
                    "session.usage.updated" => {
                        let tokens = &data["tokens"];
                        if let (Some(input), Some(output)) =
                            (tokens["input"].as_u64(), tokens["output"].as_u64())
                        {
                            emit(
                                tx,
                                Event::Usage(helm_core::provider::Usage {
                                    input,
                                    output,
                                    cache_read: tokens["cache"]["read"]
                                        .as_u64()
                                        .unwrap_or_default(),
                                    cache_write: tokens["cache"]["write"]
                                        .as_u64()
                                        .unwrap_or_default(),
                                    context: None,
                                    cost_usd: data["cost"].as_f64(),
                                }),
                            )
                            .await?;
                        }
                    }
                    "session.text.delta" | "session.text.ended" => {
                        let key = (
                            field(data, "assistantMessageID")?.to_owned(),
                            data["ordinal"].as_u64(),
                        );
                        if kind.ends_with("delta") {
                            streamed.insert(key);
                            emit(tx, Event::Text(field(data, "delta")?.into())).await?;
                        } else if !streamed.remove(&key) {
                            emit(tx, Event::Text(field(data, "text")?.into())).await?;
                        }
                    }
                    "session.tool.input.started" => {
                        tools.insert(
                            field(data, "id")?.to_owned(),
                            ToolCall {
                                name: field(data, "name")?.to_owned(),
                                command: tool_command(data),
                            },
                        );
                    }
                    "session.tool.called" => {
                        let id = field(data, "id")?.to_owned();
                        if let Some(tool) = tools.get_mut(&id) {
                            tool.command = tool_command(data).or_else(|| tool.command.take());
                        }
                        if let Some(start) = event["created"].as_u64() {
                            called.insert(id, start);
                        }
                    }
                    "session.tool.success" | "session.tool.failed" => {
                        let duration_ms = called
                            .remove(field(data, "id")?)
                            .and_then(|start| event["created"].as_u64()?.checked_sub(start));
                        let tool = tools.remove(field(data, "id")?);
                        let summary = tool.map_or_else(
                            || "OpenCode tool".into(),
                            |tool| tool.command.unwrap_or(tool.name),
                        );
                        let output = data["content"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|v| v["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        emit(
                            tx,
                            Event::Tool {
                                duration_ms,
                                failed: kind == "session.tool.failed",
                                summary,
                                output: data["error"]["message"]
                                    .as_str()
                                    .map_or(output, String::from),
                                exit: None,
                            },
                        )
                        .await?;
                    }
                    "permission.asked" => {
                        let request = identifier(field(data, "id")?)?;
                        let details = format!(
                            "{}\n{}\n{}",
                            field(data, "action")?,
                            data["resources"],
                            data["message"].as_str().unwrap_or_default()
                        );
                        let decision = if approve(tx, details).await? {
                            "once"
                        } else {
                            "reject"
                        };
                        self.post(
                            &format!("/session/{id}/permission/{request}/reply"),
                            json!({"decision":decision}),
                        )
                        .await?;
                    }
                    "form.created" => {
                        return Err(
                            "OpenCode requested an interactive form that Helm cannot display yet."
                                .into(),
                        );
                    }
                    "session.execution.succeeded" => return Ok(()),
                    "session.execution.interrupted" => {
                        return Err("OpenCode interrupted the turn.".into());
                    }
                    "session.execution.failed" => {
                        return Err(execution_error(&data["error"], selected));
                    }
                    _ => {}
                }
            }
        }
        Err("OpenCode disconnected before completion.".into())
    }
}

// Network chunks can split a UTF-8 character, a line, or an entire SSE frame.
#[derive(Default)]
struct Sse {
    line: Vec<u8>,
    data: String,
}
impl Sse {
    fn feed(&mut self, chunk: &[u8]) -> Result<Vec<Value>> {
        let mut events = Vec::new();
        for &byte in chunk {
            if self.line.len() + self.data.len() > 16 * 1024 * 1024 {
                return Err("OpenCode event exceeded 16 MiB".into());
            }
            if byte != b'\n' {
                self.line.push(byte);
                continue;
            }
            let line = std::str::from_utf8(&self.line)
                .map_err(|_| "Invalid OpenCode event encoding")?
                .trim_end_matches('\r');
            if line.is_empty() && !self.data.is_empty() {
                events
                    .push(serde_json::from_str(&self.data).map_err(|_| "Invalid OpenCode event")?);
                self.data.clear();
            } else if let Some(data) = line.strip_prefix("data:") {
                self.data.push_str(data.trim_start());
                self.data.push('\n');
            }
            self.line.clear();
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests;
