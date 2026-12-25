use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

pub const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

pub fn sanitize_json_error(err: &serde_json::Error) -> String {
    // Avoid echoing message content; serde errors can include fragments.
    format!("Invalid Codex JSON-RPC message: {err}")
        .split(" at line")
        .next()
        .unwrap_or("Invalid Codex JSON-RPC message")
        .to_owned()
}

pub fn parse_message(line: &str) -> Result<Value, String> {
    if line.len() > MAX_LINE_BYTES {
        return Err(format!(
            "Codex message exceeded {MAX_LINE_BYTES} byte limit"
        ));
    }
    let value: Value = serde_json::from_str(line).map_err(|e| sanitize_json_error(&e))?;
    if !value.is_object() {
        return Err("Invalid Codex JSON-RPC message: expected object".into());
    }
    Ok(value)
}

pub async fn read_line_bounded<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<String, String> {
    let mut bytes = Vec::new();
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|_| "Failed reading Codex output".to_owned())?;
        if available.is_empty() {
            if bytes.is_empty() {
                return Err("Codex disconnected before completion".into());
            }
            break;
        }
        if let Some(newline) = available.iter().position(|byte| *byte == b'\n') {
            if bytes.len() + newline > MAX_LINE_BYTES {
                return Err(format!(
                    "Codex message exceeded {MAX_LINE_BYTES} byte limit"
                ));
            }
            bytes.extend_from_slice(&available[..newline]);
            reader.consume(newline + 1);
            break;
        }
        if bytes.len() + available.len() > MAX_LINE_BYTES {
            return Err(format!(
                "Codex message exceeded {MAX_LINE_BYTES} byte limit"
            ));
        }
        let consumed = available.len();
        bytes.extend_from_slice(available);
        reader.consume(consumed);
    }
    String::from_utf8(bytes).map_err(|_| "Invalid Codex JSON-RPC message: invalid UTF-8".into())
}
