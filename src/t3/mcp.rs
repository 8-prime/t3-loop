//! t3code client over its MCP endpoint (`/mcp`, Streamable HTTP transport).
//!
//! t3code publishes its orchestration surface as MCP tools (`t3_thread_launch`,
//! `t3_thread_read`, `t3_thread_organize`, …) protected by OAuth scopes
//! `orchestration:read` / `orchestration:operate`. Using that endpoint keeps
//! t3loop on the same contract the agents themselves use instead of private APIs.

use std::sync::{
    Arc, RwLock,
    atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, anyhow, bail};
use async_trait::async_trait;
use reqwest::{StatusCode, header};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use super::{LaunchRequest, OrganizeAction, Project, T3, T3Error, ThreadInfo};

const PROTOCOL_VERSION: &str = "2025-06-18";
const SESSION_HEADER: &str = "mcp-session-id";

/// Shared, swappable bearer credential (static config or obtained via OAuth).
#[derive(Clone, Default)]
pub struct Credential(Arc<RwLock<Option<String>>>);

impl Credential {
    pub fn new(token: Option<String>) -> Self {
        Self(Arc::new(RwLock::new(token)))
    }
    pub fn get(&self) -> Option<String> {
        self.0.read().ok().and_then(|g| g.clone())
    }
    pub fn set(&self, token: String) {
        if let Ok(mut g) = self.0.write() {
            *g = Some(token);
        }
    }
}

pub struct McpClient {
    http: reqwest::Client,
    endpoint: String,
    credential: Credential,
    session: Mutex<Option<String>>,
    next_id: AtomicU64,
}

enum RpcFailure {
    /// The server forgot our session; re-initialise and retry.
    SessionExpired,
    Other(anyhow::Error),
}

impl From<anyhow::Error> for RpcFailure {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(e)
    }
}

impl McpClient {
    pub fn new(base_url: &str, credential: Credential) -> Result<Self> {
        Ok(Self {
            http: reqwest::Client::builder()
                .user_agent(concat!("t3loop/", env!("CARGO_PKG_VERSION")))
                .timeout(std::time::Duration::from_secs(60))
                .build()?,
            endpoint: format!("{base_url}/mcp"),
            credential,
            session: Mutex::new(None),
            next_id: AtomicU64::new(1),
        })
    }

    /// Call a tool and return its JSON payload.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value> {
        let params = json!({ "name": name, "arguments": arguments });
        let result = self.request("tools/call", params).await?;
        decode_tool_result(name, result)
    }

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        let mut session = self.session.lock().await;
        for attempt in 0..2 {
            if session.is_none() {
                *session = Some(self.initialize().await?);
            }
            match self.rpc(method, params.clone(), session.as_deref()).await {
                Ok(v) => return Ok(v),
                Err(RpcFailure::SessionExpired) if attempt == 0 => {
                    tracing::debug!("mcp session expired; re-initialising");
                    *session = None;
                }
                Err(RpcFailure::SessionExpired) => bail!("mcp session repeatedly rejected"),
                Err(RpcFailure::Other(e)) => return Err(e),
            }
        }
        unreachable!()
    }

    async fn initialize(&self) -> Result<String> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "initialize",
            "params": {
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": { "name": "t3loop", "version": env!("CARGO_PKG_VERSION") }
            }
        });
        let resp = self.post(&body, None).await?;
        let session = resp
            .headers()
            .get(SESSION_HEADER)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
            // Stateless servers omit the header; an empty id means "no session".
            .unwrap_or_default();
        let status = resp.status();
        let msg = read_response(resp, id).await.map_err(|e| match e {
            RpcFailure::Other(e) => e,
            RpcFailure::SessionExpired => anyhow!("initialize rejected ({status})"),
        })?;
        if let Some(err) = msg.get("error") {
            bail!("mcp initialize failed: {err}");
        }
        let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let sid = (!session.is_empty()).then_some(session.as_str());
        let resp = self.post(&note, sid).await?;
        if !resp.status().is_success() {
            bail!("mcp initialized notification failed: {}", resp.status());
        }
        Ok(session)
    }

    async fn rpc(
        &self,
        method: &str,
        params: Value,
        session: Option<&str>,
    ) -> std::result::Result<Value, RpcFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let body = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let session = session.filter(|s| !s.is_empty());
        let resp = self.post(&body, session).await?;
        let msg = read_response(resp, id).await?;
        if let Some(err) = msg.get("error") {
            return Err(anyhow!("mcp {method} failed: {err}").into());
        }
        msg.get("result")
            .cloned()
            .ok_or_else(|| anyhow!("mcp {method}: response without result").into())
    }

    async fn post(&self, body: &Value, session: Option<&str>) -> Result<reqwest::Response> {
        let token = self.credential.get().ok_or(T3Error::NoCredential)?;
        let mut req = self
            .http
            .post(&self.endpoint)
            .bearer_auth(token)
            .header(header::ACCEPT, "application/json, text/event-stream")
            .json(body);
        if let Some(s) = session {
            req = req
                .header(SESSION_HEADER, s)
                .header("mcp-protocol-version", PROTOCOL_VERSION);
        }
        let resp = req
            .send()
            .await
            .with_context(|| format!("POST {}", self.endpoint))?;
        if matches!(
            resp.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Err(T3Error::Unauthorized.into());
        }
        Ok(resp)
    }
}

