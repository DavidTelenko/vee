use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc;
use vee_core::motion;
use vee_core::{
    Assoc, Buffer, BufferId, BufferKind, Change, Cursor, CursorSet, DiagnosticSeverity,
    RegisterBank, RegisterContent, Transaction, UndoNodeId,
};
use vee_finder::{FffEngine, PickerItem, PickerKind, filter_items, load_preview};
use vee_format::{diff_to_transaction, run_external_formatter};
use vee_git::{GitHunk, GitStatusView, StatusEntry};
use vee_lsp::{LspClient, LspEvent};
use vee_oil::{EntryKind, FsOp, OilView, execute_operations};
use vee_syntax::{SyntaxRegistry, SyntaxState};
use vee_ui::{Overlay, Surface, Theme, ViewportOptions, render_buffer, render_overlay};

use crate::config::{EditorConfig, LanguagesConfig};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdKind {
    Ex,
    SearchForward,
    SearchBackward,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Insert,
    Visual,
    VisualLine,
    VisualBlock,
    Replace,
    Command(CmdKind),
}

impl Mode {
    pub fn label(&self) -> &'static str {
        match self {
            Mode::Normal => "NORMAL",
            Mode::Insert => "INSERT",
            Mode::Visual => "VISUAL",
            Mode::VisualLine => "V-LINE",
            Mode::VisualBlock => "V-BLOCK",
            Mode::Replace => "REPLACE",
            Mode::Command(_) => "COMMAND",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operator {
    Delete,
    Change,
    Yank,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    None,
    Operator(Operator),
    OperatorTextObj(Operator, bool), // inner = true
    G,
    FindChar { forward: bool, till: bool },
    ReplaceChar,
    Register,
    Leader,
    LeaderFinder,
    LeaderHunk,
    BracketNext,
    BracketPrev,
    FugitiveC,
}

/// Active Telescope-style finder session backed by unified buffers.
pub struct FinderSession {
    pub kind: PickerKind,
    pub prompt_buf: BufferId,
    pub results_buf: BufferId,
    pub preview_buf: BufferId,
    pub all_items: Vec<PickerItem>,
    pub filtered: Vec<PickerItem>,
    pub selected: usize,
}

pub struct Editor {
    pub config: EditorConfig,
    pub languages: LanguagesConfig,
    pub workspace_root: PathBuf,
    pub buffers: HashMap<BufferId, Buffer>,
    pub buffer_order: Vec<BufferId>,
    pub active_buffer: BufferId,
    pub previous_buffer: Option<BufferId>,
    next_buf_id: usize,

    pub mode: Mode,
    pub pending: Pending,
    pub count: Option<usize>,
    pub active_register: Option<char>,
    pub registers: RegisterBank,
    pub cmd_input: String,
    pub last_search: String,
    pub last_search_forward: bool,
    pub last_find_char: Option<(char, bool, bool)>,

    pub status_message: String,
    pub should_quit: bool,
    pub theme: Theme,
    pub overlay: Option<Overlay>,

    // Subsystem state
    pub oil_views: HashMap<BufferId, OilView>,
    pub pending_oil_ops: Option<(BufferId, Vec<FsOp>)>,

    pub git_root: Option<PathBuf>,
    pub git_branch: Option<String>,
    pub git_status_views: HashMap<BufferId, (GitStatusView, Vec<Option<StatusEntry>>)>,
    pub git_hunks: HashMap<BufferId, Vec<GitHunk>>,
    /// Cached git index (`:0:<path>`) text per buffer so typing never spawns a git subprocess.
    git_base_cache: HashMap<BufferId, Option<String>>,

    pub undotree_maps: HashMap<BufferId, (BufferId, Vec<Option<UndoNodeId>>)>,

    pub syntax_registry: Arc<SyntaxRegistry>,
    pub syntax_states: HashMap<BufferId, SyntaxState>,
    syntax_ready_tx: mpsc::UnboundedSender<(BufferId, SyntaxState)>,
    syntax_ready_rx: mpsc::UnboundedReceiver<(BufferId, SyntaxState)>,
    /// Tracks `(buffer_version, scroll_line, viewport_height)` of the last viewport highlight pass.
    highlight_cache: HashMap<BufferId, (u64, usize, usize)>,

    pub fff: Option<FffEngine>,
    pub finder: Option<FinderSession>,

    pub lsp_clients: HashMap<String, Arc<LspClient>>,
    pub lsp_events_tx: mpsc::UnboundedSender<LspEvent>,
    pub lsp_events_rx: mpsc::UnboundedReceiver<LspEvent>,
    pub completion_items: Option<(Vec<(String, String)>, usize)>,

    // Dot-repeat buffer
    recording_edit: bool,
    current_edit_keys: Vec<KeyEvent>,
    last_edit_keys: Vec<KeyEvent>,
}

impl Editor {
    pub fn new(
        workspace_root: PathBuf,
        config: EditorConfig,
        languages: LanguagesConfig,
        init_fff: bool,
    ) -> Self {
        let (lsp_events_tx, lsp_events_rx) = mpsc::unbounded_channel();
        let (syntax_ready_tx, syntax_ready_rx) = mpsc::unbounded_channel();
        let git_root = vee_git::find_repo_root(&workspace_root);
        let git_branch = git_root.as_deref().and_then(vee_git::current_branch);

        let fff = if init_fff {
            let db_dir = crate::config::config_dir().map(|d| d.join("fff-db"));
            FffEngine::new(&workspace_root, db_dir.as_deref()).ok()
        } else {
            None
        };

        let mut ed = Self {
            config,
            languages,
            workspace_root,
            buffers: HashMap::new(),
            buffer_order: Vec::new(),
            active_buffer: BufferId(1),
            previous_buffer: None,
            next_buf_id: 1,
            mode: Mode::Normal,
            pending: Pending::None,
            count: None,
            active_register: None,
            registers: RegisterBank::new(),
            cmd_input: String::new(),
            last_search: String::new(),
            last_search_forward: true,
            last_find_char: None,
            status_message: String::new(),
            should_quit: false,
            theme: Theme::default(),
            overlay: None,
            oil_views: HashMap::new(),
            pending_oil_ops: None,
            git_root,
            git_branch,
            git_status_views: HashMap::new(),
            git_hunks: HashMap::new(),
            git_base_cache: HashMap::new(),
            undotree_maps: HashMap::new(),
            syntax_registry: Arc::new(SyntaxRegistry::new()),
            syntax_states: HashMap::new(),
            syntax_ready_tx,
            syntax_ready_rx,
            highlight_cache: HashMap::new(),
            fff,
            finder: None,
            lsp_clients: HashMap::new(),
            lsp_events_tx,
            lsp_events_rx,
            completion_items: None,
            recording_edit: false,
            current_edit_keys: Vec::new(),
            last_edit_keys: Vec::new(),
        };

        let scratch_id = ed.create_buffer(BufferKind::Scratch("[No Name]".into()), "");
        ed.active_buffer = scratch_id;
        ed
    }

    pub fn create_buffer(&mut self, kind: BufferKind, text: &str) -> BufferId {
        let id = BufferId(self.next_buf_id);
        self.next_buf_id += 1;
        let buf = Buffer::new(id, kind, text);
        self.buffers.insert(id, buf);
        self.buffer_order.push(id);
        id
    }

    pub fn switch_buffer(&mut self, id: BufferId) {
        if self.buffers.contains_key(&id) && self.active_buffer != id {
            self.previous_buffer = Some(self.active_buffer);
            self.active_buffer = id;
        }
    }

    pub fn active(&self) -> &Buffer {
        &self.buffers[&self.active_buffer]
    }

    pub fn active_mut(&mut self) -> &mut Buffer {
        self.buffers.get_mut(&self.active_buffer).unwrap()
    }

    /// Opens a file path (or `oil` directory buffer if `path` is a directory).
    pub async fn open_path(&mut self, path: impl AsRef<Path>) -> Result<BufferId> {
        let path = path.as_ref();
        if path.is_dir() {
            return self.open_oil(path, false);
        }

        let abs = if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace_root.join(path)
        };

        // Reuse already open buffer if present
        if let Some((&id, _)) = self
            .buffers
            .iter()
            .find(|(_, b)| matches!(&b.kind, BufferKind::File(p) if p == &abs))
        {
            self.switch_buffer(id);
            return Ok(id);
        }

        let text = if abs.exists() {
            std::fs::read_to_string(&abs)?
        } else {
            String::new()
        };

        let id = self.create_buffer(BufferKind::File(abs.clone()), &text);
        self.switch_buffer(id);

        if let Some(fff) = &self.fff {
            fff.record_file_open(&abs);
        }

        self.init_syntax_for_buffer(id);
        self.reload_git_base_and_signs(id);
        if self.config.enable_lsp {
            self.ensure_lsp_for_buffer(id);
        }

        Ok(id)
    }

    /// Opens an `oil.nvim`-style directory buffer.
    pub fn open_oil(&mut self, dir: impl AsRef<Path>, show_hidden: bool) -> Result<BufferId> {
        let view = OilView::open(dir, show_hidden)?;
        let text = view.render_buffer_text();
        let dir_path = view.dir.clone();
        let id = self.create_buffer(BufferKind::Oil(dir_path), &text);
        self.oil_views.insert(id, view);
        self.switch_buffer(id);
        self.status_message = format!("oil: {} (g.=hidden, -=parent, :w=apply)", self.active().kind.display_name());
        Ok(id)
    }

    /// Opens the interactive `vim-fugitive` `:Git` status buffer.
    pub fn open_git_status(&mut self) -> Result<BufferId> {
        let root = self
            .git_root
            .clone()
            .or_else(|| vee_git::find_repo_root(&self.workspace_root))
            .ok_or_else(|| anyhow::anyhow!("Not inside a git repository"))?;
        self.git_root = Some(root.clone());
        self.git_branch = vee_git::current_branch(&root);

        let view = GitStatusView::load(&root)?;
        let (text, line_map) = view.render();
        let id = self.create_buffer(BufferKind::GitStatus(root), &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
        }
        self.git_status_views.insert(id, (view, line_map));
        self.switch_buffer(id);
        Ok(id)
    }

    /// Opens the interactive `:Undotree` buffer for the currently active buffer.
    pub fn open_undotree(&mut self) -> BufferId {
        let target_id = self.active_buffer;
        let (text, mapping) = self.buffers[&target_id].undo_tree.render_tree();
        let id = self.create_buffer(BufferKind::UndoTree { target: target_id }, &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
        }
        self.undotree_maps.insert(id, (target_id, mapping));
        self.switch_buffer(id);
        id
    }

    /// Opens the Telescope-style built-in finder overlay backed by unified buffers.
    pub fn open_finder(&mut self, kind: PickerKind) {
        let prompt_buf = self.create_buffer(BufferKind::FinderPrompt, "");
        let results_buf = self.create_buffer(BufferKind::FinderResults, "");
        let preview_buf = self.create_buffer(BufferKind::FinderPreview, "");

        let all_items = match kind {
            PickerKind::Buffers => self
                .buffer_order
                .iter()
                .filter_map(|id| {
                    let b = self.buffers.get(id)?;
                    if matches!(
                        b.kind,
                        BufferKind::FinderPrompt
                            | BufferKind::FinderResults
                            | BufferKind::FinderPreview
                    ) {
                        return None;
                    }
                    Some(PickerItem {
                        display: format!("[{}] {}", id.0, b.kind.display_name()),
                        path: b.kind.file_path().map(PathBuf::from),
                        line: Some(b.cursor_line_col(b.cursors.primary().head).0),
                        col: None,
                        buffer_id: Some(*id),
                        preview_override: None,
                    })
                })
                .collect(),
            PickerKind::Diagnostics => {
                let mut items = Vec::new();
                for b in self.buffers.values() {
                    for d in &b.diagnostics {
                        items.push(PickerItem {
                            display: format!(
                                "{}:{}: {:?}: {}",
                                b.kind.display_name(),
                                d.line + 1,
                                d.severity,
                                d.message
                            ),
                            path: b.kind.file_path().map(PathBuf::from),
                            line: Some(d.line),
                            col: Some(d.col),
                            buffer_id: Some(b.id),
                            preview_override: None,
                        });
                    }
                }
                items
            }
            PickerKind::GitCommits => {
                if let Some(root) = &self.git_root {
                    vee_git::run_git(root, &["log", "--oneline", "-n", "100"])
                        .unwrap_or_default()
                        .lines()
                        .map(|l| {
                            let hash = l.split_whitespace().next().unwrap_or("").to_string();
                            let show = vee_git::run_git(root, &["show", "--stat", &hash])
                                .unwrap_or_default();
                            PickerItem {
                                display: l.to_string(),
                                path: None,
                                line: None,
                                col: None,
                                buffer_id: None,
                                preview_override: Some(show.lines().map(String::from).collect()),
                            }
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };

        self.finder = Some(FinderSession {
            kind,
            prompt_buf,
            results_buf,
            preview_buf,
            all_items,
            filtered: Vec::new(),
            selected: 0,
        });
        self.update_finder_results();
    }

    pub fn update_finder_results(&mut self) {
        let Some(session) = &mut self.finder else {
            return;
        };
        let query = self.buffers[&session.prompt_buf].text();
        let current_file = self.buffers[&self.active_buffer]
            .kind
            .file_path()
            .map(|p| p.to_string_lossy().into_owned());

        session.filtered = match session.kind {
            PickerKind::FindFiles => {
                if let Some(fff) = &self.fff {
                    fff.find_files(&query, current_file.as_deref(), 100)
                } else {
                    Vec::new()
                }
            }
            PickerKind::LiveGrep => {
                if let Some(fff) = &self.fff {
                    fff.live_grep(&query, 100)
                } else {
                    Vec::new()
                }
            }
            _ => filter_items(&session.all_items, &query),
        };

        if session.selected >= session.filtered.len() {
            session.selected = session.filtered.len().saturating_sub(1);
        }

        // Sync results & preview buffers ("Everything is a buffer")
        let results_text = session
            .filtered
            .iter()
            .map(|i| i.display.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let results_id = session.results_buf;
        let preview_id = session.preview_buf;
        let (preview_title, preview_lines, preview_hl) = session
            .filtered
            .get(session.selected)
            .map(|item| load_preview(item, 40))
            .unwrap_or_else(|| ("Preview".to_string(), Vec::new(), None));
        let preview_text = preview_lines.join("\n");

        let title = session.kind.title().to_string();
        let results_display: Vec<String> =
            session.filtered.iter().map(|i| i.display.clone()).collect();
        let selected = session.selected;

        if let Some(rb) = self.buffers.get_mut(&results_id) {
            rb.set_virtual_content(&results_text);
        }
        if let Some(pb) = self.buffers.get_mut(&preview_id) {
            pb.set_virtual_content(&preview_text);
        }

        self.overlay = Some(Overlay::Finder {
            title,
            prompt: query,
            results: results_display,
            selected,
            preview_title,
            preview_lines,
            preview_highlight_line: preview_hl,
        });
    }

    pub fn init_syntax_for_buffer(&mut self, id: BufferId) {
        let Some(buf) = self.buffers.get_mut(&id) else {
            return;
        };
        let Some(lang) = buf.language.clone() else {
            return;
        };
        // Synchronous parse for small/medium files (<= 2,000 lines);
        // non-blocking background parse for huge files so first-frame startup stays instant!
        if buf.line_count() <= 2_000 {
            if let Ok(mut state) = SyntaxState::new(&lang, &self.syntax_registry) {
                state.parse_full(&buf.rope);
                let end_line = 80.min(buf.rope.len_lines());
                let end_byte = if end_line < buf.rope.len_lines() {
                    buf.rope.line_to_byte(end_line)
                } else {
                    buf.rope.len_bytes()
                };
                buf.highlights =
                    state.highlights_in_range(&buf.rope, &self.syntax_registry, 0..end_byte);
                self.syntax_states.insert(id, state);
                self.highlight_cache.remove(&id);
            }
        } else {
            let rope_clone = buf.rope.clone();
            let reg = self.syntax_registry.clone();
            let tx = self.syntax_ready_tx.clone();
            tokio::task::spawn_blocking(move || {
                if let Ok(mut state) = SyntaxState::new(&lang, &reg) {
                    state.parse_full(&rope_clone);
                    let _ = tx.send((id, state));
                }
            });
        }
    }

    /// Loads git index base from `git show` once (on open/save/stage) and updates signs.
    pub fn reload_git_base_and_signs(&mut self, id: BufferId) {
        let Some(root) = self.git_root.clone() else {
            return;
        };
        let Some(path) = self
            .buffers
            .get(&id)
            .and_then(|b| b.kind.file_path().map(PathBuf::from))
        else {
            return;
        };
        let base = vee_git::load_git_index_base(&root, &path);
        self.git_base_cache.insert(id, base);
        self.refresh_git_signs(id);
    }

    /// Computes git signs purely in memory against cached git index base (zero subprocesses!).
    pub fn refresh_git_signs(&mut self, id: BufferId) {
        let Some(base_opt) = self.git_base_cache.get(&id) else {
            return;
        };
        let Some(buf) = self.buffers.get_mut(&id) else {
            return;
        };
        let (signs, hunks) = match base_opt {
            Some(base_text) => vee_git::compute_diff_signs(base_text, &buf.text()),
            None => {
                let mut signs = HashMap::new();
                for i in 0..buf.line_count() {
                    signs.insert(i, vee_core::GitSignKind::Added);
                }
                (signs, Vec::new())
            }
        };
        buf.git_signs = signs;
        self.git_hunks.insert(id, hunks);
    }

    /// Spawns the language server in a non-blocking background task so file open never stalls.
    pub fn ensure_lsp_for_buffer(&mut self, id: BufferId) {
        let Some(buf) = self.buffers.get(&id) else {
            return;
        };
        let (Some(lang), Some(path)) = (
            buf.language.clone(),
            buf.kind.file_path().map(PathBuf::from),
        ) else {
            return;
        };

        if let Some(client) = self.lsp_clients.get(&lang) {
            let _ = client.did_open(&path, &lang, buf.version as i32, &buf.text());
            return;
        }

        if let Some(entry) = self.languages.languages.get(&lang) {
            if let Some(cmd) = entry.lsp_command.clone() {
                let args = entry.lsp_args.clone();
                let root = self.workspace_root.clone();
                let tx = self.lsp_events_tx.clone();
                let text = buf.text();
                let version = buf.version as i32;
                tokio::spawn(async move {
                    if let Ok(client) =
                        LspClient::spawn(lang.clone(), &cmd, &args, &root, tx.clone()).await
                    {
                        let client = Arc::new(client);
                        let _ = client.did_open(&path, &lang, version, &text);
                        let _ = tx.send(LspEvent::ClientReady {
                            language: lang,
                            client,
                        });
                    }
                });
            }
        }
    }

    /// Drains any pending async LSP and background Tree-sitter events.
    pub fn poll_lsp_events(&mut self) {
        while let Ok((id, state)) = self.syntax_ready_rx.try_recv() {
            self.syntax_states.insert(id, state);
            self.highlight_cache.remove(&id);
        }
        while let Ok(ev) = self.lsp_events_rx.try_recv() {
            match ev {
                LspEvent::Diagnostics { path, diagnostics } => {
                    for b in self.buffers.values_mut() {
                        if b.kind.file_path() == Some(path.as_path()) {
                            b.diagnostics = diagnostics.clone();
                        }
                    }
                }
                LspEvent::ClientReady { language, client } => {
                    self.lsp_clients.insert(language, client);
                }
                LspEvent::LogMessage(msg) => {
                    self.status_message = msg;
                }
            }
        }
    }

    /// Applies a `Transaction` to the active buffer and syncs Tree-sitter (zero-copy),
    /// cached Git signs (zero subprocess), and LSP.
    fn apply_tx(&mut self, tx: Transaction, label: &str, assoc: Assoc) {
        let id = self.active_buffer;
        let edits = {
            let buf = self.buffers.get_mut(&id).unwrap();
            buf.apply_transaction(tx, label, assoc)
        };
        if edits.is_empty() {
            return;
        }
        // Incremental Tree-sitter parse only (viewport highlights run lazily in render!)
        if let Some(state) = self.syntax_states.get_mut(&id) {
            let buf = self.buffers.get(&id).unwrap();
            state.apply_edits(&buf.rope, &edits);
        }
        // Update git signs purely in memory (only for buffers <= 2k lines per keystroke; larger buffers refresh on save)
        if self.buffers.get(&id).is_some_and(|b| b.line_count() <= 2_000) {
            self.refresh_git_signs(id);
        }
        // Notify LSP didChange only if a client is active for this language
        if let Some(buf) = self.buffers.get(&id) {
            if let (Some(lang), Some(path)) = (&buf.language, buf.kind.file_path()) {
                if let Some(client) = self.lsp_clients.get(lang) {
                    let _ = client.did_change(path, buf.version as i32, &buf.text());
                }
            }
        }
    }

    /// Main key event dispatcher (strictly Neovim modal philosophy).
    pub async fn handle_key(&mut self, key: KeyEvent) {
        // 1. Oil confirmation modal takes priority
        if let Some((oil_buf_id, ops)) = self.pending_oil_ops.take() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.overlay = None;
                    match execute_operations(&ops) {
                        Ok(()) => {
                            self.status_message =
                                format!("oil: applied {} filesystem operation(s)", ops.len());
                            if let Some(view) = self.oil_views.get(&oil_buf_id) {
                                let dir = view.dir.clone();
                                let hidden = view.show_hidden;
                                if let Ok(refreshed) = OilView::open(&dir, hidden) {
                                    let text = refreshed.render_buffer_text();
                                    self.oil_views.insert(oil_buf_id, refreshed);
                                    if let Some(b) = self.buffers.get_mut(&oil_buf_id) {
                                        b.set_virtual_content(&text);
                                    }
                                }
                            }
                        }
                        Err(e) => self.status_message = format!("oil error: {e}"),
                    }
                }
                _ => {
                    self.overlay = None;
                    self.status_message = "oil: cancelled".to_string();
                }
            }
            return;
        }

        // 2. Active Telescope/fff finder modal
        if self.finder.is_some() {
            self.handle_finder_key(key).await;
            return;
        }

        // 3. Active Popup overlay (Esc/q dismisses)
        if matches!(self.overlay, Some(Overlay::Popup { .. }))
            && matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
        {
            self.overlay = None;
            return;
        }

        // 4. Completion popup in Insert mode
        if self.mode == Mode::Insert && self.completion_items.is_some() {
            match key.code {
                KeyCode::Down | KeyCode::Tab => {
                    if let Some((items, sel)) = &mut self.completion_items {
                        *sel = (*sel + 1) % items.len().max(1);
                    }
                    return;
                }
                KeyCode::Up => {
                    if let Some((items, sel)) = &mut self.completion_items {
                        *sel = if *sel == 0 {
                            items.len().saturating_sub(1)
                        } else {
                            *sel - 1
                        };
                    }
                    return;
                }
                KeyCode::Enter => {
                    if let Some((items, sel)) = self.completion_items.take() {
                        self.overlay = None;
                        if let Some((label, _)) = items.get(sel) {
                            self.insert_text_at_all_cursors(label);
                        }
                    }
                    return;
                }
                KeyCode::Esc => {
                    self.completion_items = None;
                    self.overlay = None;
                }
                _ => {}
            }
        }

        // Record keys for dot-repeat if currently recording an edit
        if self.recording_edit {
            self.current_edit_keys.push(key);
        }

        match self.mode {
            Mode::Normal => self.handle_normal_key(key).await,
            Mode::Insert => self.handle_insert_key(key).await,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => self.handle_visual_key(key),
            Mode::Replace => self.handle_replace_key(key),
            Mode::Command(kind) => self.handle_command_key(key, kind).await,
        }
    }

    async fn handle_finder_key(&mut self, key: KeyEvent) {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                self.finder = None;
                self.overlay = None;
            }
            (KeyModifiers::CONTROL, KeyCode::Char('n')) | (_, KeyCode::Down) => {
                if let Some(s) = &mut self.finder {
                    if !s.filtered.is_empty() {
                        s.selected = (s.selected + 1) % s.filtered.len();
                    }
                }
                self.update_finder_results();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('p')) | (_, KeyCode::Up) => {
                if let Some(s) = &mut self.finder {
                    if !s.filtered.is_empty() {
                        s.selected = if s.selected == 0 {
                            s.filtered.len() - 1
                        } else {
                            s.selected - 1
                        };
                    }
                }
                self.update_finder_results();
            }
            (_, KeyCode::Enter) => {
                let chosen = self
                    .finder
                    .as_ref()
                    .and_then(|s| s.filtered.get(s.selected).cloned());
                self.finder = None;
                self.overlay = None;
                if let Some(item) = chosen {
                    if let Some(buf_id) = item.buffer_id {
                        self.switch_buffer(buf_id);
                    } else if let Some(path) = item.path {
                        let _ = self.open_path(&path).await;
                    }
                    if let Some(line) = item.line {
                        let buf = self.active_mut();
                        let pos = motion::line_start_char(&buf.rope, line) + item.col.unwrap_or(0);
                        let clamped = pos.min(buf.rope.len_chars());
                        buf.cursors = CursorSet::single(Cursor::point(clamped));
                    }
                }
            }
            (_, KeyCode::Backspace) => {
                if let Some(s) = &self.finder {
                    let pid = s.prompt_buf;
                    if let Some(b) = self.buffers.get_mut(&pid) {
                        let mut t = b.text();
                        t.pop();
                        b.set_virtual_content(&t);
                    }
                }
                self.update_finder_results();
            }
            (_, KeyCode::Char(c)) => {
                if let Some(s) = &self.finder {
                    let pid = s.prompt_buf;
                    if let Some(b) = self.buffers.get_mut(&pid) {
                        let mut t = b.text();
                        t.push(c);
                        b.set_virtual_content(&t);
                    }
                }
                self.update_finder_results();
            }
            _ => {}
        }
    }

    async fn handle_normal_key(&mut self, key: KeyEvent) {
        let kind = self.active().kind.clone();

        // Buffer-local keymaps for Oil, GitStatus, UndoTree
        if matches!(self.pending, Pending::None) {
            if let BufferKind::Oil(_) = &kind {
                if self.handle_oil_normal_key(key).await {
                    return;
                }
            } else if let BufferKind::GitStatus(_) = &kind {
                if self.handle_fugitive_normal_key(key).await {
                    return;
                }
            } else if let BufferKind::UndoTree { .. } = &kind {
                if self.handle_undotree_normal_key(key) {
                    return;
                }
            }
        }

        // Handle pending multi-key sequences first
        match self.pending.clone() {
            Pending::None => {}
            Pending::Register => {
                self.pending = Pending::None;
                if let KeyCode::Char(c) = key.code {
                    self.active_register = Some(c);
                }
                return;
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    self.last_find_char = Some((ch, forward, till));
                    self.move_all_cursors(|rope, c| {
                        motion::find_char_on_line(rope, c.head, ch, forward, till, count)
                            .unwrap_or(c.head)
                    });
                }
                return;
            }
            Pending::ReplaceChar => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let changes: Vec<Change> = self
                        .active()
                        .cursors
                        .cursors()
                        .iter()
                        .filter_map(|c| {
                            let len = self.active().rope.len_chars();
                            if c.head < len && self.active().rope.char(c.head) != '\n' {
                                Some(Change::new(c.head, c.head + 1, ch.to_string()))
                            } else {
                                None
                            }
                        })
                        .collect();
                    self.apply_tx(Transaction::from_changes(changes), "replace char", Assoc::Before);
                }
                return;
            }
            Pending::G => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('g') => {
                        let line = self.count.take().unwrap_or(1).saturating_sub(1);
                        self.move_all_cursors(|rope, _| motion::line_start_char(rope, line));
                    }
                    KeyCode::Char('-') => {
                        let count = self.take_count();
                        if !self.active_mut().earlier(count) {
                            self.status_message = "Already at oldest change".into();
                        } else {
                            self.resync_after_undo();
                        }
                    }
                    KeyCode::Char('+') => {
                        let count = self.take_count();
                        if !self.active_mut().later(count) {
                            self.status_message = "Already at newest change".into();
                        } else {
                            self.resync_after_undo();
                        }
                    }
                    KeyCode::Char('d') => self.lsp_goto_definition().await,
                    KeyCode::Char('r') => self.lsp_references().await,
                    KeyCode::Char('q') => self.format_active_buffer().await,
                    KeyCode::Char('.') => {
                        if let BufferKind::Oil(dir) = self.active().kind.clone() {
                            let show = !self
                                .oil_views
                                .get(&self.active_buffer)
                                .map(|v| v.show_hidden)
                                .unwrap_or(false);
                            let _ = self.open_oil(&dir, show);
                        }
                    }
                    _ => {}
                }
                return;
            }
            Pending::Operator(op) => {
                self.handle_operator_motion(op, key);
                return;
            }
            Pending::OperatorTextObj(op, inner) => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    self.apply_operator_text_object(op, inner, obj);
                }
                return;
            }
            Pending::Leader => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('f') => self.pending = Pending::LeaderFinder,
                    KeyCode::Char('h') => self.pending = Pending::LeaderHunk,
                    KeyCode::Char('u') => {
                        self.open_undotree();
                    }
                    KeyCode::Char('g') => {
                        let _ = self.open_git_status();
                    }
                    KeyCode::Char('b') => self.open_finder(PickerKind::Buffers),
                    KeyCode::Char('d') => self.open_finder(PickerKind::Diagnostics),
                    KeyCode::Char('s') => self.lsp_document_symbols().await,
                    KeyCode::Char('c') => self.open_finder(PickerKind::GitCommits),
                    _ => {}
                }
                return;
            }
            Pending::LeaderFinder => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('f') => self.open_finder(PickerKind::FindFiles),
                    KeyCode::Char('g') => self.open_finder(PickerKind::LiveGrep),
                    KeyCode::Char('b') => self.open_finder(PickerKind::Buffers),
                    KeyCode::Char('d') => self.open_finder(PickerKind::Diagnostics),
                    KeyCode::Char('s') => self.lsp_document_symbols().await,
                    _ => {}
                }
                return;
            }
            Pending::LeaderHunk => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => self.git_stage_current_hunk(),
                    KeyCode::Char('r') => self.git_reset_current_hunk(),
                    KeyCode::Char('p') => self.git_preview_current_hunk(),
                    KeyCode::Char('b') => self.git_blame_current_line(),
                    _ => {}
                }
                return;
            }
            Pending::BracketNext => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('c') => self.jump_git_hunk(true),
                    KeyCode::Char('d') => self.jump_diagnostic(true),
                    _ => {}
                }
                return;
            }
            Pending::BracketPrev => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('c') => self.jump_git_hunk(false),
                    KeyCode::Char('d') => self.jump_diagnostic(false),
                    _ => {}
                }
                return;
            }
            Pending::FugitiveC => {
                self.pending = Pending::None;
                if let BufferKind::GitStatus(root) = self.active().kind.clone() {
                    match key.code {
                        KeyCode::Char('c') => self.open_git_commit_buffer(root, false),
                        KeyCode::Char('a') => self.open_git_commit_buffer(root, true),
                        _ => {}
                    }
                }
                return;
            }
        }

        // Numeric count prefix (Neovim: `0` is start-of-line unless count already started)
        if let KeyCode::Char(c @ '0'..='9') = key.code {
            if key.modifiers.is_empty() && (c != '0' || self.count.is_some()) {
                let digit = (c as usize) - ('0' as usize);
                self.count = Some(self.count.unwrap_or(0).saturating_mul(10) + digit);
                return;
            }
        }

        // Control-key shortcuts (including Simultaneous Multicursor!)
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('r') => {
                    if !self.active_mut().redo() {
                        self.status_message = "Already at newest change".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyCode::Char('n') => self.multicursor_add_next_occurrence(),
                KeyCode::Down => self.multicursor_add_vertical(1),
                KeyCode::Up => self.multicursor_add_vertical(-1),
                KeyCode::Char('v') => {
                    self.mode = Mode::VisualBlock;
                    for c in self.active_mut().cursors.cursors_mut() {
                        c.anchor = c.head;
                    }
                }
                KeyCode::Char('o') | KeyCode::Char('^') => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                KeyCode::Char('d') => {
                    self.move_all_cursors(|rope, c| {
                        motion::move_down(rope, c.head, 15, &mut c.sticky_col, false)
                    });
                }
                KeyCode::Char('u') => {
                    self.move_all_cursors(|rope, c| {
                        motion::move_up(rope, c.head, 15, &mut c.sticky_col, false)
                    });
                }
                _ => {}
            }
            return;
        }

        // Alt-j / Alt-k also add multicursors vertically
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('j') => self.multicursor_add_vertical(1),
                KeyCode::Char('k') => self.multicursor_add_vertical(-1),
                _ => {}
            }
            return;
        }

        // Leader key
        if key.code == KeyCode::Char(self.config.leader) && key.modifiers.is_empty() {
            self.pending = Pending::Leader;
            return;
        }

        let count = self.take_count();
        match key.code {
            // Collapse multicursors on <Esc>
            KeyCode::Esc => {
                self.active_mut().cursors.collapse_to_primary();
                self.status_message.clear();
            }

            // Basic Neovim motions (applied simultaneously to ALL cursors!)
            KeyCode::Char('h') | KeyCode::Left => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    motion::move_left(rope, c.head, count)
                });
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    motion::move_right(rope, c.head, count, false)
                });
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_all_cursors(|rope, c| {
                    motion::move_down(rope, c.head, count, &mut c.sticky_col, false)
                });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_all_cursors(|rope, c| {
                    motion::move_up(rope, c.head, count, &mut c.sticky_col, false)
                });
            }
            KeyCode::Char('0') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, line)
                });
            }
            KeyCode::Char('^') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, line)
                });
            }
            KeyCode::Char('$') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, line, false)
                });
            }
            KeyCode::Char('w') => {
                self.move_all_cursors(|rope, c| motion::move_word_forward(rope, c.head, count, false));
            }
            KeyCode::Char('W') => {
                self.move_all_cursors(|rope, c| motion::move_word_forward(rope, c.head, count, true));
            }
            KeyCode::Char('b') => {
                self.move_all_cursors(|rope, c| motion::move_word_backward(rope, c.head, count, false));
            }
            KeyCode::Char('B') => {
                self.move_all_cursors(|rope, c| motion::move_word_backward(rope, c.head, count, true));
            }
            KeyCode::Char('e') => {
                self.move_all_cursors(|rope, c| motion::move_word_end(rope, c.head, count, false));
            }
            KeyCode::Char('E') => {
                self.move_all_cursors(|rope, c| motion::move_word_end(rope, c.head, count, true));
            }
            KeyCode::Char('G') => {
                let target_line = if count > 1 {
                    count - 1
                } else {
                    self.active().line_count().saturating_sub(1)
                };
                self.move_all_cursors(|rope, _| motion::line_start_char(rope, target_line));
            }
            KeyCode::Char('%') => {
                self.move_all_cursors(|rope, c| motion::match_bracket(rope, c.head).unwrap_or(c.head));
            }
            KeyCode::Char('{') => {
                self.move_all_cursors(|rope, c| motion::move_paragraph(rope, c.head, false, count));
            }
            KeyCode::Char('}') => {
                self.move_all_cursors(|rope, c| motion::move_paragraph(rope, c.head, true, count));
            }
            KeyCode::Char('f') => {
                self.pending = Pending::FindChar {
                    forward: true,
                    till: false,
                };
            }
            KeyCode::Char('F') => {
                self.pending = Pending::FindChar {
                    forward: false,
                    till: false,
                };
            }
            KeyCode::Char('t') => {
                self.pending = Pending::FindChar {
                    forward: true,
                    till: true,
                };
            }
            KeyCode::Char('T') => {
                self.pending = Pending::FindChar {
                    forward: false,
                    till: true,
                };
            }
            KeyCode::Char(';') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    self.move_all_cursors(|rope, c| {
                        motion::find_char_on_line(rope, c.head, ch, fwd, till, count).unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char(',') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    self.move_all_cursors(|rope, c| {
                        motion::find_char_on_line(rope, c.head, ch, !fwd, till, count).unwrap_or(c.head)
                    });
                }
            }

            // Insert mode entry (works simultaneously for all cursors!)
            KeyCode::Char('i') => {
                self.start_edit_recording(key);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('a') => {
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
                self.mode = Mode::Insert;
            }
            KeyCode::Char('I') => {
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, l)
                });
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') => {
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
                self.mode = Mode::Insert;
            }
            KeyCode::Char('o') => {
                self.start_edit_recording(key);
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let l = self.active().rope.char_to_line(c.head.min(self.active().rope.len_chars()));
                        let eol = motion::line_last_char(&self.active().rope, l, true);
                        Change::insert(eol, "\n")
                    })
                    .collect();
                // Move cursors to end of line first so Assoc::After lands on the new line
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
                self.apply_tx(Transaction::from_changes(changes), "open line below", Assoc::After);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('O') => {
                self.start_edit_recording(key);
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let l = self.active().rope.char_to_line(c.head.min(self.active().rope.len_chars()));
                        let sol = motion::line_start_char(&self.active().rope, l);
                        Change::insert(sol, "\n")
                    })
                    .collect();
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, l)
                });
                self.apply_tx(Transaction::from_changes(changes), "open line above", Assoc::Before);
                self.mode = Mode::Insert;
            }

            // Edits & Operators
            KeyCode::Char('x') => {
                let mut deleted_all = String::new();
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let len = self.active().rope.len_chars();
                        if c.head < len && self.active().rope.char(c.head) != '\n' {
                            let end = (c.head + count).min(len);
                            deleted_all.push_str(&self.active().rope.slice(c.head..end).to_string());
                            Some(Change::delete(c.head, end))
                        } else {
                            None
                        }
                    })
                    .collect();
                if !changes.is_empty() {
                    let reg = self.active_register.take();
                    self.registers
                        .set_delete(reg, RegisterContent::charwise(deleted_all));
                    self.apply_tx(Transaction::from_changes(changes), "delete char", Assoc::Before);
                }
            }
            KeyCode::Char('r') => self.pending = Pending::ReplaceChar,
            KeyCode::Char('R') => self.mode = Mode::Replace,
            KeyCode::Char('d') => self.pending = Pending::Operator(Operator::Delete),
            KeyCode::Char('c') => self.pending = Pending::Operator(Operator::Change),
            KeyCode::Char('y') => self.pending = Pending::Operator(Operator::Yank),
            KeyCode::Char('D') => {
                self.apply_operator_to_eol(Operator::Delete);
            }
            KeyCode::Char('C') => {
                self.apply_operator_to_eol(Operator::Change);
            }
            KeyCode::Char('p') => self.paste(true),
            KeyCode::Char('P') => self.paste(false),
            KeyCode::Char('J') => self.join_lines(),
            KeyCode::Char('u') => {
                for _ in 0..count {
                    if !self.active_mut().undo() {
                        self.status_message = "Already at oldest change".into();
                        break;
                    }
                }
                self.resync_after_undo();
            }
            KeyCode::Char('.') => self.replay_dot_repeat().await,

            // Visual modes
            KeyCode::Char('v') => {
                self.mode = Mode::Visual;
                for c in self.active_mut().cursors.cursors_mut() {
                    c.anchor = c.head;
                }
            }
            KeyCode::Char('V') => {
                self.mode = Mode::VisualLine;
                for c in self.active_mut().cursors.cursors_mut() {
                    c.anchor = c.head;
                }
            }

            // Prefix keys
            KeyCode::Char('g') => self.pending = Pending::G,
            KeyCode::Char('"') => self.pending = Pending::Register,
            KeyCode::Char(']') => self.pending = Pending::BracketNext,
            KeyCode::Char('[') => self.pending = Pending::BracketPrev,

            // Command & Search
            KeyCode::Char(':') => {
                self.cmd_input.clear();
                self.mode = Mode::Command(CmdKind::Ex);
            }
            KeyCode::Char('/') => {
                self.cmd_input.clear();
                self.mode = Mode::Command(CmdKind::SearchForward);
            }
            KeyCode::Char('?') => {
                self.cmd_input.clear();
                self.mode = Mode::Command(CmdKind::SearchBackward);
            }
            KeyCode::Char('n') => self.search_next(self.last_search_forward),
            KeyCode::Char('N') => self.search_next(!self.last_search_forward),
            KeyCode::Char('*') => self.search_word_under_cursor(true),
            KeyCode::Char('#') => self.search_word_under_cursor(false),

            // `oil.nvim` `-`: open parent directory!
            KeyCode::Char('-') => {
                let target_dir = match &self.active().kind {
                    BufferKind::File(p) => p.parent().map(PathBuf::from),
                    BufferKind::Oil(d) => d.parent().map(PathBuf::from),
                    _ => Some(self.workspace_root.clone()),
                }
                .unwrap_or_else(|| self.workspace_root.clone());
                let _ = self.open_oil(&target_dir, false);
            }

            // LSP Hover `K`
            KeyCode::Char('K') => self.lsp_hover().await,

            _ => {}
        }
    }

    async fn handle_oil_normal_key(&mut self, key: KeyEvent) -> bool {
        let id = self.active_buffer;
        match key.code {
            KeyCode::Enter => {
                let line = self.active().cursor_line_col(self.active().cursors.primary().head).0;
                let text = self.active().text();
                let target = self
                    .oil_views
                    .get(&id)
                    .and_then(|v| v.path_at_line(&text, line));
                if let Some((path, kind)) = target {
                    if kind == EntryKind::Dir {
                        let show = self.oil_views.get(&id).map(|v| v.show_hidden).unwrap_or(false);
                        let _ = self.open_oil(&path, show);
                    } else {
                        let _ = self.open_path(&path).await;
                    }
                }
                true
            }
            KeyCode::Char('?') => {
                self.overlay = Some(Overlay::Popup {
                    title: "oil.nvim Help".into(),
                    lines: vec![
                        "<CR>  Open file or directory".into(),
                        "-     Open parent directory".into(),
                        "g.    Toggle hidden files".into(),
                        ":w    Preview & apply FS changes (create/rename/copy/move/delete)".into(),
                    ],
                });
                true
            }
            _ => false,
        }
    }

    async fn handle_fugitive_normal_key(&mut self, key: KeyEvent) -> bool {
        let id = self.active_buffer;
        let line = self.active().cursor_line_col(self.active().cursors.primary().head).0;
        let entry = self
            .git_status_views
            .get(&id)
            .and_then(|(_, map)| map.get(line).cloned().flatten());

        match key.code {
            KeyCode::Char('s') => {
                if let Some(e) = entry {
                    if let Some((view, map)) = self.git_status_views.get_mut(&id) {
                        if let Ok(()) = view.stage_entry(&e) {
                            let (txt, new_map) = view.render();
                            *map = new_map;
                            self.buffers.get_mut(&id).unwrap().set_virtual_content(&txt);
                            self.status_message = format!("Staged {}", e.path);
                        }
                    }
                }
                true
            }
            KeyCode::Char('u') => {
                if let Some(e) = entry {
                    if let Some((view, map)) = self.git_status_views.get_mut(&id) {
                        if let Ok(()) = view.unstage_entry(&e) {
                            let (txt, new_map) = view.render();
                            *map = new_map;
                            self.buffers.get_mut(&id).unwrap().set_virtual_content(&txt);
                            self.status_message = format!("Unstaged {}", e.path);
                        }
                    }
                }
                true
            }
            KeyCode::Char('-') => {
                if let Some(e) = entry {
                    if let Some((view, map)) = self.git_status_views.get_mut(&id) {
                        if let Ok(()) = view.toggle_stage(&e) {
                            let (txt, new_map) = view.render();
                            *map = new_map;
                            self.buffers.get_mut(&id).unwrap().set_virtual_content(&txt);
                        }
                    }
                }
                true
            }
            KeyCode::Char('=') => {
                if let Some(e) = entry {
                    if let Some((view, map)) = self.git_status_views.get_mut(&id) {
                        view.toggle_inline_diff(&e);
                        let (txt, new_map) = view.render();
                        *map = new_map;
                        self.buffers.get_mut(&id).unwrap().set_virtual_content(&txt);
                    }
                }
                true
            }
            KeyCode::Char('X') => {
                if let Some(e) = entry {
                    if let Some((view, map)) = self.git_status_views.get_mut(&id) {
                        if let Ok(()) = view.discard_entry(&e) {
                            let (txt, new_map) = view.render();
                            *map = new_map;
                            self.buffers.get_mut(&id).unwrap().set_virtual_content(&txt);
                            self.status_message = format!("Discarded {}", e.path);
                        }
                    }
                }
                true
            }
            KeyCode::Char('c') => {
                self.pending = Pending::FugitiveC;
                true
            }
            KeyCode::Char('r') => {
                if let Some((view, map)) = self.git_status_views.get_mut(&id) {
                    if view.refresh().is_ok() {
                        let (txt, new_map) = view.render();
                        *map = new_map;
                        self.buffers.get_mut(&id).unwrap().set_virtual_content(&txt);
                        self.status_message = "Refreshed git status".into();
                    }
                }
                true
            }
            KeyCode::Enter => {
                if let Some(e) = entry {
                    if let Some(root) = self.git_root.clone() {
                        let _ = self.open_path(root.join(&e.path)).await;
                    }
                }
                true
            }
            KeyCode::Char('q') => {
                if let Some(prev) = self.previous_buffer {
                    self.switch_buffer(prev);
                }
                true
            }
            _ => false,
        }
    }

    fn handle_undotree_normal_key(&mut self, key: KeyEvent) -> bool {
        let id = self.active_buffer;
        match key.code {
            KeyCode::Enter => {
                let line = self.active().cursor_line_col(self.active().cursors.primary().head).0;
                if let Some((target_id, mapping)) = self.undotree_maps.get(&id).cloned() {
                    if let Some(Some(node_id)) = mapping.get(line).copied() {
                        if let Some(target_buf) = self.buffers.get_mut(&target_id) {
                            if let Some(cursors) =
                                target_buf.undo_tree.jump_to(&mut target_buf.rope, node_id)
                            {
                                target_buf.cursors = cursors;
                                target_buf.version += 1;
                                target_buf.dirty = !target_buf.undo_tree.is_at_saved();
                            }
                            let (txt, new_map) = target_buf.undo_tree.render_tree();
                            self.undotree_maps.insert(id, (target_id, new_map));
                            if let Some(ut_buf) = self.buffers.get_mut(&id) {
                                ut_buf.set_virtual_content(&txt);
                            }
                            self.status_message =
                                format!("Undotree: jumped buffer to node #{}", node_id.0);
                        }
                    }
                }
                true
            }
            KeyCode::Char('q') => {
                if let Some(target_id) = self.undotree_maps.get(&id).map(|(t, _)| *t) {
                    self.switch_buffer(target_id);
                }
                true
            }
            _ => false,
        }
    }

    fn open_git_commit_buffer(&mut self, repo_root: PathBuf, amend: bool) {
        let template = "\n# Please enter the commit message for your changes.\n# Lines starting with '#' will be ignored. Save (:w) to commit.\n";
        let id = self.create_buffer(BufferKind::GitCommit { repo_root, amend }, template);
        self.switch_buffer(id);
        self.mode = Mode::Insert;
    }

    async fn handle_insert_key(&mut self, key: KeyEvent) {
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                self.mode = Mode::Normal;
                self.finish_edit_recording();
                self.completion_items = None;
                self.overlay = None;
                // Neovim convention: leaving Insert mode steps cursor 1 left if not at line start
                self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
            }
            (KeyModifiers::CONTROL, KeyCode::Char(' ')) => {
                self.lsp_trigger_completion().await;
            }
            (_, KeyCode::Enter) => {
                self.insert_text_at_all_cursors("\n");
            }
            (_, KeyCode::Tab) => {
                let spaces = " ".repeat(self.config.tab_size);
                self.insert_text_at_all_cursors(&spaces);
            }
            (_, KeyCode::Backspace) => {
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        if c.head > 0 {
                            Some(Change::delete(c.head - 1, c.head))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "backspace", Assoc::Before);
            }
            (_, KeyCode::Char(c)) => {
                let s = c.to_string();
                self.insert_text_at_all_cursors(&s);
            }
            _ => {}
        }
    }

    fn insert_text_at_all_cursors(&mut self, text: &str) {
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| Change::insert(c.head, text))
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "insert", Assoc::After);
    }

    fn handle_replace_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc => self.mode = Mode::Normal,
            KeyCode::Char(ch) => {
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let len = self.active().rope.len_chars();
                        if c.head < len && self.active().rope.char(c.head) != '\n' {
                            Change::new(c.head, c.head + 1, ch.to_string())
                        } else {
                            Change::insert(c.head, ch.to_string())
                        }
                    })
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "replace", Assoc::After);
            }
            _ => {}
        }
    }

    fn handle_visual_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
            self.multicursor_add_next_occurrence();
            return;
        }
        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.active_mut().cursors.collapse_selections();
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.move_visual_heads(|rope, c| motion::move_left(rope, c.head, 1));
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.move_visual_heads(|rope, c| motion::move_right(rope, c.head, 1, false));
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.move_visual_heads(|rope, c| {
                    motion::move_down(rope, c.head, 1, &mut c.sticky_col, false)
                });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.move_visual_heads(|rope, c| {
                    motion::move_up(rope, c.head, 1, &mut c.sticky_col, false)
                });
            }
            KeyCode::Char('w') => {
                self.move_visual_heads(|rope, c| motion::move_word_forward(rope, c.head, 1, false));
            }
            KeyCode::Char('b') => {
                self.move_visual_heads(|rope, c| motion::move_word_backward(rope, c.head, 1, false));
            }
            KeyCode::Char('e') => {
                self.move_visual_heads(|rope, c| motion::move_word_end(rope, c.head, 1, false));
            }
            KeyCode::Char('$') => {
                self.move_visual_heads(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, false)
                });
            }
            KeyCode::Char('0') => {
                self.move_visual_heads(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, l)
                });
            }
            // Visual-Block simultaneous multi-cursor `I` / `A`!
            KeyCode::Char('I') if self.mode == Mode::VisualBlock => {
                self.spawn_visual_block_cursors(false);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') if self.mode == Mode::VisualBlock => {
                self.spawn_visual_block_cursors(true);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('d') | KeyCode::Char('x') => {
                self.apply_visual_operator(Operator::Delete);
            }
            KeyCode::Char('c') => {
                self.apply_visual_operator(Operator::Change);
            }
            KeyCode::Char('y') => {
                self.apply_visual_operator(Operator::Yank);
            }
            _ => {}
        }
    }

    fn spawn_visual_block_cursors(&mut self, at_right_edge: bool) {
        let buf = self.active();
        let primary = *buf.cursors.primary();
        let (l1, c1) = buf.cursor_line_col(primary.anchor);
        let (l2, c2) = buf.cursor_line_col(primary.head);
        let min_l = l1.min(l2);
        let max_l = l1.max(l2);
        let target_col = if at_right_edge { c1.max(c2) + 1 } else { c1.min(c2) };

        let mut cursors = Vec::new();
        for line in min_l..=max_l {
            let start = motion::line_start_char(&buf.rope, line);
            let eol = motion::line_last_char(&buf.rope, line, true);
            let pos = (start + target_col).min(eol);
            cursors.push(Cursor::point(pos));
        }
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
    }

    fn apply_visual_operator(&mut self, op: Operator) {
        let is_line = self.mode == Mode::VisualLine;
        let buf = self.active();
        let len = buf.rope.len_chars();
        let mut ranges = Vec::new();
        let mut yanked = String::new();

        for c in buf.cursors.cursors() {
            let (s, e) = c.range();
            let (rs, re) = if is_line {
                let sl = buf.rope.char_to_line(s.min(len));
                let el = buf.rope.char_to_line(e.min(len));
                let start = buf.rope.line_to_char(sl);
                let end = if el + 1 < buf.rope.len_lines() {
                    buf.rope.line_to_char(el + 1)
                } else {
                    len
                };
                (start, end)
            } else {
                (s, (e + 1).min(len))
            };
            yanked.push_str(&buf.rope.slice(rs..re).to_string());
            ranges.push((rs, re));
        }

        let content = if is_line {
            RegisterContent::linewise(yanked)
        } else {
            RegisterContent::charwise(yanked)
        };
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.registers.set_yank(reg, content);
                self.mode = Mode::Normal;
                self.active_mut().cursors.collapse_selections();
            }
            Operator::Delete | Operator::Change => {
                self.registers.set_delete(reg, content);
                let changes = ranges.into_iter().map(|(s, e)| Change::delete(s, e)).collect();
                self.apply_tx(Transaction::from_changes(changes), "visual edit", Assoc::Before);
                self.active_mut().cursors.collapse_selections();
                self.mode = if op == Operator::Change {
                    Mode::Insert
                } else {
                    Mode::Normal
                };
            }
        }
    }

    fn handle_operator_motion(&mut self, op: Operator, key: KeyEvent) {
        let count = self.take_count();
        match key.code {
            KeyCode::Char('i') => {
                self.pending = Pending::OperatorTextObj(op, true);
                return;
            }
            KeyCode::Char('a') => {
                self.pending = Pending::OperatorTextObj(op, false);
                return;
            }
            KeyCode::Char('d') if op == Operator::Delete => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Delete, count);
                return;
            }
            KeyCode::Char('c') if op == Operator::Change => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Change, count);
                return;
            }
            KeyCode::Char('y') if op == Operator::Yank => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Yank, count);
                return;
            }
            _ => {
                self.pending = Pending::None;
            }
        }

        let buf = self.active();
        let len = buf.rope.len_chars();
        let mut ranges = Vec::new();
        for c in buf.cursors.cursors() {
            let start = c.head.min(len);
            let end = match key.code {
                KeyCode::Char('w') => motion::move_word_forward(&buf.rope, start, count, false),
                KeyCode::Char('W') => motion::move_word_forward(&buf.rope, start, count, true),
                KeyCode::Char('e') => {
                    (motion::move_word_end(&buf.rope, start, count, false) + 1).min(len)
                }
                KeyCode::Char('b') => motion::move_word_backward(&buf.rope, start, count, false),
                KeyCode::Char('$') => {
                    let l = buf.rope.char_to_line(start);
                    motion::line_last_char(&buf.rope, l, true)
                }
                KeyCode::Char('0') => {
                    let l = buf.rope.char_to_line(start);
                    motion::line_start_char(&buf.rope, l)
                }
                KeyCode::Char('%') => motion::match_bracket(&buf.rope, start)
                    .map(|p| (p + 1).min(len))
                    .unwrap_or(start),
                _ => start,
            };
            let (rs, re) = if start <= end { (start, end) } else { (end, start) };
            if rs < re {
                ranges.push((rs, re));
            }
        }
        self.apply_operator_ranges(op, ranges, false);
    }

    fn apply_operator_text_object(&mut self, op: Operator, inner: bool, obj: char) {
        let id = self.active_buffer;
        let buf = &self.buffers[&id];
        let mut ranges = Vec::new();

        for c in buf.cursors.cursors() {
            // Tree-sitter text objects: `af`/`if` (function), `ac`/`ic` (class/struct), `aa`/`ia` (parameter)
            let ts_capture = match (obj, inner) {
                ('f', false) => Some("function.outer"),
                ('f', true) => Some("function.inner"),
                ('c', false) => Some("class.outer"),
                ('c', true) => Some("class.inner"),
                ('a', false) => Some("parameter.outer"),
                ('a', true) => Some("parameter.inner"),
                _ => None,
            };

            let range = if let Some(cap) = ts_capture {
                self.syntax_states.get_mut(&id).and_then(|st| {
                    let byte_pos = buf.rope.char_to_byte(c.head.min(buf.rope.len_chars()));
                    let (sb, eb) = st.text_object_at(&buf.rope, &self.syntax_registry, byte_pos, cap)?;
                    Some((buf.rope.byte_to_char(sb), buf.rope.byte_to_char(eb)))
                })
            } else {
                motion::text_object_range(&buf.rope, c.head, inner, obj)
            };

            if let Some((s, e)) = range {
                ranges.push((s, e));
            }
        }

        self.apply_operator_ranges(op, ranges, false);
    }

    fn apply_operator_to_eol(&mut self, op: Operator) {
        let buf = self.active();
        let ranges = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let l = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                let eol = motion::line_last_char(&buf.rope, l, true);
                if c.head < eol {
                    Some((c.head, eol))
                } else {
                    None
                }
            })
            .collect();
        self.apply_operator_ranges(op, ranges, false);
    }

    fn apply_linewise_operator(&mut self, op: Operator, count: usize) {
        let buf = self.active();
        let total_lines = buf.rope.len_lines();
        let len = buf.rope.len_chars();
        let mut ranges = Vec::new();
        for c in buf.cursors.cursors() {
            let sl = buf.rope.char_to_line(c.head.min(len));
            let el = (sl + count - 1).min(total_lines.saturating_sub(1));
            let start = buf.rope.line_to_char(sl);
            let end = if op == Operator::Change {
                motion::line_last_char(&buf.rope, el, true)
            } else if el + 1 < total_lines {
                buf.rope.line_to_char(el + 1)
            } else {
                len
            };
            ranges.push((start, end));
        }
        self.apply_operator_ranges(op, ranges, true);
    }

    fn apply_operator_ranges(&mut self, op: Operator, ranges: Vec<(usize, usize)>, linewise: bool) {
        if ranges.is_empty() {
            return;
        }
        let yanked: String = ranges
            .iter()
            .map(|&(s, e)| self.active().rope.slice(s..e).to_string())
            .collect();
        let content = if linewise {
            RegisterContent::linewise(yanked)
        } else {
            RegisterContent::charwise(yanked)
        };
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.registers.set_yank(reg, content);
                self.status_message = "Yanked".into();
            }
            Operator::Delete => {
                self.registers.set_delete(reg, content);
                let changes = ranges.into_iter().map(|(s, e)| Change::delete(s, e)).collect();
                self.apply_tx(Transaction::from_changes(changes), "delete", Assoc::Before);
            }
            Operator::Change => {
                self.registers.set_delete(reg, content);
                let changes = ranges.into_iter().map(|(s, e)| Change::delete(s, e)).collect();
                self.apply_tx(Transaction::from_changes(changes), "change", Assoc::Before);
                self.mode = Mode::Insert;
            }
        }
    }

    fn paste(&mut self, after: bool) {
        let reg = self.active_register.take();
        let Some(content) = self.registers.get(reg).cloned() else {
            return;
        };
        if content.text.is_empty() {
            return;
        }
        let buf = self.active();
        let len = buf.rope.len_chars();
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                if content.linewise {
                    let l = buf.rope.char_to_line(c.head.min(len));
                    let pos = if after {
                        if l + 1 < buf.rope.len_lines() {
                            buf.rope.line_to_char(l + 1)
                        } else {
                            len
                        }
                    } else {
                        buf.rope.line_to_char(l)
                    };
                    Change::insert(pos, content.text.clone())
                } else {
                    let pos = if after {
                        motion::move_right(&buf.rope, c.head, 1, true)
                    } else {
                        c.head
                    };
                    Change::insert(pos, content.text.clone())
                }
            })
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "paste", Assoc::After);
    }

    fn join_lines(&mut self) {
        let buf = self.active();
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let l = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                if l + 1 >= buf.rope.len_lines() {
                    return None;
                }
                let eol = motion::line_last_char(&buf.rope, l, true);
                let next_non_blank = motion::line_first_non_blank(&buf.rope, l + 1);
                Some(Change::new(eol, next_non_blank, " "))
            })
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "join lines", Assoc::Before);
    }

    /// Simultaneous Multicursor `<C-n>`: selects word under primary cursor & adds next occurrence.
    pub fn multicursor_add_next_occurrence(&mut self) {
        let buf = self.active();
        let primary = *buf.cursors.primary();
        let (start, end) = if !primary.is_collapsed() {
            let (s, e) = primary.range();
            (s, (e + 1).min(buf.rope.len_chars()))
        } else if let Some(r) = motion::word_range_at(&buf.rope, primary.head, false) {
            r
        } else {
            return;
        };
        let needle = buf.rope.slice(start..end).to_string();
        let matches = motion::find_all_occurrences(&buf.rope, &needle);
        if matches.is_empty() {
            return;
        }
        // Find next occurrence not yet covered by an existing cursor
        let existing_starts: Vec<usize> = buf.cursors.cursors().iter().map(|c| c.range().0).collect();
        let next = matches
            .iter()
            .find(|&&(ms, _)| ms > start && !existing_starts.contains(&ms))
            .or_else(|| matches.iter().find(|&&(ms, _)| !existing_starts.contains(&ms)));

        if let Some(&(ns, _ne)) = next {
            self.active_mut().cursors.add_cursor(Cursor::point(ns));
            self.status_message = format!("{} cursors active", self.active().cursors.len());
        }
    }

    /// Simultaneous Multicursor vertical add (`<C-Down>` / `<C-Up>` or `<M-j>` / `<M-k>`).
    pub fn multicursor_add_vertical(&mut self, delta: isize) {
        let buf = self.active();
        let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
        let target_line = (line as isize + delta)
            .clamp(0, buf.line_count().saturating_sub(1) as isize) as usize;
        if target_line == line {
            return;
        }
        let start = motion::line_start_char(&buf.rope, target_line);
        let end = motion::line_last_char(&buf.rope, target_line, false);
        let pos = (start + col).min(end);
        self.active_mut().cursors.add_cursor(Cursor::point(pos));
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    async fn handle_command_key(&mut self, key: KeyEvent, kind: CmdKind) {
        match key.code {
            KeyCode::Esc => {
                self.cmd_input.clear();
                self.mode = Mode::Normal;
            }
            KeyCode::Backspace => {
                if self.cmd_input.pop().is_none() {
                    self.mode = Mode::Normal;
                }
            }
            KeyCode::Enter => {
                let input = std::mem::take(&mut self.cmd_input);
                self.mode = Mode::Normal;
                match kind {
                    CmdKind::Ex => self.execute_ex_command(&input).await,
                    CmdKind::SearchForward => {
                        self.last_search = input;
                        self.last_search_forward = true;
                        self.search_next(true);
                    }
                    CmdKind::SearchBackward => {
                        self.last_search = input;
                        self.last_search_forward = false;
                        self.search_next(false);
                    }
                }
            }
            KeyCode::Char(c) => self.cmd_input.push(c),
            _ => {}
        }
    }

    /// Executes Neovim Ex commands (`:w`, `:q`, `:Oil`, `:Undotree`, `:Git`, `:Format`, etc.).
    pub async fn execute_ex_command(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();

        match cmd {
            "w" | "write" => self.save_active_buffer(if arg.is_empty() { None } else { Some(arg) }).await,
            "q" | "quit" => {
                if self.active().dirty {
                    self.status_message = "No write since last change (add ! to override)".into();
                } else {
                    self.should_quit = true;
                }
            }
            "q!" | "quit!" => self.should_quit = true,
            "wq" | "x" => {
                self.save_active_buffer(None).await;
                if !self.active().dirty {
                    self.should_quit = true;
                }
            }
            "e" | "edit" => {
                if !arg.is_empty() {
                    if let Err(e) = self.open_path(arg).await {
                        self.status_message = format!("Error opening {arg}: {e}");
                    }
                }
            }
            "bn" | "bnext" => self.cycle_buffer(1),
            "bp" | "bprev" => self.cycle_buffer(-1),
            "Undotree" | "undotree" => {
                self.open_undotree();
            }
            "Oil" | "oil" => {
                let dir = if arg.is_empty() {
                    self.workspace_root.clone()
                } else {
                    PathBuf::from(arg)
                };
                if let Err(e) = self.open_oil(&dir, false) {
                    self.status_message = format!("oil error: {e}");
                }
            }
            "Format" | "format" => self.format_active_buffer().await,
            "FindFiles" => self.open_finder(PickerKind::FindFiles),
            "LiveGrep" => self.open_finder(PickerKind::LiveGrep),
            "Buffers" => self.open_finder(PickerKind::Buffers),
            "Git" | "G" => {
                if arg.is_empty() {
                    if let Err(e) = self.open_git_status() {
                        self.status_message = format!("Git error: {e}");
                    }
                } else if let Some(root) = self.git_root.clone() {
                    let args: Vec<&str> = arg.split_whitespace().collect();
                    match vee_git::run_git(&root, &args) {
                        Ok(out) => {
                            let id = self.create_buffer(
                                BufferKind::Scratch(format!("git {arg}")),
                                &out,
                            );
                            self.switch_buffer(id);
                        }
                        Err(e) => self.status_message = format!("{e}"),
                    }
                }
            }
            "Gwrite" | "Gw" => {
                self.save_active_buffer(None).await;
                if let (Some(root), Some(path)) =
                    (self.git_root.clone(), self.active().kind.file_path().map(PathBuf::from))
                {
                    match vee_git::git_write(&root, &path) {
                        Ok(_) => {
                            self.reload_git_base_and_signs(self.active_buffer);
                            self.status_message = format!("Gwrite: staged {}", path.display());
                        }
                        Err(e) => self.status_message = format!("Gwrite error: {e}"),
                    }
                }
            }
            "Gread" | "Gr" => {
                if let (Some(root), Some(path)) =
                    (self.git_root.clone(), self.active().kind.file_path().map(PathBuf::from))
                {
                    match vee_git::git_read(&root, &path) {
                        Ok(orig) => {
                            let tx = diff_to_transaction(&self.active().text(), &orig);
                            self.apply_tx(tx, "Gread", Assoc::Before);
                            self.status_message = "Gread: restored from git index".into();
                        }
                        Err(e) => self.status_message = format!("Gread error: {e}"),
                    }
                }
            }
            "GMove" => {
                if !arg.is_empty() {
                    if let (Some(root), Some(path)) =
                        (self.git_root.clone(), self.active().kind.file_path().map(PathBuf::from))
                    {
                        let dst = root.join(arg);
                        match vee_git::git_move(&root, &path, &dst) {
                            Ok(_) => {
                                self.active_mut().kind = BufferKind::File(dst);
                                self.status_message = format!("GMove -> {arg}");
                            }
                            Err(e) => self.status_message = format!("GMove error: {e}"),
                        }
                    }
                }
            }
            "GDelete" => {
                if let (Some(root), Some(path)) =
                    (self.git_root.clone(), self.active().kind.file_path().map(PathBuf::from))
                {
                    match vee_git::git_delete(&root, &path) {
                        Ok(_) => self.status_message = format!("GDelete: removed {}", path.display()),
                        Err(e) => self.status_message = format!("GDelete error: {e}"),
                    }
                }
            }
            "Gblame" => {
                if let (Some(root), Some(path)) =
                    (self.git_root.clone(), self.active().kind.file_path().map(PathBuf::from))
                {
                    match vee_git::git_blame(&root, &path) {
                        Ok(out) => {
                            let id = self.create_buffer(
                                BufferKind::GitBlame {
                                    path,
                                    repo_root: root,
                                },
                                &out,
                            );
                            self.switch_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Gblame error: {e}"),
                    }
                }
            }
            "Gclog" => {
                if let Some(root) = self.git_root.clone() {
                    match vee_git::git_log(&root) {
                        Ok(out) => {
                            let id = self.create_buffer(BufferKind::GitLog { repo_root: root }, &out);
                            self.switch_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Gclog error: {e}"),
                    }
                }
            }
            "Gdiff" | "Gdiffsplit" => {
                if let Some(root) = self.git_root.clone() {
                    let path = self.active().kind.file_path().map(PathBuf::from);
                    match vee_git::git_diff(&root, path.as_deref()) {
                        Ok(out) => {
                            let title = path
                                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                                .unwrap_or_else(|| "repo".into());
                            let id = self.create_buffer(
                                BufferKind::GitDiff {
                                    title,
                                    repo_root: root,
                                },
                                &out,
                            );
                            self.switch_buffer(id);
                        }
                        Err(e) => self.status_message = format!("Gdiff error: {e}"),
                    }
                }
            }
            "LspInfo" => {
                let active_lsps: Vec<String> = self.lsp_clients.keys().cloned().collect();
                self.status_message = if active_lsps.is_empty() {
                    "LSP: no active servers".into()
                } else {
                    format!("LSP active: {}", active_lsps.join(", "))
                };
            }
            "set" => match arg {
                "nu" | "number" => self.config.show_line_numbers = true,
                "nonu" | "nonumber" => self.config.show_line_numbers = false,
                "rnu" | "relativenumber" => self.config.relative_line_numbers = true,
                "nornu" | "norelativenumber" => self.config.relative_line_numbers = false,
                _ => self.status_message = format!("Unknown option: {arg}"),
            },
            _ => self.status_message = format!("Not an editor command: {cmd}"),
        }
    }

    async fn save_active_buffer(&mut self, path_override: Option<&str>) {
        let id = self.active_buffer;
        let kind = self.active().kind.clone();

        match kind {
            BufferKind::Oil(_) => {
                let text = self.active().text();
                if let Some(view) = self.oil_views.get(&id) {
                    let ops = view.plan_operations(&text);
                    if ops.is_empty() {
                        self.status_message = "oil: no filesystem changes".into();
                        return;
                    }
                    let mut lines: Vec<String> = ops.iter().map(|o| o.describe(&view.dir)).collect();
                    lines.push(String::new());
                    lines.push("Apply these filesystem changes? [y/N]".into());
                    self.pending_oil_ops = Some((id, ops));
                    self.overlay = Some(Overlay::Confirm {
                        title: "Confirm oil.nvim changes".into(),
                        lines,
                    });
                }
            }
            BufferKind::GitCommit { repo_root, amend } => {
                let msg = self.active().text();
                match vee_git::git_commit(&repo_root, &msg, amend) {
                    Ok(out) => {
                        self.active_mut().mark_saved();
                        self.status_message = out.lines().next().unwrap_or("Committed").into();
                        let _ = self.open_git_status();
                    }
                    Err(e) => self.status_message = format!("Commit failed: {e}"),
                }
            }
            BufferKind::File(existing_path) => {
                if self.config.format_on_save {
                    self.format_active_buffer().await;
                }
                let target = path_override
                    .map(PathBuf::from)
                    .unwrap_or(existing_path);
                let text = self.active().text();
                match std::fs::write(&target, &text) {
                    Ok(()) => {
                        self.active_mut().mark_saved();
                        self.reload_git_base_and_signs(id);
                        if let Some(lang) = self.active().language.clone() {
                            if let Some(client) = self.lsp_clients.get(&lang) {
                                let _ = client.did_save(&target);
                            }
                        }
                        self.status_message =
                            format!("\"{}\" {}B written", target.display(), text.len());
                    }
                    Err(e) => self.status_message = format!("Write error: {e}"),
                }
            }
            BufferKind::Scratch(_) => {
                if let Some(p) = path_override {
                    let target = PathBuf::from(p);
                    let text = self.active().text();
                    if let Ok(()) = std::fs::write(&target, &text) {
                        self.active_mut().kind = BufferKind::File(target.clone());
                        self.active_mut().mark_saved();
                        self.status_message = format!("\"{}\" written", target.display());
                    }
                } else {
                    self.status_message = "No file name (use :w <path>)".into();
                }
            }
            _ => {
                self.status_message = "Buffer is read-only".into();
            }
        }
    }

    async fn format_active_buffer(&mut self) {
        let Some(lang) = self.active().language.clone() else {
            self.status_message = "Format: unknown language".into();
            return;
        };
        let original = self.active().text();
        if let Some(spec) = self.languages.formatter_for(&lang) {
            match run_external_formatter(&spec, &original).await {
                Ok(formatted) => {
                    let tx = diff_to_transaction(&original, &formatted);
                    self.apply_tx(tx, "format", Assoc::Before);
                    self.status_message = format!("Formatted with {}", spec.command);
                    return;
                }
                Err(e) => {
                    self.status_message = format!("External formatter failed ({e}), trying LSP...");
                }
            }
        }
        // Fallback to LSP formatting
        if let (Some(client), Some(path)) = (
            self.lsp_clients.get(&lang).cloned(),
            self.active().kind.file_path().map(PathBuf::from),
        ) {
            if let Ok(edits) = client.formatting(&path, self.config.tab_size).await {
                let buf = self.active();
                let changes: Vec<Change> = edits
                    .into_iter()
                    .map(|(sl, sc, el, ec, new_text)| {
                        let from = (motion::line_start_char(&buf.rope, sl) + sc)
                            .min(buf.rope.len_chars());
                        let to = (motion::line_start_char(&buf.rope, el) + ec)
                            .min(buf.rope.len_chars());
                        Change::new(from, to, new_text)
                    })
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "lsp format", Assoc::Before);
                self.status_message = "Formatted with LSP".into();
            }
        }
    }

    // ========================================================================
    // Git Hunks & LSP Features
    // ========================================================================

    fn jump_git_hunk(&mut self, forward: bool) {
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let target = self.git_hunks.get(&self.active_buffer).and_then(|hunks| {
            if forward {
                vee_git::next_hunk_line(hunks, cur_line)
            } else {
                vee_git::prev_hunk_line(hunks, cur_line)
            }
        });
        if let Some(line) = target {
            let pos = motion::line_start_char(&self.active().rope, line);
            self.active_mut().cursors = CursorSet::single(Cursor::point(pos));
        }
    }

    fn current_hunk(&self) -> Option<GitHunk> {
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let hunks = self.git_hunks.get(&self.active_buffer)?;
        hunks
            .iter()
            .find(|h| {
                let end = h.new_start + h.new_len.max(1);
                cur_line >= h.new_start && cur_line <= end
            })
            .cloned()
    }

    fn git_stage_current_hunk(&mut self) {
        let Some(hunk) = self.current_hunk() else {
            self.status_message = "No git hunk at cursor".into();
            return;
        };
        if let (Some(root), Some(path)) = (
            self.git_root.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) {
            match vee_git::stage_hunk(&root, &path, &hunk) {
                Ok(()) => {
                    self.reload_git_base_and_signs(self.active_buffer);
                    self.status_message = "Staged hunk".into();
                }
                Err(e) => self.status_message = format!("Stage hunk failed: {e}"),
            }
        }
    }

    fn git_reset_current_hunk(&mut self) {
        let Some(hunk) = self.current_hunk() else {
            return;
        };
        let buf = self.active();
        let start = motion::line_start_char(&buf.rope, hunk.new_start);
        let end = if hunk.new_start + hunk.new_len < buf.rope.len_lines() {
            buf.rope.line_to_char(hunk.new_start + hunk.new_len)
        } else {
            buf.rope.len_chars()
        };
        let replacement: String = hunk.old_lines.concat();
        self.apply_tx(
            Transaction::from_changes(vec![Change::new(start, end, replacement)]),
            "reset hunk",
            Assoc::Before,
        );
        self.status_message = "Reset hunk".into();
    }

    fn git_preview_current_hunk(&mut self) {
        if let Some(hunk) = self.current_hunk() {
            self.overlay = Some(Overlay::Popup {
                title: "Git Hunk Preview".into(),
                lines: hunk.unified_preview(),
            });
        }
    }

    fn git_blame_current_line(&mut self) {
        let line_1 = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0
            + 1;
        if let (Some(root), Some(path)) = (
            self.git_root.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) {
            if let Ok(out) = vee_git::blame_line(&root, &path, line_1) {
                let lines: Vec<String> = out.lines().take(12).map(String::from).collect();
                self.overlay = Some(Overlay::Popup {
                    title: format!("Git Blame (line {line_1})"),
                    lines,
                });
            }
        }
    }

    fn jump_diagnostic(&mut self, forward: bool) {
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let diags = &self.active().diagnostics;
        let target = if forward {
            diags
                .iter()
                .find(|d| d.line > cur_line)
                .or_else(|| diags.first())
        } else {
            diags
                .iter()
                .rev()
                .find(|d| d.line < cur_line)
                .or_else(|| diags.last())
        };
        if let Some(d) = target.cloned() {
            let pos = (motion::line_start_char(&self.active().rope, d.line) + d.col)
                .min(self.active().rope.len_chars());
            self.active_mut().cursors = CursorSet::single(Cursor::point(pos));
            self.status_message = format!(
                "{}: {}",
                match d.severity {
                    DiagnosticSeverity::Error => "ERROR",
                    DiagnosticSeverity::Warning => "WARN",
                    DiagnosticSeverity::Info => "INFO",
                    DiagnosticSeverity::Hint => "HINT",
                },
                d.message
            );
        }
    }

    async fn lsp_hover(&mut self) {
        let (Some(lang), Some(path)) = (
            self.active().language.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) else {
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        if let Ok(Some(text)) = client.hover(&path, line, col).await {
            self.overlay = Some(Overlay::Popup {
                title: "LSP Hover".into(),
                lines: text.lines().map(String::from).collect(),
            });
        }
    }

    async fn lsp_goto_definition(&mut self) {
        let (Some(lang), Some(path)) = (
            self.active().language.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) else {
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        if let Ok(Some((dst_path, dst_line, dst_col))) =
            client.goto_definition(&path, line, col).await
        {
            if self.open_path(&dst_path).await.is_ok() {
                let pos = (motion::line_start_char(&self.active().rope, dst_line) + dst_col)
                    .min(self.active().rope.len_chars());
                self.active_mut().cursors = CursorSet::single(Cursor::point(pos));
            }
        }
    }

    async fn lsp_references(&mut self) {
        let (Some(lang), Some(path)) = (
            self.active().language.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) else {
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        if let Ok(locs) = client.references(&path, line, col).await {
            self.open_finder(PickerKind::LspSymbols);
            if let Some(s) = &mut self.finder {
                s.all_items = locs
                    .into_iter()
                    .map(|(p, l, c)| PickerItem {
                        display: format!("{}:{}", p.display(), l + 1),
                        path: Some(p),
                        line: Some(l),
                        col: Some(c),
                        buffer_id: None,
                        preview_override: None,
                    })
                    .collect();
            }
            self.update_finder_results();
        }
    }

    async fn lsp_document_symbols(&mut self) {
        let (Some(lang), Some(path)) = (
            self.active().language.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) else {
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };
        if let Ok(syms) = client.document_symbols(&path).await {
            self.open_finder(PickerKind::LspSymbols);
            if let Some(s) = &mut self.finder {
                s.all_items = syms
                    .into_iter()
                    .map(|(name, l)| PickerItem {
                        display: format!("{name} (line {})", l + 1),
                        path: Some(path.clone()),
                        line: Some(l),
                        col: Some(0),
                        buffer_id: Some(self.active_buffer),
                        preview_override: None,
                    })
                    .collect();
            }
            self.update_finder_results();
        }
    }

    async fn lsp_trigger_completion(&mut self) {
        let (Some(lang), Some(path)) = (
            self.active().language.clone(),
            self.active().kind.file_path().map(PathBuf::from),
        ) else {
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        if let Ok(items) = client.completion(&path, line, col).await {
            if !items.is_empty() {
                self.completion_items = Some((items.clone(), 0));
                self.overlay = Some(Overlay::Completion {
                    items,
                    selected: 0,
                    anchor_x: 10,
                    anchor_y: 5,
                });
            }
        }
    }

    // ========================================================================
    // Helpers
    // ========================================================================

    fn take_count(&mut self) -> usize {
        self.count.take().unwrap_or(1).max(1)
    }

    fn move_all_cursors<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            let new_head = f(&buf.rope, c);
            c.head = new_head;
            c.anchor = new_head;
        }
        let p = *buf.cursors.primary();
        buf.cursors.normalize(p);
    }

    fn move_visual_heads<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            c.head = f(&buf.rope, c);
        }
    }

    fn search_next(&mut self, forward: bool) {
        if self.last_search.is_empty() {
            return;
        }
        let matches = motion::find_all_occurrences(&self.active().rope, &self.last_search);
        if matches.is_empty() {
            self.status_message = format!("Pattern not found: {}", self.last_search);
            return;
        }
        let cur = self.active().cursors.primary().head;
        let next = if forward {
            matches
                .iter()
                .find(|&&(s, _)| s > cur)
                .or_else(|| matches.first())
        } else {
            matches
                .iter()
                .rev()
                .find(|&&(s, _)| s < cur)
                .or_else(|| matches.last())
        };
        if let Some(&(s, _)) = next {
            self.active_mut().cursors = CursorSet::single(Cursor::point(s));
        }
    }

    fn search_word_under_cursor(&mut self, forward: bool) {
        let buf = self.active();
        if let Some((s, e)) = motion::word_range_at(&buf.rope, buf.cursors.primary().head, false) {
            self.last_search = buf.rope.slice(s..e).to_string();
            self.last_search_forward = forward;
            self.search_next(forward);
        }
    }

    fn cycle_buffer(&mut self, delta: isize) {
        let valid: Vec<BufferId> = self
            .buffer_order
            .iter()
            .copied()
            .filter(|id| {
                self.buffers.get(id).is_some_and(|b| {
                    !matches!(
                        b.kind,
                        BufferKind::FinderPrompt
                            | BufferKind::FinderResults
                            | BufferKind::FinderPreview
                    )
                })
            })
            .collect();
        if valid.len() <= 1 {
            return;
        }
        if let Some(pos) = valid.iter().position(|&id| id == self.active_buffer) {
            let next = (pos as isize + delta).rem_euclid(valid.len() as isize) as usize;
            self.switch_buffer(valid[next]);
        }
    }

    fn resync_after_undo(&mut self) {
        let id = self.active_buffer;
        if let Some(state) = self.syntax_states.get_mut(&id) {
            let buf = self.buffers.get(&id).unwrap();
            state.parse_full(&buf.rope);
        }
        self.highlight_cache.remove(&id);
        self.refresh_git_signs(id);
    }

    fn start_edit_recording(&mut self, first_key: KeyEvent) {
        self.recording_edit = true;
        self.current_edit_keys.clear();
        self.current_edit_keys.push(first_key);
    }

    fn finish_edit_recording(&mut self) {
        if self.recording_edit {
            self.recording_edit = false;
            self.last_edit_keys = std::mem::take(&mut self.current_edit_keys);
        }
    }

    async fn replay_dot_repeat(&mut self) {
        let keys = self.last_edit_keys.clone();
        for k in keys {
            Box::pin(self.handle_key(k)).await;
        }
    }

    /// Ensures the viewport scroll follows the primary cursor, refreshes viewport-only
    /// Tree-sitter highlights if needed, then renders to `surface`.
    pub fn render(&mut self, surface: &mut Surface) -> Option<(u16, u16)> {
        let text_h = surface.height.saturating_sub(2) as usize;
        let id = self.active_buffer;
        if text_h > 0 {
            let buf = self.buffers.get_mut(&id).unwrap();
            let (line, _) = buf.cursor_line_col(buf.cursors.primary().head);
            if line < buf.scroll_line {
                buf.scroll_line = line;
            } else if line >= buf.scroll_line + text_h {
                buf.scroll_line = line - text_h + 1;
            }

            // Lazily highlight ONLY the visible viewport byte range when version/scroll changed!
            let key = (buf.version, buf.scroll_line, text_h);
            if self.highlight_cache.get(&id) != Some(&key) {
                if let Some(state) = self.syntax_states.get_mut(&id) {
                    let start_line = buf.scroll_line.min(buf.rope.len_lines().saturating_sub(1));
                    let end_line = (buf.scroll_line + text_h).min(buf.rope.len_lines());
                    let start_byte = buf.rope.line_to_byte(start_line);
                    let end_byte = if end_line < buf.rope.len_lines() {
                        buf.rope.line_to_byte(end_line)
                    } else {
                        buf.rope.len_bytes()
                    };
                    buf.highlights = state.highlights_in_range(
                        &buf.rope,
                        &self.syntax_registry,
                        start_byte..end_byte,
                    );
                }
                self.highlight_cache.insert(id, key);
            }
        }

        surface.clear(self.theme.normal);

        let cmdline = match self.mode {
            Mode::Command(CmdKind::Ex) => Some(format!(":{}", self.cmd_input)),
            Mode::Command(CmdKind::SearchForward) => Some(format!("/{}", self.cmd_input)),
            Mode::Command(CmdKind::SearchBackward) => Some(format!("?{}", self.cmd_input)),
            _ => None,
        };

        let opts = ViewportOptions {
            show_line_numbers: self.config.show_line_numbers,
            relative_line_numbers: self.config.relative_line_numbers,
            show_signcolumn: self.config.show_signcolumn,
            mode_name: self.mode.label().to_string(),
            is_visual: matches!(self.mode, Mode::Visual | Mode::VisualBlock),
            is_visual_line: self.mode == Mode::VisualLine,
            is_insert: self.mode == Mode::Insert,
            git_branch: self.git_branch.clone(),
            status_message: self.status_message.clone(),
            cmdline,
        };

        let cursor_pos = render_buffer(surface, self.active(), &self.theme, &opts);

        if let Some(overlay) = &self.overlay {
            render_overlay(surface, overlay, &self.theme);
        }

        cursor_pos
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)
    }

    fn ctrl(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    async fn send_keys(ed: &mut Editor, keys: &[KeyEvent]) {
        for &k in keys {
            ed.handle_key(k).await;
        }
    }

    #[tokio::test]
    async fn e2e_simultaneous_multicursor_and_nonlinear_undotree() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(dir.path().to_path_buf(), cfg, LanguagesConfig::default(), false);

        // Load initial buffer with 3 occurrences of "foo"
        let id = ed.create_buffer(BufferKind::Scratch("mc".into()), "foo bar foo baz foo");
        ed.switch_buffer(id);

        // Add 2 more cursors on the other "foo" occurrences using <C-n> <C-n>
        send_keys(&mut ed, &[ctrl('n'), ctrl('n')]).await;
        assert_eq!(ed.active().cursors.len(), 3);

        // Simultaneously replace all 3 "foo"s with "rust" using `ciw` + typing + Esc
        send_keys(
            &mut ed,
            &[
                key('c'),
                key('i'),
                key('w'),
                key('r'),
                key('u'),
                key('s'),
                key('t'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "rust bar rust baz rust");

        // Collapse cursors with <Esc>
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.active().cursors.len(), 1);

        // Undo back to before "t" and create a divergent branch ("rusx")
        send_keys(&mut ed, &[key('u'), key('a'), key('X'), KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.active().text().contains("rusX"));

        // Non-linear time-travel with `g-` jumps back to the "rust" branch!
        send_keys(&mut ed, &[key('g'), key('-')]).await;
        assert_eq!(ed.active().text(), "rust bar rust baz rust");

        // Open :Undotree buffer and verify it renders as a real buffer
        ed.execute_ex_command("Undotree").await;
        assert!(matches!(ed.active().kind, BufferKind::UndoTree { .. }));
        assert!(ed.active().text().contains("Undotree"));
    }

    #[tokio::test]
    async fn e2e_oil_directory_manipulation_via_buffer() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("old.txt"), "hello").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(dir.path().to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed.open_path(dir.path()).await.unwrap();
        assert!(matches!(ed.active().kind, BufferKind::Oil(_)));
        assert!(ed.active().text().contains("/001 old.txt"));

        // Edit the oil buffer to rename old.txt -> renamed.txt and create added.rs
        let tx = Transaction::from_changes(vec![Change::new(
            0,
            ed.active().rope.len_chars(),
            "/001 renamed.txt\nadded.rs\n",
        )]);
        ed.apply_tx(tx, "edit oil", Assoc::Before);

        // :w opens confirmation overlay; 'y' executes FS ops!
        ed.execute_ex_command("w").await;
        assert!(ed.pending_oil_ops.is_some());
        ed.handle_key(key('y')).await;

        assert!(!dir.path().join("old.txt").exists());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("renamed.txt")).unwrap(),
            "hello"
        );
        assert!(dir.path().join("added.rs").is_file());
    }

    #[tokio::test]
    async fn e2e_treesitter_textobject_delete_function() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("sample.rs");
        std::fs::write(&file, "fn one() {\n    let x = 1;\n}\nfn two() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(dir.path().to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed.open_path(&file).await.unwrap();
        assert!(!ed.active().highlights.is_empty());

        // Move inside `fn one()` and delete `daf` (delete around function via Tree-sitter!)
        send_keys(&mut ed, &[key('j'), key('d'), key('a'), key('f')]).await;
        assert_eq!(ed.active().text().trim(), "fn two() {}");
    }
}
