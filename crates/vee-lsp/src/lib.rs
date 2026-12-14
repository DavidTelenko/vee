use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};

use anyhow::{Context, Result, anyhow};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use url::Url;
use vee_core::{Diagnostic, DiagnosticSeverity};

/// Optional LSP hover range (`start` inclusive, `end` exclusive) returned by `textDocument/hover`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HoverRange {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
}

impl HoverRange {
    /// Returns `true` if `(line, col)` falls within this hover range.
    #[inline]
    pub fn contains(&self, line: usize, col: usize) -> bool {
        let pos = (line, col);
        pos >= (self.start_line, self.start_col) && pos < (self.end_line, self.end_col)
    }
}

/// Structured LSP hover response containing Markdown/plaintext content and optional symbol range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverResponse {
    pub text: String,
    pub range: Option<HoverRange>,
}

/// Server-initiated events delivered to the editor's async event loop.
pub enum LspEvent {
    Diagnostics {
        path: PathBuf,
        version: Option<i64>,
        diagnostics: Vec<Diagnostic>,
    },
    ClientReady {
        language: String,
        client: Arc<LspClient>,
    },
    SpawnFailed {
        language: String,
        error: String,
    },
    LogMessage(String),
}

type PendingMap = Arc<StdMutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>;

/// Async JSON-RPC 2.0 Language Server Protocol client over stdio.
pub struct LspClient {
    pub language: String,
    next_id: AtomicI64,
    save_include_text: AtomicBool,
    document_formatting_provider: AtomicBool,
    outbound_tx: mpsc::UnboundedSender<String>,
    pending: PendingMap,
    uri_cache: StdRwLock<HashMap<PathBuf, Arc<str>>>,
}

impl LspClient {
    /// Spawns an external LSP server process and performs the `initialize` / `initialized` handshake.
    pub async fn spawn(
        language: impl Into<String>,
        command: &str,
        args: &[String],
        root_dir: &Path,
        events_tx: mpsc::UnboundedSender<LspEvent>,
    ) -> Result<Self> {
        let mut child = Command::new(command)
            .args(args)
            .current_dir(root_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("spawning LSP server `{command}`"))?;

        let stdin = child.stdin.take().ok_or_else(|| anyhow!("missing stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("missing stdout"))?;

        // Keep child alive in background task until process exits
        tokio::spawn(async move {
            let _ = child.wait().await;
        });

        let client = Self::from_streams(language, stdin, stdout, events_tx);
        client.initialize(root_dir).await?;
        Ok(client)
    }

    /// Creates an LSP client over arbitrary async streams (also used for in-process mock testing).
    pub fn from_streams<W, R>(
        language: impl Into<String>,
        mut writer: W,
        reader: R,
        events_tx: mpsc::UnboundedSender<LspEvent>,
    ) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncRead + Unpin + Send + 'static,
    {
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let pending: PendingMap = Arc::new(StdMutex::new(HashMap::new()));

        // Writer task (reuses a single framing buffer to avoid per-message format! allocations)
        tokio::spawn(async move {
            let mut frame_buf: Vec<u8> = Vec::with_capacity(512);
            while let Some(body) = outbound_rx.recv().await {
                frame_buf.clear();
                let _ = write!(frame_buf, "Content-Length: {}\r\n\r\n", body.len());
                frame_buf.extend_from_slice(body.as_bytes());
                if writer.write_all(&frame_buf).await.is_err() {
                    break;
                }
                let _ = writer.flush().await;
            }
        });

        // Reader task (reuses header and body buffers across messages)
        let pending_reader = pending.clone();
        let outbound_reply = outbound_tx.clone();
        tokio::spawn(async move {
            let mut buf_reader = BufReader::new(reader);
            let mut header_buf = String::with_capacity(64);
            let mut body_buf = Vec::with_capacity(4096);
            loop {
                let Ok(Some(msg)) =
                    read_lsp_message_buf(&mut buf_reader, &mut header_buf, &mut body_buf).await
                else {
                    break;
                };
                let has_method = msg.get("method").and_then(|v| v.as_str());
                let raw_id = msg.get("id");
                if let (Some(id_val), None) = (raw_id, has_method) {
                    if let Some(id) = id_val.as_i64() {
                        let tx = pending_reader
                            .lock()
                            .ok()
                            .and_then(|mut map| map.remove(&id));
                        if let Some(tx) = tx {
                            if let Some(err) = msg.get("error") {
                                let _ = tx.send(Err(anyhow!("LSP error: {err}")));
                            } else {
                                let _ =
                                    tx.send(Ok(msg.get("result").cloned().unwrap_or(Value::Null)));
                            }
                        }
                    }
                    continue;
                }
                if let (Some(id_val), Some(method)) = (raw_id, has_method) {
                    // Server-to-client request: respond so the server never stalls.
                    let result = match method {
                        "workspace/configuration" => {
                            let count = msg
                                .get("params")
                                .and_then(|p| p.get("items"))
                                .and_then(|i| i.as_array())
                                .map_or(0, |a| a.len());
                            Value::Array(vec![Value::Null; count])
                        }
                        _ => Value::Null,
                    };
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": id_val,
                        "result": result,
                    });
                    let _ = outbound_reply.send(reply.to_string());
                    continue;
                }
                if let Some(method) = has_method {
                    handle_notification(method, msg.get("params"), &events_tx);
                }
            }
        });

        Self {
            language: language.into(),
            next_id: AtomicI64::new(1),
            save_include_text: AtomicBool::new(false),
            document_formatting_provider: AtomicBool::new(false),
            outbound_tx,
            pending,
            uri_cache: StdRwLock::new(HashMap::new()),
        }
    }

