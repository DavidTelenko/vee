use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};

use anyhow::{Result, anyhow};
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

/// A single LSP `TextEdit` with 0-based lines and UTF-16 character columns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspTextEdit {
    pub start_line: usize,
    pub start_col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub new_text: String,
}

/// File-level resource operations inside an LSP `WorkspaceEdit.documentChanges`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceOp {
    Create {
        path: PathBuf,
        overwrite: bool,
    },
    Rename {
        old_path: PathBuf,
        new_path: PathBuf,
        overwrite: bool,
    },
    Delete {
        path: PathBuf,
        recursive: bool,
    },
}

/// Parsed LSP `WorkspaceEdit` supporting both `changes` and `documentChanges`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceEdit {
    pub file_edits: Vec<(PathBuf, Vec<LspTextEdit>)>,
    pub resource_ops: Vec<ResourceOp>,
}

/// Result of `textDocument/prepareRename`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrepareRenameResult {
    pub range: Option<HoverRange>,
    pub placeholder: Option<String>,
}

/// LSP 3.17 `CompletionItemKind` (values 1..=25).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LspCompletionKind {
    Text,
    Method,
    Function,
    Constructor,
    Field,
    Variable,
    Class,
    Interface,
    Module,
    Property,
    Unit,
    Value,
    Enum,
    Keyword,
    Snippet,
    Color,
    File,
    Reference,
    Folder,
    EnumMember,
    Constant,
    Struct,
    Event,
    Operator,
    TypeParameter,
}

impl LspCompletionKind {
    pub fn from_lsp_code(code: u64) -> Option<Self> {
        match code {
            1 => Some(Self::Text),
            2 => Some(Self::Method),
            3 => Some(Self::Function),
            4 => Some(Self::Constructor),
            5 => Some(Self::Field),
            6 => Some(Self::Variable),
            7 => Some(Self::Class),
            8 => Some(Self::Interface),
            9 => Some(Self::Module),
            10 => Some(Self::Property),
            11 => Some(Self::Unit),
            12 => Some(Self::Value),
            13 => Some(Self::Enum),
            14 => Some(Self::Keyword),
            15 => Some(Self::Snippet),
            16 => Some(Self::Color),
            17 => Some(Self::File),
            18 => Some(Self::Reference),
            19 => Some(Self::Folder),
            20 => Some(Self::EnumMember),
            21 => Some(Self::Constant),
            22 => Some(Self::Struct),
            23 => Some(Self::Event),
            24 => Some(Self::Operator),
            25 => Some(Self::TypeParameter),
            _ => None,
        }
    }
}

/// A single item returned by `textDocument/completion`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspCompletionItem {
    pub label: String,
    pub detail: String,
    pub kind: Option<LspCompletionKind>,
    pub insert_text: Option<String>,
}

/// Parses an LSP `textDocument/completion` response (`CompletionItem[] | CompletionList | null`).
pub fn parse_completion_items(res: &Value) -> Vec<LspCompletionItem> {
    let items = if let Some(arr) = res.as_array() {
        arr.as_slice()
    } else if let Some(arr) = res.get("items").and_then(|v| v.as_array()) {
        arr.as_slice()
    } else {
        &[]
    };
    items
        .iter()
        .filter_map(|item| {
            let label = item.get("label")?.as_str()?.to_string();
            let detail = item
                .get("detail")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let kind = item
                .get("kind")
                .and_then(|v| v.as_u64())
                .and_then(LspCompletionKind::from_lsp_code);
            let insert_text = item
                .get("insertText")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            Some(LspCompletionItem {
                label,
                detail,
                kind,
                insert_text,
            })
        })
        .collect()
}

/// A single item returned by `textDocument/codeAction`.
#[derive(Debug, Clone)]
pub struct CodeActionItem {
    pub title: String,
    pub kind: Option<String>,
    pub is_preferred: bool,
    pub edit: Option<WorkspaceEdit>,
    pub command: Option<(String, Vec<Value>)>,
    pub raw: Value,
}

/// Result of an LSP 3.17 `textDocument/diagnostic` pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PullDiagnosticsResult {
    Full {
        items: Vec<Diagnostic>,
        result_id: Option<String>,
    },
    Unchanged {
        result_id: Option<String>,
    },
}

/// A single `ColorInformation` item returned by LSP `textDocument/documentColor`
/// (0-based lines and LSP UTF-16 character columns, RGBA channels scaled to `0..=255`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LspDocumentColor {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Parses an LSP `textDocument/documentColor` response (`ColorInformation[] | null`).
pub fn parse_document_colors(res: &Value) -> Vec<LspDocumentColor> {
    let Some(arr) = res.as_array() else {
        return Vec::new();
    };
    let channel = |v: Option<&Value>, default: u8| -> u8 {
        match v.and_then(|x| x.as_f64()) {
            Some(f) if f.is_finite() => (f.clamp(0.0, 1.0) * 255.0).round() as u8,
            _ => default,
        }
    };
    arr.iter()
        .filter_map(|item| {
            let range = item.get("range")?;
            let start = range.get("start")?;
            let end = range.get("end")?;
            let color = item.get("color")?;
            let line = start.get("line")?.as_u64()? as usize;
            let col = start.get("character")?.as_u64()? as usize;
            let end_line = end.get("line")?.as_u64()? as usize;
            let end_col = end.get("character")?.as_u64()? as usize;
            let r = channel(color.get("red"), 0);
            let g = channel(color.get("green"), 0);
            let b = channel(color.get("blue"), 0);
            let a = channel(color.get("alpha"), 255);
            Some(LspDocumentColor {
                line,
                col,
                end_line,
                end_col,
                r,
                g,
                b,
                a,
            })
        })
        .collect()
}