/// Read a JSON-RPC response that may arrive as plain JSON or as an SSE stream.
async fn read_response(resp: reqwest::Response, id: u64) -> std::result::Result<Value, RpcFailure> {
    let status = resp.status();
    if status == StatusCode::NOT_FOUND {
        return Err(RpcFailure::SessionExpired);
    }
    let is_sse = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|ct| ct.starts_with("text/event-stream"));
    let text = resp.text().await.context("reading mcp response")?;
    if !status.is_success() {
        if status == StatusCode::BAD_REQUEST && text.to_ascii_lowercase().contains("session") {
            return Err(RpcFailure::SessionExpired);
        }
        return Err(anyhow!("mcp http {status}: {}", truncate(&text, 500)).into());
    }
    let found = if is_sse {
        sse_messages(&text)
            .into_iter()
            .find(|m| m.get("id") == Some(&json!(id)))
    } else {
        Some(serde_json::from_str::<Value>(&text).context("decoding mcp response")?)
    };
    found.ok_or_else(|| anyhow!("mcp response did not contain reply to request {id}").into())
}

fn sse_messages(body: &str) -> Vec<Value> {
    let mut out = Vec::new();
    for event in body.split("\n\n").flat_map(|e| e.split("\r\n\r\n")) {
        let data: Vec<&str> = event
            .lines()
            .filter_map(|l| l.strip_prefix("data:"))
            .map(|l| l.strip_prefix(' ').unwrap_or(l))
            .collect();
        if data.is_empty() {
            continue;
        }
        if let Ok(v) = serde_json::from_str::<Value>(&data.join("\n")) {
            out.push(v);
        }
    }
    out
}

fn decode_tool_result(name: &str, result: Value) -> Result<Value> {
    let text = result
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|c| c.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if result.get("isError").and_then(Value::as_bool) == Some(true) {
        bail!(ToolError {
            tool: name.into(),
            message: text
        });
    }
    if let Some(structured) = result.get("structuredContent").filter(|v| !v.is_null()) {
        return Ok(structured.clone());
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::String(text)))
}

#[derive(Debug, thiserror::Error)]
#[error("t3code tool {tool} failed: {message}")]
pub struct ToolError {
    pub tool: String,
    pub message: String,
}

impl ToolError {
    fn is_not_found(&self) -> bool {
        let m = self.message.to_ascii_lowercase();
        m.contains("not found") || m.contains("not_found") || m.contains("does not exist")
    }
}

fn truncate(s: &str, n: usize) -> &str {
    match s.char_indices().nth(n) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Depth-first search for the first string value under `key`.
fn find_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    match v {
        Value::Object(m) => m
            .get(key)
            .and_then(Value::as_str)
            .or_else(|| m.values().find_map(|c| find_str(c, key))),
        Value::Array(a) => a.iter().find_map(|c| find_str(c, key)),
        _ => None,
    }
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key).and_then(Value::as_str).map(str::to_owned)
}

#[async_trait]
impl T3 for McpClient {
    async fn project(&self, project_id: &str) -> Result<Project> {
        let v = self
            .call_tool("t3_project_read", json!({ "projectId": project_id }))
            .await?;
        let p = v.get("project").unwrap_or(&v);
        Ok(Project {
            id: str_field(p, "id").unwrap_or_else(|| project_id.to_owned()),
            title: str_field(p, "title").unwrap_or_default(),
            workspace_root: str_field(p, "workspaceRoot")
                .ok_or_else(|| anyhow!("t3_project_read: no workspaceRoot in {v}"))?,
        })
    }