    fn cached_uri(&self, path: &Path) -> Result<Arc<str>> {
        if let Ok(guard) = self.uri_cache.read()
            && let Some(uri) = guard.get(path)
        {
            return Ok(uri.clone());
        }
        let uri: Arc<str> = Arc::from(path_to_uri(path)?);
        if let Ok(mut guard) = self.uri_cache.write() {
            guard.insert(path.to_path_buf(), uri.clone());
        }
        Ok(uri)
    }

    pub async fn request(&self, method: &str, params: Value) -> Result<Value> {
        self.request_typed(method, &params).await
    }

    async fn request_typed<P: Serialize>(&self, method: &str, params: &P) -> Result<Value> {
        #[derive(Serialize)]
        struct RpcRequest<'a, P: Serialize> {
            jsonrpc: &'static str,
            id: i64,
            method: &'a str,
            params: &'a P,
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        if let Ok(mut map) = self.pending.lock() {
            map.insert(id, tx);
        }

        let body = serde_json::to_string(&RpcRequest {
            jsonrpc: "2.0",
            id,
            method,
            params,
        })?;
        self.outbound_tx
            .send(body)
            .map_err(|_| anyhow!("LSP writer channel closed"))?;

        rx.await.map_err(|_| anyhow!("LSP response dropped"))?
    }

    pub fn notify(&self, method: &str, params: Value) -> Result<()> {
        let payload = json!({
            "jsonrpc": "2.0",
            "method": method,
            "params": params,
        });
        self.outbound_tx
            .send(payload.to_string())
            .map_err(|_| anyhow!("LSP writer channel closed"))
    }

    pub async fn initialize(&self, root_dir: &Path) -> Result<Value> {
        let root_uri = path_to_uri(root_dir)?;
        let res = self
            .request(
                "initialize",
                json!({
                    "processId": std::process::id(),
                    "rootUri": root_uri,
                    "capabilities": {
                        "workspace": {
                            "didChangeWatchedFiles": { "dynamicRegistration": true }
                        },
                        "textDocument": {
                            "synchronization": {
                                "dynamicRegistration": false,
                                "willSave": false,
                                "willSaveWaitUntil": false,
                                "didSave": true
                            },
                            "hover": { "contentFormat": ["markdown", "plaintext"] },
                            "completion": { "completionItem": { "snippetSupport": false } },
                            "publishDiagnostics": { "versionSupport": true }
                        }
                    }
                }),
            )
            .await?;
        let include_text = res
            .get("capabilities")
            .and_then(|c| c.get("textDocumentSync"))
            .and_then(|sync| sync.get("save"))
            .and_then(|save| save.get("includeText"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.save_include_text.store(include_text, Ordering::Relaxed);
        let fmt_provider = res
            .get("capabilities")
            .and_then(|c| c.get("documentFormattingProvider"))
            .is_some_and(|v| v.as_bool().unwrap_or_else(|| v.is_object()));
        self.document_formatting_provider
            .store(fmt_provider, Ordering::Relaxed);
        self.notify("initialized", json!({}))?;
        Ok(res)
    }

    /// Returns whether the server advertised `documentFormattingProvider` during `initialize`.
    pub fn supports_formatting(&self) -> bool {
        self.document_formatting_provider.load(Ordering::Relaxed)
    }

    pub fn did_open(&self, path: &Path, language_id: &str, version: i32, text: &str) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "textDocument/didOpen",
            json!({
                "textDocument": {
                    "uri": uri,
                    "languageId": language_id,
                    "version": version,
                    "text": text
                }
            }),
        )
    }