/// Normalizes a project root directory path for stable client-key matching (resolves symlinks
/// when the path exists on disk; preserves empty paths for unit/mock clients).
pub fn normalize_root_dir(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        PathBuf::new()
    } else {
        std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
    }
}

/// Unique identity of a running LSP client instance: logical `server_id` scoped to its `root_dir`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LspClientKey {
    pub server_id: String,
    pub root_dir: PathBuf,
}

impl LspClientKey {
    pub fn new(server_id: impl Into<String>, root_dir: impl Into<PathBuf>) -> Self {
        Self {
            server_id: server_id.into(),
            root_dir: normalize_root_dir(&root_dir.into()),
        }
    }
}

/// Server-initiated events delivered to the editor's async event loop.
pub enum LspEvent {
    Diagnostics {
        server: String,
        root_dir: PathBuf,
        path: PathBuf,
        version: Option<i64>,
        diagnostics: Vec<Diagnostic>,
    },
    DiagnosticRefresh {
        server: String,
        root_dir: PathBuf,
    },
    DocumentColors {
        server: String,
        root_dir: PathBuf,
        path: PathBuf,
        version: Option<i64>,
        colors: Vec<LspDocumentColor>,
    },
    ApplyEdit {
        label: Option<String>,
        edit: WorkspaceEdit,
    },
    ClientReady {
        server: String,
        root_dir: PathBuf,
        language: String,
        client: Arc<LspClient>,
    },
    SpawnFailed {
        server: String,
        root_dir: PathBuf,
        language: String,
        error: String,
    },
    LogMessage(String),
}

type PendingMap = Arc<StdMutex<HashMap<i64, oneshot::Sender<Result<Value>>>>>;