    async fn projects(&self) -> Result<Vec<Project>> {
        let mut out = Vec::new();
        let mut cursor: Option<Value> = None;
        // Bounded: t3code pages are 100 projects; 50 pages is far beyond any setup.
        for _ in 0..50 {
            let mut args = json!({ "limit": 100 });
            if let Some(c) = cursor.take() {
                args["cursor"] = c;
            }
            let v = self.call_tool("t3_project_list", args).await?;
            for p in v
                .get("projects")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let archived = !p.get("archivedAt").is_none_or(Value::is_null)
                    || !p.get("deletedAt").is_none_or(Value::is_null);
                if let (false, Some(id), Some(root)) =
                    (archived, str_field(p, "id"), str_field(p, "workspaceRoot"))
                {
                    out.push(Project {
                        id,
                        title: str_field(p, "title").unwrap_or_default(),
                        workspace_root: root,
                    });
                }
            }
            match v.get("nextCursor") {
                Some(c) if !c.is_null() => cursor = Some(c.clone()),
                _ => break,
            }
        }
        out.sort_by_key(|p| p.title.to_lowercase());
        Ok(out)
    }

    async fn launch_thread(&self, req: LaunchRequest) -> Result<String> {
        let mut args = json!({
            "projectId": req.project_id,
            "title": req.title,
            "message": req.message,
            "clientRequestId": req.client_request_id,
            "workspaceStrategy": { "type": "root" },
        });
        if let Some(m) = req.model_selection {
            args["modelSelection"] = m;
        }
        if let Some(r) = req.runtime_mode {
            args["runtimeMode"] = Value::String(r);
        }
        let v = self.call_tool("t3_thread_launch", args).await?;
        find_str(&v, "threadId")
            .map(str::to_owned)
            .ok_or_else(|| anyhow!("t3_thread_launch: no threadId in {v}"))
    }

    async fn thread(&self, thread_id: &str) -> Result<Option<ThreadInfo>> {
        let args = json!({
            "threadId": thread_id,
            "limit": 1,
            "maxCharsPerItem": 1,
            "runLimit": 1,
        });
        let v = match self.call_tool("t3_thread_read", args).await {
            Ok(v) => v,
            Err(e)
                if e.downcast_ref::<ToolError>()
                    .is_some_and(ToolError::is_not_found) =>
            {
                return Ok(None);
            }
            Err(e) => return Err(e),
        };
        let t = v
            .get("thread")
            .ok_or_else(|| anyhow!("t3_thread_read: no thread in response"))?;
        Ok(Some(ThreadInfo {
            id: str_field(t, "threadId").unwrap_or_else(|| thread_id.to_owned()),
            status: str_field(t, "status").unwrap_or_else(|| "unknown".into()),
            settled: t.get("settled").and_then(Value::as_bool).unwrap_or(false),
            archived: t.get("archived").and_then(Value::as_bool).unwrap_or(false),
            link: str_field(t, "link"),
            item_count: t
                .get("itemCount")
                .and_then(Value::as_u64)
                .and_then(|n| u32::try_from(n).ok()),
        }))
    }

    async fn organize(&self, thread_id: &str, action: OrganizeAction) -> Result<()> {
        self.call_tool(
            "t3_thread_organize",
            json!({ "threadId": thread_id, "action": action.as_str() }),
        )
        .await?;
        Ok(())
    }

    async fn send_message(&self, thread_id: &str, message: &str) -> Result<()> {
        self.call_tool(
            "t3_thread_send",
            json!({ "threadId": thread_id, "message": message, "mode": "auto" }),
        )
        .await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_sse_stream() {
        let body = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"method\":\"x\"}\n\n\
                    event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{}}\n\n";
        let msgs = sse_messages(body);
        assert_eq!(msgs.len(), 2);
        assert_eq!(msgs[1]["id"], 7);
    }

    #[test]
    fn decodes_text_json_payload() {
        let r = json!({ "content": [{ "type": "text", "text": "{\"a\":1}" }] });
        assert_eq!(decode_tool_result("t", r).unwrap(), json!({ "a": 1 }));
    }

    #[test]
    fn tool_error_is_reported() {
        let r =
            json!({ "isError": true, "content": [{ "type": "text", "text": "Thread not found" }] });
        let e = decode_tool_result("t3_thread_read", r).unwrap_err();
        assert!(e.downcast_ref::<ToolError>().unwrap().is_not_found());
    }

    #[test]
    fn finds_nested_thread_id() {
        let v = json!({ "thread": { "threadId": "abc" }, "link": "x" });
        assert_eq!(find_str(&v, "threadId"), Some("abc"));
    }
}