    pub fn did_change(&self, path: &Path, version: i32, text: &str) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "textDocument/didChange",
            json!({
                "textDocument": { "uri": uri, "version": version },
                "contentChanges": [{ "text": text }]
            }),
        )
    }

    pub fn did_save(&self, path: &Path, text: Option<&str>) -> Result<()> {
        let uri = path_to_uri(path)?;
        let params = if self.save_include_text.load(Ordering::Relaxed) {
            if let Some(t) = text {
                json!({ "textDocument": { "uri": uri }, "text": t })
            } else {
                json!({ "textDocument": { "uri": uri } })
            }
        } else {
            json!({ "textDocument": { "uri": uri } })
        };
        self.notify("textDocument/didSave", params)
    }

    /// Notifies the language server of a watched-file change (`1` = Created, `2` = Changed, `3` = Deleted).
    pub fn did_change_watched_files(&self, path: &Path, change_type: u8) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "workspace/didChangeWatchedFiles",
            json!({
                "changes": [{ "uri": uri, "type": change_type }]
            }),
        )
    }

    pub fn did_close(&self, path: &Path) -> Result<()> {
        let uri = path_to_uri(path)?;
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": uri } }),
        )
    }

    pub async fn hover(&self, path: &Path, line: usize, col: usize) -> Result<Option<String>> {
        Ok(self.hover_detailed(path, line, col).await?.map(|h| h.text))
    }

    /// Sends `textDocument/hover` using cached URI + zero-Value typed JSON serialization,
    /// returning both the hover text and the optional symbol `range` for range-aware caching.
    pub async fn hover_detailed(
        &self,
        path: &Path,
        line: usize,
        col: usize,
    ) -> Result<Option<HoverResponse>> {
        #[derive(Serialize)]
        struct TextDocId<'a> {
            uri: &'a str,
        }
        #[derive(Serialize)]
        struct Pos {
            line: usize,
            character: usize,
        }
        #[derive(Serialize)]
        struct HoverParams<'a> {
            #[serde(rename = "textDocument")]
            text_document: TextDocId<'a>,
            position: Pos,
        }

        let uri = self.cached_uri(path)?;
        let res = self
            .request_typed(
                "textDocument/hover",
                &HoverParams {
                    text_document: TextDocId { uri: &uri },
                    position: Pos {
                        line,
                        character: col,
                    },
                },
            )
            .await?;
        if res.is_null() {
            return Ok(None);
        }
        let contents = res.get("contents");
        let text = match contents {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Object(o)) => o
                .get("value")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            Some(Value::Array(arr)) => arr
                .iter()
                .filter_map(|v| {
                    v.as_str()
                        .or_else(|| v.get("value").and_then(|x| x.as_str()))
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        if text.is_empty() {
            return Ok(None);
        }
        let range = res.get("range").and_then(|r| {
            let start = r.get("start")?;
            let end = r.get("end")?;
            Some(HoverRange {
                start_line: start.get("line")?.as_u64()? as usize,
                start_col: start.get("character")?.as_u64()? as usize,
                end_line: end.get("line")?.as_u64()? as usize,
                end_col: end.get("character")?.as_u64()? as usize,
            })
        });
        Ok(Some(HoverResponse { text, range }))
    }

    pub async fn goto_definition(
        &self,
        path: &Path,
        line: usize,
        col: usize,
    ) -> Result<Option<(PathBuf, usize, usize)>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/definition",
                json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": line, "character": col }
                }),
            )
            .await?;
        Ok(extract_locations(&res).into_iter().next())
    }

    pub async fn references(
        &self,
        path: &Path,
        line: usize,
        col: usize,
    ) -> Result<Vec<(PathBuf, usize, usize)>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/references",
                json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": line, "character": col },
                    "context": { "includeDeclaration": true }
                }),
            )
            .await?;
        Ok(extract_locations(&res))
    }

    pub async fn completion(
        &self,
        path: &Path,
        line: usize,
        col: usize,
    ) -> Result<Vec<(String, String)>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/completion",
                json!({
                    "textDocument": { "uri": uri },
                    "position": { "line": line, "character": col }
                }),
            )
            .await?;
        let items = if let Some(arr) = res.as_array() {
            arr.as_slice()
        } else if let Some(arr) = res.get("items").and_then(|v| v.as_array()) {
            arr.as_slice()
        } else {
            &[]
        };
        Ok(items
            .iter()
            .filter_map(|item| {
                let label = item.get("label")?.as_str()?.to_string();
                let detail = item
                    .get("detail")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                Some((label, detail))
            })
            .collect())
    }

    pub async fn document_symbols(&self, path: &Path) -> Result<Vec<(String, usize)>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/documentSymbol",
                json!({ "textDocument": { "uri": uri } }),
            )
            .await?;
        let mut out = Vec::new();
        if let Some(arr) = res.as_array() {
            for item in arr {
                if let Some(name) = item.get("name").and_then(|v| v.as_str()) {
                    let line = item
                        .get("selectionRange")
                        .or_else(|| item.get("range"))
                        .or_else(|| item.get("location").and_then(|l| l.get("range")))
                        .and_then(|r| r.get("start"))
                        .and_then(|s| s.get("line"))
                        .and_then(|l| l.as_u64())
                        .unwrap_or(0) as usize;
                    out.push((name.to_string(), line));
                }
            }
        }
        Ok(out)
    }

    pub async fn formatting(
        &self,
        path: &Path,
        tab_size: usize,
    ) -> Result<Vec<(usize, usize, usize, usize, String)>> {
        let uri = path_to_uri(path)?;
        let res = self
            .request(
                "textDocument/formatting",
                json!({
                    "textDocument": { "uri": uri },
                    "options": { "tabSize": tab_size, "insertSpaces": true }
                }),
            )
            .await?;
        let mut edits = Vec::new();
        if let Some(arr) = res.as_array() {
            for e in arr {
                let Some(range) = e.get("range") else {
                    continue;
                };
                let sl = range["start"]["line"].as_u64().unwrap_or(0) as usize;
                let sc = range["start"]["character"].as_u64().unwrap_or(0) as usize;
                let el = range["end"]["line"].as_u64().unwrap_or(0) as usize;
                let ec = range["end"]["character"].as_u64().unwrap_or(0) as usize;
                let new_text = e["newText"].as_str().unwrap_or("").to_string();
                edits.push((sl, sc, el, ec, new_text));
            }
        }
        Ok(edits)
    }
}