/// Async JSON-RPC 2.0 Language Server Protocol client over stdio.
pub struct LspClient {
    pub server_id: String,
    pub language: String,
    pub root_dir: PathBuf,
    next_id: AtomicI64,
    save_include_text: AtomicBool,
    document_formatting_provider: AtomicBool,
    diagnostic_provider: AtomicBool,
    color_provider: AtomicBool,
    rename_provider: AtomicBool,
    rename_prepare_provider: AtomicBool,
    code_action_provider: AtomicBool,
    code_action_resolve_provider: AtomicBool,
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
        let lang = language.into();
        Self::spawn_named(lang.clone(), lang, command, args, root_dir, events_tx).await
    }

    /// Spawns an external LSP server process tagged with an explicit `server_id`.
    pub async fn spawn_named(
        server_id: impl Into<String>,
        language: impl Into<String>,
        command: &str,
        args: &[String],
        root_dir: &Path,
        events_tx: mpsc::UnboundedSender<LspEvent>,
    ) -> Result<Self> {
        let server_id = server_id.into();
        let language = language.into();
        tracing::info!(
            target: "vee_lsp",
            server = %server_id,
            language = %language,
            command = %command,
            args = ?args,
            root = %root_dir.display(),
            "spawning LSP server"
        );
        let mut child = Command::new(command)
            .args(args)
            .current_dir(root_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                tracing::error!(
                    target: "vee_lsp",
                    server = %server_id,
                    command = %command,
                    error = %e,
                    "failed to spawn LSP server"
                );
                anyhow!("spawning LSP server `{command}`: {e}")
            })?;

        let stdin = child.stdin.take().ok_or_else(|| anyhow!("missing stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("missing stdout"))?;

        if let Some(stderr) = child.stderr.take() {
            let stderr_server = server_id.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    let trimmed = line.trim_end();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let msg: &str = if trimmed.len() > 1024 {
                        &trimmed[..trimmed.floor_char_boundary(1024)]
                    } else {
                        trimmed
                    };
                    tracing::warn!(target: "vee_lsp::stderr", server = %stderr_server, "{msg}");
                }
            });
        }

        // Keep child alive in background task until process exits
        let exit_server = server_id.clone();
        tokio::spawn(async move {
            match child.wait().await {
                Ok(status) if status.success() => {
                    tracing::debug!(target: "vee_lsp", server = %exit_server, "LSP server exited cleanly");
                }
                Ok(status) => {
                    tracing::warn!(
                        target: "vee_lsp",
                        server = %exit_server,
                        code = ?status.code(),
                        "LSP server exited with non-zero status"
                    );
                }
                Err(e) => {
                    tracing::warn!(
                        target: "vee_lsp",
                        server = %exit_server,
                        error = %e,
                        "error waiting for LSP server process"
                    );
                }
            }
        });

        let normalized_root = normalize_root_dir(root_dir);
        let client = Self::from_streams_with_root(
            server_id.clone(),
            language,
            normalized_root.clone(),
            stdin,
            stdout,
            events_tx,
        );
        if let Err(e) = client.initialize(&normalized_root).await {
            tracing::error!(
                target: "vee_lsp",
                server = %server_id,
                error = %e,
                "LSP initialize handshake failed"
            );
            return Err(e);
        }
        tracing::info!(target: "vee_lsp", server = %server_id, root = %normalized_root.display(), "LSP server initialized");
        Ok(client)
    }

    /// Returns the `(server_id, root_dir)` key uniquely identifying this LSP client instance.
    pub fn key(&self) -> LspClientKey {
        LspClientKey {
            server_id: self.server_id.clone(),
            root_dir: self.root_dir.clone(),
        }
    }

    /// Creates an LSP client over arbitrary async streams (also used for in-process mock testing).
    pub fn from_streams<W, R>(
        language: impl Into<String>,
        writer: W,
        reader: R,
        events_tx: mpsc::UnboundedSender<LspEvent>,
    ) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncRead + Unpin + Send + 'static,
    {
        let lang = language.into();
        Self::from_streams_with_root(
            lang.clone(),
            lang,
            PathBuf::new(),
            writer,
            reader,
            events_tx,
        )
    }

    /// Creates an LSP client over arbitrary async streams tagged with an explicit `server_id`.
    pub fn from_streams_named<W, R>(
        server_id: impl Into<String>,
        language: impl Into<String>,
        writer: W,
        reader: R,
        events_tx: mpsc::UnboundedSender<LspEvent>,
    ) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncRead + Unpin + Send + 'static,
    {
        Self::from_streams_with_root(
            server_id,
            language,
            PathBuf::new(),
            writer,
            reader,
            events_tx,
        )
    }

    /// Creates an LSP client over arbitrary async streams tagged with `server_id` and `root_dir`.
    pub fn from_streams_with_root<W, R>(
        server_id: impl Into<String>,
        language: impl Into<String>,
        root_dir: impl Into<PathBuf>,
        mut writer: W,
        reader: R,
        events_tx: mpsc::UnboundedSender<LspEvent>,
    ) -> Self
    where
        W: AsyncWrite + Unpin + Send + 'static,
        R: AsyncRead + Unpin + Send + 'static,
    {
        let server_id = server_id.into();
        let root_dir = normalize_root_dir(&root_dir.into());
        let (outbound_tx, mut outbound_rx) = mpsc::unbounded_channel::<String>();
        let pending: PendingMap = Arc::new(StdMutex::new(HashMap::new()));

        // Writer task (reuses a single framing buffer to avoid per-message format! allocations)
        let writer_server_id = server_id.clone();
        tokio::spawn(async move {
            let mut frame_buf: Vec<u8> = Vec::with_capacity(512);
            while let Some(body) = outbound_rx.recv().await {
                frame_buf.clear();
                let _ = write!(frame_buf, "Content-Length: {}\r\n\r\n", body.len());
                frame_buf.extend_from_slice(body.as_bytes());
                if let Err(e) = writer.write_all(&frame_buf).await {
                    tracing::warn!(
                        target: "vee_lsp",
                        server = %writer_server_id,
                        error = %e,
                        "LSP stdin write failed"
                    );
                    break;
                }
                if let Err(e) = writer.flush().await {
                    tracing::warn!(
                        target: "vee_lsp",
                        server = %writer_server_id,
                        error = %e,
                        "LSP stdin flush failed"
                    );
                    break;
                }
            }
        });

        // Reader task (reuses header and body buffers across messages)
        let pending_reader = pending.clone();
        let outbound_reply = outbound_tx.clone();
        let reader_server_id = server_id.clone();
        let reader_root_dir = root_dir.clone();
        tokio::spawn(async move {
            let mut buf_reader = BufReader::new(reader);
            let mut header_buf = String::with_capacity(64);
            let mut body_buf = Vec::with_capacity(4096);
            loop {
                let msg = match read_lsp_message_buf(
                    &mut buf_reader,
                    &mut header_buf,
                    &mut body_buf,
                )
                .await
                {
                    Ok(Some(msg)) => msg,
                    Ok(None) => {
                        tracing::debug!(target: "vee_lsp", server = %reader_server_id, "LSP stdout closed (EOF)");
                        break;
                    }
                    Err(e) => {
                        tracing::warn!(
                            target: "vee_lsp",
                            server = %reader_server_id,
                            error = %e,
                            "LSP message read/parse error; closing reader"
                        );
                        break;
                    }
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
                                tracing::warn!(
                                    target: "vee_lsp",
                                    server = %reader_server_id,
                                    request_id = id,
                                    error = %err,
                                    "LSP returned RPC error"
                                );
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
                        "workspace/applyEdit" => {
                            let applied = msg
                                .get("params")
                                .and_then(|p| p.get("edit"))
                                .and_then(parse_workspace_edit)
                                .is_some_and(|edit| {
                                    let label = msg
                                        .get("params")
                                        .and_then(|p| p.get("label"))
                                        .and_then(|v| v.as_str())
                                        .map(String::from);
                                    events_tx.send(LspEvent::ApplyEdit { label, edit }).is_ok()
                                });
                            json!({ "applied": applied })
                        }
                        "workspace/diagnostic/refresh" => {
                            let _ = events_tx.send(LspEvent::DiagnosticRefresh {
                                server: reader_server_id.clone(),
                                root_dir: reader_root_dir.clone(),
                            });
                            Value::Null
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
                    handle_notification(
                        &reader_server_id,
                        &reader_root_dir,
                        method,
                        msg.get("params"),
                        &events_tx,
                    );
                }
            }
        });

        Self {
            server_id,
            language: language.into(),
            root_dir,
            next_id: AtomicI64::new(1),
            save_include_text: AtomicBool::new(false),
            document_formatting_provider: AtomicBool::new(false),
            diagnostic_provider: AtomicBool::new(false),
            color_provider: AtomicBool::new(false),
            rename_provider: AtomicBool::new(false),
            rename_prepare_provider: AtomicBool::new(false),
            code_action_provider: AtomicBool::new(false),
            code_action_resolve_provider: AtomicBool::new(false),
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
        let folder_name = root_dir
            .file_name()
            .and_then(|n| n.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("workspace");
        let res = self
            .request(
                "initialize",
                json!({
                    "processId": std::process::id(),
                    "rootUri": root_uri,
                    "workspaceFolders": [{
                        "uri": root_uri,
                        "name": folder_name
                    }],
                    "capabilities": {
                        "workspace": {
                            "applyEdit": true,
                            "workspaceEdit": {
                                "documentChanges": true,
                                "resourceOperations": ["create", "rename", "delete"]
                            },
                            "didChangeWatchedFiles": { "dynamicRegistration": true },
                            "diagnostic": { "refreshSupport": true }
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
                            "publishDiagnostics": { "versionSupport": true },
                            "diagnostic": {
                                "dynamicRegistration": false,
                                "relatedDocumentSupport": false
                            },
                            "colorProvider": {
                                "dynamicRegistration": false
                            },
                            "rename": {
                                "dynamicRegistration": false,
                                "prepareSupport": true
                            },
                            "codeAction": {
                                "dynamicRegistration": false,
                                "isPreferredSupport": true,
                                "resolveSupport": { "properties": ["edit"] },
                                "codeActionLiteralSupport": {
                                    "codeActionKind": {
                                        "valueSet": [
                                            "",
                                            "quickfix",
                                            "refactor",
                                            "refactor.extract",
                                            "refactor.inline",
                                            "refactor.rewrite",
                                            "source",
                                            "source.organizeImports"
                                        ]
                                    }
                                }
                            }
                        }
                    }
                }),
            )
            .await?;
        let caps = res.get("capabilities");
        let include_text = caps
            .and_then(|c| c.get("textDocumentSync"))
            .and_then(|sync| sync.get("save"))
            .and_then(|save| save.get("includeText"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.save_include_text
            .store(include_text, Ordering::Relaxed);
        let fmt_provider = caps
            .and_then(|c| c.get("documentFormattingProvider"))
            .is_some_and(|v| v.as_bool().unwrap_or_else(|| v.is_object()));
        self.document_formatting_provider
            .store(fmt_provider, Ordering::Relaxed);
        let diag_provider = caps
            .and_then(|c| c.get("diagnosticProvider"))
            .is_some_and(|v| v.as_bool().unwrap_or_else(|| v.is_object()));
        self.diagnostic_provider
            .store(diag_provider, Ordering::Relaxed);
        let color_provider = caps
            .and_then(|c| c.get("colorProvider"))
            .is_some_and(|v| v.as_bool().unwrap_or_else(|| v.is_object()));
        self.color_provider.store(color_provider, Ordering::Relaxed);
        let rename_cap = caps.and_then(|c| c.get("renameProvider"));
        let rename_provider =
            rename_cap.is_some_and(|v| v.as_bool().unwrap_or_else(|| v.is_object()));
        let rename_prepare = rename_cap
            .and_then(|v| v.get("prepareProvider"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.rename_provider
            .store(rename_provider, Ordering::Relaxed);
        self.rename_prepare_provider
            .store(rename_prepare, Ordering::Relaxed);
        let ca_cap = caps.and_then(|c| c.get("codeActionProvider"));
        let ca_provider = ca_cap.is_some_and(|v| v.as_bool().unwrap_or_else(|| v.is_object()));
        let ca_resolve = ca_cap
            .and_then(|v| v.get("resolveProvider"))
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        self.code_action_provider
            .store(ca_provider, Ordering::Relaxed);
        self.code_action_resolve_provider
            .store(ca_resolve, Ordering::Relaxed);
        self.notify("initialized", json!({}))?;
        Ok(res)
    }

    /// Returns whether the server advertised `documentFormattingProvider` during `initialize`.
    pub fn supports_formatting(&self) -> bool {
        self.document_formatting_provider.load(Ordering::Relaxed)
    }

    /// Returns whether the server advertised LSP 3.17 `diagnosticProvider` (pull diagnostics).
    pub fn supports_pull_diagnostics(&self) -> bool {
        self.diagnostic_provider.load(Ordering::Relaxed)
    }

    /// Sends LSP 3.17 `textDocument/diagnostic` (pull diagnostics) for `path`.
    pub async fn pull_diagnostics(
        &self,
        path: &Path,
        previous_result_id: Option<&str>,
    ) -> Result<PullDiagnosticsResult> {
        let uri = self.cached_uri(path)?;
        let mut params = json!({
            "textDocument": { "uri": uri.as_ref() }
        });
        if let Some(prev) = previous_result_id {
            params["previousResultId"] = json!(prev);
        }
        let res = self.request("textDocument/diagnostic", params).await?;
        let result_id = res
            .get("resultId")
            .and_then(|v| v.as_str())
            .map(String::from);
        if res.get("kind").and_then(|v| v.as_str()) == Some("unchanged") {
            return Ok(PullDiagnosticsResult::Unchanged { result_id });
        }
        let items = res
            .get("items")
            .and_then(|v| v.as_array())
            .map(|arr| parse_lsp_diagnostics(arr))
            .unwrap_or_default();
        Ok(PullDiagnosticsResult::Full { items, result_id })
    }

    /// Returns whether the server advertised `colorProvider` (`textDocument/documentColor`).
    pub fn supports_document_color(&self) -> bool {
        self.color_provider.load(Ordering::Relaxed)
    }

    /// Sends LSP `textDocument/documentColor` for `path`.
    pub async fn document_colors(&self, path: &Path) -> Result<Vec<LspDocumentColor>> {
        let uri = self.cached_uri(path)?;
        let params = json!({
            "textDocument": { "uri": uri.as_ref() }
        });
        let res = self.request("textDocument/documentColor", params).await?;
        Ok(parse_document_colors(&res))
    }

    pub fn supports_rename(&self) -> bool {
        self.rename_provider.load(Ordering::Relaxed)
    }

    pub fn supports_prepare_rename(&self) -> bool {
        self.rename_prepare_provider.load(Ordering::Relaxed)
    }

    pub fn supports_code_action(&self) -> bool {
        self.code_action_provider.load(Ordering::Relaxed)
    }

    pub fn supports_code_action_resolve(&self) -> bool {
        self.code_action_resolve_provider.load(Ordering::Relaxed)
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
    ) -> Result<Vec<LspCompletionItem>> {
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
        Ok(parse_completion_items(&res))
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

    pub async fn prepare_rename(
        &self,
        path: &Path,
        line: usize,
        col: usize,
    ) -> Result<Option<PrepareRenameResult>> {
        let uri = self.cached_uri(path)?;
        let res = self
            .request(
                "textDocument/prepareRename",
                json!({
                    "textDocument": { "uri": uri.as_ref() },
                    "position": { "line": line, "character": col }
                }),
            )
            .await?;
        Ok(parse_prepare_rename(&res))
    }

    pub async fn rename(
        &self,
        path: &Path,
        line: usize,
        col: usize,
        new_name: &str,
    ) -> Result<Option<WorkspaceEdit>> {
        let uri = self.cached_uri(path)?;
        let res = self
            .request(
                "textDocument/rename",
                json!({
                    "textDocument": { "uri": uri.as_ref() },
                    "position": { "line": line, "character": col },
                    "newName": new_name
                }),
            )
            .await?;
        Ok(parse_workspace_edit(&res))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn code_actions(
        &self,
        path: &Path,
        start_line: usize,
        start_col: usize,
        end_line: usize,
        end_col: usize,
        only_kinds: Option<&[&str]>,
        diagnostics: &[Diagnostic],
    ) -> Result<Vec<CodeActionItem>> {
        let uri = self.cached_uri(path)?;
        let lsp_diags: Vec<Value> = diagnostics
            .iter()
            .filter(|d| d.end_line >= start_line && d.line <= end_line)
            .map(|d| {
                let sev = match d.severity {
                    DiagnosticSeverity::Error => 1,
                    DiagnosticSeverity::Warning => 2,
                    DiagnosticSeverity::Info => 3,
                    DiagnosticSeverity::Hint => 4,
                };
                let mut obj = json!({
                    "range": {
                        "start": { "line": d.line, "character": d.col },
                        "end": { "line": d.end_line, "character": d.end_col }
                    },
                    "severity": sev,
                    "message": d.message,
                });
                if let Some(src) = &d.source {
                    obj["source"] = json!(src);
                }
                if let Some(code) = &d.code {
                    obj["code"] = json!(code);
                }
                obj
            })
            .collect();
        let mut context = json!({ "diagnostics": lsp_diags });
        if let Some(kinds) = only_kinds {
            context["only"] = json!(kinds);
        }
        let res = self
            .request(
                "textDocument/codeAction",
                json!({
                    "textDocument": { "uri": uri.as_ref() },
                    "range": {
                        "start": { "line": start_line, "character": start_col },
                        "end": { "line": end_line, "character": end_col }
                    },
                    "context": context
                }),
            )
            .await?;
        Ok(parse_code_actions(&res))
    }

    pub async fn resolve_code_action(&self, raw: Value) -> Result<Option<CodeActionItem>> {
        let res = self.request("codeAction/resolve", raw).await?;
        Ok(parse_single_code_action(&res))
    }

    pub async fn execute_command(&self, command: &str, arguments: Vec<Value>) -> Result<Value> {
        self.request(
            "workspace/executeCommand",
            json!({
                "command": command,
                "arguments": arguments
            }),
        )
        .await
    }
}

pub fn parse_prepare_rename(val: &Value) -> Option<PrepareRenameResult> {
    if val.is_null() {
        return None;
    }
    if val.get("defaultBehavior").and_then(|v| v.as_bool()) == Some(true) {
        return Some(PrepareRenameResult {
            range: None,
            placeholder: None,
        });
    }
    let range_val = val.get("range").unwrap_or(val);
    let range = parse_hover_range(range_val);
    let placeholder = val
        .get("placeholder")
        .and_then(|v| v.as_str())
        .map(String::from);
    if range.is_some() || placeholder.is_some() {
        Some(PrepareRenameResult { range, placeholder })
    } else {
        None
    }
}

fn parse_hover_range(range: &Value) -> Option<HoverRange> {
    let s = range.get("start")?;
    let e = range.get("end")?;
    Some(HoverRange {
        start_line: s.get("line")?.as_u64()? as usize,
        start_col: s.get("character")?.as_u64()? as usize,
        end_line: e.get("line")?.as_u64()? as usize,
        end_col: e.get("character")?.as_u64()? as usize,
    })
}

fn parse_text_edits(arr: &[Value]) -> Vec<LspTextEdit> {
    let mut edits = Vec::new();
    for e in arr {
        let Some(range) = e.get("range") else {
            continue;
        };
        let Some(s) = range.get("start") else {
            continue;
        };
        let Some(end) = range.get("end") else {
            continue;
        };
        edits.push(LspTextEdit {
            start_line: s["line"].as_u64().unwrap_or(0) as usize,
            start_col: s["character"].as_u64().unwrap_or(0) as usize,
            end_line: end["line"].as_u64().unwrap_or(0) as usize,
            end_col: end["character"].as_u64().unwrap_or(0) as usize,
            new_text: e["newText"].as_str().unwrap_or("").to_string(),
        });
    }
    edits
}

pub fn parse_workspace_edit(val: &Value) -> Option<WorkspaceEdit> {
    if val.is_null() || !val.is_object() {
        return None;
    }
    let mut out = WorkspaceEdit::default();
    if let Some(doc_changes) = val.get("documentChanges").and_then(|v| v.as_array()) {
        for item in doc_changes {
            if let Some(kind) = item.get("kind").and_then(|v| v.as_str()) {
                match kind {
                    "create" => {
                        if let Some(uri) = item.get("uri").and_then(|v| v.as_str())
                            && let Some(path) = uri_to_path(uri)
                        {
                            let overwrite = item
                                .get("options")
                                .and_then(|o| o.get("overwrite"))
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            out.resource_ops
                                .push(ResourceOp::Create { path, overwrite });
                        }
                    }
                    "rename" => {
                        if let (Some(old_u), Some(new_u)) = (
                            item.get("oldUri").and_then(|v| v.as_str()),
                            item.get("newUri").and_then(|v| v.as_str()),
                        ) && let (Some(old_path), Some(new_path)) =
                            (uri_to_path(old_u), uri_to_path(new_u))
                        {
                            let overwrite = item
                                .get("options")
                                .and_then(|o| o.get("overwrite"))
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            out.resource_ops.push(ResourceOp::Rename {
                                old_path,
                                new_path,
                                overwrite,
                            });
                        }
                    }
                    "delete" => {
                        if let Some(uri) = item.get("uri").and_then(|v| v.as_str())
                            && let Some(path) = uri_to_path(uri)
                        {
                            let recursive = item
                                .get("options")
                                .and_then(|o| o.get("recursive"))
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            out.resource_ops
                                .push(ResourceOp::Delete { path, recursive });
                        }
                    }
                    _ => {}
                }
            } else if let Some(uri) = item
                .get("textDocument")
                .and_then(|td| td.get("uri"))
                .and_then(|v| v.as_str())
                && let Some(path) = uri_to_path(uri)
                && let Some(edits_arr) = item.get("edits").and_then(|v| v.as_array())
            {
                let edits = parse_text_edits(edits_arr);
                if !edits.is_empty() {
                    out.file_edits.push((path, edits));
                }
            }
        }
    } else if let Some(changes) = val.get("changes").and_then(|v| v.as_object()) {
        for (uri, edits_val) in changes {
            if let Some(path) = uri_to_path(uri)
                && let Some(arr) = edits_val.as_array()
            {
                let edits = parse_text_edits(arr);
                if !edits.is_empty() {
                    out.file_edits.push((path, edits));
                }
            }
        }
    }
    if out.file_edits.is_empty() && out.resource_ops.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_command(val: &Value) -> Option<(String, Vec<Value>)> {
    let cmd = val.get("command")?.as_str()?.to_string();
    let args = val
        .get("arguments")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    Some((cmd, args))
}

pub fn parse_single_code_action(item: &Value) -> Option<CodeActionItem> {
    let title = item.get("title")?.as_str()?.to_string();
    if item.get("command").is_some_and(|v| v.is_string()) {
        let command = parse_command(item);
        return Some(CodeActionItem {
            title,
            kind: None,
            is_preferred: false,
            edit: None,
            command,
            raw: item.clone(),
        });
    }
    let kind = item.get("kind").and_then(|v| v.as_str()).map(String::from);
    let is_preferred = item
        .get("isPreferred")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let edit = item.get("edit").and_then(parse_workspace_edit);
    let command = item.get("command").and_then(parse_command);
    Some(CodeActionItem {
        title,
        kind,
        is_preferred,
        edit,
        command,
        raw: item.clone(),
    })
}

pub fn parse_code_actions(val: &Value) -> Vec<CodeActionItem> {
    val.as_array()
        .map(|arr| arr.iter().filter_map(parse_single_code_action).collect())
        .unwrap_or_default()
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
        if let (Some(u), Some(r)) = (uri, range)
            && let Some(path) = uri_to_path(u)
        {
            let line = r["start"]["line"].as_u64().unwrap_or(0) as usize;
            let col = r["start"]["character"].as_u64().unwrap_or(0) as usize;
            out.push((path, line, col));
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

fn parse_lsp_diagnostics(arr: &[Value]) -> Vec<Diagnostic> {
    let mut diags = Vec::with_capacity(arr.len());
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
    diags
}

fn handle_notification(
    server: &str,
    root_dir: &Path,
    method: &str,
    params: Option<&Value>,
    events_tx: &mpsc::UnboundedSender<LspEvent>,
) {
    if method == "textDocument/publishDiagnostics" {
        if let Some(p) = params {
            let Some(uri) = p.get("uri").and_then(|v| v.as_str()) else {
                tracing::warn!(target: "vee_lsp", server = %server, "publishDiagnostics missing uri");
                return;
            };
            let Some(path) = uri_to_path(uri) else {
                tracing::warn!(target: "vee_lsp", server = %server, uri = %uri, "failed to convert diagnostics URI to path");
                return;
            };
            let diags = p
                .get("diagnostics")
                .and_then(|v| v.as_array())
                .map(|arr| parse_lsp_diagnostics(arr))
                .unwrap_or_default();
            let version = p.get("version").and_then(|v| v.as_i64());
            let _ = events_tx.send(LspEvent::Diagnostics {
                server: server.to_string(),
                root_dir: root_dir.to_path_buf(),
                path,
                version,
                diagnostics: diags,
            });
        }
    } else if (method == "window/showMessage" || method == "window/logMessage")
        && let Some(msg) = params
            .and_then(|p| p.get("message"))
            .and_then(|v| v.as_str())
    {
        // LSP MessageType: 1 = Error, 2 = Warning, 3 = Info, 4 = Log
        let msg_type = params
            .and_then(|p| p.get("type"))
            .and_then(|v| v.as_u64())
            .unwrap_or(3);
        match msg_type {
            1 => {
                tracing::error!(target: "vee_lsp::server", server = %server, method = %method, "{msg}")
            }
            2 => {
                tracing::warn!(target: "vee_lsp::server", server = %server, method = %method, "{msg}")
            }
            3 => {
                tracing::info!(target: "vee_lsp::server", server = %server, method = %method, "{msg}")
            }
            _ => {
                tracing::debug!(target: "vee_lsp::server", server = %server, method = %method, "{msg}")
            }
        }
        if method == "window/showMessage" {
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

        let root_dir = std::env::temp_dir();
        let test_file = root_dir.join("vee_lsp_test.rs");
        let server_uri = path_to_uri(&test_file).unwrap();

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
                                "uri": server_uri,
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
        client.initialize(&root_dir).await.unwrap();

        let hover = client.hover(&test_file, 0, 0).await.unwrap();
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

    #[test]
    fn parse_workspace_edit_prepare_rename_and_code_actions() {
        let p1 = std::env::temp_dir().join("vee_lsp_refactor_a.rs");
        let p2 = std::env::temp_dir().join("vee_lsp_refactor_b.rs");
        let u1 = Url::from_file_path(&p1).unwrap().to_string();
        let u2 = Url::from_file_path(&p2).unwrap().to_string();

        let doc_edit = parse_workspace_edit(&json!({
            "documentChanges": [
                {
                    "textDocument": { "uri": u1, "version": 1 },
                    "edits": [{
                        "range": { "start": { "line": 0, "character": 4 }, "end": { "line": 0, "character": 7 } },
                        "newText": "bar"
                    }]
                },
                {
                    "kind": "create",
                    "uri": u2,
                    "options": { "overwrite": true }
                }
            ]
        }))
        .expect("should parse documentChanges");
        assert_eq!(doc_edit.file_edits.len(), 1);
        assert_eq!(doc_edit.file_edits[0].0, p1);
        assert_eq!(doc_edit.file_edits[0].1[0].new_text, "bar");
        assert_eq!(
            doc_edit.resource_ops,
            vec![ResourceOp::Create {
                path: p2.clone(),
                overwrite: true
            }]
        );

        let prep = parse_prepare_rename(&json!({
            "range": { "start": { "line": 1, "character": 2 }, "end": { "line": 1, "character": 5 } },
            "placeholder": "foo"
        }))
        .expect("should parse prepareRename");
        assert_eq!(prep.placeholder.as_deref(), Some("foo"));
        assert_eq!(prep.range.unwrap().start_line, 1);

        let actions = parse_code_actions(&json!([
            {
                "title": "Extract into function",
                "kind": "refactor.extract",
                "isPreferred": true,
                "edit": {
                    "changes": {
                        u1: [{
                            "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                            "newText": "extracted()"
                        }]
                    }
                }
            },
            {
                "title": "Inline variable",
                "kind": "refactor.inline",
                "command": { "title": "inline", "command": "ra.inline", "arguments": [1] }
            }
        ]));
        assert_eq!(actions.len(), 2);
        assert_eq!(actions[0].kind.as_deref(), Some("refactor.extract"));
        assert!(actions[0].is_preferred);
        assert!(actions[0].edit.is_some());
        assert_eq!(actions[1].kind.as_deref(), Some("refactor.inline"));
        assert_eq!(actions[1].command.as_ref().unwrap().0, "ra.inline");
    }

    #[test]
    fn parse_completion_items_extracts_all_kinds_and_insert_text() {
        for code in 1..=25u64 {
            assert!(
                LspCompletionKind::from_lsp_code(code).is_some(),
                "LSP CompletionItemKind {code} must map to a variant"
            );
        }
        assert!(LspCompletionKind::from_lsp_code(0).is_none());
        assert!(LspCompletionKind::from_lsp_code(26).is_none());

        let list = json!({
            "isIncomplete": false,
            "items": [
                { "label": "println", "kind": 3, "detail": "fn()", "insertText": "println!" },
                { "label": "MyStruct", "kind": 22, "detail": "struct MyStruct" },
                { "label": "plain" }
            ]
        });
        let parsed = parse_completion_items(&list);
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].kind, Some(LspCompletionKind::Function));
        assert_eq!(parsed[0].insert_text.as_deref(), Some("println!"));
        assert_eq!(parsed[1].kind, Some(LspCompletionKind::Struct));
        assert_eq!(parsed[1].insert_text, None);
        assert_eq!(parsed[2].kind, None);
    }

    #[tokio::test]
    async fn pull_diagnostics_and_diagnostic_refresh_work() {
        let (client_io, server_io) = tokio::io::duplex(8192);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);

        let root_dir = std::env::temp_dir();
        let test_file = root_dir.join("vee_lsp_pull_diag.ts");

        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            let mut pull_count = 0u32;
            while let Ok(Some(msg)) = read_lsp_message(&mut reader).await {
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").and_then(|v| v.as_i64());
                match method {
                    "initialize" => {
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": {
                                "capabilities": {
                                    "diagnosticProvider": {
                                        "identifier": "typescript",
                                        "interFileDependencies": true,
                                        "workspaceDiagnostics": false
                                    }
                                }
                            }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "initialized" => {
                        // Send noisy logMessage (ignored) and a diagnostic/refresh request
                        let log_msg = json!({
                            "jsonrpc": "2.0",
                            "method": "window/logMessage",
                            "params": { "type": 3, "message": "internal debug log" }
                        })
                        .to_string();
                        let framed =
                            format!("Content-Length: {}\r\n\r\n{}", log_msg.len(), log_msg);
                        s_write.write_all(framed.as_bytes()).await.unwrap();

                        let refresh = json!({
                            "jsonrpc": "2.0",
                            "id": "ts-refresh-1",
                            "method": "workspace/diagnostic/refresh",
                            "params": null
                        })
                        .to_string();
                        let framed =
                            format!("Content-Length: {}\r\n\r\n{}", refresh.len(), refresh);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "textDocument/diagnostic" => {
                        pull_count += 1;
                        let result = if pull_count == 1 {
                            json!({
                                "kind": "full",
                                "resultId": "r1",
                                "items": [{
                                    "range": {
                                        "start": { "line": 0, "character": 6 },
                                        "end": { "line": 0, "character": 7 }
                                    },
                                    "severity": 1,
                                    "code": 2322,
                                    "source": "ts",
                                    "message": "Type 'string' is not assignable to type 'number'."
                                }]
                            })
                        } else {
                            json!({
                                "kind": "unchanged",
                                "resultId": "r1"
                            })
                        };
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": result
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    _ => {}
                }
            }
        });

        let (tx, mut rx) = mpsc::unbounded_channel();
        let client = LspClient::from_streams_named("tsc", "typescript", c_write, c_read, tx);
        client.initialize(&root_dir).await.unwrap();
        assert!(client.supports_pull_diagnostics());

        let first = client.pull_diagnostics(&test_file, None).await.unwrap();
        match first {
            PullDiagnosticsResult::Full { items, result_id } => {
                assert_eq!(result_id.as_deref(), Some("r1"));
                assert_eq!(items.len(), 1);
                assert_eq!(items[0].severity, DiagnosticSeverity::Error);
                assert_eq!(items[0].code.as_deref(), Some("2322"));
                assert_eq!(items[0].source.as_deref(), Some("ts"));
            }
            other => panic!("expected Full diagnostics, got {other:?}"),
        }

        let second = client
            .pull_diagnostics(&test_file, Some("r1"))
            .await
            .unwrap();
        assert_eq!(
            second,
            PullDiagnosticsResult::Unchanged {
                result_id: Some("r1".into())
            }
        );

        let ev = tokio::time::timeout(std::time::Duration::from_secs(2), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(ev, LspEvent::DiagnosticRefresh { ref server, .. } if server == "tsc"),
            "expected DiagnosticRefresh event (and no LogMessage from window/logMessage)"
        );
    }

    #[tokio::test]
    async fn document_color_capability_and_response_parsing() {
        let root_dir =
            std::env::temp_dir().join(format!("vee_lsp_doc_color_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&root_dir);
        let css_file = root_dir.join("theme.css");
        std::fs::write(&css_file, "a { color: #123456; }\n").unwrap();

        let (client_io, server_io) = tokio::io::duplex(16384);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);

        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            while let Ok(Some(msg)) = read_lsp_message(&mut reader).await {
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").and_then(|v| v.as_i64());
                match method {
                    "initialize" => {
                        assert!(
                            msg["params"]["capabilities"]["textDocument"]["colorProvider"]
                                .is_object(),
                            "client must advertise textDocument.colorProvider"
                        );
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": {
                                "capabilities": {
                                    "colorProvider": true
                                }
                            }
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    "textDocument/documentColor" => {
                        let resp = json!({
                            "jsonrpc": "2.0",
                            "id": id.unwrap(),
                            "result": [{
                                "range": {
                                    "start": { "line": 0, "character": 11 },
                                    "end": { "line": 0, "character": 18 }
                                },
                                "color": {
                                    "red": 0x12 as f64 / 255.0,
                                    "green": 0x34 as f64 / 255.0,
                                    "blue": 0x56 as f64 / 255.0,
                                    "alpha": 1.0
                                }
                            }]
                        })
                        .to_string();
                        let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                        s_write.write_all(framed.as_bytes()).await.unwrap();
                    }
                    _ => {}
                }
            }
        });

        let (tx, _rx) = mpsc::unbounded_channel();
        let client = LspClient::from_streams_named("css", "css", c_write, c_read, tx);
        client.initialize(&root_dir).await.unwrap();
        assert!(client.supports_document_color());

        let colors = client.document_colors(&css_file).await.unwrap();
        let _ = std::fs::remove_dir_all(&root_dir);
        assert_eq!(
            colors,
            vec![LspDocumentColor {
                line: 0,
                col: 11,
                end_line: 0,
                end_col: 18,
                r: 0x12,
                g: 0x34,
                b: 0x56,
                a: 255,
            }]
        );
    }
}