fn path_to_uri(path: &Path) -> Result<String> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    Url::from_file_path(&abs)
        .map(|u| u.to_string())
        .map_err(|_| anyhow!("cannot convert path to file URI: {}", abs.display()))
}

fn uri_to_path(uri: &str) -> Option<PathBuf> {
    Url::parse(uri).ok()?.to_file_path().ok()
}

fn extract_locations(val: &Value) -> Vec<(PathBuf, usize, usize)> {
    let mut out = Vec::new();
    let push_one = |obj: &Value, out: &mut Vec<(PathBuf, usize, usize)>| {
        let uri = obj
            .get("uri")
            .or_else(|| obj.get("targetUri"))
            .and_then(|v| v.as_str());
        let range = obj
            .get("range")
            .or_else(|| obj.get("targetSelectionRange"))
            .or_else(|| obj.get("targetRange"));
        if let (Some(u), Some(r)) = (uri, range) {
            if let Some(path) = uri_to_path(u) {
                let line = r["start"]["line"].as_u64().unwrap_or(0) as usize;
                let col = r["start"]["character"].as_u64().unwrap_or(0) as usize;
                out.push((path, line, col));
            }
        }
    };
    if let Some(arr) = val.as_array() {
        for item in arr {
            push_one(item, &mut out);
        }
    } else if val.is_object() {
        push_one(val, &mut out);
    }
    out
}

fn handle_notification(
    method: &str,
    params: Option<&Value>,
    events_tx: &mpsc::UnboundedSender<LspEvent>,
) {
    if method == "textDocument/publishDiagnostics" {
        if let Some(p) = params {
            let Some(uri) = p.get("uri").and_then(|v| v.as_str()) else {
                return;
            };
            let Some(path) = uri_to_path(uri) else {
                return;
            };
            let mut diags = Vec::new();
            if let Some(arr) = p.get("diagnostics").and_then(|v| v.as_array()) {
                for d in arr {
                    let severity = match d.get("severity").and_then(|v| v.as_u64()) {
                        Some(1) => DiagnosticSeverity::Error,
                        Some(2) => DiagnosticSeverity::Warning,
                        Some(3) => DiagnosticSeverity::Info,
                        _ => DiagnosticSeverity::Hint,
                    };
                    let range = &d["range"];
                    let code = d.get("code").and_then(|v| {
                        v.as_str()
                            .map(String::from)
                            .or_else(|| v.as_i64().map(|n| n.to_string()))
                    });
                    diags.push(Diagnostic {
                        line: range["start"]["line"].as_u64().unwrap_or(0) as usize,
                        col: range["start"]["character"].as_u64().unwrap_or(0) as usize,
                        end_line: range["end"]["line"].as_u64().unwrap_or(0) as usize,
                        end_col: range["end"]["character"].as_u64().unwrap_or(0) as usize,
                        severity,
                        message: d["message"].as_str().unwrap_or("").to_string(),
                        source: d.get("source").and_then(|v| v.as_str()).map(String::from),
                        code,
                    });
                }
            }
            let version = p.get("version").and_then(|v| v.as_i64());
            let _ = events_tx.send(LspEvent::Diagnostics {
                path,
                version,
                diagnostics: diags,
            });
        }
    } else if method == "window/logMessage" || method == "window/showMessage" {
        if let Some(msg) = params.and_then(|p| p.get("message")).and_then(|v| v.as_str()) {
            let _ = events_tx.send(LspEvent::LogMessage(msg.to_string()));
        }
    }
}

#[cfg(test)]
async fn read_lsp_message<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
) -> Result<Option<Value>> {
    let mut header = String::new();
    let mut body = Vec::new();
    read_lsp_message_buf(reader, &mut header, &mut body).await
}

async fn read_lsp_message_buf<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    header: &mut String,
    body: &mut Vec<u8>,
) -> Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    loop {
        header.clear();
        let n = reader.read_line(header).await?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = header.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
            content_length = rest.trim().parse::<usize>().ok();
        }
    }
    let len = content_length.ok_or_else(|| anyhow!("missing Content-Length header"))?;
    body.resize(len, 0);
    reader.read_exact(body).await?;
    let val: Value = serde_json::from_slice(body)?;
    Ok(Some(val))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn mock_lsp_initialize_hover_and_diagnostics() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);

        // Mock LSP server task
        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            while let Ok(Some(msg)) = read_lsp_message(&mut reader).await {
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").and_then(|v| v.as_i64());
                match method {
                    "initialize" => {
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": { "capabilities": { "hoverProvider": true } }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "textDocument/hover" => {
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": { "contents": { "kind": "markdown", "value": "fn main()" } }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();

                        // Also push a diagnostic notification
                        let notif = json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": "file:///tmp/test.rs",
                                "diagnostics": [{
                                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 4 } },
                                    "severity": 1,
                                    "message": "unused variable"
                                }]
                            }
                        })
                        .to_string();
                        let framed_n = format!("Content-Length: {}\r\n\r\n{}", notif.len(), notif);
                        s_write.write_all(framed_n.as_bytes()).await.unwrap();
                    }
                    _ => {}
                }
            }
        });

        let (tx, mut rx) = mpsc::unbounded_channel();
        let client = LspClient::from_streams("rust", c_write, c_read, tx);
        client.initialize(Path::new("/tmp")).await.unwrap();

        let hover = client
            .hover(Path::new("/tmp/test.rs"), 0, 0)
            .await
            .unwrap();
        assert_eq!(hover.as_deref(), Some("fn main()"));

        let ev = rx.recv().await.unwrap();
        match ev {
            LspEvent::Diagnostics {
                diagnostics,
                version,
                ..
            } => {
                assert_eq!(version, None);
                assert_eq!(diagnostics.len(), 1);
                assert_eq!(diagnostics[0].message, "unused variable");
            }
            _ => panic!("expected diagnostics event"),
        }
    }

    #[tokio::test]
    async fn mock_lsp_did_save_clears_diagnostics_and_replies_to_server_requests() {
        let (client_io, server_io) = tokio::io::duplex(16384);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);

        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            let mut got_config_reply = false;
            while let Ok(Some(msg)) = read_lsp_message(&mut reader).await {
                if msg.get("method").is_none() && msg.get("id") == Some(&json!(99)) {
                    assert_eq!(msg.get("result"), Some(&json!([null, null])));
                    got_config_reply = true;
                    continue;
                }
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").and_then(|v| v.as_i64());
                match method {
                    "initialize" => {
                        let did_save_cap = msg["params"]["capabilities"]["textDocument"]
                            ["synchronization"]["didSave"]
                            .as_bool();
                        assert_eq!(did_save_cap, Some(true));
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": {
                                "capabilities": {
                                    "textDocumentSync": {
                                        "openClose": true,
                                        "change": 1,
                                        "save": { "includeText": true }
                                    }
                                }
                            }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "initialized" => {
                        // Send a server->client workspace/configuration request
                        let req = json!({
                            "jsonrpc": "2.0",
                            "id": 99,
                            "method": "workspace/configuration",
                            "params": { "items": [{ "section": "rust-analyzer" }, { "section": "check" }] }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", req.len(), req);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "textDocument/didOpen" => {
                        let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap();
                        let notif = json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": uri,
                                "version": 0,
                                "diagnostics": [{
                                    "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                                    "severity": 1,
                                    "message": "expected `;`"
                                }]
                            }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", notif.len(), notif);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "textDocument/didSave" => {
                        assert!(got_config_reply, "client should reply to server requests");
                        assert_eq!(
                            msg["params"]["text"].as_str(),
                            Some("fn main() {}\n"),
                            "didSave should include text when server sets includeText: true"
                        );
                        let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap();
                        let notif = json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": uri,
                                "version": 1,
                                "diagnostics": []
                            }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", notif.len(), notif);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    _ => {}
                }
            }
        });

        let (tx, mut rx) = mpsc::unbounded_channel();
        let client = LspClient::from_streams("rust", c_write, c_read, tx);
        client.initialize(Path::new("/tmp")).await.unwrap();
        client
            .did_open(Path::new("/tmp/fix.rs"), "rust", 0, "fn main() {")
            .unwrap();

        match rx.recv().await.unwrap() {
            LspEvent::Diagnostics {
                diagnostics,
                version,
                ..
            } => {
                assert_eq!(version, Some(0));
                assert_eq!(diagnostics.len(), 1);
            }
            _ => panic!("expected initial error diagnostic"),
        }

        client
            .did_change(Path::new("/tmp/fix.rs"), 1, "fn main() {}\n")
            .unwrap();
        client
            .did_save(Path::new("/tmp/fix.rs"), Some("fn main() {}\n"))
            .unwrap();
        client
            .did_change_watched_files(Path::new("/tmp/fix.rs"), 2)
            .unwrap();

        match rx.recv().await.unwrap() {
            LspEvent::Diagnostics {
                diagnostics,
                version,
                ..
            } => {
                assert_eq!(version, Some(1));
                assert!(diagnostics.is_empty(), "diagnostics should clear on save");
            }
            _ => panic!("expected cleared diagnostics after save"),
        }
    }
}
