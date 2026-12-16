use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Result;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc;
use vee_core::motion;
use vee_core::{
    Assoc, Buffer, BufferId, BufferKind, Change, Cursor, CursorSet, DiagnosticSeverity,
    HighlightSpan, RegisterBank, RegisterContent, SpecialBufferType, Transaction, UndoNodeId,
};
use vee_finder::{
    FffEngine, FinderGrepMode, PickerItem, PickerKind, filter_items, load_preview_data,
};
use vee_format::{FormatterSpec, diff_to_transaction, run_external_formatter_for_path};
use vee_git::{GitHunk, GitStatusView, StatusLineInfo};
use vee_lsp::{LspClient, LspEvent};
use vee_oil::{EntryKind, FsOp, OilCache, OilView, execute_operations};
use vee_syntax::{InstallEvent, ParserSpec, SyntaxRegistry, SyntaxState};
use vee_ui::{
    BorderStyle, CmdSuggestion, GrappleItem, HopHint, IndentScope, NotificationLevel,
    NotificationToast, Overlay, Rect, Surface, Theme, ViewportOptions, cursor_popup_rect,
    render_buffer_in_rect, render_cmdline_suggestions, render_cursor_popup, render_notifications,
    render_overlay, render_split_separator, render_statusline_and_cmdline, render_which_key,
};

use crate::clipboard::{ClipboardBackend, MemoryClipboard, SystemClipboard};
use crate::config::{CursorShape, EditorConfig, LanguagesConfig};
use crate::git_runner::{
    EditorShimRequest, EditorShimServer, GitJobEvent, GitJobSpec, format_git_editor_command,
    is_auto_close_subcommand, spawn_git_job,
};
use crate::grapple::{GrappleStore, GrappleTag, resolve_scope};
use crate::keymap::{KeyAction, KeyCombo, KeyTrie, Keymaps, LookupResult};
use crate::quickfix::{
    QuickfixEntry, QuickfixList, QuickfixTarget, TrimWhitespaceMode, parse_concealed_id,
    shorten_display_path,
};
use crate::special_buffer::SpecialBufferRegistry;
use crate::window::{FocusDir, SplitDirection, SplitPlacement, WindowTree};

mod prompt;
pub use prompt::PromptKind;

/// Kind of floating "on cursor" buffer-backed popup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorPopupKind {
    LspHover,
    LspRename,
    DiagnosticFloat,
    GitHunkPreview,
    GitBlameLine,
}

/// State for an active "on cursor" floating popup backed by a real `Buffer`.
/// When unfocused, moving the cursor in `parent_buffer` automatically dismisses it.
/// Pressing `K` twice on an `LspHover` popup focuses it so normal Vim motions navigate inside it.
#[derive(Debug, Clone)]
pub struct CursorPopupState {
    pub kind: CursorPopupKind,
    pub title: String,
    pub buffer_id: BufferId,
    pub parent_buffer: BufferId,
    pub parent_cursor: usize,
    pub focused: bool,
    pub border: BorderStyle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisualKind {
    Char,
    Line,
    Block,
}

impl VisualKind {
    pub fn from_mode(mode: Mode) -> Option<Self> {
        match mode {
            Mode::Visual => Some(Self::Char),
            Mode::VisualLine => Some(Self::Line),
            Mode::VisualBlock => Some(Self::Block),
            _ => None,
        }
    }

    pub fn to_mode(self) -> Mode {
        match self {
            Self::Char => Mode::Visual,
            Self::Line => Mode::VisualLine,
            Self::Block => Mode::VisualBlock,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CmdKind {
    Ex,
    SearchForward,
    SearchBackward,
    HopPattern { for_visual: bool },
    MulticursorMatch { visual_kind: VisualKind },
}

#[derive(Debug, Clone)]
pub(crate) struct CodeActionMenuState {
    pub title: String,
    pub language: String,
    pub items: Vec<vee_lsp::CodeActionItem>,
    pub selected: usize,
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
    Indent,
    Outdent,
    Comment,
    Case(motion::CaseOp),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pending {
    None,
    Operator {
        op: Operator,
        op_count: Option<usize>,
    },
    OperatorTextObj(Operator, bool), // inner = true
    OperatorG(Operator),
    OperatorFindChar {
        op: Operator,
        forward: bool,
        till: bool,
    },
    VisualTextObj(bool), // inner = true
    G,
    Z,
    Q,
    FindChar {
        forward: bool,
        till: bool,
    },
    ReplaceChar,
    Register,
    Leader,
    LeaderSearch,
    LeaderGit,
    LeaderRefactor,
    LeaderFile,
    LeaderGrapple,
    LeaderArchive,
    BracketNext,
    BracketPrev,
    HopPrefix,
    HopChar1 {
        for_visual: bool,
    },
    // nvim-surround
    SurroundAddMotion {
        linewise: bool,
    },
    SurroundAddTextObj {
        inner: bool,
        linewise: bool,
    },
    SurroundAddChar {
        ranges: Vec<(usize, usize)>,
        linewise: bool,
    },
    SurroundDelete,
    SurroundChangeTarget {
        linewise: bool,
    },
    SurroundChangeRepl {
        spans: Vec<vee_core::surround::SurroundSpan>,
        linewise: bool,
    },
    SurroundVisual {
        linewise: bool,
    },
    InsertCtrlG,
    SurroundInsert {
        linewise: bool,
    },
    CtrlW,
}

/// A single jump target in an active `hop.nvim` session.
#[derive(Debug, Clone)]
pub struct HopTarget {
    pub char_pos: usize,
    pub line: usize,
    pub col: usize,
    pub label: String,
}

/// Active `hop.nvim` jump session displaying hint labels over the viewport.
#[derive(Debug, Clone)]
pub struct HopSession {
    pub targets: Vec<HopTarget>,
    pub typed: String,
    pub for_visual: bool,
}

type PreviewCacheKey = (Option<PathBuf>, Option<usize>, String);
type CachedPreviewData = (
    String,
    Vec<String>,
    Option<usize>,
    Option<usize>,
    Vec<HighlightSpan>,
);

/// Active Telescope-style finder session backed by unified buffers.
pub struct FinderSession {
    pub kind: PickerKind,
    pub prompt_buf: BufferId,
    pub results_buf: BufferId,
    pub preview_buf: BufferId,
    pub all_items: Vec<PickerItem>,
    pub filtered: Vec<PickerItem>,
    pub selected: usize,
    pub grep_mode: FinderGrepMode,
    pub grep_regex_error: Option<String>,
    pub preview_cache: HashMap<PreviewCacheKey, CachedPreviewData>,
    pub preview_syntax_states: HashMap<String, SyntaxState>,
    /// Optional 0-based `(line, col)` jump to apply when confirming a `FindFiles` selection
    /// opened via `gf` on a `path:line[:col]` reference.
    pub pending_location: Option<(usize, Option<usize>)>,
}

#[derive(Debug, Clone)]
pub struct GrappleSession {
    pub selected: usize,
    pub pending_g: bool,
}

#[derive(Debug, Clone)]
pub struct GitJobState {
    pub repo_root: PathBuf,
    pub started_at: std::time::Instant,
    pub label: String,
    pub output_buf: BufferId,
    pub use_editor_shim: bool,
}

/// Cached LSP hover result keyed by `(buffer_id, buffer_version)` and `(range | (line, col))`.
struct HoverCacheEntry {
    buffer_id: BufferId,
    buffer_version: u64,
    line: usize,
    col: usize,
    range: Option<vee_lsp::HoverRange>,
    text: Arc<str>,
    highlights: Arc<Vec<HighlightSpan>>,
}

/// Async result delivered from a background `textDocument/hover` + highlight task.
struct HoverReady {
    seq: u64,
    buffer_id: BufferId,
    buffer_version: u64,
    cursor_head: usize,
    line: usize,
    col: usize,
    result: Option<(
        Option<vee_lsp::HoverRange>,
        Arc<str>,
        Arc<Vec<HighlightSpan>>,
    )>,
}

const HOVER_CACHE_CAPACITY: usize = 64;

/// Outcome of a background formatting job (external formatter or LSP fallback).
enum FormatOutcome {
    Applied {
        tx: Transaction,
        formatter_name: String,
    },
    Failed(String),
    Skipped,
}

/// Async result delivered from a background formatting task.
struct FormatReady {
    seq: u64,
    buffer_id: BufferId,
    buffer_version: u64,
    on_save: bool,
    save_path: Option<PathBuf>,
    outcome: FormatOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct GitIndexStamp {
    mtime: Option<std::time::SystemTime>,
    len: u64,
    #[cfg(unix)]
    ino: u64,
}

fn read_git_index_stamp(repo_root: &Path) -> Option<GitIndexStamp> {
    let meta = std::fs::metadata(vee_git::index_path(repo_root)).ok()?;
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    Some(GitIndexStamp {
        mtime: meta.modified().ok(),
        len: meta.len(),
        #[cfg(unix)]
        ino: meta.ino(),
    })
}

/// Active floating toast notification tracked by the editor.
#[derive(Debug, Clone)]
pub struct EditorNotification {
    pub key: Option<String>,
    pub title: String,
    pub message: String,
    pub level: NotificationLevel,
    pub expires_at: Option<std::time::Instant>,
}

enum TreeSitterAsyncEvent {
    CatalogLoaded {
        specs: Vec<ParserSpec>,
        open_picker_if_active: bool,
    },
    CatalogFailed(String),
    Install(InstallEvent),
}

enum SaveFileOutcome {
    Written { target: PathBuf, bytes: usize },
    Conflict,
    Error(String),
}

pub struct Editor {
    pub config: EditorConfig,
    pub languages: LanguagesConfig,
    pub workspace_root: PathBuf,
    pub buffers: HashMap<BufferId, Buffer>,
    pub buffer_order: Vec<BufferId>,
    pub active_buffer: BufferId,
    pub previous_buffer: Option<BufferId>,
    pub windows: WindowTree,
    pub(crate) last_surface_size: (u16, u16),
    next_buf_id: usize,

    pub mode: Mode,
    pub pending: Pending,
    pub count: Option<usize>,
    pub active_register: Option<char>,
    pub registers: RegisterBank,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub cmd_input: String,
    pub cmd_cursor: usize,
    pub cmd_history: Vec<String>,
    cmd_history_idx: Option<usize>,
    cmd_history_draft: String,
    cmdwin_origin: Option<(crate::window::WindowId, BufferId)>,
    last_shell_cmd: Option<String>,
    pub cmd_suggestions: Vec<CmdSuggestion>,
    pub cmd_suggestion_idx: Option<usize>,
    pub(crate) cmd_suggestion_base: String,
    /// Earliest instant at which `cmd_suggestions` should be rendered (debounce delay).
    pub cmd_suggestions_ready_at: Option<std::time::Instant>,
    pub last_search: String,
    pub last_search_forward: bool,
    pub last_find_char: Option<(char, bool, bool)>,

    pub status_message: String,
    pub should_quit: bool,
    pub should_restart: bool,
    pub restart_args: Vec<String>,
    pub theme: Theme,
    pub keymaps: Keymaps,
    pub special_buffers: SpecialBufferRegistry,
    pub(crate) pending_custom_keys: Vec<(KeyCombo, KeyEvent)>,
    pub(crate) pending_since: Option<std::time::Instant>,
    pub overlay: Option<Overlay>,
    pub cursor_popup: Option<CursorPopupState>,
    code_action_menu: Option<CodeActionMenuState>,

    // Navigation & UI state (per-buffer jumplist + buffer history + Zen mode + viewport height)
    pub jumplist: Vec<(BufferId, usize)>,
    pub jump_index: usize,
    pub buffer_history: Vec<BufferId>,
    pub buffer_history_idx: usize,
    pub buffer_jumplists: HashMap<BufferId, (Vec<usize>, usize)>,
    pub buffer_mtimes: HashMap<BufferId, std::time::SystemTime>,
    /// Tracks last edit timestamp per buffer for `AutoSaveMode::AfterDelay`.
    last_edit_at: HashMap<BufferId, std::time::Instant>,
    /// Last disk mtime for which a `W12` prompt was already shown for a buffer, kept separate
    /// from `buffer_mtimes` (read/written mtime) so `:w` still warns after choosing `[O]K`.
    buffer_w12_mtimes: HashMap<BufferId, std::time::SystemTime>,
    last_mtime_check: std::time::Instant,
    /// Last observed stamp (mtime/len/inode) of the git index; a change (stage/commit/checkout/pull,
    /// inside or outside the editor) re-reads cached index bases so stale gitsigns never linger.
    git_index_stamp: Option<Option<GitIndexStamp>>,
    pub saved_multicursors: Option<(BufferId, CursorSet)>,
    pub zen_mode: bool,
    saved_line_numbers: bool,
    saved_signcolumn: bool,
    saved_listchars_enabled: bool,
    last_viewport_height: usize,
    last_viewport_text_width: usize,
    /// Temporary highlight-on-yank overlay: `(buffer_id, char_ranges, expires_at)`.
    pub yank_highlight: Option<(BufferId, Vec<(usize, usize)>, std::time::Instant)>,
    /// Saved cursor & scroll position before incremental search (`/` or `?`) for Esc restoration.
    search_origin: Option<(BufferId, CursorSet, usize, usize)>,
    /// Live match char ranges highlighted while typing a `/` or `?` search query.
    pub incsearch_matches: Vec<(usize, usize)>,

    // Subsystem state
    pub oil_cache: OilCache,
    pub oil_views: HashMap<BufferId, OilView>,
    pub archive_views: HashMap<BufferId, vee_oil::ArchiveView>,
    pub pending_oil_ops: Option<(BufferId, Vec<FsOp>)>,
    pub quickfix: QuickfixList,
    pub quickfix_buffer: Option<BufferId>,
    quickfix_syntax_states: HashMap<String, SyntaxState>,
    /// Blocking Vim-style choice prompt (`W12`, write conflict, ...).
    pub pending_prompt: Option<PromptKind>,

    pub git_root: Option<PathBuf>,
    pub git_branch: Option<String>,
    pub git_status_views: HashMap<BufferId, (GitStatusView, Vec<StatusLineInfo>)>,
    pub git_hunks: HashMap<BufferId, Vec<GitHunk>>,
    /// Cached git index (`:0:<path>`) text per buffer so typing never spawns a git subprocess.
    git_base_cache: HashMap<BufferId, Option<String>>,
    /// Localhost TCP server and active sessions for `GIT_EDITOR` / `GIT_SEQUENCE_EDITOR` shim.
    git_shim_server: Option<EditorShimServer>,
    git_shim_tx: mpsc::UnboundedSender<EditorShimRequest>,
    git_shim_rx: mpsc::UnboundedReceiver<EditorShimRequest>,
    pub(crate) git_editor_sessions: HashMap<BufferId, std::sync::mpsc::SyncSender<i32>>,
    git_closed_commit_buffers: Vec<BufferId>,
    git_editor_exe_override: Option<PathBuf>,
    /// Active background streaming git jobs (`:Git ...`, commit, push, pull, fetch, rebase).
    pub(crate) git_active_jobs: HashMap<u64, GitJobState>,
    git_next_job_id: u64,
    git_job_tx: mpsc::UnboundedSender<GitJobEvent>,
    git_job_rx: mpsc::UnboundedReceiver<GitJobEvent>,
    /// Lazy caches for `:Git` command-line auto-suggestions.
    pub(crate) git_aliases_cache: Option<(PathBuf, Vec<(String, String)>)>,
    pub(crate) git_refs_cache: Option<(PathBuf, Vec<String>)>,
    pub(crate) git_files_cache: Option<(PathBuf, Vec<String>)>,

    pub undotree_maps: HashMap<BufferId, (BufferId, Vec<Option<UndoNodeId>>)>,

    pub syntax_registry: Arc<SyntaxRegistry>,
    pub syntax_states: HashMap<BufferId, SyntaxState>,
    syntax_ready_tx: mpsc::UnboundedSender<(BufferId, SyntaxState)>,
    syntax_ready_rx: mpsc::UnboundedReceiver<(BufferId, SyntaxState)>,
    /// Tracks `(buffer_version, scroll_line, viewport_height)` of the last viewport highlight pass.
    highlight_cache: HashMap<BufferId, (u64, usize, usize)>,
    pub notifications: Vec<EditorNotification>,
    pub ts_catalog: Option<Vec<ParserSpec>>,
    ts_catalog_loading: bool,
    ts_installing: std::collections::HashSet<String>,
    ts_event_tx: mpsc::UnboundedSender<TreeSitterAsyncEvent>,
    ts_event_rx: mpsc::UnboundedReceiver<TreeSitterAsyncEvent>,

    pub fff: Option<FffEngine>,
    pub finder: Option<FinderSession>,
    pub hop: Option<HopSession>,
    pub grapple_menu: Option<GrappleSession>,
    grapple_store: Option<GrappleStore>,

    pub lsp_clients: HashMap<String, Arc<LspClient>>,
    lsp_spawning: std::collections::HashSet<String>,
    lsp_spawn_errors: HashMap<String, String>,
    lsp_opened_docs: std::collections::HashSet<(String, PathBuf)>,
    pub lsp_events_tx: mpsc::UnboundedSender<LspEvent>,
    pub lsp_events_rx: mpsc::UnboundedReceiver<LspEvent>,
    /// Active inline `nvim-cmp` completion popup state.
    pub cmp: Option<crate::cmp::CmpState>,
    /// Non-blocking in-flight LSP completion request `(buf_id, version, line, col, manual, rx)`.
    cmp_lsp_pending: Option<(
        BufferId,
        u64,
        usize,
        usize,
        bool,
        tokio::sync::oneshot::Receiver<Vec<vee_lsp::LspCompletionItem>>,
    )>,
    hover_cache: Vec<HoverCacheEntry>,
    hover_request_seq: u64,
    hover_in_flight: Option<u64>,
    hover_ready_tx: mpsc::UnboundedSender<HoverReady>,
    hover_ready_rx: mpsc::UnboundedReceiver<HoverReady>,
    format_seq: u64,
    format_in_flight: HashMap<BufferId, u64>,
    format_ready_tx: mpsc::UnboundedSender<FormatReady>,
    format_ready_rx: mpsc::UnboundedReceiver<FormatReady>,

    // Terminal window focus state (tracks DECSET 1004 FocusGained / FocusLost)
    pub terminal_focused: bool,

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
        let (hover_ready_tx, hover_ready_rx) = mpsc::unbounded_channel();
        let (format_ready_tx, format_ready_rx) = mpsc::unbounded_channel();
        let (syntax_ready_tx, syntax_ready_rx) = mpsc::unbounded_channel();
        let (ts_event_tx, ts_event_rx) = mpsc::unbounded_channel();
        let (git_shim_tx, git_shim_rx) = mpsc::unbounded_channel();
        let (git_job_tx, git_job_rx) = mpsc::unbounded_channel();
        let git_root = vee_git::find_repo_root(&workspace_root);
        let git_branch = git_root.as_deref().and_then(vee_git::current_branch);

        let fff = if init_fff {
            let db_dir = crate::config::data_dir().map(|d| d.join("fff-db"));
            FffEngine::new(&workspace_root, db_dir.as_deref()).ok()
        } else {
            None
        };

        let theme = crate::config::load_theme(&config.theme);
        let keymaps = config.keys.compile(config.leader);
        let special_buffers = SpecialBufferRegistry::new(config.leader);
        let saved_line_numbers = config.show_line_numbers;
        let saved_signcolumn = config.show_signcolumn;
        let saved_listchars_enabled = config.listchars.enabled;
        let syntax_cfg = config.treesitter.to_syntax_config();

        let mut ed = Self {
            config,
            languages,
            workspace_root,
            buffers: HashMap::new(),
            buffer_order: Vec::new(),
            active_buffer: BufferId(1),
            previous_buffer: None,
            windows: WindowTree::new(BufferId(1)),
            last_surface_size: (80, 24),
            next_buf_id: 1,
            mode: Mode::Normal,
            pending: Pending::None,
            count: None,
            active_register: None,
            registers: RegisterBank::new(),
            clipboard: if cfg!(test) {
                Arc::new(MemoryClipboard::default())
            } else {
                Arc::new(SystemClipboard::detect())
            },
            cmd_input: String::new(),
            cmd_cursor: 0,
            cmd_history: Vec::new(),
            cmd_history_idx: None,
            cmd_history_draft: String::new(),
            cmdwin_origin: None,
            last_shell_cmd: None,
            cmd_suggestions: Vec::new(),
            cmd_suggestion_idx: None,
            cmd_suggestion_base: String::new(),
            cmd_suggestions_ready_at: None,
            last_search: String::new(),
            last_search_forward: true,
            last_find_char: None,
            status_message: String::new(),
            should_quit: false,
            should_restart: false,
            restart_args: Vec::new(),
            theme,
            keymaps,
            special_buffers,
            pending_custom_keys: Vec::new(),
            pending_since: None,
            overlay: None,
            cursor_popup: None,
            code_action_menu: None,
            jumplist: Vec::new(),
            jump_index: 0,
            buffer_history: Vec::new(),
            buffer_history_idx: 0,
            buffer_jumplists: HashMap::new(),
            buffer_mtimes: HashMap::new(),
            last_edit_at: HashMap::new(),
            buffer_w12_mtimes: HashMap::new(),
            last_mtime_check: std::time::Instant::now(),
            git_index_stamp: git_root.as_deref().map(read_git_index_stamp),
            saved_multicursors: None,
            zen_mode: false,
            saved_line_numbers,
            saved_signcolumn,
            saved_listchars_enabled,
            last_viewport_height: 30,
            last_viewport_text_width: 80,
            yank_highlight: None,
            search_origin: None,
            incsearch_matches: Vec::new(),
            oil_cache: OilCache::new(),
            oil_views: HashMap::new(),
            archive_views: HashMap::new(),
            pending_oil_ops: None,
            quickfix: QuickfixList::default(),
            quickfix_buffer: None,
            quickfix_syntax_states: HashMap::new(),
            pending_prompt: None,
            git_root,
            git_branch,
            git_status_views: HashMap::new(),
            git_hunks: HashMap::new(),
            git_base_cache: HashMap::new(),
            git_shim_server: None,
            git_shim_tx,
            git_shim_rx,
            git_editor_sessions: HashMap::new(),
            git_closed_commit_buffers: Vec::new(),
            git_editor_exe_override: None,
            git_active_jobs: HashMap::new(),
            git_next_job_id: 1,
            git_job_tx,
            git_job_rx,
            git_aliases_cache: None,
            git_refs_cache: None,
            git_files_cache: None,
            undotree_maps: HashMap::new(),
            syntax_registry: Arc::new(SyntaxRegistry::with_config(syntax_cfg)),
            syntax_states: HashMap::new(),
            syntax_ready_tx,
            syntax_ready_rx,
            highlight_cache: HashMap::new(),
            notifications: Vec::new(),
            ts_catalog: None,
            ts_catalog_loading: false,
            ts_installing: std::collections::HashSet::new(),
            ts_event_tx,
            ts_event_rx,
            fff,
            finder: None,
            hop: None,
            grapple_menu: None,
            grapple_store: None,
            lsp_clients: HashMap::new(),
            lsp_spawning: std::collections::HashSet::new(),
            lsp_spawn_errors: HashMap::new(),
            lsp_opened_docs: std::collections::HashSet::new(),
            lsp_events_tx,
            lsp_events_rx,
            cmp: None,
            cmp_lsp_pending: None,
            hover_cache: Vec::with_capacity(HOVER_CACHE_CAPACITY),
            hover_request_seq: 0,
            hover_in_flight: None,
            hover_ready_tx,
            hover_ready_rx,
            format_seq: 0,
            format_in_flight: HashMap::new(),
            format_ready_tx,
            format_ready_rx,
            terminal_focused: true,
            recording_edit: false,
            current_edit_keys: Vec::new(),
            last_edit_keys: Vec::new(),
        };

        let scratch_id = ed.create_buffer(BufferKind::Scratch("[No Name]".into()), "");
        ed.active_buffer = scratch_id;
        ed.windows = WindowTree::new(scratch_id);
        ed.buffer_history = vec![scratch_id];
        ed.buffer_history_idx = 0;
        let start_zen = ed.config.zen.start_enabled;
        if start_zen {
            ed.toggle_zen_mode();
        }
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

    /// Removes `id` from `self.buffers` and purges all per-buffer metadata and caches.
    /// Callers must ensure no window still displays `id` before invoking this.
    pub(crate) fn purge_buffer_metadata(&mut self, id: BufferId) {
        let removed = self.buffers.remove(&id);
        self.buffer_order.retain(|&b| b != id);
        if self.previous_buffer == Some(id) {
            self.previous_buffer = None;
        }
        let mut new_jump_idx = self.jump_index;
        let mut write = 0usize;
        for read in 0..self.jumplist.len() {
            if self.jumplist[read].0 == id {
                if read < new_jump_idx {
                    new_jump_idx = new_jump_idx.saturating_sub(1);
                }
            } else {
                self.jumplist[write] = self.jumplist[read];
                write += 1;
            }
        }
        self.jumplist.truncate(write);
        self.jump_index = new_jump_idx.min(self.jumplist.len());

        let mut new_hist_idx = self.buffer_history_idx;
        let mut hwrite = 0usize;
        for read in 0..self.buffer_history.len() {
            if self.buffer_history[read] == id {
                if read < new_hist_idx {
                    new_hist_idx = new_hist_idx.saturating_sub(1);
                }
            } else {
                self.buffer_history[hwrite] = self.buffer_history[read];
                hwrite += 1;
            }
        }
        self.buffer_history.truncate(hwrite);
        self.buffer_history_idx = if self.buffer_history.is_empty() {
            0
        } else {
            new_hist_idx.min(self.buffer_history.len() - 1)
        };

        self.buffer_jumplists.remove(&id);
        self.buffer_mtimes.remove(&id);
        self.last_edit_at.remove(&id);
        self.buffer_w12_mtimes.remove(&id);
        if self.saved_multicursors.as_ref().is_some_and(|(b, _)| *b == id) {
            self.saved_multicursors = None;
        }
        if self.yank_highlight.as_ref().is_some_and(|(b, _, _)| *b == id) {
            self.yank_highlight = None;
        }
        if self.search_origin.as_ref().is_some_and(|(b, _, _, _)| *b == id) {
            self.search_origin = None;
        }
        self.oil_views.remove(&id);
        self.archive_views.remove(&id);
        if self.pending_oil_ops.as_ref().is_some_and(|(b, _)| *b == id) {
            self.pending_oil_ops = None;
        }
        if self.quickfix_buffer == Some(id) {
            self.quickfix_buffer = None;
        }
        self.git_status_views.remove(&id);
        self.git_hunks.remove(&id);
        self.git_base_cache.remove(&id);
        self.git_editor_sessions.remove(&id);
        self.git_closed_commit_buffers.retain(|&b| b != id);
        self.undotree_maps.remove(&id);
        self.syntax_states.remove(&id);
        self.highlight_cache.remove(&id);
        self.format_in_flight.remove(&id);
        if self.cmp_lsp_pending.as_ref().is_some_and(|p| p.0 == id) {
            self.cmp_lsp_pending = None;
        }
        self.hover_cache.retain(|entry| entry.buffer_id != id);

        if let Some(buf) = removed
            && let BufferKind::File(path) = buf.kind
        {
            let matching_keys: Vec<(String, PathBuf)> = self
                .lsp_opened_docs
                .iter()
                .filter(|(_, p)| p == &path)
                .cloned()
                .collect();
            for (lang, p) in matching_keys {
                self.lsp_opened_docs.remove(&(lang.clone(), p.clone()));
                if let Some(client) = self.lsp_clients.get(&lang) {
                    let _ = client.did_close(&p);
                }
            }
        }
    }

    pub fn switch_buffer(&mut self, id: BufferId) {
        if self.buffers.contains_key(&id) {
            let switched = self.active_buffer != id;
            let prev_id = self.active_buffer;
            if switched && self.config.auto_save.mode == crate::config::AutoSaveMode::OnBufferSwitch
            {
                self.auto_save_buffer(prev_id);
            }
            if switched {
                self.record_buffer_switch(id);
            }
            self.windows.active_window_mut().buffer = id;
            if switched {
                self.check_git_index_changed();
            }
        }
    }

    pub(crate) fn record_buffer_switch(&mut self, id: BufferId) {
        if let Some(cur) = self.buffers.get(&self.active_buffer) {
            let pos = cur.cursors.primary().head;
            self.record_jump(self.active_buffer, pos);
            if self.buffer_history.is_empty() {
                self.buffer_history.push(self.active_buffer);
                self.buffer_history_idx = 0;
            }
        }
        if self.buffer_history_idx + 1 < self.buffer_history.len() {
            self.buffer_history.truncate(self.buffer_history_idx + 1);
        }
        if self.buffer_history.last() != Some(&id) {
            self.buffer_history.push(id);
            self.buffer_history_idx = self.buffer_history.len() - 1;
        }
        self.previous_buffer = Some(self.active_buffer);
        self.active_buffer = id;
    }

    pub(crate) fn sync_active_buffer_from_window(&mut self) {
        let win_buf = self.windows.active_window().buffer;
        if self.buffers.contains_key(&win_buf) && self.active_buffer != win_buf {
            self.previous_buffer = Some(self.active_buffer);
            self.active_buffer = win_buf;
            self.check_git_index_changed();
        }
    }

    fn window_content_area(&self) -> Rect {
        let (w, h) = self.last_surface_size;
        let bottom_chrome = if self.config.hide_cmdline { 1 } else { 2 };
        Rect::new(0, 0, w.max(1), h.saturating_sub(bottom_chrome).max(1))
    }

    pub fn window_split(
        &mut self,
        dir: SplitDirection,
        placement: SplitPlacement,
        buffer: Option<BufferId>,
    ) {
        let target_buf = buffer.unwrap_or(self.active_buffer);
        self.windows.split(dir, placement, target_buf, 0.5);
        if self.active_buffer != target_buf {
            self.record_buffer_switch(target_buf);
        }
    }

    pub fn window_focus(&mut self, dir: FocusDir) -> bool {
        let area = self.window_content_area();
        if self.windows.focus_direction(dir, area) {
            self.sync_active_buffer_from_window();
            true
        } else {
            false
        }
    }

    pub fn window_focus_next(&mut self) {
        if self.windows.focus_next() {
            self.sync_active_buffer_from_window();
        }
    }

    pub fn window_focus_prev(&mut self) {
        if self.windows.focus_prev() {
            self.sync_active_buffer_from_window();
        }
    }

    pub fn window_close(&mut self) -> bool {
        let closing_buf = self.active_buffer;
        if self.windows.close_active() {
            self.sync_active_buffer_from_window();
            if !self.windows.is_buffer_visible(closing_buf) {
                self.notify_git_editor_session(closing_buf, 0);
            }
            true
        } else {
            false
        }
    }

    pub fn window_only(&mut self) {
        self.windows.only();
        self.sync_active_buffer_from_window();
        self.status_message = "Focused current window".into();
    }

    pub fn window_equalize(&mut self) {
        self.windows.equalize();
    }

    pub fn window_resize(&mut self, dir: SplitDirection, delta: f32) {
        self.windows.resize(dir, delta);
    }

    pub fn window_swap(&mut self) {
        if self.windows.swap_next() {
            self.sync_active_buffer_from_window();
        }
    }

    /// Navigate to the previous buffer in history (`Alt+o`) without losing forward history.
    pub fn buffer_prev(&mut self) {
        if self.buffer_history.is_empty() {
            if let Some(prev) = self.previous_buffer {
                if self.buffers.contains_key(&prev) && prev != self.active_buffer {
                    self.switch_buffer(prev);
                }
            }
            return;
        }
        let mut idx = self.buffer_history_idx;
        while idx > 0 {
            idx -= 1;
            let bid = self.buffer_history[idx];
            if self.buffers.contains_key(&bid) && bid != self.active_buffer {
                self.buffer_history_idx = idx;
                self.previous_buffer = Some(self.active_buffer);
                self.active_buffer = bid;
                return;
            }
        }
    }

    /// Navigate to the next buffer in history (`Alt+i`).
    pub fn buffer_next(&mut self) {
        let mut idx = self.buffer_history_idx;
        while idx + 1 < self.buffer_history.len() {
            idx += 1;
            let bid = self.buffer_history[idx];
            if self.buffers.contains_key(&bid) && bid != self.active_buffer {
                self.buffer_history_idx = idx;
                self.previous_buffer = Some(self.active_buffer);
                self.active_buffer = bid;
                return;
            }
        }
    }

    fn record_jump(&mut self, buf_id: BufferId, pos: usize) {
        if self.jump_index < self.jumplist.len() {
            self.jumplist.truncate(self.jump_index);
        }
        if self.jumplist.last() != Some(&(buf_id, pos)) {
            self.jumplist.push((buf_id, pos));
            self.jump_index = self.jumplist.len();
        }
    }

    /// Records a jump point in the active buffer's local jumplist (`Ctrl+o` / `Ctrl+i`).
    fn record_current_point_jump(&mut self) {
        let bid = self.active_buffer;
        let pos = self.active().cursors.primary().head;
        let (list, idx) = self
            .buffer_jumplists
            .entry(bid)
            .or_insert_with(|| (Vec::new(), 0));
        if *idx < list.len() {
            list.truncate(*idx);
        }
        if list.last() != Some(&pos) {
            list.push(pos);
            *idx = list.len();
        }
    }

    /// Jump to previous point in the current buffer (`Ctrl+o`).
    fn jump_back(&mut self) {
        let bid = self.active_buffer;
        let cur_pos = self.active().cursors.primary().head;
        let Some((list, idx)) = self.buffer_jumplists.get_mut(&bid) else {
            return;
        };
        if list.is_empty() {
            return;
        }
        if *idx == list.len() {
            if list.last() != Some(&cur_pos) {
                list.push(cur_pos);
            } else if *idx > 0 {
                *idx -= 1;
            }
        }
        if *idx > 0 {
            *idx -= 1;
            let target = list[*idx];
            let clamped = target.min(self.active().rope.len_chars());
            self.active_mut().cursors = CursorSet::single(Cursor::point(clamped));
        }
    }

    /// Jump to next point in the current buffer (`Ctrl+i`).
    fn jump_forward(&mut self) {
        let bid = self.active_buffer;
        let Some((list, idx)) = self.buffer_jumplists.get_mut(&bid) else {
            return;
        };
        if *idx + 1 < list.len() {
            *idx += 1;
            let target = list[*idx];
            let clamped = target.min(self.active().rope.len_chars());
            self.active_mut().cursors = CursorSet::single(Cursor::point(clamped));
        }
    }

    pub fn active(&self) -> &Buffer {
        &self.buffers[&self.active_buffer]
    }

    pub fn active_mut(&mut self) -> &mut Buffer {
        self.buffers.get_mut(&self.active_buffer).unwrap()
    }

    /// Opens a file path (or `oil` directory buffer if `path` is a directory).
    /// Expands leading `~` and environment variables (`%VAR%`, `$VAR`, `${VAR}`).
    pub async fn open_path(&mut self, path: impl AsRef<Path>) -> Result<BufferId> {
        let raw_path = path.as_ref();
        let expanded: std::borrow::Cow<'_, Path> = if raw_path.is_absolute() && raw_path.exists() {
            std::borrow::Cow::Borrowed(raw_path)
        } else {
            std::borrow::Cow::Owned(crate::config::expand_path_vars(raw_path))
        };
        let path = expanded.as_ref();
        if path.is_dir() {
            return self.open_oil(path, true);
        }

        let abs = normalize_lexical_path(&if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.workspace_root.join(path)
        });

        // Reuse already open buffer if present (and reload if changed on disk while clean)
        if let Some((&id, _)) = self
            .buffers
            .iter()
            .find(|(_, b)| matches!(&b.kind, BufferKind::File(p) if p == &abs))
        {
            self.switch_buffer(id);
            self.check_external_modifications(true);
            return Ok(id);
        }

        let text = if abs.exists() {
            std::fs::read_to_string(&abs)?
        } else {
            String::new()
        };

        let id = self.create_buffer(BufferKind::File(abs.clone()), &text);
        if self.config.undofile
            && let Some(undo_dir) = self.config.resolved_undo_dir()
        {
            let undo_path = vee_core::undo_file_path_for(&undo_dir, &abs);
            if let Ok(Some(restored)) = vee_core::UndoTree::load_compressed(&undo_path, &text)
                && let Some(buf) = self.buffers.get_mut(&id)
            {
                buf.undo_tree = restored;
                buf.dirty = !buf.undo_tree.is_at_saved();
            }
        }
        if let Ok(meta) = std::fs::metadata(&abs)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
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

    /// Reloads a file buffer from disk, or refreshes a Fugitive view buffer (`:e` / `:e!`).
    /// When `force == false`, refuses if a file buffer has unsaved local edits.
    pub fn reload_buffer(&mut self, id: BufferId, force: bool) -> bool {
        if let Some(ok) = self.reload_fugitive_buffer(id) {
            self.highlight_cache.remove(&id);
            return ok;
        }
        let Some(buf) = self.buffers.get(&id) else {
            return false;
        };
        let BufferKind::File(path) = buf.kind.clone() else {
            self.status_message = "Not a file buffer".into();
            return false;
        };
        if !force && buf.dirty {
            self.status_message = "No write since last change (add ! to override)".into();
            return false;
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            self.status_message = format!("Failed to read {}", path.display());
            return false;
        };
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.rope = ropey::Rope::from_str(&text);
            buf.cursors.clamp_all(buf.rope.len_chars());
            buf.version += 1;
            buf.mark_saved();
        }
        if let Ok(meta) = std::fs::metadata(&path)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.buffer_w12_mtimes.remove(&id);
        self.init_syntax_for_buffer(id);
        self.reload_git_base_and_signs(id);
        self.highlight_cache.remove(&id);
        if let Some(buf) = self.buffers.get(&id)
            && let Some(lang) = &buf.language
            && let Some(client) = self.lsp_clients.get(lang)
        {
            let _ = client.did_change(&path, buf.version as i32, &text);
        }
        self.status_message = format!("Reloaded {}", path.display());
        true
    }

    /// Checks whether the active file buffer was modified externally on disk.
    /// If clean, auto-reloads it; if dirty, warns the user to run `:e!`.
    pub fn check_external_modifications(&mut self, force_check: bool) {
        if !force_check && self.last_mtime_check.elapsed() < std::time::Duration::from_secs(1) {
            return;
        }
        self.last_mtime_check = std::time::Instant::now();
        self.check_git_index_changed();
        let id = self.active_buffer;
        let Some(buf) = self.buffers.get(&id) else {
            return;
        };
        let BufferKind::File(path) = buf.kind.clone() else {
            return;
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            return;
        };
        let Ok(disk_mtime) = meta.modified() else {
            return;
        };
        let prev_mtime = self.buffer_mtimes.get(&id).copied();
        if prev_mtime.is_some_and(|m| m != disk_mtime) {
            if !buf.dirty {
                if self.reload_buffer(id, true) {
                    self.status_message = format!(
                        "File changed on disk; reloaded {}",
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string())
                    );
                }
            } else if self.buffer_w12_mtimes.get(&id).copied() != Some(disk_mtime)
                && self.can_open_prompt()
            {
                // `W12`: postpone until no other modal is open. Record the warned mtime
                // separately from `buffer_mtimes` so `:w` still warns if the user picks `[O]K`.
                self.buffer_w12_mtimes.insert(id, disk_mtime);
                self.open_prompt(PromptKind::FileChanged { buffer: id });
            }
        } else if prev_mtime.is_none() {
            self.buffer_mtimes.insert(id, disk_mtime);
        }
    }

    /// Whether a file buffer's file has a different mtime on disk than when it was last read/written.
    fn changed_on_disk_since_read(&self, id: BufferId) -> bool {
        let Some(path) = self.buffers.get(&id).and_then(|b| b.kind.file_path()) else {
            return false;
        };
        let disk = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        matches!((self.buffer_mtimes.get(&id), disk), (Some(seen), Some(disk)) if *seen != disk)
    }

    /// Re-reads git index bases (and signs) of every open file buffer when the git index file
    /// changed on disk since the last check. One `stat` per call; no subprocess unless changed.
    pub(crate) fn check_git_index_changed(&mut self) {
        let Some(root) = self.git_root.clone() else {
            return;
        };
        let stamp = read_git_index_stamp(&root);
        let prev = self.git_index_stamp.replace(stamp);
        if prev.is_none_or(|p| p == stamp) {
            return;
        }
        let ids: Vec<BufferId> = self.git_base_cache.keys().copied().collect();
        for id in ids {
            if self.buffers.contains_key(&id) {
                self.reload_git_base_and_signs(id);
            } else {
                self.git_base_cache.remove(&id);
            }
        }
    }

    /// Updates the editor's workspace root directory (and refreshes git/fff context).
    pub fn set_workspace_root(&mut self, dir: PathBuf) {
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
        self.workspace_root = canonical.clone();
        self.git_root = vee_git::find_repo_root(&self.workspace_root);
        self.git_index_stamp = self.git_root.as_deref().map(read_git_index_stamp);
        self.git_branch = self.git_root.as_deref().and_then(vee_git::current_branch);
        if self.fff.is_some() {
            let db_dir = crate::config::data_dir().map(|d| d.join("fff-db"));
            self.fff = FffEngine::new(&self.workspace_root, db_dir.as_deref()).ok();
        }
        self.status_message = format!("root: {}", self.workspace_root.display());
    }

    /// Opens an `oil.nvim`-style directory buffer.
    pub fn open_oil(&mut self, dir: impl AsRef<Path>, show_hidden: bool) -> Result<BufferId> {
        self.open_oil_selecting(dir, show_hidden, None)
    }

    /// Opens an `oil.nvim`-style directory buffer and optionally places the cursor on `select_entry`.
    /// Reuses an existing oil buffer for the same directory so unsaved edits (e.g. `dd` before
    /// navigating to another directory to paste) are preserved across directory switches.
    pub fn open_oil_selecting(
        &mut self,
        dir: impl AsRef<Path>,
        show_hidden: bool,
        select_entry: Option<&str>,
    ) -> Result<BufferId> {
        let canon_dir = dir
            .as_ref()
            .canonicalize()
            .unwrap_or_else(|_| dir.as_ref().to_path_buf());

        let existing_id = self
            .oil_views
            .iter()
            .find(|(bid, v)| {
                v.dir == canon_dir
                    && !self.archive_views.contains_key(bid)
                    && self.buffers.contains_key(bid)
            })
            .map(|(bid, _)| *bid);

        let id = if let Some(existing_id) = existing_id {
            let is_dirty = self.buffers.get(&existing_id).is_some_and(|b| b.dirty);
            let same_hidden = self
                .oil_views
                .get(&existing_id)
                .is_some_and(|v| v.show_hidden == show_hidden);
            if !is_dirty || !same_hidden {
                let view = self.oil_cache.open_view(&canon_dir, show_hidden)?;
                let text = view.render_buffer_text();
                self.oil_views.insert(existing_id, view);
                if let Some(b) = self.buffers.get_mut(&existing_id) {
                    b.set_virtual_content(&text);
                }
            }
            existing_id
        } else {
            let view = self.oil_cache.open_view(&canon_dir, show_hidden)?;
            let text = view.render_buffer_text();
            let dir_path = view.dir.clone();
            let id = self.create_buffer(BufferKind::Oil(dir_path), &text);
            self.oil_views.insert(id, view);
            id
        };

        self.switch_buffer(id);
        if let Some(name) = select_entry {
            let target_line = self.oil_views.get(&id).and_then(|view| {
                let offset = usize::from(view.dir.parent().is_some());
                view.entries
                    .iter()
                    .position(|e| e.name == name)
                    .map(|idx| idx + offset)
            });
            if let Some(line_idx) = target_line {
                let buf = self.active_mut();
                if line_idx < buf.rope.len_lines() {
                    let pos = buf.rope.line_to_char(line_idx)
                        + Self::oil_line_prefix_len(&buf.rope, line_idx);
                    buf.cursors = CursorSet::single(Cursor::point(pos));
                }
            }
        }
        self.clamp_oil_cursors();
        self.status_message = format!(
            "oil: {} (l/<CR>=open, h/-=parent, _=cwd, ~=root, g.=hidden, :w=apply)",
            self.active().kind.display_name()
        );
        Ok(id)
    }

    /// Force-refreshes an oil buffer from disk (discarding unsaved buffer edits).
    fn refresh_oil_buffer(&mut self, id: BufferId) {
        let Some((dir, show_hidden)) = self
            .oil_views
            .get(&id)
            .map(|v| (v.dir.clone(), v.show_hidden))
        else {
            return;
        };
        if let Ok(refreshed) = self.oil_cache.open_view(&dir, show_hidden) {
            let text = refreshed.render_buffer_text();
            self.oil_views.insert(id, refreshed);
            if let Some(b) = self.buffers.get_mut(&id) {
                b.set_virtual_content(&text);
            }
        }
    }

    /// Updates open file and oil buffers whose paths were affected by `FsOp::Rename`
    /// (mirrors `oil.nvim/lua/oil/util.lua:update_moved_buffers`).
    fn update_moved_buffers(&mut self, ops: &[FsOp]) {
        for op in ops {
            let FsOp::Rename { from, to } = op else {
                continue;
            };
            let from_canon = from.canonicalize().unwrap_or_else(|_| from.clone());
            let from_norm = normalize_lexical_path(from);
            let from_canon_norm = normalize_lexical_path(&from_canon);
            let to_canon = to.canonicalize().unwrap_or_else(|_| to.clone());
            for (bid, buf) in self.buffers.iter_mut() {
                match &mut buf.kind {
                    BufferKind::File(path) => {
                        let path_norm = normalize_lexical_path(path);
                        if *path == *from
                            || *path == from_canon
                            || path_norm == from_norm
                            || path_norm == from_canon_norm
                        {
                            *path = to_canon.clone();
                        } else if let Ok(rel) = path.strip_prefix(from) {
                            *path = to_canon.join(rel);
                        } else if let Ok(rel) = path.strip_prefix(&from_canon) {
                            *path = to_canon.join(rel);
                        } else if let Ok(rel) = path_norm.strip_prefix(&from_norm) {
                            *path = to_canon.join(rel);
                        } else if let Ok(rel) = path_norm.strip_prefix(&from_canon_norm) {
                            *path = to_canon.join(rel);
                        }
                    }
                    BufferKind::Oil(dir) if !self.archive_views.contains_key(bid) => {
                        let dir_norm = normalize_lexical_path(dir);
                        let new_dir = if *dir == *from
                            || *dir == from_canon
                            || dir_norm == from_norm
                            || dir_norm == from_canon_norm
                        {
                            Some(to_canon.clone())
                        } else if let Ok(rel) = dir.strip_prefix(from) {
                            Some(to_canon.join(rel))
                        } else if let Ok(rel) = dir.strip_prefix(&from_canon) {
                            Some(to_canon.join(rel))
                        } else if let Ok(rel) = dir_norm.strip_prefix(&from_norm) {
                            Some(to_canon.join(rel))
                        } else if let Ok(rel) = dir_norm.strip_prefix(&from_canon_norm) {
                            Some(to_canon.join(rel))
                        } else {
                            None
                        };
                        if let Some(nd) = new_dir {
                            *dir = nd.clone();
                            if let Some(v) = self.oil_views.get_mut(bid) {
                                v.dir = nd;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Refreshes all open oil buffers from disk and marks them clean (mirrors `rerender_all_oil_buffers`).
    fn refresh_all_oil_buffers(&mut self) {
        let oil_ids: Vec<BufferId> = self
            .oil_views
            .keys()
            .copied()
            .filter(|bid| !self.archive_views.contains_key(bid) && self.buffers.contains_key(bid))
            .collect();
        for bid in oil_ids {
            self.refresh_oil_buffer(bid);
        }
        self.clamp_oil_cursors();
    }

    /// Opens the interactive `:Undotree` buffer in a vertical split on the left.
    pub fn open_undotree(&mut self) -> BufferId {
        // If an undotree window is already open, focus it.
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::UndoTree { .. }))
        }) {
            let id = self.windows.windows[&existing_win].buffer;
            self.windows.active = existing_win;
            self.sync_active_buffer_from_window();
            return id;
        }
        let target_id = self.active_buffer;
        let current_undo = self.buffers[&target_id].undo_tree.current_id();
        let (text, mapping) = self.buffers[&target_id].undo_tree.render_tree();
        let id = self.create_buffer(BufferKind::UndoTree { target: target_id }, &text);
        if let Some(b) = self.buffers.get_mut(&id) {
            b.readonly = true;
            if let Some(line_idx) = mapping.iter().position(|n| *n == Some(current_undo)) {
                let clamped = line_idx.min(b.rope.len_lines().saturating_sub(1));
                let ch = b.rope.line_to_char(clamped);
                b.cursors = CursorSet::single(Cursor::point(ch));
            }
        }
        self.undotree_maps.insert(id, (target_id, mapping));
        self.windows
            .split_root(SplitDirection::Vertical, SplitPlacement::Before, id, 0.28);
        self.record_buffer_switch(id);
        id
    }

    /// Toggles the `:Undotree` left vertical split (`<leader>u`).
    pub fn toggle_undotree(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::UndoTree { .. }))
        }) {
            if self.windows.close_window(existing_win) {
                self.sync_active_buffer_from_window();
                return;
            }
        }
        self.open_undotree();
    }

    /// Synchronizes the `BufferKind::Quickfix` buffer's rope, readonly flag, and cursor with `self.quickfix`.
    pub fn sync_quickfix_buffer(&mut self) -> BufferId {
        let text = self.quickfix.render_buffer_text();
        let editable = self.quickfix.is_editable();
        let target_line = self
            .quickfix
            .current
            .unwrap_or(0)
            .min(self.quickfix.len().saturating_sub(1));

        if let Some(existing_id) = self.quickfix_buffer
            && self.buffers.contains_key(&existing_id)
        {
            if let Some(b) = self.buffers.get_mut(&existing_id) {
                b.set_virtual_content(&text);
                b.readonly = !editable;
                b.dirty = false;
                if b.rope.len_lines() > 0 {
                    let line = target_line.min(b.rope.len_lines().saturating_sub(1));
                    let ch = b.rope.line_to_char(line) + Self::oil_line_prefix_len(&b.rope, line);
                    b.cursors = CursorSet::single(Cursor::point(ch.min(b.rope.len_chars())));
                }
            }
            self.highlight_cache.remove(&existing_id);
            existing_id
        } else {
            let id = self.create_buffer(BufferKind::Quickfix, &text);
            if let Some(b) = self.buffers.get_mut(&id) {
                b.readonly = !editable;
                b.dirty = false;
                if b.rope.len_lines() > 0 {
                    let line = target_line.min(b.rope.len_lines().saturating_sub(1));
                    let ch = b.rope.line_to_char(line) + Self::oil_line_prefix_len(&b.rope, line);
                    b.cursors = CursorSet::single(Cursor::point(ch.min(b.rope.len_chars())));
                }
            }
            self.quickfix_buffer = Some(id);
            id
        }
    }

    /// Replaces the quickfix list entries and syncs the quickfix buffer.
    pub fn set_quickfix_entries(&mut self, entries: Vec<QuickfixEntry>) {
        let trim_mode = TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
        self.quickfix
            .set_entries(entries, &self.workspace_root, trim_mode);
        self.sync_quickfix_buffer();
    }

    /// Opens the quickfix list in a bottom horizontal split (or focuses it if already open).
    pub fn open_quickfix(&mut self) -> BufferId {
        let id = self.sync_quickfix_buffer();
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
        }) {
            self.windows.active = existing_win;
            self.sync_active_buffer_from_window();
            self.clamp_oil_cursors();
            return id;
        }
        let top_ratio = (1.0 - self.config.quickfix.height_ratio.clamp(0.1, 0.8)).clamp(0.2, 0.9);
        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::After,
            id,
            top_ratio,
        );
        self.record_buffer_switch(id);
        self.clamp_oil_cursors();
        id
    }

    /// Closes the quickfix split window if open.
    pub fn close_quickfix(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
        }) && self.windows.close_window(existing_win)
        {
            self.sync_active_buffer_from_window();
            return;
        }
        if matches!(self.active().kind, BufferKind::Quickfix)
            && let Some(&other) = self
                .buffers
                .keys()
                .find(|&&bid| !matches!(self.buffers[&bid].kind, BufferKind::Quickfix))
        {
            self.switch_buffer(other);
        }
    }

    /// Toggles the quickfix bottom split (`<leader>q`).
    pub fn toggle_quickfix(&mut self) {
        if self
            .windows
            .find_window(|w| {
                self.buffers
                    .get(&w.buffer)
                    .is_some_and(|b| matches!(b.kind, BufferKind::Quickfix))
            })
            .is_some()
        {
            self.close_quickfix();
        } else {
            self.open_quickfix();
        }
    }

    /// Clears all quickfix entries (`:qclear`).
    pub fn clear_quickfix(&mut self) {
        self.quickfix.clear();
        if self.quickfix_buffer.is_some() {
            self.sync_quickfix_buffer();
        }
        self.status_message = "Quickfix: cleared".into();
    }

    /// Steps to the next (`forward = true`, `:qnext` / `]q`) or previous (`:qprev` / `[q`) entry.
    pub async fn quickfix_step(&mut self, forward: bool) {
        let next = if forward {
            self.quickfix.next_entry().map(|(i, _)| i)
        } else {
            self.quickfix.prev_entry().map(|(i, _)| i)
        };
        let Some(idx) = next else {
            self.status_message = "Quickfix list is empty".into();
            return;
        };
        self.quickfix_jump_to_index(idx).await;
    }

    /// Jumps to the quickfix entry under the cursor in the quickfix buffer (`<CR>`).
    pub async fn quickfix_jump_at_cursor(&mut self) {
        if !matches!(self.active().kind, BufferKind::Quickfix) {
            return;
        }
        let (line_idx, _) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);
        let idx = if line_idx < self.active().rope.len_lines() {
            let line_str = self.active().rope.line(line_idx).to_string();
            parse_concealed_id(line_str.trim_end_matches(['\r', '\n']))
                .and_then(|(id, _)| self.quickfix.index_of_id(id))
                .or(Some(line_idx))
        } else {
            None
        };
        if let Some(i) = idx
            && i < self.quickfix.len()
        {
            self.quickfix_jump_to_index(i).await;
        }
    }

    async fn quickfix_jump_to_index(&mut self, idx: usize) {
        let Some(entry) = self.quickfix.entries.get(idx).cloned() else {
            return;
        };
        self.quickfix.current = Some(idx);

        // Keep quickfix buffer cursor in sync with the active entry.
        if let Some(qf_bid) = self.quickfix_buffer
            && let Some(qf_buf) = self.buffers.get_mut(&qf_bid)
            && idx < qf_buf.rope.len_lines()
        {
            let ch = qf_buf.rope.line_to_char(idx) + Self::oil_line_prefix_len(&qf_buf.rope, idx);
            qf_buf.cursors = CursorSet::single(Cursor::point(ch.min(qf_buf.rope.len_chars())));
        }

        // If currently focused in the quickfix window, focus a non-quickfix window first
        // so the quickfix split stays open at the bottom while the target opens above it.
        if matches!(self.active().kind, BufferKind::Quickfix)
            && let Some(target_win) = self.windows.find_window(|w| {
                self.buffers
                    .get(&w.buffer)
                    .is_some_and(|b| !matches!(b.kind, BufferKind::Quickfix))
            })
        {
            self.windows.active = target_win;
            self.sync_active_buffer_from_window();
        }

        if let Some(bid) = entry.buffer_id
            && self.buffers.contains_key(&bid)
        {
            self.switch_buffer(bid);
        } else if let Some(path) = &entry.path {
            if let Err(e) = self.open_path(path).await {
                self.status_message = format!("Quickfix: failed to open {}: {e}", path.display());
                return;
            }
        } else {
            self.status_message = "Quickfix: entry has no file or buffer target".into();
            return;
        }

        let buf = self.active_mut();
        let max_line = buf.line_count().saturating_sub(1);
        let target_line = entry.line.min(max_line);
        let pos = motion::line_start_char(&buf.rope, target_line) + entry.col.unwrap_or(0);
        let clamped = pos.min(buf.rope.len_chars());
        buf.cursors = CursorSet::single(Cursor::point(clamped));
        self.status_message = format!(
            "Quickfix [{}/{}]: {}:{}",
            idx + 1,
            self.quickfix.len(),
            entry.display_path,
            entry.line + 1
        );
    }

    /// Sends all currently filtered Finder results into the quickfix list (`<C-q>` by default).
    pub fn finder_send_to_quickfix(&mut self) {
        let Some(session) = self.finder.take() else {
            return;
        };
        self.overlay = None;

        if session.filtered.is_empty() {
            self.status_message = "Quickfix: no finder results to add".into();
            return;
        }

        let mut file_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let mut entries = Vec::with_capacity(session.filtered.len());

        for item in session.filtered {
            let line_idx = item.line.unwrap_or(0);
            let col = item.col;
            let buf_info = item.buffer_id.and_then(|bid| {
                self.buffers.get(&bid).map(|b| {
                    let path = b.kind.file_path().map(PathBuf::from);
                    let immutable = b.readonly || b.kind.is_special();
                    let name = b.kind.display_name();
                    let line_text = if line_idx < b.rope.len_lines() {
                        Some(
                            b.rope
                                .line(line_idx)
                                .to_string()
                                .trim_end_matches(['\r', '\n'])
                                .to_string(),
                        )
                    } else {
                        None
                    };
                    (path, immutable, name, line_text)
                })
            });

            let path = item
                .path
                .clone()
                .or_else(|| buf_info.as_ref().and_then(|(p, _, _, _)| p.clone()));
            let immutable = match &buf_info {
                Some((_, imm, _, _)) => *imm,
                None => path.is_none(),
            };
            let display_path = item
                .relative_path
                .clone()
                .or_else(|| {
                    path.as_ref()
                        .map(|p| shorten_display_path(p, &self.workspace_root))
                })
                .or_else(|| buf_info.as_ref().map(|(_, _, n, _)| n.clone()))
                .unwrap_or_default();

            let text = if let Some(lc) = item.line_content {
                lc
            } else if let Some((_, _, _, Some(bt))) = buf_info {
                bt
            } else if let Some(ref p) = path {
                let lines = file_cache.entry(p.clone()).or_insert_with(|| {
                    std::fs::read_to_string(p)
                        .map(|s| s.lines().map(ToString::to_string).collect())
                        .unwrap_or_default()
                });
                lines
                    .get(line_idx)
                    .cloned()
                    .unwrap_or_else(|| item.display.clone())
            } else {
                item.display.clone()
            };

            entries.push(QuickfixEntry {
                id: 0,
                path,
                buffer_id: item.buffer_id,
                line: line_idx,
                col,
                text,
                trimmed_prefix: String::new(),
                display_path,
                severity: None,
                valid: true,
                immutable,
            });
        }

        let count = entries.len();
        self.set_quickfix_entries(entries);
        self.open_quickfix();
        if self.quickfix.is_editable() {
            self.status_message = format!("Quickfix: added {count} entries");
        } else {
            self.status_message = format!("Quickfix: added {count} entries (read-only)");
        }
    }

    /// Exports the quickfix list in `<filepath>:<line>[:<col>]` format (`:qexport` / `<leader>Qs`).
    pub fn export_quickfix(&mut self, path_arg: Option<&str>) {
        let content = match self.quickfix.export_string(&self.workspace_root) {
            Ok(s) => s,
            Err(e) => {
                self.status_message = e.to_string();
                return;
            }
        };
        let raw = path_arg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.config.quickfix.export_path.as_str());
        let target = {
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                p
            } else {
                self.workspace_root.join(p)
            }
        };
        if let Some(parent) = target.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::write(&target, content) {
            Ok(()) => {
                let disp = shorten_display_path(&target, &self.workspace_root);
                self.status_message = format!(
                    "Quickfix: exported {} entries to {disp}",
                    self.quickfix.len()
                );
            }
            Err(e) => {
                self.status_message = format!("Quickfix export failed: {e}");
            }
        }
    }

    /// Imports a quickfix list from `<filepath>:<line>[:<col>]` format (`:qimport` / `<leader>Ql`).
    pub fn import_quickfix(&mut self, path_arg: Option<&str>) {
        let raw = path_arg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(self.config.quickfix.export_path.as_str());
        let target = {
            let p = PathBuf::from(raw);
            if p.is_absolute() {
                p
            } else {
                self.workspace_root.join(p)
            }
        };
        let content = match std::fs::read_to_string(&target) {
            Ok(s) => s,
            Err(e) => {
                self.status_message = format!("Quickfix import failed: {e}");
                return;
            }
        };
        let items = match QuickfixList::parse_import_str(&content, &self.workspace_root) {
            Ok(v) => v,
            Err(e) => {
                self.status_message = e.to_string();
                return;
            }
        };

        let mut file_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            // Prefer open buffer text if the file is already loaded.
            let open_match = self.buffers.iter().find_map(|(&bid, b)| {
                let p = b.kind.file_path()?;
                if p == item.path {
                    let line_text = if item.line < b.rope.len_lines() {
                        b.rope
                            .line(item.line)
                            .to_string()
                            .trim_end_matches(['\r', '\n'])
                            .to_string()
                    } else {
                        String::new()
                    };
                    Some((bid, b.readonly, line_text))
                } else {
                    None
                }
            });

            let (buffer_id, immutable, text) = if let Some((bid, ro, txt)) = open_match {
                (Some(bid), ro, txt)
            } else {
                let lines = file_cache.entry(item.path.clone()).or_insert_with(|| {
                    std::fs::read_to_string(&item.path)
                        .map(|s| s.lines().map(ToString::to_string).collect())
                        .unwrap_or_default()
                });
                let txt = lines.get(item.line).cloned().unwrap_or_default();
                (None, false, txt)
            };

            let display_path = shorten_display_path(&item.path, &self.workspace_root);
            entries.push(QuickfixEntry {
                id: 0,
                path: Some(item.path),
                buffer_id,
                line: item.line,
                col: item.col,
                text,
                trimmed_prefix: String::new(),
                display_path,
                severity: None,
                valid: true,
                immutable,
            });
        }

        let count = entries.len();
        self.set_quickfix_entries(entries);
        self.open_quickfix();
        let disp = shorten_display_path(&target, &self.workspace_root);
        self.status_message = format!("Quickfix: imported {count} entries from {disp}");
    }

    /// Applies edits made in the magic quickfix buffer back to the backing files/buffers (`:w`).
    pub fn save_quickfix_buffer(&mut self) {
        if !self.quickfix.is_editable() {
            self.status_message = "Quickfix: buffer is immutable".into();
            return;
        }
        let buf_text = self.active().text();
        let plan = match self.quickfix.plan_edits(&buf_text) {
            Ok(p) => p,
            Err(e) => {
                self.status_message = e.to_string();
                return;
            }
        };

        let autosave = self.config.quickfix.autosave.trim().to_ascii_lowercase();
        let mut by_target: HashMap<QuickfixTarget, Vec<(usize, String, String)>> = HashMap::new();
        for edit in plan.edits {
            by_target.entry(edit.target).or_default().push((
                edit.line,
                edit.expected_old,
                edit.new_text,
            ));
        }

        let mut applied_edits = 0usize;
        let mut touched_targets = 0usize;
        let mut errors: Vec<String> = Vec::new();

        for (target, mut line_edits) in by_target {
            line_edits.sort_by_key(|(l, _, _)| *l);
            match target {
                QuickfixTarget::Buffer(bid) => {
                    if let Some(buf) = self.buffers.get_mut(&bid) {
                        if buf.readonly || buf.kind.is_special() {
                            errors.push(format!("{} is immutable", buf.kind.display_name()));
                            continue;
                        }
                        let mut changes = Vec::new();
                        for (line_idx, _old, new_text) in &line_edits {
                            if *line_idx >= buf.rope.len_lines() {
                                continue;
                            }
                            let start = buf.rope.line_to_char(*line_idx);
                            let slice = buf.rope.line(*line_idx);
                            let raw_len = slice.len_chars();
                            let nl_len = if raw_len >= 2
                                && slice.char(raw_len - 2) == '\r'
                                && slice.char(raw_len - 1) == '\n'
                            {
                                2
                            } else if raw_len >= 1 && matches!(slice.char(raw_len - 1), '\n' | '\r')
                            {
                                1
                            } else {
                                0
                            };
                            let end = start + raw_len - nl_len;
                            changes.push(Change::new(start, end, new_text.clone()));
                        }
                        if !changes.is_empty() {
                            let tx = Transaction::from_changes(changes);
                            buf.apply_transaction(tx, "quickfix edit", Assoc::After);
                            applied_edits += line_edits.len();
                            touched_targets += 1;
                            self.resync_buffer_after_undo(bid);
                        }
                    }
                }
                QuickfixTarget::File(path) => {
                    let open_bid = self.buffers.iter().find_map(|(&bid, b)| {
                        (b.kind.file_path() == Some(path.as_path())).then_some(bid)
                    });
                    if let Some(bid) = open_bid {
                        let was_dirty = self.buffers[&bid].dirty;
                        let is_ro = self.buffers[&bid].readonly;
                        if is_ro {
                            errors.push(format!("{} is read-only", path.display()));
                            continue;
                        }
                        let mut changes = Vec::new();
                        if let Some(buf) = self.buffers.get(&bid) {
                            for (line_idx, _old, new_text) in &line_edits {
                                if *line_idx >= buf.rope.len_lines() {
                                    continue;
                                }
                                let start = buf.rope.line_to_char(*line_idx);
                                let slice = buf.rope.line(*line_idx);
                                let raw_len = slice.len_chars();
                                let nl_len = if raw_len >= 2
                                    && slice.char(raw_len - 2) == '\r'
                                    && slice.char(raw_len - 1) == '\n'
                                {
                                    2
                                } else if raw_len >= 1
                                    && matches!(slice.char(raw_len - 1), '\n' | '\r')
                                {
                                    1
                                } else {
                                    0
                                };
                                let end = start + raw_len - nl_len;
                                changes.push(Change::new(start, end, new_text.clone()));
                            }
                        }
                        if !changes.is_empty() {
                            let tx = Transaction::from_changes(changes);
                            if let Some(buf) = self.buffers.get_mut(&bid) {
                                buf.apply_transaction(tx, "quickfix edit", Assoc::After);
                            }
                            self.resync_buffer_after_undo(bid);
                            applied_edits += line_edits.len();
                            touched_targets += 1;
                            let should_save = autosave == "always"
                                || autosave == "true"
                                || (autosave == "unmodified" && !was_dirty);
                            if should_save && let Some(buf) = self.buffers.get_mut(&bid) {
                                let content = buf.text();
                                if std::fs::write(&path, &content).is_ok() {
                                    buf.dirty = false;
                                    if let Ok(meta) = std::fs::metadata(&path)
                                        && let Ok(m) = meta.modified()
                                    {
                                        self.buffer_mtimes.insert(bid, m);
                                    }
                                }
                            }
                        }
                    } else {
                        let raw = match std::fs::read_to_string(&path) {
                            Ok(s) => s,
                            Err(e) => {
                                errors.push(format!("{}: {e}", path.display()));
                                continue;
                            }
                        };
                        let crlf = raw.contains("\r\n");
                        let trailing_nl = raw.ends_with('\n');
                        let mut lines: Vec<String> = raw
                            .split('\n')
                            .map(|l| l.trim_end_matches('\r').to_string())
                            .collect();
                        if trailing_nl && lines.last().is_some_and(|l| l.is_empty()) {
                            lines.pop();
                        }
                        let mut file_applied = 0usize;
                        for (line_idx, expected_old, new_text) in &line_edits {
                            if let Some(slot) = lines.get_mut(*line_idx) {
                                if *slot != *expected_old
                                    && slot.trim_start() != expected_old.trim_start()
                                {
                                    errors.push(format!(
                                        "{}:{}: source changed on disk",
                                        path.display(),
                                        line_idx + 1
                                    ));
                                    continue;
                                }
                                *slot = new_text.clone();
                                file_applied += 1;
                            }
                        }
                        if file_applied > 0 {
                            let sep = if crlf { "\r\n" } else { "\n" };
                            let mut out = lines.join(sep);
                            if trailing_nl {
                                out.push_str(sep);
                            }
                            match std::fs::write(&path, out) {
                                Ok(()) => {
                                    applied_edits += file_applied;
                                    touched_targets += 1;
                                }
                                Err(e) => errors.push(format!("{}: {e}", path.display())),
                            }
                        }
                    }
                }
            }
        }

        // Update quickfix list with kept/updated entries and refresh buffer.
        let trim_mode = TrimWhitespaceMode::parse(&self.config.quickfix.trim_leading_whitespace);
        let prev_cur = self.quickfix.current;
        self.quickfix
            .set_entries(plan.kept_entries, &self.workspace_root, trim_mode);
        if let Some(c) = prev_cur
            && !self.quickfix.is_empty()
        {
            self.quickfix.current = Some(c.min(self.quickfix.len() - 1));
        }
        self.sync_quickfix_buffer();

        if !errors.is_empty() {
            self.status_message = format!(
                "Quickfix: applied {applied_edits} change(s), {} error(s): {}",
                errors.len(),
                errors[0]
            );
        } else if applied_edits > 0 {
            self.status_message =
                format!("Quickfix: applied {applied_edits} change(s) in {touched_targets} file(s)");
        } else {
            self.status_message = format!("Quickfix: updated ({} entries)", self.quickfix.len());
        }
    }

    /// Computes Tree-sitter syntax highlights for visible lines of the quickfix buffer.
    fn refresh_quickfix_highlights(
        &mut self,
        buf_id: BufferId,
        start_line: usize,
        end_line: usize,
    ) {
        let Some(buf) = self.buffers.get(&buf_id) else {
            return;
        };
        let total = buf.rope.len_lines();
        let clamped_end = end_line.min(total);
        if start_line >= clamped_end {
            if let Some(b) = self.buffers.get_mut(&buf_id) {
                b.highlights.clear();
            }
            return;
        }

        let by_id: HashMap<usize, &QuickfixEntry> =
            self.quickfix.entries.iter().map(|e| (e.id, e)).collect();

        // Collect `(lang, buf_code_start_byte, code_text)` per visible line.
        let mut by_lang: HashMap<&'static str, Vec<(usize, String)>> = HashMap::new();
        for line_idx in start_line..clamped_end {
            let line_start_byte = buf.rope.line_to_byte(line_idx);
            let line_str = buf.rope.line(line_idx).to_string();
            let trimmed = line_str.trim_end_matches(['\r', '\n']);
            let Some((id, prefix_bytes)) = parse_concealed_id(trimmed) else {
                continue;
            };
            let Some(entry) = by_id.get(&id) else {
                continue;
            };
            let lang = entry
                .path
                .as_deref()
                .and_then(vee_core::buffer::detect_language_from_path)
                .or_else(|| {
                    entry.buffer_id.and_then(|bid| {
                        self.buffers
                            .get(&bid)
                            .and_then(|b| b.kind.file_path())
                            .and_then(vee_core::buffer::detect_language_from_path)
                    })
                });
            let Some(lang) = lang else {
                continue;
            };
            let code = &trimmed[prefix_bytes..];
            if code.is_empty() {
                continue;
            }
            by_lang
                .entry(lang)
                .or_default()
                .push((line_start_byte + prefix_bytes, code.to_string()));
        }

        let mut spans: Vec<HighlightSpan> = Vec::new();
        for (lang, items) in by_lang {
            let mut combined = String::new();
            let mut ranges: Vec<(usize, usize, usize)> = Vec::with_capacity(items.len());
            for (buf_offset, code) in &items {
                if !combined.is_empty() {
                    combined.push('\n');
                }
                let s = combined.len();
                combined.push_str(code);
                let e = combined.len();
                ranges.push((*buf_offset, s, e));
            }
            if combined.is_empty() {
                continue;
            }
            let rope = ropey::Rope::from_str(&combined);
            let state = match self.quickfix_syntax_states.entry(lang.to_string()) {
                std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                std::collections::hash_map::Entry::Vacant(e) => {
                    SyntaxState::new(lang, &self.syntax_registry)
                        .ok()
                        .map(|st| e.insert(st))
                }
            };
            let Some(st) = state else {
                continue;
            };
            st.parse_full(&rope);
            let batch_spans =
                st.highlights_in_range(&rope, &self.syntax_registry, 0..combined.len());
            let mut r_idx = 0usize;
            for sp in batch_spans {
                while r_idx < ranges.len() && ranges[r_idx].2 <= sp.start_byte {
                    r_idx += 1;
                }
                if r_idx >= ranges.len() {
                    break;
                }
                let (buf_offset, s, e) = ranges[r_idx];
                if sp.end_byte <= s {
                    continue;
                }
                let rel_start = sp.start_byte.saturating_sub(s);
                let rel_end = sp.end_byte.min(e).saturating_sub(s);
                if rel_start < rel_end {
                    spans.push(HighlightSpan {
                        start_byte: buf_offset + rel_start,
                        end_byte: buf_offset + rel_end,
                        capture: sp.capture,
                    });
                }
            }
        }
        spans.sort_by_key(|s| (s.start_byte, s.end_byte));
        if let Some(b) = self.buffers.get_mut(&buf_id) {
            b.highlights = spans;
        }
    }

    /// Toggles the Git Fugitive top split (`<leader>gg`).
    pub fn toggle_git_status(&mut self) {
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::GitStatus(_)))
        }) {
            if self.windows.close_window(existing_win) {
                self.sync_active_buffer_from_window();
                return;
            }
            if let Some(prev) = self.previous_buffer {
                self.switch_buffer(prev);
                return;
            }
        }
        if let Err(e) = self.open_git_status() {
            self.status_message = format!("Git error: {e}");
        }
    }

    /// Opens the Telescope-style built-in finder overlay backed by unified buffers.
    pub fn open_finder(&mut self, kind: PickerKind) {
        self.open_finder_with_query(kind, "");
    }

    pub fn open_finder_with_query(&mut self, kind: PickerKind, initial_query: &str) {
        let prompt_buf = self.create_buffer(BufferKind::FinderPrompt, initial_query);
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
                    let display = match &b.kind {
                        BufferKind::File(p) => p
                            .strip_prefix(&self.workspace_root)
                            .unwrap_or(p)
                            .to_string_lossy()
                            .replace('\\', "/"),
                        _ => b.kind.display_name(),
                    };
                    Some(PickerItem {
                        display,
                        path: b.kind.file_path().map(PathBuf::from),
                        relative_path: None,
                        line: Some(b.cursor_line_col(b.cursors.primary().head).0),
                        col: None,
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: Some(*id),
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                    })
                })
                .collect(),
            PickerKind::Diagnostics | PickerKind::Errors => {
                let errors_only = kind == PickerKind::Errors;
                let mut items = Vec::new();
                for b in self.buffers.values() {
                    for d in &b.diagnostics {
                        if errors_only && d.severity != DiagnosticSeverity::Error {
                            continue;
                        }
                        items.push(PickerItem {
                            display: format!(
                                "{}:{}: {:?}: {}",
                                b.kind.display_name(),
                                d.line + 1,
                                d.severity,
                                d.message
                            ),
                            path: b.kind.file_path().map(PathBuf::from),
                            relative_path: None,
                            line: Some(d.line),
                            col: Some(d.col),
                            line_content: None,
                            match_ranges: Vec::new(),
                            buffer_id: Some(b.id),
                            preview_override: None,
                            git_status: None,
                            frecency: None,
                        });
                    }
                }
                items
            }
            PickerKind::CurrentBuffer => {
                let active_id = self.active_buffer;
                let show_ln = self.config.finder.show_line_numbers;
                let buf = self.active();
                let path = buf.kind.file_path().map(PathBuf::from);
                buf.text()
                    .lines()
                    .enumerate()
                    .map(|(idx, line)| PickerItem {
                        display: if show_ln {
                            format!("{:>4}: {}", idx + 1, line)
                        } else {
                            line.to_string()
                        },
                        path: path.clone(),
                        relative_path: None,
                        line: Some(idx),
                        col: Some(0),
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: Some(active_id),
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                    })
                    .collect()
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
                                relative_path: None,
                                line: None,
                                col: None,
                                line_content: None,
                                match_ranges: Vec::new(),
                                buffer_id: None,
                                preview_override: Some(show.lines().map(String::from).collect()),
                                git_status: None,
                                frecency: None,
                            }
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            }
            PickerKind::TreeSitter => {
                if let Some(specs) = &self.ts_catalog {
                    self.build_treesitter_picker_items(specs)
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
            grep_mode: FinderGrepMode::Plain,
            grep_regex_error: None,
            preview_cache: HashMap::new(),
            preview_syntax_states: HashMap::new(),
            pending_location: None,
        });
        self.update_finder_results();
    }

    /// Loads or fetches the cached preview + syntax highlights for the currently selected finder item.
    fn resolve_selected_preview(
        session: &mut FinderSession,
        syntax_registry: &SyntaxRegistry,
    ) -> CachedPreviewData {
        let Some(item) = session.filtered.get(session.selected) else {
            return ("Preview".to_string(), Vec::new(), None, None, Vec::new());
        };
        let key: PreviewCacheKey = (item.path.clone(), item.line, item.display.clone());
        if let Some(cached) = session.preview_cache.get(&key) {
            return cached.clone();
        }
        let data = load_preview_data(item, 50);
        let preview_text = data.lines.join("\n");
        let highlights = if let Some(path) = &item.path {
            if let Some(lang) = vee_core::buffer::detect_language_from_path(path) {
                let rope = ropey::Rope::from_str(&preview_text);
                let state = match session.preview_syntax_states.entry(lang.to_string()) {
                    std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                    std::collections::hash_map::Entry::Vacant(e) => {
                        SyntaxState::new(lang, syntax_registry)
                            .ok()
                            .map(|st| e.insert(st))
                    }
                };
                if let Some(st) = state {
                    st.parse_full(&rope);
                    st.highlights_in_range(&rope, syntax_registry, 0..rope.len_bytes())
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        let tuple = (
            data.title,
            data.lines,
            data.start_line,
            data.highlight_line,
            highlights,
        );
        if session.preview_cache.len() >= 64 {
            session.preview_cache.clear();
        }
        session.preview_cache.insert(key, tuple.clone());
        tuple
    }

    /// Fast path for finder cursor movement (`Up`/`Down`/`Ctrl-n`/`Ctrl-p`/`Ctrl-j`/`Ctrl-k`):
    /// skips re-running fuzzy search / grep and updates `Overlay::Finder` in place.
    pub fn update_finder_selection(&mut self) {
        let Some(session) = &mut self.finder else {
            return;
        };
        if session.selected >= session.filtered.len() {
            session.selected = session.filtered.len().saturating_sub(1);
        }
        let selected = session.selected;
        let preview_id = session.preview_buf;
        let (preview_title, preview_lines, preview_start_line, preview_hl, preview_highlights) =
            Self::resolve_selected_preview(session, &self.syntax_registry);

        if let Some(pb) = self.buffers.get_mut(&preview_id) {
            pb.set_virtual_content(&preview_lines.join("\n"));
            pb.highlights = preview_highlights.clone();
        }

        if let Some(Overlay::Finder {
            selected: ov_selected,
            preview_title: ov_title,
            preview_lines: ov_lines,
            preview_start_line: ov_start,
            preview_highlight_line: ov_hl,
            preview_highlights: ov_highlights,
            ..
        }) = &mut self.overlay
        {
            *ov_selected = selected;
            *ov_title = preview_title;
            *ov_lines = preview_lines;
            *ov_start = preview_start_line;
            *ov_hl = preview_hl;
            *ov_highlights = preview_highlights;
        } else {
            self.update_finder_results();
        }
    }

    /// Batch-highlights live grep match lines grouped by detected language using
    /// cached Tree-sitter `SyntaxState`s so each language is parsed at most once.
    fn highlight_grep_items(
        items: &[PickerItem],
        syntax_states: &mut HashMap<String, SyntaxState>,
        syntax_registry: &SyntaxRegistry,
    ) -> Vec<Vec<HighlightSpan>> {
        let mut per_item: Vec<Vec<HighlightSpan>> = vec![Vec::new(); items.len()];
        let mut by_lang: HashMap<&'static str, Vec<usize>> = HashMap::new();
        for (idx, item) in items.iter().enumerate() {
            if item.line_content.is_some()
                && let Some(path) = &item.path
                && let Some(lang) = vee_core::buffer::detect_language_from_path(path)
            {
                by_lang.entry(lang).or_default().push(idx);
            }
        }
        for (lang, indices) in by_lang {
            let mut combined = String::new();
            let mut ranges: Vec<(usize, usize, usize)> = Vec::with_capacity(indices.len());
            for &idx in &indices {
                let Some(line) = items[idx].line_content.as_deref() else {
                    continue;
                };
                if !combined.is_empty() {
                    combined.push('\n');
                }
                let start = combined.len();
                combined.push_str(line);
                let end = combined.len();
                ranges.push((idx, start, end));
            }
            if combined.is_empty() {
                continue;
            }
            let rope = ropey::Rope::from_str(&combined);
            let state = match syntax_states.entry(lang.to_string()) {
                std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
                std::collections::hash_map::Entry::Vacant(e) => {
                    SyntaxState::new(lang, syntax_registry)
                        .ok()
                        .map(|st| e.insert(st))
                }
            };
            let Some(st) = state else {
                continue;
            };
            st.parse_full(&rope);
            let spans = st.highlights_in_range(&rope, syntax_registry, 0..rope.len_bytes());
            let mut span_idx = 0usize;
            for (item_idx, line_start, line_end) in ranges {
                while span_idx < spans.len() && spans[span_idx].end_byte <= line_start {
                    span_idx += 1;
                }
                let mut k = span_idx;
                while k < spans.len() && spans[k].start_byte < line_end {
                    let sp = &spans[k];
                    let s = sp.start_byte.max(line_start) - line_start;
                    let e = sp.end_byte.min(line_end) - line_start;
                    if s < e {
                        per_item[item_idx].push(HighlightSpan {
                            start_byte: s,
                            end_byte: e,
                            capture: sp.capture.clone(),
                        });
                    }
                    k += 1;
                }
            }
        }
        per_item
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
                    let (items, regex_err) =
                        fff.live_grep_with_mode(&query, session.grep_mode, 200);
                    session.grep_regex_error = regex_err;
                    items
                } else {
                    session.grep_regex_error = None;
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
        let (preview_title, preview_lines, preview_start_line, preview_hl, preview_highlights) =
            Self::resolve_selected_preview(session, &self.syntax_registry);
        let preview_text = preview_lines.join("\n");

        let is_live_grep = session.kind == PickerKind::LiveGrep;
        let (title, prompt_hint) = if is_live_grep {
            let t = if let Some(err) = &session.grep_regex_error {
                format!("Grep [fallback: {}]", err)
            } else {
                "Grep".to_string()
            };
            let hint = format!("<S-Tab> {}", session.grep_mode.label());
            (t, Some(hint))
        } else {
            (session.kind.title().to_string(), None)
        };
        let grep_highlights = if is_live_grep {
            Self::highlight_grep_items(
                &session.filtered,
                &mut session.preview_syntax_states,
                &self.syntax_registry,
            )
        } else {
            Vec::new()
        };
        let show_finder_ln = self.config.finder.show_line_numbers;
        let is_buffers = matches!(session.kind, PickerKind::Buffers);
        let results_display: Vec<vee_ui::FinderResultItem> = session
            .filtered
            .iter()
            .enumerate()
            .map(|(idx, i)| {
                let grep = if is_live_grep {
                    i.line_content.as_ref().map(|lc| vee_ui::GrepResultInfo {
                        relative_path: i.relative_path.clone().unwrap_or_else(|| i.display.clone()),
                        line_number: i.line.unwrap_or(0) + 1,
                        col_number: i.col.unwrap_or(0) + 1,
                        line_content: lc.clone(),
                        match_ranges: i.match_ranges.clone(),
                        highlights: grep_highlights.get(idx).cloned().unwrap_or_default(),
                    })
                } else {
                    None
                };
                let display = if !show_finder_ln && is_live_grep {
                    if let Some(line) = i.line {
                        let needle = format!(":{}: ", line + 1);
                        i.display.replacen(&needle, ": ", 1)
                    } else {
                        i.display.clone()
                    }
                } else {
                    i.display.clone()
                };
                vee_ui::FinderResultItem {
                    display,
                    path: i.path.as_ref().map(|p| p.to_string_lossy().into_owned()),
                    git_status: i.git_status.clone(),
                    frecency: i.frecency,
                    grep,
                    buffer_number: if is_buffers {
                        i.buffer_id.map(|id| id.0)
                    } else {
                        None
                    },
                }
            })
            .collect();
        let selected = session.selected;

        if let Some(rb) = self.buffers.get_mut(&results_id) {
            rb.set_virtual_content(&results_text);
        }
        if let Some(pb) = self.buffers.get_mut(&preview_id) {
            pb.set_virtual_content(&preview_text);
            pb.highlights = preview_highlights.clone();
        }

        let mut layout = self.config.finder.to_layout();
        layout.nerd_font = self.config.nerd_font;

        self.overlay = Some(Overlay::Finder {
            title,
            prompt: query,
            prompt_hint,
            results: results_display,
            selected,
            preview_title,
            preview_lines,
            preview_start_line,
            preview_highlight_line: preview_hl,
            preview_highlights,
            layout,
        });
    }

    /// Overrides the active buffer's filetype/language (`:set ft=<lang>` / `:setf <lang>`),
    /// reinitializing Tree-sitter syntax highlighting and attaching LSP if configured.
    pub fn set_active_filetype(&mut self, raw: &str) {
        let id = self.active_buffer;
        self.syntax_states.remove(&id);
        self.highlight_cache.remove(&id);
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.highlights.clear();
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.language = None;
            }
            self.status_message = "filetype=".into();
            return;
        }
        let lang = normalize_filetype(trimmed);
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.language = Some(lang.clone());
        }
        self.init_syntax_for_buffer(id);
        self.ensure_lsp_for_buffer(id);
        self.status_message = format!("filetype={lang}");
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
        if self.git_index_stamp.is_none() {
            self.git_index_stamp = Some(read_git_index_stamp(&root));
        }
        let Some(path) = self
            .buffers
            .get(&id)
            .and_then(|b| b.kind.file_path().map(PathBuf::from))
        else {
            return;
        };
        let resolved = vee_git::resolve_symlink_path(&path);
        if vee_git::repo_rel_path(&root, &resolved).is_none() {
            self.git_base_cache.remove(&id);
            self.git_hunks.remove(&id);
            if let Some(buf) = self.buffers.get_mut(&id) {
                buf.git_signs.clear();
            }
            return;
        }
        let base = vee_git::load_git_index_base(&root, &resolved);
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
        if !self.config.enable_lsp || !self.config.lsp.enabled {
            return;
        }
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
            if self.lsp_opened_docs.insert((lang.clone(), path.clone())) {
                let _ = client.did_open(&path, &lang, buf.version as i32, &buf.text());
            }
            return;
        }

        if self.lsp_spawning.contains(&lang) {
            return;
        }

        if let Some(resolved) = self.config.lsp.resolve_server(&lang, &self.languages) {
            self.lsp_spawning.insert(lang.clone());
            let cmd = resolved.command.to_string_lossy().into_owned();
            let args = resolved.args;
            let root = self.workspace_root.clone();
            let tx = self.lsp_events_tx.clone();
            tokio::spawn(async move {
                match LspClient::spawn(lang.clone(), &cmd, &args, &root, tx.clone()).await {
                    Ok(client) => {
                        let client = Arc::new(client);
                        let _ = tx.send(LspEvent::ClientReady {
                            language: lang,
                            client,
                        });
                    }
                    Err(err) => {
                        let _ = tx.send(LspEvent::SpawnFailed {
                            language: lang,
                            error: err.to_string(),
                        });
                    }
                }
            });
        }
    }

    /// Overrides the executable path used for `GIT_EDITOR` shim invocations (useful in tests).
    pub fn set_git_editor_exe(&mut self, exe: PathBuf) {
        self.git_editor_exe_override = Some(exe);
    }

    /// Lazily starts the `GIT_EDITOR` localhost IPC server and returns the `GIT_EDITOR` command string.
    fn ensure_git_editor_command(&mut self) -> Option<String> {
        if self.git_shim_server.is_none() {
            match EditorShimServer::start(self.git_shim_tx.clone()) {
                Ok(srv) => self.git_shim_server = Some(srv),
                Err(e) => {
                    self.status_message = format!("Failed to start GIT_EDITOR shim: {e}");
                    return None;
                }
            }
        }
        let addr = self.git_shim_server.as_ref()?.addr();
        let exe = self
            .git_editor_exe_override
            .clone()
            .or_else(|| std::env::current_exe().ok())?;
        Some(format_git_editor_command(&exe, addr))
    }

    /// Spawns an async streaming git command with live output in a bottom split.
    /// Keeps focus in the current window while output streams.
    pub(crate) fn spawn_git_command(
        &mut self,
        repo_root: PathBuf,
        args: Vec<String>,
        title: String,
        auto_close_override: Option<bool>,
        use_editor_shim: bool,
    ) -> u64 {
        let auto_close_on_success =
            auto_close_override.unwrap_or_else(|| is_auto_close_subcommand(&args));
        let editor_cmd = if use_editor_shim {
            self.ensure_git_editor_command()
        } else {
            None
        };

        let out_buf = self.open_git_output_split(repo_root.clone(), title.clone());
        let job_id = self.git_next_job_id;
        self.git_next_job_id += 1;

        self.git_active_jobs.insert(
            job_id,
            GitJobState {
                repo_root: repo_root.clone(),
                started_at: std::time::Instant::now(),
                label: title.clone(),
                output_buf: out_buf,
                use_editor_shim,
            },
        );
        self.status_message = format!("{title}...");

        let spec = GitJobSpec {
            repo_root,
            args,
            title,
            auto_close_on_success,
            editor_cmd,
        };
        spawn_git_job(job_id, spec, self.git_job_tx.clone());
        job_id
    }

    /// Opens (or reuses) a bottom horizontal split for streaming git command output
    /// while preserving focus in the currently active window.
    fn open_git_output_split(&mut self, repo_root: PathBuf, title: String) -> BufferId {
        let prev_win = self.windows.active_window().id;
        // Reuse an existing GitOutput window if one is already open
        if let Some(existing_win) = self.windows.find_window(|w| {
            self.buffers
                .get(&w.buffer)
                .is_some_and(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
        }) {
            let existing_buf = self.windows.windows.get(&existing_win).map(|w| w.buffer);
            if let Some(bid) = existing_buf
                && let Some(b) = self.buffers.get_mut(&bid)
            {
                b.kind = BufferKind::GitOutput { title, repo_root };
                b.set_virtual_content("");
                return bid;
            }
        }

        let out_id = self.create_buffer(BufferKind::GitOutput { title, repo_root }, "");
        if let Some(b) = self.buffers.get_mut(&out_id) {
            b.readonly = true;
        }
        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::After,
            out_id,
            0.28,
        );
        self.windows.focus_window(prev_win);
        self.sync_active_buffer_from_window();
        out_id
    }

    /// Closes any window showing `out_buf` without disturbing the currently focused window.
    fn close_git_output_window(&mut self, out_buf: BufferId) {
        let prev_win = self.windows.active_window().id;
        while let Some(win_id) = self.windows.find_window(|w| w.buffer == out_buf) {
            if !self.windows.close_window(win_id) {
                break;
            }
        }
        if prev_win != self.windows.active_window().id {
            self.windows.focus_window(prev_win);
        }
        self.sync_active_buffer_from_window();
    }

    /// Notifies a pending `GIT_EDITOR` shim session (if any) for `buf_id` with `exit_code`.
    pub(crate) fn notify_git_editor_session(&mut self, buf_id: BufferId, exit_code: i32) -> bool {
        if let Some(tx) = self.git_editor_sessions.remove(&buf_id) {
            if exit_code == 0
                && self.buffers.get(&buf_id).is_some_and(|b| {
                    matches!(
                        &b.kind,
                        BufferKind::File(p)
                            if p.file_name().and_then(|n| n.to_str()) == Some("COMMIT_EDITMSG")
                    )
                })
                && !self.git_closed_commit_buffers.contains(&buf_id)
            {
                self.git_closed_commit_buffers.push(buf_id);
            }
            let _ = tx.send(exit_code);
            true
        } else {
            false
        }
    }

    /// Closes a `GIT_EDITOR` buffer cleanly without quitting the editor and notifies the shim.
    fn close_git_editor_buffer(&mut self, buf_id: BufferId, exit_code: i32) {
        if self.windows.window_count() > 1 {
            let _ = self.windows.close_active();
            self.sync_active_buffer_from_window();
        } else if let Some(prev) = self.previous_buffer
            && prev != buf_id
            && self.buffers.contains_key(&prev)
        {
            self.switch_buffer(prev);
        } else {
            let fallback = self
                .buffer_order
                .iter()
                .copied()
                .find(|&id| id != buf_id && self.buffers.contains_key(&id));
            if let Some(other) = fallback {
                self.switch_buffer(other);
            }
        }
        self.notify_git_editor_session(buf_id, exit_code);
    }

    fn handle_git_shim_request(&mut self, req: EditorShimRequest) {
        let abs = req.path.canonicalize().unwrap_or(req.path);
        let text = std::fs::read_to_string(&abs).unwrap_or_default();
        // Open as a regular BufferKind::File (reusing if already open, reloading from disk)
        let id = if let Some((&existing_id, _)) = self
            .buffers
            .iter()
            .find(|(_, b)| matches!(&b.kind, BufferKind::File(p) if p == &abs))
        {
            if let Some(b) = self.buffers.get_mut(&existing_id) {
                b.set_virtual_content(&text);
                b.mark_saved();
            }
            existing_id
        } else {
            self.create_buffer(BufferKind::File(abs.clone()), &text)
        };
        if let Ok(meta) = std::fs::metadata(&abs)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.refresh_git_buffer_highlights(id);
        // Always open interactive GIT_EDITOR files in their own split so `:x`/`:q`/`:cq`
        // closes only the prompt split and returns cleanly to the user's previous window.
        self.window_split(SplitDirection::Horizontal, SplitPlacement::Before, Some(id));
        self.git_editor_sessions.insert(id, req.reply_tx);
    }

    fn handle_git_job_event(&mut self, ev: GitJobEvent) {
        match ev {
            GitJobEvent::Output { job_id, chunk } => {
                if let Some(state) = self.git_active_jobs.get(&job_id) {
                    let out_id = state.output_buf;
                    if let Some(buf) = self.buffers.get_mut(&out_id) {
                        let mut cur = buf.text();
                        cur.push_str(&chunk);
                        buf.set_virtual_content(&cur);
                        let last_line = buf.rope.len_lines().saturating_sub(1);
                        buf.scroll_line = last_line.saturating_sub(8);
                    }
                }
            }
            GitJobEvent::Finished {
                job_id,
                repo_root,
                title,
                exit_code,
                auto_close_on_success,
            } => {
                let job_state = self.git_active_jobs.remove(&job_id);
                let out_buf = job_state.as_ref().map(|s| s.output_buf);
                let used_editor_shim = job_state.as_ref().is_some_and(|s| s.use_editor_shim);
                if used_editor_shim {
                    let pending_commit_bufs: Vec<BufferId> =
                        self.git_closed_commit_buffers.drain(..).collect();
                    if exit_code == 0 {
                        for bid in pending_commit_bufs {
                            if !self.windows.is_buffer_visible(bid)
                                && !self.git_editor_sessions.contains_key(&bid)
                            {
                                self.purge_buffer_metadata(bid);
                            }
                        }
                    }
                }
                let last_line = out_buf
                    .and_then(|bid| self.buffers.get(&bid))
                    .and_then(|b| {
                        b.text()
                            .lines()
                            .rev()
                            .map(str::trim)
                            .find(|l| !l.is_empty())
                            .map(String::from)
                    });

                if exit_code == 0 && auto_close_on_success {
                    if let Some(bid) = out_buf {
                        self.close_git_output_window(bid);
                    }
                    self.status_message = match last_line {
                        Some(summary) => format!("{title}: {summary}"),
                        None => format!("{title}: done"),
                    };
                } else if exit_code != 0 {
                    self.status_message = match last_line {
                        Some(err) => format!("{title} failed (exit {exit_code}): {err}"),
                        None => format!("{title} failed (exit {exit_code})"),
                    };
                } else {
                    self.status_message = format!("{title}: done");
                }

                self.git_branch = vee_git::current_branch(&repo_root);
                self.invalidate_git_completion_caches();
                let status_ids: Vec<BufferId> = self
                    .buffers
                    .iter()
                    .filter_map(|(&id, b)| {
                        matches!(&b.kind, BufferKind::GitStatus(r) if r == &repo_root).then_some(id)
                    })
                    .collect();
                for sid in status_ids {
                    self.refresh_fugitive_status_buffer(sid);
                }
                let file_ids: Vec<BufferId> = self
                    .buffers
                    .iter()
                    .filter_map(|(&id, b)| matches!(b.kind, BufferKind::File(_)).then_some(id))
                    .collect();
                for fid in file_ids {
                    self.refresh_git_signs(fid);
                }
            }
        }
    }

    /// Returns the animated indicator text while any background git job is running.
    pub fn git_push_indicator(&self) -> Option<String> {
        let state = self.git_active_jobs.values().next()?;
        const SPINNER: &[char] = &['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
        let frame = ((state.started_at.elapsed().as_millis() / 80) as usize) % SPINNER.len();
        Some(format!("↑ {} {}", SPINNER[frame], state.label))
    }

    pub fn has_active_git_jobs(&self) -> bool {
        !self.git_active_jobs.is_empty()
    }

    pub fn is_git_push_in_flight(&self) -> bool {
        self.has_active_git_jobs()
    }

    /// Awaits the next `GIT_EDITOR` shim request and opens its buffer (primarily for tests).
    pub async fn wait_for_git_editor_request(&mut self) -> bool {
        if let Some(req) = self.git_shim_rx.recv().await {
            self.handle_git_shim_request(req);
            true
        } else {
            false
        }
    }

    /// Awaits completion of all in-flight background git jobs (primarily for deterministic tests).
    pub async fn wait_for_git_jobs(&mut self) {
        while !self.git_active_jobs.is_empty() {
            if let Some(ev) = self.git_job_rx.recv().await {
                self.handle_git_job_event(ev);
            } else {
                break;
            }
        }
    }

    /// Alias kept for existing tests waiting on background push jobs.
    pub async fn wait_for_git_push(&mut self) {
        self.wait_for_git_jobs().await;
    }

    /// Returns `true` when any background async task (hover, formatting, git job) is in flight
    /// so the main event loop can use a tighter poll interval for near-instant display.
    pub fn has_pending_async_work(&self) -> bool {
        self.hover_in_flight.is_some()
            || !self.format_in_flight.is_empty()
            || !self.git_active_jobs.is_empty()
            || self.cmp_lsp_pending.is_some()
            || self.ts_catalog_loading
            || !self.ts_installing.is_empty()
    }

    /// Waits for any in-flight background formatting job for `id` to complete and applies it.
    /// Used by `:wq`/`:x` so quitting immediately after save doesn't drop format-on-save.
    pub async fn flush_pending_format(&mut self, id: BufferId) {
        while self.format_in_flight.contains_key(&id) {
            let Some(ready) = self.format_ready_rx.recv().await else {
                break;
            };
            self.handle_format_ready(ready);
        }
    }

    fn handle_format_ready(&mut self, ready: FormatReady) {
        if self.format_in_flight.get(&ready.buffer_id) == Some(&ready.seq) {
            self.format_in_flight.remove(&ready.buffer_id);
        } else if self.format_in_flight.contains_key(&ready.buffer_id) {
            // Superseded by a newer format request on the same buffer.
            return;
        }

        match ready.outcome {
            FormatOutcome::Applied { tx, formatter_name } => {
                let version_matches = self
                    .buffers
                    .get(&ready.buffer_id)
                    .is_some_and(|b| b.version == ready.buffer_version);
                if !version_matches {
                    if !ready.on_save {
                        self.status_message =
                            "Format skipped (buffer modified while formatting)".into();
                    }
                    return;
                }
                if !tx.is_empty() {
                    self.apply_tx_to_buffer(ready.buffer_id, tx, "format", Assoc::Before);
                    if self.active_buffer == ready.buffer_id {
                        self.clamp_normal_cursors();
                    }
                    if let Some(target) = ready.save_path {
                        let text = self
                            .buffers
                            .get(&ready.buffer_id)
                            .map(|b| b.text())
                            .unwrap_or_default();
                        match std::fs::write(&target, &text) {
                            Ok(()) => {
                                if let Some(b) = self.buffers.get_mut(&ready.buffer_id) {
                                    b.mark_saved();
                                    if self.config.undofile
                                        && b.undo_tree.nodes().len() > 1
                                        && let Some(undo_dir) = self.config.resolved_undo_dir()
                                    {
                                        let undo_path =
                                            vee_core::undo_file_path_for(&undo_dir, &target);
                                        let _ = b.undo_tree.save_compressed(&undo_path, &text);
                                    }
                                }
                                if let Ok(meta) = std::fs::metadata(&target)
                                    && let Ok(mtime) = meta.modified()
                                {
                                    self.buffer_mtimes.insert(ready.buffer_id, mtime);
                                }
                                self.buffer_w12_mtimes.remove(&ready.buffer_id);
                                self.reload_git_base_and_signs(ready.buffer_id);
                                if let Some(lang) = self
                                    .buffers
                                    .get(&ready.buffer_id)
                                    .and_then(|b| b.language.clone())
                                    && let Some(client) = self.lsp_clients.get(&lang)
                                {
                                    let _ = client.did_save(&target, Some(&text));
                                    let _ = client.did_change_watched_files(&target, 2);
                                }
                                self.status_message = format!(
                                    "\"{}\" {}B written (formatted with {formatter_name})",
                                    target.display(),
                                    text.len()
                                );
                            }
                            Err(e) => self.status_message = format!("Write error: {e}"),
                        }
                    } else if !ready.on_save {
                        self.status_message = format!("Formatted with {formatter_name}");
                    }
                } else if !ready.on_save {
                    self.status_message = format!("Formatted with {formatter_name}");
                }
            }
            FormatOutcome::Failed(msg) => {
                if !ready.on_save {
                    self.status_message = msg;
                }
            }
            FormatOutcome::Skipped => {}
        }
    }

    /// Looks up a cached LSP hover response for `(buffer_id, buffer_version, line, col)`.
    /// Matches either an exact `(line, col)` or any position inside the LSP-reported `HoverRange`.
    #[inline]
    pub fn hover_cache_lookup(
        &self,
        buffer_id: BufferId,
        buffer_version: u64,
        line: usize,
        col: usize,
    ) -> Option<(&Arc<str>, &Arc<Vec<HighlightSpan>>)> {
        self.hover_cache.iter().rev().find_map(|entry| {
            if entry.buffer_id == buffer_id
                && entry.buffer_version == buffer_version
                && (entry.range.is_some_and(|r| r.contains(line, col))
                    || (entry.line == line && entry.col == col))
            {
                Some((&entry.text, &entry.highlights))
            } else {
                None
            }
        })
    }

    fn hover_cache_insert(&mut self, entry: HoverCacheEntry) {
        if self.hover_cache.len() >= HOVER_CACHE_CAPACITY {
            self.hover_cache.remove(0);
        }
        self.hover_cache.push(entry);
    }

    /// Drains any pending async LSP and background Tree-sitter / Git events.
    pub fn poll_lsp_events(&mut self) {
        self.check_external_modifications(false);
        self.poll_autosave();
        self.poll_treesitter_events();
        self.prune_expired_notifications();
        while let Ok(req) = self.git_shim_rx.try_recv() {
            self.handle_git_shim_request(req);
        }
        while let Ok(ev) = self.git_job_rx.try_recv() {
            self.handle_git_job_event(ev);
        }
        while let Ok(ready) = self.format_ready_rx.try_recv() {
            self.handle_format_ready(ready);
        }
        if let Some((bid, ver, line, col, manual, mut rx)) = self.cmp_lsp_pending.take() {
            match rx.try_recv() {
                Ok(lsp_items) => {
                    if self.mode == Mode::Insert
                        && self.active_buffer == bid
                        && self.active().version == ver
                    {
                        let buf = self.active();
                        let ctx = crate::cmp::CompletionContext {
                            rope: &buf.rope,
                            buffer_kind: &buf.kind,
                            workspace_root: &self.workspace_root,
                            cursor_line: line,
                            cursor_col: col,
                            has_lsp: true,
                            manual,
                            lsp_items: &lsp_items,
                        };
                        let items = crate::cmp::collect_completions(&self.config.cmp, &ctx);
                        if !items.is_empty() {
                            let prefix = crate::cmp::active_completion_prefix(&buf.rope, line, col);
                            let mut next = crate::cmp::CmpState::new(items, prefix, line, col);
                            if let Some(prev) = &self.cmp
                                && prev.anchor_line == line
                                && prev.anchor_col <= col
                            {
                                next.anchor_col = prev.anchor_col;
                            }
                            self.cmp = Some(next);
                        }
                    }
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Empty) => {
                    if self.mode == Mode::Insert
                        && self.active_buffer == bid
                        && self.active().version == ver
                    {
                        self.cmp_lsp_pending = Some((bid, ver, line, col, manual, rx));
                    }
                }
                Err(tokio::sync::oneshot::error::TryRecvError::Closed) => {}
            }
        }
        while let Ok(ready) = self.hover_ready_rx.try_recv() {
            if self.hover_in_flight == Some(ready.seq) {
                self.hover_in_flight = None;
            }
            if let Some((range, text, highlights)) = ready.result {
                let text_for_popup = text.clone();
                let hl_for_popup = highlights.clone();
                self.hover_cache_insert(HoverCacheEntry {
                    buffer_id: ready.buffer_id,
                    buffer_version: ready.buffer_version,
                    line: ready.line,
                    col: ready.col,
                    range,
                    text,
                    highlights,
                });
                let still_valid = ready.seq == self.hover_request_seq
                    && self.active_buffer == ready.buffer_id
                    && self.mode == Mode::Normal
                    && self.buffers.get(&ready.buffer_id).is_some_and(|b| {
                        b.version == ready.buffer_version
                            && b.cursors.primary().head == ready.cursor_head
                    });
                if still_valid {
                    self.open_cursor_popup(
                        CursorPopupKind::LspHover,
                        "LSP Hover".into(),
                        text_for_popup.to_string(),
                        (*hl_for_popup).clone(),
                    );
                }
            }
        }
        while let Ok((id, state)) = self.syntax_ready_rx.try_recv() {
            self.syntax_states.insert(id, state);
            self.highlight_cache.remove(&id);
        }
        while let Ok(ev) = self.lsp_events_rx.try_recv() {
            match ev {
                LspEvent::Diagnostics {
                    path,
                    version,
                    diagnostics,
                } => {
                    for b in self.buffers.values_mut() {
                        if let Some(buf_path) = b.kind.file_path()
                            && paths_match(buf_path, &path)
                        {
                            if let Some(diag_ver) = version
                                && diag_ver < b.version as i64
                            {
                                continue;
                            }
                            b.diagnostics = diagnostics.clone();
                        }
                    }
                }
                LspEvent::ApplyEdit { label, edit } => {
                    let lbl = label.as_deref().unwrap_or("lsp applyEdit");
                    self.apply_workspace_edit(edit, lbl);
                }
                LspEvent::ClientReady { language, client } => {
                    self.lsp_spawning.remove(&language);
                    self.lsp_spawn_errors.remove(&language);
                    // Send didOpen once for any open buffers of this language (with latest text & version).
                    for b in self.buffers.values() {
                        if b.language.as_deref() == Some(language.as_str()) {
                            if let Some(path) = b.kind.file_path() {
                                if self
                                    .lsp_opened_docs
                                    .insert((language.clone(), path.to_path_buf()))
                                {
                                    let _ = client.did_open(
                                        path,
                                        &language,
                                        b.version as i32,
                                        &b.text(),
                                    );
                                }
                            }
                        }
                    }
                    self.lsp_clients.insert(language, client);
                }
                LspEvent::SpawnFailed { language, error } => {
                    self.lsp_spawning.remove(&language);
                    self.lsp_spawn_errors.insert(language, error);
                }
                LspEvent::LogMessage(msg) => {
                    self.status_message = msg;
                }
            }
        }
    }

    /// Applies a `Transaction` to the active buffer and syncs Tree-sitter (zero-copy),
    /// cached Git signs (zero subprocess), and LSP.
    pub(crate) fn apply_tx(&mut self, tx: Transaction, label: &str, assoc: Assoc) {
        self.apply_tx_to_buffer(self.active_buffer, tx, label, assoc);
    }

    fn guard_modifiable(&mut self) -> bool {
        if !self.active().is_modifiable() {
            self.status_message = "Cannot make changes, buffer is not modifiable".into();
            return false;
        }
        true
    }

    /// Applies a `Transaction` to a specific buffer `id` and syncs Tree-sitter, Git signs, and LSP.
    pub(crate) fn apply_tx_to_buffer(
        &mut self,
        id: BufferId,
        tx: Transaction,
        label: &str,
        assoc: Assoc,
    ) {
        let Some(buf) = self.buffers.get_mut(&id) else {
            return;
        };
        if !buf.is_modifiable() {
            self.status_message = "Cannot make changes, buffer is not modifiable".into();
            return;
        }
        let edits = buf.apply_transaction(tx, label, assoc);
        if edits.is_empty() {
            return;
        }
        self.last_edit_at.insert(id, std::time::Instant::now());
        // Incremental Tree-sitter parse only (viewport highlights run lazily in render!)
        if let Some(state) = self.syntax_states.get_mut(&id) {
            let buf = self.buffers.get(&id).unwrap();
            state.apply_edits(&buf.rope, &edits);
        }
        // Update git signs purely in memory (only for buffers <= 2k lines per keystroke; larger buffers refresh on save)
        if self
            .buffers
            .get(&id)
            .is_some_and(|b| b.line_count() <= 2_000)
        {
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

    /// Layout-independent key event entry point (supports Kitty `base_layout_key` + fallback).
    pub async fn handle_key_input(&mut self, input: crate::keyboard::KeyInput) {
        let expects_literal_char = self.pending_prompt.is_none()
            && (self.finder.is_some()
                || matches!(
                    self.mode,
                    Mode::Insert
                        | Mode::Replace
                        | Mode::Command(
                            CmdKind::SearchForward
                                | CmdKind::SearchBackward
                                | CmdKind::HopPattern { .. }
                                | CmdKind::MulticursorMatch { .. }
                        )
                )
                || matches!(
                    self.pending,
                    Pending::FindChar { .. } | Pending::ReplaceChar | Pending::HopChar1 { .. }
                ));
        let has_cmd_modifier = input
            .event
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
        let key = if !expects_literal_char || has_cmd_modifier {
            crate::keyboard::resolve_command_key(input)
        } else {
            input.event
        };
        self.handle_key_resolved(key).await;
    }

    /// Main key event dispatcher (strictly Neovim modal philosophy).
    pub async fn handle_key(&mut self, key: KeyEvent) {
        self.handle_key_input(crate::keyboard::KeyInput::from(key))
            .await;
    }

    async fn handle_key_resolved(&mut self, key: KeyEvent) {
        // 0. Blocking choice prompt (`W12`, write conflict) swallows every key
        if self.handle_prompt_key(key).await {
            return;
        }

        // 0. Active `hop.nvim` jump session intercepts keys first
        if self.hop.is_some() {
            self.handle_hop_key(key);
            return;
        }

        // 1. Oil confirmation modal takes priority
        if let Some((_oil_buf_id, ops)) = self.pending_oil_ops.take() {
            match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') | KeyCode::Enter => {
                    self.overlay = None;
                    match execute_operations(&ops) {
                        Ok(()) => {
                            self.status_message =
                                format!("oil: applied {} filesystem operation(s)", ops.len());
                            self.update_moved_buffers(&ops);
                            self.refresh_all_oil_buffers();
                        }
                        Err(e) => {
                            let msg = format!("oil error: {e}");
                            self.status_message = msg.clone();
                            self.overlay = Some(Overlay::Confirm {
                                title: "Confirm oil.nvim changes (aborted)".into(),
                                lines: vec![
                                    format!("Error: {msg}"),
                                    String::new(),
                                    "Operation aborted. Resolve the issue in the buffer and run :w again.".into(),
                                    "Press any key to dismiss.".into(),
                                ],
                            });
                        }
                    }
                }
                _ => {
                    self.overlay = None;
                    self.status_message = "oil: cancelled".to_string();
                }
            }
            return;
        }

        // 1b. Oil error modal (no pending_oil_ops): dismiss on any key without executing anything
        if matches!(self.overlay, Some(Overlay::Confirm { .. })) {
            self.overlay = None;
            return;
        }

        // 2. Active Telescope/fff finder modal
        if self.finder.is_some() {
            self.handle_finder_key(key).await;
            return;
        }

        // 2b. Active Grapple quick-list menu
        if self.grapple_menu.is_some() {
            self.handle_grapple_key(key).await;
            return;
        }

        // 2c. Active LSP code-action picker menu
        if self.code_action_menu.is_some() {
            self.handle_code_action_menu_key(key).await;
            return;
        }

        // 3. Active Popup overlay (Esc/q/Alt+o dismisses)
        if matches!(self.overlay, Some(Overlay::Popup { .. }))
            && (matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
                || (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('o')))
        {
            self.overlay = None;
            return;
        }

        // 3b. Active "on cursor" popup:
        // - LspRename floating buffer input: `<CR>` in Insert/Normal confirms and applies rename
        if self
            .cursor_popup
            .as_ref()
            .is_some_and(|p| p.kind == CursorPopupKind::LspRename && p.focused)
            && matches!(self.mode, Mode::Insert | Mode::Normal)
            && self.pending == Pending::None
            && self.pending_custom_keys.is_empty()
            && key.code == KeyCode::Enter
        {
            self.lsp_rename_confirm().await;
            return;
        }
        // - Esc/q in Normal mode dismisses (both unfocused and focused)
        if self.cursor_popup.is_some()
            && self.mode == Mode::Normal
            && self.pending == Pending::None
            && self.pending_custom_keys.is_empty()
            && matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
        {
            self.dismiss_cursor_popup();
            return;
        }

        // 4. Inline `nvim-cmp` completion popup in Insert mode
        if self.mode == Mode::Insert && self.cmp.is_some() {
            let is_next = key.code == KeyCode::Down
                || (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('j'))
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('n'));
            let is_prev = key.code == KeyCode::Up
                || (key.modifiers.contains(KeyModifiers::ALT) && key.code == KeyCode::Char('k'))
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('p'));
            let is_tab_confirm = key.code == KeyCode::Tab
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && key.code == KeyCode::Char('y'));
            let is_enter = key.code == KeyCode::Enter;
            let is_abort =
                key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('e');

            if is_next || is_prev {
                let step = self.cmp.as_mut().and_then(|cmp| {
                    let len = cmp.items.len();
                    if len == 0 {
                        return None;
                    }
                    let next_idx = if is_next {
                        (cmp.selected + 1) % len
                    } else if cmp.selected == 0 {
                        len - 1
                    } else {
                        cmp.selected - 1
                    };
                    let replace_len = cmp.active_len;
                    let insert_text = cmp.items[next_idx].insert_text.clone();
                    cmp.selected = next_idx;
                    cmp.inserted = true;
                    cmp.active_len = insert_text.chars().count();
                    Some((replace_len, insert_text))
                });
                if let Some((replace_len, insert_text)) = step {
                    self.replace_cmp_text(replace_len, &insert_text);
                }
                return;
            }
            if is_tab_confirm {
                if let Some(cmp) = self.cmp.take()
                    && let Some(item) = cmp.items.get(cmp.selected)
                {
                    if !cmp.inserted {
                        self.replace_cmp_text(cmp.active_len, &item.insert_text);
                    }
                    self.finish_cmp_confirm(item).await;
                }
                return;
            }
            if is_enter {
                let was_inserted = self.cmp.as_ref().is_some_and(|c| c.inserted);
                if was_inserted {
                    if let Some(cmp) = self.cmp.take()
                        && let Some(item) = cmp.items.get(cmp.selected)
                    {
                        self.finish_cmp_confirm(item).await;
                    }
                    return;
                }
                // Preselected but not yet inserted (`noinsert`): dismiss popup and insert newline normally
                self.cmp = None;
            }
            if is_abort {
                if let Some(cmp) = self.cmp.take()
                    && cmp.inserted
                {
                    self.replace_cmp_text(cmp.active_len, &cmp.prefix);
                }
                return;
            }
            if key.code == KeyCode::Esc {
                self.cmp = None;
            }
        }

        // Record keys for dot-repeat if currently recording an edit
        if self.recording_edit {
            self.current_edit_keys.push(key);
        }

        // Check layered keymap overlays (user buffer-local -> special buffer -> user global)
        // before built-in dispatch. Allow count-prefixed non-digit keys to hit Fugitive overlays
        // (e.g. `2~`, `3)`, `2X`) while digits continue accumulating `self.count`.
        let count_allows_overlay = self.count.is_none()
            || (self.is_fugitive_buffer()
                && !matches!(key.code, KeyCode::Char('0'..='9'))
                && self.pending_custom_keys.is_empty());
        if self.pending == Pending::None
            && count_allows_overlay
            && self.active_register.is_none()
            && self.has_custom_keymaps_for_current_mode()
        {
            if !self.pending_custom_keys.is_empty()
                && key.code == KeyCode::Esc
                && key.modifiers.is_empty()
            {
                self.pending_custom_keys.clear();
                self.update_pending_timestamp();
                return;
            }
            let combo = KeyCombo::from_event(key);
            self.pending_custom_keys.push((combo, key));
            let combos: Vec<KeyCombo> = self.pending_custom_keys.iter().map(|(c, _)| *c).collect();
            match self.lookup_custom_keymap(&combos) {
                LookupResult::Matched(action) => {
                    self.pending_custom_keys.clear();
                    self.execute_key_action(action).await;
                    self.update_pending_timestamp();
                    self.clamp_oil_cursors();
                    self.maybe_auto_dismiss_cursor_popup();
                    return;
                }
                LookupResult::Pending => {
                    self.update_pending_timestamp();
                    return;
                }
                LookupResult::NoMatch => {
                    let buffered: Vec<KeyEvent> = self
                        .pending_custom_keys
                        .drain(..)
                        .map(|(_, ev)| ev)
                        .collect();
                    for ev in buffered {
                        self.dispatch_builtin_key(ev).await;
                        self.clamp_oil_cursors();
                    }
                    self.maybe_auto_dismiss_cursor_popup();
                    return;
                }
            }
        }

        self.dispatch_builtin_key(key).await;
        self.clamp_oil_cursors();
        self.maybe_auto_dismiss_cursor_popup();
    }

    async fn dispatch_builtin_key(&mut self, key: KeyEvent) {
        let prev_mode = self.mode;
        match self.mode {
            Mode::Normal => self.handle_normal_key(key).await,
            Mode::Insert => self.handle_insert_key(key).await,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => {
                self.handle_visual_key(key).await
            }
            Mode::Replace => self.handle_replace_key(key),
            Mode::Command(kind) => self.handle_command_key(key, kind).await,
        }
        if matches!(self.mode, Mode::Insert | Mode::Replace) && !self.active().is_modifiable() {
            self.mode = Mode::Normal;
            self.status_message = "Cannot make changes, buffer is not modifiable".into();
        }
        if self.mode != prev_mode {
            self.on_mode_changed(prev_mode, self.mode);
        }
        self.update_pending_timestamp();
    }

    fn on_mode_changed(&mut self, prev_mode: Mode, new_mode: Mode) {
        use crate::config::AutoSaveMode;
        match self.config.auto_save.mode {
            AutoSaveMode::OnInsertLeave
                if prev_mode == Mode::Insert && new_mode != Mode::Insert =>
            {
                self.auto_save_buffer(self.active_buffer);
            }
            AutoSaveMode::OnModeChange if prev_mode != new_mode => {
                self.auto_save_buffer(self.active_buffer);
            }
            _ => {}
        }
    }

    /// Safely auto-saves a single `BufferKind::File` buffer if dirty, writable, not externally
    /// modified on disk, and no blocking prompt is active. Returns `true` if written.
    pub fn auto_save_buffer(&mut self, id: BufferId) -> bool {
        if self.pending_prompt.is_some() {
            return false;
        }
        let path = match self.buffers.get(&id) {
            Some(b) if b.dirty && !b.readonly => match &b.kind {
                BufferKind::File(p) => p.clone(),
                _ => return false,
            },
            _ => return false,
        };
        if self.changed_on_disk_since_read(id) {
            return false;
        }
        let text = self.buffers[&id].text();
        if std::fs::write(&path, &text).is_err() {
            return false;
        }
        if let Some(buf) = self.buffers.get_mut(&id) {
            buf.mark_saved();
        }
        self.last_edit_at.remove(&id);
        if self.config.undofile
            && let Some(buf) = self.buffers.get(&id)
            && buf.undo_tree.nodes().len() > 1
            && let Some(undo_dir) = self.config.resolved_undo_dir()
        {
            let undo_path = vee_core::undo_file_path_for(&undo_dir, &path);
            let _ = buf.undo_tree.save_compressed(&undo_path, &text);
        }
        if let Ok(meta) = std::fs::metadata(&path)
            && let Ok(mtime) = meta.modified()
        {
            self.buffer_mtimes.insert(id, mtime);
        }
        self.buffer_w12_mtimes.remove(&id);
        self.reload_git_base_and_signs(id);
        if let Some(buf) = self.buffers.get(&id) {
            if let Some(lang) = &buf.language {
                if let Some(client) = self.lsp_clients.get(lang) {
                    let _ = client.did_save(&path, Some(&text));
                    let _ = client.did_change_watched_files(&path, 2);
                }
            }
        }
        if self.config.auto_save.format_on_auto_save && self.mode != Mode::Insert {
            self.dispatch_format_buffer(id, true, Some(path));
        }
        true
    }

    fn auto_save_all_eligible(&mut self) {
        let ids: Vec<BufferId> = self.buffers.keys().copied().collect();
        for id in ids {
            self.auto_save_buffer(id);
        }
    }

    fn poll_autosave(&mut self) {
        if self.config.auto_save.mode != crate::config::AutoSaveMode::AfterDelay {
            return;
        }
        let delay = std::time::Duration::from_millis(self.config.auto_save.delay_ms);
        let now = std::time::Instant::now();
        let ready: Vec<BufferId> = self
            .last_edit_at
            .iter()
            .filter_map(|(&id, &at)| (now.duration_since(at) >= delay).then_some(id))
            .collect();
        for id in ready {
            if !self.auto_save_buffer(id) {
                self.last_edit_at.remove(&id);
            }
        }
    }

    fn update_pending_timestamp(&mut self) {
        let is_pending = self.pending != Pending::None || !self.pending_custom_keys.is_empty();
        if is_pending {
            if self.pending_since.is_none() {
                self.pending_since = Some(std::time::Instant::now());
            }
        } else {
            self.pending_since = None;
        }
    }

    /// Returns the prioritized keymap overlay layers active for the current mode and buffer
    /// (highest priority first: user buffer-local override -> built-in special buffer overlay
    /// -> user global override).
    fn active_keymap_layers(&self, seq: Option<&[KeyCombo]>) -> ([Option<&KeyTrie>; 3], usize) {
        let mut layers: [Option<&KeyTrie>; 3] = [None, None, None];
        let mut len = 0;

        let active = self.active();
        let spec = self.special_buffers.for_kind(&active.kind);
        let bypassed = match (spec, seq) {
            (Some(s), Some(combos)) => s.should_bypass_key(combos, active),
            _ => false,
        };

        match self.mode {
            Mode::Normal => {
                if !bypassed {
                    let user_buf = match active.kind.special_type() {
                        Some(SpecialBufferType::Oil) => Some(&self.keymaps.oil),
                        Some(SpecialBufferType::UndoTree) => Some(&self.keymaps.undotree),
                        Some(SpecialBufferType::Quickfix) => Some(&self.keymaps.quickfix),
                        Some(
                            SpecialBufferType::GitStatus
                            | SpecialBufferType::GitDiff
                            | SpecialBufferType::GitBlame
                            | SpecialBufferType::GitLog
                            | SpecialBufferType::GitObject
                            | SpecialBufferType::GitGrep,
                        ) => Some(&self.keymaps.fugitive),
                        _ => None,
                    };
                    if let Some(t) = user_buf
                        && !t.is_empty()
                    {
                        layers[len] = Some(t);
                        len += 1;
                    }
                    if let Some(s) = spec
                        && !s.normal_keymap().is_empty()
                    {
                        layers[len] = Some(s.normal_keymap());
                        len += 1;
                    }
                }
                if !self.keymaps.normal.is_empty() {
                    layers[len] = Some(&self.keymaps.normal);
                    len += 1;
                }
            }
            Mode::Insert => {
                if !self.keymaps.insert.is_empty() {
                    layers[len] = Some(&self.keymaps.insert);
                    len += 1;
                }
            }
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => {
                if !bypassed
                    && let Some(s) = spec
                    && !s.visual_keymap().is_empty()
                {
                    layers[len] = Some(s.visual_keymap());
                    len += 1;
                }
                if !self.keymaps.visual.is_empty() {
                    layers[len] = Some(&self.keymaps.visual);
                    len += 1;
                }
            }
            _ => {}
        }
        (layers, len)
    }

    pub(crate) fn custom_keymap_children(
        &self,
        prefix: &[KeyCombo],
    ) -> Vec<(KeyCombo, Option<KeyAction>)> {
        let (layers, len) = self.active_keymap_layers(Some(prefix));
        let mut refs: [&KeyTrie; 3] = [&self.keymaps.normal; 3];
        for i in 0..len {
            refs[i] = layers[i].unwrap();
        }
        KeyTrie::children_layered(&refs[..len], prefix)
    }

    fn has_custom_keymaps_for_current_mode(&self) -> bool {
        let (_, len) = self.active_keymap_layers(None);
        len > 0
    }

    fn lookup_custom_keymap(&self, seq: &[KeyCombo]) -> LookupResult {
        let (layers, len) = self.active_keymap_layers(Some(seq));
        if len == 0 {
            return LookupResult::NoMatch;
        }
        let mut refs: [&KeyTrie; 3] = [&self.keymaps.normal; 3];
        for i in 0..len {
            refs[i] = layers[i].unwrap();
        }
        let mut start = 0;
        while start < len {
            let res = KeyTrie::lookup_layered(&refs[start..len], seq);
            if self.is_fugitive_buffer()
                && start == 0
                && std::ptr::eq(refs[0], &self.keymaps.fugitive)
                && let LookupResult::Matched(
                    KeyAction::CmdlinePrefill(ref tpl) | KeyAction::ExCommand(ref tpl),
                ) = res
                && (tpl.contains('<') || tpl.contains('{'))
                && self.expand_fugitive_template(tpl).is_err()
            {
                // Template doesn't apply on this line (e.g. `<commit>` on a file line):
                // fall through to built-in SpecialBuffer overlay & global layers.
                start += 1;
                continue;
            }
            return res;
        }
        LookupResult::NoMatch
    }

    fn execute_key_action<'a>(
        &'a mut self,
        action: KeyAction,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + 'a>> {
        Box::pin(async move {
            let is_visual = matches!(
                self.mode,
                Mode::Visual | Mode::VisualLine | Mode::VisualBlock
            );
            let is_insert = self.mode == Mode::Insert;
            match action {
                KeyAction::NoOp => {}
                KeyAction::ExCommand(cmd) => {
                    if self.is_fugitive_buffer() || cmd.contains('<') || cmd.contains('{') {
                        match self.expand_fugitive_template(&cmd) {
                            Ok(expanded) => self.execute_ex_command(&expanded).await,
                            Err(err) => self.status_message = err,
                        }
                    } else {
                        self.execute_ex_command(&cmd).await;
                    }
                }
                KeyAction::CmdlinePrefill(template) => {
                    match self.expand_fugitive_template(&template) {
                        Ok(expanded) => self.populate_ex_cmdline(&expanded),
                        Err(err) => self.status_message = err,
                    }
                }
                KeyAction::Sequence(actions) => {
                    for act in actions {
                        self.execute_key_action(act).await;
                    }
                }
                KeyAction::Fugitive(act) => self.execute_fugitive_action(act).await,
                KeyAction::NormalMode => {
                    if self.mode == Mode::Insert {
                        self.active_mut().end_undo_group();
                        self.mode = Mode::Normal;
                        self.finish_edit_recording();
                        self.cmp = None;
                        self.overlay = None;
                        self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                    } else {
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                    }
                }
                KeyAction::SaveIfModified => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    }
                }
                KeyAction::Quit => self.execute_ex_command("q").await,
                KeyAction::Undo => {
                    if !self.active_mut().undo() {
                        self.status_message = "Already at oldest change".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyAction::Redo => {
                    if !self.active_mut().redo() {
                        self.status_message = "Already at newest change".into();
                    } else {
                        self.resync_after_undo();
                    }
                }
                KeyAction::MoveLeft => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| motion::move_left(rope, c.head, 1));
                    } else {
                        self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                    }
                }
                KeyAction::MoveRight => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::move_right(rope, c.head, 1, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::move_right(rope, c.head, 1, is_insert)
                        });
                    }
                }
                KeyAction::MoveUp => {
                    let wrap_w = self.active_wrap_width();
                    if is_visual {
                        self.move_visual_heads_keep_sticky(|rope, c| {
                            if let Some(w) = wrap_w {
                                motion::move_up_wrapped(
                                    rope,
                                    c.head,
                                    1,
                                    &mut c.sticky_col,
                                    w,
                                    false,
                                )
                            } else {
                                motion::move_up(rope, c.head, 1, &mut c.sticky_col, false)
                            }
                        });
                    } else {
                        self.move_all_cursors_keep_sticky(|rope, c| {
                            if let Some(w) = wrap_w {
                                motion::move_up_wrapped(
                                    rope,
                                    c.head,
                                    1,
                                    &mut c.sticky_col,
                                    w,
                                    is_insert,
                                )
                            } else {
                                motion::move_up(rope, c.head, 1, &mut c.sticky_col, is_insert)
                            }
                        });
                    }
                }
                KeyAction::MoveDown => {
                    let wrap_w = self.active_wrap_width();
                    if is_visual {
                        self.move_visual_heads_keep_sticky(|rope, c| {
                            if let Some(w) = wrap_w {
                                motion::move_down_wrapped(
                                    rope,
                                    c.head,
                                    1,
                                    &mut c.sticky_col,
                                    w,
                                    false,
                                )
                            } else {
                                motion::move_down(rope, c.head, 1, &mut c.sticky_col, false)
                            }
                        });
                    } else {
                        self.move_all_cursors_keep_sticky(|rope, c| {
                            if let Some(w) = wrap_w {
                                motion::move_down_wrapped(
                                    rope,
                                    c.head,
                                    1,
                                    &mut c.sticky_col,
                                    w,
                                    is_insert,
                                )
                            } else {
                                motion::move_down(rope, c.head, 1, &mut c.sticky_col, is_insert)
                            }
                        });
                    }
                }
                KeyAction::MoveWordForward => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::move_word_forward(rope, c.head, 1, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::move_word_forward(rope, c.head, 1, false)
                        });
                    }
                }
                KeyAction::MoveWordBackward => {
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::move_word_backward(rope, c.head, 1, false)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::move_word_backward(rope, c.head, 1, false)
                        });
                    }
                }
                KeyAction::SpiderW => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_w(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_w(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::SpiderE => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_e(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_e(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::SpiderB => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_b(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_b(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::SpiderGe => {
                    let opts = self.config.spider.to_options();
                    if is_visual {
                        self.move_visual_heads(|rope, c| {
                            motion::spider_move_ge(rope, c.head, 1, opts)
                        });
                    } else {
                        self.move_all_cursors(|rope, c| {
                            motion::spider_move_ge(rope, c.head, 1, opts)
                        });
                    }
                }
                KeyAction::HopWord => self.start_hop_word(is_visual),
                KeyAction::HopChar1 => {
                    self.pending = Pending::HopChar1 {
                        for_visual: is_visual,
                    };
                    self.status_message = "Hop char: ".into();
                }
                KeyAction::HopLine => self.start_hop_lines(is_visual),
                KeyAction::HopPattern => {
                    self.cmd_clear_input();
                    self.mode = Mode::Command(CmdKind::HopPattern {
                        for_visual: is_visual,
                    });
                }
                KeyAction::GotoLineStart => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_start_char(rope, l)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::GotoFirstNonBlank => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_first_non_blank(rope, l)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::GotoLineEnd => {
                    let f = |rope: &ropey::Rope, c: &mut Cursor| {
                        c.sticky_col = None;
                        let l = rope.char_to_line(c.head.min(rope.len_chars()));
                        motion::line_last_char(rope, l, is_insert)
                    };
                    if is_visual {
                        self.move_visual_heads(f);
                    } else {
                        self.move_all_cursors(f);
                    }
                }
                KeyAction::MatchBracket => {
                    self.move_cursors_to_matching_bracket(is_visual);
                }
                KeyAction::HalfPageUp => self.half_page_scroll(false, is_visual),
                KeyAction::HalfPageDown => self.half_page_scroll(true, is_visual),
                KeyAction::CenterCursor => self.scroll_cursor_viewport(0),
                KeyAction::JumpBack => self.jump_back(),
                KeyAction::JumpForward => self.jump_forward(),
                KeyAction::BufferPrev => self.buffer_prev(),
                KeyAction::BufferNext => self.buffer_next(),
                KeyAction::OpenFileUnderCursor => self.open_file_under_cursor().await,
                KeyAction::DeleteWordBackward => self.delete_word_backward_insert(),
                KeyAction::DeleteWordForward => self.delete_word_forward_insert(),
                KeyAction::VisualPasteNoYank => self.visual_paste_no_yank(),
                KeyAction::OpenOil => self.open_oil_parent_of_active(),
                KeyAction::OilSelect => {
                    self.oil_select_at_cursor(None).await;
                }
                KeyAction::OilSelectVsplit => {
                    self.oil_select_at_cursor(Some(SplitDirection::Vertical))
                        .await;
                }
                KeyAction::OilSelectSplit => {
                    self.oil_select_at_cursor(Some(SplitDirection::Horizontal))
                        .await;
                }
                KeyAction::OilParent => self.open_oil_parent_of_active(),
                KeyAction::OilOpenCwd => {
                    let show = self
                        .oil_views
                        .get(&self.active_buffer)
                        .map(|v| v.show_hidden)
                        .unwrap_or(true);
                    let root = self.workspace_root.clone();
                    let _ = self.open_oil(&root, show);
                }
                KeyAction::OilCd => {
                    if let BufferKind::Oil(dir) = self.active().kind.clone() {
                        self.set_workspace_root(dir);
                    }
                }
                KeyAction::OilUnpack => self.oil_unpack_at_cursor(),
                KeyAction::OilArchive => self.oil_archive_at_cursor(None),
                KeyAction::OilRefresh => {
                    if matches!(self.active().kind, BufferKind::Oil(_)) {
                        self.refresh_oil_buffer(self.active_buffer);
                        self.clamp_oil_cursors();
                        self.status_message = "oil: refreshed".into();
                    }
                }
                KeyAction::OilClose => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                KeyAction::OilToggleHidden => {
                    if let BufferKind::Oil(dir) = self.active().kind.clone() {
                        let show = !self
                            .oil_views
                            .get(&self.active_buffer)
                            .map(|v| v.show_hidden)
                            .unwrap_or(true);
                        let _ = self.open_oil(&dir, show);
                    }
                }
                KeyAction::OilHelp => self.show_oil_help(),
                KeyAction::FindFiles => self.open_finder(PickerKind::FindFiles),
                KeyAction::LiveGrep => self.open_finder(PickerKind::LiveGrep),
                KeyAction::LiveGrepSelection => {
                    let sel = self.visual_primary_selection_text();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.open_finder_with_query(PickerKind::LiveGrep, &sel);
                }
                KeyAction::FindBuffers => self.open_finder(PickerKind::Buffers),
                KeyAction::FindDiagnostics => self.open_finder(PickerKind::Diagnostics),
                KeyAction::FindErrors => self.open_finder(PickerKind::Errors),
                KeyAction::FindDocumentSymbols => self.lsp_document_symbols().await,
                KeyAction::FindGitCommits => self.open_finder(PickerKind::GitCommits),
                KeyAction::FindCurrentBuffer => self.open_finder(PickerKind::CurrentBuffer),
                KeyAction::ToggleGitStatus => self.toggle_git_status(),
                KeyAction::ToggleGitDiff => {
                    if matches!(self.active().kind, BufferKind::GitDiff { .. }) {
                        if let Some(prev) = self.previous_buffer {
                            self.switch_buffer(prev);
                        }
                    } else {
                        self.execute_ex_command("Git diff").await;
                    }
                }
                KeyAction::GitPreviewHunk => self.git_preview_current_hunk(),
                KeyAction::GitStageHunk => self.git_stage_current_hunk(),
                KeyAction::GitResetHunk => self.git_reset_current_hunk(),
                KeyAction::GitBlameLine => self.git_blame_current_line(),
                KeyAction::GitBlameFile => self.execute_ex_command("Git blame").await,
                KeyAction::NextGitHunk => self.jump_git_hunk(true),
                KeyAction::PrevGitHunk => self.jump_git_hunk(false),
                KeyAction::InsertBlankLineBelow => self.insert_blank_lines(true),
                KeyAction::InsertBlankLineAbove => self.insert_blank_lines(false),
                KeyAction::LspGotoDefinition => self.lsp_goto_definition().await,
                KeyAction::LspReferences => self.lsp_references().await,
                KeyAction::LspHover => self.lsp_hover().await,
                KeyAction::LspRename => self.lsp_rename_start().await,
                KeyAction::LspCodeAction => self.lsp_code_actions(None, is_visual).await,
                KeyAction::LspRefactorExtract => {
                    self.lsp_code_actions(Some(&["refactor.extract"]), is_visual)
                        .await
                }
                KeyAction::LspRefactorInline => {
                    self.lsp_code_actions(Some(&["refactor.inline"]), is_visual)
                        .await
                }
                KeyAction::DiagnosticFloat => self.show_diagnostic_float(),
                KeyAction::FormatBuffer => {
                    self.format_active_buffer(false).await;
                }
                KeyAction::GrappleToggle => self.grapple_toggle(),
                KeyAction::GrappleToggleTags => self.grapple_toggle_menu(),
                KeyAction::GrappleCycleNext => self.grapple_cycle(true).await,
                KeyAction::GrappleCyclePrev => self.grapple_cycle(false).await,
                KeyAction::GrappleReset => self.grapple_reset(),
                KeyAction::ReplaceWord => {
                    let word = {
                        let buf = self.active();
                        motion::word_range_at(&buf.rope, buf.cursors.primary().head, false)
                            .map(|(s, e)| buf.rope.slice(s..e).to_string())
                            .unwrap_or_default()
                    };
                    self.cmd_set_input(format!("%s/{word}/"));
                    self.mode = Mode::Command(CmdKind::Ex);
                    self.update_substitute_preview();
                }
                KeyAction::ReplaceSelection => {
                    let sel = self.visual_primary_selection_text();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.cmd_set_input(format!("%s/{sel}/"));
                    self.mode = Mode::Command(CmdKind::Ex);
                    self.update_substitute_preview();
                }
                KeyAction::NextDiagnostic => self.jump_diagnostic(true, None),
                KeyAction::PrevDiagnostic => self.jump_diagnostic(false, None),
                KeyAction::NextError => self.jump_diagnostic(true, Some(DiagnosticSeverity::Error)),
                KeyAction::PrevError => {
                    self.jump_diagnostic(false, Some(DiagnosticSeverity::Error))
                }
                KeyAction::NextWarning => {
                    self.jump_diagnostic(true, Some(DiagnosticSeverity::Warning))
                }
                KeyAction::PrevWarning => {
                    self.jump_diagnostic(false, Some(DiagnosticSeverity::Warning))
                }
                KeyAction::MulticursorAddNext => self.multicursor_add_occurrence(true),
                KeyAction::MulticursorAddPrev => self.multicursor_add_occurrence(false),
                KeyAction::MulticursorSkipNext => self.multicursor_skip_occurrence(true),
                KeyAction::MulticursorSkipPrev => self.multicursor_skip_occurrence(false),
                KeyAction::MulticursorAddAll => self.multicursor_add_all_occurrences(),
                KeyAction::MulticursorAddVisual => self.multicursor_add_for_visual_selection(),
                KeyAction::MulticursorMatch => self.start_multicursor_match(),
                KeyAction::MulticursorRestore => self.multicursor_restore(),
                KeyAction::MulticursorAlign => self.multicursor_align(),
                KeyAction::MulticursorToggle => {
                    if self.active().cursors.is_multi() {
                        self.active_mut().cursors.collapse_to_primary();
                    } else {
                        self.multicursor_add_occurrence(true);
                    }
                }
                KeyAction::MulticursorAddAbove => self.multicursor_add_vertical(-1),
                KeyAction::MulticursorAddBelow => self.multicursor_add_vertical(1),
                KeyAction::MulticursorPrevPrimary => {
                    self.active_mut().cursors.select_prev_primary()
                }
                KeyAction::MulticursorNextPrimary => {
                    self.active_mut().cursors.select_next_primary()
                }
                KeyAction::MulticursorDeletePrimary => self.active_mut().cursors.remove_primary(),
                KeyAction::OpenUndotree => self.toggle_undotree(),
                KeyAction::UndoTreeJump => self.undotree_jump_at_cursor(),
                KeyAction::UndoTreeClose => self.undotree_close_active(),
                KeyAction::QuickfixToggle => self.toggle_quickfix(),
                KeyAction::QuickfixOpen => {
                    self.open_quickfix();
                }
                KeyAction::QuickfixClose => self.close_quickfix(),
                KeyAction::QuickfixNext => self.quickfix_step(true).await,
                KeyAction::QuickfixPrev => self.quickfix_step(false).await,
                KeyAction::QuickfixSelect => self.quickfix_jump_at_cursor().await,
                KeyAction::QuickfixExport => self.export_quickfix(None),
                KeyAction::QuickfixImport => self.import_quickfix(None),
                KeyAction::FinderSendToQuickfix => self.finder_send_to_quickfix(),
                KeyAction::ToggleZenMode => self.toggle_zen_mode(),
                KeyAction::CloseAllBuffers => self.close_all_buffers(),
                KeyAction::YankRelativePath => self.yank_relative_path(),
                KeyAction::WindowFocusLeft => {
                    self.window_focus(FocusDir::Left);
                }
                KeyAction::WindowFocusDown => {
                    self.window_focus(FocusDir::Down);
                }
                KeyAction::WindowFocusUp => {
                    self.window_focus(FocusDir::Up);
                }
                KeyAction::WindowFocusRight => {
                    self.window_focus(FocusDir::Right);
                }
                KeyAction::WindowSplitHorizontal => {
                    self.window_split(SplitDirection::Horizontal, SplitPlacement::After, None);
                }
                KeyAction::WindowSplitVertical => {
                    self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                }
                KeyAction::WindowClose => {
                    self.window_close();
                }
                KeyAction::WindowOnly => self.window_only(),
                KeyAction::WindowNext => self.window_focus_next(),
                KeyAction::WindowPrev => self.window_focus_prev(),
                KeyAction::WindowEqualize => self.window_equalize(),
                KeyAction::WindowSwap => self.window_swap(),
                KeyAction::SurroundNormal => {
                    self.pending = Pending::SurroundAddMotion { linewise: false };
                }
                KeyAction::SurroundNormalCur => {
                    let ranges = self.surround_current_line_ranges();
                    self.pending = Pending::SurroundAddChar {
                        ranges,
                        linewise: false,
                    };
                }
                KeyAction::SurroundNormalLine => {
                    self.pending = Pending::SurroundAddMotion { linewise: true };
                }
                KeyAction::SurroundNormalCurLine => {
                    let ranges = self.surround_current_line_ranges();
                    self.pending = Pending::SurroundAddChar {
                        ranges,
                        linewise: true,
                    };
                }
                KeyAction::SurroundDelete => {
                    self.pending = Pending::SurroundDelete;
                }
                KeyAction::SurroundChange => {
                    self.pending = Pending::SurroundChangeTarget { linewise: false };
                }
                KeyAction::SurroundChangeLine => {
                    self.pending = Pending::SurroundChangeTarget { linewise: true };
                }
                KeyAction::SurroundVisual => {
                    self.pending = Pending::SurroundVisual { linewise: false };
                }
                KeyAction::SurroundVisualLine => {
                    self.pending = Pending::SurroundVisual { linewise: true };
                }
                KeyAction::SurroundInsert => {
                    self.pending = Pending::SurroundInsert { linewise: false };
                }
                KeyAction::SurroundInsertLine => {
                    self.pending = Pending::SurroundInsert { linewise: true };
                }
            }
        })
    }

    async fn handle_finder_key(&mut self, key: KeyEvent) {
        let combo = KeyCombo::from_event(key);
        if let LookupResult::Matched(action) = self.keymaps.finder.lookup(&[combo]) {
            self.execute_key_action(action).await;
            return;
        }
        match (key.modifiers, key.code) {
            (_, KeyCode::Esc)
            | (KeyModifiers::CONTROL, KeyCode::Char('c'))
            | (KeyModifiers::ALT, KeyCode::Char('o')) => {
                self.finder = None;
                self.overlay = None;
            }
            // `<S-Tab>` (and `<A-r>`) cycles grep mode: plain -> regex -> fuzzy (fff.nvim `cycle_grep_modes`)
            (_, KeyCode::BackTab) | (KeyModifiers::ALT, KeyCode::Char('r')) => {
                if let Some(s) = &mut self.finder
                    && s.kind == PickerKind::LiveGrep
                {
                    s.grep_mode = s.grep_mode.cycle();
                    self.update_finder_results();
                }
            }
            (KeyModifiers::CONTROL, KeyCode::Char('n'))
            | (KeyModifiers::CONTROL, KeyCode::Char('j'))
            | (_, KeyCode::Down) => {
                let bottom_to_top = vee_ui::ResultsOrder::parse(&self.config.finder.results_order)
                    == vee_ui::ResultsOrder::BottomToTop;
                if let Some(s) = &mut self.finder {
                    if !s.filtered.is_empty() {
                        if bottom_to_top {
                            s.selected = if s.selected == 0 {
                                s.filtered.len() - 1
                            } else {
                                s.selected - 1
                            };
                        } else {
                            s.selected = (s.selected + 1) % s.filtered.len();
                        }
                    }
                }
                self.update_finder_selection();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('p'))
            | (KeyModifiers::CONTROL, KeyCode::Char('k'))
            | (_, KeyCode::Up) => {
                let bottom_to_top = vee_ui::ResultsOrder::parse(&self.config.finder.results_order)
                    == vee_ui::ResultsOrder::BottomToTop;
                if let Some(s) = &mut self.finder {
                    if !s.filtered.is_empty() {
                        if bottom_to_top {
                            s.selected = (s.selected + 1) % s.filtered.len();
                        } else {
                            s.selected = if s.selected == 0 {
                                s.filtered.len() - 1
                            } else {
                                s.selected - 1
                            };
                        }
                    }
                }
                self.update_finder_selection();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('d')) => {
                if let Some(s) = &self.finder
                    && s.kind == PickerKind::TreeSitter
                    && let Some(item) = s.filtered.get(s.selected).cloned()
                    && let Some(lang) = item.relative_path
                {
                    self.uninstall_treesitter_language(&lang);
                    if let Some(specs) = self.ts_catalog.clone() {
                        let refreshed = self.build_treesitter_picker_items(&specs);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = refreshed;
                        }
                        self.update_finder_results();
                    }
                }
            }
            (_, KeyCode::Enter) => {
                let picker_kind = self.finder.as_ref().map(|s| s.kind);
                let pending_location = self.finder.as_ref().and_then(|s| s.pending_location);
                let chosen = self
                    .finder
                    .as_ref()
                    .and_then(|s| s.filtered.get(s.selected).cloned());
                self.finder = None;
                self.overlay = None;
                if let Some(item) = chosen {
                    if picker_kind == Some(PickerKind::TreeSitter) {
                        if let Some(lang) = item.relative_path {
                            self.install_treesitter_language(&lang);
                        }
                    } else {
                        if let Some(buf_id) = item.buffer_id {
                            self.switch_buffer(buf_id);
                        } else if let Some(path) = item.path {
                            let _ = self.open_path(&path).await;
                        }
                        if let Some(line) = item.line {
                            self.jump_to_line_col(line, item.col);
                        } else if let Some((line, col)) = pending_location {
                            self.jump_to_line_col(line, col);
                        }
                    }
                }
            }
            (KeyModifiers::CONTROL, KeyCode::Backspace)
            | (KeyModifiers::ALT, KeyCode::Backspace)
            | (KeyModifiers::CONTROL, KeyCode::Char('h'))
            | (KeyModifiers::CONTROL, KeyCode::Char('w')) => {
                if let Some(s) = &self.finder {
                    let pid = s.prompt_buf;
                    if let Some(b) = self.buffers.get_mut(&pid) {
                        let mut t = b.text();
                        delete_last_word_in_string(&mut t);
                        b.set_virtual_content(&t);
                    }
                }
                self.update_finder_results();
            }
            (KeyModifiers::CONTROL, KeyCode::Char('u')) => {
                if let Some(s) = &self.finder {
                    let pid = s.prompt_buf;
                    if let Some(b) = self.buffers.get_mut(&pid) {
                        b.set_virtual_content("");
                    }
                }
                self.update_finder_results();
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
            (m, KeyCode::Char(c)) if !m.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => {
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
        // Unified buffer history (`Alt+o` / `Alt+i`) works identically across ALL buffer types
        // ("Everything is a buffer": files, oil, git status/diff/blame/log/grep/object, undotree).
        if matches!(self.pending, Pending::None) && key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('o') => {
                    self.buffer_prev();
                    return;
                }
                KeyCode::Char('i') => {
                    self.buffer_next();
                    return;
                }
                _ => {}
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
            Pending::Z => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('z') => self.scroll_cursor_viewport(0),
                    KeyCode::Char('t') => self.scroll_cursor_viewport(-1),
                    KeyCode::Char('b') => self.scroll_cursor_viewport(1),
                    _ => {}
                }
                return;
            }
            Pending::Q => {
                self.pending = Pending::None;
                if key.code == KeyCode::Char(':') {
                    self.open_command_window(None);
                }
                return;
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.last_find_char = Some((ch, forward, till));
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, forward, till, count, false,
                        )
                        .unwrap_or(c.head)
                    });
                }
                return;
            }
            Pending::HopPrefix => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('d') => self.start_hop_word(false),
                    KeyCode::Char('f') => {
                        self.pending = Pending::HopChar1 { for_visual: false };
                        self.status_message = "Hop char: ".into();
                    }
                    KeyCode::Char('l') => self.start_hop_lines(false),
                    KeyCode::Char('/') => {
                        self.cmd_clear_input();
                        self.mode = Mode::Command(CmdKind::HopPattern { for_visual: false });
                    }
                    _ => {}
                }
                return;
            }
            Pending::HopChar1 { for_visual } => {
                self.pending = Pending::None;
                self.status_message.clear();
                if let KeyCode::Char(ch) = key.code {
                    self.start_hop_char1(ch, for_visual);
                }
                return;
            }
            Pending::ReplaceChar => {
                self.pending = Pending::None;
                let count = self.take_count();
                if let KeyCode::Char(ch) = key.code {
                    let mut end_positions = Vec::new();
                    let changes: Vec<Change> = self
                        .active()
                        .cursors
                        .cursors()
                        .iter()
                        .filter_map(|c| {
                            let rope = &self.active().rope;
                            let len = rope.len_chars();
                            if c.head < len && rope.char(c.head) != '\n' {
                                let line = rope.char_to_line(c.head);
                                let eol = motion::line_last_char(rope, line, true);
                                if c.head + count <= eol {
                                    let repl: String = std::iter::repeat_n(ch, count).collect();
                                    end_positions.push(c.head + count - 1);
                                    Some(Change::new(c.head, c.head + count, repl))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        })
                        .collect();
                    if !changes.is_empty() {
                        self.apply_tx(
                            Transaction::from_changes(changes),
                            "replace char",
                            Assoc::Before,
                        );
                        if count > 1 && end_positions.len() == self.active().cursors.cursors().len()
                        {
                            for (c, pos) in self
                                .active_mut()
                                .cursors
                                .cursors_mut()
                                .iter_mut()
                                .zip(end_positions)
                            {
                                c.head = pos;
                                c.anchor = pos;
                                c.sticky_col = None;
                            }
                        }
                    }
                }
                return;
            }
            Pending::G => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('g') => {
                        self.record_current_point_jump();
                        let line = self.count.take().unwrap_or(1).saturating_sub(1);
                        let max_line = self.active().line_count().saturating_sub(1);
                        let target_line = line.min(max_line);
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        self.move_all_cursors_keep_sticky(|rope, c| {
                            if is_oil {
                                Self::oil_move_to_line(
                                    rope,
                                    c.head,
                                    target_line,
                                    &mut c.sticky_col,
                                    false,
                                )
                            } else {
                                let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                                let cur_col = c.head - rope.line_to_char(cur_line);
                                let col = *c.sticky_col.get_or_insert(cur_col);
                                let start = rope.line_to_char(target_line);
                                let end = motion::line_last_char(rope, target_line, false);
                                (start + col).min(end)
                            }
                        });
                    }
                    KeyCode::Char('e') => {
                        let count = self.take_count();
                        let spider = self.config.spider.enabled;
                        let opts = self.config.spider.to_options();
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                            if spider {
                                motion::spider_move_ge(rope, start, count, opts)
                            } else {
                                motion::move_word_end_backward(rope, start, count, false)
                            }
                        });
                    }
                    KeyCode::Char('E') => {
                        let count = self.take_count();
                        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                            motion::move_word_end_backward(rope, start, count, true)
                        });
                    }
                    KeyCode::Char('_') => {
                        let count = self.take_count();
                        self.move_all_cursors(|rope, c| {
                            c.sticky_col = None;
                            let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                            let target =
                                (cur_line + count - 1).min(rope.len_lines().saturating_sub(1));
                            motion::line_last_non_blank(rope, target)
                        });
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
                    KeyCode::Char('J') => {
                        let count = self.take_count();
                        self.record_join_dot_repeat(count, false);
                        self.join_lines(count, false);
                    }
                    // Neovim `gm` -> `%` (matching bracket)
                    KeyCode::Char('m') => {
                        self.move_cursors_to_matching_bracket(false);
                    }
                    // User Neovim window navigation: `gh`/`gj`/`gk`/`gl` -> `<C-w>h/j/k/l`
                    KeyCode::Char('h') => {
                        self.window_focus(FocusDir::Left);
                    }
                    KeyCode::Char('j') => {
                        self.window_focus(FocusDir::Down);
                    }
                    KeyCode::Char('k') => {
                        self.window_focus(FocusDir::Up);
                    }
                    KeyCode::Char('l') => {
                        self.window_focus(FocusDir::Right);
                    }
                    // Neovim `gd` -> Definition, `gR` -> References, `gf` -> open file under cursor
                    KeyCode::Char('d') => self.lsp_goto_definition().await,
                    KeyCode::Char('R') | KeyCode::Char('r') => self.lsp_references().await,
                    KeyCode::Char('f') => self.open_file_under_cursor().await,
                    // Multicursor / Vim sequential increment/decrement (`g<C-a>` / `g<C-x>`)
                    KeyCode::Char('a' | 'A') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.increment_numbers(1, true);
                    }
                    KeyCode::Char('x' | 'X') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.increment_numbers(-1, true);
                    }
                    // Neovim multicursor `gA` -> match all occurrences of word under cursor
                    KeyCode::Char('A') => self.multicursor_add_all_occurrences(),
                    // Neovim multicursor `gV` -> restore previously cleared cursors
                    KeyCode::Char('V') => self.multicursor_restore(),
                    KeyCode::Char('q') => {
                        self.format_active_buffer(false).await;
                    }
                    KeyCode::Char('c') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Comment,
                            op_count,
                        };
                    }
                    KeyCode::Char('u') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Case(motion::CaseOp::Lower),
                            op_count,
                        };
                    }
                    KeyCode::Char('U') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Case(motion::CaseOp::Upper),
                            op_count,
                        };
                    }
                    KeyCode::Char('~') => {
                        let op_count = self.count.take();
                        self.pending = Pending::Operator {
                            op: Operator::Case(motion::CaseOp::Toggle),
                            op_count,
                        };
                    }
                    _ => {}
                }
                return;
            }
            Pending::Operator { op, op_count } => {
                self.handle_operator_motion(op, op_count, key);
                return;
            }
            Pending::OperatorG(op) => {
                self.pending = Pending::None;
                self.handle_operator_g_motion(op, key);
                return;
            }
            Pending::OperatorFindChar { op, forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    self.last_find_char = Some((ch, forward, till));
                    self.apply_operator_find_char(op, ch, forward, till, count);
                }
                return;
            }
            Pending::OperatorTextObj(op, inner) => {
                self.pending = Pending::None;
                let _ = self.take_count();
                if let KeyCode::Char(obj) = key.code {
                    self.apply_operator_text_object(op, inner, obj);
                }
                return;
            }
            Pending::SurroundAddMotion { linewise } => {
                self.handle_surround_add_motion(key, linewise);
                return;
            }
            Pending::SurroundAddTextObj { inner, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    let ranges = self.compute_text_object_ranges(inner, obj);
                    if !ranges.is_empty() {
                        self.pending = Pending::SurroundAddChar { ranges, linewise };
                    }
                }
                return;
            }
            Pending::SurroundAddChar { ranges, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_add(ranges, ch, linewise);
                }
                return;
            }
            Pending::SurroundDelete => {
                self.pending = Pending::None;
                if let KeyCode::Char(target) = key.code {
                    self.apply_surround_delete(target);
                }
                return;
            }
            Pending::SurroundChangeTarget { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(target) = key.code {
                    let spans = self.find_surround_spans(target);
                    if !spans.is_empty() {
                        self.pending = Pending::SurroundChangeRepl { spans, linewise };
                    }
                }
                return;
            }
            Pending::SurroundChangeRepl { spans, linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(repl) = key.code {
                    self.apply_surround_change(spans, repl, linewise);
                }
                return;
            }
            Pending::SurroundVisual { .. }
            | Pending::InsertCtrlG
            | Pending::SurroundInsert { .. } => {
                self.pending = Pending::None;
                return;
            }
            Pending::VisualTextObj(_) => {
                self.pending = Pending::None;
                return;
            }
            Pending::CtrlW => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => {
                        self.window_split(SplitDirection::Horizontal, SplitPlacement::After, None);
                    }
                    KeyCode::Char('v') => {
                        self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                    }
                    KeyCode::Char('h') | KeyCode::Left => {
                        self.window_focus(FocusDir::Left);
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        self.window_focus(FocusDir::Down);
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        self.window_focus(FocusDir::Up);
                    }
                    KeyCode::Char('l') | KeyCode::Right => {
                        self.window_focus(FocusDir::Right);
                    }
                    KeyCode::Char('w') => self.window_focus_next(),
                    KeyCode::Char('W') => self.window_focus_prev(),
                    KeyCode::Char('c') => {
                        self.window_close();
                    }
                    KeyCode::Char('q') => {
                        self.execute_ex_command("q").await;
                    }
                    KeyCode::Char('o') => self.window_only(),
                    KeyCode::Char('=') => self.window_equalize(),
                    KeyCode::Char('+') => self.window_resize(SplitDirection::Horizontal, 0.05),
                    KeyCode::Char('-') => self.window_resize(SplitDirection::Horizontal, -0.05),
                    KeyCode::Char('>') => self.window_resize(SplitDirection::Vertical, 0.05),
                    KeyCode::Char('<') => self.window_resize(SplitDirection::Vertical, -0.05),
                    KeyCode::Char('x') | KeyCode::Char('r') => self.window_swap(),
                    _ => {}
                }
                return;
            }
            Pending::Leader => {
                self.pending = Pending::None;
                match key.code {
                    // Oil: `<leader>o` opens parent directory of current file (or workspace root)
                    KeyCode::Char('o') => self.open_oil_parent_of_active(),
                    // Undotree: `<leader>u` (vertical split on the left)
                    KeyCode::Char('u') => self.toggle_undotree(),
                    // Zen mode: `<leader>z`
                    KeyCode::Char('z') => self.toggle_zen_mode(),
                    // Detailed diagnostic popup: `<leader>e`
                    KeyCode::Char('e') => self.show_diagnostic_float(),
                    // Search prefix: `<leader>s...` (fff + telescope)
                    KeyCode::Char('s') => self.pending = Pending::LeaderSearch,
                    // Git prefix: `<leader>g...` (fugitive + diffview + gitsigns)
                    KeyCode::Char('g') => self.pending = Pending::LeaderGit,
                    // Refactor / format / replace prefix: `<leader>r...`
                    KeyCode::Char('r') => self.pending = Pending::LeaderRefactor,
                    // File / buffer prefix: `<leader>f...`
                    KeyCode::Char('f') => self.pending = Pending::LeaderFile,
                    // Grapple prefix: `<leader>h...` (`<leader>ha` toggle tag)
                    KeyCode::Char('h') => self.pending = Pending::LeaderGrapple,
                    // Oil archive prefix: `<leader>7u` unpack, `<leader>7a` archive (oil.lua)
                    KeyCode::Char('7') if matches!(self.active().kind, BufferKind::Oil(_)) => {
                        self.pending = Pending::LeaderArchive;
                    }
                    // Grapple tags menu: `<leader><leader>`
                    KeyCode::Char(c) if c == self.config.leader => self.grapple_toggle_menu(),
                    // Multicursor delete primary cursor: `<leader>x`
                    KeyCode::Char('x') if self.active().cursors.is_multi() => {
                        self.active_mut().cursors.remove_primary();
                        self.status_message =
                            format!("{} cursors active", self.active().cursors.len());
                    }
                    // Multicursor align cursors: `<leader>a`
                    KeyCode::Char('a') if self.active().cursors.is_multi() => {
                        self.multicursor_align();
                    }
                    // Focus current buffer: `<leader><CR>` (`:only`)
                    KeyCode::Enter => self.window_only(),
                    _ => {}
                }
                return;
            }
            Pending::LeaderSearch => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('f') | KeyCode::Char('o') => {
                        self.open_finder(PickerKind::FindFiles)
                    }
                    KeyCode::Char('g') | KeyCode::Char('G') => {
                        self.open_finder(PickerKind::LiveGrep)
                    }
                    KeyCode::Char('b') => self.open_finder(PickerKind::Buffers),
                    KeyCode::Char('d') => self.open_finder(PickerKind::Diagnostics),
                    KeyCode::Char('e') => self.open_finder(PickerKind::Errors),
                    KeyCode::Char('s') => self.lsp_document_symbols().await,
                    KeyCode::Char('c') => self.open_finder(PickerKind::GitCommits),
                    KeyCode::Char('/') => self.open_finder(PickerKind::CurrentBuffer),
                    _ => {}
                }
                return;
            }
            Pending::LeaderGit => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('g') => self.toggle_git_status(),
                    KeyCode::Char('d') => {
                        if matches!(self.active().kind, BufferKind::GitDiff { .. }) {
                            if let Some(prev) = self.previous_buffer {
                                self.switch_buffer(prev);
                            }
                        } else {
                            self.execute_ex_command("Git diff").await;
                        }
                    }
                    KeyCode::Char('p') => self.git_preview_current_hunk(),
                    KeyCode::Char('s') => self.git_stage_current_hunk(),
                    KeyCode::Char('r') => self.git_reset_current_hunk(),
                    KeyCode::Char('b') => self.git_blame_current_line(),
                    KeyCode::Char('B') => self.execute_ex_command("Git blame").await,
                    _ => {}
                }
                return;
            }
            Pending::LeaderRefactor => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('f') => {
                        self.format_active_buffer(false).await;
                    }
                    KeyCode::Char('r') => {
                        let word = {
                            let buf = self.active();
                            motion::word_range_at(&buf.rope, buf.cursors.primary().head, false)
                                .map(|(s, e)| buf.rope.slice(s..e).to_string())
                                .unwrap_or_default()
                        };
                        self.cmd_set_input(format!("%s/{word}/"));
                        self.mode = Mode::Command(CmdKind::Ex);
                        self.update_substitute_preview();
                    }
                    KeyCode::Char('n') => {
                        self.lsp_rename_start().await;
                    }
                    KeyCode::Char('e') => {
                        self.lsp_code_actions(Some(&["refactor.extract"]), false)
                            .await;
                    }
                    KeyCode::Char('i') => {
                        self.lsp_code_actions(Some(&["refactor.inline"]), false)
                            .await;
                    }
                    _ => {}
                }
                return;
            }
            Pending::LeaderFile => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('x') => self.close_all_buffers(),
                    KeyCode::Char('y') => self.yank_relative_path(),
                    _ => {}
                }
                return;
            }
            Pending::LeaderArchive => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('u') => self.oil_unpack_at_cursor(),
                    KeyCode::Char('a') => self.oil_archive_at_cursor(None),
                    _ => {}
                }
                return;
            }
            Pending::LeaderGrapple => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('a') => self.grapple_toggle(),
                    KeyCode::Char('x') => self.grapple_reset(),
                    _ => {}
                }
                return;
            }
            Pending::BracketNext => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('c') => self.jump_git_hunk(true),
                    KeyCode::Char('d') => self.jump_diagnostic(true, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Warning))
                    }
                    KeyCode::Char('h') => self.grapple_cycle(true).await,
                    KeyCode::Char('s') => self.multicursor_add_occurrence(true),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(true),
                    KeyCode::Char(' ') => self.insert_blank_lines(true),
                    _ => {}
                }
                return;
            }
            Pending::BracketPrev => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('c') => self.jump_git_hunk(false),
                    KeyCode::Char('d') => self.jump_diagnostic(false, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Warning))
                    }
                    KeyCode::Char('h') => self.grapple_cycle(false).await,
                    KeyCode::Char('s') => self.multicursor_add_occurrence(false),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(false),
                    KeyCode::Char(' ') => self.insert_blank_lines(false),
                    _ => {}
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

        // Unmapped keys from Neovim config (`<F1>` -> NOP)
        if key.code == KeyCode::F(1) {
            return;
        }

        // Control-key shortcuts (follows ~/.configs/configs/nvim/lua/configs/keymaps.lua 1:1)
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            // `<C-S-w>` -> `:q`
            if key.modifiers.contains(KeyModifiers::SHIFT)
                && matches!(key.code, KeyCode::Char('w') | KeyCode::Char('W'))
            {
                self.execute_ex_command("q").await;
                return;
            }
            match key.code {
                // Explicitly unmapped in Neovim config (replaced by <A-u>, <A-d>)
                KeyCode::Char('u') | KeyCode::Char('d') => {}
                KeyCode::Char('o') => self.jump_back(),
                KeyCode::Char('i') => self.jump_forward(),
                KeyCode::Char('W') => self.execute_ex_command("q").await,
                KeyCode::Char('w') => self.pending = Pending::CtrlW,
                KeyCode::Char('r') => {
                    let count = self.take_count();
                    let mut did_redo = false;
                    for _ in 0..count {
                        if !self.active_mut().redo() {
                            if !did_redo {
                                self.status_message = "Already at newest change".into();
                            }
                            break;
                        }
                        did_redo = true;
                    }
                    if did_redo {
                        self.resync_after_undo();
                    }
                }
                KeyCode::Char('a') => self.increment_numbers(1, false),
                KeyCode::Char('x') => self.increment_numbers(-1, false),
                KeyCode::Char('n') => self.multicursor_add_next_occurrence(),
                KeyCode::Down => self.multicursor_add_vertical(1),
                KeyCode::Up => self.multicursor_add_vertical(-1),
                KeyCode::Char('v') => {
                    self.mode = Mode::VisualBlock;
                    for c in self.active_mut().cursors.cursors_mut() {
                        c.anchor = c.head;
                    }
                }
                KeyCode::Char('^') => {
                    if let Some(prev) = self.previous_buffer {
                        self.switch_buffer(prev);
                    }
                }
                _ => {}
            }
            return;
        }

        // Alt-key shortcuts (system-wide remapped keys from Neovim keymaps.lua)
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('u') => self.half_page_scroll(false, false),
                KeyCode::Char('d') => self.half_page_scroll(true, false),
                KeyCode::Char('o') => self.buffer_prev(),
                KeyCode::Char('i') => self.buffer_next(),
                KeyCode::Char('r') => {
                    let count = self.take_count();
                    let mut did_redo = false;
                    for _ in 0..count {
                        if !self.active_mut().redo() {
                            if !did_redo {
                                self.status_message = "Already at newest change".into();
                            }
                            break;
                        }
                        did_redo = true;
                    }
                    if did_redo {
                        self.resync_after_undo();
                    }
                }
                KeyCode::Char('s') => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    } else {
                        self.status_message = "No changes to save".into();
                    }
                }
                KeyCode::Char('c') => {
                    if self.active().cursors.is_multi() {
                        self.active_mut().cursors.collapse_to_primary();
                        self.status_message.clear();
                    } else {
                        self.multicursor_add_occurrence(true);
                    }
                }
                KeyCode::Char('j') => self.multicursor_add_vertical(1),
                KeyCode::Char('k') => self.multicursor_add_vertical(-1),
                _ => {}
            }
            return;
        }

        // Multicursor keymap layer (mirrors multicursor.nvim layer_map when multiple cursors exist)
        if self.active().cursors.is_multi() {
            match key.code {
                KeyCode::Up => {
                    self.multicursor_add_vertical(-1);
                    return;
                }
                KeyCode::Down => {
                    self.multicursor_add_vertical(1);
                    return;
                }
                KeyCode::Left => {
                    self.active_mut().cursors.select_prev_primary();
                    return;
                }
                KeyCode::Right => {
                    self.active_mut().cursors.select_next_primary();
                    return;
                }
                _ => {}
            }
        }

        // Leader key
        if key.code == KeyCode::Char(self.config.leader) && key.modifiers.is_empty() {
            self.pending = Pending::Leader;
            return;
        }

        // Prefix keys that must preserve any typed numeric count (e.g. `2yy`, `2dw`, `4gg`, `2f_`, `2>>`)
        if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
            match key.code {
                KeyCode::Char('>') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Indent,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('<') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Outdent,
                        op_count,
                    };
                    return;
                }
                _ => {}
            }
        }
        if key.modifiers.is_empty() {
            match key.code {
                KeyCode::Char('d') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Delete,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('c') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Change,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('y') => {
                    let op_count = self.count.take();
                    self.pending = Pending::Operator {
                        op: Operator::Yank,
                        op_count,
                    };
                    return;
                }
                KeyCode::Char('g') => {
                    self.pending = Pending::G;
                    return;
                }
                KeyCode::Char('f') => {
                    self.pending = Pending::FindChar {
                        forward: true,
                        till: false,
                    };
                    return;
                }
                KeyCode::Char('F') => {
                    self.pending = Pending::FindChar {
                        forward: false,
                        till: false,
                    };
                    return;
                }
                KeyCode::Char('t') => {
                    self.pending = Pending::FindChar {
                        forward: true,
                        till: true,
                    };
                    return;
                }
                KeyCode::Char('T') => {
                    self.pending = Pending::FindChar {
                        forward: false,
                        till: true,
                    };
                    return;
                }
                KeyCode::Char('r') => {
                    self.pending = Pending::ReplaceChar;
                    return;
                }
                KeyCode::Char('"') => {
                    self.pending = Pending::Register;
                    return;
                }
                KeyCode::Char(']') => {
                    self.pending = Pending::BracketNext;
                    return;
                }
                KeyCode::Char('[') => {
                    self.pending = Pending::BracketPrev;
                    return;
                }
                KeyCode::Char('z') => {
                    self.pending = Pending::Z;
                    return;
                }
                KeyCode::Char('q') => {
                    self.pending = Pending::Q;
                    return;
                }
                _ => {}
            }
        }

        let has_explicit_count = self.count.is_some();
        let count = self.take_count();
        match key.code {
            // Collapse multicursors on <Esc> (saving them for `gV` restore)
            KeyCode::Esc => {
                if self.active().cursors.is_multi() {
                    self.saved_multicursors =
                        Some((self.active_buffer, self.active().cursors.clone()));
                }
                self.active_mut().cursors.collapse_to_primary();
                self.status_message.clear();
            }

            // Multicursor keymap layer (multicursors.lua): arrows cycle/add cursors when multiple cursors active
            KeyCode::Left if self.active().cursors.is_multi() => {
                self.multicursor_cycle_primary(-1);
            }
            KeyCode::Right if self.active().cursors.is_multi() => {
                self.multicursor_cycle_primary(1);
            }
            KeyCode::Up if self.active().cursors.is_multi() => {
                self.multicursor_add_vertical(-1);
            }
            KeyCode::Down if self.active().cursors.is_multi() => {
                self.multicursor_add_vertical(1);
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
                let wrap_w = self.active_wrap_width();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors_keep_sticky(|rope, c| {
                    if is_oil {
                        Self::oil_move_down(rope, c.head, count, &mut c.sticky_col, false)
                    } else if let Some(w) = wrap_w {
                        motion::move_down_wrapped(rope, c.head, count, &mut c.sticky_col, w, false)
                    } else {
                        motion::move_down(rope, c.head, count, &mut c.sticky_col, false)
                    }
                });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let wrap_w = self.active_wrap_width();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors_keep_sticky(|rope, c| {
                    if is_oil {
                        Self::oil_move_up(rope, c.head, count, &mut c.sticky_col, false)
                    } else if let Some(w) = wrap_w {
                        motion::move_up_wrapped(rope, c.head, count, &mut c.sticky_col, w, false)
                    } else {
                        motion::move_up(rope, c.head, count, &mut c.sticky_col, false)
                    }
                });
            }
            KeyCode::Char('0') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, line)
                });
            }
            // PageUp / PageDown -> half-page scroll + center (Neovim keymaps.lua)
            KeyCode::PageUp => self.half_page_scroll(false, false),
            KeyCode::PageDown => self.half_page_scroll(true, false),

            // Neovim `H` -> `_` (first non-blank), `L` -> `$` (end of line)
            KeyCode::Char('H') | KeyCode::Char('^') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, line)
                });
            }
            KeyCode::Char('L') | KeyCode::Char('$') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, line, false)
                });
            }
            // Neovim `_` -> `-` (move up `count` lines to first non-blank)
            KeyCode::Char('_') => {
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    let target = line.saturating_sub(count);
                    motion::line_first_non_blank(rope, target)
                });
            }
            KeyCode::Char('w') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_all_cursors(|rope, c| {
                    if spider {
                        motion::spider_move_w(rope, c.head, count, opts)
                    } else {
                        motion::move_word_forward(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('W') => {
                self.move_all_cursors(|rope, c| {
                    motion::move_word_forward(rope, c.head, count, true)
                });
            }
            KeyCode::Char('b') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                    if spider {
                        motion::spider_move_b(rope, start, count, opts)
                    } else {
                        motion::move_word_backward(rope, start, count, false)
                    }
                });
            }
            KeyCode::Char('B') => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let start = Self::oil_backward_word_start(rope, is_oil, c.head);
                    motion::move_word_backward(rope, start, count, true)
                });
            }
            KeyCode::Char('e') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let pos = if spider {
                        motion::spider_move_e(rope, c.head, count, opts)
                    } else {
                        motion::move_word_end(rope, c.head, count, false)
                    };
                    Self::oil_adjust_word_end_forward(
                        rope,
                        is_oil,
                        pos,
                        false,
                        spider.then_some(opts),
                    )
                });
            }
            KeyCode::Char('E') => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors(|rope, c| {
                    let pos = motion::move_word_end(rope, c.head, count, true);
                    Self::oil_adjust_word_end_forward(rope, is_oil, pos, true, None)
                });
            }
            KeyCode::Char('s') if self.config.hop.enabled => {
                self.pending = Pending::HopPrefix;
            }
            KeyCode::Tab => self.jump_forward(),
            KeyCode::Char('G') => {
                self.record_current_point_jump();
                let last_line = self.active().line_count().saturating_sub(1);
                let target_line = if has_explicit_count {
                    count.saturating_sub(1).min(last_line)
                } else {
                    last_line
                };
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_all_cursors_keep_sticky(|rope, c| {
                    if is_oil {
                        Self::oil_move_to_line(rope, c.head, target_line, &mut c.sticky_col, false)
                    } else {
                        let cur_line = rope.char_to_line(c.head.min(rope.len_chars()));
                        let cur_col = c.head - rope.line_to_char(cur_line);
                        let col = *c.sticky_col.get_or_insert(cur_col);
                        let start = rope.line_to_char(target_line);
                        let end = motion::line_last_char(rope, target_line, false);
                        (start + col).min(end)
                    }
                });
            }
            KeyCode::Char('%') => {
                self.record_current_point_jump();
                self.move_cursors_to_matching_bracket(false);
            }
            KeyCode::Char('{') => {
                self.record_current_point_jump();
                self.move_all_cursors(|rope, c| motion::move_paragraph(rope, c.head, false, count));
            }
            KeyCode::Char('}') => {
                self.record_current_point_jump();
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
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, fwd, till, count, true,
                        )
                        .unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char(',') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                    self.move_all_cursors(|rope, c| {
                        Self::oil_find_char_on_line(
                            rope, is_oil, c.head, ch, !fwd, till, count, true,
                        )
                        .unwrap_or(c.head)
                    });
                }
            }

            // Insert mode entry (works simultaneously for all cursors!)
            KeyCode::Char('i') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('a') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('I') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, l)
                });
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('o') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                let orig_cursors = self.active().cursors.clone();
                self.active_mut().begin_undo_group();
                // Move cursors to end of line first, then reuse Insert-mode smart `<CR>` rules
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, true)
                });
                self.insert_newline_at_cursors("open line below");
                self.active_mut()
                    .set_current_undo_cursors_before(orig_cursors);
                self.mode = Mode::Insert;
            }
            KeyCode::Char('O') => {
                if !self.guard_modifiable() {
                    return;
                }
                self.start_edit_recording(key);
                self.active_mut().begin_undo_group();
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let l = self
                            .active()
                            .rope
                            .char_to_line(c.head.min(self.active().rope.len_chars()));
                        let sol = motion::line_start_char(&self.active().rope, l);
                        Change::insert(sol, "\n")
                    })
                    .collect();
                self.move_all_cursors(|rope, c| {
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, l)
                });
                self.apply_tx(
                    Transaction::from_changes(changes),
                    "open line above",
                    Assoc::Before,
                );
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
                        let rope = &self.active().rope;
                        let len = rope.len_chars();
                        if c.head < len && rope.char(c.head) != '\n' {
                            let line = rope.char_to_line(c.head);
                            let eol = motion::line_last_char(rope, line, true);
                            let end = (c.head + count).min(eol);
                            if end > c.head {
                                deleted_all.push_str(&rope.slice(c.head..end).to_string());
                                Some(Change::delete(c.head, end))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    })
                    .collect();
                if !changes.is_empty() {
                    let reg = self.active_register.take();
                    self.registers
                        .set_delete(reg, RegisterContent::charwise(deleted_all));
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "delete char",
                        Assoc::Before,
                    );
                    self.clamp_normal_cursors();
                }
            }
            KeyCode::Char('X') => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                let mut deleted_all = String::new();
                let changes: Vec<Change> = self
                    .active()
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let rope = &self.active().rope;
                        let line = rope.char_to_line(c.head.min(rope.len_chars()));
                        let sol = rope.line_to_char(line)
                            + if is_oil {
                                Self::oil_line_prefix_len(rope, line)
                            } else {
                                0
                            };
                        if c.head > sol {
                            let start = c.head.saturating_sub(count).max(sol);
                            deleted_all.push_str(&rope.slice(start..c.head).to_string());
                            Some(Change::delete(start, c.head))
                        } else {
                            None
                        }
                    })
                    .collect();
                if !changes.is_empty() {
                    let reg = self.active_register.take();
                    self.registers
                        .set_delete(reg, RegisterContent::charwise(deleted_all));
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "delete char before",
                        Assoc::Before,
                    );
                    self.clamp_normal_cursors();
                }
            }
            KeyCode::Char('~') => {
                if !self.guard_modifiable() {
                    return;
                }
                let mut changes: Vec<Change> = Vec::new();
                let mut advance_targets: Vec<usize> = Vec::new();
                {
                    let rope = &self.active().rope;
                    let len = rope.len_chars();
                    for c in self.active().cursors.cursors() {
                        if c.head < len && rope.char(c.head) != '\n' {
                            let line = rope.char_to_line(c.head);
                            let eol = motion::line_last_char(rope, line, true);
                            let end = (c.head + count).min(eol);
                            let orig = rope.slice(c.head..end).to_string();
                            let toggled = motion::transform_case(&orig, motion::CaseOp::Toggle);
                            if orig != toggled {
                                changes.push(Change::new(c.head, end, toggled));
                            }
                            advance_targets.push(end);
                        } else {
                            advance_targets.push(c.head);
                        }
                    }
                }
                if !changes.is_empty() {
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "toggle case",
                        Assoc::After,
                    );
                } else {
                    for (cursor, target) in self
                        .active_mut()
                        .cursors
                        .cursors_mut()
                        .iter_mut()
                        .zip(advance_targets)
                    {
                        cursor.anchor = target;
                        cursor.head = target;
                        cursor.sticky_col = None;
                    }
                }
                self.clamp_normal_cursors();
            }
            KeyCode::Char('r') => self.pending = Pending::ReplaceChar,
            KeyCode::Char('R') => {
                if self.guard_modifiable() {
                    self.mode = Mode::Replace;
                }
            }
            KeyCode::Char('d') => {
                self.pending = Pending::Operator {
                    op: Operator::Delete,
                    op_count: if has_explicit_count {
                        Some(count)
                    } else {
                        None
                    },
                }
            }
            KeyCode::Char('c') => {
                self.pending = Pending::Operator {
                    op: Operator::Change,
                    op_count: if has_explicit_count {
                        Some(count)
                    } else {
                        None
                    },
                }
            }
            KeyCode::Char('y') => {
                self.pending = Pending::Operator {
                    op: Operator::Yank,
                    op_count: if has_explicit_count {
                        Some(count)
                    } else {
                        None
                    },
                }
            }
            KeyCode::Char('D') => {
                self.apply_operator_to_eol(Operator::Delete, count);
            }
            KeyCode::Char('C') => {
                self.apply_operator_to_eol(Operator::Change, count);
            }
            KeyCode::Char('Y') => {
                // Neovim default (`:help Y`): `Y` is mapped to `y$`
                self.apply_operator_to_eol(Operator::Yank, count);
            }
            KeyCode::Char('S') => {
                self.apply_linewise_operator(Operator::Change, count);
            }
            KeyCode::Char('p') => self.paste(true, count),
            KeyCode::Char('P') => self.paste(false, count),
            KeyCode::Char('J') => {
                self.record_join_dot_repeat(count, true);
                self.join_lines(count, true);
            }
            KeyCode::Char('u') => {
                for _ in 0..count {
                    if !self.active_mut().undo() {
                        self.status_message = "Already at oldest change".into();
                        break;
                    }
                }
                self.resync_after_undo();
            }
            KeyCode::Char('.') => {
                for _ in 0..count {
                    self.replay_dot_repeat().await;
                }
            }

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
                self.cmd_clear_input();
                self.mode = Mode::Command(CmdKind::Ex);
            }
            KeyCode::Char('/') => {
                self.cmd_clear_input();
                self.begin_incsearch();
                self.mode = Mode::Command(CmdKind::SearchForward);
            }
            KeyCode::Char('?') => {
                self.cmd_clear_input();
                self.begin_incsearch();
                self.mode = Mode::Command(CmdKind::SearchBackward);
            }
            KeyCode::Char('n') => {
                for _ in 0..count {
                    self.search_next(self.last_search_forward);
                }
            }
            KeyCode::Char('N') => {
                for _ in 0..count {
                    self.search_next(!self.last_search_forward);
                }
            }
            KeyCode::Char('*') => {
                for _ in 0..count {
                    self.search_word_under_cursor(true);
                }
            }
            KeyCode::Char('#') => {
                for _ in 0..count {
                    self.search_word_under_cursor(false);
                }
            }

            // `-`: open parent directory in oil (also `<leader>o` in Neovim config)
            KeyCode::Char('-') => self.open_oil_parent_of_active(),

            // LSP Hover `K`
            KeyCode::Char('K') => self.lsp_hover().await,

            _ => {}
        }
    }

    fn show_oil_help(&mut self) {
        self.overlay = Some(Overlay::Popup {
            title: "oil.nvim Help".into(),
            lines: vec![
                "<CR> / l  Open file or directory (including ../)".into(),
                "h / -     Open parent directory".into(),
                "_         Open workspace cwd".into(),
                "~         Set current directory as root".into(),
                "g.        Toggle hidden files".into(),
                "<C-l>     Refresh directory".into(),
                "<C-c>     Close oil".into(),
                "<leader>7u Unpack archive under cursor (:OilUnpack)".into(),
                "<leader>7a Archive file/dir under cursor (:OilArchive [7z|zip|tar.gz])".into(),
                ":w        Preview & apply FS changes (create/rename/copy/move/delete)".into(),
            ],
        });
    }

    fn undotree_jump_at_cursor(&mut self) {
        let id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        if let Some((target_id, mapping)) = self.undotree_maps.get(&id).cloned()
            && let Some(Some(node_id)) = mapping.get(line).copied()
        {
            if let Some(target_buf) = self.buffers.get_mut(&target_id) {
                if let Some(cursors) = target_buf.undo_tree.jump_to(&mut target_buf.rope, node_id) {
                    target_buf.cursors = cursors;
                    target_buf.version += 1;
                    target_buf.dirty = !target_buf.undo_tree.is_at_saved();
                }
                let (txt, new_map) = target_buf.undo_tree.render_tree();
                self.undotree_maps.insert(id, (target_id, new_map));
                if let Some(ut_buf) = self.buffers.get_mut(&id) {
                    ut_buf.set_virtual_content(&txt);
                }
                self.status_message = format!("Undotree: jumped buffer to node #{}", node_id.0);
            }
            self.resync_buffer_after_undo(target_id);
        }
    }

    fn undotree_close_active(&mut self) {
        let id = self.active_buffer;
        if !self.window_close()
            && let Some(target_id) = self.undotree_maps.get(&id).map(|(t, _)| *t)
        {
            self.switch_buffer(target_id);
        }
    }

    async fn oil_select_at_cursor(&mut self, split: Option<SplitDirection>) {
        let id = self.active_buffer;
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;

        // If currently browsing inside an archive view, navigate within or open a member file.
        if let Some(aview) = self.archive_views.get(&id).cloned() {
            let Some(target) = aview.entry_at_line(line) else {
                return;
            };
            match target {
                vee_oil::ArchiveLineTarget::Parent => {
                    self.open_oil_parent_of_active();
                }
                vee_oil::ArchiveLineTarget::Dir(sub_dir) => {
                    if let Some(dir) = split {
                        self.window_split(dir, SplitPlacement::After, None);
                    }
                    let next = aview.navigate(&sub_dir);
                    self.open_archive_view(next);
                }
                vee_oil::ArchiveLineTarget::File(inner_path) => {
                    match vee_oil::read_archive_file(&aview.archive_path, &inner_path) {
                        Ok(content) => {
                            if let Some(dir) = split {
                                self.window_split(dir, SplitPlacement::After, None);
                            }
                            let archive_name = aview
                                .archive_path
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "archive".into());
                            let title = format!("{archive_name}::{inner_path}");
                            let bid = self.create_buffer(BufferKind::Scratch(title), &content);
                            if let Some(lang) =
                                vee_core::detect_language_from_path(Path::new(&inner_path))
                            {
                                if let Some(buf) = self.buffers.get_mut(&bid) {
                                    buf.language = Some(lang.to_string());
                                }
                                self.init_syntax_for_buffer(bid);
                            }
                            self.switch_buffer(bid);
                            self.status_message = format!("archive: {inner_path}");
                        }
                        Err(e) => {
                            self.status_message = format!("archive read failed: {e}");
                        }
                    }
                }
            }
            return;
        }

        let text = self.active().text();
        let Some((path, kind)) = self
            .oil_views
            .get(&id)
            .and_then(|v| v.path_at_line(&text, line))
        else {
            return;
        };
        if !path.exists() {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string());
            self.status_message = format!("oil: '{name}' does not exist yet (save with :w first)");
            return;
        }
        // Opening an archive file in Oil enters virtual archive perusal mode.
        if kind != EntryKind::Dir && vee_oil::is_archive(&path) {
            match vee_oil::ArchiveView::open(&path, "") {
                Ok(aview) => {
                    if let Some(dir) = split {
                        self.window_split(dir, SplitPlacement::After, None);
                    }
                    self.open_archive_view(aview);
                }
                Err(e) => {
                    self.status_message = format!("oil: failed to open archive: {e}");
                }
            }
            return;
        }
        let show = self
            .oil_views
            .get(&id)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        let select_entry = if split.is_none() {
            match &self.active().kind {
                BufferKind::Oil(cur_dir) if cur_dir.parent().is_some_and(|p| p == path) => cur_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned()),
                _ => None,
            }
        } else {
            None
        };
        if let Some(dir) = split {
            self.window_split(dir, SplitPlacement::After, None);
        }
        if kind == EntryKind::Dir {
            let _ = self.open_oil_selecting(&path, show, select_entry.as_deref());
        } else {
            let _ = self.open_path(&path).await;
        }
    }

    fn open_archive_view(&mut self, view: vee_oil::ArchiveView) {
        let text = view.render_buffer_text();
        let virtual_path = if view.inner_dir.is_empty() {
            view.archive_path.clone()
        } else {
            view.archive_path.join(&view.inner_dir)
        };
        let label = virtual_path.display().to_string();
        let id = self.create_buffer(BufferKind::Oil(virtual_path), &text);
        self.archive_views.insert(id, view);
        self.switch_buffer(id);
        self.clamp_oil_cursors();
        self.status_message = format!("archive: {label} (l/<CR>=open, h/-=up)");
    }

    fn oil_unpack_at_cursor(&mut self) {
        let id = self.active_buffer;
        if self.archive_views.contains_key(&id) {
            let Some(aview) = self.archive_views.get(&id).cloned() else {
                return;
            };
            let dest_dir = aview
                .archive_path
                .parent()
                .unwrap_or(&self.workspace_root)
                .to_path_buf();
            match vee_oil::unpack_archive(&aview.archive_path, &dest_dir) {
                Ok(out_dir) => {
                    let name = out_dir
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let _ = self.open_oil_selecting(&dest_dir, true, Some(&name));
                    self.status_message = format!("oil: unpacked to {}", out_dir.display());
                }
                Err(e) => self.status_message = format!("oil: unpack failed: {e}"),
            }
            return;
        }
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let text = self.active().text();
        let Some((path, kind)) = self
            .oil_views
            .get(&id)
            .and_then(|v| v.path_at_line(&text, line))
        else {
            self.status_message = "oil: no entry under cursor".into();
            return;
        };
        if kind == EntryKind::Dir || !vee_oil::is_archive(&path) {
            self.status_message = "oil: entry under cursor is not a supported archive".into();
            return;
        }
        let Some(cur_dir) = self.oil_views.get(&id).map(|v| v.dir.clone()) else {
            return;
        };
        let show = self
            .oil_views
            .get(&id)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        match vee_oil::unpack_archive(&path, &cur_dir) {
            Ok(out_dir) => {
                let name = out_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let _ = self.open_oil_selecting(&cur_dir, show, Some(&name));
                self.status_message = format!("oil: unpacked to {}", out_dir.display());
            }
            Err(e) => self.status_message = format!("oil: unpack failed: {e}"),
        }
    }

    fn oil_archive_at_cursor(&mut self, format_arg: Option<&str>) {
        let id = self.active_buffer;
        if self.archive_views.contains_key(&id) {
            self.status_message = "oil: already inside an archive".into();
            return;
        }
        let line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let text = self.active().text();
        let Some((path, _)) = self
            .oil_views
            .get(&id)
            .and_then(|v| v.path_at_line(&text, line))
        else {
            self.status_message = "oil: no entry under cursor".into();
            return;
        };
        if !path.exists() {
            self.status_message = "oil: entry does not exist on disk yet".into();
            return;
        }
        let Some(cur_dir) = self.oil_views.get(&id).map(|v| v.dir.clone()) else {
            return;
        };
        if path == cur_dir || cur_dir.parent().is_some_and(|p| p == path) {
            self.status_message = "oil: cannot archive parent directory entry '..'".into();
            return;
        }
        let format = if let Some(fmt_str) = format_arg.filter(|s| !s.trim().is_empty()) {
            match vee_oil::ArchiveKind::parse_format(fmt_str) {
                Some(k) => k,
                None => {
                    self.status_message = format!(
                        "oil: unsupported archive format '{fmt_str}' (use 7z, zip, tar.gz, tar.xz, tar)"
                    );
                    return;
                }
            }
        } else {
            vee_oil::ArchiveKind::SevenZ
        };
        let show = self
            .oil_views
            .get(&id)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        match vee_oil::create_archive(&path, format) {
            Ok(out_archive) => {
                let name = out_archive
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let _ = self.open_oil_selecting(&cur_dir, show, Some(&name));
                self.status_message = format!("oil: archived to {name}");
            }
            Err(e) => self.status_message = format!("oil: archive failed: {e}"),
        }
    }

    fn insert_blank_lines(&mut self, below: bool) {
        if self.active().readonly {
            self.status_message = "Buffer is readonly".into();
            return;
        }
        let count = self.count.take().unwrap_or(1).max(1);
        let newlines = "\n".repeat(count);
        let rope = &self.active().rope;
        let len = rope.len_chars();
        let mut lines: Vec<usize> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| rope.char_to_line(c.head.min(len)))
            .collect();
        lines.sort_unstable();
        lines.dedup();

        let changes: Vec<Change> = lines
            .into_iter()
            .map(|line| {
                let pos = if below {
                    motion::line_last_char(rope, line, true)
                } else {
                    motion::line_start_char(rope, line)
                };
                Change::insert(pos, newlines.clone())
            })
            .collect();

        let assoc = if below { Assoc::Before } else { Assoc::After };
        let label = if below {
            "blank line below"
        } else {
            "blank line above"
        };
        self.apply_tx(Transaction::from_changes(changes), label, assoc);
    }

    /// Computes how many characters `<Backspace>` in Insert mode should delete:
    /// when `soft_tab_w > 1` and the character immediately before `head` is a space,
    /// deletes consecutive spaces back to the previous tab stop (matching Neovim's `softtabstop`).
    fn soft_tab_backspace_len(
        rope: &ropey::Rope,
        head: usize,
        line_start: usize,
        min_pos: usize,
        soft_tab_w: usize,
    ) -> usize {
        if soft_tab_w <= 1 || head <= line_start || head <= min_pos {
            return 1;
        }
        if rope.char(head - 1) != ' ' {
            return 1;
        }
        let col = head - line_start;
        let prev_stop = ((col - 1) / soft_tab_w) * soft_tab_w;
        let max_del = (col - prev_stop).min(head - min_pos);
        let mut del = 0usize;
        while del < max_del && rope.char(head - 1 - del) == ' ' {
            del += 1;
        }
        del.max(1)
    }

    async fn handle_insert_key(&mut self, key: KeyEvent) {
        // Handle pending insert-mode surround (`<C-g>s{ch}`, `<C-g>S{ch}`)
        match self.pending.clone() {
            Pending::InsertCtrlG => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('u') => {
                        // Neovim `<C-g>u`: break current undo sequence inside Insert mode
                        self.active_mut().break_undo_group();
                        return;
                    }
                    KeyCode::Char('s') if self.config.surround.enabled => {
                        self.pending = Pending::SurroundInsert { linewise: false };
                        return;
                    }
                    KeyCode::Char('S') if self.config.surround.enabled => {
                        self.pending = Pending::SurroundInsert { linewise: true };
                        return;
                    }
                    _ => {}
                }
                return;
            }
            Pending::SurroundInsert { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_insert(ch, linewise);
                }
                return;
            }
            _ => {}
        }

        // Unmapped in Neovim config (`<F1>`, `<C-k>`, `<C-j>`)
        if key.code == KeyCode::F(1) {
            return;
        }
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            if key.code == KeyCode::Char('g') {
                self.pending = Pending::InsertCtrlG;
                return;
            }
            if key.modifiers.contains(KeyModifiers::SHIFT)
                && matches!(key.code, KeyCode::Char('w') | KeyCode::Char('W'))
            {
                self.active_mut().end_undo_group();
                self.mode = Mode::Normal;
                self.execute_ex_command("q").await;
                return;
            }
            match key.code {
                KeyCode::Char('k') | KeyCode::Char('j') => return,
                KeyCode::Char('W') => {
                    self.active_mut().end_undo_group();
                    self.mode = Mode::Normal;
                    self.execute_ex_command("q").await;
                    return;
                }
                // `<C-h>` / `<C-BS>` / `<C-w>` -> delete word backward (Neovim `i_CTRL-W`)
                KeyCode::Char('h')
                | KeyCode::Char('H')
                | KeyCode::Backspace
                | KeyCode::Char('w') => {
                    self.delete_word_backward_insert();
                    return;
                }
                // `<C-d>` -> delete word forward (keymaps.lua)
                KeyCode::Char('d') | KeyCode::Char('D') => {
                    self.delete_word_forward_insert();
                    return;
                }
                KeyCode::Char(' ') => {
                    self.trigger_cmp(true).await;
                    return;
                }
                KeyCode::Left => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_backward(rope, c.head, 1, false)
                    });
                    return;
                }
                KeyCode::Right => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_forward(rope, c.head, 1, false)
                    });
                    return;
                }
                _ => {}
            }
        }
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                // Insert-mode navigation (keymaps.lua) — breaks undo sequence per `:help ins-undo`
                KeyCode::Char('h') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                    return;
                }
                KeyCode::Char('l') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
                    return;
                }
                KeyCode::Char('k') => {
                    self.active_mut().break_undo_group();
                    let wrap_w = self.active_wrap_width();
                    self.move_all_cursors_keep_sticky(|rope, c| {
                        if let Some(w) = wrap_w {
                            motion::move_up_wrapped(rope, c.head, 1, &mut c.sticky_col, w, true)
                        } else {
                            motion::move_up(rope, c.head, 1, &mut c.sticky_col, true)
                        }
                    });
                    return;
                }
                KeyCode::Char('j') => {
                    self.active_mut().break_undo_group();
                    let wrap_w = self.active_wrap_width();
                    self.move_all_cursors_keep_sticky(|rope, c| {
                        if let Some(w) = wrap_w {
                            motion::move_down_wrapped(rope, c.head, 1, &mut c.sticky_col, w, true)
                        } else {
                            motion::move_down(rope, c.head, 1, &mut c.sticky_col, true)
                        }
                    });
                    return;
                }
                KeyCode::Char('b') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_backward(rope, c.head, 1, false)
                    });
                    return;
                }
                KeyCode::Char('w') => {
                    self.active_mut().break_undo_group();
                    self.move_all_cursors(|rope, c| {
                        motion::move_word_forward(rope, c.head, 1, false)
                    });
                    return;
                }
                // `<A-BS>` -> delete word backward
                KeyCode::Backspace => {
                    self.delete_word_backward_insert();
                    return;
                }
                // `<A-i>` -> manually trigger inline completion (cmp.lua)
                KeyCode::Char('i') => {
                    self.trigger_cmp(true).await;
                    return;
                }
                // `<A-s>` -> save (noa update)
                KeyCode::Char('s') => {
                    if self.active().dirty {
                        self.save_active_buffer(None).await;
                    }
                    return;
                }
                _ => {}
            }
        }

        match (key.modifiers, key.code) {
            (_, KeyCode::Esc) => {
                self.active_mut().end_undo_group();
                self.mode = Mode::Normal;
                self.finish_edit_recording();
                self.cmp = None;
                self.overlay = None;
                // Neovim convention: leaving Insert mode steps cursor 1 left if not at line start
                self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
                self.clamp_normal_cursors();
            }
            (_, KeyCode::Left) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| motion::move_left(rope, c.head, 1));
            }
            (_, KeyCode::Right) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| motion::move_right(rope, c.head, 1, true));
            }
            (_, KeyCode::Up) => {
                self.active_mut().break_undo_group();
                let wrap_w = self.active_wrap_width();
                self.move_all_cursors_keep_sticky(|rope, c| {
                    if let Some(w) = wrap_w {
                        motion::move_up_wrapped(rope, c.head, 1, &mut c.sticky_col, w, true)
                    } else {
                        motion::move_up(rope, c.head, 1, &mut c.sticky_col, true)
                    }
                });
            }
            (_, KeyCode::Down) => {
                self.active_mut().break_undo_group();
                let wrap_w = self.active_wrap_width();
                self.move_all_cursors_keep_sticky(|rope, c| {
                    if let Some(w) = wrap_w {
                        motion::move_down_wrapped(rope, c.head, 1, &mut c.sticky_col, w, true)
                    } else {
                        motion::move_down(rope, c.head, 1, &mut c.sticky_col, true)
                    }
                });
            }
            (_, KeyCode::Home) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| {
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, line)
                });
            }
            (_, KeyCode::End) => {
                self.active_mut().break_undo_group();
                self.move_all_cursors(|rope, c| {
                    let line = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, line, true)
                });
            }
            (_, KeyCode::Enter) => {
                self.insert_newline_at_cursors("autopair enter");
            }
            (_, KeyCode::Tab) => {
                let spaces = " ".repeat(self.config.tab_size);
                self.insert_text_at_all_cursors(&spaces);
            }
            (_, KeyCode::Backspace) => {
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                let pair_tx = if self.autopairs_active() && self.config.autopairs.map_bs {
                    let rope = &self.active().rope;
                    let cursors = self.active().cursors.cursors();
                    crate::autopairs::plan_backspace_pair(rope, cursors, |line| {
                        if is_oil {
                            let prefix = Self::oil_line_prefix_len(rope, line);
                            if prefix > 0 {
                                rope.line_to_char(line) + prefix
                            } else {
                                0
                            }
                        } else {
                            0
                        }
                    })
                } else {
                    None
                };
                if let Some(tx) = pair_tx {
                    self.apply_tx(tx, "autopair backspace", Assoc::Before);
                } else {
                    let rope = &self.active().rope;
                    let indent_unit =
                        crate::autopairs::detect_indent_unit(rope, self.config.tab_size);
                    let soft_tab_w = if indent_unit == "\t" {
                        1
                    } else {
                        indent_unit.len().max(1)
                    };
                    let changes: Vec<Change> = self
                        .active()
                        .cursors
                        .cursors()
                        .iter()
                        .filter_map(|c| {
                            if c.head == 0 {
                                return None;
                            }
                            let line = rope.char_to_line(c.head.min(rope.len_chars()));
                            let line_start = rope.line_to_char(line);
                            let prefix_len = if is_oil {
                                Self::oil_line_prefix_len(rope, line)
                            } else {
                                0
                            };
                            let min_pos = if prefix_len > 0 {
                                line_start + prefix_len
                            } else {
                                0
                            };
                            if c.head <= min_pos {
                                return None;
                            }
                            let del = Self::soft_tab_backspace_len(
                                rope, c.head, line_start, min_pos, soft_tab_w,
                            );
                            Some(Change::delete(c.head - del, c.head))
                        })
                        .collect();
                    self.apply_tx(
                        Transaction::from_changes(changes),
                        "backspace",
                        Assoc::Before,
                    );
                }
                if self.cmp.is_some() && self.config.cmp.enabled && self.config.cmp.auto_trigger {
                    self.trigger_cmp(false).await;
                }
            }
            (_, KeyCode::Char(c)) => {
                if self.autopairs_active() {
                    let id = self.active_buffer;
                    let rope = self.active().rope.clone();
                    let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
                    let cfg = self.config.autopairs.clone();
                    let plan =
                        crate::autopairs::plan_char_input(&rope, &cursors, c, &cfg, |char_pos| {
                            let byte_pos = rope.char_to_byte(char_pos.min(rope.len_chars()));
                            self.syntax_states
                                .get(&id)
                                .is_some_and(|st| st.is_in_string_or_comment(byte_pos))
                        });
                    self.apply_autopair_plan(plan, "insert");
                } else {
                    let s = c.to_string();
                    self.insert_text_at_all_cursors(&s);
                }
                if self.config.cmp.enabled && self.config.cmp.auto_trigger {
                    if c.is_alphanumeric() || matches!(c, '_' | '/' | '.' | ':' | '-' | '~') {
                        self.trigger_cmp(false).await;
                    } else {
                        self.cmp = None;
                    }
                }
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
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.clamp_normal_cursors();
            }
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

    async fn handle_visual_key(&mut self, key: KeyEvent) {
        if key.code == KeyCode::F(1) {
            return;
        }

        // Pending multi-key visual sequences (`]s`, `[s`, `]n`, `[n`, `gA`, `<leader>s`, `<leader>rr`, `i`/`a` textobjs)
        match self.pending.clone() {
            Pending::None => {}
            Pending::VisualTextObj(inner) => {
                self.pending = Pending::None;
                if let KeyCode::Char(obj) = key.code {
                    self.select_visual_text_object(inner, obj);
                }
                return;
            }
            Pending::BracketNext => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => self.multicursor_add_occurrence(true),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(true),
                    KeyCode::Char('c') => self.jump_git_hunk(true),
                    KeyCode::Char('d') => self.jump_diagnostic(true, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(true, Some(DiagnosticSeverity::Warning))
                    }
                    _ => {}
                }
                return;
            }
            Pending::BracketPrev => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => self.multicursor_add_occurrence(false),
                    KeyCode::Char('n') => self.multicursor_skip_occurrence(false),
                    KeyCode::Char('c') => self.jump_git_hunk(false),
                    KeyCode::Char('d') => self.jump_diagnostic(false, None),
                    KeyCode::Char('e') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Error))
                    }
                    KeyCode::Char('w') => {
                        self.jump_diagnostic(false, Some(DiagnosticSeverity::Warning))
                    }
                    _ => {}
                }
                return;
            }
            Pending::Z => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('z') => self.scroll_cursor_viewport(0),
                    KeyCode::Char('t') => self.scroll_cursor_viewport(-1),
                    KeyCode::Char('b') => self.scroll_cursor_viewport(1),
                    _ => {}
                }
                return;
            }
            Pending::Q => {
                self.pending = Pending::None;
                if key.code == KeyCode::Char(':') {
                    self.open_command_window(None);
                }
                return;
            }
            Pending::FindChar { forward, till } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    let count = self.take_count();
                    self.last_find_char = Some((ch, forward, till));
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line(rope, c.head, ch, forward, till, count)
                            .unwrap_or(c.head)
                    });
                }
                return;
            }
            Pending::HopPrefix => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('d') => self.start_hop_word(true),
                    KeyCode::Char('f') => {
                        self.pending = Pending::HopChar1 { for_visual: true };
                        self.status_message = "Hop char: ".into();
                    }
                    KeyCode::Char('l') => self.start_hop_lines(true),
                    KeyCode::Char('/') => {
                        self.cmd_clear_input();
                        self.mode = Mode::Command(CmdKind::HopPattern { for_visual: true });
                    }
                    _ => {}
                }
                return;
            }
            Pending::HopChar1 { for_visual } => {
                self.pending = Pending::None;
                self.status_message.clear();
                if let KeyCode::Char(ch) = key.code {
                    self.start_hop_char1(ch, for_visual);
                }
                return;
            }
            Pending::SurroundVisual { linewise } => {
                self.pending = Pending::None;
                if let KeyCode::Char(ch) = key.code {
                    self.apply_surround_visual(ch, linewise);
                }
                return;
            }
            Pending::G => {
                self.pending = Pending::None;
                let count = self.take_count();
                match key.code {
                    KeyCode::Char('S') if self.config.surround.enabled => {
                        self.pending = Pending::SurroundVisual { linewise: true };
                    }
                    KeyCode::Char('a' | 'A') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.count = Some(count);
                        self.increment_numbers(1, true);
                    }
                    KeyCode::Char('x' | 'X') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.count = Some(count);
                        self.increment_numbers(-1, true);
                    }
                    KeyCode::Char('A') => self.multicursor_add_all_occurrences(),
                    KeyCode::Char('a') => self.multicursor_add_for_visual_selection(),
                    KeyCode::Char('V') => self.multicursor_restore(),
                    KeyCode::Char('J') => self.visual_join_lines(false),
                    KeyCode::Char('c') => self.apply_visual_comment(),
                    KeyCode::Char('f') => self.open_file_under_cursor().await,
                    KeyCode::Char('m') => {
                        self.move_cursors_to_matching_bracket(true);
                    }
                    KeyCode::Char('g') => {
                        let target_line = count.saturating_sub(1);
                        self.move_visual_heads(|rope, _| {
                            motion::line_first_non_blank(rope, target_line)
                        });
                    }
                    KeyCode::Char('e') => {
                        let spider = self.config.spider.enabled;
                        let opts = self.config.spider.to_options();
                        self.move_visual_heads(|rope, c| {
                            if spider {
                                motion::spider_move_ge(rope, c.head, count, opts)
                            } else {
                                motion::move_word_end_backward(rope, c.head, count, false)
                            }
                        });
                    }
                    KeyCode::Char('E') => {
                        self.move_visual_heads(|rope, c| {
                            motion::move_word_end_backward(rope, c.head, count, true)
                        });
                    }
                    KeyCode::Char('_') => {
                        self.move_visual_heads(|rope, c| {
                            let l = rope.char_to_line(c.head.min(rope.len_chars()));
                            let target = (l + count - 1).min(rope.len_lines().saturating_sub(1));
                            motion::line_last_non_blank(rope, target)
                        });
                    }
                    _ => {}
                }
                return;
            }
            Pending::Leader => {
                self.pending = Pending::None;
                match key.code {
                    // Visual `<leader>s`: live grep with current visual selection (fff.lua)
                    KeyCode::Char('s') => {
                        let sel = self.visual_primary_selection_text();
                        self.mode = Mode::Normal;
                        self.active_mut().cursors.collapse_selections();
                        self.open_finder_with_query(PickerKind::LiveGrep, &sel);
                    }
                    KeyCode::Char('r') => self.pending = Pending::LeaderRefactor,
                    KeyCode::Char('g') => self.pending = Pending::LeaderGit,
                    KeyCode::Char('x') if self.active().cursors.is_multi() => {
                        self.active_mut().cursors.remove_primary();
                    }
                    _ => {}
                }
                return;
            }
            Pending::LeaderRefactor => {
                self.pending = Pending::None;
                if key.code == KeyCode::Char('r') {
                    let sel = self.visual_primary_selection_text();
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                    self.cmd_set_input(format!("%s/{sel}/"));
                    self.mode = Mode::Command(CmdKind::Ex);
                    self.update_substitute_preview();
                }
                return;
            }
            Pending::LeaderGit => {
                self.pending = Pending::None;
                match key.code {
                    KeyCode::Char('s') => self.git_stage_current_hunk(),
                    KeyCode::Char('r') => self.git_reset_current_hunk(),
                    _ => {}
                }
                return;
            }
            _ => {
                self.pending = Pending::None;
            }
        }

        if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('n') {
            self.multicursor_add_next_occurrence();
            return;
        }

        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('u') => self.half_page_scroll(false, true),
                KeyCode::Char('d') => self.half_page_scroll(true, true),
                KeyCode::Char('o') => self.buffer_prev(),
                KeyCode::Char('i') => self.buffer_next(),
                KeyCode::Char('c') => {
                    if self.active().cursors.is_multi() {
                        self.active_mut().cursors.collapse_to_primary();
                    } else {
                        self.multicursor_add_occurrence(true);
                    }
                }
                _ => {}
            }
            return;
        }

        // Leader key in visual mode
        if key.code == KeyCode::Char(self.config.leader) && key.modifiers.is_empty() {
            self.pending = Pending::Leader;
            return;
        }

        // Multicursor layer in visual mode
        if self.active().cursors.is_multi() {
            match key.code {
                KeyCode::Up => {
                    self.multicursor_add_vertical(-1);
                    return;
                }
                KeyCode::Down => {
                    self.multicursor_add_vertical(1);
                    return;
                }
                KeyCode::Left => {
                    self.active_mut().cursors.select_prev_primary();
                    return;
                }
                KeyCode::Right => {
                    self.active_mut().cursors.select_next_primary();
                    return;
                }
                _ => {}
            }
        }

        // Numeric count prefix in Visual mode (e.g. `v3w`, `V2j`)
        if key.modifiers.is_empty()
            && let KeyCode::Char(d @ '0'..='9') = key.code
            && (d != '0' || self.count.is_some())
        {
            let digit = (d as u8 - b'0') as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            return;
        }

        let has_explicit_count = self.count.is_some();
        let count = self.take_count();

        match key.code {
            KeyCode::Esc => {
                self.mode = Mode::Normal;
                self.active_mut().cursors.collapse_selections();
            }
            KeyCode::Char('v') => {
                if self.mode == Mode::Visual {
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                } else {
                    self.mode = Mode::Visual;
                }
            }
            KeyCode::Char('V') => {
                if self.mode == Mode::VisualLine {
                    self.mode = Mode::Normal;
                    self.active_mut().cursors.collapse_selections();
                } else {
                    self.mode = Mode::VisualLine;
                }
            }
            // Neovim `v_o` / `v_O`: swap anchor and head of visual selection!
            KeyCode::Char('o') | KeyCode::Char('O') => {
                for c in self.active_mut().cursors.cursors_mut() {
                    std::mem::swap(&mut c.anchor, &mut c.head);
                    c.sticky_col = None;
                }
            }
            KeyCode::PageUp => self.half_page_scroll(false, true),
            KeyCode::PageDown => self.half_page_scroll(true, true),
            KeyCode::Char('h') | KeyCode::Left => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_left(rope, c.head, count)
                });
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_right(rope, c.head, count, false)
                });
            }
            KeyCode::Char('j') | KeyCode::Down => {
                let wrap_w = self.active_wrap_width();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_visual_heads_keep_sticky(|rope, c| {
                    if is_oil {
                        Self::oil_move_down(rope, c.head, count, &mut c.sticky_col, false)
                    } else if let Some(w) = wrap_w {
                        motion::move_down_wrapped(rope, c.head, count, &mut c.sticky_col, w, false)
                    } else {
                        motion::move_down(rope, c.head, count, &mut c.sticky_col, false)
                    }
                });
            }
            KeyCode::Char('k') | KeyCode::Up => {
                let wrap_w = self.active_wrap_width();
                let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
                self.move_visual_heads_keep_sticky(|rope, c| {
                    if is_oil {
                        Self::oil_move_up(rope, c.head, count, &mut c.sticky_col, false)
                    } else if let Some(w) = wrap_w {
                        motion::move_up_wrapped(rope, c.head, count, &mut c.sticky_col, w, false)
                    } else {
                        motion::move_up(rope, c.head, count, &mut c.sticky_col, false)
                    }
                });
            }
            KeyCode::Char('w') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    if spider {
                        motion::spider_move_w(rope, c.head, count, opts)
                    } else {
                        motion::move_word_forward(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('W') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_word_forward(rope, c.head, count, true)
                });
            }
            KeyCode::Char('b') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    if spider {
                        motion::spider_move_b(rope, c.head, count, opts)
                    } else {
                        motion::move_word_backward(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('B') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_word_backward(rope, c.head, count, true)
                });
            }
            KeyCode::Char('e') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    if spider {
                        motion::spider_move_e(rope, c.head, count, opts)
                    } else {
                        motion::move_word_end(rope, c.head, count, false)
                    }
                });
            }
            KeyCode::Char('E') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_word_end(rope, c.head, count, true)
                });
            }
            KeyCode::Char('s') if self.config.surround.enabled => {
                self.pending = Pending::SurroundVisual { linewise: false };
            }
            KeyCode::Char('s') if self.config.hop.enabled => {
                self.pending = Pending::HopPrefix;
            }
            KeyCode::Char('{') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_paragraph(rope, c.head, false, count)
                });
            }
            KeyCode::Char('}') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::move_paragraph(rope, c.head, true, count)
                });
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
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line_ex(rope, c.head, ch, fwd, till, count, true)
                            .unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char(',') => {
                if let Some((ch, fwd, till)) = self.last_find_char {
                    self.move_visual_heads(|rope, c| {
                        motion::find_char_on_line_ex(rope, c.head, ch, !fwd, till, count, true)
                            .unwrap_or(c.head)
                    });
                }
            }
            KeyCode::Char('L') | KeyCode::Char('$') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_last_char(rope, l, false)
                });
            }
            KeyCode::Char('H') | KeyCode::Char('^') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_first_non_blank(rope, l)
                });
            }
            KeyCode::Char('0') => {
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    let l = rope.char_to_line(c.head.min(rope.len_chars()));
                    motion::line_start_char(rope, l)
                });
            }
            KeyCode::Char('I') if self.mode != Mode::VisualBlock => {
                self.multicursor_visual_insert(false)
            }
            KeyCode::Char('A') if self.mode != Mode::VisualBlock => {
                self.multicursor_visual_insert(true)
            }
            KeyCode::Char('M') => {
                self.start_multicursor_match();
            }
            KeyCode::Tab => self.jump_forward(),
            KeyCode::Char('G') => {
                let last = self.active().line_count().saturating_sub(1);
                let target = if has_explicit_count {
                    count.saturating_sub(1).min(last)
                } else {
                    last
                };
                self.move_visual_heads(|rope, c| {
                    c.sticky_col = None;
                    motion::line_first_non_blank(rope, target)
                });
            }
            KeyCode::Char('%') => {
                self.move_cursors_to_matching_bracket(true);
            }
            // Visual text objects `i` / `a`
            KeyCode::Char('i') => self.pending = Pending::VisualTextObj(true),
            KeyCode::Char('a') => self.pending = Pending::VisualTextObj(false),
            KeyCode::Char('g') => self.pending = Pending::G,
            KeyCode::Char('z') => self.pending = Pending::Z,
            KeyCode::Char(']') => self.pending = Pending::BracketNext,
            KeyCode::Char('[') => self.pending = Pending::BracketPrev,
            // Visual `p` -> paste WITHOUT overwriting unnamed register (keymaps.lua: `map('v', 'p', 'P')`)
            KeyCode::Char('p') | KeyCode::Char('P') => {
                self.visual_paste_no_yank();
            }
            // Visual-Block simultaneous multi-cursor `I` / `A`!
            KeyCode::Char('I') if self.mode == Mode::VisualBlock => {
                self.spawn_visual_block_cursors(false);
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('A') if self.mode == Mode::VisualBlock => {
                self.spawn_visual_block_cursors(true);
                self.active_mut().begin_undo_group();
                self.mode = Mode::Insert;
            }
            KeyCode::Char('J') => {
                self.visual_join_lines(true);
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
            KeyCode::Char('>') => {
                self.apply_visual_indent(true, count);
            }
            KeyCode::Char('<') => {
                self.apply_visual_indent(false, count);
            }
            KeyCode::Char('u') => {
                self.apply_visual_case(motion::CaseOp::Lower);
            }
            KeyCode::Char('U') => {
                self.apply_visual_case(motion::CaseOp::Upper);
            }
            KeyCode::Char('~') => {
                self.apply_visual_case(motion::CaseOp::Toggle);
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
        let target_col = if at_right_edge {
            c1.max(c2) + 1
        } else {
            c1.min(c2)
        };

        let mut cursors = Vec::new();
        for line in min_l..=max_l {
            let start = motion::line_start_char(&buf.rope, line);
            let eol = motion::line_last_char(&buf.rope, line, true);
            let pos = (start + target_col).min(eol);
            cursors.push(Cursor::point(pos));
        }
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
    }

    fn apply_visual_case(&mut self, case_op: motion::CaseOp) {
        let Some(visual_kind) = VisualKind::from_mode(self.mode) else {
            return;
        };
        let ranges = self.visual_selection_ranges(visual_kind);
        let is_single_block =
            visual_kind == VisualKind::Block && !self.active().cursors.is_multi();
        self.mode = Mode::Normal;
        if !ranges.is_empty() {
            let cursors = if is_single_block {
                vec![Cursor::point(ranges[0].0)]
            } else {
                ranges.iter().map(|&(s, _)| Cursor::point(s)).collect()
            };
            self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
        } else {
            self.active_mut().cursors.collapse_selections();
        }
        self.apply_case_ranges(case_op, ranges);
    }

    fn apply_case_ranges(&mut self, case_op: motion::CaseOp, ranges: Vec<(usize, usize)>) {
        if ranges.is_empty() || !self.guard_modifiable() {
            self.clamp_normal_cursors();
            return;
        }
        let changes: Vec<Change> = {
            let rope = &self.active().rope;
            let len = rope.len_chars();
            ranges
                .iter()
                .filter_map(|&(s, e)| {
                    let s = s.min(len);
                    let e = e.min(len);
                    if s >= e {
                        return None;
                    }
                    let orig = rope.slice(s..e).to_string();
                    let transformed = motion::transform_case(&orig, case_op);
                    if transformed != orig {
                        Some(Change::new(s, e, transformed))
                    } else {
                        None
                    }
                })
                .collect()
        };
        if !changes.is_empty() {
            if ranges.len() == self.active().cursors.len() {
                for (cursor, &(s, _)) in self
                    .active_mut()
                    .cursors
                    .cursors_mut()
                    .iter_mut()
                    .zip(&ranges)
                {
                    cursor.anchor = s;
                    cursor.head = s;
                    cursor.sticky_col = None;
                }
            }
            self.apply_tx(
                Transaction::from_changes(changes),
                case_op.label(),
                Assoc::Before,
            );
        }
        self.clamp_normal_cursors();
    }

    fn apply_visual_operator(&mut self, op: Operator) {
        if matches!(op, Operator::Indent | Operator::Outdent) {
            self.apply_visual_indent(op == Operator::Indent, 1);
            return;
        }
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
            if !yanked.ends_with('\n') {
                yanked.push('\n');
            }
            RegisterContent::linewise(yanked)
        } else {
            RegisterContent::charwise(yanked)
        };
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.register_write_yank(reg, content);
                self.trigger_yank_highlight(ranges);
                self.mode = Mode::Normal;
                // Neovim `v_y` places cursor at the start of the yanked selection
                for c in self.active_mut().cursors.cursors_mut() {
                    let s = c.range().0;
                    c.head = s;
                    c.anchor = s;
                    c.sticky_col = None;
                }
            }
            Operator::Delete | Operator::Change => {
                self.register_write_delete(reg, content);
                if op == Operator::Change {
                    self.active_mut().begin_undo_group();
                }
                let changes = ranges
                    .into_iter()
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                self.apply_tx(
                    Transaction::from_changes(changes),
                    "visual edit",
                    Assoc::Before,
                );
                self.active_mut().cursors.collapse_selections();
                self.mode = if op == Operator::Change {
                    Mode::Insert
                } else {
                    Mode::Normal
                };
                self.clamp_normal_cursors();
            }
            Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Case(_) => unreachable!(),
        }
    }

    fn apply_visual_indent(&mut self, indent: bool, shifts: usize) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let line_ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let (s, e) = c.range();
                let sl = buf.rope.char_to_line(s.min(len)).min(max_line);
                let el = buf.rope.char_to_line(e.min(len)).min(max_line);
                (sl, el.max(sl))
            })
            .collect();
        self.apply_indent_line_ranges(indent, line_ranges, shifts);
    }

    fn handle_operator_motion(&mut self, op: Operator, op_count: Option<usize>, key: KeyEvent) {
        // Support counts typed after the operator (e.g. `d2w`, `y3j`, `2d3w` -> 6dw)
        if key.modifiers.is_empty()
            && let KeyCode::Char(d @ '0'..='9') = key.code
            && (d != '0' || self.count.is_some())
        {
            let digit = (d as u8 - b'0') as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            return;
        }

        let motion_count = self.count.take();
        let has_explicit_count = op_count.is_some() || motion_count.is_some();
        let count = op_count
            .unwrap_or(1)
            .max(1)
            .saturating_mul(motion_count.unwrap_or(1).max(1));
        match key.code {
            // Built-in `nvim-surround` triggers (`ys`, `yS`, `ds`, `cs`, `cS`)
            KeyCode::Char('s')
                if self.config.surround.enabled
                    && matches!(op, Operator::Yank | Operator::Delete | Operator::Change) =>
            {
                match op {
                    Operator::Yank => {
                        self.pending = Pending::SurroundAddMotion { linewise: false };
                    }
                    Operator::Delete => {
                        self.pending = Pending::SurroundDelete;
                    }
                    Operator::Change => {
                        self.pending = Pending::SurroundChangeTarget { linewise: false };
                    }
                    Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Case(_) => unreachable!(),
                }
                return;
            }
            KeyCode::Char('S')
                if self.config.surround.enabled
                    && matches!(op, Operator::Yank | Operator::Change) =>
            {
                match op {
                    Operator::Yank => {
                        self.pending = Pending::SurroundAddMotion { linewise: true };
                    }
                    Operator::Change => {
                        self.pending = Pending::SurroundChangeTarget { linewise: true };
                    }
                    Operator::Delete | Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Case(_) => {
                        unreachable!()
                    }
                }
                return;
            }
            KeyCode::Char('i') => {
                self.pending = Pending::OperatorTextObj(op, true);
                return;
            }
            KeyCode::Char('a') => {
                self.pending = Pending::OperatorTextObj(op, false);
                return;
            }
            KeyCode::Char('g') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorG(op);
                return;
            }
            KeyCode::Char('f') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: true,
                    till: false,
                };
                return;
            }
            KeyCode::Char('F') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: false,
                    till: false,
                };
                return;
            }
            KeyCode::Char('t') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: true,
                    till: true,
                };
                return;
            }
            KeyCode::Char('T') => {
                if has_explicit_count {
                    self.count = Some(count);
                }
                self.pending = Pending::OperatorFindChar {
                    op,
                    forward: false,
                    till: true,
                };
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
            KeyCode::Char('c') if op == Operator::Comment => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Comment, count);
                return;
            }
            KeyCode::Char('y') if op == Operator::Yank => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Yank, count);
                return;
            }
            KeyCode::Char('>') if op == Operator::Indent => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Indent, count);
                return;
            }
            KeyCode::Char('<') if op == Operator::Outdent => {
                self.pending = Pending::None;
                self.apply_linewise_operator(Operator::Outdent, count);
                return;
            }
            KeyCode::Char('u') if op == Operator::Case(motion::CaseOp::Lower) => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            KeyCode::Char('U') if op == Operator::Case(motion::CaseOp::Upper) => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            KeyCode::Char('~') if op == Operator::Case(motion::CaseOp::Toggle) => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            // Linewise vertical motions: j, k, G, _, {, }
            KeyCode::Char('j') | KeyCode::Down => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count + 1);
                return;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.pending = Pending::None;
                let buf = self.active();
                let total_lines = buf.rope.len_lines();
                let len = buf.rope.len_chars();
                let line_ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let cur = buf.rope.char_to_line(c.head.min(len));
                        let sl = cur.saturating_sub(count);
                        (sl, cur.min(total_lines.saturating_sub(1)))
                    })
                    .collect();
                self.apply_linewise_line_ranges(op, line_ranges);
                return;
            }
            KeyCode::Tab => self.jump_forward(),
            KeyCode::Char('G') => {
                self.pending = Pending::None;
                let buf = self.active();
                let last_line = buf.rope.len_lines().saturating_sub(1);
                let target = if has_explicit_count {
                    count.saturating_sub(1).min(last_line)
                } else {
                    last_line
                };
                let len = buf.rope.len_chars();
                let line_ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let cur = buf.rope.char_to_line(c.head.min(len));
                        (cur.min(target), cur.max(target))
                    })
                    .collect();
                self.apply_linewise_line_ranges(op, line_ranges);
                return;
            }
            KeyCode::Char('_') => {
                self.pending = Pending::None;
                self.apply_linewise_operator(op, count);
                return;
            }
            _ => {
                self.pending = Pending::None;
            }
        }

        let buf = self.active();
        let len = buf.rope.len_chars();
        let is_change = op == Operator::Change;
        let mut ranges = Vec::new();
        for c in buf.cursors.cursors() {
            let start = c.head.min(len);
            let (rs, re) = match key.code {
                KeyCode::Char('h') | KeyCode::Left => {
                    let target = motion::move_left(&buf.rope, start, count);
                    (target, start)
                }
                KeyCode::Char('l') | KeyCode::Right => {
                    let l = buf.rope.char_to_line(start);
                    let eol = motion::line_last_char(&buf.rope, l, true);
                    (start, (start + count).min(eol))
                }
                KeyCode::Char('w') => {
                    let end = if self.config.spider.enabled {
                        motion::spider_operator_w_end(
                            &buf.rope,
                            start,
                            count,
                            is_change,
                            self.config.spider.to_options(),
                        )
                    } else {
                        motion::move_word_forward_operator(
                            &buf.rope, start, count, false, is_change,
                        )
                    };
                    (start, end)
                }
                KeyCode::Char('W') => {
                    let end = motion::move_word_forward_operator(
                        &buf.rope, start, count, true, is_change,
                    );
                    (start, end)
                }
                KeyCode::Char('e') => {
                    let end = if self.config.spider.enabled {
                        (motion::spider_move_e(
                            &buf.rope,
                            start,
                            count,
                            self.config.spider.to_options(),
                        ) + 1)
                            .min(len)
                    } else {
                        (motion::move_word_end(&buf.rope, start, count, false) + 1).min(len)
                    };
                    (start, end)
                }
                KeyCode::Char('E') => {
                    let end = (motion::move_word_end(&buf.rope, start, count, true) + 1).min(len);
                    (start, end)
                }
                KeyCode::Char('b') => {
                    let target = if self.config.spider.enabled {
                        motion::spider_move_b(
                            &buf.rope,
                            start,
                            count,
                            self.config.spider.to_options(),
                        )
                    } else {
                        motion::move_word_backward(&buf.rope, start, count, false)
                    };
                    (target, start)
                }
                KeyCode::Char('B') => {
                    let target = motion::move_word_backward(&buf.rope, start, count, true);
                    (target, start)
                }
                KeyCode::Char('L') | KeyCode::Char('$') => {
                    let l = buf.rope.char_to_line(start);
                    let eol = motion::line_last_char(&buf.rope, l, true);
                    (start, eol)
                }
                KeyCode::Char('H') | KeyCode::Char('^') => {
                    let l = buf.rope.char_to_line(start);
                    let target = motion::line_first_non_blank(&buf.rope, l);
                    if start <= target {
                        (start, target)
                    } else {
                        (target, start)
                    }
                }
                KeyCode::Char('0') => {
                    let l = buf.rope.char_to_line(start);
                    let target = motion::line_start_char(&buf.rope, l);
                    (target, start)
                }
                KeyCode::Char('{') => {
                    let target = motion::move_paragraph(&buf.rope, start, false, count);
                    (target, start)
                }
                KeyCode::Char('}') => {
                    let target = motion::move_paragraph(&buf.rope, start, true, count);
                    (start, target)
                }
                KeyCode::Char('%') => match self.match_bracket_in_active_buffer(start) {
                    Some(p) if p >= start => (start, (p + 1).min(len)),
                    Some(p) => (p, (start + 1).min(len)),
                    None => (start, start),
                },
                _ => (start, start),
            };
            if rs < re {
                ranges.push((rs, re));
            }
        }
        self.apply_operator_ranges(op, ranges, false);
    }

    fn handle_operator_g_motion(&mut self, op: Operator, key: KeyEvent) {
        let count = self.take_count();
        let buf = self.active();
        let len = buf.rope.len_chars();
        match key.code {
            KeyCode::Char('g') => {
                let last_line = buf.rope.len_lines().saturating_sub(1);
                let target = count.saturating_sub(1).min(last_line);
                let line_ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let cur = buf.rope.char_to_line(c.head.min(len));
                        (cur.min(target), cur.max(target))
                    })
                    .collect();
                self.apply_linewise_line_ranges(op, line_ranges);
            }
            KeyCode::Char('e') => {
                let spider = self.config.spider.enabled;
                let opts = self.config.spider.to_options();
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let target = if spider {
                            motion::spider_move_ge(&buf.rope, start, count, opts)
                        } else {
                            motion::move_word_end_backward(&buf.rope, start, count, false)
                        };
                        if target <= start {
                            Some((target, (start + 1).min(len)))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            KeyCode::Char('E') => {
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let target = motion::move_word_end_backward(&buf.rope, start, count, true);
                        if target <= start {
                            Some((target, (start + 1).min(len)))
                        } else {
                            None
                        }
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            KeyCode::Char('m') => {
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let target = self.match_bracket_in_active_buffer(start)?;
                        let (rs, re) = if target >= start {
                            (start, (target + 1).min(len))
                        } else {
                            (target, (start + 1).min(len))
                        };
                        (rs < re).then_some((rs, re))
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            KeyCode::Char('_') => {
                let ranges = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let l = buf.rope.char_to_line(start);
                        let target = motion::line_last_non_blank(&buf.rope, l);
                        let (rs, re) = if start <= target {
                            (start, (target + 1).min(len))
                        } else {
                            (target, (start + 1).min(len))
                        };
                        (rs < re).then_some((rs, re))
                    })
                    .collect();
                self.apply_operator_ranges(op, ranges, false);
            }
            _ => {}
        }
    }

    fn apply_operator_find_char(
        &mut self,
        op: Operator,
        target: char,
        forward: bool,
        till: bool,
        count: usize,
    ) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let ranges = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let start = c.head.min(len);
                let found =
                    motion::find_char_on_line(&buf.rope, start, target, forward, till, count)?;
                let (rs, re) = if forward {
                    (start, (found + 1).min(len))
                } else {
                    (found, start)
                };
                (rs < re).then_some((rs, re))
            })
            .collect();
        self.apply_operator_ranges(op, ranges, false);
    }

    fn apply_operator_text_object(&mut self, op: Operator, inner: bool, obj: char) {
        if obj == 'p' {
            let buf = self.active();
            let line_ranges: Vec<(usize, usize)> = buf
                .cursors
                .cursors()
                .iter()
                .filter_map(|c| motion::paragraph_line_range(&buf.rope, c.head, inner))
                .collect();
            self.apply_linewise_line_ranges(op, line_ranges);
            return;
        }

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
                    let (sb, eb) =
                        st.text_object_at(&buf.rope, &self.syntax_registry, byte_pos, cap)?;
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

    fn apply_operator_to_eol(&mut self, op: Operator, count: usize) {
        let buf = self.active();
        let max_line = buf.line_count().saturating_sub(1);
        let ranges = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let l = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                let target_line = (l + count.saturating_sub(1)).min(max_line);
                let eol = motion::line_last_char(&buf.rope, target_line, true);
                if c.head < eol {
                    Some((c.head, eol))
                } else {
                    None
                }
            })
            .collect();
        self.apply_operator_ranges(op, ranges, false);
    }

    // ========================================================================
    // `nvim-surround` operations (`ys`/`yss`/`yS`/`ySS`, `ds`, `cs`/`cS`, visual `s`/`gS`, insert `<C-g>s`/`<C-g>S`)
    // ========================================================================

    fn compute_text_object_ranges(&mut self, inner: bool, obj: char) -> Vec<(usize, usize)> {
        let id = self.active_buffer;
        let buf = &self.buffers[&id];
        let mut ranges = Vec::new();
        for c in buf.cursors.cursors() {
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
                    let (sb, eb) =
                        st.text_object_at(&buf.rope, &self.syntax_registry, byte_pos, cap)?;
                    Some((buf.rope.byte_to_char(sb), buf.rope.byte_to_char(eb)))
                })
            } else {
                motion::text_object_range(&buf.rope, c.head, inner, obj)
            };
            if let Some((s, e)) = range
                && s < e
            {
                ranges.push((s, e));
            }
        }
        ranges
    }

    fn surround_current_line_ranges(&self) -> Vec<(usize, usize)> {
        let buf = self.active();
        let len = buf.rope.len_chars();
        buf.cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let l = buf.rope.char_to_line(c.head.min(len));
                let s = motion::line_first_non_blank(&buf.rope, l);
                let e = motion::line_last_char(&buf.rope, l, true);
                (s <= e).then_some((s, e))
            })
            .collect()
    }

    fn handle_surround_add_motion(&mut self, key: KeyEvent, linewise: bool) {
        if key.modifiers.is_empty()
            && let KeyCode::Char(d @ '0'..='9') = key.code
            && (d != '0' || self.count.is_some())
        {
            let digit = (d as u8 - b'0') as usize;
            self.count = Some(
                self.count
                    .unwrap_or(0)
                    .saturating_mul(10)
                    .saturating_add(digit),
            );
            return;
        }
        let count = self.take_count();
        match key.code {
            KeyCode::Esc => {
                self.pending = Pending::None;
            }
            KeyCode::Char('s') if !linewise => {
                let ranges = self.surround_current_line_ranges();
                self.pending = Pending::SurroundAddChar { ranges, linewise };
            }
            KeyCode::Char('S') if linewise => {
                let ranges = self.surround_current_line_ranges();
                self.pending = Pending::SurroundAddChar { ranges, linewise };
            }
            KeyCode::Char('i') => {
                self.pending = Pending::SurroundAddTextObj {
                    inner: true,
                    linewise,
                };
            }
            KeyCode::Char('a') => {
                self.pending = Pending::SurroundAddTextObj {
                    inner: false,
                    linewise,
                };
            }
            other => {
                self.pending = Pending::None;
                let spider = self.config.spider.enabled;
                let spider_opts = self.config.spider.to_options();
                let buf = self.active();
                let len = buf.rope.len_chars();
                let ranges: Vec<(usize, usize)> = buf
                    .cursors
                    .cursors()
                    .iter()
                    .filter_map(|c| {
                        let start = c.head.min(len);
                        let (rs, re) = match other {
                            KeyCode::Char('w') => {
                                let end = if spider {
                                    motion::spider_move_e(&buf.rope, start, count, spider_opts) + 1
                                } else {
                                    // `ysw` surrounds the word without trailing whitespace (like nvim-surround)
                                    let next_w =
                                        motion::move_word_forward(&buf.rope, start, count, false);
                                    let mut e = next_w;
                                    while e > start
                                        && buf.rope.char(e - 1).is_whitespace()
                                        && buf.rope.char(e - 1) != '\n'
                                    {
                                        e -= 1;
                                    }
                                    e
                                };
                                (start, end.min(len))
                            }
                            KeyCode::Char('W') => {
                                let next_w =
                                    motion::move_word_forward(&buf.rope, start, count, true);
                                let mut e = next_w;
                                while e > start
                                    && buf.rope.char(e - 1).is_whitespace()
                                    && buf.rope.char(e - 1) != '\n'
                                {
                                    e -= 1;
                                }
                                (start, e.min(len))
                            }
                            KeyCode::Char('e') => {
                                let e = if spider {
                                    motion::spider_move_e(&buf.rope, start, count, spider_opts)
                                } else {
                                    motion::move_word_end(&buf.rope, start, count, false)
                                };
                                (start, (e + 1).min(len))
                            }
                            KeyCode::Char('E') => {
                                let e = motion::move_word_end(&buf.rope, start, count, true);
                                (start, (e + 1).min(len))
                            }
                            KeyCode::Char('b') => {
                                let s = if spider {
                                    motion::spider_move_b(&buf.rope, start, count, spider_opts)
                                } else {
                                    motion::move_word_backward(&buf.rope, start, count, false)
                                };
                                (s, start)
                            }
                            KeyCode::Char('B') => {
                                let s = motion::move_word_backward(&buf.rope, start, count, true);
                                (s, start)
                            }
                            KeyCode::Char('$') | KeyCode::Char('L') => {
                                let l = buf.rope.char_to_line(start);
                                (start, motion::line_last_char(&buf.rope, l, true))
                            }
                            KeyCode::Char('0') => {
                                let l = buf.rope.char_to_line(start);
                                (motion::line_start_char(&buf.rope, l), start)
                            }
                            KeyCode::Char('^') | KeyCode::Char('H') => {
                                let l = buf.rope.char_to_line(start);
                                let s = motion::line_first_non_blank(&buf.rope, l);
                                if s <= start { (s, start) } else { (start, s) }
                            }
                            KeyCode::Char('l') => {
                                let l = buf.rope.char_to_line(start);
                                let eol = motion::line_last_char(&buf.rope, l, true);
                                (start, (start + count).min(eol))
                            }
                            KeyCode::Char('h') => {
                                let l = buf.rope.char_to_line(start);
                                let sol = motion::line_start_char(&buf.rope, l);
                                (start.saturating_sub(count).max(sol), start)
                            }
                            KeyCode::Char('%') => {
                                let m = self.match_bracket_in_active_buffer(start)?;
                                if m >= start {
                                    (start, (m + 1).min(len))
                                } else {
                                    (m, (start + 1).min(len))
                                }
                            }
                            _ => return None,
                        };
                        (rs <= re).then_some((rs, re))
                    })
                    .collect();
                if !ranges.is_empty() {
                    self.pending = Pending::SurroundAddChar { ranges, linewise };
                }
            }
        }
    }

    fn line_indent_at(&self, char_pos: usize) -> String {
        let rope = &self.active().rope;
        let l = rope.char_to_line(char_pos.min(rope.len_chars()));
        let slice = rope.line(l);
        slice
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect()
    }

    fn apply_surround_add(&mut self, ranges: Vec<(usize, usize)>, ch: char, linewise: bool) {
        if ranges.is_empty() {
            return;
        }
        let (left, right) = vee_core::surround::pair_for_add(ch);
        let mut changes = Vec::with_capacity(ranges.len() * 2);
        for (s, e) in ranges {
            if linewise {
                let indent = self.line_indent_at(s);
                changes.push(Change::insert(s, format!("{left}\n{indent}")));
                changes.push(Change::insert(e, format!("\n{indent}{right}")));
            } else {
                changes.push(Change::insert(s, left.clone()));
                changes.push(Change::insert(e, right.clone()));
            }
        }
        self.apply_tx(
            Transaction::from_changes(changes),
            "surround add",
            Assoc::Before,
        );
        self.clamp_normal_cursors();
    }

    fn apply_surround_delete(&mut self, target: char) {
        let aliases = self.config.surround.char_aliases();
        let buf = self.active();
        let mut changes = Vec::new();
        let mut new_heads = Vec::new();
        let mut shift: isize = 0;

        for c in buf.cursors.cursors() {
            if let Some(span) =
                vee_core::surround::find_surrounding_pair(&buf.rope, c.head, target, &aliases)
            {
                let open_len = span.open_end.saturating_sub(span.open_start);
                let close_len = span.close_end.saturating_sub(span.close_start);
                let target_head = (span.open_start as isize + shift).max(0) as usize;
                new_heads.push(target_head);
                shift -= (open_len + close_len) as isize;
                changes.push(Change::delete(span.open_start, span.open_end));
                changes.push(Change::delete(span.close_start, span.close_end));
            }
        }
        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "surround delete",
                Assoc::Before,
            );
            let buf = self.active_mut();
            let len = buf.rope.len_chars();
            if new_heads.len() == buf.cursors.cursors().len() {
                for (c, pos) in buf.cursors.cursors_mut().iter_mut().zip(new_heads) {
                    let p = pos.min(len.saturating_sub(1));
                    c.head = p;
                    c.anchor = p;
                    c.sticky_col = None;
                }
            }
            self.clamp_normal_cursors();
        }
    }

    fn find_surround_spans(&self, target: char) -> Vec<vee_core::surround::SurroundSpan> {
        let aliases = self.config.surround.char_aliases();
        self.active()
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                vee_core::surround::find_surrounding_pair(
                    &self.active().rope,
                    c.head,
                    target,
                    &aliases,
                )
            })
            .collect()
    }

    fn apply_surround_change(
        &mut self,
        spans: Vec<vee_core::surround::SurroundSpan>,
        repl: char,
        linewise: bool,
    ) {
        if spans.is_empty() {
            return;
        }
        let (new_left, new_right) = vee_core::surround::pair_for_add(repl);
        let mut changes = Vec::with_capacity(spans.len() * 2);
        for span in spans {
            if linewise {
                let indent = self.line_indent_at(span.open_start);
                changes.push(Change::new(
                    span.open_start,
                    span.open_end,
                    format!("{new_left}\n{indent}"),
                ));
                changes.push(Change::new(
                    span.close_start,
                    span.close_end,
                    format!("\n{indent}{new_right}"),
                ));
            } else {
                changes.push(Change::new(
                    span.open_start,
                    span.open_end,
                    new_left.clone(),
                ));
                changes.push(Change::new(
                    span.close_start,
                    span.close_end,
                    new_right.clone(),
                ));
            }
        }
        self.apply_tx(
            Transaction::from_changes(changes),
            "surround change",
            Assoc::Before,
        );
        self.clamp_normal_cursors();
    }

    fn apply_surround_visual(&mut self, ch: char, linewise: bool) {
        let was_visual_line = self.mode == Mode::VisualLine;
        let buf = self.active();
        let len = buf.rope.len_chars();
        let ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let (s, e) = c.range();
                if was_visual_line {
                    let sl = buf.rope.char_to_line(s.min(len));
                    let el = buf.rope.char_to_line(e.min(len));
                    let rs = motion::line_first_non_blank(&buf.rope, sl);
                    let re = motion::line_last_char(&buf.rope, el, true);
                    (rs <= re).then_some((rs, re))
                } else {
                    let rs = s.min(len);
                    let re = (e + 1).min(len);
                    (rs <= re).then_some((rs, re))
                }
            })
            .collect();

        self.mode = Mode::Normal;
        for c in self.active_mut().cursors.cursors_mut() {
            let s = c.range().0;
            c.head = s;
            c.anchor = s;
            c.sticky_col = None;
        }
        self.apply_surround_add(ranges, ch, linewise || was_visual_line);
    }

    fn apply_surround_insert(&mut self, ch: char, linewise: bool) {
        let (left, right) = vee_core::surround::pair_for_add(ch);
        let positions: Vec<usize> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| c.head)
            .collect();
        let mut changes = Vec::with_capacity(positions.len());
        let mut new_heads = Vec::with_capacity(positions.len());
        let mut shift = 0usize;
        for pos in positions {
            let (inserted, cursor_offset) = if linewise {
                let indent = self.line_indent_at(pos);
                let text = format!("{left}\n{indent}\n{indent}{right}");
                let off = left.chars().count() + 1 + indent.chars().count();
                (text, off)
            } else {
                let text = format!("{left}{right}");
                let off = left.chars().count();
                (text, off)
            };
            let ins_len = inserted.chars().count();
            new_heads.push(pos + shift + cursor_offset);
            shift += ins_len;
            changes.push(Change::insert(pos, inserted));
        }
        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "surround insert",
                Assoc::After,
            );
            let buf = self.active_mut();
            for (c, head) in buf.cursors.cursors_mut().iter_mut().zip(new_heads) {
                c.head = head;
                c.anchor = head;
                c.sticky_col = None;
            }
        }
    }

    fn apply_linewise_operator(&mut self, op: Operator, count: usize) {
        let buf = self.active();
        let total_lines = buf.line_count();
        let len = buf.rope.len_chars();
        let line_ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let sl = buf.rope.char_to_line(c.head.min(len));
                let el = (sl + count - 1).min(total_lines.saturating_sub(1));
                (sl, el)
            })
            .collect();
        self.apply_linewise_line_ranges(op, line_ranges);
    }

    fn apply_linewise_line_ranges(&mut self, op: Operator, line_ranges: Vec<(usize, usize)>) {
        if line_ranges.is_empty() {
            return;
        }
        if matches!(op, Operator::Indent | Operator::Outdent) {
            self.apply_indent_line_ranges(op == Operator::Indent, line_ranges, 1);
            return;
        }
        if op == Operator::Comment {
            self.apply_comment_line_ranges(line_ranges);
            return;
        }
        if let Operator::Case(case_op) = op {
            let ranges: Vec<(usize, usize)> = {
                let rope = &self.active().rope;
                line_ranges
                    .into_iter()
                    .map(|(sl, el)| {
                        let start = rope.line_to_char(sl);
                        let end = motion::line_last_char(rope, el, true);
                        (start, end)
                    })
                    .collect()
            };
            self.apply_case_ranges(case_op, ranges);
            return;
        }
        let buf = self.active();
        let total_lines = buf.rope.len_lines();
        let len = buf.rope.len_chars();
        let mut yanked = String::new();
        let mut delete_ranges = Vec::new();
        let mut yank_ranges = Vec::new();

        for (sl, el) in line_ranges {
            let line_start = buf.rope.line_to_char(sl);
            let line_end_excl_nl = motion::line_last_char(&buf.rope, el, true);
            let slice_end = if el + 1 < total_lines {
                buf.rope.line_to_char(el + 1)
            } else {
                len
            };
            yank_ranges.push((line_start, slice_end));

            // Neovim linewise yank/delete register ALWAYS ends with `\n`
            let mut chunk = buf.rope.slice(line_start..slice_end).to_string();
            if !chunk.ends_with('\n') {
                chunk.push('\n');
            }
            yanked.push_str(&chunk);

            match op {
                Operator::Yank => {}
                Operator::Change => {
                    delete_ranges.push((line_start, line_end_excl_nl));
                }
                Operator::Delete => {
                    if el + 1 < total_lines {
                        delete_ranges.push((line_start, slice_end));
                    } else if sl > 0 {
                        // Deleting the last line(s) of a buffer without a trailing newline:
                        // remove the preceding `\n` too so no empty trailing line remains.
                        delete_ranges.push((line_start.saturating_sub(1), slice_end));
                    } else {
                        delete_ranges.push((line_start, slice_end));
                    }
                }
                Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Case(_) => unreachable!(),
            }
        }

        let content = RegisterContent::linewise(yanked);
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.register_write_yank(reg, content);
                self.trigger_yank_highlight(yank_ranges);
                self.status_message = "Yanked".into();
            }
            Operator::Delete => {
                self.register_write_delete(reg, content);
                let changes: Vec<Change> = delete_ranges
                    .into_iter()
                    .filter(|(s, e)| s < e)
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                if !changes.is_empty() {
                    self.apply_tx(Transaction::from_changes(changes), "delete", Assoc::Before);
                }
                // Neovim places cursor on first non-blank of the resulting current line
                self.move_all_cursors(|rope, c| {
                    c.sticky_col = None;
                    let max_line = motion::effective_line_count(rope).saturating_sub(1);
                    let l = rope
                        .char_to_line(c.head.min(rope.len_chars()))
                        .min(max_line);
                    motion::line_first_non_blank(rope, l)
                });
            }
            Operator::Change => {
                self.register_write_delete(reg, content);
                self.active_mut().begin_undo_group();
                let changes: Vec<Change> = delete_ranges
                    .into_iter()
                    .filter(|(s, e)| s < e)
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                if !changes.is_empty() {
                    self.apply_tx(Transaction::from_changes(changes), "change", Assoc::Before);
                }
                self.mode = Mode::Insert;
            }
            Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Case(_) => unreachable!(),
        }
    }

    fn apply_visual_comment(&mut self) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let line_ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let (s, e) = c.range();
                let sl = buf.rope.char_to_line(s.min(len)).min(max_line);
                let el = buf.rope.char_to_line(e.min(len)).min(max_line);
                (sl, el.max(sl))
            })
            .collect();
        self.apply_comment_line_ranges(line_ranges);
    }

    fn comment_tokens_for_language(lang: Option<&str>) -> Option<(&'static str, &'static str)> {
        match lang? {
            "rust" | "c" | "c3" | "cpp" | "go" | "javascript" | "typescript" | "tsx" | "gleam"
            | "odin" | "zig" | "typst" | "json" => Some(("//", "")),
            "python" | "bash" | "yaml" | "toml" | "elixir" | "nu" | "caddy" => Some(("#", "")),
            "lua" | "sql" => Some(("--", "")),
            "vim" => Some(("\"", "")),
            "html" | "svelte" | "markdown" => Some(("<!--", "-->")),
            "css" => Some(("/*", "*/")),
            _ => None,
        }
    }

    fn apply_comment_line_ranges(&mut self, line_ranges: Vec<(usize, usize)>) {
        if line_ranges.is_empty() {
            return;
        }
        if self.active().readonly {
            self.status_message = "Buffer is readonly".into();
            return;
        }
        let Some((prefix, suffix)) =
            Self::comment_tokens_for_language(self.active().language.as_deref())
        else {
            self.status_message = "No comment string for buffer language".into();
            return;
        };

        let buf = self.active();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let mut lines: Vec<usize> = Vec::new();
        for (sl, el) in line_ranges {
            let s = sl.min(max_line);
            let e = el.min(max_line);
            for line_idx in s..=e {
                lines.push(line_idx);
            }
        }
        lines.sort_unstable();
        lines.dedup();

        let non_blank: Vec<usize> = lines
            .iter()
            .copied()
            .filter(|&l| {
                !buf.rope
                    .line(l)
                    .to_string()
                    .trim_matches(&[' ', '\t', '\r', '\n'][..])
                    .is_empty()
            })
            .collect();
        let target_lines = if non_blank.is_empty() {
            lines
        } else {
            non_blank
        };

        let first_line = target_lines.first().copied();
        let all_commented = target_lines.iter().all(|&l| {
            let raw = buf.rope.line(l).to_string();
            let trimmed = raw.trim_matches(&[' ', '\t', '\r', '\n'][..]);
            trimmed.starts_with(prefix) && (suffix.is_empty() || trimmed.ends_with(suffix))
        });

        let mut changes = Vec::new();
        if all_commented {
            for l in target_lines {
                let raw = buf.rope.line(l).to_string();
                let line_start = buf.rope.line_to_char(l);
                let lead_chars = raw.chars().take_while(|c| *c == ' ' || *c == '\t').count();
                let lead_bytes: usize = raw.chars().take(lead_chars).map(char::len_utf8).sum();
                let after_lead = &raw[lead_bytes..];
                let mut remove_prefix_chars = prefix.chars().count();
                if after_lead[prefix.len()..].starts_with(' ') {
                    remove_prefix_chars += 1;
                }
                changes.push(Change::delete(
                    line_start + lead_chars,
                    line_start + lead_chars + remove_prefix_chars,
                ));
                if !suffix.is_empty() {
                    let line_no_nl = raw.trim_end_matches(&['\r', '\n'][..]);
                    let trimmed_end = line_no_nl.trim_end_matches(&[' ', '\t'][..]);
                    if let Some(before_suffix) = trimmed_end.strip_suffix(suffix) {
                        let mut del_start_chars = before_suffix.chars().count();
                        let del_end_chars = trimmed_end.chars().count();
                        if before_suffix.ends_with(' ')
                            && del_start_chars > lead_chars + remove_prefix_chars
                        {
                            del_start_chars -= 1;
                        }
                        changes.push(Change::delete(
                            line_start + del_start_chars,
                            line_start + del_end_chars,
                        ));
                    }
                }
            }
        } else {
            let min_indent = target_lines
                .iter()
                .map(|&l| {
                    buf.rope
                        .line(l)
                        .chars()
                        .take_while(|c| *c == ' ' || *c == '\t')
                        .count()
                })
                .min()
                .unwrap_or(0);
            for l in target_lines {
                let line_start = buf.rope.line_to_char(l);
                let line_end = motion::line_last_char(&buf.rope, l, true);
                let ins_col = (line_start + min_indent).min(line_end);
                let ins_prefix = if ins_col == line_end && suffix.is_empty() {
                    prefix.to_string()
                } else {
                    format!("{prefix} ")
                };
                changes.push(Change::insert(ins_col, ins_prefix));
                if !suffix.is_empty() {
                    changes.push(Change::insert(line_end, format!(" {suffix}")));
                }
            }
        }

        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                if all_commented {
                    "uncomment"
                } else {
                    "comment"
                },
                Assoc::After,
            );
        }
        let was_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        self.mode = Mode::Normal;
        self.active_mut().cursors.collapse_selections();
        if was_visual && let Some(fl) = first_line {
            let buf = self.active_mut();
            let pos = motion::line_first_non_blank(&buf.rope, fl);
            let c = buf.cursors.primary_mut();
            c.head = pos;
            c.anchor = pos;
            c.sticky_col = None;
        }
        self.clamp_normal_cursors();
    }

    fn apply_indent_line_ranges(
        &mut self,
        indent: bool,
        line_ranges: Vec<(usize, usize)>,
        shifts: usize,
    ) {
        if line_ranges.is_empty() {
            return;
        }
        let shifts = shifts.max(1);
        let buf = self.active();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let indent_unit = crate::autopairs::detect_indent_unit(&buf.rope, self.config.tab_size);
        let shiftwidth = if indent_unit == "\t" {
            self.config.tab_size.max(1)
        } else {
            indent_unit.len().max(1)
        };

        let first_lines: Vec<usize> = line_ranges
            .iter()
            .map(|&(sl, _)| sl.min(max_line))
            .collect();
        let mut lines: Vec<usize> = Vec::new();
        for (sl, el) in line_ranges {
            let s = sl.min(max_line);
            let e = el.min(max_line);
            for line_idx in s..=e {
                lines.push(line_idx);
            }
        }
        lines.sort_unstable();
        lines.dedup();

        let insert_str = if indent {
            indent_unit.repeat(shifts)
        } else {
            String::new()
        };

        let mut changes = Vec::new();
        for line_idx in lines {
            let line_start = buf.rope.line_to_char(line_idx);
            if indent {
                // Neovim `>` does not indent completely empty lines
                if motion::line_last_char(&buf.rope, line_idx, true) == line_start {
                    continue;
                }
                changes.push(Change::insert(line_start, insert_str.clone()));
            } else {
                let line_slice = buf.rope.line(line_idx);
                let mut del_chars = 0usize;
                let mut it = line_slice.chars().peekable();
                for _ in 0..shifts {
                    match it.peek().copied() {
                        Some('\t') => {
                            it.next();
                            del_chars += 1;
                        }
                        Some(' ') => {
                            let mut removed = 0usize;
                            while removed < shiftwidth && it.peek().copied() == Some(' ') {
                                it.next();
                                removed += 1;
                                del_chars += 1;
                            }
                        }
                        _ => break,
                    }
                }
                if del_chars > 0 {
                    changes.push(Change::delete(line_start, line_start + del_chars));
                }
            }
        }

        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                if indent { "indent" } else { "outdent" },
                Assoc::After,
            );
        }

        self.mode = Mode::Normal;
        let buf = self.active_mut();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        for (idx, c) in buf.cursors.cursors_mut().iter_mut().enumerate() {
            let target_line = first_lines
                .get(idx)
                .copied()
                .or_else(|| first_lines.first().copied())
                .unwrap_or(0)
                .min(max_line);
            let pos = motion::line_first_non_blank(&buf.rope, target_line);
            c.head = pos;
            c.anchor = pos;
            c.sticky_col = None;
        }
    }

    fn trigger_yank_highlight(&mut self, ranges: Vec<(usize, usize)>) {
        if !self.config.highlight_yank || ranges.is_empty() {
            return;
        }
        let dur = std::time::Duration::from_millis(self.config.highlight_yank_timeout_ms);
        self.yank_highlight = Some((self.active_buffer, ranges, std::time::Instant::now() + dur));
    }

    fn apply_operator_ranges(
        &mut self,
        op: Operator,
        mut ranges: Vec<(usize, usize)>,
        linewise: bool,
    ) {
        if !linewise && Self::has_concealed_id_prefix(&self.active().kind) {
            let rope = &self.active().rope;
            let len = rope.len_chars();
            ranges = ranges
                .into_iter()
                .filter_map(|(s, e)| {
                    let s_line = rope.char_to_line(s.min(len));
                    let min_s = rope.line_to_char(s_line) + Self::oil_line_prefix_len(rope, s_line);
                    let clamped_s = s.max(min_s);
                    (clamped_s < e).then_some((clamped_s, e))
                })
                .collect();
        }
        if ranges.is_empty() {
            return;
        }
        if let Operator::Case(case_op) = op {
            self.apply_case_ranges(case_op, ranges);
            return;
        }
        if matches!(op, Operator::Indent | Operator::Outdent | Operator::Comment) {
            let rope = &self.active().rope;
            let len = rope.len_chars();
            let max_line = motion::effective_line_count(rope).saturating_sub(1);
            let line_ranges: Vec<(usize, usize)> = ranges
                .into_iter()
                .map(|(s, e)| {
                    let sl = rope.char_to_line(s.min(len)).min(max_line);
                    let end_pos = if e > s && e <= len && rope.char(e - 1) == '\n' {
                        e - 1
                    } else {
                        e.min(len)
                    };
                    let el = rope.char_to_line(end_pos).min(max_line);
                    (sl, el.max(sl))
                })
                .collect();
            if op == Operator::Comment {
                self.apply_comment_line_ranges(line_ranges);
            } else {
                self.apply_indent_line_ranges(op == Operator::Indent, line_ranges, 1);
            }
            return;
        }
        let mut yanked: String = ranges
            .iter()
            .map(|&(s, e)| self.active().rope.slice(s..e).to_string())
            .collect();
        if linewise && !yanked.ends_with('\n') {
            yanked.push('\n');
        }
        let content = if linewise {
            RegisterContent::linewise(yanked)
        } else {
            RegisterContent::charwise(yanked)
        };
        let reg = self.active_register.take();
        match op {
            Operator::Yank => {
                self.register_write_yank(reg, content);
                self.trigger_yank_highlight(ranges);
                self.status_message = "Yanked".into();
            }
            Operator::Delete => {
                self.register_write_delete(reg, content);
                let changes = ranges
                    .into_iter()
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "delete", Assoc::Before);
                self.clamp_normal_cursors();
            }
            Operator::Change => {
                self.register_write_delete(reg, content);
                self.active_mut().begin_undo_group();
                let changes = ranges
                    .into_iter()
                    .map(|(s, e)| Change::delete(s, e))
                    .collect();
                self.apply_tx(Transaction::from_changes(changes), "change", Assoc::Before);
                self.mode = Mode::Insert;
            }
            Operator::Indent | Operator::Outdent | Operator::Comment | Operator::Case(_) => unreachable!(),
        }
    }

    /// Clamps normal-mode cursors so they never rest on a `\n` or past the last char of a non-empty line.
    fn clamp_normal_cursors(&mut self) {
        if self.mode != Mode::Normal {
            return;
        }
        let buf = self.active_mut();
        let len = buf.rope.len_chars();
        let max_line = motion::effective_line_count(&buf.rope).saturating_sub(1);
        let mut changed = false;
        for c in buf.cursors.cursors_mut() {
            let target = if len == 0 {
                0
            } else {
                let pos = c.head.min(len);
                let l = buf.rope.char_to_line(pos).min(max_line);
                let last = motion::line_last_char(&buf.rope, l, false);
                pos.min(last)
            };
            if c.head != target || c.anchor != target {
                c.head = target;
                c.anchor = target;
                c.sticky_col = None;
                changed = true;
            }
        }
        if changed {
            let p = *buf.cursors.primary();
            buf.cursors.normalize(p);
        }
    }

    fn should_sync_clipboard(&self, reg: Option<char>) -> bool {
        match reg {
            Some('+' | '*') => true,
            Some('_') => false,
            None | Some('"') => self.config.uses_system_clipboard(),
            _ => false,
        }
    }

    pub(crate) fn register_write_yank(&mut self, reg: Option<char>, content: RegisterContent) {
        let sync = self.should_sync_clipboard(reg);
        if sync {
            self.clipboard.set(&content.text);
            self.registers.set_yank(Some('+'), content.clone());
        }
        self.registers.set_yank(reg, content);
    }

    pub(crate) fn register_write_delete(&mut self, reg: Option<char>, content: RegisterContent) {
        let sync = self.should_sync_clipboard(reg);
        if sync {
            self.clipboard.set(&content.text);
            self.registers.set_delete(Some('+'), content.clone());
        }
        self.registers.set_delete(reg, content);
    }

    pub(crate) fn register_read(&self, reg: Option<char>) -> Option<RegisterContent> {
        if self.should_sync_clipboard(reg) {
            if let Some(sys_text) = self.clipboard.get() {
                if !sys_text.is_empty() {
                    if let Some(cached) = self.registers.get(reg) {
                        if cached.text == sys_text {
                            return Some(cached.clone());
                        }
                    }
                    if let Some(cached_plus) = self.registers.get(Some('+')) {
                        if cached_plus.text == sys_text {
                            return Some(cached_plus.clone());
                        }
                    }
                    return Some(if sys_text.ends_with('\n') {
                        RegisterContent::linewise(sys_text)
                    } else {
                        RegisterContent::charwise(sys_text)
                    });
                }
            }
        }
        self.registers.get(reg).cloned()
    }

    fn paste(&mut self, after: bool, count: usize) {
        if !self.guard_modifiable() {
            return;
        }
        let count = count.max(1);
        let reg = self.active_register.take();
        let Some(content) = self.register_read(reg) else {
            return;
        };
        if content.text.is_empty() {
            return;
        }
        let buf = self.active();
        let len = buf.rope.len_chars();
        let total_lines = buf.rope.len_lines();

        if content.linewise {
            let mut single = content.text.clone();
            if !single.ends_with('\n') {
                single.push('\n');
            }
            let normalized = single.repeat(count);
            let mut target_lines = Vec::new();
            let mut line_shift = 0usize;
            let pasted_line_count = normalized.matches('\n').count();
            let changes: Vec<Change> = buf
                .cursors
                .cursors()
                .iter()
                .map(|c| {
                    let l = buf.rope.char_to_line(c.head.min(len));
                    if after {
                        target_lines.push(l + 1 + line_shift);
                        line_shift += pasted_line_count;
                        if l + 1 < total_lines {
                            let pos = buf.rope.line_to_char(l + 1);
                            Change::insert(pos, normalized.clone())
                        } else {
                            // Last line without trailing newline: prepend `\n` and strip trailing `\n`
                            let insert_text = format!("\n{}", normalized.trim_end_matches('\n'));
                            Change::insert(len, insert_text)
                        }
                    } else {
                        target_lines.push(l + line_shift);
                        line_shift += pasted_line_count;
                        let pos = buf.rope.line_to_char(l);
                        Change::insert(pos, normalized.clone())
                    }
                })
                .collect();
            self.apply_tx(Transaction::from_changes(changes), "paste", Assoc::Before);
            // Neovim places cursor on first non-blank of the first pasted line
            let buf = self.active_mut();
            let mut updated = Vec::with_capacity(target_lines.len());
            for line_idx in target_lines {
                let pos = motion::line_first_non_blank(&buf.rope, line_idx);
                updated.push(Cursor::point(pos));
            }
            if !updated.is_empty() {
                let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
                buf.cursors = CursorSet::from_cursors(updated, primary_idx);
            }
        } else {
            let repeated = content.text.repeat(count);
            let paste_chars = repeated.chars().count();
            let mut char_shift = 0usize;
            let mut target_positions = Vec::new();
            let changes: Vec<Change> = buf
                .cursors
                .cursors()
                .iter()
                .map(|c| {
                    let pos = if after {
                        motion::move_right(&buf.rope, c.head, 1, true)
                    } else {
                        c.head.min(len)
                    };
                    // Neovim charwise paste lands on the last pasted character
                    let end_pos = pos + char_shift + paste_chars.saturating_sub(1);
                    target_positions.push(end_pos);
                    char_shift += paste_chars;
                    Change::insert(pos, repeated.clone())
                })
                .collect();
            self.apply_tx(Transaction::from_changes(changes), "paste", Assoc::After);
            let buf = self.active_mut();
            let new_len = buf.rope.len_chars();
            let updated: Vec<Cursor> = target_positions
                .into_iter()
                .map(|p| Cursor::point(p.min(new_len.saturating_sub(1))))
                .collect();
            if !updated.is_empty() {
                let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
                buf.cursors = CursorSet::from_cursors(updated, primary_idx);
            }
        }
    }

    fn record_join_dot_repeat(&mut self, count: usize, add_spaces: bool) {
        if self.recording_edit {
            return;
        }
        let mut keys = Vec::new();
        if count > 1 {
            for ch in count.to_string().chars() {
                keys.push(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
            }
        }
        if !add_spaces {
            keys.push(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE));
        }
        keys.push(KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT));
        self.last_edit_keys = keys;
    }

    /// Computes the index of the last real line in a buffer (ignoring any empty phantom
    /// line after a trailing `\n`).
    fn last_real_line(rope: &ropey::Rope) -> usize {
        let len = rope.len_chars();
        if len > 0 && rope.char(len - 1) == '\n' {
            rope.len_lines().saturating_sub(2)
        } else {
            rope.len_lines().saturating_sub(1)
        }
    }

    /// Builds a single atomic join change for lines `start_line..=end_line` (inclusive)
    /// returning `(change, cursor_offset_within_joined_text)`.
    fn build_line_range_join(
        rope: &ropey::Rope,
        start_line: usize,
        end_line: usize,
        add_spaces: bool,
    ) -> Option<(Change, usize)> {
        if start_line >= end_line {
            return None;
        }
        let range_start = rope.line_to_char(start_line);
        let range_end = motion::line_last_char(rope, end_line, true);

        let first_line_end = motion::line_last_char(rope, start_line, true);
        let mut joined = rope.slice(range_start..first_line_end).to_string();
        let mut last_join_offset = joined.chars().count();

        for line_idx in (start_line + 1)..=end_line {
            let l_start = rope.line_to_char(line_idx);
            let l_end = motion::line_last_char(rope, line_idx, true);
            let raw_next = rope.slice(l_start..l_end).to_string();

            if !add_spaces {
                last_join_offset = joined.chars().count();
                joined.push_str(&raw_next);
            } else {
                let trimmed_next = raw_next.trim_start_matches([' ', '\t']);
                let left_empty = joined.is_empty();
                let left_ends_ws = joined.ends_with([' ', '\t']);
                let right_empty = trimmed_next.is_empty();
                let right_starts_rparen = trimmed_next.starts_with(')');

                last_join_offset = joined.chars().count();
                if !left_empty && !right_empty && !left_ends_ws && !right_starts_rparen {
                    joined.push(' ');
                }
                joined.push_str(trimmed_next);
            }
        }

        Some((
            Change::new(range_start, range_end, joined),
            last_join_offset,
        ))
    }

    fn join_lines(&mut self, count: usize, add_spaces: bool) {
        let joins = count.saturating_sub(1).max(1);
        let buf = self.active();
        let last_real = Self::last_real_line(&buf.rope);

        // Deduplicate overlapping line ranges across cursors (sorted ascending)
        let mut ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let start = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                let end = (start + joins).min(last_real);
                (start < end).then_some((start, end))
            })
            .collect();
        ranges.sort_by_key(|r| r.0);
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in ranges {
            if let Some(prev) = merged.last_mut()
                && s <= prev.1
            {
                prev.1 = prev.1.max(e);
            } else {
                merged.push((s, e));
            }
        }

        let mut changes = Vec::new();
        let mut target_positions = Vec::new();
        let mut shift: isize = 0;

        for (start, end) in merged {
            if let Some((chg, join_off)) =
                Self::build_line_range_join(&buf.rope, start, end, add_spaces)
            {
                let old_len = (chg.to - chg.from) as isize;
                let new_len = chg.insert_char_len() as isize;
                let base_pos = (chg.from as isize + shift).max(0) as usize;
                target_positions.push(base_pos + join_off);
                shift += new_len - old_len;
                changes.push(chg);
            }
        }

        if changes.is_empty() {
            return;
        }
        let label = if add_spaces {
            "join lines"
        } else {
            "join lines (gJ)"
        };
        self.apply_tx(Transaction::from_changes(changes), label, Assoc::Before);

        let buf = self.active_mut();
        let len = buf.rope.len_chars();
        let updated: Vec<Cursor> = target_positions
            .into_iter()
            .map(|p| {
                let clamped = p.min(len.saturating_sub(1));
                let l = buf.rope.char_to_line(clamped);
                let line_max = motion::line_last_char(&buf.rope, l, false);
                Cursor::point(clamped.min(line_max))
            })
            .collect();
        if !updated.is_empty() {
            let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
            buf.cursors = CursorSet::from_cursors(updated, primary_idx);
        }
    }

    fn visual_join_lines(&mut self, add_spaces: bool) {
        let buf = self.active();
        let last_real = Self::last_real_line(&buf.rope);
        let len = buf.rope.len_chars();

        let mut ranges: Vec<(usize, usize)> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                let (s_ch, e_ch) = c.range();
                let start = buf.rope.char_to_line(s_ch.min(len));
                let mut end = buf.rope.char_to_line(e_ch.min(len)).min(last_real);
                if end == start {
                    end = (start + 1).min(last_real);
                }
                (start < end).then_some((start, end))
            })
            .collect();
        ranges.sort_by_key(|r| r.0);
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for (s, e) in ranges {
            if let Some(prev) = merged.last_mut()
                && s <= prev.1
            {
                prev.1 = prev.1.max(e);
            } else {
                merged.push((s, e));
            }
        }

        let mut changes = Vec::new();
        let mut target_positions = Vec::new();
        let mut shift: isize = 0;

        for (start, end) in merged {
            if let Some((chg, join_off)) =
                Self::build_line_range_join(&buf.rope, start, end, add_spaces)
            {
                let old_len = (chg.to - chg.from) as isize;
                let new_len = chg.insert_char_len() as isize;
                let base_pos = (chg.from as isize + shift).max(0) as usize;
                target_positions.push(base_pos + join_off);
                shift += new_len - old_len;
                changes.push(chg);
            }
        }

        self.mode = Mode::Normal;
        if changes.is_empty() {
            for c in self.active_mut().cursors.cursors_mut() {
                c.anchor = c.head;
            }
            return;
        }
        let label = if add_spaces {
            "visual join lines"
        } else {
            "visual join lines (gJ)"
        };
        self.apply_tx(Transaction::from_changes(changes), label, Assoc::Before);

        let buf = self.active_mut();
        let len = buf.rope.len_chars();
        let updated: Vec<Cursor> = target_positions
            .into_iter()
            .map(|p| {
                let clamped = p.min(len.saturating_sub(1));
                let l = buf.rope.char_to_line(clamped);
                let line_max = motion::line_last_char(&buf.rope, l, false);
                Cursor::point(clamped.min(line_max))
            })
            .collect();
        if !updated.is_empty() {
            let primary_idx = buf.cursors.primary_index().min(updated.len() - 1);
            buf.cursors = CursorSet::from_cursors(updated, primary_idx);
        }
    }

    /// Simultaneous Multicursor `<C-n>` / `]s` / `[s`: selects word under primary cursor & adds next/prev occurrence.
    pub fn multicursor_add_next_occurrence(&mut self) {
        self.multicursor_add_occurrence(true);
    }

    pub fn multicursor_add_occurrence(&mut self, forward: bool) {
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
        let existing_starts: Vec<usize> =
            buf.cursors.cursors().iter().map(|c| c.range().0).collect();
        let next = if forward {
            matches
                .iter()
                .find(|&&(ms, _)| ms > start && !existing_starts.contains(&ms))
                .or_else(|| {
                    matches
                        .iter()
                        .find(|&&(ms, _)| !existing_starts.contains(&ms))
                })
        } else {
            matches
                .iter()
                .rev()
                .find(|&&(ms, _)| ms < start && !existing_starts.contains(&ms))
                .or_else(|| {
                    matches
                        .iter()
                        .rev()
                        .find(|&&(ms, _)| !existing_starts.contains(&ms))
                })
        };

        if let Some(&(ns, ne)) = next {
            let new_cursor = if !primary.is_collapsed() && ne > ns {
                Cursor::selection(ns, ne - 1)
            } else {
                Cursor::point(ns)
            };
            self.active_mut().cursors.add_cursor(new_cursor);
            self.status_message = format!("{} cursors active", self.active().cursors.len());
        }
    }

    /// `]n` / `[n` (multicursor.nvim `matchSkipCursor`): moves the primary cursor to the next/prev match without keeping the old one.
    pub fn multicursor_skip_occurrence(&mut self, forward: bool) {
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
        if matches.len() <= 1 {
            return;
        }
        let next = if forward {
            matches
                .iter()
                .find(|&&(ms, _)| ms > start)
                .or_else(|| matches.first())
        } else {
            matches
                .iter()
                .rev()
                .find(|&&(ms, _)| ms < start)
                .or_else(|| matches.last())
        };
        if let Some(&(ns, ne)) = next {
            let p = self.active_mut().cursors.primary_mut();
            if !primary.is_collapsed() && ne > ns {
                p.anchor = ns;
                p.head = ne - 1;
            } else {
                p.anchor = ns;
                p.head = ns;
            }
            p.sticky_col = None;
            let pref = *self.active().cursors.primary();
            self.active_mut().cursors.normalize(pref);
        }
    }

    /// `gA` (multicursor.nvim `matchAllAddCursors`): adds cursors at ALL occurrences of word/selection.
    pub fn multicursor_add_all_occurrences(&mut self) {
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
        let cursors: Vec<Cursor> = matches
            .iter()
            .map(|&(ms, me)| {
                if !primary.is_collapsed() && me > ms {
                    Cursor::selection(ms, me - 1)
                } else {
                    Cursor::point(ms)
                }
            })
            .collect();
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    /// Simultaneous Multicursor vertical add (`<C-Down>` / `<C-Up>` or `<M-j>` / `<M-k>`).
    pub fn multicursor_add_vertical(&mut self, delta: isize) {
        let buf = self.active();
        let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
        let target_line =
            (line as isize + delta).clamp(0, buf.line_count().saturating_sub(1) as isize) as usize;
        if target_line == line {
            return;
        }
        let start = motion::line_start_char(&buf.rope, target_line);
        let end = motion::line_last_char(&buf.rope, target_line, false);
        let pos = (start + col).min(end);
        self.active_mut().cursors.add_cursor(Cursor::point(pos));
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    /// Computes the half-open char ranges covered by the current visual selection(s)
    /// for `VisualKind::Char`, `VisualKind::Line`, or `VisualKind::Block`.
    fn visual_selection_ranges(&self, visual_kind: VisualKind) -> Vec<(usize, usize)> {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let mut ranges = Vec::new();
        match visual_kind {
            VisualKind::Char => {
                for c in buf.cursors.cursors() {
                    let (s, e) = c.range();
                    ranges.push((s.min(len), (e + 1).min(len)));
                }
            }
            VisualKind::Line => {
                for c in buf.cursors.cursors() {
                    let (s, e) = c.range();
                    let sl = buf.rope.char_to_line(s.min(len));
                    let el = buf.rope.char_to_line(e.min(len));
                    let start = buf.rope.line_to_char(sl);
                    let end = motion::line_last_char(&buf.rope, el, true);
                    ranges.push((start, end));
                }
            }
            VisualKind::Block => {
                for c in buf.cursors.cursors() {
                    let (l1, c1) = buf.cursor_line_col(c.anchor);
                    let (l2, c2) = buf.cursor_line_col(c.head);
                    let min_l = l1.min(l2);
                    let max_l = l1.max(l2);
                    let min_c = c1.min(c2);
                    let max_c = c1.max(c2);
                    for line in min_l..=max_l {
                        let ls = motion::line_start_char(&buf.rope, line);
                        let eol = motion::line_last_char(&buf.rope, line, true);
                        let rs = (ls + min_c).min(eol);
                        let re = (ls + max_c + 1).min(eol);
                        if rs < re {
                            ranges.push((rs, re));
                        }
                    }
                }
            }
        }
        ranges
    }

    /// Visual `M` (`multicursor.nvim` `matchCursors`): prompts for a regex pattern and creates
    /// a multicursor on every match within the current visual selection(s).
    pub fn start_multicursor_match(&mut self) {
        let Some(visual_kind) = VisualKind::from_mode(self.mode) else {
            return;
        };
        self.cmd_clear_input();
        self.incsearch_matches.clear();
        self.mode = Mode::Command(CmdKind::MulticursorMatch { visual_kind });
    }

    fn update_multicursor_match_preview(&mut self, visual_kind: VisualKind) {
        self.incsearch_matches.clear();
        if self.cmd_input.is_empty() {
            return;
        }
        let ranges = self.visual_selection_ranges(visual_kind);
        let opts = self.search_options();
        let len = self.active().rope.len_chars();
        if let Ok(matches) =
            motion::search_rope_in_ranges(&self.active().rope, &ranges, &self.cmd_input, opts)
        {
            self.incsearch_matches = matches
                .into_iter()
                .map(|(s, e)| {
                    if e > s {
                        (s, e)
                    } else {
                        (s, (s + 1).min(len))
                    }
                })
                .collect();
        }
    }

    fn execute_multicursor_match(&mut self, pattern: &str, visual_kind: VisualKind) {
        if pattern.is_empty() {
            self.mode = visual_kind.to_mode();
            return;
        }
        let ranges = self.visual_selection_ranges(visual_kind);
        let opts = self.search_options();
        let matches = match motion::search_rope_in_ranges(&self.active().rope, &ranges, pattern, opts)
        {
            Ok(m) => m,
            Err(e) => {
                self.status_message = format!("Invalid regex: {e}");
                self.mode = visual_kind.to_mode();
                return;
            }
        };
        if matches.is_empty() {
            self.status_message = format!("No matches for: {pattern}");
            self.mode = visual_kind.to_mode();
            return;
        }
        let len = self.active().rope.len_chars();
        let cursors: Vec<Cursor> = matches
            .into_iter()
            .map(|(ms, me)| {
                if me > ms {
                    Cursor::selection(ms, me - 1)
                } else {
                    Cursor::point(ms.min(len))
                }
            })
            .collect();
        self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
        self.mode = Mode::Visual;
        self.status_message = format!("{} cursors active", self.active().cursors.len());
    }

    /// Visual `ga` (multicursor.nvim `addCursorOperator`): places a cursor on every line
    /// spanned by the visual selection and exits to Normal mode with all cursors active.
    pub fn multicursor_add_for_visual_selection(&mut self) {
        let buf = self.active();
        let (s, e) = buf.cursors.primary().range();
        let len = buf.rope.len_chars();
        let start_line = buf.rope.char_to_line(s.min(len));
        let end_line = buf.rope.char_to_line(e.min(len));
        let start_col = s.saturating_sub(buf.rope.line_to_char(start_line));
        let is_vline = self.mode == Mode::VisualLine;

        let mut cursors = Vec::new();
        for line in start_line..=end_line {
            let ls = motion::line_start_char(&buf.rope, line);
            let le = motion::line_last_char(&buf.rope, line, false);
            let pos = if is_vline {
                motion::line_first_non_blank(&buf.rope, line)
            } else {
                (ls + start_col).min(le)
            };
            cursors.push(Cursor::point(pos));
        }
        if !cursors.is_empty() {
            self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
            self.mode = Mode::Normal;
            self.status_message = format!("{} cursors active", self.active().cursors.len());
        }
    }

    /// Visual `I` / `A` (`mc.insertVisual` / `mc.appendVisual`): enters Insert mode at the
    /// start or end of each visual selection (or each selected line in VisualLine mode).
    pub fn multicursor_visual_insert(&mut self, append: bool) {
        let is_vline = self.mode == Mode::VisualLine;
        let cursors: Vec<Cursor> = {
            let buf = self.active();
            let len = buf.rope.len_chars();
            if is_vline && !buf.cursors.is_multi() {
                let (s, e) = buf.cursors.primary().range();
                let start_line = buf.rope.char_to_line(s.min(len));
                let end_line = buf.rope.char_to_line(e.min(len));
                (start_line..=end_line)
                    .map(|line| {
                        let pos = if append {
                            motion::line_last_char(&buf.rope, line, true)
                        } else {
                            motion::line_first_non_blank(&buf.rope, line)
                        };
                        Cursor::point(pos)
                    })
                    .collect()
            } else {
                buf.cursors
                    .cursors()
                    .iter()
                    .map(|c| {
                        let (s, e) = c.range();
                        let pos = if append { (e + 1).min(len) } else { s.min(len) };
                        Cursor::point(pos)
                    })
                    .collect()
            }
        };
        if !cursors.is_empty() {
            self.active_mut().cursors = CursorSet::from_cursors(cursors, 0);
            self.active_mut().begin_undo_group();
            self.mode = Mode::Insert;
            self.start_edit_recording(KeyEvent::new(
                KeyCode::Char(if append { 'A' } else { 'I' }),
                KeyModifiers::SHIFT,
            ));
        }
    }

    /// `gV` (`mc.restoreCursors`): restores the last cleared multicursor set for this buffer.
    pub fn multicursor_restore(&mut self) {
        if let Some((bid, saved)) = self.saved_multicursors.clone()
            && bid == self.active_buffer
        {
            let max_pos = self.active().rope.len_chars();
            let mut restored = saved;
            restored.clamp_all(max_pos);
            self.active_mut().cursors = restored;
            self.mode = Mode::Normal;
            self.status_message = format!("Restored {} cursors", self.active().cursors.len());
        }
    }

    /// `<Left>` / `<Right>` in multicursor layer (`mc.prevCursor` / `mc.nextCursor`).
    pub fn multicursor_cycle_primary(&mut self, delta: isize) {
        let len = self.active().cursors.len();
        if len <= 1 {
            return;
        }
        let cur = self.active().cursors.primary_index();
        let next = (cur as isize + delta).rem_euclid(len as isize) as usize;
        let all = self.active().cursors.cursors().to_vec();
        self.active_mut().cursors = CursorSet::from_cursors(all, next);
    }

    /// `<leader>a` in multicursor layer (`mc.alignCursors`): pads spaces so all cursors
    /// align to the rightmost cursor column.
    pub fn multicursor_align(&mut self) {
        if !self.active().cursors.is_multi() {
            return;
        }
        let changes: Vec<Change> = {
            let buf = self.active();
            let cols: Vec<(usize, usize)> = buf
                .cursors
                .cursors()
                .iter()
                .map(|c| {
                    let (_, col) = buf.cursor_line_col(c.head);
                    (c.head, col)
                })
                .collect();
            let max_col = cols.iter().map(|&(_, col)| col).max().unwrap_or(0);
            cols.into_iter()
                .filter_map(|(pos, col)| {
                    if col < max_col {
                        Some(Change::insert(pos, " ".repeat(max_col - col)))
                    } else {
                        None
                    }
                })
                .collect()
        };
        if !changes.is_empty() {
            self.apply_tx(
                Transaction::from_changes(changes),
                "align cursors",
                Assoc::After,
            );
        }
    }

    /// Vim / `multicursor.nvim` number increment/decrement (`<C-a>`, `<C-x>`, `g<C-a>`, `g<C-x>`).
    /// When `sequential` is true (`g<C-a>` / `g<C-x>`), each matched cursor/line increments by
    /// `step * 1`, `step * 2`, `step * 3`, ... in document order.
    fn increment_numbers(&mut self, direction: i128, sequential: bool) {
        let count = self.take_count() as i128;
        let step = count * direction;
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        let visual_mode = self.mode;

        let mut changes: Vec<Change> = Vec::new();
        let mut cursor_targets: Vec<(usize, usize)> = Vec::new();
        let mut last_end: usize = 0;
        let mut inc = step;

        {
            let buf = self.active();
            let rope = &buf.rope;
            let len = rope.len_chars();
            let cursors = buf.cursors.cursors();

            if is_visual {
                for c in cursors {
                    let (s, e) = c.range();
                    let s = s.min(len);
                    let e = e.min(len);
                    let (sl, sc) = buf.cursor_line_col(s);
                    let (el, ec) = buf.cursor_line_col(e);
                    let (min_col, max_col) = (sc.min(ec), sc.max(ec));
                    for line in sl..=el {
                        let (start_col, end_col) = match visual_mode {
                            Mode::VisualLine => (0, None),
                            Mode::VisualBlock => (min_col, Some(max_col + 1)),
                            Mode::Visual => {
                                let st = if line == sl { sc } else { 0 };
                                let en = if line == el { Some(ec + 1) } else { None };
                                (st, en)
                            }
                            _ => (0, None),
                        };
                        let delta = if sequential { inc } else { step };
                        if let Some((from, to, formatted)) =
                            find_and_increment_number(rope, line, start_col, end_col, delta)
                        {
                            if from >= last_end {
                                last_end = to;
                                changes.push(Change::new(from, to, formatted));
                                inc += step;
                            }
                        }
                    }
                }
            } else {
                for (ci, c) in cursors.iter().enumerate() {
                    let (line, col) = buf.cursor_line_col(c.head);
                    let delta = if sequential { inc } else { step };
                    if let Some((from, to, formatted)) =
                        find_and_increment_number(rope, line, col, None, delta)
                    {
                        if from >= last_end {
                            last_end = to;
                            let change_idx = changes.len();
                            changes.push(Change::new(from, to, formatted));
                            cursor_targets.push((ci, change_idx));
                            inc += step;
                        }
                    }
                }
            }
        }

        if is_visual {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
        }

        if changes.is_empty() {
            return;
        }

        let mut new_end_positions: Vec<usize> = Vec::with_capacity(changes.len());
        let mut offset_delta: isize = 0;
        for ch in &changes {
            let new_start = (ch.from as isize + offset_delta) as usize;
            let ins_len = ch.insert_char_len();
            let old_len = ch.to - ch.from;
            new_end_positions.push(new_start + ins_len.saturating_sub(1));
            offset_delta += ins_len as isize - old_len as isize;
        }

        let label = match (direction > 0, sequential) {
            (true, true) => "sequence increment",
            (false, true) => "sequence decrement",
            (true, false) => "increment",
            (false, false) => "decrement",
        };
        self.apply_tx(Transaction::from_changes(changes), label, Assoc::Before);

        if !is_visual {
            let cursors = self.active_mut().cursors.cursors_mut();
            for (ci, change_idx) in cursor_targets {
                if let Some(c) = cursors.get_mut(ci) {
                    let pos = new_end_positions[change_idx];
                    c.head = pos;
                    c.anchor = pos;
                    c.sticky_col = None;
                }
            }
        }
    }

    pub(crate) fn cmd_set_input(&mut self, s: String) {
        self.cmd_cursor = s.chars().count();
        self.cmd_input = s;
        self.cmd_history_idx = None;
    }

    pub(crate) fn cmd_clear_input(&mut self) {
        self.cmd_input.clear();
        self.cmd_cursor = 0;
        self.cmd_history_idx = None;
    }

    fn cmd_char_len(&self) -> usize {
        self.cmd_input.chars().count()
    }

    fn cmd_byte_pos(&self) -> usize {
        let clamped = self.cmd_cursor.min(self.cmd_char_len());
        self.cmd_input
            .char_indices()
            .nth(clamped)
            .map(|(b, _)| b)
            .unwrap_or(self.cmd_input.len())
    }

    fn cmd_insert_char(&mut self, ch: char) {
        let len = self.cmd_char_len();
        self.cmd_cursor = self.cmd_cursor.min(len);
        let byte_idx = self.cmd_byte_pos();
        self.cmd_input.insert(byte_idx, ch);
        self.cmd_cursor += 1;
        self.cmd_history_idx = None;
    }

    /// Deletes char before cursor. Returns `false` if `cmd_input` was already empty (caller exits cmdline).
    fn cmd_backspace(&mut self) -> bool {
        if self.cmd_input.is_empty() {
            return false;
        }
        let len = self.cmd_char_len();
        self.cmd_cursor = self.cmd_cursor.min(len);
        if self.cmd_cursor == 0 {
            return true;
        }
        let end_b = self.cmd_byte_pos();
        self.cmd_cursor -= 1;
        let start_b = self.cmd_byte_pos();
        self.cmd_input.drain(start_b..end_b);
        self.cmd_history_idx = None;
        true
    }

    fn cmd_delete(&mut self) {
        let len = self.cmd_char_len();
        if self.cmd_cursor >= len {
            return;
        }
        let start_b = self.cmd_byte_pos();
        let next_b = self.cmd_input[start_b..]
            .chars()
            .next()
            .map(|c| start_b + c.len_utf8())
            .unwrap_or(self.cmd_input.len());
        self.cmd_input.drain(start_b..next_b);
        self.cmd_history_idx = None;
    }

    fn cmd_move_word_back(&mut self) {
        let chars: Vec<char> = self.cmd_input.chars().collect();
        let mut idx = self.cmd_cursor.min(chars.len());
        while idx > 0 && (chars[idx - 1].is_whitespace() || chars[idx - 1] == '/') {
            idx -= 1;
        }
        while idx > 0 && !chars[idx - 1].is_whitespace() && chars[idx - 1] != '/' {
            idx -= 1;
        }
        self.cmd_cursor = idx;
    }

    fn cmd_move_word_forward(&mut self) {
        let chars: Vec<char> = self.cmd_input.chars().collect();
        let len = chars.len();
        let mut idx = self.cmd_cursor.min(len);
        while idx < len && !chars[idx].is_whitespace() && chars[idx] != '/' {
            idx += 1;
        }
        while idx < len && (chars[idx].is_whitespace() || chars[idx] == '/') {
            idx += 1;
        }
        self.cmd_cursor = idx;
    }

    fn cmd_delete_word_back(&mut self) {
        let end_c = self.cmd_cursor.min(self.cmd_char_len());
        let end_b = self.cmd_byte_pos();
        self.cmd_move_word_back();
        if self.cmd_cursor < end_c {
            let start_b = self.cmd_byte_pos();
            self.cmd_input.drain(start_b..end_b);
            self.cmd_history_idx = None;
        }
    }

    fn cmd_delete_word_forward(&mut self) {
        let start_c = self.cmd_cursor.min(self.cmd_char_len());
        let start_b = self.cmd_byte_pos();
        self.cmd_move_word_forward();
        if self.cmd_cursor > start_c {
            let end_b = self.cmd_byte_pos();
            self.cmd_input.drain(start_b..end_b);
            self.cmd_cursor = start_c;
            self.cmd_history_idx = None;
        }
    }

    fn cmd_history_step(&mut self, older: bool) -> bool {
        if self.cmd_history.is_empty() {
            return false;
        }
        if older {
            let next_idx = match self.cmd_history_idx {
                None => {
                    self.cmd_history_draft = self.cmd_input.clone();
                    self.cmd_history.len() - 1
                }
                Some(0) => 0,
                Some(i) => i - 1,
            };
            self.cmd_history_idx = Some(next_idx);
            self.cmd_input = self.cmd_history[next_idx].clone();
            self.cmd_cursor = self.cmd_input.chars().count();
            true
        } else {
            match self.cmd_history_idx {
                None => false,
                Some(i) if i + 1 < self.cmd_history.len() => {
                    let next_idx = i + 1;
                    self.cmd_history_idx = Some(next_idx);
                    self.cmd_input = self.cmd_history[next_idx].clone();
                    self.cmd_cursor = self.cmd_input.chars().count();
                    true
                }
                Some(_) => {
                    self.cmd_history_idx = None;
                    self.cmd_input = std::mem::take(&mut self.cmd_history_draft);
                    self.cmd_cursor = self.cmd_input.chars().count();
                    true
                }
            }
        }
    }

    fn notify_cmd_input_changed(&mut self, kind: CmdKind) {
        match kind {
            CmdKind::Ex => {
                self.update_cmdline_suggestions();
                self.update_substitute_preview();
            }
            CmdKind::SearchForward => self.update_incsearch(true),
            CmdKind::SearchBackward => self.update_incsearch(false),
            CmdKind::MulticursorMatch { visual_kind } => {
                self.update_multicursor_match_preview(visual_kind);
            }
            _ => {}
        }
    }

    async fn handle_command_key(&mut self, key: KeyEvent, kind: CmdKind) {
        // Ex command-line auto-suggestion navigation (`<Tab>`/`<S-Tab>`/`<C-n>`/`<C-p>`/`<C-y>`)
        // `<Up>`/`<Down>` navigate suggestions when the popup is visible, otherwise Ex history.
        if kind == CmdKind::Ex {
            let popup_visible = self.cmdline_suggestions_visible();
            if matches!(key.code, KeyCode::Tab)
                || (popup_visible && key.code == KeyCode::Down)
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('n') | KeyCode::Char('N')))
            {
                if self.apply_cmdline_suggestion(true) {
                    return;
                }
            } else if matches!(key.code, KeyCode::BackTab)
                || (popup_visible && key.code == KeyCode::Up)
                || (key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('p') | KeyCode::Char('P')))
            {
                if self.apply_cmdline_suggestion(false) {
                    return;
                }
            } else if key.modifiers.contains(KeyModifiers::CONTROL)
                && matches!(key.code, KeyCode::Char('y') | KeyCode::Char('Y'))
            {
                self.update_cmdline_suggestions_inner(true);
                return;
            }
        }

        // Control-key navigation & editing in cmdline
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                // `<C-h>` / `<C-BS>` / `<C-w>` delete word backward
                KeyCode::Char('h')
                | KeyCode::Char('H')
                | KeyCode::Backspace
                | KeyCode::Char('w') => {
                    self.cmd_delete_word_back();
                    self.notify_cmd_input_changed(kind);
                    return;
                }
                // `<C-d>` delete word forward (matching insert mode)
                KeyCode::Char('d') | KeyCode::Char('D') => {
                    self.cmd_delete_word_forward();
                    self.notify_cmd_input_changed(kind);
                    return;
                }
                // `<C-a>` Home / `<C-e>` End
                KeyCode::Char('a') | KeyCode::Char('A') => {
                    self.cmd_cursor = 0;
                    return;
                }
                KeyCode::Char('e') | KeyCode::Char('E') => {
                    self.cmd_cursor = self.cmd_char_len();
                    return;
                }
                // `<C-u>` delete to start of line / `<C-k>` delete to end of line
                KeyCode::Char('u') | KeyCode::Char('U') => {
                    let b = self.cmd_byte_pos();
                    if b > 0 {
                        self.cmd_input.drain(..b);
                        self.cmd_cursor = 0;
                        self.cmd_history_idx = None;
                        self.notify_cmd_input_changed(kind);
                    }
                    return;
                }
                KeyCode::Char('k') | KeyCode::Char('K') => {
                    let b = self.cmd_byte_pos();
                    if b < self.cmd_input.len() {
                        self.cmd_input.truncate(b);
                        self.cmd_history_idx = None;
                        self.notify_cmd_input_changed(kind);
                    }
                    return;
                }
                // `<C-f>` in Ex command mode opens extended command window with current input
                KeyCode::Char('f') | KeyCode::Char('F') if kind == CmdKind::Ex => {
                    let text = std::mem::take(&mut self.cmd_input);
                    self.cmd_cursor = 0;
                    self.cmd_history_idx = None;
                    self.clear_cmdline_suggestions();
                    self.incsearch_matches.clear();
                    self.mode = Mode::Normal;
                    self.open_command_window(Some(&text));
                    return;
                }
                KeyCode::Left => {
                    self.cmd_move_word_back();
                    return;
                }
                KeyCode::Right => {
                    self.cmd_move_word_forward();
                    return;
                }
                _ => {}
            }
        }

        // Alt-key navigation in cmdline (matching insert-mode `<A-h/l/b/w/k/j>` & `<A-BS>`)
        if key.modifiers.contains(KeyModifiers::ALT) {
            match key.code {
                KeyCode::Char('h') => {
                    self.cmd_cursor = self.cmd_cursor.saturating_sub(1);
                    return;
                }
                KeyCode::Char('l') => {
                    self.cmd_cursor = (self.cmd_cursor + 1).min(self.cmd_char_len());
                    return;
                }
                KeyCode::Char('b') => {
                    self.cmd_move_word_back();
                    return;
                }
                KeyCode::Char('w') => {
                    self.cmd_move_word_forward();
                    return;
                }
                KeyCode::Char('k') if kind == CmdKind::Ex => {
                    self.clear_cmdline_suggestions();
                    self.cmd_history_step(true);
                    self.update_substitute_preview();
                    return;
                }
                KeyCode::Char('j') if kind == CmdKind::Ex => {
                    self.clear_cmdline_suggestions();
                    self.cmd_history_step(false);
                    self.update_substitute_preview();
                    return;
                }
                KeyCode::Backspace => {
                    self.cmd_delete_word_back();
                    self.notify_cmd_input_changed(kind);
                    return;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Esc => {
                self.cmd_clear_input();
                self.clear_cmdline_suggestions();
                self.cancel_incsearch();
                self.mode = match kind {
                    CmdKind::MulticursorMatch { visual_kind } => visual_kind.to_mode(),
                    _ => Mode::Normal,
                };
            }
            KeyCode::Left => {
                self.cmd_cursor = self.cmd_cursor.saturating_sub(1);
            }
            KeyCode::Right => {
                self.cmd_cursor = (self.cmd_cursor + 1).min(self.cmd_char_len());
            }
            KeyCode::Home => {
                self.cmd_cursor = 0;
            }
            KeyCode::End => {
                self.cmd_cursor = self.cmd_char_len();
            }
            KeyCode::Up if kind == CmdKind::Ex => {
                self.clear_cmdline_suggestions();
                self.cmd_history_step(true);
                self.update_substitute_preview();
            }
            KeyCode::Down if kind == CmdKind::Ex => {
                self.clear_cmdline_suggestions();
                self.cmd_history_step(false);
                self.update_substitute_preview();
            }
            KeyCode::Backspace => {
                if !self.cmd_backspace() {
                    self.clear_cmdline_suggestions();
                    self.cancel_incsearch();
                    self.mode = match kind {
                        CmdKind::MulticursorMatch { visual_kind } => visual_kind.to_mode(),
                        _ => Mode::Normal,
                    };
                } else {
                    self.notify_cmd_input_changed(kind);
                }
            }
            KeyCode::Delete => {
                self.cmd_delete();
                self.notify_cmd_input_changed(kind);
            }
            KeyCode::Enter => {
                let input = std::mem::take(&mut self.cmd_input);
                self.cmd_cursor = 0;
                self.cmd_history_idx = None;
                self.clear_cmdline_suggestions();
                self.mode = Mode::Normal;
                match kind {
                    CmdKind::Ex => {
                        self.incsearch_matches.clear();
                        self.execute_ex_command(&input).await;
                    }
                    CmdKind::SearchForward => {
                        self.confirm_incsearch(input, true);
                    }
                    CmdKind::SearchBackward => {
                        self.confirm_incsearch(input, false);
                    }
                    CmdKind::HopPattern { for_visual } => {
                        if !input.is_empty() {
                            self.start_hop_pattern(&input, for_visual);
                        }
                    }
                    CmdKind::MulticursorMatch { visual_kind } => {
                        self.incsearch_matches.clear();
                        self.execute_multicursor_match(&input, visual_kind);
                    }
                }
            }
            KeyCode::Char(c) => {
                self.cmd_insert_char(c);
                self.notify_cmd_input_changed(kind);
            }
            _ => {}
        }
    }

    /// Executes a shell command via `:!<command>` (or `:!!` to repeat the previous command).
    async fn execute_shell_command(&mut self, raw: &str) {
        let trimmed = raw.trim();
        let cmd_str = if trimmed == "!" {
            match &self.last_shell_cmd {
                Some(prev) => prev.clone(),
                None => {
                    self.status_message = "E34: No previous command".into();
                    return;
                }
            }
        } else if trimmed.is_empty() {
            self.status_message = "Usage: :!<command>".into();
            return;
        } else {
            trimmed.to_string()
        };
        self.last_shell_cmd = Some(cmd_str.clone());

        let (cwd, active_oil_dir, active_file_path) = match &self.active().kind {
            BufferKind::Oil(dir) => (dir.clone(), Some(dir.clone()), Some(dir.clone())),
            BufferKind::File(path) => (self.workspace_root.clone(), None, Some(path.clone())),
            _ => (self.workspace_root.clone(), None, None),
        };

        let expanded = if let Some(ref p) = active_file_path {
            let quoted = shell_quote_path(p);
            cmd_str
                .split_whitespace()
                .map(|tok| if tok == "%" { quoted.as_str() } else { tok })
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            cmd_str.clone()
        };

        #[cfg(windows)]
        let mut shell_cmd = {
            let comspec = std::env::var_os("COMSPEC")
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| std::ffi::OsString::from("cmd.exe"));
            let mut c = tokio::process::Command::new(comspec);
            c.arg("/C").raw_arg(&expanded);
            c
        };
        #[cfg(not(windows))]
        let mut shell_cmd = {
            let mut c = tokio::process::Command::new("sh");
            c.arg("-c").arg(&expanded);
            c
        };

        let output = match shell_cmd.current_dir(&cwd).output().await {
            Ok(out) => out,
            Err(e) => {
                self.status_message = format!("!{cmd_str} failed to spawn: {e}");
                return;
            }
        };

        if let Some(oil_dir) = active_oil_dir {
            let show = self
                .oil_views
                .get(&self.active_buffer)
                .map(|v| v.show_hidden)
                .unwrap_or(true);
            let _ = self.open_oil(&oil_dir, show);
        } else {
            self.check_external_modifications(true);
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        let mut combined = String::new();
        combined.push_str(&stdout);
        if !stderr.is_empty() {
            if !combined.is_empty() && !combined.ends_with('\n') {
                combined.push('\n');
            }
            combined.push_str(&stderr);
        }
        if combined.contains('\r') {
            combined = combined.replace("\r\n", "\n");
        }

        let code = output.status.code().unwrap_or(-1);
        let success = output.status.success();
        let line_count = combined.lines().count();

        if combined.trim().is_empty() {
            if success {
                self.status_message = format!("!{cmd_str} (exit 0)");
            } else {
                self.status_message = format!("!{cmd_str} exited with status {code}");
            }
        } else if success && line_count <= 2 && combined.trim().len() <= 160 {
            self.status_message = combined.trim().replace('\n', " | ");
        } else {
            let body = if success {
                combined
            } else {
                format!("[exit {code}]\n{combined}")
            };
            let scratch_id = self.create_buffer(BufferKind::Scratch(format!("!{cmd_str}")), &body);
            self.switch_buffer(scratch_id);
            self.status_message = if success {
                format!("!{cmd_str} ({line_count} lines)")
            } else {
                format!("!{cmd_str} exited with status {code}")
            };
        }
    }

    /// Executes Neovim Ex commands (`:w`, `:q`, `:Oil`, `:Undotree`, `:Git`, `:Format`, `:theme`, etc.).
    pub async fn execute_ex_command(&mut self, raw: &str) {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return;
        }
        if self.cmd_history.last().map(String::as_str) != Some(trimmed) {
            self.cmd_history.push(trimmed.to_string());
        }
        // Handle `:!<command>` shell command execution (and `:!!` to repeat last)
        if let Some(shell_raw) = trimmed.strip_prefix('!') {
            self.execute_shell_command(shell_raw).await;
            return;
        }
        // Handle `:%s/pat/rep/g` and `:s/pat/rep/g` regex substitution (used by `<leader>rr`)
        if let Some(spec) = parse_substitute_cmd(trimmed) {
            self.execute_substitute(&spec);
            return;
        }

        let mut parts = trimmed.splitn(2, ' ');
        let cmd = parts.next().unwrap_or("");
        let arg = parts.next().unwrap_or("").trim();

        match cmd {
            "w" | "write" | "w!" | "write!" => {
                let force = cmd.ends_with('!');
                self.save_active_buffer_with((!arg.is_empty()).then_some(arg), force)
                    .await
            }
            "wa" | "wall" | "wa!" | "wall!" => {
                let force = cmd.ends_with('!');
                self.save_all_buffers(force).await;
            }
            "wqa" | "wqall" | "wqa!" | "wqall!" | "xa" | "xall" | "xa!" | "xall!" => {
                let force = cmd.ends_with('!');
                let written = self.save_all_buffers(force).await;
                for bid in written {
                    self.flush_pending_format(bid).await;
                }
                if force {
                    self.should_quit = true;
                } else if let Some(dirty_id) = self.first_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "update" => {
                if self.active().dirty {
                    self.save_active_buffer(None).await;
                }
            }
            "q" | "quit" => {
                if self.cursor_popup.as_ref().is_some_and(|p| p.focused) {
                    self.dismiss_cursor_popup();
                } else if matches!(self.active().kind, BufferKind::CommandWindow) {
                    self.close_command_window();
                } else if self.git_editor_sessions.contains_key(&self.active_buffer) {
                    if self.active().dirty {
                        self.refuse_quit_for_dirty(self.active_buffer);
                    } else {
                        let bid = self.active_buffer;
                        self.close_git_editor_buffer(bid, 0);
                    }
                } else if self.windows.window_count() > 1 {
                    self.window_close();
                } else if let Some(dirty_id) = self.first_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "q!" | "quit!" => {
                if self.cursor_popup.as_ref().is_some_and(|p| p.focused) {
                    self.dismiss_cursor_popup();
                } else if matches!(self.active().kind, BufferKind::CommandWindow) {
                    self.close_command_window();
                } else if self.git_editor_sessions.contains_key(&self.active_buffer) {
                    let bid = self.active_buffer;
                    self.close_git_editor_buffer(bid, 0);
                } else if self.windows.window_count() > 1 {
                    self.window_close();
                } else if let Some(dirty_id) = self.first_other_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "cq" | "cquit" | "cq!" | "cquit!" => {
                if self.git_editor_sessions.contains_key(&self.active_buffer) {
                    let bid = self.active_buffer;
                    self.close_git_editor_buffer(bid, 1);
                } else {
                    self.should_quit = true;
                }
            }
            "qa" | "qall" => {
                if let Some(dirty_id) = self.first_dirty_buffer() {
                    self.refuse_quit_for_dirty(dirty_id);
                } else {
                    self.should_quit = true;
                }
            }
            "qa!" | "qall!" => self.should_quit = true,
            "restart" => self.request_restart(false, arg),
            "restart!" => self.request_restart(true, arg),
            "wq" | "x" => {
                let id = self.active_buffer;
                let was_cmdwin = matches!(self.active().kind, BufferKind::CommandWindow);
                self.save_active_buffer(None).await;
                if was_cmdwin {
                    return;
                }
                self.flush_pending_format(id).await;
                if !self.active().dirty {
                    if self.git_editor_sessions.contains_key(&id) {
                        self.close_git_editor_buffer(id, 0);
                    } else if self.windows.window_count() > 1 {
                        self.window_close();
                    } else if let Some(dirty_id) = self.first_dirty_buffer() {
                        self.refuse_quit_for_dirty(dirty_id);
                    } else {
                        self.should_quit = true;
                    }
                }
            }
            "sp" | "split" => {
                self.window_split(SplitDirection::Horizontal, SplitPlacement::After, None);
                if !arg.is_empty() {
                    if let Err(e) = self.open_path(arg).await {
                        self.status_message = format!("Error opening {arg}: {e}");
                    }
                }
            }
            "vs" | "vsp" | "vsplit" => {
                self.window_split(SplitDirection::Vertical, SplitPlacement::After, None);
                if !arg.is_empty() {
                    if let Err(e) = self.open_path(arg).await {
                        self.status_message = format!("Error opening {arg}: {e}");
                    }
                }
            }
            "clo" | "close" => {
                if !self.window_close() {
                    self.status_message = "Cannot close last window".into();
                }
            }
            "e" | "edit" => {
                if arg.is_empty() {
                    self.reload_buffer(self.active_buffer, false);
                } else if let Err(e) = self.open_path(arg).await {
                    self.status_message = format!("Error opening {arg}: {e}");
                }
            }
            "e!" | "edit!" => {
                if arg.is_empty() {
                    self.reload_buffer(self.active_buffer, true);
                } else {
                    match self.open_path(arg).await {
                        Ok(id) => {
                            self.reload_buffer(id, true);
                        }
                        Err(e) => self.status_message = format!("Error opening {arg}: {e}"),
                    }
                }
            }
            "checktime" => {
                self.check_external_modifications(true);
            }
            "bn" | "bnext" => self.cycle_buffer(1),
            "bp" | "bprev" => self.cycle_buffer(-1),
            "bd" | "bdelete" => self.delete_buffer(arg, false),
            "bd!" | "bdelete!" => self.delete_buffer(arg, true),
            "%bd" => self.close_all_buffers(),
            "only" | "on" => self.window_only(),
            "theme" | "colorscheme" | "colo" => {
                if arg.is_empty() {
                    self.status_message = format!(
                        "theme: {} (built-in: {})",
                        self.theme.name,
                        Theme::builtin_names().join(", ")
                    );
                } else {
                    let dir = crate::config::themes_dir();
                    match Theme::load(arg, dir.as_deref()) {
                        Ok(t) => {
                            self.config.theme = arg.to_string();
                            self.theme = t;
                            self.status_message = format!("theme: {arg}");
                        }
                        Err(e) => self.status_message = format!("theme error: {e}"),
                    }
                }
            }
            "reload" | "config-reload" => {
                self.reload_config();
            }
            "Undotree" | "undotree" => {
                self.open_undotree();
            }
            "qnext" | "cnext" | "cn" => {
                self.quickfix_step(true).await;
            }
            "qprev" | "cprev" | "cp" => {
                self.quickfix_step(false).await;
            }
            "qopen" | "copen" => {
                self.open_quickfix();
            }
            "qclose" | "cclose" => {
                self.close_quickfix();
            }
            "qtoggle" => {
                self.toggle_quickfix();
            }
            "qclear" => {
                self.clear_quickfix();
            }
            "qexport" => {
                self.export_quickfix(if arg.is_empty() { None } else { Some(arg) });
            }
            "qimport" => {
                self.import_quickfix(if arg.is_empty() { None } else { Some(arg) });
            }
            "Oil" | "oil" => {
                let dir = if arg.is_empty() {
                    self.active()
                        .kind
                        .file_path()
                        .and_then(|p| p.parent().map(PathBuf::from))
                        .unwrap_or_else(|| self.workspace_root.clone())
                } else {
                    PathBuf::from(arg)
                };
                if let Err(e) = self.open_oil(&dir, true) {
                    self.status_message = format!("oil error: {e}");
                }
            }
            "OilUnpack" | "oilunpack" => self.oil_unpack_at_cursor(),
            "OilArchive" | "oilarchive" => {
                self.oil_archive_at_cursor(if arg.is_empty() { None } else { Some(arg) });
            }
            "Format" | "format" => {
                self.format_active_buffer(false).await;
            }
            "Grapple" | "grapple" => {
                self.execute_grapple_ex_command(arg).await;
            }
            "FindFiles" => self.open_finder(PickerKind::FindFiles),
            "LiveGrep" => self.open_finder(PickerKind::LiveGrep),
            "Buffers" => self.open_finder(PickerKind::Buffers),
            "treesitter" | "TreeSitter" | "TSInstall" | "TSUninstall" | "TSUpdate" => {
                self.execute_treesitter_ex_command(cmd, arg);
            }
            "LspInfo" => {
                let active_lsps: Vec<String> = self.lsp_clients.keys().cloned().collect();
                let buf_info = self.active().language.as_deref().map(|lang| {
                    let resolved = match self.config.lsp.resolve_server(lang, &self.languages) {
                        Some(s) => format!("{lang} -> {}", s.command.display()),
                        None => format!("{lang} -> (none)"),
                    };
                    if let Some(err) = self.lsp_spawn_errors.get(lang) {
                        format!("{resolved} [failed: {err}]")
                    } else {
                        resolved
                    }
                });
                self.status_message = match (active_lsps.is_empty(), buf_info) {
                    (true, Some(info)) => format!("LSP inactive ({info})"),
                    (true, None) => "LSP: no active servers".into(),
                    (false, Some(info)) => {
                        format!("LSP active: {} | {info}", active_lsps.join(", "))
                    }
                    (false, None) => format!("LSP active: {}", active_lsps.join(", ")),
                };
            }
            "LspRestart" => {
                if let Some(lang) = self.active().language.clone() {
                    self.lsp_clients.remove(&lang);
                    self.lsp_spawning.remove(&lang);
                    self.lsp_spawn_errors.remove(&lang);
                    let id = self.active_buffer;
                    self.ensure_lsp_for_buffer(id);
                    self.status_message = format!("LSP restarting for {lang}");
                } else {
                    self.status_message = "LSP: no language detected for current buffer".into();
                }
            }
            "lsp" if arg == "restart" => {
                if let Some(lang) = self.active().language.clone() {
                    self.lsp_clients.remove(&lang);
                    self.lsp_spawning.remove(&lang);
                    self.lsp_spawn_errors.remove(&lang);
                    let id = self.active_buffer;
                    self.ensure_lsp_for_buffer(id);
                    self.status_message = format!("LSP restarting for {lang}");
                } else {
                    self.status_message = "LSP: no language detected for current buffer".into();
                }
            }
            "set" => match arg {
                "nu" | "number" => self.config.show_line_numbers = true,
                "nonu" | "nonumber" => self.config.show_line_numbers = false,
                "rnu" | "relativenumber" => self.config.relative_line_numbers = true,
                "nornu" | "norelativenumber" => self.config.relative_line_numbers = false,
                "wrap" => {
                    self.config.wrap = true;
                    self.active_mut().scroll_col = 0;
                }
                "nowrap" => self.config.wrap = false,
                "wrap!" => {
                    self.config.wrap = !self.config.wrap;
                    if self.config.wrap {
                        self.active_mut().scroll_col = 0;
                    }
                }
                "list" => self.config.listchars.enabled = true,
                "nolist" => self.config.listchars.enabled = false,
                "list!" => self.config.listchars.enabled = !self.config.listchars.enabled,
                "trim" | "trim_trailing_whitespace" => {
                    self.config.trim_trailing_whitespace = true;
                }
                "notrim" | "notrim_trailing_whitespace" => {
                    self.config.trim_trailing_whitespace = false;
                }
                "hide_cmdline" | "cmdheight=0" => self.config.hide_cmdline = true,
                s if s.starts_with("clipboard=") => {
                    self.config.clipboard = s["clipboard=".len()..].to_string();
                }
                "nohide_cmdline" | "cmdheight=1" => self.config.hide_cmdline = false,
                "undofile" => self.config.undofile = true,
                "noundofile" => self.config.undofile = false,
                "undofile!" => self.config.undofile = !self.config.undofile,
                "format_on_save" | "fos" => self.config.format.on_save = true,
                "noformat_on_save" | "nofos" => self.config.format.on_save = false,
                "format_on_save!" | "fos!" => {
                    self.config.format.on_save = !self.config.format.on_save;
                }
                "ic" | "ignorecase" => self.config.ignorecase = true,
                "noic" | "noignorecase" => self.config.ignorecase = false,
                "ic!" | "ignorecase!" => self.config.ignorecase = !self.config.ignorecase,
                "scs" | "smartcase" => self.config.smartcase = true,
                "noscs" | "nosmartcase" => self.config.smartcase = false,
                "scs!" | "smartcase!" => self.config.smartcase = !self.config.smartcase,
                "autosave" => {
                    self.config.auto_save.mode = crate::config::AutoSaveMode::OnModeChange;
                    self.status_message = "auto_save = on_mode_change".into();
                }
                "noautosave" => {
                    self.config.auto_save.mode = crate::config::AutoSaveMode::Off;
                    self.status_message = "auto_save = off".into();
                }
                s if s.starts_with("autosave=") => {
                    let val = &s["autosave=".len()..];
                    if let Some(mode) = crate::config::AutoSaveMode::parse(val) {
                        self.config.auto_save.mode = mode;
                        self.status_message = format!("auto_save = {}", mode.as_str());
                    } else {
                        self.status_message = format!(
                            "Invalid auto_save mode '{val}' (off|on_focus_lost|on_insert_leave|on_mode_change|on_buffer_switch|after_delay)"
                        );
                    }
                }
                "ft?" | "filetype?" => {
                    let cur = self.active().language.as_deref().unwrap_or("");
                    self.status_message = format!("  filetype={cur}");
                }
                s if s.starts_with("ft=") => {
                    self.set_active_filetype(&s["ft=".len()..]);
                }
                s if s.starts_with("filetype=") => {
                    self.set_active_filetype(&s["filetype=".len()..]);
                }
                _ => self.status_message = format!("Unknown option: {arg}"),
            },
            "setlocal" | "setl" => match arg {
                "ft?" | "filetype?" => {
                    let cur = self.active().language.as_deref().unwrap_or("");
                    self.status_message = format!("  filetype={cur}");
                }
                s if s.starts_with("ft=") => {
                    self.set_active_filetype(&s["ft=".len()..]);
                }
                s if s.starts_with("filetype=") => {
                    self.set_active_filetype(&s["filetype=".len()..]);
                }
                _ => self.status_message = format!("Unknown local option: {arg}"),
            },
            "setf" | "setfiletype" => {
                self.set_active_filetype(arg);
            }
            "trim" | "TrimWhitespace" => {
                let removed = self.trim_trailing_whitespace_in_active_buffer();
                self.status_message = format!("Trimmed trailing whitespace on {removed} line(s)");
            }
            _ => {
                if !self.execute_fugitive_ex_command(cmd, arg).await {
                    let msg = format!("Not an editor command: {cmd}");
                    self.status_message = msg.clone();
                    self.upsert_notification(
                        Some("ex:unknown-command".into()),
                        "Command",
                        msg,
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(4)),
                    );
                }
            }
        }
    }

    /// Reinitializes all config-dependent subsystems in-place (theme, keymaps, zen mode,
    /// Tree-sitter registry & highlights, LSP clients/caches, grapple, git caches, popups).
    pub fn apply_config(&mut self, cfg: EditorConfig, langs: LanguagesConfig) {
        self.theme = crate::config::load_theme(&cfg.theme);
        self.keymaps = cfg.keys.compile(cfg.leader);
        self.special_buffers = SpecialBufferRegistry::new(cfg.leader);
        self.saved_line_numbers = cfg.show_line_numbers;
        self.saved_signcolumn = cfg.show_signcolumn;
        self.saved_listchars_enabled = cfg.listchars.enabled;

        let syntax_cfg = cfg.treesitter.to_syntax_config();
        self.config = cfg;
        self.languages = langs;

        // Reinitialize zen mode cleanly from the reloaded config
        self.zen_mode = false;
        if self.config.zen.start_enabled {
            self.toggle_zen_mode();
        }

        // Clear transient key/popup/completion caches that may reference old keymaps or config
        self.pending_custom_keys.clear();
        self.pending_since = None;
        self.clear_cmdline_suggestions();
        self.cmp = None;
        self.cursor_popup = None;
        self.yank_highlight = None;
        self.grapple_store = None;
        self.invalidate_git_completion_caches();

        // Rebuild Tree-sitter registry and re-initialize syntax for all open file buffers
        self.syntax_registry = Arc::new(SyntaxRegistry::with_config(syntax_cfg));
        self.syntax_states.clear();
        self.highlight_cache.clear();

        // Reset LSP clients/caches (old child processes terminate via kill_on_drop)
        self.lsp_clients.clear();
        self.lsp_spawning.clear();
        self.lsp_spawn_errors.clear();
        self.lsp_opened_docs.clear();
        self.hover_cache.clear();
        self.hover_in_flight = None;

        let buffer_ids: Vec<BufferId> = self.buffer_order.clone();
        for id in &buffer_ids {
            if let Some(buf) = self.buffers.get_mut(id) {
                buf.diagnostics.clear();
                buf.highlights.clear();
                if self.config.wrap {
                    buf.scroll_col = 0;
                }
            }
        }
        for id in buffer_ids {
            let is_file = self
                .buffers
                .get(&id)
                .is_some_and(|b| matches!(b.kind, BufferKind::File(_)));
            if is_file {
                self.init_syntax_for_buffer(id);
                if self.config.enable_lsp {
                    self.ensure_lsp_for_buffer(id);
                }
            }
        }
    }

    pub fn reload_config_from_dir(&mut self, dir: &Path) {
        match crate::config::try_load_config_from_dir(dir) {
            Ok((cfg, langs)) => {
                self.apply_config(cfg, langs);
                self.status_message = format!("Reloaded config (theme: {})", self.theme.name);
            }
            Err(e) => {
                self.status_message = format!("Config reload error: {e}");
            }
        }
    }

    pub fn reload_config(&mut self) {
        match crate::config::try_load_config() {
            Ok((cfg, langs)) => {
                self.apply_config(cfg, langs);
                self.status_message = format!("Reloaded config (theme: {})", self.theme.name);
            }
            Err(e) => {
                self.status_message = format!("Config reload error: {e}");
            }
        }
    }

    /// Returns the first modified buffer blocking editor exit (preferring the active buffer).
    fn first_dirty_buffer(&self) -> Option<BufferId> {
        if self.active().dirty {
            return Some(self.active_buffer);
        }
        self.first_other_dirty_buffer()
    }

    /// Returns the first modified buffer other than the currently active buffer.
    fn first_other_dirty_buffer(&self) -> Option<BufferId> {
        self.buffer_order
            .iter()
            .copied()
            .find(|&id| id != self.active_buffer && self.buffers.get(&id).is_some_and(|b| b.dirty))
            .or_else(|| {
                self.buffers
                    .iter()
                    .find_map(|(&id, b)| (id != self.active_buffer && b.dirty).then_some(id))
            })
    }

    fn refuse_quit_for_dirty(&mut self, dirty_id: BufferId) {
        self.status_message = self.dirty_quit_error(dirty_id);
        if dirty_id != self.active_buffer {
            self.switch_buffer(dirty_id);
        }
    }

    fn dirty_quit_error(&self, id: BufferId) -> String {
        if id == self.active_buffer {
            "E37: No write since last change (add ! to override)".into()
        } else {
            let name = self
                .buffers
                .get(&id)
                .map(|b| b.kind.display_name())
                .unwrap_or_else(|| format!("#{id:?}"));
            format!("E162: No write since last change for buffer \"{name}\" (use :qa! to override)")
        }
    }

    /// Prepares the editor to cleanly restart the current executable in-place.
    fn request_restart(&mut self, force: bool, arg: &str) {
        if !force && self.buffers.values().any(|b| b.dirty) {
            self.status_message = "No write since last change (add ! to override)".into();
            return;
        }
        let target_arg = if !arg.is_empty() {
            Some(arg.to_string())
        } else {
            match &self.active().kind {
                BufferKind::File(path) => Some(path.to_string_lossy().into_owned()),
                BufferKind::Oil(dir) => Some(dir.to_string_lossy().into_owned()),
                _ => self
                    .buffer_order
                    .iter()
                    .rev()
                    .find_map(|id| self.buffers.get(id)?.kind.file_path())
                    .map(|p| p.to_string_lossy().into_owned()),
            }
        };
        self.restart_args = target_arg.into_iter().collect();
        self.should_restart = true;
        self.should_quit = true;
    }

    /// Removes trailing spaces and tabs from every line in the active buffer as one undoable transaction.
    /// Returns the number of lines modified.
    pub fn trim_trailing_whitespace_in_active_buffer(&mut self) -> usize {
        self.trim_trailing_whitespace_in_buffer(self.active_buffer)
    }

    pub fn trim_trailing_whitespace_in_buffer(&mut self, id: BufferId) -> usize {
        let Some(buf) = self.buffers.get(&id) else {
            return 0;
        };
        let total = buf.line_count();
        let mut changes = Vec::new();
        for l in 0..total {
            let line_start = buf.rope.line_to_char(l);
            let slice = buf.rope.line(l);
            let mut end = slice.len_chars();
            while end > 0 && matches!(slice.char(end - 1), '\n' | '\r') {
                end -= 1;
            }
            let content_end = end;
            while end > 0 && matches!(slice.char(end - 1), ' ' | '\t') {
                end -= 1;
            }
            if end < content_end {
                changes.push(Change::new(line_start + end, line_start + content_end, ""));
            }
        }
        let count = changes.len();
        if !changes.is_empty() {
            self.apply_tx_to_buffer(
                id,
                Transaction::from_changes(changes),
                "trim trailing whitespace",
                Assoc::Before,
            );
        }
        count
    }

    pub(crate) async fn save_active_buffer(&mut self, path_override: Option<&str>) {
        self.save_active_buffer_with(path_override, false).await;
    }

    /// `:w` / `:w!`: without `force`, refuses (with a `(y/n)` prompt) to clobber a file that
    /// changed on disk since it was read.
    /// Opens the extended command-line split buffer (`q:` or `<C-f>` in Ex mode).
    fn open_command_window(&mut self, initial: Option<&str>) {
        if matches!(self.active().kind, BufferKind::CommandWindow) {
            self.status_message = "Already in command-line window".into();
            return;
        }
        let origin_win = self.windows.active;
        let origin_buf = self.active_buffer;
        self.cmdwin_origin = Some((origin_win, origin_buf));

        let mut lines = self.cmd_history.clone();
        lines.push(initial.unwrap_or("").to_string());
        let text = lines.join("\n");
        let last_line_idx = lines.len().saturating_sub(1);

        let buf_id = self.create_buffer(BufferKind::CommandWindow, &text);
        if let Some(buf) = self.buffers.get_mut(&buf_id) {
            let line_start = buf.rope.line_to_char(last_line_idx);
            let line_end = motion::line_last_char(&buf.rope, last_line_idx, true);
            let pos = if initial.is_some_and(|s| !s.is_empty()) {
                line_end
            } else {
                line_start
            };
            buf.cursors = CursorSet::single(Cursor::point(pos));
        }

        self.windows.split_root(
            SplitDirection::Horizontal,
            SplitPlacement::After,
            buf_id,
            0.25,
        );
        self.sync_active_buffer_from_window();
        self.mode = Mode::Normal;
        self.status_message = "Extended command mode (:w to run current line, :q to close)".into();
    }

    /// Closes the extended command-line split buffer, restores the originating window/buffer,
    /// and returns the trimmed command text from the cursor's line.
    fn close_command_window(&mut self) -> Option<String> {
        if !matches!(self.active().kind, BufferKind::CommandWindow) {
            return None;
        }
        let cmdwin_id = self.active_buffer;
        let cmd_text = {
            let buf = self.active();
            let (line, _) = buf.cursor_line_col(buf.cursors.primary().head);
            buf.rope.line(line).to_string().trim().to_string()
        };

        self.windows.close_active();
        self.buffers.remove(&cmdwin_id);
        self.buffer_order.retain(|&id| id != cmdwin_id);
        self.buffer_history.retain(|&id| id != cmdwin_id);
        if self.previous_buffer == Some(cmdwin_id) {
            self.previous_buffer = None;
        }

        if let Some((origin_win, origin_buf)) = self.cmdwin_origin.take() {
            if self.windows.windows.contains_key(&origin_win) {
                self.windows.active = origin_win;
            }
            if self.buffers.contains_key(&origin_buf) {
                self.active_buffer = origin_buf;
                if let Some(w) = self.windows.windows.get_mut(&self.windows.active) {
                    w.buffer = origin_buf;
                }
            }
        }
        self.sync_active_buffer_from_window();
        Some(cmd_text)
    }

    pub(crate) async fn save_active_buffer_with(
        &mut self,
        path_override: Option<&str>,
        force: bool,
    ) {
        if self
            .cursor_popup
            .as_ref()
            .is_some_and(|p| p.kind == CursorPopupKind::LspRename && p.focused)
        {
            self.lsp_rename_confirm().await;
            return;
        }
        let id = self.active_buffer;
        let kind = self.active().kind.clone();

        match kind {
            BufferKind::CommandWindow => {
                if let Some(cmd) = self.close_command_window()
                    && !cmd.is_empty()
                {
                    Box::pin(self.execute_ex_command(&cmd)).await;
                }
            }
            BufferKind::Quickfix => {
                self.save_quickfix_buffer();
            }
            BufferKind::Oil(_) => {
                if self.archive_views.contains_key(&id) {
                    self.status_message =
                        "oil: archive view is read-only (use <leader>7u or :OilUnpack to extract)"
                            .into();
                    return;
                }
                // Gather all modified oil buffers plus the active oil buffer (mirrors oil.nvim mutator).
                let mut target_ids: Vec<BufferId> = self
                    .oil_views
                    .keys()
                    .copied()
                    .filter(|bid| {
                        !self.archive_views.contains_key(bid)
                            && (*bid == id || self.buffers.get(bid).is_some_and(|b| b.dirty))
                    })
                    .collect();
                target_ids.sort_by_key(|b| b.0);

                if target_ids.is_empty() {
                    return;
                }

                let snapshots: Vec<(OilView, String)> = target_ids
                    .iter()
                    .filter_map(|bid| {
                        let view = self.oil_views.get(bid)?.clone();
                        let text = self.buffers.get(bid)?.text();
                        Some((view, text))
                    })
                    .collect();
                let inputs: Vec<(&OilView, &str)> =
                    snapshots.iter().map(|(v, t)| (v, t.as_str())).collect();

                let ops = match self.oil_cache.try_plan_multi_buffer_operations(&inputs) {
                    Ok(ops) => ops,
                    Err(err) => {
                        let msg = err.to_string();
                        self.pending_oil_ops = None;
                        self.status_message = msg.clone();
                        self.overlay = Some(Overlay::Confirm {
                            title: "Confirm oil.nvim changes (aborted)".into(),
                            lines: vec![
                                format!("Error: {msg}"),
                                String::new(),
                                "Operation aborted. Resolve the issue in the buffer and run :w again.".into(),
                                "Press any key to dismiss.".into(),
                            ],
                        });
                        return;
                    }
                };
                if ops.is_empty() {
                    for bid in &target_ids {
                        if let Some(b) = self.buffers.get_mut(bid) {
                            b.dirty = false;
                        }
                    }
                    self.status_message = "oil: no filesystem changes".into();
                    return;
                }
                let base_dir = if target_ids.len() > 1 {
                    self.workspace_root.clone()
                } else {
                    self.oil_views
                        .get(&id)
                        .map(|v| v.dir.clone())
                        .unwrap_or_else(|| self.workspace_root.clone())
                };
                let mut lines: Vec<String> = ops.iter().map(|o| o.describe(&base_dir)).collect();
                lines.push(String::new());
                lines.push("Apply these filesystem changes? [y/N]".into());
                self.pending_oil_ops = Some((id, ops));
                self.overlay = Some(Overlay::Confirm {
                    title: "Confirm oil.nvim changes".into(),
                    lines,
                });
            }
            BufferKind::File(existing_path) => {
                match self.save_file_buffer(id, &existing_path, path_override, force) {
                    SaveFileOutcome::Written { target, bytes } => {
                        self.status_message = format!("\"{}\" {}B written", target.display(), bytes);
                    }
                    SaveFileOutcome::Conflict => {
                        self.open_prompt(PromptKind::WriteConflict {
                            buffer: id,
                            path_override: path_override.map(str::to_string),
                        });
                    }
                    SaveFileOutcome::Error(e) => {
                        self.status_message = format!("Write error: {e}");
                    }
                }
            }
            BufferKind::Scratch(_) => {
                if let Some(p) = path_override {
                    if self.config.trim_trailing_whitespace {
                        self.trim_trailing_whitespace_in_active_buffer();
                    }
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

    fn save_file_buffer(
        &mut self,
        id: BufferId,
        existing_path: &Path,
        path_override: Option<&str>,
        force: bool,
    ) -> SaveFileOutcome {
        if self.config.trim_trailing_whitespace {
            self.trim_trailing_whitespace_in_buffer(id);
        }
        let target = path_override
            .map(PathBuf::from)
            .unwrap_or_else(|| existing_path.to_path_buf());
        if !force && target == existing_path && self.changed_on_disk_since_read(id) {
            return SaveFileOutcome::Conflict;
        }
        let Some(text) = self.buffers.get(&id).map(Buffer::text) else {
            return SaveFileOutcome::Error("Buffer not found".into());
        };
        let bytes = text.len();
        match std::fs::write(&target, &text) {
            Ok(()) => {
                let lang_opt = if let Some(buf) = self.buffers.get_mut(&id) {
                    buf.mark_saved();
                    if self.config.undofile
                        && buf.undo_tree.nodes().len() > 1
                        && let Some(undo_dir) = self.config.resolved_undo_dir()
                    {
                        let undo_path = vee_core::undo_file_path_for(&undo_dir, &target);
                        let _ = buf.undo_tree.save_compressed(&undo_path, &text);
                    }
                    buf.language.clone()
                } else {
                    None
                };
                if let Ok(meta) = std::fs::metadata(&target)
                    && let Ok(mtime) = meta.modified()
                {
                    self.buffer_mtimes.insert(id, mtime);
                }
                self.buffer_w12_mtimes.remove(&id);
                self.reload_git_base_and_signs(id);
                if let Some(lang) = &lang_opt {
                    if let Some(client) = self.lsp_clients.get(lang) {
                        let _ = client.did_save(&target, Some(&text));
                        let _ = client.did_change_watched_files(&target, 2);
                    }
                }
                // Non-blocking format_after_save: buffer remains 100% responsive while formatting.
                if let Some(lang) = lang_opt
                    && self.config.format.should_format_on_save(&lang)
                {
                    self.dispatch_format_buffer(id, true, Some(target.clone()));
                }
                SaveFileOutcome::Written { target, bytes }
            }
            Err(e) => SaveFileOutcome::Error(e.to_string()),
        }
    }

    /// `:wa` / `:wall` / `:wa!`: writes all modified file-backed buffers.
    pub(crate) async fn save_all_buffers(&mut self, force: bool) -> Vec<BufferId> {
        let mut dirty_files: Vec<(BufferId, PathBuf)> = Vec::new();
        let mut unnamed_dirty = 0usize;
        for &bid in &self.buffer_order {
            let Some(buf) = self.buffers.get(&bid) else {
                continue;
            };
            if !buf.dirty {
                continue;
            }
            match &buf.kind {
                BufferKind::File(path) => dirty_files.push((bid, path.clone())),
                BufferKind::Scratch(_) => unnamed_dirty += 1,
                _ => {}
            }
        }

        let mut written_ids = Vec::new();
        let mut conflicts = 0usize;
        let mut errors: Vec<String> = Vec::new();

        for (bid, path) in dirty_files {
            match self.save_file_buffer(bid, &path, None, force) {
                SaveFileOutcome::Written { .. } => written_ids.push(bid),
                SaveFileOutcome::Conflict => conflicts += 1,
                SaveFileOutcome::Error(e) => {
                    errors.push(format!("{}: {e}", path.display()));
                }
            }
        }

        let mut parts = Vec::new();
        if !written_ids.is_empty() {
            let noun = if written_ids.len() == 1 {
                "buffer"
            } else {
                "buffers"
            };
            parts.push(format!("Wrote {} {noun}", written_ids.len()));
        }
        if conflicts > 0 {
            parts.push(format!(
                "{conflicts} skipped (modified on disk, use :wa!)"
            ));
        }
        if !errors.is_empty() {
            parts.push(format!("{} error(s): {}", errors.len(), errors[0]));
        }
        if unnamed_dirty > 0 {
            parts.push(format!("{unnamed_dirty} unnamed buffer(s) skipped"));
        }

        self.status_message = if parts.is_empty() {
            "No modified buffers to write".into()
        } else {
            parts.join("; ")
        };

        if !written_ids.is_empty() {
            let file_noun = if written_ids.len() == 1 {
                "file"
            } else {
                "files"
            };
            let toast_msg = if conflicts == 0 && errors.is_empty() {
                format!("Saved {} {file_noun}", written_ids.len())
            } else {
                self.status_message.clone()
            };
            self.upsert_notification(
                Some("ex:write-all".into()),
                "Write All",
                toast_msg,
                NotificationLevel::Success,
                Some(std::time::Duration::from_secs(3)),
            );
        }
        written_ids
    }

    async fn format_active_buffer(&mut self, on_save: bool) -> bool {
        self.dispatch_format_buffer(self.active_buffer, on_save, None)
    }

    /// Dispatches formatting asynchronously on a background `tokio::spawn` task so the editor
    /// remains 100% responsive while external formatters or LSP formatting run.
    fn dispatch_format_buffer(
        &mut self,
        buf_id: BufferId,
        on_save: bool,
        save_path: Option<PathBuf>,
    ) -> bool {
        if !self.config.format.enabled {
            if !on_save {
                self.status_message = "Format: disabled in config".into();
            }
            return false;
        }
        let Some(buf) = self.buffers.get(&buf_id) else {
            return false;
        };
        let Some(lang) = buf.language.clone() else {
            if !on_save {
                self.status_message = "Format: unknown language".into();
            }
            return false;
        };
        let buffer_version = buf.version;
        let original = buf.text();
        let file_path = buf.kind.file_path().map(PathBuf::from);
        let resolved = self
            .config
            .format
            .resolve_formatter(&lang, &self.languages)
            .map(|r| {
                let spec = FormatterSpec {
                    command: r.command.to_string_lossy().into_owned(),
                    args: r.args,
                    cwd: Some(self.workspace_root.clone()),
                    timeout_ms: r.timeout_ms,
                };
                (spec, r.display_name)
            });
        let lsp_fallback = self.config.format.lsp_fallback;
        let lsp_client = if lsp_fallback {
            self.lsp_clients
                .get(&lang)
                .filter(|c| c.supports_formatting())
                .cloned()
        } else {
            None
        };
        if resolved.is_none() && (lsp_client.is_none() || file_path.is_none()) {
            return false;
        }

        let lsp_timeout_ms = self.config.format.timeout_ms.max(100);
        let tab_size = self.config.tab_size;

        self.format_seq = self.format_seq.wrapping_add(1);
        let seq = self.format_seq;
        self.format_in_flight.insert(buf_id, seq);
        let tx_out = self.format_ready_tx.clone();

        tokio::spawn(async move {
            let mut ext_err: Option<String> = None;
            if let Some((spec, display_name)) = resolved {
                match run_external_formatter_for_path(&spec, &original, file_path.as_deref()).await
                {
                    Ok(formatted) => {
                        let tx = if formatted != original {
                            diff_to_transaction(&original, &formatted)
                        } else {
                            Transaction::empty()
                        };
                        let _ = tx_out.send(FormatReady {
                            seq,
                            buffer_id: buf_id,
                            buffer_version,
                            on_save,
                            save_path,
                            outcome: FormatOutcome::Applied {
                                tx,
                                formatter_name: display_name,
                            },
                        });
                        return;
                    }
                    Err(e) => {
                        ext_err = Some(format!("Formatter `{display_name}` failed: {e}"));
                    }
                }
            }

            if let (Some(client), Some(path)) = (lsp_client, file_path)
                && let Ok(Ok(edits)) = tokio::time::timeout(
                    std::time::Duration::from_millis(lsp_timeout_ms),
                    client.formatting(&path, tab_size),
                )
                .await
            {
                let rope = ropey::Rope::from_str(&original);
                let changes: Vec<Change> = edits
                    .into_iter()
                    .map(|(sl, sc, el, ec, new_text)| {
                        let from = (motion::line_start_char(&rope, sl) + sc).min(rope.len_chars());
                        let to = (motion::line_start_char(&rope, el) + ec).min(rope.len_chars());
                        Change::new(from, to, new_text)
                    })
                    .collect();
                let tx = if changes.is_empty() {
                    Transaction::empty()
                } else {
                    Transaction::from_changes(changes)
                };
                let _ = tx_out.send(FormatReady {
                    seq,
                    buffer_id: buf_id,
                    buffer_version,
                    on_save,
                    save_path,
                    outcome: FormatOutcome::Applied {
                        tx,
                        formatter_name: "LSP".into(),
                    },
                });
                return;
            }

            let outcome = match ext_err {
                Some(msg) => FormatOutcome::Failed(msg),
                None => FormatOutcome::Skipped,
            };
            let _ = tx_out.send(FormatReady {
                seq,
                buffer_id: buf_id,
                buffer_version,
                on_save,
                save_path,
                outcome,
            });
        });
        true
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

    /// Opens a floating "on cursor" popup backed by a real readonly `Buffer`.
    pub(crate) fn open_cursor_popup(
        &mut self,
        kind: CursorPopupKind,
        title: String,
        text: String,
        highlights: Vec<HighlightSpan>,
    ) {
        self.dismiss_cursor_popup();
        let parent_buffer = self.active_buffer;
        let parent_cursor = self.active().cursors.primary().head;
        let buf_id = self.create_buffer(BufferKind::Scratch(title.clone()), &text);
        if let Some(b) = self.buffers.get_mut(&buf_id) {
            b.readonly = true;
            b.highlights = highlights;
            b.cursors = CursorSet::single(Cursor::point(0));
            b.scroll_line = 0;
            b.scroll_col = 0;
        }
        self.cursor_popup = Some(CursorPopupState {
            kind,
            title,
            buffer_id: buf_id,
            parent_buffer,
            parent_cursor,
            focused: false,
            border: BorderStyle::Rounded,
        });
    }

    /// Converts an LSP UTF-16 column offset on `line` into a Rope char offset.
    fn utf16_col_to_char_offset(rope: &ropey::Rope, line: usize, utf16_col: usize) -> usize {
        let max_line = rope.len_lines().saturating_sub(1);
        let clamped_line = line.min(max_line);
        let line_start = rope.line_to_char(clamped_line);
        let line_slice = rope.line(clamped_line);
        let mut u16_acc = 0usize;
        let mut char_off = 0usize;
        for ch in line_slice.chars() {
            if ch == '\n' || ch == '\r' || u16_acc >= utf16_col {
                break;
            }
            u16_acc += ch.len_utf16();
            char_off += 1;
        }
        (line_start + char_off).min(rope.len_chars())
    }

    /// Converts a char column on `line` to a UTF-16 column offset for LSP requests.
    fn char_col_to_utf16(rope: &ropey::Rope, line: usize, char_col: usize) -> usize {
        if line >= rope.len_lines() {
            return 0;
        }
        rope.line(line)
            .chars()
            .take(char_col)
            .map(char::len_utf16)
            .sum()
    }

    /// Applies an LSP `WorkspaceEdit` (text edits across open & unopened files + resource ops).
    /// Returns `(files_touched, edits_applied)`.
    pub fn apply_workspace_edit(
        &mut self,
        edit: vee_lsp::WorkspaceEdit,
        label: &str,
    ) -> (usize, usize) {
        let mut files_touched = 0usize;
        let mut edits_applied = 0usize;

        for (path, lsp_edits) in edit.file_edits {
            if lsp_edits.is_empty() {
                continue;
            }
            // Find existing open buffer or load the file into a buffer so edits are undoable
            let buf_id = self
                .buffers
                .iter()
                .find_map(|(&id, b)| {
                    b.kind
                        .file_path()
                        .is_some_and(|p| p == path.as_path())
                        .then_some(id)
                })
                .or_else(|| {
                    let text = std::fs::read_to_string(&path).ok()?;
                    let id = self.create_buffer(BufferKind::File(path.clone()), &text);
                    if let Ok(meta) = std::fs::metadata(&path)
                        && let Ok(mtime) = meta.modified()
                    {
                        self.buffer_mtimes.insert(id, mtime);
                    }
                    Some(id)
                });
            let Some(buf_id) = buf_id else {
                continue;
            };
            let changes: Vec<Change> = {
                let rope = &self.buffers[&buf_id].rope;
                lsp_edits
                    .into_iter()
                    .map(|e| {
                        let from = Self::utf16_col_to_char_offset(rope, e.start_line, e.start_col);
                        let to = Self::utf16_col_to_char_offset(rope, e.end_line, e.end_col);
                        Change::new(from.min(to), from.max(to), e.new_text)
                    })
                    .collect()
            };
            if !changes.is_empty() {
                edits_applied += changes.len();
                files_touched += 1;
                self.apply_tx_to_buffer(
                    buf_id,
                    Transaction::from_changes(changes),
                    label,
                    Assoc::Before,
                );
            }
        }

        for op in edit.resource_ops {
            match op {
                vee_lsp::ResourceOp::Create { path, overwrite } => {
                    if overwrite || !path.exists() {
                        if let Some(parent) = path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        let _ = std::fs::write(&path, "");
                    }
                }
                vee_lsp::ResourceOp::Rename {
                    old_path,
                    new_path,
                    overwrite,
                } => {
                    if old_path.exists() && (overwrite || !new_path.exists()) {
                        if let Some(parent) = new_path.parent() {
                            let _ = std::fs::create_dir_all(parent);
                        }
                        if std::fs::rename(&old_path, &new_path).is_ok() {
                            for buf in self.buffers.values_mut() {
                                if buf.kind.file_path() == Some(old_path.as_path()) {
                                    buf.kind = BufferKind::File(new_path.clone());
                                }
                            }
                        }
                    }
                }
                vee_lsp::ResourceOp::Delete { path, recursive } => {
                    if path.is_dir() && recursive {
                        let _ = std::fs::remove_dir_all(&path);
                    } else if path.is_file() {
                        let _ = std::fs::remove_file(&path);
                    }
                }
            }
        }

        if files_touched > 0 {
            self.status_message =
                format!("{label}: applied {edits_applied} edit(s) across {files_touched} file(s)");
        }
        (files_touched, edits_applied)
    }

    async fn lsp_rename_start(&mut self) {
        let Some((lang, path, line, u16_col, word)) = ({
            let buf = self.active();
            let head = buf.cursors.primary().head;
            let (line, col) = buf.cursor_line_col(head);
            let u16_col = Self::char_col_to_utf16(&buf.rope, line, col);
            let word = motion::word_range_at(&buf.rope, head, false)
                .map(|(s, e)| buf.rope.slice(s..e).to_string())
                .unwrap_or_default();
            match (buf.language.clone(), buf.kind.file_path()) {
                (Some(l), Some(p)) => Some((l, p.to_path_buf(), line, u16_col, word)),
                _ => None,
            }
        }) else {
            self.status_message = "LSP rename: not a file buffer".into();
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            self.status_message = format!("LSP rename: no active client for {lang}");
            return;
        };
        if !client.supports_rename() {
            self.status_message = format!("LSP rename: {lang} server does not support rename");
            return;
        }
        let mut initial = word;
        if client.supports_prepare_rename() {
            match client.prepare_rename(&path, line, u16_col).await {
                Ok(Some(prep)) => {
                    if let Some(ph) = prep.placeholder {
                        initial = ph;
                    } else if let Some(r) = prep.range {
                        let rope = &self.active().rope;
                        let s = Self::utf16_col_to_char_offset(rope, r.start_line, r.start_col);
                        let e = Self::utf16_col_to_char_offset(rope, r.end_line, r.end_col);
                        if s < e {
                            initial = rope.slice(s..e).to_string();
                        }
                    }
                }
                Ok(None) => {
                    self.status_message = "LSP rename: symbol cannot be renamed".into();
                    return;
                }
                Err(err) => {
                    self.status_message = format!("LSP prepareRename error: {err}");
                    return;
                }
            }
        }
        self.open_lsp_rename_popup(initial);
    }

    /// Opens an editable floating buffer popup anchored at the cursor for LSP rename input.
    /// Starts in Insert mode at the end of `initial`; `<Esc>` switches to Normal mode inside
    /// the popup for full Vim editing; `<CR>` (or `:w`) confirms; `<Esc>`/`q` in Normal cancels.
    pub(crate) fn open_lsp_rename_popup(&mut self, initial: String) {
        self.dismiss_cursor_popup();
        let parent_buffer = self.active_buffer;
        let parent_cursor = self.active().cursors.primary().head;
        let end_col = initial.chars().count();
        let buf_id = self.create_buffer(BufferKind::Scratch("Rename".into()), &initial);
        if let Some(b) = self.buffers.get_mut(&buf_id) {
            b.readonly = false;
            b.cursors = CursorSet::single(Cursor::point(end_col));
            b.scroll_line = 0;
            b.scroll_col = 0;
            b.begin_undo_group();
        }
        self.cursor_popup = Some(CursorPopupState {
            kind: CursorPopupKind::LspRename,
            title: "Rename".into(),
            buffer_id: buf_id,
            parent_buffer,
            parent_cursor,
            focused: true,
            border: BorderStyle::Rounded,
        });
        self.active_buffer = buf_id;
        self.mode = Mode::Insert;
        self.pending = Pending::None;
        self.cmp = None;
        self.cmp_lsp_pending = None;
    }

    async fn lsp_rename_confirm(&mut self) {
        let new_name = self
            .active()
            .text()
            .lines()
            .next()
            .unwrap_or("")
            .trim()
            .to_string();
        self.dismiss_cursor_popup();
        if !new_name.is_empty() {
            self.lsp_rename_apply(&new_name).await;
        }
    }

    async fn lsp_rename_apply(&mut self, new_name: &str) {
        let Some((lang, path, line, u16_col)) = ({
            let buf = self.active();
            let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
            let u16_col = Self::char_col_to_utf16(&buf.rope, line, col);
            match (buf.language.clone(), buf.kind.file_path()) {
                (Some(l), Some(p)) => Some((l, p.to_path_buf(), line, u16_col)),
                _ => None,
            }
        }) else {
            return;
        };
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };
        match client.rename(&path, line, u16_col, new_name).await {
            Ok(Some(edit)) => {
                self.apply_workspace_edit(edit, "LSP rename");
            }
            Ok(None) => {
                self.status_message = "LSP rename: no edits returned".into();
            }
            Err(err) => {
                self.status_message = format!("LSP rename error: {err}");
            }
        }
    }

    async fn lsp_code_actions(&mut self, only_kinds: Option<&[&str]>, is_visual: bool) {
        let Some((lang, path, sl, sc, el, ec, diags)) = ({
            let buf = self.active();
            let (start_pos, end_pos) = if is_visual {
                let (s, e) = buf.cursors.primary().range();
                (s, (e + 1).min(buf.rope.len_chars()))
            } else {
                let p = buf.cursors.primary().head;
                (p, p)
            };
            let (sl, sc_char) = buf.cursor_line_col(start_pos);
            let (el, ec_char) = buf.cursor_line_col(end_pos);
            let sc = Self::char_col_to_utf16(&buf.rope, sl, sc_char);
            let ec = Self::char_col_to_utf16(&buf.rope, el, ec_char);
            match (buf.language.clone(), buf.kind.file_path()) {
                (Some(l), Some(p)) => {
                    Some((l, p.to_path_buf(), sl, sc, el, ec, buf.diagnostics.clone()))
                }
                _ => None,
            }
        }) else {
            self.status_message = "LSP code action: not a file buffer".into();
            return;
        };
        if is_visual {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
        }
        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            self.status_message = format!("LSP code action: no active client for {lang}");
            return;
        };
        if !client.supports_code_action() {
            self.status_message = format!("LSP: {lang} server does not support code actions");
            return;
        }
        match client
            .code_actions(&path, sl, sc, el, ec, only_kinds, &diags)
            .await
        {
            Ok(items) if items.is_empty() => {
                let label = only_kinds
                    .and_then(|k| k.first().copied())
                    .unwrap_or("code action");
                self.status_message = format!("LSP: no {label} actions available");
            }
            Ok(mut items) if only_kinds.is_some() && items.len() == 1 => {
                let item = items.remove(0);
                self.execute_code_action_item(&lang, item).await;
            }
            Ok(items) => {
                let title = match only_kinds.and_then(|k| k.first().copied()) {
                    Some("refactor.extract") => "LSP Extract".to_string(),
                    Some("refactor.inline") => "LSP Inline".to_string(),
                    _ => "LSP Code Actions".to_string(),
                };
                self.open_code_action_menu(title, lang, items);
            }
            Err(err) => {
                self.status_message = format!("LSP codeAction error: {err}");
            }
        }
    }

    pub(crate) fn open_code_action_menu(
        &mut self,
        title: String,
        language: String,
        items: Vec<vee_lsp::CodeActionItem>,
    ) {
        self.code_action_menu = Some(CodeActionMenuState {
            title,
            language,
            items,
            selected: 0,
        });
        self.sync_code_action_overlay();
    }

    fn sync_code_action_overlay(&mut self) {
        let Some(menu) = &self.code_action_menu else {
            return;
        };
        let mut lines = Vec::with_capacity(menu.items.len() + 2);
        for (i, item) in menu.items.iter().enumerate() {
            let marker = if i == menu.selected { "▶" } else { " " };
            let star = if item.is_preferred { " ★" } else { "" };
            let kind_tag = item
                .kind
                .as_deref()
                .map(|k| format!("[{k}] "))
                .unwrap_or_default();
            lines.push(format!(
                "{marker} {}. {kind_tag}{}{star}",
                i + 1,
                item.title
            ));
        }
        lines.push(String::new());
        lines.push("j/k: navigate · <CR>/1-9: apply · <Esc>/q: cancel".into());
        self.overlay = Some(Overlay::Popup {
            title: menu.title.clone(),
            lines,
        });
    }

    async fn handle_code_action_menu_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.code_action_menu = None;
                self.overlay = None;
            }
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = (menu.selected + 1) % menu.items.len();
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(menu) = &mut self.code_action_menu
                    && !menu.items.is_empty()
                {
                    menu.selected = menu.selected.checked_sub(1).unwrap_or(menu.items.len() - 1);
                }
                self.sync_code_action_overlay();
            }
            KeyCode::Enter => {
                if let Some(mut menu) = self.code_action_menu.take() {
                    self.overlay = None;
                    if menu.selected < menu.items.len() {
                        let item = menu.items.remove(menu.selected);
                        self.execute_code_action_item(&menu.language, item).await;
                    }
                }
            }
            KeyCode::Char(d @ '1'..='9') => {
                let idx = (d as usize) - ('1' as usize);
                if let Some(mut menu) = self.code_action_menu.take() {
                    self.overlay = None;
                    if idx < menu.items.len() {
                        let item = menu.items.remove(idx);
                        self.execute_code_action_item(&menu.language, item).await;
                    }
                }
            }
            _ => {}
        }
    }

    async fn execute_code_action_item(
        &mut self,
        language: &str,
        mut item: vee_lsp::CodeActionItem,
    ) {
        let client = self.lsp_clients.get(language).cloned();
        if item.edit.is_none()
            && let Some(c) = &client
            && c.supports_code_action_resolve()
            && let Ok(Some(resolved)) = c.resolve_code_action(item.raw.clone()).await
        {
            item = resolved;
        }
        let title = item.title.clone();
        if let Some(edit) = item.edit {
            self.apply_workspace_edit(edit, &title);
        }
        if let Some((cmd, args)) = item.command
            && let Some(c) = client
        {
            if let Err(err) = c.execute_command(&cmd, args).await {
                self.status_message = format!("LSP executeCommand error: {err}");
            }
        }
    }

    /// Shows all diagnostics on the current line in a rounded cursor-anchored floating popup (`<leader>e`).
    /// Pressing `<leader>e` a second time while open focuses the popup (matching double-`K` hover).
    pub fn show_diagnostic_float(&mut self) {
        if self
            .cursor_popup
            .as_ref()
            .is_some_and(|p| p.kind == CursorPopupKind::DiagnosticFloat && !p.focused)
        {
            self.focus_cursor_popup();
            return;
        }

        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let mut line_diags: Vec<vee_core::Diagnostic> = self
            .active()
            .diagnostics
            .iter()
            .filter(|d| cur_line >= d.line && cur_line <= d.end_line.max(d.line))
            .cloned()
            .collect();
        if line_diags.is_empty() {
            self.status_message = "No diagnostics on current line".into();
            return;
        }
        line_diags.sort_by_key(|d| (d.severity, d.col));

        let max_inner_w = (self.last_surface_size.0 as usize)
            .saturating_sub(6)
            .clamp(24, 84);
        let nerd = self.config.nerd_font;
        let mut out = String::new();
        let mut highlights = Vec::new();

        for (idx, d) in line_diags.iter().enumerate() {
            if idx > 0 {
                out.push('\n');
            }
            let (icon, label, scope) = match d.severity {
                DiagnosticSeverity::Error => {
                    (if nerd { "󰅚" } else { "E" }, "ERROR", "diagnostic.error")
                }
                DiagnosticSeverity::Warning => {
                    (if nerd { "󰀪" } else { "W" }, "WARN", "diagnostic.warning")
                }
                DiagnosticSeverity::Info => {
                    (if nerd { "󰋽" } else { "I" }, "INFO", "diagnostic.info")
                }
                DiagnosticSeverity::Hint => {
                    (if nerd { "󰌶" } else { "H" }, "HINT", "diagnostic.hint")
                }
            };

            let hdr_start = out.len();
            out.push_str(&format!("{icon} {label}"));
            let hdr_end = out.len();
            highlights.push(HighlightSpan {
                start_byte: hdr_start,
                end_byte: hdr_end,
                capture: std::borrow::Cow::Borrowed(scope),
            });

            if d.source.is_some() || d.code.is_some() {
                let meta_start = out.len();
                out.push_str(" [");
                if let Some(src) = &d.source {
                    out.push_str(src);
                    if d.code.is_some() {
                        out.push(' ');
                    }
                }
                if let Some(code) = &d.code {
                    out.push_str(code);
                }
                out.push(']');
                let meta_end = out.len();
                highlights.push(HighlightSpan {
                    start_byte: meta_start,
                    end_byte: meta_end,
                    capture: std::borrow::Cow::Borrowed("comment"),
                });
            }
            out.push('\n');

            for raw_line in d.message.lines() {
                for wrapped in Self::wrap_popup_line(raw_line, max_inner_w) {
                    out.push_str(&wrapped);
                    out.push('\n');
                }
            }
        }
        if out.ends_with('\n') {
            out.pop();
        }

        self.open_cursor_popup(
            CursorPopupKind::DiagnosticFloat,
            "Diagnostics".into(),
            out,
            highlights,
        );
    }

    fn wrap_popup_line(line: &str, max_w: usize) -> Vec<String> {
        if line.chars().count() <= max_w || max_w < 8 {
            return vec![line.to_string()];
        }
        let mut result = Vec::new();
        let mut current = String::new();
        let mut cur_len = 0usize;
        for word in line.split_inclusive(' ') {
            let wlen = word.chars().count();
            if cur_len > 0 && cur_len + wlen > max_w {
                result.push(current.trim_end().to_string());
                current.clear();
                cur_len = 0;
            }
            if wlen > max_w {
                for ch in word.chars() {
                    if cur_len >= max_w {
                        result.push(std::mem::take(&mut current));
                        cur_len = 0;
                    }
                    current.push(ch);
                    cur_len += 1;
                }
            } else {
                current.push_str(word);
                cur_len += wlen;
            }
        }
        if !current.is_empty() || result.is_empty() {
            result.push(current.trim_end().to_string());
        }
        result
    }

    /// Enters (focuses) the active cursor popup so regular Vim motions navigate inside its buffer.
    pub(crate) fn focus_cursor_popup(&mut self) {
        if let Some(popup) = &mut self.cursor_popup {
            if !popup.focused {
                popup.focused = true;
                self.active_buffer = popup.buffer_id;
                self.mode = Mode::Normal;
                self.pending = Pending::None;
            }
        }
    }

    /// Dismisses the active cursor popup, restoring `parent_buffer` if it was focused.
    pub(crate) fn dismiss_cursor_popup(&mut self) {
        if let Some(popup) = self.cursor_popup.take() {
            if self.active_buffer == popup.buffer_id {
                self.active_buffer = popup.parent_buffer;
                self.mode = Mode::Normal;
                self.pending = Pending::None;
            }
            self.buffers.remove(&popup.buffer_id);
            self.buffer_order.retain(|&id| id != popup.buffer_id);
            self.highlight_cache.remove(&popup.buffer_id);
            self.syntax_states.remove(&popup.buffer_id);
        }
    }

    /// Auto-dismisses an unfocused cursor popup if the cursor moved, buffer changed, or mode left Normal.
    fn maybe_auto_dismiss_cursor_popup(&mut self) {
        let should_dismiss = match &self.cursor_popup {
            Some(popup) if !popup.focused => {
                self.active_buffer != popup.parent_buffer
                    || self.active().cursors.primary().head != popup.parent_cursor
                    || self.mode != Mode::Normal
            }
            _ => false,
        };
        if should_dismiss {
            self.dismiss_cursor_popup();
        }
    }

    /// Opens an LSP hover cursor popup with Tree-sitter + Markdown syntax highlighting.
    pub fn open_lsp_hover_popup(&mut self, text: String, default_lang: Option<&str>) {
        let highlights = highlight_lsp_hover(&text, default_lang, &self.syntax_registry);
        self.open_cursor_popup(
            CursorPopupKind::LspHover,
            "LSP Hover".into(),
            text,
            highlights,
        );
    }

    fn git_preview_current_hunk(&mut self) {
        if let Some(popup) = &self.cursor_popup {
            if popup.kind == CursorPopupKind::GitHunkPreview {
                if !popup.focused {
                    self.focus_cursor_popup();
                }
                return;
            }
        }
        if let Some(hunk) = self.current_hunk() {
            let text = hunk.unified_preview().join("\n");
            let highlights = vee_git::highlight_git_diff(&text);
            self.open_cursor_popup(
                CursorPopupKind::GitHunkPreview,
                "Git Hunk Preview".into(),
                text,
                highlights,
            );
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
                let text = out.lines().take(12).collect::<Vec<_>>().join("\n");
                self.open_cursor_popup(
                    CursorPopupKind::GitBlameLine,
                    format!("Git Blame (line {line_1})"),
                    text,
                    Vec::new(),
                );
            }
        }
    }

    fn jump_diagnostic(&mut self, forward: bool, severity_filter: Option<DiagnosticSeverity>) {
        let cur_line = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head)
            .0;
        let diags: Vec<_> = self
            .active()
            .diagnostics
            .iter()
            .filter(|d| severity_filter.is_none_or(|s| d.severity == s))
            .cloned()
            .collect();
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
        // Pressing `K` a second time while LSP hover is open focuses the hover buffer
        // so regular Vim motions can navigate inside it.
        if let Some(popup) = &self.cursor_popup {
            if popup.kind == CursorPopupKind::LspHover {
                if !popup.focused {
                    self.focus_cursor_popup();
                }
                return;
            }
        }
        let buf_id = self.active_buffer;
        let (buf_version, cursor_head, line, col, lang, path) = {
            let b = self.active();
            let head = b.cursors.primary().head;
            let (line, col) = b.cursor_line_col(head);
            let (Some(lang), Some(path)) =
                (b.language.clone(), b.kind.file_path().map(PathBuf::from))
            else {
                return;
            };
            (b.version, head, line, col, lang, path)
        };

        // Nanosecond fast path: range-aware cache hit for this `(buffer_id, version)`
        if let Some((text, highlights)) = self.hover_cache_lookup(buf_id, buf_version, line, col) {
            let text = text.to_string();
            let highlights = (**highlights).clone();
            self.open_cursor_popup(
                CursorPopupKind::LspHover,
                "LSP Hover".into(),
                text,
                highlights,
            );
            return;
        }

        let Some(client) = self.lsp_clients.get(&lang).cloned() else {
            return;
        };

        // Non-blocking async hover: offload both LSP roundtrip and Tree-sitter highlighting
        // so the editor remains 100% responsive while waiting for the language server.
        self.hover_request_seq = self.hover_request_seq.wrapping_add(1);
        let seq = self.hover_request_seq;
        self.hover_in_flight = Some(seq);
        let tx = self.hover_ready_tx.clone();
        let registry = self.syntax_registry.clone();
        tokio::spawn(async move {
            let result = match client.hover_detailed(&path, line, col).await {
                Ok(Some(resp)) => {
                    let highlights =
                        Arc::new(highlight_lsp_hover(&resp.text, Some(&lang), &registry));
                    let text: Arc<str> = Arc::from(resp.text);
                    Some((resp.range, text, highlights))
                }
                _ => None,
            };
            let _ = tx.send(HoverReady {
                seq,
                buffer_id: buf_id,
                buffer_version: buf_version,
                cursor_head,
                line,
                col,
                result,
            });
        });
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
                        relative_path: None,
                        line: Some(l),
                        col: Some(c),
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: None,
                        preview_override: None,
                        git_status: None,
                        frecency: None,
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
                        relative_path: None,
                        line: Some(l),
                        col: Some(0),
                        line_content: None,
                        match_ranges: Vec::new(),
                        buffer_id: Some(self.active_buffer),
                        preview_override: None,
                        git_status: None,
                        frecency: None,
                    })
                    .collect();
            }
            self.update_finder_results();
        }
    }

    /// Evaluates fast local `cmp` sources (`path`, `buffer`) synchronously and dispatches
    /// `lsp` completion asynchronously (non-blocking) so Insert mode typing never stalls.
    pub async fn trigger_cmp(&mut self, manual: bool) {
        if !self.config.cmp.enabled
            || self
                .cursor_popup
                .as_ref()
                .is_some_and(|p| p.kind == CursorPopupKind::LspRename && p.focused)
        {
            self.cmp = None;
            self.cmp_lsp_pending = None;
            return;
        }
        let bid = self.active_buffer;
        let ver = self.active().version;
        let (line, col) = self
            .active()
            .cursor_line_col(self.active().cursors.primary().head);

        // Immediately evaluate fast local sources (`path`, `buffer`)
        let (items, prefix) = {
            let buf = self.active();
            let ctx = crate::cmp::CompletionContext {
                rope: &buf.rope,
                buffer_kind: &buf.kind,
                workspace_root: &self.workspace_root,
                cursor_line: line,
                cursor_col: col,
                has_lsp: false,
                manual,
                lsp_items: &[],
            };
            (
                crate::cmp::collect_completions(&self.config.cmp, &ctx),
                crate::cmp::active_completion_prefix(&buf.rope, line, col),
            )
        };

        if items.is_empty() {
            self.cmp = None;
        } else {
            let mut next = crate::cmp::CmpState::new(items, prefix, line, col);
            if let Some(prev) = &self.cmp
                && prev.anchor_line == line
                && prev.anchor_col <= col
            {
                next.anchor_col = prev.anchor_col;
            }
            self.cmp = Some(next);
        }

        // Dispatch non-blocking LSP completion request if an LSP client is attached
        self.cmp_lsp_pending = None;
        let lsp_enabled = self
            .config
            .cmp
            .sources
            .iter()
            .any(|s| s.enabled && matches!(s.name.as_str(), "lsp" | "nvim_lsp"));
        if lsp_enabled
            && let (Some(lang), Some(path)) = (
                self.active().language.clone(),
                self.active().kind.file_path().map(PathBuf::from),
            )
            && let Some(client) = self.lsp_clients.get(&lang).cloned()
        {
            let (tx, rx) = tokio::sync::oneshot::channel();
            self.cmp_lsp_pending = Some((bid, ver, line, col, manual, rx));
            tokio::spawn(async move {
                if let Ok(items) = client.completion(&path, line, col).await {
                    let _ = tx.send(items);
                }
            });
        }
    }

    fn autopairs_active(&self) -> bool {
        self.config.autopairs.enabled
            && !(self.config.autopairs.disable_in_oil
                && matches!(self.active().kind, BufferKind::Oil(_)))
    }

    fn insert_newline_at_cursors(&mut self, label: &str) {
        if self.autopairs_active() && self.config.autopairs.map_cr {
            let id = self.active_buffer;
            let rope = self.active().rope.clone();
            let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
            let tab_size = self.config.tab_size;
            let check_ts = self.config.autopairs.check_ts;
            let language = self.active().language.clone();
            let plan = crate::autopairs::plan_enter(
                &rope,
                &cursors,
                tab_size,
                language.as_deref(),
                |char_pos| {
                    if !check_ts {
                        return None;
                    }
                    let byte_pos = rope.char_to_byte(char_pos.min(rope.len_chars()));
                    self.syntax_states
                        .get(&id)
                        .and_then(|st| st.enclosing_block_start_row(byte_pos))
                },
            );
            self.apply_autopair_plan(plan, label);
        } else {
            self.insert_text_at_all_cursors("\n");
        }
    }

    fn apply_autopair_plan(&mut self, plan: crate::autopairs::AutopairEditPlan, label: &str) {
        let primary_idx = self.active().cursors.primary_index();
        if !plan.tx.is_empty() {
            self.apply_tx(plan.tx, label, Assoc::After);
        }
        let max_len = self.active().rope.len_chars();
        let next: Vec<Cursor> = plan
            .next_cursors
            .into_iter()
            .map(|p| Cursor::point(p.min(max_len)))
            .collect();
        if !next.is_empty() {
            self.active_mut().cursors = CursorSet::from_cursors(
                next,
                primary_idx.min(self.active().cursors.len().saturating_sub(1)),
            );
        }
    }

    fn replace_cmp_text(&mut self, replace_len: usize, text: &str) {
        let changes: Vec<Change> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| {
                let start = c.head.saturating_sub(replace_len);
                Change::new(start, c.head, text.to_string())
            })
            .collect();
        self.apply_tx(Transaction::from_changes(changes), "complete", Assoc::After);
    }

    async fn finish_cmp_confirm(&mut self, item: &crate::cmp::CompletionItem) {
        // `nvim-autopairs` cmp integration: append `()` after callable LSP completions
        let is_callable = item.source == "lsp"
            && (matches!(
                item.kind,
                vee_ui::CompletionKind::Function
                    | vee_ui::CompletionKind::Method
                    | vee_ui::CompletionKind::Constructor
            ) || item.label.ends_with("()")
                || item.detail.starts_with("fn(")
                || item.detail.starts_with("func(")
                || item.detail.starts_with("def ")
                || item.detail.contains("Function")
                || item.detail.contains("Method"));
        if is_callable
            && self.autopairs_active()
            && self.config.autopairs.cmp_confirm_parens
            && !item.insert_text.ends_with(')')
            && !item.insert_text.ends_with('(')
        {
            let rope = self.active().rope.clone();
            let cursors: Vec<Cursor> = self.active().cursors.cursors().to_vec();
            let cfg = self.config.autopairs.clone();
            let next_is_paren = cursors
                .first()
                .and_then(|c| (c.head < rope.len_chars()).then(|| rope.char(c.head)))
                == Some('(');
            if !next_is_paren {
                let plan = crate::autopairs::plan_char_input(&rope, &cursors, '(', &cfg, |_| false);
                self.apply_autopair_plan(plan, "autopair cmp");
            }
        }
        let is_dir_path = item.source == "path" && item.insert_text.ends_with('/');
        if is_dir_path && self.config.cmp.auto_trigger {
            self.trigger_cmp(false).await;
        }
    }

    // ========================================================================
    // Helpers
    // ========================================================================

    fn open_oil_parent_of_active(&mut self) {
        if let Some(aview) = self.archive_views.get(&self.active_buffer).cloned() {
            if let Some(parent_inner) = aview.parent_inner_dir() {
                let next = aview.navigate(&parent_inner);
                self.open_archive_view(next);
            } else {
                let parent_dir = aview
                    .archive_path
                    .parent()
                    .unwrap_or(&self.workspace_root)
                    .to_path_buf();
                let archive_name = aview
                    .archive_path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned());
                let _ = self.open_oil_selecting(&parent_dir, true, archive_name.as_deref());
            }
            return;
        }
        let (target_dir, select_entry) = match &self.active().kind {
            BufferKind::File(p) => (
                p.parent().map(PathBuf::from),
                p.file_name().map(|n| n.to_string_lossy().into_owned()),
            ),
            BufferKind::Oil(d) => (
                d.parent().map(PathBuf::from),
                d.file_name().map(|n| n.to_string_lossy().into_owned()),
            ),
            _ => (Some(self.workspace_root.clone()), None),
        };
        let target_dir = target_dir.unwrap_or_else(|| self.workspace_root.clone());
        let show = self
            .oil_views
            .get(&self.active_buffer)
            .map(|v| v.show_hidden)
            .unwrap_or(true);
        let _ = self.open_oil_selecting(&target_dir, show, select_entry.as_deref());
    }

    /// Returns the character length of an oil entry ID prefix (`/001 `) on `line_idx`, or `0`.
    fn oil_line_prefix_len(rope: &ropey::Rope, line_idx: usize) -> usize {
        if line_idx >= rope.len_lines() {
            return 0;
        }
        let slice = rope.line(line_idx);
        let cow: std::borrow::Cow<'_, str> = match slice.as_str() {
            Some(s) => std::borrow::Cow::Borrowed(s),
            None => std::borrow::Cow::Owned(slice.to_string()),
        };
        let line = cow.trim_end_matches(['\n', '\r']);
        if let Some(rest) = line.strip_prefix('/')
            && let Some((id_str, _)) = rest.split_once(' ')
            && !id_str.is_empty()
            && id_str.bytes().all(|b| b.is_ascii_digit())
        {
            return 1 + id_str.len() + 1;
        }
        0
    }

    /// Moves cursor vertically in an oil buffer while preserving visible column across lines
    /// that may have different concealed `/NNN ` prefix lengths (`../`, `/001 file`, `new_file`).
    fn oil_move_to_line(
        rope: &ropey::Rope,
        head: usize,
        target_line: usize,
        sticky_col: &mut Option<usize>,
        insert_mode: bool,
    ) -> usize {
        let len = rope.len_chars();
        let cur_line = rope.char_to_line(head.min(len));
        let cur_prefix = Self::oil_line_prefix_len(rope, cur_line);
        let cur_vis_col = head
            .saturating_sub(rope.line_to_char(cur_line))
            .saturating_sub(cur_prefix);
        let desired = *sticky_col.get_or_insert(cur_vis_col);
        let total = motion::effective_line_count(rope).max(1);
        let target = target_line.min(total - 1);
        let target_prefix = Self::oil_line_prefix_len(rope, target);
        let target_min = rope.line_to_char(target) + target_prefix;
        let target_max = motion::line_last_char(rope, target, insert_mode).max(target_min);
        (target_min + desired).min(target_max)
    }

    fn oil_move_down(
        rope: &ropey::Rope,
        head: usize,
        count: usize,
        sticky_col: &mut Option<usize>,
        insert_mode: bool,
    ) -> usize {
        let cur_line = rope.char_to_line(head.min(rope.len_chars()));
        Self::oil_move_to_line(
            rope,
            head,
            cur_line.saturating_add(count),
            sticky_col,
            insert_mode,
        )
    }

    fn oil_move_up(
        rope: &ropey::Rope,
        head: usize,
        count: usize,
        sticky_col: &mut Option<usize>,
        insert_mode: bool,
    ) -> usize {
        let cur_line = rope.char_to_line(head.min(rope.len_chars()));
        Self::oil_move_to_line(
            rope,
            head,
            cur_line.saturating_sub(count),
            sticky_col,
            insert_mode,
        )
    }

    /// In oil buffers, starting a backward word motion from the first visible character of a line
    /// rewinds to `line_start` so the motion crosses cleanly to the previous line instead of
    /// getting trapped inside the concealed `/NNN ` prefix.
    fn oil_backward_word_start(rope: &ropey::Rope, is_oil: bool, head: usize) -> usize {
        if !is_oil {
            return head;
        }
        let line = rope.char_to_line(head.min(rope.len_chars()));
        let line_start = rope.line_to_char(line);
        let prefix = Self::oil_line_prefix_len(rope, line);
        if prefix > 0 && head <= line_start + prefix {
            line_start
        } else {
            head
        }
    }

    /// In oil buffers, if a forward word-end motion (`e`/`E`) lands inside the concealed `/NNN `
    /// prefix on a new line, advance to the end of the first visible word on that line.
    fn oil_adjust_word_end_forward(
        rope: &ropey::Rope,
        is_oil: bool,
        pos: usize,
        big_word: bool,
        spider: Option<motion::SpiderOptions>,
    ) -> usize {
        if !is_oil {
            return pos;
        }
        let line = rope.char_to_line(pos.min(rope.len_chars()));
        let line_start = rope.line_to_char(line);
        let prefix = Self::oil_line_prefix_len(rope, line);
        if prefix > 0 && pos < line_start + prefix {
            let before_name = line_start + prefix - 1;
            if let Some(opts) = spider {
                motion::spider_move_e(rope, before_name, 1, opts)
            } else {
                motion::move_word_end(rope, before_name, 1, big_word)
            }
        } else {
            pos
        }
    }

    /// Runs `find_char_on_line_ex` while ignoring matches inside the concealed `/NNN ` prefix.
    fn oil_find_char_on_line(
        rope: &ropey::Rope,
        is_oil: bool,
        head: usize,
        ch: char,
        forward: bool,
        till: bool,
        count: usize,
        repeat: bool,
    ) -> Option<usize> {
        let pos = motion::find_char_on_line_ex(rope, head, ch, forward, till, count, repeat)?;
        if is_oil {
            let line = rope.char_to_line(pos.min(rope.len_chars()));
            let min_pos = rope.line_to_char(line) + Self::oil_line_prefix_len(rope, line);
            if pos < min_pos {
                return None;
            }
        }
        Some(pos)
    }

    /// Returns `true` if `kind` uses concealed `/<digits> ` line ID prefixes (`Oil` and `Quickfix`).
    fn has_concealed_id_prefix(kind: &BufferKind) -> bool {
        matches!(kind, BufferKind::Oil(_) | BufferKind::Quickfix)
    }

    /// Keeps cursors out of the concealed `/001 ` ID prefix in oil and quickfix buffers,
    /// while preserving `sticky_col` so vertical navigation matches normal buffers.
    fn clamp_oil_cursors(&mut self) {
        if !Self::has_concealed_id_prefix(&self.active().kind) {
            return;
        }
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        let buf = self.active_mut();
        let rope = &buf.rope;
        let len = rope.len_chars();
        let mut updated = Vec::with_capacity(buf.cursors.len());
        for c in buf.cursors.cursors() {
            let clamped_head = c.head.min(len);
            let line = rope.char_to_line(clamped_head);
            let min_pos = rope.line_to_char(line) + Self::oil_line_prefix_len(rope, line);
            let new_head = clamped_head.max(min_pos).min(len);
            let mut next = if is_visual {
                let clamped_anchor = c.anchor.min(len);
                let a_line = rope.char_to_line(clamped_anchor);
                let a_min = rope.line_to_char(a_line) + Self::oil_line_prefix_len(rope, a_line);
                let new_anchor = clamped_anchor.max(a_min).min(len);
                Cursor::selection(new_anchor, new_head)
            } else {
                Cursor::point(new_head)
            };
            next.sticky_col = c.sticky_col;
            updated.push(next);
        }
        let primary_idx = buf.cursors.primary_index();
        let mut set = CursorSet::from_cursors(updated, primary_idx);
        set.clamp_all(len);
        buf.cursors = set;
    }

    pub fn toggle_zen_mode(&mut self) {
        self.zen_mode = !self.zen_mode;
        if self.zen_mode {
            self.saved_line_numbers = self.config.show_line_numbers;
            self.saved_signcolumn = self.config.show_signcolumn;
            self.saved_listchars_enabled = self.config.listchars.enabled;
            self.config.show_line_numbers = self.config.zen.show_line_numbers;
            self.config.show_signcolumn = self.config.zen.show_signcolumn;
            self.config.listchars.enabled = self.config.zen.show_listchars;
            self.status_message = "Zen mode: ON".into();
        } else {
            self.config.show_line_numbers = self.saved_line_numbers;
            self.config.show_signcolumn = self.saved_signcolumn;
            self.config.listchars.enabled = self.saved_listchars_enabled;
            self.status_message = "Zen mode: OFF".into();
        }
    }

    // ========================================================================
    // `hop.nvim` jump motions (`sd`, `sf`, `sl`, `s/`)
    // ========================================================================

    fn hop_visible_line_range(&self) -> (usize, usize) {
        let buf = self.active();
        let total = buf.line_count();
        let start = buf.scroll_line.min(total);
        let height = self.last_viewport_height.max(1);
        let end = (start + height).min(total);
        (start, end)
    }

    /// `hop.hint_camel_case` (`sd`): hints all camelCase / snake_case / word starts in the viewport.
    pub fn start_hop_word(&mut self, for_visual: bool) {
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let prefix = if is_oil {
                Self::oil_line_prefix_len(&buf.rope, line_idx)
            } else {
                0
            };
            let s = buf.rope.line(line_idx).to_string();
            let trimmed = s.trim_end_matches(['\n', '\r']);
            let visible = trimmed.get(prefix..).unwrap_or("");
            for rel_col in motion::camel_case_positions(visible) {
                let col = prefix + rel_col;
                raw.push((line_start + col, line_idx, col));
            }
        }
        self.activate_hop_targets(raw, for_visual);
    }

    /// `hop.hint_char1` (`sf`): hints all occurrences of `target` in the viewport.
    pub fn start_hop_char1(&mut self, target: char, for_visual: bool) {
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let ci = self.config.hop.case_insensitive;
        let target_cmp = if ci {
            target.to_lowercase().next().unwrap_or(target)
        } else {
            target
        };
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let prefix = if is_oil {
                Self::oil_line_prefix_len(&buf.rope, line_idx)
            } else {
                0
            };
            for (col, ch) in buf.rope.line(line_idx).chars().enumerate() {
                if ch == '\n' || ch == '\r' {
                    break;
                }
                if col < prefix {
                    continue;
                }
                let cmp = if ci {
                    ch.to_lowercase().next().unwrap_or(ch)
                } else {
                    ch
                };
                if cmp == target_cmp {
                    raw.push((line_start + col, line_idx, col));
                }
            }
        }
        self.activate_hop_targets(raw, for_visual);
    }

    /// `hop.hint_lines` (`sl`): hints the first non-blank character of every visible line.
    pub fn start_hop_lines(&mut self, for_visual: bool) {
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let (pos, col) = if is_oil {
                let prefix = Self::oil_line_prefix_len(&buf.rope, line_idx);
                (line_start + prefix, prefix)
            } else {
                let p = motion::line_first_non_blank(&buf.rope, line_idx);
                (p, p.saturating_sub(line_start))
            };
            raw.push((pos, line_idx, col));
        }
        self.activate_hop_targets(raw, for_visual);
    }

    /// `hop.hint_patterns` (`s/`): hints all occurrences of `pattern` in the viewport.
    pub fn start_hop_pattern(&mut self, pattern: &str, for_visual: bool) {
        if pattern.is_empty() {
            return;
        }
        let (start_line, end_line) = self.hop_visible_line_range();
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let ci = self.config.hop.case_insensitive;
        let needle = if ci {
            pattern.to_lowercase()
        } else {
            pattern.to_string()
        };
        let mut raw = Vec::new();
        for line_idx in start_line..end_line {
            let line_start = buf.rope.line_to_char(line_idx);
            let prefix = if is_oil {
                Self::oil_line_prefix_len(&buf.rope, line_idx)
            } else {
                0
            };
            let raw_line = buf.rope.line(line_idx).to_string();
            let trimmed = raw_line.trim_end_matches(['\n', '\r']);
            let visible = trimmed.get(prefix..).unwrap_or("");
            let hay = if ci {
                visible.to_lowercase()
            } else {
                visible.to_string()
            };
            let mut byte_off = 0;
            while let Some(rel) = hay[byte_off..].find(&needle) {
                let abs_byte = byte_off + rel;
                let col = prefix + hay[..abs_byte].chars().count();
                raw.push((line_start + col, line_idx, col));
                byte_off = abs_byte + needle.len().max(1);
            }
        }
        self.activate_hop_targets(raw, for_visual);
    }

    fn activate_hop_targets(&mut self, mut raw: Vec<(usize, usize, usize)>, for_visual: bool) {
        if raw.is_empty() {
            self.status_message = "Hop: no targets".into();
            return;
        }
        let cursor_pos = self.active().cursors.primary().head;
        // Sort by distance from primary cursor so closest targets get single-key labels
        raw.sort_by_key(|&(char_pos, _, _)| char_pos.abs_diff(cursor_pos));

        if raw.len() == 1 && self.config.hop.jump_on_sole_occurrence {
            self.hop_jump_to(raw[0].0, for_visual);
            return;
        }

        let alphabet: Vec<char> = {
            let mut seen = std::collections::HashSet::new();
            let v: Vec<char> = self
                .config
                .hop
                .keys
                .chars()
                .filter(|c| seen.insert(*c))
                .collect();
            if v.len() >= 2 {
                v
            } else {
                "qazwsxedcrfvtgbyhnujmikolp".chars().collect()
            }
        };

        let labels = Self::assign_hop_labels(raw.len(), &alphabet);
        let targets: Vec<HopTarget> = raw
            .into_iter()
            .zip(labels)
            .map(|((char_pos, line, col), label)| HopTarget {
                char_pos,
                line,
                col,
                label,
            })
            .collect();

        self.status_message = format!("Hop ({} targets): press hint key", targets.len());
        self.hop = Some(HopSession {
            targets,
            typed: String::new(),
            for_visual,
        });
    }

    /// Generates prefix-free 1- and 2-character hint labels (matching `hop.nvim`).
    fn assign_hop_labels(count: usize, alphabet: &[char]) -> Vec<String> {
        let k = alphabet.len();
        if count == 0 || k == 0 {
            return Vec::new();
        }
        if count <= k {
            return alphabet.iter().take(count).map(|c| c.to_string()).collect();
        }
        // Reserve `g` prefix keys for 2-char labels so (k - g) + g * k >= count
        let needed_extra = count - k;
        let g = needed_extra.div_ceil(k.saturating_sub(1).max(1)).min(k);
        let singles = k - g;
        let mut out = Vec::with_capacity(count);
        for &c in &alphabet[..singles] {
            out.push(c.to_string());
        }
        for &first in &alphabet[singles..] {
            for &second in alphabet {
                if out.len() >= count {
                    return out;
                }
                let mut s = String::with_capacity(2);
                s.push(first);
                s.push(second);
                out.push(s);
            }
        }
        out
    }

    fn handle_hop_key(&mut self, key: KeyEvent) {
        let Some(mut session) = self.hop.take() else {
            return;
        };
        match key.code {
            KeyCode::Esc => {
                self.status_message.clear();
            }
            KeyCode::Char(ch) if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                session.typed.push(ch);
                if let Some(exact) = session.targets.iter().find(|t| t.label == session.typed) {
                    let pos = exact.char_pos;
                    let for_visual = session.for_visual;
                    self.status_message.clear();
                    self.hop_jump_to(pos, for_visual);
                    return;
                }
                let remaining: Vec<HopTarget> = session
                    .targets
                    .into_iter()
                    .filter(|t| t.label.starts_with(&session.typed))
                    .collect();
                if remaining.is_empty() {
                    self.status_message = "Hop: cancelled".into();
                } else {
                    session.targets = remaining;
                    self.hop = Some(session);
                }
            }
            _ => {
                self.status_message.clear();
            }
        }
    }

    fn hop_jump_to(&mut self, char_pos: usize, for_visual: bool) {
        let cur_buf = self.active_buffer;
        let cur_pos = self.active().cursors.primary().head;
        self.record_jump(cur_buf, cur_pos);
        if for_visual {
            self.move_visual_heads(|_, c| {
                c.sticky_col = None;
                char_pos
            });
        } else {
            let buf = self.active_mut();
            let clamped = char_pos.min(buf.rope.len_chars().saturating_sub(1));
            buf.cursors = CursorSet::single(Cursor::point(clamped));
        }
    }

    /// Viewport alignment (`zz` = center `0`, `zt` = top `-1`, `zb` = bottom `1`).
    fn scroll_cursor_viewport(&mut self, align: i8) {
        let vh = self.last_viewport_height.max(1);
        let eff_so = self.config.scrolloff.min(vh.saturating_sub(1) / 2);
        let buf = self.active_mut();
        let (line, _) = buf.cursor_line_col(buf.cursors.primary().head);
        let total = buf.line_count();
        let max_scroll = total.saturating_sub(1);
        buf.scroll_line = match align {
            0 => line.saturating_sub(vh / 2),
            -1 => line.saturating_sub(eff_so),
            _ => line.saturating_add(eff_so + 1).saturating_sub(vh),
        }
        .min(max_scroll);
    }

    /// Half-page scroll (`<A-u>`/`<PageUp>`, `<A-d>`/`<PageDown>`), optionally centering cursor (`zz`).
    fn half_page_scroll(&mut self, down: bool, visual: bool) {
        self.record_current_point_jump();
        let half = (self.last_viewport_height / 2).max(1);
        let is_oil = Self::has_concealed_id_prefix(&self.active().kind);
        if visual {
            self.move_visual_heads_keep_sticky(|rope, c| {
                if is_oil {
                    if down {
                        Self::oil_move_down(rope, c.head, half, &mut c.sticky_col, false)
                    } else {
                        Self::oil_move_up(rope, c.head, half, &mut c.sticky_col, false)
                    }
                } else if down {
                    motion::move_down(rope, c.head, half, &mut c.sticky_col, false)
                } else {
                    motion::move_up(rope, c.head, half, &mut c.sticky_col, false)
                }
            });
        } else {
            self.move_all_cursors_keep_sticky(|rope, c| {
                if is_oil {
                    if down {
                        Self::oil_move_down(rope, c.head, half, &mut c.sticky_col, false)
                    } else {
                        Self::oil_move_up(rope, c.head, half, &mut c.sticky_col, false)
                    }
                } else if down {
                    motion::move_down(rope, c.head, half, &mut c.sticky_col, false)
                } else {
                    motion::move_up(rope, c.head, half, &mut c.sticky_col, false)
                }
            });
        }
        let vh = self.last_viewport_height;
        if self.config.center_on_half_page_scroll {
            let buf = self.active_mut();
            let (line, _) = buf.cursor_line_col(buf.cursors.primary().head);
            buf.scroll_line = line.saturating_sub(vh / 2);
        } else {
            let buf = self.active_mut();
            let max_scroll = buf.line_count().saturating_sub(1);
            buf.scroll_line = if down {
                buf.scroll_line.saturating_add(half).min(max_scroll)
            } else {
                buf.scroll_line.saturating_sub(half)
            };
        }
    }

    fn close_all_buffers(&mut self) {
        self.buffers.clear();
        self.buffer_order.clear();
        self.oil_views.clear();
        self.oil_cache.clear();
        self.git_status_views.clear();
        for (_, tx) in self.git_editor_sessions.drain() {
            let _ = tx.send(1);
        }
        self.undotree_maps.clear();
        self.syntax_states.clear();
        self.highlight_cache.clear();
        self.git_base_cache.clear();
        self.git_hunks.clear();
        self.buffer_mtimes.clear();
        self.buffer_w12_mtimes.clear();
        let scratch = self.create_buffer(BufferKind::Scratch("[No Name]".into()), "");
        self.active_buffer = scratch;
        self.buffer_history = vec![scratch];
        self.buffer_history_idx = 0;
        self.previous_buffer = None;
        self.status_message = "Closed all buffers".into();
    }

    fn yank_relative_path(&mut self) {
        let rel = match self.active().kind.file_path() {
            Some(p) => p
                .strip_prefix(&self.workspace_root)
                .unwrap_or(p)
                .to_string_lossy()
                .into_owned(),
            None => self.active().kind.display_name(),
        };
        let content = RegisterContent::charwise(rel.clone());
        self.register_write_yank(Some('+'), content);
        self.status_message = format!("Yanked path: {rel}");
    }

    fn jump_to_line_col(&mut self, line: usize, col: Option<usize>) {
        if matches!(self.active().kind, BufferKind::Oil(_)) {
            return;
        }
        let buf = self.active_mut();
        if buf.rope.len_lines() == 0 {
            return;
        }
        let target_line = line.min(buf.rope.len_lines().saturating_sub(1));
        let line_start = motion::line_start_char(&buf.rope, target_line);
        let line_len = buf
            .rope
            .line(target_line)
            .chars()
            .take_while(|&c| c != '\n' && c != '\r')
            .count();
        let clamped_col = col.unwrap_or(0).min(line_len.saturating_sub(1));
        let pos = (line_start + clamped_col).min(buf.rope.len_chars());
        buf.cursors = CursorSet::single(Cursor::point(pos));
    }

    async fn open_file_under_cursor(&mut self) {
        let is_visual = matches!(
            self.mode,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock
        );
        let (candidates, fallback_idx) = if is_visual {
            let raw_sel = if self.mode == Mode::VisualLine {
                let buf = self.active();
                let len = buf.rope.len_chars();
                let (s, e) = buf.cursors.primary().range();
                let sl = buf.rope.char_to_line(s.min(len));
                let el = buf.rope.char_to_line(e.min(len));
                let start = buf.rope.line_to_char(sl);
                let end = if el + 1 < buf.rope.len_lines() {
                    buf.rope.line_to_char(el + 1)
                } else {
                    len
                };
                buf.rope.slice(start..end).to_string()
            } else {
                self.visual_primary_selection_text()
            };
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
            let trimmed = strip_matching_quotes(raw_sel.trim());
            if trimmed.is_empty() {
                return;
            }
            (vec![trimmed.to_string()], 0)
        } else {
            let buf = self.active();
            let pos = buf.cursors.primary().head.min(buf.rope.len_chars());
            let line_idx = buf.rope.char_to_line(pos);
            let line_start = buf.rope.line_to_char(line_idx);
            let line_str = buf.rope.line(line_idx).to_string();
            let col = pos.saturating_sub(line_start);
            extract_gf_candidates(&line_str, col)
        };

        if candidates.is_empty() {
            return;
        }

        let base = self
            .active()
            .kind
            .file_path()
            .and_then(|p| p.parent().map(PathBuf::from))
            .unwrap_or_else(|| self.workspace_root.clone());

        struct ParsedGfCandidate {
            raw_path: String,
            expanded_path: PathBuf,
            location: Option<(usize, Option<usize>)>,
        }

        let mut parsed = Vec::with_capacity(candidates.len());
        for raw in &candidates {
            let exact_expanded = crate::config::expand_path_vars(Path::new(raw));
            if let Some(target) =
                resolve_existing_gf_path(&exact_expanded, &base, &self.workspace_root)
            {
                let _ = self.open_path(&target).await;
                return;
            }
            let (path_part, location) = split_path_and_location(raw);
            let expanded = if path_part == raw {
                exact_expanded
            } else {
                crate::config::expand_path_vars(Path::new(path_part))
            };
            if location.is_some()
                && let Some(target) =
                    resolve_existing_gf_path(&expanded, &base, &self.workspace_root)
            {
                if self.open_path(&target).await.is_ok()
                    && let Some((line, col)) = location
                {
                    self.jump_to_line_col(line, col);
                }
                return;
            }
            parsed.push(ParsedGfCandidate {
                raw_path: path_part.to_string(),
                expanded_path: expanded,
                location,
            });
        }

        let primary = &parsed[fallback_idx.min(parsed.len() - 1)];

        // Fall back to fff file picker when the path isn't found directly on disk
        if let Some(fff) = &self.fff {
            if let Some(query) =
                gf_fff_query(&primary.raw_path, &primary.expanded_path, &self.workspace_root)
            {
                let current_file = self
                    .active()
                    .kind
                    .file_path()
                    .map(|p| p.to_string_lossy().into_owned());
                let matches = fff.find_files(&query, current_file.as_deref(), 100);
                if matches.len() == 1
                    && let Some(path) = matches[0].path.clone()
                {
                    if self.open_path(&path).await.is_ok()
                        && let Some((line, col)) = primary.location
                    {
                        self.jump_to_line_col(line, col);
                    }
                    return;
                } else if matches.len() > 1 {
                    self.open_finder_with_query(PickerKind::FindFiles, &query);
                    if let Some(session) = &mut self.finder {
                        session.pending_location = primary.location;
                    }
                    return;
                }
            }
        }

        let expanded_display = primary.expanded_path.display().to_string();
        if expanded_display != primary.raw_path {
            self.status_message = format!(
                "File not found: {expanded_display} (from {})",
                primary.raw_path
            );
        } else {
            self.status_message = format!("File not found: {expanded_display}");
        }
    }

    fn delete_word_backward_insert(&mut self) {
        let buf = self.active();
        let is_oil = Self::has_concealed_id_prefix(&buf.kind);
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                if c.head == 0 {
                    return None;
                }
                let mut prev = motion::word_backward_in_line(&buf.rope, c.head);
                if is_oil {
                    let line = buf.rope.char_to_line(c.head.min(buf.rope.len_chars()));
                    let prefix_len = Self::oil_line_prefix_len(&buf.rope, line);
                    if prefix_len > 0 {
                        let min_pos = buf.rope.line_to_char(line) + prefix_len;
                        if c.head <= min_pos {
                            return None;
                        }
                        prev = prev.max(min_pos);
                    }
                }
                if prev < c.head {
                    Some(Change::delete(prev, c.head))
                } else {
                    None
                }
            })
            .collect();
        self.apply_tx(
            Transaction::from_changes(changes),
            "delete word back",
            Assoc::Before,
        );
    }

    fn delete_word_forward_insert(&mut self) {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .filter_map(|c| {
                if c.head >= len {
                    return None;
                }
                let next = motion::move_word_forward(&buf.rope, c.head, 1, false);
                if next > c.head {
                    Some(Change::delete(c.head, next))
                } else {
                    None
                }
            })
            .collect();
        self.apply_tx(
            Transaction::from_changes(changes),
            "delete word forward",
            Assoc::Before,
        );
    }

    fn visual_primary_selection_text(&self) -> String {
        let buf = self.active();
        let len = buf.rope.len_chars();
        let (s, e) = buf.cursors.primary().range();
        let end = (e + 1).min(len);
        if s < end {
            buf.rope.slice(s..end).to_string()
        } else {
            String::new()
        }
    }

    /// Visual `p` (keymaps.lua `map('v', 'p', 'P')`): replaces selection with register content
    /// WITHOUT overwriting the unnamed register with the deleted text.
    fn visual_paste_no_yank(&mut self) {
        let reg = self.active_register.take();
        let Some(content) = self.register_read(reg) else {
            self.mode = Mode::Normal;
            self.active_mut().cursors.collapse_selections();
            return;
        };
        let is_line = self.mode == Mode::VisualLine;
        let buf = self.active();
        let len = buf.rope.len_chars();
        let changes: Vec<Change> = buf
            .cursors
            .cursors()
            .iter()
            .map(|c| {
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
                Change::new(rs, re, content.text.clone())
            })
            .collect();
        self.apply_tx(
            Transaction::from_changes(changes),
            "visual paste",
            Assoc::After,
        );
        self.active_mut().cursors.collapse_selections();
        self.mode = Mode::Normal;
    }

    fn select_visual_text_object(&mut self, inner: bool, obj: char) {
        let id = self.active_buffer;
        let buf = &self.buffers[&id];
        let mut new_cursors = Vec::new();
        for c in buf.cursors.cursors() {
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
                    let (sb, eb) =
                        st.text_object_at(&buf.rope, &self.syntax_registry, byte_pos, cap)?;
                    Some((buf.rope.byte_to_char(sb), buf.rope.byte_to_char(eb)))
                })
            } else {
                motion::text_object_range(&buf.rope, c.head, inner, obj)
            };
            if let Some((s, e)) = range {
                if e > s {
                    new_cursors.push(Cursor::selection(s, e - 1));
                } else {
                    new_cursors.push(*c);
                }
            } else {
                new_cursors.push(*c);
            }
        }
        if !new_cursors.is_empty() {
            let primary = self.active().cursors.primary_index();
            self.active_mut().cursors = CursorSet::from_cursors(new_cursors, primary);
        }
    }

    fn substitute_search_options(&self, flags: &str) -> motion::SearchOptions {
        let mut opts = self.search_options();
        for ch in flags.chars() {
            match ch {
                'i' => {
                    opts.ignore_case = true;
                    opts.smart_case = false;
                }
                'I' => {
                    opts.ignore_case = false;
                    opts.smart_case = false;
                }
                _ => {}
            }
        }
        opts
    }

    fn update_substitute_preview(&mut self) {
        let trimmed = self.cmd_input.trim_start();
        let Some(spec) = parse_substitute_cmd(trimmed) else {
            self.incsearch_matches.clear();
            return;
        };
        if spec.pattern.is_empty() {
            self.incsearch_matches.clear();
            return;
        }
        let opts = self.substitute_search_options(&spec.flags);
        let matches = match motion::search_rope(&self.active().rope, &spec.pattern, opts) {
            Ok(m) => m,
            Err(_) => {
                self.incsearch_matches.clear();
                return;
            }
        };
        if spec.whole_buffer {
            self.incsearch_matches = matches;
        } else {
            let buf = self.active();
            let cur_line = buf
                .rope
                .char_to_line(buf.cursors.primary().head.min(buf.rope.len_chars()));
            let line_start = buf.rope.line_to_char(cur_line);
            let line_end = line_start + buf.rope.line(cur_line).len_chars();
            self.incsearch_matches = matches
                .into_iter()
                .filter(|&(s, e)| s >= line_start && e <= line_end)
                .collect();
        }
    }

    fn execute_substitute(&mut self, spec: &SubstituteSpec) {
        let Some(rep) = spec.replacement.as_deref() else {
            self.status_message = "Usage: :%s/pattern/replacement/g".into();
            return;
        };
        if spec.pattern.is_empty() {
            return;
        }
        let opts = self.substitute_search_options(&spec.flags);
        let orig = self.active().text();
        let (replaced, count) = if spec.whole_buffer {
            match motion::substitute_regex(&orig, &spec.pattern, rep, opts) {
                Ok(res) => res,
                Err(e) => {
                    self.status_message = format!("Invalid regex: {e}");
                    return;
                }
            }
        } else {
            let buf = self.active();
            let cur_line = buf
                .rope
                .char_to_line(buf.cursors.primary().head.min(buf.rope.len_chars()));
            let line_start_byte = buf.rope.line_to_byte(cur_line);
            let line_end_byte = line_start_byte + buf.rope.line(cur_line).len_bytes();
            let line_str = &orig[line_start_byte..line_end_byte];
            match motion::substitute_regex(line_str, &spec.pattern, rep, opts) {
                Ok((new_line, cnt)) => {
                    let mut out = String::with_capacity(orig.len());
                    out.push_str(&orig[..line_start_byte]);
                    out.push_str(&new_line);
                    out.push_str(&orig[line_end_byte..]);
                    (out, cnt)
                }
                Err(e) => {
                    self.status_message = format!("Invalid regex: {e}");
                    return;
                }
            }
        };
        if count == 0 || replaced == orig {
            self.status_message = format!("Pattern not found: {}", spec.pattern);
            return;
        }
        let tx = diff_to_transaction(&orig, &replaced);
        self.apply_tx(tx, "substitute", Assoc::Before);
        self.clamp_normal_cursors();
        self.status_message =
            format!("Replaced {count} occurrence(s): '{}' -> '{rep}'", spec.pattern);
    }

    pub(crate) fn take_count(&mut self) -> usize {
        self.count.take().unwrap_or(1).max(1)
    }

    fn active_wrap_width(&self) -> Option<usize> {
        if self.config.wrap && !matches!(self.active().kind, BufferKind::Oil(_)) {
            Some(self.last_viewport_text_width.max(1))
        } else {
            None
        }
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
            c.sticky_col = None;
        }
        let p = *buf.cursors.primary();
        buf.cursors.normalize(p);
    }

    fn move_all_cursors_keep_sticky<F>(&mut self, mut f: F)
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
            c.sticky_col = None;
        }
    }

    fn move_visual_heads_keep_sticky<F>(&mut self, mut f: F)
    where
        F: FnMut(&ropey::Rope, &mut Cursor) -> usize,
    {
        let buf = self.active_mut();
        for c in buf.cursors.cursors_mut() {
            c.head = f(&buf.rope, c);
        }
    }

    fn match_bracket_in_active_buffer(&self, pos: usize) -> Option<usize> {
        let id = self.active_buffer;
        let rope = &self.active().rope;
        if let Some(st) = self.syntax_states.get(&id) {
            if st.has_tree() {
                return st.match_bracket(rope, pos);
            }
        }
        motion::match_bracket(rope, pos)
    }

    fn move_cursors_to_matching_bracket(&mut self, visual: bool) {
        let targets: Vec<usize> = self
            .active()
            .cursors
            .cursors()
            .iter()
            .map(|c| self.match_bracket_in_active_buffer(c.head).unwrap_or(c.head))
            .collect();
        let buf = self.active_mut();
        for (c, new_head) in buf.cursors.cursors_mut().iter_mut().zip(targets) {
            c.head = new_head;
            if !visual {
                c.anchor = new_head;
            }
            c.sticky_col = None;
        }
        if !visual {
            let p = *buf.cursors.primary();
            buf.cursors.normalize(p);
        }
    }

    fn begin_incsearch(&mut self) {
        let id = self.active_buffer;
        let buf = self.active();
        self.search_origin = Some((id, buf.cursors.clone(), buf.scroll_line, buf.scroll_col));
        self.incsearch_matches.clear();
    }

    fn cancel_incsearch(&mut self) {
        self.incsearch_matches.clear();
        if let Some((bid, cursors, scroll_line, scroll_col)) = self.search_origin.take()
            && let Some(buf) = self.buffers.get_mut(&bid)
        {
            buf.cursors = cursors;
            buf.scroll_line = scroll_line;
            buf.scroll_col = scroll_col;
        }
    }

    fn search_options(&self) -> motion::SearchOptions {
        motion::SearchOptions {
            ignore_case: self.config.ignorecase,
            smart_case: self.config.smartcase,
            regex: true,
        }
    }

    fn update_incsearch(&mut self, forward: bool) {
        self.incsearch_matches.clear();
        if self.cmd_input.is_empty() {
            if let Some((bid, cursors, scroll_line, scroll_col)) = &self.search_origin
                && let Some(buf) = self.buffers.get_mut(bid)
            {
                buf.cursors = cursors.clone();
                buf.scroll_line = *scroll_line;
                buf.scroll_col = *scroll_col;
            }
            return;
        }

        let matches = match motion::search_rope(
            &self.active().rope,
            &self.cmd_input,
            self.search_options(),
        ) {
            Ok(m) => m,
            Err(_) => {
                if let Some((bid, cursors, scroll_line, scroll_col)) = &self.search_origin
                    && let Some(buf) = self.buffers.get_mut(bid)
                {
                    buf.cursors = cursors.clone();
                    buf.scroll_line = *scroll_line;
                    buf.scroll_col = *scroll_col;
                }
                return;
            }
        };
        let origin_pos = self
            .search_origin
            .as_ref()
            .filter(|(bid, _, _, _)| *bid == self.active_buffer)
            .map(|(_, cs, _, _)| cs.primary().head)
            .unwrap_or_else(|| self.active().cursors.primary().head);

        let target = if forward {
            matches
                .iter()
                .find(|&&(s, _)| s >= origin_pos)
                .or_else(|| matches.first())
                .copied()
        } else {
            matches
                .iter()
                .rev()
                .find(|&&(s, _)| s < origin_pos)
                .or_else(|| matches.last())
                .copied()
        };

        self.incsearch_matches = matches;
        if let Some((s, _)) = target {
            self.active_mut().cursors = CursorSet::single(Cursor::point(s));
        } else if let Some((bid, cursors, scroll_line, scroll_col)) = &self.search_origin
            && let Some(buf) = self.buffers.get_mut(bid)
        {
            buf.cursors = cursors.clone();
            buf.scroll_line = *scroll_line;
            buf.scroll_col = *scroll_col;
        }
    }

    fn confirm_incsearch(&mut self, input: String, forward: bool) {
        let origin = self.search_origin.take();
        self.incsearch_matches.clear();
        if input.is_empty() {
            if let Some((bid, cursors, scroll_line, scroll_col)) = origin
                && let Some(buf) = self.buffers.get_mut(&bid)
            {
                buf.cursors = cursors;
                buf.scroll_line = scroll_line;
                buf.scroll_col = scroll_col;
            }
            return;
        }
        // Restore origin momentarily so `search_next` records jump from origin and advances from it
        if let Some((bid, cursors, scroll_line, scroll_col)) = origin
            && let Some(buf) = self.buffers.get_mut(&bid)
        {
            buf.cursors = cursors;
            buf.scroll_line = scroll_line;
            buf.scroll_col = scroll_col;
        }
        self.last_search = input;
        self.last_search_forward = forward;
        self.search_next(forward);
    }

    fn search_next(&mut self, forward: bool) {
        if self.last_search.is_empty() {
            return;
        }
        self.record_current_point_jump();
        let matches = match motion::search_rope(
            &self.active().rope,
            &self.last_search,
            self.search_options(),
        ) {
            Ok(m) => m,
            Err(err) => {
                self.status_message = format!("Invalid regex: {err}");
                return;
            }
        };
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
            let word = buf.rope.slice(s..e).to_string();
            self.last_search = format!(r"\<{}\>", motion::escape_regex(&word));
            self.last_search_forward = forward;
            self.search_next(forward);
        }
    }

    fn is_user_buffer(&self, id: BufferId) -> bool {
        self.buffers.get(&id).is_some_and(|b| {
            !matches!(
                b.kind,
                BufferKind::FinderPrompt
                    | BufferKind::FinderResults
                    | BufferKind::FinderPreview
                    | BufferKind::CommandWindow
            )
        })
    }

    /// Deletes (closes) the active buffer or the buffer specified by `arg` (`:bd` / `:bdelete`).
    pub fn delete_buffer(&mut self, arg: &str, force: bool) {
        let trimmed = arg.trim();
        let target_id = if trimmed.is_empty() {
            self.active_buffer
        } else if let Ok(num) = trimmed.parse::<usize>() {
            let candidate = BufferId(num);
            if self.buffers.contains_key(&candidate) {
                candidate
            } else {
                self.status_message = format!("E94: No matching buffer for {trimmed}");
                return;
            }
        } else {
            let found = self.buffer_order.iter().copied().find(|&id| {
                self.buffers.get(&id).is_some_and(|b| match &b.kind {
                    BufferKind::File(p) => {
                        let s = p.to_string_lossy();
                        s == trimmed
                            || p.file_name()
                                .and_then(|n| n.to_str())
                                .is_some_and(|n| n == trimmed)
                            || s.ends_with(trimmed)
                    }
                    _ => b.kind.display_name() == trimmed,
                })
            });
            match found {
                Some(id) => id,
                None => {
                    self.status_message = format!("E94: No matching buffer for {trimmed}");
                    return;
                }
            }
        };

        if !force && self.buffers.get(&target_id).is_some_and(|b| b.dirty) {
            self.status_message = format!(
                "E89: No write since last change for buffer {} (add ! to override)",
                target_id.0
            );
            return;
        }

        if self.git_editor_sessions.contains_key(&target_id) {
            self.notify_git_editor_session(target_id, 0);
        }

        // Pick a replacement user buffer before removing `target_id`
        let replacement_id = self
            .previous_buffer
            .filter(|&id| id != target_id && self.is_user_buffer(id))
            .or_else(|| {
                self.buffer_history
                    .iter()
                    .rev()
                    .copied()
                    .find(|&id| id != target_id && self.is_user_buffer(id))
            })
            .or_else(|| {
                let idx = self
                    .buffer_order
                    .iter()
                    .position(|&id| id == target_id)
                    .unwrap_or(0);
                if idx > 0 {
                    self.buffer_order[..idx]
                        .iter()
                        .rev()
                        .copied()
                        .find(|&id| id != target_id && self.is_user_buffer(id))
                } else {
                    None
                }
                .or_else(|| {
                    self.buffer_order
                        .iter()
                        .copied()
                        .find(|&id| id != target_id && self.is_user_buffer(id))
                })
            })
            .unwrap_or_else(|| self.create_buffer(BufferKind::Scratch("[No Name]".into()), ""));

        // Close split windows showing `target_id` while multiple windows exist
        while self.windows.window_count() > 1 {
            let Some(win_id) = self.windows.find_window(|w| w.buffer == target_id) else {
                break;
            };
            if !self.windows.close_window(win_id) {
                break;
            }
        }
        // If any remaining window still displays `target_id`, switch it to `replacement_id`
        for win in self.windows.windows.values_mut() {
            if win.buffer == target_id {
                win.buffer = replacement_id;
            }
        }

        self.active_buffer = self.windows.active_window().buffer;
        self.purge_buffer_metadata(target_id);
        self.check_git_index_changed();
        self.status_message = format!("Deleted buffer {}", target_id.0);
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
        self.resync_buffer_after_undo(id);
    }

    fn resync_buffer_after_undo(&mut self, id: BufferId) {
        if id == self.active_buffer {
            self.clamp_normal_cursors();
        }
        if let Some(state) = self.syntax_states.get_mut(&id) {
            let buf = self.buffers.get(&id).unwrap();
            state.parse_full(&buf.rope);
        }
        self.highlight_cache.remove(&id);
        self.refresh_git_signs(id);
        self.notify_lsp_did_change(id);
    }

    fn notify_lsp_did_change(&self, id: BufferId) {
        if let Some(buf) = self.buffers.get(&id)
            && let (Some(lang), Some(path)) = (&buf.language, buf.kind.file_path())
            && let Some(client) = self.lsp_clients.get(lang)
        {
            let _ = client.did_change(path, buf.version as i32, &buf.text());
        }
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

    /// Updates whether the host terminal window currently has OS focus.
    pub fn set_terminal_focused(&mut self, focused: bool) {
        let regained = focused && !self.terminal_focused;
        let lost = !focused && self.terminal_focused;
        self.terminal_focused = focused;
        if lost && self.config.auto_save.mode == crate::config::AutoSaveMode::OnFocusLost {
            self.auto_save_all_eligible();
        }
        if regained {
            self.check_external_modifications(true);
        }
    }

    /// Returns the configured terminal cursor shape for the current editor mode.
    /// When the terminal window is unfocused, returns `CursorShape::Block` so the terminal
    /// emulator renders its native empty square cursor outline in all modes, matching Neovim.
    pub fn desired_cursor_shape(&self) -> CursorShape {
        if !self.terminal_focused {
            return CursorShape::Block;
        }
        if self.finder.is_some() {
            return CursorShape::parse(&self.config.cursor.insert);
        }
        let raw = match self.mode {
            Mode::Insert => &self.config.cursor.insert,
            Mode::Visual | Mode::VisualLine | Mode::VisualBlock => &self.config.cursor.visual,
            Mode::Replace => &self.config.cursor.replace,
            Mode::Command(_) => &self.config.cursor.command,
            Mode::Normal => &self.config.cursor.normal,
        };
        CursorShape::parse(raw)
    }

    /// Ensures the viewport scroll follows the primary cursor (respecting `scrolloff`),
    /// refreshes viewport-only Tree-sitter highlights if needed, then renders all split windows to `surface`.
    pub fn render(&mut self, surface: &mut Surface) -> Option<(u16, u16)> {
        self.last_surface_size = (surface.width, surface.height);
        let bottom_chrome = if self.config.hide_cmdline { 1 } else { 2 };
        let content_h = surface.height.saturating_sub(bottom_chrome);
        let content_rect = Rect::new(0, 0, surface.width, content_h);

        // Keep active window bound to `self.active_buffer` (unless focused inside a floating cursor popup,
        // in which case the underlying window continues displaying the parent buffer).
        let popup_focused = self.cursor_popup.as_ref().is_some_and(|p| p.focused);
        if !popup_focused {
            self.windows.active_window_mut().buffer = self.active_buffer;
        }
        // Safety net: guarantee Normal-mode cursors never rest on `\n` or a phantom trailing line.
        self.clamp_normal_cursors();
        let active_win_id = self.windows.active;
        let (win_rects, separators) = self.windows.layout(content_rect);

        // Prepare scroll & viewport-scoped syntax highlights for each visible window
        let show_signcolumn = self.config.show_signcolumn;
        let show_line_numbers = self.config.show_line_numbers;
        let nerd_font = self.config.nerd_font;
        let wrap = self.config.wrap;
        let cfg_scrolloff = self.config.scrolloff;

        let mut visible_ranges: HashMap<BufferId, (usize, usize)> = HashMap::new();

        for &(win_id, rect) in &win_rects {
            let text_h = rect.height as usize;
            if text_h == 0 {
                continue;
            }
            let buf_id = self.windows.windows[&win_id].buffer;
            let Some(buf) = self.buffers.get_mut(&buf_id) else {
                continue;
            };
            let is_focused = win_id == active_win_id;
            if is_focused {
                self.last_viewport_height = text_h;
                // Cap scrolloff to `(text_h - 1) / 2` so top and bottom margins never overlap
                // (otherwise even/small splits oscillate `scroll_line` by 1 every frame).
                let scrolloff = cfg_scrolloff.min(text_h.saturating_sub(1) / 2);
                let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
                if line < buf.scroll_line + scrolloff {
                    buf.scroll_line = line.saturating_sub(scrolloff);
                } else if line + scrolloff >= buf.scroll_line + text_h {
                    buf.scroll_line = (line + scrolloff + 1).saturating_sub(text_h);
                }

                let is_oil = matches!(buf.kind, BufferKind::Oil(_));
                let sign_w: usize = if show_signcolumn { 2 } else { 0 };
                let render_lines = buf.line_count().max(line + 1).min(buf.rope.len_lines());
                let num_digits = render_lines.to_string().len().max(3);
                let linenr_w: usize = if show_line_numbers { num_digits + 1 } else { 0 };
                let icon_w: usize = if is_oil && nerd_font { 3 } else { 0 };
                let gutter_w = sign_w + linenr_w + icon_w;
                let text_w = (rect.width as usize).saturating_sub(gutter_w).max(1);
                self.last_viewport_text_width = text_w;

                if wrap && !is_oil {
                    buf.scroll_col = 0;
                    while buf.scroll_line < line {
                        let mut rows_needed = 0usize;
                        for l in buf.scroll_line..=line {
                            let line_slice = buf.rope.line(l);
                            let breaks = motion::wrap_line_row_starts(line_slice, text_w);
                            let visual_rows = if l == line {
                                let mut vis_len = line_slice.len_chars();
                                if vis_len > 0 && line_slice.char(vis_len - 1) == '\n' {
                                    vis_len -= 1;
                                }
                                if vis_len > 0 && line_slice.char(vis_len - 1) == '\r' {
                                    vis_len -= 1;
                                }
                                let clamped_col = col.min(vis_len);
                                let mut vrow = breaks.partition_point(|&b| b <= clamped_col);
                                let row_start = if vrow == 0 { 0 } else { breaks[vrow - 1] };
                                if clamped_col == vis_len
                                    && vis_len > 0
                                    && vis_len.saturating_sub(row_start) >= text_w
                                {
                                    vrow += 1;
                                }
                                vrow + 1
                            } else {
                                breaks.len() + 1
                            };
                            rows_needed += visual_rows;
                        }
                        if rows_needed <= text_h {
                            break;
                        }
                        buf.scroll_line += 1;
                    }
                } else {
                    let conceal = if is_oil {
                        Self::oil_line_prefix_len(&buf.rope, line)
                    } else {
                        0
                    };
                    let visible_col = col.saturating_sub(conceal);
                    if visible_col < buf.scroll_col {
                        buf.scroll_col = visible_col;
                    } else if visible_col >= buf.scroll_col + text_w {
                        buf.scroll_col = (visible_col + 1).saturating_sub(text_w);
                    }
                }
                if let Some(w) = self.windows.windows.get_mut(&win_id) {
                    w.scroll_line = buf.scroll_line;
                    w.scroll_col = buf.scroll_col;
                }
            }
        }

        // Compute union visible line range per buffer AFTER scroll adjustment.
        for &(win_id, rect) in &win_rects {
            let text_h = rect.height as usize;
            if text_h == 0 {
                continue;
            }
            let buf_id = self.windows.windows[&win_id].buffer;
            let Some(buf) = self.buffers.get(&buf_id) else {
                continue;
            };
            let start_line = buf.scroll_line.min(buf.rope.len_lines().saturating_sub(1));
            let end_line = (buf.scroll_line + text_h).min(buf.rope.len_lines());
            visible_ranges
                .entry(buf_id)
                .and_modify(|(s, e)| {
                    *s = (*s).min(start_line);
                    *e = (*e).max(end_line);
                })
                .or_insert((start_line, end_line));
        }

        // Lazily highlight the union visible viewport byte range per buffer when version/range changed.
        for (buf_id, (start_line, end_line)) in visible_ranges {
            let Some(buf) = self.buffers.get_mut(&buf_id) else {
                continue;
            };
            let key = (buf.version, start_line, end_line);
            if self.highlight_cache.get(&buf_id) != Some(&key) {
                if let Some(state) = self.syntax_states.get_mut(&buf_id) {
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
                } else if matches!(
                    self.buffers.get(&buf_id).map(|b| &b.kind),
                    Some(BufferKind::Quickfix)
                ) {
                    self.refresh_quickfix_highlights(buf_id, start_line, end_line);
                } else {
                    self.refresh_git_buffer_highlights(buf_id);
                }
                self.highlight_cache.insert(buf_id, key);
            }
        }

        surface.clear(self.theme.normal);

        let cmdline = match self.mode {
            Mode::Command(CmdKind::Ex) => Some(format!(":{}", self.cmd_input)),
            Mode::Command(CmdKind::SearchForward) => Some(format!("/{}", self.cmd_input)),
            Mode::Command(CmdKind::SearchBackward) => Some(format!("?{}", self.cmd_input)),
            Mode::Command(CmdKind::HopPattern { .. }) => Some(format!("Hop /{}", self.cmd_input)),
            Mode::Command(CmdKind::MulticursorMatch { .. }) => {
                Some(format!("Match: {}", self.cmd_input))
            }
            _ => None,
        };

        let hop_hints: Vec<HopHint> = self
            .hop
            .as_ref()
            .map(|session| {
                session
                    .targets
                    .iter()
                    .filter_map(|t| {
                        let rem = t.label.strip_prefix(&session.typed)?;
                        Some(HopHint {
                            line: t.line,
                            col: t.col,
                            label: rem.to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        let relative_path = match &self.active().kind {
            BufferKind::File(path) => path
                .strip_prefix(&self.workspace_root)
                .ok()
                .map(|p| p.display().to_string()),
            BufferKind::Oil(dir) => dir.strip_prefix(&self.workspace_root).ok().map(|p| {
                let s = p.display().to_string();
                if s.is_empty() {
                    "oil://.".to_string()
                } else {
                    format!("oil://{s}")
                }
            }),
            _ => None,
        };
        let lsp_clients: Vec<String> = self
            .active()
            .language
            .as_deref()
            .and_then(|lang| {
                self.lsp_clients.get(lang).map(|_| {
                    self.config
                        .lsp
                        .resolve_server(lang, &self.languages)
                        .map(|s| s.display_name)
                        .unwrap_or_else(|| lang.to_string())
                })
            })
            .into_iter()
            .collect();

        let mut highlight_ranges = Vec::new();
        if let Some((bid, ranges, expires_at)) = &self.yank_highlight {
            if std::time::Instant::now() < *expires_at {
                if *bid == self.active_buffer {
                    highlight_ranges.extend(ranges.iter().copied());
                }
            } else {
                self.yank_highlight = None;
            }
        }

        if !self.incsearch_matches.is_empty() {
            highlight_ranges.extend(self.incsearch_matches.iter().copied());
        }

        if let Pending::SurroundChangeRepl { spans, .. } = &self.pending {
            for span in spans {
                highlight_ranges.push((span.open_start, span.open_end));
                highlight_ranges.push((span.close_start, span.close_end));
            }
        }

        let push_indicator = self.git_push_indicator();
        let display_git_branch = match (&self.git_branch, &push_indicator) {
            (Some(b), Some(ind)) => Some(format!("{b} {ind}")),
            (None, Some(ind)) => Some(ind.clone()),
            (b, None) => b.clone(),
        };
        let display_status_message = if let Some(ref ind) = push_indicator {
            if self.status_message.is_empty() || self.status_message.starts_with("Pushing") {
                ind.clone()
            } else {
                self.status_message.clone()
            }
        } else {
            self.status_message.clone()
        };

        let mut opts = ViewportOptions {
            show_line_numbers: self.config.show_line_numbers,
            relative_line_numbers: self.config.relative_line_numbers,
            show_signcolumn: self.config.show_signcolumn,
            nerd_font: self.config.nerd_font,
            list_chars: self.config.listchars.to_options(),
            indent_guides: self.config.indent.to_options(self.config.tab_size),
            mode_name: self.mode.label().to_string(),
            is_visual: matches!(
                self.mode,
                Mode::Visual
                    | Mode::VisualBlock
                    | Mode::Command(CmdKind::MulticursorMatch {
                        visual_kind: VisualKind::Char | VisualKind::Block
                    })
            ),
            is_visual_line: matches!(
                self.mode,
                Mode::VisualLine
                    | Mode::Command(CmdKind::MulticursorMatch {
                        visual_kind: VisualKind::Line
                    })
            ),
            is_insert: self.mode == Mode::Insert,
            wrap: self.config.wrap,
            git_branch: display_git_branch,
            status_message: display_status_message,
            cmdline,
            hop_hints,
            hop_dim_unmatched: self.config.hop.dim_unmatched,
            highlight_ranges,
            relative_path,
            lsp_clients,
            hide_cmdline: self.config.hide_cmdline,
            lualine: self.config.lualine.to_options(),
            quickfix: None,
            oil_new_lines: None,
        };

        let cmdline_cursor = opts.cmdline.as_ref().map(|_| {
            let prefix_len = match self.mode {
                Mode::Command(CmdKind::HopPattern { .. }) => 5, // "Hop /"
                Mode::Command(CmdKind::MulticursorMatch { .. }) => 7, // "Match: "
                _ => 1,                                         // ":", "/", "?"
            };
            let cx = ((prefix_len + self.cmd_cursor.min(self.cmd_input.chars().count())) as u16)
                .min(surface.width.saturating_sub(1));
            (cx, surface.height.saturating_sub(1))
        });

        let mut cursor_pos = None;
        for &(win_id, rect) in &win_rects {
            let buf_id = self.windows.windows[&win_id].buffer;
            let Some(buf) = self.buffers.get(&buf_id) else {
                continue;
            };
            let is_focused = win_id == active_win_id;
            opts.quickfix = if matches!(buf.kind, BufferKind::Quickfix) {
                let max_fn_w = self
                    .config
                    .quickfix
                    .max_filename_width
                    .min((rect.width as usize / 4).max(12));
                Some(
                    self.quickfix
                        .viewport_data(max_fn_w, self.config.quickfix.vert_border_char()),
                )
            } else {
                None
            };
            opts.oil_new_lines = if matches!(buf.kind, BufferKind::Oil(_)) && buf.dirty {
                self.oil_views
                    .get(&buf_id)
                    .map(|view| view.unsaved_line_indices(&buf.text()))
            } else {
                None
            };
            if opts.indent_guides.enabled
                && matches!(buf.kind, BufferKind::File(_) | BufferKind::Scratch(_))
            {
                let unit = crate::autopairs::detect_indent_unit(&buf.rope, self.config.tab_size);
                opts.indent_guides.indent_width = if unit == "\t" { 1 } else { unit.len().max(1) };
                opts.indent_guides.active_scope = if opts.indent_guides.scope_enabled
                    && (is_focused || !opts.indent_guides.scope_only_current)
                {
                    self.syntax_states.get(&buf_id).and_then(|st| {
                        let (line, col) = buf.cursor_line_col(buf.cursors.primary().head);
                        st.indent_scope_at(&buf.rope, line, col)
                            .map(|(from, to, indent)| IndentScope { from, to, indent })
                    })
                } else {
                    None
                };
            } else {
                opts.indent_guides.active_scope = None;
            }
            let pos = render_buffer_in_rect(surface, rect, buf, &self.theme, &opts, is_focused);
            if is_focused {
                cursor_pos = pos;
            }
        }
        for sep in &separators {
            render_split_separator(surface, sep.x, sep.y, sep.len, sep.vertical, &self.theme);
        }
        render_statusline_and_cmdline(surface, self.active(), &self.theme, &opts);

        if let Some(overlay) = &self.overlay {
            render_overlay(surface, overlay, &self.theme);
            return None;
        }

        if self.mode == Mode::Insert
            && let Some(cmp) = &self.cmp
            && !cmp.items.is_empty()
        {
            let (ax, ay) = cursor_pos.unwrap_or((0, 0));
            let (cur_line, cur_col) = self
                .active()
                .cursor_line_col(self.active().cursors.primary().head);
            let pinned_x = if cur_line == cmp.anchor_line {
                ax.saturating_sub(cur_col.saturating_sub(cmp.anchor_col) as u16)
            } else {
                ax
            };
            let cmp_overlay = Overlay::Completion {
                items: cmp.to_overlay_items(),
                selected: cmp.selected,
                prefix: cmp.prefix.clone(),
                anchor_x: pinned_x,
                anchor_y: ay,
            };
            render_overlay(surface, &cmp_overlay, &self.theme);
        }

        if let Some(popup) = self.cursor_popup.clone() {
            let (ax, ay) = cursor_pos.unwrap_or((0, 0));
            if let Some(pbuf) = self.buffers.get_mut(&popup.buffer_id) {
                let rect = cursor_popup_rect(
                    surface.width,
                    surface.height,
                    bottom_chrome,
                    pbuf,
                    &popup.title,
                    popup.focused,
                    ax,
                    ay,
                );
                let inner_h = rect.height.saturating_sub(2) as usize;
                let inner_w = rect.width.saturating_sub(2) as usize;
                if popup.focused && inner_h > 0 && inner_w > 0 {
                    let (pline, pcol) = pbuf.cursor_line_col(pbuf.cursors.primary().head);
                    if pline < pbuf.scroll_line {
                        pbuf.scroll_line = pline;
                    } else if pline >= pbuf.scroll_line + inner_h {
                        pbuf.scroll_line = pline + 1 - inner_h;
                    }
                    if pcol < pbuf.scroll_col {
                        pbuf.scroll_col = pcol;
                    } else if pcol >= pbuf.scroll_col + inner_w {
                        pbuf.scroll_col = pcol + 1 - inner_w;
                    }
                }
                let popup_cursor = render_cursor_popup(
                    surface,
                    pbuf,
                    &popup.title,
                    ax,
                    ay,
                    popup.focused,
                    popup.border,
                    &self.theme,
                    bottom_chrome,
                );
                if popup.focused {
                    cursor_pos = popup_cursor;
                }
            }
        }

        if let Some(wk) = self.active_which_key() {
            render_which_key(surface, &wk, &self.theme, bottom_chrome);
        }

        if self.cmdline_suggestions_visible() {
            render_cmdline_suggestions(
                surface,
                &self.cmd_suggestions,
                self.cmd_suggestion_idx,
                &self.theme,
                bottom_chrome,
            );
        }

        let toasts = self.active_notification_toasts();
        if !toasts.is_empty() {
            render_notifications(
                surface,
                &toasts,
                &self.theme,
                bottom_chrome,
                BorderStyle::Rounded,
            );
        }

        cmdline_cursor.or(cursor_pos)
    }

    // ========================================================================
    // Notifications & Standalone Tree-sitter Manager (`:treesitter`)
    // ========================================================================

    pub fn upsert_notification(
        &mut self,
        key: Option<String>,
        title: impl Into<String>,
        message: impl Into<String>,
        level: NotificationLevel,
        ttl: Option<std::time::Duration>,
    ) {
        let expires_at = ttl.map(|d| std::time::Instant::now() + d);
        let title = title.into();
        let message = message.into();
        if let Some(ref k) = key
            && let Some(existing) = self
                .notifications
                .iter_mut()
                .find(|n| n.key.as_deref() == Some(k.as_str()))
        {
            existing.title = title;
            existing.message = message;
            existing.level = level;
            existing.expires_at = expires_at;
            return;
        }
        self.notifications.push(EditorNotification {
            key,
            title,
            message,
            level,
            expires_at,
        });
        if self.notifications.len() > 8 {
            self.notifications.remove(0);
        }
    }

    pub fn prune_expired_notifications(&mut self) {
        let now = std::time::Instant::now();
        self.notifications
            .retain(|n| n.expires_at.is_none_or(|exp| exp > now));
    }

    pub fn active_notification_toasts(&self) -> Vec<NotificationToast> {
        let now = std::time::Instant::now();
        self.notifications
            .iter()
            .filter(|n| n.expires_at.is_none_or(|exp| exp > now))
            .map(|n| NotificationToast {
                title: n.title.clone(),
                message: n.message.clone(),
                level: n.level,
            })
            .collect()
    }

    fn build_treesitter_picker_items(&self, specs: &[ParserSpec]) -> Vec<PickerItem> {
        let parser_dir = vee_syntax::default_parser_install_dir();
        let query_dir = vee_syntax::default_query_install_dir();
        specs
            .iter()
            .map(|spec| {
                let installed_path = self.syntax_registry.installed_parser_path(&spec.name);
                let is_installed = installed_path.is_some();
                let is_installing = self.ts_installing.contains(&spec.name);
                let display = if is_installing {
                    format!("⟳ {} [installing...]", spec.name)
                } else if is_installed {
                    format!("✓ {} [installed]", spec.name)
                } else {
                    format!("  {}", spec.name)
                };
                let mut preview = vec![
                    format!("Language:  {}", spec.name),
                    format!(
                        "Status:    {}",
                        if is_installing {
                            "Installing..."
                        } else if is_installed {
                            "Installed"
                        } else {
                            "Not installed (Enter to install)"
                        }
                    ),
                    format!("Repo:      {}", spec.url),
                ];
                if let Some(rev) = &spec.revision {
                    preview.push(format!("Revision:  {rev}"));
                } else if let Some(branch) = &spec.branch {
                    preview.push(format!("Branch:    {branch}"));
                }
                if let Some(loc) = &spec.location {
                    preview.push(format!("Subdir:    {loc}"));
                }
                if let Some(p) = installed_path {
                    preview.push(format!("Parser:    {}", p.display()));
                } else if let Some(pd) = &parser_dir {
                    preview.push(format!("Install:   {}", pd.display()));
                }
                if let Some(qd) = &query_dir {
                    let lang_q = qd.join(&spec.name);
                    if lang_q.is_dir() {
                        preview.push(format!("Queries:   {}", lang_q.display()));
                    }
                }
                preview.push(String::new());
                preview.push("Keybindings:".into());
                preview.push("  <CR>   Install & compile parser + queries".into());
                preview.push("  <C-d>  Uninstall parser + queries".into());

                PickerItem {
                    display,
                    path: None,
                    relative_path: Some(spec.name.clone()),
                    line: None,
                    col: None,
                    line_content: None,
                    match_ranges: Vec::new(),
                    buffer_id: None,
                    preview_override: Some(preview),
                    git_status: None,
                    frecency: None,
                }
            })
            .collect()
    }

    fn execute_treesitter_ex_command(&mut self, cmd: &str, arg: &str) {
        let trimmed = arg.trim();
        match cmd {
            "TSInstall" => {
                if trimmed.is_empty() {
                    self.open_treesitter_picker();
                } else {
                    for lang in trimmed.split_whitespace() {
                        self.install_treesitter_language(lang);
                    }
                }
            }
            "TSUninstall" => {
                if trimmed.is_empty() {
                    self.open_treesitter_picker();
                } else {
                    for lang in trimmed.split_whitespace() {
                        self.uninstall_treesitter_language(lang);
                    }
                }
            }
            "TSUpdate" => {
                self.refresh_treesitter_catalog(false);
            }
            _ => {
                let mut parts = trimmed.split_whitespace();
                match parts.next() {
                    None => self.open_treesitter_picker(),
                    Some("install") => {
                        let langs: Vec<&str> = parts.collect();
                        if langs.is_empty() {
                            self.open_treesitter_picker();
                        } else {
                            for lang in langs {
                                self.install_treesitter_language(lang);
                            }
                        }
                    }
                    Some("uninstall") | Some("remove") => {
                        let langs: Vec<&str> = parts.collect();
                        if langs.is_empty() {
                            self.open_treesitter_picker();
                        } else {
                            for lang in langs {
                                self.uninstall_treesitter_language(lang);
                            }
                        }
                    }
                    Some("update") | Some("refresh") => {
                        self.refresh_treesitter_catalog(false);
                    }
                    Some(lang) => {
                        self.install_treesitter_language(lang);
                    }
                }
            }
        }
    }

    pub fn open_treesitter_picker(&mut self) {
        if self.ts_catalog.is_none()
            && let Some(cache_dir) = vee_syntax::default_cache_dir()
            && let Some(cached) = vee_syntax::manager::load_cached_catalog(&cache_dir)
        {
            self.ts_catalog = Some(cached);
        }
        self.open_finder(PickerKind::TreeSitter);
        if self.ts_catalog.is_none() {
            self.refresh_treesitter_catalog(true);
        }
    }

    fn refresh_treesitter_catalog(&mut self, open_picker_if_active: bool) {
        if self.ts_catalog_loading {
            return;
        }
        let Some(cache_dir) = vee_syntax::default_cache_dir() else {
            self.upsert_notification(
                Some("ts:catalog".into()),
                "Tree-sitter",
                "Could not determine OS cache directory",
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(5)),
            );
            return;
        };
        self.ts_catalog_loading = true;
        self.upsert_notification(
            Some("ts:catalog".into()),
            "Tree-sitter",
            "Fetching language catalog...",
            NotificationLevel::Progress,
            None,
        );
        let repo = self.config.treesitter.queries_repo.clone();
        let branch = self.config.treesitter.queries_branch.clone();
        let tx = self.ts_event_tx.clone();
        tokio::task::spawn_blocking(move || {
            match vee_syntax::manager::fetch_and_cache_catalog(&cache_dir, &repo, &branch) {
                Ok(specs) => {
                    let _ = tx.send(TreeSitterAsyncEvent::CatalogLoaded {
                        specs,
                        open_picker_if_active,
                    });
                }
                Err(e) => {
                    let _ = tx.send(TreeSitterAsyncEvent::CatalogFailed(e.to_string()));
                }
            }
        });
    }

    pub fn install_treesitter_language(&mut self, lang: &str) {
        let lang = lang.trim().to_string();
        if lang.is_empty() {
            return;
        }
        if self.ts_installing.contains(&lang) {
            self.upsert_notification(
                Some(format!("ts:{lang}")),
                "Tree-sitter",
                format!("{lang} is already installing..."),
                NotificationLevel::Info,
                Some(std::time::Duration::from_secs(3)),
            );
            return;
        }
        let (Some(parser_dir), Some(query_dir), Some(cache_dir)) = (
            vee_syntax::default_parser_install_dir(),
            vee_syntax::default_query_install_dir(),
            vee_syntax::default_cache_dir(),
        ) else {
            self.upsert_notification(
                Some(format!("ts:{lang}")),
                "Tree-sitter",
                "Could not determine OS data/cache directory",
                NotificationLevel::Error,
                Some(std::time::Duration::from_secs(5)),
            );
            return;
        };

        let cached_spec = self
            .ts_catalog
            .as_ref()
            .and_then(|specs| specs.iter().find(|s| s.name == lang).cloned())
            .or_else(|| {
                vee_syntax::manager::load_cached_catalog(&cache_dir)
                    .and_then(|specs| specs.into_iter().find(|s| s.name == lang))
            });

        self.ts_installing.insert(lang.clone());
        self.upsert_notification(
            Some(format!("ts:{lang}")),
            "Tree-sitter",
            format!("Installing {lang}..."),
            NotificationLevel::Progress,
            None,
        );
        self.status_message = format!("Tree-sitter: installing {lang}...");

        let repo = self.config.treesitter.queries_repo.clone();
        let branch = self.config.treesitter.queries_branch.clone();
        let tx = self.ts_event_tx.clone();

        tokio::task::spawn_blocking(move || {
            let spec = match cached_spec {
                Some(s) => s,
                None => {
                    let _ = tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Progress {
                        lang: lang.clone(),
                        stage: "Fetching language catalog...".into(),
                    }));
                    match vee_syntax::manager::fetch_and_cache_catalog(&cache_dir, &repo, &branch) {
                        Ok(specs) => match specs.into_iter().find(|s| s.name == lang) {
                            Some(s) => s,
                            None => {
                                let _ =
                                    tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Failed {
                                        lang: lang.clone(),
                                        error: format!("unknown language '{lang}' in catalog"),
                                    }));
                                return;
                            }
                        },
                        Err(e) => {
                            let _ = tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Failed {
                                lang: lang.clone(),
                                error: e.to_string(),
                            }));
                            return;
                        }
                    }
                }
            };

            let res = vee_syntax::manager::install_language(
                &spec,
                &parser_dir,
                &query_dir,
                &cache_dir,
                &repo,
                &branch,
                |ev| {
                    let _ = tx.send(TreeSitterAsyncEvent::Install(ev));
                },
            );
            if let Err(e) = res {
                let _ = tx.send(TreeSitterAsyncEvent::Install(InstallEvent::Failed {
                    lang,
                    error: e.to_string(),
                }));
            }
        });
    }

    pub fn uninstall_treesitter_language(&mut self, lang: &str) {
        let lang = lang.trim();
        let (Some(parser_dir), Some(query_dir)) = (
            vee_syntax::default_parser_install_dir(),
            vee_syntax::default_query_install_dir(),
        ) else {
            return;
        };
        match vee_syntax::manager::uninstall_language(lang, &parser_dir, &query_dir) {
            Ok(removed) => {
                self.syntax_registry.disable_and_unload(lang);
                let matching_ids: Vec<BufferId> = self
                    .buffers
                    .iter()
                    .filter(|(_, b)| b.language.as_deref() == Some(lang))
                    .map(|(&id, _)| id)
                    .collect();
                for id in matching_ids {
                    self.syntax_states.remove(&id);
                    self.highlight_cache.remove(&id);
                    if let Some(b) = self.buffers.get_mut(&id) {
                        b.highlights.clear();
                    }
                }
                let msg = if removed {
                    format!("{lang} uninstalled")
                } else {
                    format!("{lang} was not installed in vee data dir")
                };
                self.status_message = format!("Tree-sitter: {msg}");
                self.upsert_notification(
                    Some(format!("ts:{lang}")),
                    "Tree-sitter",
                    msg,
                    NotificationLevel::Info,
                    Some(std::time::Duration::from_secs(3)),
                );
            }
            Err(e) => {
                self.upsert_notification(
                    Some(format!("ts:{lang}")),
                    "Tree-sitter",
                    format!("Uninstall {lang} failed: {e}"),
                    NotificationLevel::Error,
                    Some(std::time::Duration::from_secs(5)),
                );
            }
        }
    }

    fn reload_syntax_for_language(&mut self, lang: &str) -> usize {
        self.syntax_registry.enable_and_reload(lang);
        let matching_ids: Vec<BufferId> = self
            .buffers
            .iter()
            .filter(|(_, b)| b.language.as_deref() == Some(lang))
            .map(|(&id, _)| id)
            .collect();
        let mut parsed_count = 0usize;
        for id in matching_ids {
            if let Ok(mut state) = SyntaxState::new(lang, &self.syntax_registry)
                && let Some(buf) = self.buffers.get_mut(&id)
            {
                state.parse_full(&buf.rope);
                buf.highlights = state.highlights(&buf.rope, &self.syntax_registry);
                self.syntax_states.insert(id, state);
                self.highlight_cache.remove(&id);
                parsed_count += 1;
            }
        }
        parsed_count
    }

    fn poll_treesitter_events(&mut self) {
        while let Ok(ev) = self.ts_event_rx.try_recv() {
            match ev {
                TreeSitterAsyncEvent::CatalogLoaded {
                    specs,
                    open_picker_if_active,
                } => {
                    let count = specs.len();
                    self.ts_catalog_loading = false;
                    self.ts_catalog = Some(specs.clone());
                    if open_picker_if_active
                        && self
                            .finder
                            .as_ref()
                            .is_some_and(|f| f.kind == PickerKind::TreeSitter)
                    {
                        let items = self.build_treesitter_picker_items(&specs);
                        if let Some(sess) = &mut self.finder {
                            sess.all_items = items;
                        }
                        self.update_finder_results();
                    }
                    self.upsert_notification(
                        Some("ts:catalog".into()),
                        "Tree-sitter",
                        format!("Loaded {count} languages"),
                        NotificationLevel::Success,
                        Some(std::time::Duration::from_millis(2500)),
                    );
                }
                TreeSitterAsyncEvent::CatalogFailed(err) => {
                    self.ts_catalog_loading = false;
                    self.upsert_notification(
                        Some("ts:catalog".into()),
                        "Tree-sitter",
                        format!("Catalog fetch failed: {err}"),
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(6)),
                    );
                }
                TreeSitterAsyncEvent::Install(InstallEvent::Progress { lang, stage }) => {
                    self.upsert_notification(
                        Some(format!("ts:{lang}")),
                        "Tree-sitter",
                        format!("{lang}: {stage}"),
                        NotificationLevel::Progress,
                        None,
                    );
                }
                TreeSitterAsyncEvent::Install(InstallEvent::Completed {
                    lang,
                    parser_path: _,
                    query_files,
                }) => {
                    self.ts_installing.remove(&lang);
                    let parsed = self.reload_syntax_for_language(&lang);
                    let msg = if parsed > 0 {
                        format!(
                            "{lang} installed & parsed ({query_files} queries, {parsed} buffer(s))"
                        )
                    } else {
                        format!("{lang} installed & ready ({query_files} queries)")
                    };
                    self.status_message = format!("Tree-sitter: {msg}");
                    self.upsert_notification(
                        Some(format!("ts:{lang}")),
                        "Tree-sitter",
                        msg,
                        NotificationLevel::Success,
                        Some(std::time::Duration::from_secs(4)),
                    );
                }
                TreeSitterAsyncEvent::Install(InstallEvent::Failed { lang, error }) => {
                    self.ts_installing.remove(&lang);
                    self.status_message = format!("Tree-sitter: {lang} failed: {error}");
                    self.upsert_notification(
                        Some(format!("ts:{lang}")),
                        "Tree-sitter",
                        format!("{lang} failed: {error}"),
                        NotificationLevel::Error,
                        Some(std::time::Duration::from_secs(6)),
                    );
                }
            }
        }
    }

    // ========================================================================
    // Grapple (`grapple.nvim`) per-branch quick list
    // ========================================================================

    fn ensure_grapple_store(&mut self) -> &mut GrappleStore {
        let resolved = resolve_scope(&self.config.grapple.scope, &self.workspace_root);
        let needs_reload = self
            .grapple_store
            .as_ref()
            .is_none_or(|s| s.scope.id != resolved.id);
        if needs_reload {
            let dir = self.config.resolved_grapple_dir();
            self.grapple_store = Some(GrappleStore::load(resolved, dir));
        }
        self.grapple_store.as_mut().unwrap()
    }

    fn active_file_path_and_cursor(&self) -> Option<(PathBuf, (usize, usize))> {
        let buf = self.active();
        let path = buf.kind.file_path()?.to_path_buf();
        let (line0, col) = buf.cursor_line_col(buf.cursors.primary().head);
        Some((path, (line0 + 1, col)))
    }

    /// Toggles the active file buffer in the current branch's Grapple quick list (`<leader>ha`).
    pub fn grapple_toggle(&mut self) {
        let Some((path, cursor)) = self.active_file_path_and_cursor() else {
            self.status_message = "Grapple: active buffer is not a file".into();
            return;
        };
        let (added, label, count) = {
            let store = self.ensure_grapple_store();
            let added = store.toggle(&path, Some(cursor));
            (added, store.scope.label.clone(), store.tags.len())
        };
        let fname = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        self.status_message = if added {
            format!("Grapple [{label}]: tagged {fname} ({count} total)")
        } else {
            format!("Grapple [{label}]: untagged {fname} ({count} total)")
        };
        if self.grapple_menu.is_some() {
            self.refresh_grapple_overlay();
        }
    }

    /// Clears all tags in the current branch's Grapple quick list.
    pub fn grapple_reset(&mut self) {
        let label = {
            let store = self.ensure_grapple_store();
            store.reset();
            store.scope.label.clone()
        };
        self.status_message = format!("Grapple [{label}]: cleared all tags");
        if self.grapple_menu.is_some() {
            self.refresh_grapple_overlay();
        }
    }

    /// Opens or closes the interactive Grapple quick-list menu (`<leader><leader>`).
    pub fn grapple_toggle_menu(&mut self) {
        if self.grapple_menu.is_some() {
            self.grapple_menu = None;
            self.overlay = None;
            return;
        }
        // Update stored cursor for current buffer if tagged, and pre-select it in the menu
        let active_info = self.active_file_path_and_cursor();
        let initial_selected = {
            let store = self.ensure_grapple_store();
            if let Some((ref path, (line1, col))) = active_info {
                store.update_cursor(path, line1, col);
                store.find_index(path).unwrap_or(0)
            } else {
                0
            }
        };
        self.grapple_menu = Some(GrappleSession {
            selected: initial_selected,
            pending_g: false,
        });
        self.refresh_grapple_overlay();
    }

    fn refresh_grapple_overlay(&mut self) {
        let active_path = self.active().kind.file_path().map(PathBuf::from);
        let quick_chars: Vec<char> = self.config.grapple.quick_select.chars().collect();
        let nerd = self.config.nerd_font;
        let width = self.config.grapple.width;
        let height = self.config.grapple.height;
        let border = BorderStyle::parse(&self.config.grapple.border);

        let (title, items, len) = {
            let store = self.ensure_grapple_store();
            let title = format!(" Grapple ({}) ", store.scope.label);
            let items: Vec<GrappleItem> = store
                .tags
                .iter()
                .enumerate()
                .map(|(idx, tag)| {
                    let display_path = store.display_path(tag);
                    let is_current = active_path
                        .as_deref()
                        .is_some_and(|p| paths_match(p, &tag.path));
                    let exists = tag.path.exists();
                    let icon = if nerd {
                        let fname = tag
                            .path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&display_path);
                        let dev = vee_ui::icons::file_icon(fname);
                        Some((dev.glyph.to_string(), Some(dev.color)))
                    } else {
                        None
                    };
                    GrappleItem {
                        quick_key: quick_chars.get(idx).copied(),
                        display_path,
                        name: tag.name.clone(),
                        is_current,
                        exists,
                        icon,
                    }
                })
                .collect();
            let len = items.len();
            (title, items, len)
        };

        let selected = if let Some(sess) = self.grapple_menu.as_mut() {
            if len == 0 {
                sess.selected = 0;
            } else if sess.selected >= len {
                sess.selected = len - 1;
            }
            sess.selected
        } else {
            0
        };

        self.overlay = Some(Overlay::Grapple {
            title,
            footer:
                "<CR> open · 1-9 quick · d remove · J/K reorder · <C-v>/<C-h> split · q/<Esc> close"
                    .to_string(),
            items,
            selected,
            width,
            height,
            border,
        });
    }

    async fn grapple_open_tag(&mut self, tag: GrappleTag, split: Option<SplitDirection>) {
        // Save current file's cursor before leaving if it is tagged
        if let Some((cur_path, (line1, col))) = self.active_file_path_and_cursor() {
            let store = self.ensure_grapple_store();
            store.update_cursor(&cur_path, line1, col);
        }
        if let Some(dir) = split {
            self.window_split(dir, SplitPlacement::After, None);
        }
        match self.open_path(&tag.path).await {
            Ok(_) => {
                if let Some((line1, col)) = tag.cursor {
                    let buf = self.active_mut();
                    let line0 = line1
                        .saturating_sub(1)
                        .min(buf.line_count().saturating_sub(1));
                    let line_start = motion::line_start_char(&buf.rope, line0);
                    let line_end = motion::line_last_char(&buf.rope, line0, false);
                    let pos = (line_start + col).min(line_end).min(buf.rope.len_chars());
                    buf.cursors = CursorSet::single(Cursor::point(pos));
                }
            }
            Err(e) => {
                self.status_message =
                    format!("Grapple: failed to open {}: {e}", tag.path.display());
            }
        }
    }

    /// Cycles to the next (`next == true`, `]h`) or previous (`next == false`, `[h`) Grapple tag.
    pub async fn grapple_cycle(&mut self, next: bool) {
        let cur_path = self.active().kind.file_path().map(PathBuf::from);
        let target = {
            let store = self.ensure_grapple_store();
            store.cycle(next, cur_path.as_deref()).cloned()
        };
        if let Some(tag) = target {
            self.grapple_open_tag(tag, None).await;
        } else {
            self.status_message = "Grapple: quick list is empty".into();
        }
    }

    async fn handle_grapple_key(&mut self, key: KeyEvent) {
        let Some(sess) = self.grapple_menu.as_mut() else {
            return;
        };
        if sess.pending_g {
            sess.pending_g = false;
            if key.code == KeyCode::Char('g') && key.modifiers.is_empty() {
                sess.selected = 0;
                self.refresh_grapple_overlay();
            }
            return;
        }

        // Quick-select keys (default `1`..`9`) jump immediately
        if key.modifiers.is_empty()
            && let KeyCode::Char(c) = key.code
            && let Some(idx) = self
                .config
                .grapple
                .quick_select
                .chars()
                .position(|q| q == c)
        {
            let tag = {
                let store = self.ensure_grapple_store();
                store.tags.get(idx).cloned()
            };
            if let Some(tag) = tag {
                self.grapple_menu = None;
                self.overlay = None;
                self.grapple_open_tag(tag, None).await;
                return;
            }
        }

        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.grapple_menu = None;
                self.overlay = None;
            }
            KeyCode::Char('j') | KeyCode::Down
                if !key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                let len = self.ensure_grapple_store().tags.len();
                if len > 0
                    && let Some(s) = self.grapple_menu.as_mut()
                {
                    s.selected = (s.selected + 1).min(len - 1);
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('k') | KeyCode::Up if !key.modifiers.contains(KeyModifiers::CONTROL) => {
                if let Some(s) = self.grapple_menu.as_mut() {
                    s.selected = s.selected.saturating_sub(1);
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('g') if key.modifiers.is_empty() => {
                if let Some(s) = self.grapple_menu.as_mut() {
                    s.pending_g = true;
                }
            }
            KeyCode::Char('G') => {
                let len = self.ensure_grapple_store().tags.len();
                if let Some(s) = self.grapple_menu.as_mut() {
                    s.selected = len.saturating_sub(1);
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Enter => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                self.grapple_menu = None;
                self.overlay = None;
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, None).await;
                }
            }
            KeyCode::Char('v') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                self.grapple_menu = None;
                self.overlay = None;
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, Some(SplitDirection::Vertical))
                        .await;
                }
            }
            KeyCode::Char('h' | 's') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let tag = self.ensure_grapple_store().tags.get(idx).cloned();
                self.grapple_menu = None;
                self.overlay = None;
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, Some(SplitDirection::Horizontal))
                        .await;
                }
            }
            KeyCode::Char('d' | 'x') | KeyCode::Delete => {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                let _ = self.ensure_grapple_store().remove_at(idx);
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('J') | KeyCode::Char('j')
                if key.code == KeyCode::Char('J')
                    || key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                if let Some(new_idx) = self.ensure_grapple_store().move_tag(idx, 1)
                    && let Some(s) = self.grapple_menu.as_mut()
                {
                    s.selected = new_idx;
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('K') | KeyCode::Char('k')
                if key.code == KeyCode::Char('K')
                    || key.modifiers.contains(KeyModifiers::CONTROL) =>
            {
                let idx = self.grapple_menu.as_ref().map_or(0, |s| s.selected);
                if let Some(new_idx) = self.ensure_grapple_store().move_tag(idx, -1)
                    && let Some(s) = self.grapple_menu.as_mut()
                {
                    s.selected = new_idx;
                }
                self.refresh_grapple_overlay();
            }
            KeyCode::Char('c') if key.modifiers.is_empty() => {
                self.grapple_reset();
            }
            _ => {}
        }
    }

    async fn execute_grapple_ex_command(&mut self, arg: &str) {
        let mut parts = arg.split_whitespace();
        let sub = parts.next().unwrap_or("toggle");
        match sub {
            "toggle" => self.grapple_toggle(),
            "tag" => {
                let name = parts.next().map(String::from);
                if let Some((path, cursor)) = self.active_file_path_and_cursor() {
                    let store = self.ensure_grapple_store();
                    store.tag(&path, name.clone(), Some(cursor));
                    let label = store.scope.label.clone();
                    self.status_message = format!("Grapple [{label}]: tagged {}", path.display());
                } else {
                    self.status_message = "Grapple: active buffer is not a file".into();
                }
            }
            "untag" => {
                if let Some((path, _)) = self.active_file_path_and_cursor() {
                    let removed = self.ensure_grapple_store().untag(&path);
                    self.status_message = if removed {
                        format!("Grapple: untagged {}", path.display())
                    } else {
                        "Grapple: file is not tagged".into()
                    };
                }
            }
            "toggle_tags" | "open_tags" | "tags" => self.grapple_toggle_menu(),
            "cycle_tags" | "cycle" => {
                let dir = parts.next().unwrap_or("next");
                let next = !matches!(dir, "prev" | "previous" | "backward");
                self.grapple_cycle(next).await;
            }
            "select" => {
                let Some(key) = parts.next() else {
                    self.status_message = "Usage: :Grapple select <index|name>".into();
                    return;
                };
                let tag = {
                    let store = self.ensure_grapple_store();
                    if let Ok(idx) = key.parse::<usize>() {
                        store.select_index(idx).cloned()
                    } else {
                        store.select_name(key).cloned()
                    }
                };
                if let Some(tag) = tag {
                    self.grapple_open_tag(tag, None).await;
                } else {
                    self.status_message = format!("Grapple: no tag matching `{key}`");
                }
            }
            "reset" | "clear" => self.grapple_reset(),
            other => {
                self.status_message = format!("Unknown Grapple subcommand: {other}");
            }
        }
    }
}

/// Deletes the previous word (or punctuation run) backward from `s`,
/// matching Neovim/readline `<C-w>` / `<C-BS>` behavior.
fn delete_last_word_in_string(s: &mut String) {
    while s.chars().last().is_some_and(|c| c.is_whitespace()) {
        s.pop();
    }
    let Some(last) = s.chars().last() else {
        return;
    };
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    if is_word(last) {
        while s.chars().last().is_some_and(is_word) {
            s.pop();
        }
    } else {
        while s
            .chars()
            .last()
            .is_some_and(|c| !c.is_whitespace() && !is_word(c))
        {
            s.pop();
        }
    }
}

/// Lexically normalizes `.` and `..` path components without requiring the path to exist on disk.
fn strip_windows_verbatim_prefix(path: &Path) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str()
            && let Some(rest) = s.strip_prefix(r"\\?\")
        {
            let bytes = rest.as_bytes();
            if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
                return PathBuf::from(rest);
            }
        }
    }
    path.to_path_buf()
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let stripped = strip_windows_verbatim_prefix(path);
    let mut out = PathBuf::new();
    for comp in stripped.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// Returns true if two paths refer to the same file (fast equality check with canonicalize fallback).
fn paths_match(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => normalize_lexical_path(a) == normalize_lexical_path(b),
    }
}

fn is_gf_path_char(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(
            c,
            '/' | '\\' | '.' | '_' | '-' | '~' | '%' | '$' | '{' | '}' | ':' | '+' | '@' | '#'
        )
}

fn strip_matching_quotes(s: &str) -> &str {
    if s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"'))
            || (s.starts_with('\'') && s.ends_with('\''))
            || (s.starts_with('`') && s.ends_with('`')))
    {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn is_windows_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
}

fn looks_like_explicit_path(s: &str) -> bool {
    s.starts_with('~')
        || s.starts_with('%')
        || s.starts_with('$')
        || s.starts_with('/')
        || s.starts_with('\\')
        || s.starts_with("./")
        || s.starts_with("../")
        || s.starts_with(".\\")
        || s.starts_with("..\\")
        || is_windows_drive_prefix(s)
}

fn clean_unquoted_gf_token(raw: &str) -> &str {
    let mut s = raw.trim_end_matches(':');
    while let Some(rest) = s.strip_prefix('{') {
        s = rest;
    }
    while s.ends_with('}') && s.matches('}').count() > s.matches("${").count() {
        s = &s[..s.len() - 1];
    }
    s.trim_end_matches(':')
}

fn find_enclosing_quoted_span(chars: &[char], col: usize) -> Option<(usize, usize)> {
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        let is_quote = match ch {
            '"' | '`' => true,
            '\'' => i == 0 || !chars[i - 1].is_alphanumeric(),
            _ => false,
        };
        if is_quote {
            let start = i;
            let mut j = i + 1;
            while j < chars.len() {
                if ch != '`' && chars[j] == '\\' && j + 1 < chars.len() && chars[j + 1] == ch {
                    j += 2;
                    continue;
                }
                if chars[j] == ch {
                    if col >= start && col <= j && start + 1 < j {
                        return Some((start + 1, j));
                    }
                    i = j + 1;
                    break;
                }
                j += 1;
            }
            if j >= chars.len() {
                i = start + 1;
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Extracts ordered candidate file path strings under `col` in `line`, along with
/// the preferred index to use for `fff` fallback / error reporting if none exist on disk.
fn extract_gf_candidates(line: &str, col: usize) -> (Vec<String>, usize) {
    let trimmed_line = line.trim_end_matches(['\r', '\n']);
    let chars: Vec<char> = trimmed_line.chars().collect();
    if chars.is_empty() {
        return (Vec::new(), 0);
    }

    let quoted = find_enclosing_quoted_span(&chars, col).and_then(|(qs, qe)| {
        let inner = chars[qs..qe].iter().collect::<String>();
        let trimmed = inner.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_string())
        }
    });

    let unquoted = if col < chars.len() && is_gf_path_char(chars[col]) {
        let mut s = col;
        while s > 0 && is_gf_path_char(chars[s - 1]) {
            s -= 1;
        }
        let mut e = col;
        while e < chars.len() && is_gf_path_char(chars[e]) {
            e += 1;
        }
        let raw: String = chars[s..e].iter().collect();
        let cleaned = clean_unquoted_gf_token(&raw);
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned.to_string())
        }
    } else {
        None
    };

    let mut out = Vec::new();
    let mut fallback_idx = 0;

    match (quoted, unquoted) {
        (Some(q), Some(u)) if q != u => {
            let prefer_unquoted_fallback =
                q.chars().any(char::is_whitespace) && !looks_like_explicit_path(&q);
            out.push(q);
            out.push(u);
            if prefer_unquoted_fallback {
                fallback_idx = 1;
            }
        }
        (Some(q), _) => out.push(q),
        (None, Some(u)) => out.push(u),
        (None, None) => return (out, 0),
    }

    // Handle `prefix:path` (e.g. `file:~/foo.txt` or `error:src/main.rs:10`) without breaking `C:\...`
    let extra: Vec<String> = out
        .iter()
        .filter_map(|cand| {
            if is_windows_drive_prefix(cand) {
                return None;
            }
            let (_, rest) = cand.split_once(':')?;
            let rest = rest.trim();
            if !rest.is_empty()
                && !rest.bytes().all(|b| b.is_ascii_digit())
                && (looks_like_explicit_path(rest) || rest.contains('/') || rest.contains('\\'))
            {
                Some(rest.to_string())
            } else {
                None
            }
        })
        .collect();
    for item in extra {
        if !out.contains(&item) {
            out.push(item);
        }
    }

    (out, fallback_idx)
}

/// Parses optional trailing `:line` or `:line:col` (1-based) from a path reference,
/// returning `(path_part, Some((line_0based, col_0based)))` while preserving Windows drive letters.
fn split_path_and_location(raw: &str) -> (&str, Option<(usize, Option<usize>)>) {
    let trimmed = raw.trim_end_matches(':');
    let Some((before_last, last)) = trimmed.rsplit_once(':') else {
        return (trimmed, None);
    };
    if last.is_empty() || !last.bytes().all(|b| b.is_ascii_digit()) {
        return (trimmed, None);
    }
    if before_last.is_empty()
        || (before_last.len() == 1 && before_last.as_bytes()[0].is_ascii_alphabetic())
    {
        return (trimmed, None);
    }
    let Ok(n1) = last.parse::<usize>() else {
        return (trimmed, None);
    };
    if let Some((before_prev, prev)) = before_last.rsplit_once(':')
        && !before_prev.is_empty()
        && !(before_prev.len() == 1 && before_prev.as_bytes()[0].is_ascii_alphabetic())
        && !prev.is_empty()
        && prev.bytes().all(|b| b.is_ascii_digit())
        && let Ok(line_1based) = prev.parse::<usize>()
    {
        return (
            before_prev,
            Some((line_1based.saturating_sub(1), Some(n1.saturating_sub(1)))),
        );
    }
    (before_last, Some((n1.saturating_sub(1), None)))
}

fn resolve_existing_gf_path(
    expanded: &Path,
    base: &Path,
    workspace_root: &Path,
) -> Option<PathBuf> {
    let try_one = |p: &Path| -> Option<PathBuf> {
        if p.is_absolute() {
            p.exists().then(|| p.to_path_buf())
        } else {
            let rel_base = base.join(p);
            if rel_base.exists() {
                return Some(rel_base);
            }
            let rel_root = workspace_root.join(p);
            if rel_root.exists() {
                return Some(rel_root);
            }
            None
        }
    };

    if let Some(found) = try_one(expanded) {
        return Some(found);
    }

    #[cfg(not(windows))]
    if let Some(s) = expanded.to_str()
        && s.contains('\\')
    {
        let normalized = s.replace('\\', "/");
        if let Some(found) = try_one(Path::new(&normalized)) {
            return Some(found);
        }
    }

    None
}

fn gf_fff_query(_raw_path: &str, expanded_path: &Path, workspace_root: &Path) -> Option<String> {
    if expanded_path.is_absolute() {
        let norm_exp = normalize_lexical_path(expanded_path);
        let norm_root = normalize_lexical_path(workspace_root);
        let rel = norm_exp.strip_prefix(&norm_root).ok().or_else(|| {
            std::fs::canonicalize(workspace_root)
                .ok()
                .and_then(|canon_root| norm_exp.strip_prefix(&canon_root).ok())
        });
        return rel.and_then(|r| {
            let s = r.to_string_lossy().replace('\\', "/");
            if s.is_empty() { None } else { Some(s) }
        });
    }
    let s = expanded_path.to_string_lossy().replace('\\', "/");
    if s.is_empty() || s.contains('%') || s.contains('$') {
        None
    } else {
        Some(s)
    }
}

/// Normalizes Markdown fenced code block language tags to `vee-syntax` language names.
fn normalize_fence_language(tag: &str) -> &str {
    match tag.trim().to_ascii_lowercase().as_str() {
        "rs" | "rust" => "rust",
        "ts" | "typescript" => "typescript",
        "tsx" => "tsx",
        "js" | "javascript" | "mjs" | "cjs" => "javascript",
        "py" | "python" => "python",
        "go" | "golang" => "go",
        "lua" => "lua",
        "c" => "c",
        "cc" | "cxx" | "cpp" | "c++" => "cpp",
        "sh" | "bash" | "zsh" | "shell" => "bash",
        "json" | "jsonc" => "json",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "md" | "markdown" => "markdown",
        "css" => "css",
        "sql" => "sql",
        "zig" => "zig",
        "diff" | "patch" => "diff",
        "vim" | "viml" => "vim",
        _ => tag.trim(),
    }
}

/// Highlights an LSP hover Markdown string using Tree-sitter for fenced code blocks
/// (via zero-Rope `SyntaxRegistry::highlight_str` with reused thread-local parser/cursor)
/// and lightweight Markdown prose highlighting for headings, rules, bold, and inline code.
pub fn highlight_lsp_hover(
    text: &str,
    default_lang: Option<&str>,
    registry: &SyntaxRegistry,
) -> Vec<HighlightSpan> {
    let mut spans: Vec<HighlightSpan> = Vec::with_capacity(text.len() / 16);
    let mut in_fence = false;
    let mut fence_lang: Option<&str> = None;
    let mut block_start_byte: usize = 0;
    let mut offset: usize = 0;

    let flush_code_block = |block_text: &str,
                            block_offset: usize,
                            lang: Option<&str>,
                            spans: &mut Vec<HighlightSpan>| {
        if block_text.is_empty() {
            return;
        }
        let Some(lang_name) = lang.or(default_lang) else {
            return;
        };
        for mut s in registry.highlight_str(lang_name, block_text) {
            s.start_byte += block_offset;
            s.end_byte += block_offset;
            spans.push(s);
        }
    };

    for raw_line in text.split_inclusive('\n') {
        let line_len = raw_line.len();
        let line = raw_line.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();

        if let Some(after_ticks) = trimmed.strip_prefix("```") {
            if in_fence {
                flush_code_block(
                    &text[block_start_byte..offset],
                    block_start_byte,
                    fence_lang,
                    &mut spans,
                );
                in_fence = false;
                fence_lang = None;
            } else {
                in_fence = true;
                let tag = after_ticks.split_whitespace().next().unwrap_or("");
                fence_lang = if tag.is_empty() {
                    None
                } else {
                    Some(normalize_fence_language(tag))
                };
                block_start_byte = offset + line_len;
            }
            spans.push(HighlightSpan {
                start_byte: offset,
                end_byte: offset + line.len(),
                capture: std::borrow::Cow::Borrowed("comment"),
            });
            offset += line_len;
            continue;
        }

        if in_fence {
            offset += line_len;
            continue;
        }

        // Markdown prose highlighting outside code fences
        if trimmed.starts_with('#') {
            spans.push(HighlightSpan {
                start_byte: offset,
                end_byte: offset + line.len(),
                capture: std::borrow::Cow::Borrowed("keyword"),
            });
        } else if trimmed == "---" || trimmed == "***" || trimmed == "___" {
            spans.push(HighlightSpan {
                start_byte: offset,
                end_byte: offset + line.len(),
                capture: std::borrow::Cow::Borrowed("comment"),
            });
        } else {
            // Inline code (`...`) and bold (**...**)
            let bytes = line.as_bytes();
            let mut i = 0;
            while i < bytes.len() {
                if bytes[i] == b'`' {
                    if let Some(rel) = bytes[i + 1..].iter().position(|&b| b == b'`') {
                        let end = i + 1 + rel + 1;
                        spans.push(HighlightSpan {
                            start_byte: offset + i,
                            end_byte: offset + end,
                            capture: std::borrow::Cow::Borrowed("string"),
                        });
                        i = end;
                        continue;
                    }
                } else if i + 1 < bytes.len() && bytes[i] == b'*' && bytes[i + 1] == b'*' {
                    if let Some(rel) = line[i + 2..].find("**") {
                        let end = i + 2 + rel + 2;
                        spans.push(HighlightSpan {
                            start_byte: offset + i,
                            end_byte: offset + end,
                            capture: std::borrow::Cow::Borrowed("type"),
                        });
                        i = end;
                        continue;
                    }
                }
                i += 1;
            }
        }

        offset += line_len;
    }

    // Flush unclosed fence if server omitted closing ticks
    if in_fence && block_start_byte < text.len() {
        flush_code_block(
            &text[block_start_byte..],
            block_start_byte,
            fence_lang,
            &mut spans,
        );
    }

    spans.sort_by_key(|s| (s.start_byte, s.end_byte));
    spans
}

/// Resolves the executable path to re-exec on `:restart`.
///
/// On Linux, if the running binary was replaced on disk (e.g. via `cargo install --path .`),
/// `/proc/self/exe` appends `" (deleted)"`. Stripping that suffix lets `:restart` launch
/// the newly installed binary seamlessly.
pub fn resolve_restart_exe(exe: PathBuf) -> PathBuf {
    let raw = exe.to_string_lossy();
    if let Some(stripped) = raw.strip_suffix(" (deleted)") {
        PathBuf::from(stripped)
    } else {
        exe
    }
}

/// Locates the first signed decimal (or `0x`/`0X` hex) integer at or after `start_col`
/// (up to optional `end_col`) on `line` and returns `(from_char, to_char, incremented_text)`.
fn find_and_increment_number(
    rope: &ropey::Rope,
    line: usize,
    start_col: usize,
    end_col: Option<usize>,
    delta: i128,
) -> Option<(usize, usize, String)> {
    if line >= rope.len_lines() {
        return None;
    }
    let line_start = rope.line_to_char(line);
    let chars: Vec<char> = rope
        .line(line)
        .chars()
        .take_while(|&c| c != '\n' && c != '\r')
        .collect();
    let limit = end_col.unwrap_or(chars.len()).min(chars.len());
    if start_col >= limit {
        return None;
    }

    // Find the first digit at or after `start_col` (within `limit`)
    let mut digit_pos = start_col;
    if chars[digit_pos] == '-' && digit_pos + 1 < limit && chars[digit_pos + 1].is_ascii_digit() {
        digit_pos += 1;
    } else if !chars[digit_pos].is_ascii_digit() {
        while digit_pos < limit && !chars[digit_pos].is_ascii_digit() {
            digit_pos += 1;
        }
        if digit_pos >= limit {
            return None;
        }
    }

    // Check for `0x` / `0X` hex literal
    let mut num_start = digit_pos;
    if num_start > 0 && chars[num_start - 1].is_ascii_digit() {
        while num_start > 0 && chars[num_start - 1].is_ascii_digit() {
            num_start -= 1;
        }
    }
    if num_start + 2 < chars.len()
        && chars[num_start] == '0'
        && matches!(chars[num_start + 1], 'x' | 'X')
        && chars[num_start + 2].is_ascii_hexdigit()
    {
        let prefix = chars[num_start + 1];
        let hex_start = num_start + 2;
        let mut hex_end = hex_start;
        while hex_end < chars.len() && chars[hex_end].is_ascii_hexdigit() {
            hex_end += 1;
        }
        let hex_str: String = chars[hex_start..hex_end].iter().collect();
        if let Ok(val) = i128::from_str_radix(&hex_str, 16) {
            let new_val = (val + delta).max(0) as u128;
            let width = hex_end - hex_start;
            let formatted = if prefix == 'X' {
                format!("0X{new_val:0width$X}")
            } else {
                format!("0x{new_val:0width$x}")
            };
            return Some((line_start + num_start, line_start + hex_end, formatted));
        }
    }

    // Decimal (possibly signed with leading `-`)
    let mut dec_end = digit_pos;
    while dec_end < chars.len() && chars[dec_end].is_ascii_digit() {
        dec_end += 1;
    }
    let has_minus = num_start > 0
        && chars[num_start - 1] == '-'
        && (num_start == 1 || !chars[num_start - 2].is_ascii_alphanumeric());
    let full_start = if has_minus { num_start - 1 } else { num_start };
    let digits_str: String = chars[num_start..dec_end].iter().collect();
    let full_str: String = chars[full_start..dec_end].iter().collect();
    let val: i128 = full_str.parse().ok()?;
    let new_val = val.saturating_add(delta);

    let zero_pad = digits_str.len() > 1 && digits_str.starts_with('0');
    let formatted = if zero_pad {
        let width = digits_str.len();
        if new_val < 0 {
            format!("-{:0width$}", new_val.unsigned_abs())
        } else {
            format!("{new_val:0width$}")
        }
    } else {
        new_val.to_string()
    };

    Some((line_start + full_start, line_start + dec_end, formatted))
}

struct SubstituteSpec {
    whole_buffer: bool,
    pattern: String,
    replacement: Option<String>,
    flags: String,
}

/// Parses `:s<delim>pat[<delim>rep[<delim>flags]]` or `:%s<delim>...` (including partial
/// input while typing so live highlighting activates as soon as the pattern starts).
fn parse_substitute_cmd(input: &str) -> Option<SubstituteSpec> {
    let (whole_buffer, rest) = if let Some(r) = input.strip_prefix("%s") {
        (true, r)
    } else if let Some(r) = input.strip_prefix('s') {
        (false, r)
    } else {
        return None;
    };
    let mut chars = rest.chars();
    let delim = chars.next()?;
    if delim.is_alphanumeric() || delim.is_whitespace() || delim == '\\' || delim == '"' {
        return None;
    }

    let mut segments: Vec<String> = Vec::with_capacity(3);
    let mut current = String::new();
    let mut escaped = false;
    for ch in chars {
        if escaped {
            if ch == delim {
                current.push(delim);
            } else {
                current.push('\\');
                current.push(ch);
            }
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == delim && segments.len() < 2 {
            segments.push(std::mem::take(&mut current));
        } else {
            current.push(ch);
        }
    }
    if escaped {
        current.push('\\');
    }
    segments.push(current);

    let pattern = segments.first().cloned().unwrap_or_default();
    let replacement = segments.get(1).cloned();
    let flags = segments.get(2).cloned().unwrap_or_default();
    Some(SubstituteSpec {
        whole_buffer,
        pattern,
        replacement,
        flags,
    })
}

fn normalize_filetype(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "rs" => "rust".into(),
        "py" | "pyi" => "python".into(),
        "js" | "mjs" | "cjs" | "jsx" => "javascript".into(),
        "ts" | "mts" | "cts" => "typescript".into(),
        "sh" | "zsh" => "bash".into(),
        "md" | "mdx" => "markdown".into(),
        "yml" => "yaml".into(),
        "cc" | "cxx" | "hpp" => "cpp".into(),
        "ex" | "exs" => "elixir".into(),
        "typ" => "typst".into(),
        "jsonc" => "json".into(),
        _ => lower,
    }
}

fn shell_quote_path(path: &Path) -> String {
    let s = path.to_string_lossy();
    #[cfg(windows)]
    {
        format!("\"{}\"", s.replace('"', "\\\""))
    }
    #[cfg(not(windows))]
    {
        format!("'{}'", s.replace('\'', "'\\''"))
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
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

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

        // Undo the entire grouped "rust" insert back to "foo bar foo baz foo" and create a divergent branch
        send_keys(
            &mut ed,
            &[
                key('u'),
                key('a'),
                key('X'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().text().contains("fXoo"));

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
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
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
    async fn e2e_oil_cross_dir_delete_and_paste_moves_file_without_id_collision() {
        let dir = tempdir().unwrap();
        let dir_a = dir.path().join("dir_a");
        let dir_b = dir.path().join("dir_b");
        let above_dir = dir_b.join("above_dir");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&above_dir).unwrap();
        std::fs::write(dir_a.join("alpha.txt"), "from alpha").unwrap();
        std::fs::write(above_dir.join("inside.txt"), "inside above dir").unwrap();
        std::fs::write(dir_b.join("other.txt"), "other").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        // Open dir_a: line 0 is `../`, line 1 is `/001 alpha.txt`
        let buf_a = ed.open_oil(&dir_a, true).unwrap();
        assert!(ed.active().text().contains("/001 alpha.txt"));

        // Cut `alpha.txt` via `j` then `dd`
        send_keys(&mut ed, &[key('j'), key('d'), key('d')]).await;
        assert!(ed.buffers[&buf_a].dirty);
        assert!(!ed.buffers[&buf_a].text().contains("alpha.txt"));

        // Open dir_b: `above_dir/` MUST NOT collide with `/001`!
        let buf_b = ed.open_oil(&dir_b, true).unwrap();
        assert_ne!(buf_a, buf_b);
        assert!(
            !ed.active().text().contains("/001 above_dir/"),
            "dir_b entries must have globally unique IDs, got:\n{}",
            ed.active().text()
        );

        // Paste `/001 alpha.txt` into dir_b via `p`
        send_keys(&mut ed, &[key('p')]).await;
        assert!(ed.buffers[&buf_b].dirty);
        assert!(ed.active().text().contains("/001 alpha.txt"));

        // Save with `:w` and confirm with `y`
        ed.execute_ex_command("w").await;
        assert!(ed.pending_oil_ops.is_some());
        ed.handle_key(key('y')).await;

        // `alpha.txt` must have been MOVED from dir_a to dir_b (NOT a copy of `above_dir/`!)
        assert!(
            !dir_a.join("alpha.txt").exists(),
            "source file must be moved"
        );
        assert!(
            dir_b.join("alpha.txt").is_file(),
            "destination must be a file, not a dir"
        );
        assert_eq!(
            std::fs::read_to_string(dir_b.join("alpha.txt")).unwrap(),
            "from alpha"
        );
        assert_eq!(
            std::fs::read_to_string(above_dir.join("inside.txt")).unwrap(),
            "inside above dir"
        );
        // Both oil buffers must be marked clean after save
        assert!(
            !ed.buffers[&buf_a].dirty,
            "source oil buffer must be clean after save"
        );
        assert!(
            !ed.buffers[&buf_b].dirty,
            "dest oil buffer must be clean after save"
        );
    }

    #[tokio::test]
    async fn e2e_oil_cross_dir_yank_and_paste_copies_file() {
        let dir = tempdir().unwrap();
        let dir_a = dir.path().join("dir_a");
        let dir_b = dir.path().join("dir_b");
        std::fs::create_dir_all(&dir_a).unwrap();
        std::fs::create_dir_all(&dir_b).unwrap();
        std::fs::write(dir_a.join("beta.txt"), "from beta").unwrap();
        std::fs::create_dir(dir_b.join("existing_dir")).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        // Open dir_a, yank `beta.txt` with `j` then `yy` (source buffer stays unmodified!)
        let buf_a = ed.open_oil(&dir_a, true).unwrap();
        send_keys(&mut ed, &[key('j'), key('y'), key('y')]).await;
        assert!(!ed.buffers[&buf_a].dirty);

        // Open dir_b, paste with `p`
        let buf_b = ed.open_oil(&dir_b, true).unwrap();
        send_keys(&mut ed, &[key('p')]).await;
        assert!(ed.buffers[&buf_b].dirty);

        // Save with `:w` and confirm with `y`
        ed.execute_ex_command("w").await;
        assert!(ed.pending_oil_ops.is_some());
        ed.handle_key(key('y')).await;

        // `beta.txt` must exist in BOTH dir_a and dir_b with identical content
        assert_eq!(
            std::fs::read_to_string(dir_a.join("beta.txt")).unwrap(),
            "from beta"
        );
        assert!(dir_b.join("beta.txt").is_file());
        assert_eq!(
            std::fs::read_to_string(dir_b.join("beta.txt")).unwrap(),
            "from beta"
        );
        assert!(!ed.buffers[&buf_b].dirty);
    }

    #[tokio::test]
    async fn e2e_oil_rename_updates_open_file_buffer_path() {
        let dir = tempdir().unwrap();
        let old_path = dir.path().join("old.rs");
        std::fs::write(&old_path, "fn main() {}").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        let file_buf = ed.open_path(&old_path).await.unwrap();
        ed.open_oil(dir.path(), true).unwrap();
        let edited = ed.active().text().replace("old.rs", "renamed.rs");
        let tx =
            Transaction::from_changes(vec![Change::new(0, ed.active().rope.len_chars(), edited)]);
        ed.apply_tx(tx, "rename", Assoc::Before);
        ed.execute_ex_command("w").await;
        ed.handle_key(key('y')).await;

        let expected = dir.path().join("renamed.rs").canonicalize().unwrap();
        assert_eq!(ed.buffers[&file_buf].kind, BufferKind::File(expected));
    }

    #[tokio::test]
    async fn e2e_oil_unsaved_new_entry_shows_signcolumn_icon_and_clears_after_save() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("existing.rs"), "").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.show_signcolumn = true;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(dir.path(), true).unwrap();

        // Add a new unsaved entry `pending.rs` on line 2 via `j`, `o`, typing, `<Esc>`
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                key('p'),
                key('e'),
                key('n'),
                key('d'),
                key('i'),
                key('n'),
                key('g'),
                key('.'),
                key('r'),
                key('s'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                key('k'), // move cursor off line 2 so block cursor doesn't mask style
            ],
        )
        .await;

        let mut surface = Surface::new(60, 10);
        ed.render(&mut surface);
        let sign_before = surface.cell_at(0, 2).unwrap();
        assert_eq!(
            sign_before.ch, '+',
            "unsaved new entry must show '+' signcolumn icon"
        );
        assert_eq!(sign_before.style.fg, ed.theme.git_add.fg);
        let p_x = (1..20)
            .find(|&x| surface.cell_at(x, 2).is_some_and(|c| c.ch == 'p'))
            .expect("expected 'p' of pending.rs rendered on row 2");
        let text_before = surface.cell_at(p_x, 2).unwrap();
        assert_eq!(text_before.style.fg, ed.theme.git_add.fg);
        assert!(text_before.style.italic);

        // Save with `:w` and confirm with `y`
        ed.execute_ex_command("w").await;
        ed.handle_key(key('y')).await;
        assert!(dir.path().join("pending.rs").is_file());

        // After save, `pending.rs` gets an ID and clears the unsaved signcolumn icon & italic highlight
        let mut surface_after = Surface::new(60, 10);
        ed.render(&mut surface_after);
        for row in 0..4 {
            assert_ne!(
                surface_after.cell_at(0, row).unwrap().ch,
                '+',
                "row {row} must not show '+' after save"
            );
        }
    }

    #[tokio::test]
    async fn e2e_oil_copy_move_and_rename_targets_highlight_as_new_entries() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(dir.path().join("existing.rs"), "fn main() {}\n").unwrap();
        std::fs::write(sub.join("moved.rs"), "fn moved() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.show_signcolumn = true;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(dir.path(), true).unwrap();

        // 1. Copy (`yy` + `p`) `existing.rs` on row 2 -> duplicated line on row 3 must immediately highlight as new
        // Layout: row 0 = "../", row 1 = "/001 sub/", row 2 = "/002 existing.rs"
        send_keys(
            &mut ed,
            &[key('j'), key('j'), key('y'), key('y'), key('p'), key('k')],
        )
        .await;
        let mut surface = Surface::new(60, 10);
        ed.render(&mut surface);
        assert_ne!(
            surface.cell_at(0, 2).unwrap().ch,
            '+',
            "original existing.rs must not show '+'"
        );
        assert_eq!(
            surface.cell_at(0, 3).unwrap().ch,
            '+',
            "duplicated copy target must immediately show '+' in signcolumn"
        );
        let e_x = (1..20)
            .find(|&x| surface.cell_at(x, 3).is_some_and(|c| c.ch == 'e'))
            .expect("expected 'e' of copied existing.rs on row 3");
        let copied_cell = surface.cell_at(e_x, 3).unwrap();
        assert_eq!(copied_cell.style.fg, ed.theme.git_add.fg);
        assert!(copied_cell.style.bold);
        assert!(copied_cell.style.italic);

        // 2. Rename the duplicated line to `copied.rs` -> still highlighted as new
        let buf_text = ed.active().text().replacen("existing.rs", "existing.rs", 1);
        let mut lines: Vec<String> = buf_text.lines().map(String::from).collect();
        lines[3] = lines[3].replace("existing.rs", "copied.rs");
        ed.active_mut().set_virtual_content(&lines.join("\n"));
        ed.active_mut().dirty = true;
        let mut surface2 = Surface::new(60, 10);
        ed.render(&mut surface2);
        assert_eq!(surface2.cell_at(0, 3).unwrap().ch, '+');

        // 3. Cross-dir paste (cut `moved.rs` from `sub/` and paste into root) -> highlighted as new
        ed.open_oil(&sub, true).unwrap();
        // sub layout: row 0 = "../", row 1 = "/NNN moved.rs"
        send_keys(&mut ed, &[key('j'), key('d'), key('d')]).await;
        ed.open_oil(dir.path(), true).unwrap();
        send_keys(&mut ed, &[key('G'), key('p'), key('k')]).await;
        let mut surface3 = Surface::new(60, 10);
        ed.render(&mut surface3);
        let moved_row = (0..6)
            .find(|&r| {
                let row_str: String = (0..30)
                    .filter_map(|x| surface3.cell_at(x, r).map(|c| c.ch))
                    .collect();
                row_str.contains("moved.rs")
            })
            .expect("expected moved.rs rendered in root oil buffer");
        assert_eq!(
            surface3.cell_at(0, moved_row).unwrap().ch,
            '+',
            "cross-dir moved.rs must show '+' in signcolumn"
        );

        // 4. Save with `:w` + `y` -> files are created/moved and all `+` highlights clear
        ed.execute_ex_command("w").await;
        ed.handle_key(key('y')).await;
        assert!(dir.path().join("copied.rs").is_file());
        assert!(dir.path().join("moved.rs").is_file());
        assert!(!sub.join("moved.rs").exists());

        let mut surface_after = Surface::new(60, 10);
        ed.render(&mut surface_after);
        for row in 0..6 {
            assert_ne!(
                surface_after.cell_at(0, row).unwrap().ch,
                '+',
                "row {row} must not show '+' after save"
            );
        }
    }

    #[tokio::test]
    async fn e2e_oil_cursor_behavior_matches_normal_buffers() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("alpha_file.rs"), "").unwrap();
        std::fs::write(dir.path().join("beta_file.rs"), "").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.spider.enabled = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(dir.path(), true).unwrap();

        // Append an unsaved entry without `/NNN ` prefix:
        // Line 0: `../` (prefix 0)
        // Line 1: `/001 alpha_file.rs` (prefix 5)
        // Line 2: `/002 beta_file.rs` (prefix 5)
        // Line 3: `new_entry_long.rs` (prefix 0)
        let len = ed.active().rope.len_chars();
        ed.apply_tx(
            Transaction::from_changes(vec![Change::insert(len, "\nnew_entry_long.rs")]),
            "append new",
            Assoc::Before,
        );
        // Place cursor at line 1, visible col 0 (`'a'`, raw col 5)
        let pos_l1 = ed.active().rope.line_to_char(1) + 5;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(pos_l1));

        // 1. Move right 4 chars to visible col 4 (`'a'` in `alpha`, raw col 9)
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 9)
        );

        // 2. Press `k` to short line `../` (clamps to col 2 `'/'`), then `j` back to line 1:
        //    `sticky_col` must be preserved so we return to visible col 4 (raw col 9)!
        send_keys(&mut ed, &[key('k')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 2)
        );
        send_keys(&mut ed, &[key('j')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 9),
            "sticky_col must be preserved across short line `../`"
        );

        // 3. Press `j` -> line 2 (`/002 beta_file.rs` vis col 4 = raw col 9),
        //    then `j` -> line 3 (`new_entry_long.rs`, prefix 0): must land at visible col 4 (raw col 4, NOT 9)!
        send_keys(&mut ed, &[key('j'), key('j')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (3, 4),
            "vertical motion across different prefix lengths must preserve visible column"
        );

        // 4. Press `k` back to line 2 -> visible col 4 (raw col 9), then `0` -> visible col 0 (raw col 5)
        send_keys(&mut ed, &[key('k'), key('0')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (2, 5)
        );

        // 5. `b` at start of visible filename on line 2 must cross to previous line's last word (`rs` on line 1),
        //    NOT get trapped in `/002 `!
        send_keys(&mut ed, &[key('b')]).await;
        let (b_line, b_col) = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head);
        assert_eq!(
            b_line, 1,
            "`b` at start of visible filename must move to previous line"
        );
        assert!(b_col >= 5);

        // 6. `F1` must ignore the concealed `1` in `/001 ` and leave cursor untouched
        let before_f = ed.active().cursors.primary().head;
        send_keys(&mut ed, &[key('F'), key('1')]).await;
        assert_eq!(
            ed.active().cursors.primary().head,
            before_f,
            "`F1` must not match inside concealed `/001 ` prefix"
        );

        // 7. `d0` and `X` must NEVER delete into the concealed `/001 ` prefix
        //    Move to `'p'` (raw col 7 in `/001 alpha_file.rs`), press `d0` -> deletes `al`, keeps `/001 `
        let p_pos = ed.active().rope.line_to_char(1) + 7;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(p_pos));
        send_keys(&mut ed, &[key('d'), key('0')]).await;
        assert!(
            ed.active()
                .rope
                .line(1)
                .to_string()
                .starts_with("/001 pha_file.rs"),
            "`d0` must stop at visible filename start, got: {}",
            ed.active().rope.line(1)
        );
        // Pressing `X` at start of visible filename must be a no-op (not eat `/001 `)
        send_keys(&mut ed, &[key('X')]).await;
        assert!(
            ed.active()
                .rope
                .line(1)
                .to_string()
                .starts_with("/001 pha_file.rs"),
            "`X` at start of visible filename must not eat `/001 ` prefix"
        );
    }

    #[tokio::test]
    async fn e2e_oil_concealed_id_clamps_cursor_and_protects_prefix() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("alpha.rs"), "fn main() {}").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(dir.path()).await.unwrap();

        // Line 0 is `../`, line 1 is `/001 alpha.rs`.
        // Moving down (`j`) clamps cursor onto 'a' (col 5), past the concealed `/001 ` prefix.
        send_keys(&mut ed, &[key('j')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 5)
        );

        // Pressing `0` keeps cursor clamped at col 5 (start of visible filename)
        send_keys(&mut ed, &[key('0')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 5)
        );

        // Entering insert mode and pressing Backspace does NOT eat the concealed `/001 ` prefix;
        // typing `my_` prefixes the filename cleanly -> `/001 my_alpha.rs`
        send_keys(
            &mut ed,
            &[
                key('i'),
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                key('m'),
                key('y'),
                key('_'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().text().contains("/001 my_alpha.rs"));
    }

    #[tokio::test]
    async fn e2e_oil_insert_backspace_deletes_empty_lines() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("alpha.rs"), "fn main() {}").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(dir.path()).await.unwrap();

        let initial_text = ed.active().text();
        let initial_lines = ed.active().rope.len_lines();

        // Move to `/001 alpha.rs`, open two empty lines below in insert mode, then backspace them away.
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Insert);
        assert_eq!(ed.active().rope.len_lines(), initial_lines + 2);

        // Two backspaces remove both empty lines and return cursor to end of `/001 alpha.rs`.
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), initial_text);
    }

    #[tokio::test]
    async fn e2e_oil_tilde_sets_workspace_root() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("subdir");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("inside.rs"), "fn hi() {}").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&sub).await.unwrap();

        // Press `~` (with SHIFT modifier as terminals emit) in oil buffer to set cwd/root
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('~'), KeyModifiers::SHIFT)],
        )
        .await;
        assert_eq!(ed.workspace_root, std::fs::canonicalize(&sub).unwrap());
        assert!(!ed.active().dirty);
        assert!(ed.status_message.starts_with("root: "));
    }

    #[tokio::test]
    async fn e2e_tilde_noop_does_not_mark_buffer_dirty() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("nums.txt");
        std::fs::write(&file, "../123 aB\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert!(!ed.active().dirty);

        // Press `~` on `.`, `.`, `/`, `1`, `2`, `3`, ` ` -> nothing changes, buffer stays clean
        for _ in 0..7 {
            send_keys(&mut ed, &[key('~')]).await;
            assert!(!ed.active().dirty, "no-op ~ should not mark buffer dirty");
        }
        assert_eq!(ed.active().text(), "../123 aB\n");

        // Now cursor is on `a`; pressing `~` toggles it to `A` and marks dirty
        send_keys(&mut ed, &[key('~')]).await;
        assert!(ed.active().dirty);
        assert_eq!(ed.active().text(), "../123 AB\n");
    }

    #[tokio::test]
    async fn e2e_spider_enabled_by_default_moves_by_subwords() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("camel.rs");
        std::fs::write(&file, "camelCase_snake_word\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        assert!(cfg.spider.enabled);
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // `w` moves from `camel` -> `Case` (col 5) -> `_` (col 9) -> `snake` (col 10)
        send_keys(&mut ed, &[key('w')]).await;
        assert_eq!(ed.active().cursors.primary().head, 5);
        send_keys(&mut ed, &[key('b')]).await;
        assert_eq!(ed.active().cursors.primary().head, 0);
        // `dw` deletes only `camel`, leaving `Case_snake_word`
        send_keys(&mut ed, &[key('d'), key('w')]).await;
        assert_eq!(ed.active().text(), "Case_snake_word\n");
    }

    #[tokio::test]
    async fn e2e_finder_preview_has_syntax_highlighting_and_fast_large_file_preview() {
        let dir = tempdir().unwrap();
        let big_file = dir.path().join("big.rs");
        let mut content = String::with_capacity(50_000 * 50);
        for i in 0..50_000 {
            content.push_str(&format!(
                "pub fn func_{i}(x: usize) -> usize {{ x + {i} }}\n"
            ));
        }
        std::fs::write(&big_file, &content).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&big_file).await.unwrap();

        // Measure opening buffers picker filtered to `big.rs`
        let t0 = std::time::Instant::now();
        ed.open_finder_with_query(PickerKind::Buffers, "big.rs");
        let first_ms = t0.elapsed().as_secs_f64() * 1000.0;

        // Second refresh with same selected item hits preview cache
        let t1 = std::time::Instant::now();
        ed.update_finder_results();
        let cached_ms = t1.elapsed().as_secs_f64() * 1000.0;

        match &ed.overlay {
            Some(Overlay::Finder {
                preview_lines,
                preview_highlights,
                preview_start_line,
                ..
            }) => {
                assert_eq!(preview_lines.len(), 50);
                assert_eq!(*preview_start_line, Some(0));
                if ed.syntax_registry.is_parser_installed("rust") {
                    assert!(
                        !preview_highlights.is_empty(),
                        "expected Tree-sitter syntax highlights in finder preview"
                    );
                    assert!(
                        preview_highlights
                            .iter()
                            .any(|h| h.capture.starts_with("keyword")),
                        "expected Rust keyword highlight in preview"
                    );
                }
            }
            other => panic!("expected Finder overlay, got {other:?}"),
        }
        // Even in debug builds on a 50k-line file, bounded streaming preview + 50-line parse is fast.
        // Allow extra headroom on Windows debug builds where parallel test runs contend with DLL loading/AV.
        let max_first_ms = if cfg!(all(windows, debug_assertions)) {
            1000.0
        } else {
            250.0
        };
        assert!(
            first_ms < max_first_ms,
            "preview load+highlight took {first_ms:.2}ms"
        );
        assert!(
            cached_ms < 20.0,
            "cached preview refresh took {cached_ms:.2}ms"
        );
    }

    #[tokio::test]
    async fn e2e_finder_ctrl_backspace_deletes_word() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_finder_with_query(PickerKind::Buffers, "foo/bar baz_qux");

        // Ctrl+Backspace deletes `baz_qux`
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL)],
        )
        .await;
        let prompt = |ed: &Editor| match &ed.overlay {
            Some(Overlay::Finder { prompt, .. }) => prompt.clone(),
            _ => panic!("expected Finder overlay"),
        };
        assert_eq!(prompt(&ed), "foo/bar ");

        // Ctrl+H (legacy terminal Ctrl+Backspace) deletes `bar `
        send_keys(&mut ed, &[ctrl('h')]).await;
        assert_eq!(prompt(&ed), "foo/");

        // Ctrl+W deletes `/`
        send_keys(&mut ed, &[ctrl('w')]).await;
        assert_eq!(prompt(&ed), "foo");

        // Ctrl+U clears the prompt
        send_keys(&mut ed, &[ctrl('u')]).await;
        assert_eq!(prompt(&ed), "");
    }

    #[tokio::test]
    async fn e2e_insert_mode_uses_configurable_line_cursor_shape() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::from_toml_str(
            r#"
            [cursor]
            normal = "block"
            insert = "line"
            replace = "underline"
            "#,
        )
        .unwrap();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);

        send_keys(&mut ed, &[key('i')]).await;
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Bar);
        assert!(!ed.desired_cursor_shape().is_block());

        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);

        send_keys(&mut ed, &[key('R')]).await;
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Underline);
    }

    #[tokio::test]
    async fn e2e_vij_selects_inside_any_quotes() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("quotes.txt");
        std::fs::write(&file, "let a = \"hello 'world'\" + `tick`;\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // From start of line, `vij` selects inside the nearest quote (`hello 'world'`)
        send_keys(&mut ed, &[key('v'), key('i'), key('j')]).await;
        assert_eq!(ed.mode, Mode::Visual);
        assert_eq!(ed.visual_primary_selection_text(), "hello 'world'");

        // Exit visual, move inside `'world'` (col 17), `dij` deletes `world` (innermost quote!)
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(17));
        send_keys(&mut ed, &[key('d'), key('i'), key('j')]).await;
        assert_eq!(ed.active().text(), "let a = \"hello ''\" + `tick`;\n");

        // Move inside `` `tick` `` and `vij` selects `tick`
        let tick_pos = ed.active().text().find("tick").unwrap();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(tick_pos));
        send_keys(&mut ed, &[key('v'), key('i'), key('j')]).await;
        assert_eq!(ed.visual_primary_selection_text(), "tick");
    }

    #[tokio::test]
    async fn e2e_set_wrap_and_nowrap_ex_commands() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        assert!(ed.config.wrap);
        ed.execute_ex_command("set nowrap").await;
        assert!(!ed.config.wrap);
        ed.execute_ex_command("set wrap").await;
        assert!(ed.config.wrap);
        ed.execute_ex_command("set wrap!").await;
        assert!(!ed.config.wrap);
    }

    #[tokio::test]
    async fn e2e_long_line_scrolls_horizontally_to_keep_cursor_on_screen() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("long.txt");
        let long_line = "x".repeat(200) + "\n";
        std::fs::write(&file, &long_line).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.wrap = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Jump to end of 200-char line (`$`)
        send_keys(&mut ed, &[key('$')]).await;
        let mut surface = Surface::new(40, 12);
        let pos = ed.render(&mut surface);
        assert!(
            ed.active().scroll_col > 150,
            "expected horizontal scroll, got {}",
            ed.active().scroll_col
        );
        let (cx, cy) = pos.expect("cursor must remain on-screen");
        assert!(cx < 40, "cursor x={cx} went off-screen");
        assert_eq!(cy, 0);

        // Jump back to start of line (`0`) -> scrolls back to 0
        send_keys(&mut ed, &[key('0')]).await;
        let pos2 = ed.render(&mut surface);
        assert_eq!(ed.active().scroll_col, 0);
        assert!(pos2.is_some());
    }

    #[tokio::test]
    async fn e2e_insert_mode_arrow_navigation() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("arrows.txt");
        std::fs::write(&file, "abcd\nefgh\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        send_keys(
            &mut ed,
            &[
                key('i'),
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Right, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
                key('X'),
                KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
                key('Y'),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Insert);
        assert_eq!(ed.active().text(), "abYcd\neXfgh\n");
    }

    #[tokio::test]
    async fn e2e_buffer_navigation_and_in_buffer_jumplist() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("one.txt");
        let f2 = dir.path().join("two.txt");
        let f3 = dir.path().join("three.txt");
        std::fs::write(&f1, "line0\nline1\nline2\nline3\nline4\n").unwrap();
        std::fs::write(&f2, "two\n").unwrap();
        std::fs::write(&f3, "three\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let b1 = ed.open_path(&f1).await.unwrap();
        let b2 = ed.open_path(&f2).await.unwrap();
        let b3 = ed.open_path(&f3).await.unwrap();
        assert_eq!(ed.active_buffer, b3);

        // Alt+o navigates back through buffers: b3 -> b2 -> b1
        let alt = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT);
        send_keys(&mut ed, &[alt('o')]).await;
        assert_eq!(ed.active_buffer, b2);
        send_keys(&mut ed, &[alt('o')]).await;
        assert_eq!(ed.active_buffer, b1);

        // Alt+i navigates forward through buffers: b1 -> b2 -> b3
        send_keys(&mut ed, &[alt('i')]).await;
        assert_eq!(ed.active_buffer, b2);
        send_keys(&mut ed, &[alt('i')]).await;
        assert_eq!(ed.active_buffer, b3);

        // Go back to b1 and test in-buffer point jumplist with Ctrl+o / Ctrl+i
        send_keys(&mut ed, &[alt('o'), alt('o')]).await;
        assert_eq!(ed.active_buffer, b1);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            0
        );

        // Jump to last line (`G`), then to line 2 (`3gg`)
        send_keys(&mut ed, &[key('G')]).await;
        let last_line = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0;
        assert!(last_line >= 4);

        send_keys(&mut ed, &[key('3'), key('g'), key('g')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            2
        );

        // Ctrl+o jumps back to last_line, then back to line 0 (staying in b1!)
        send_keys(&mut ed, &[ctrl('o')]).await;
        assert_eq!(ed.active_buffer, b1);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            last_line
        );

        send_keys(&mut ed, &[ctrl('o')]).await;
        assert_eq!(ed.active_buffer, b1);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            0
        );

        // Ctrl+i jumps forward to last_line, then to line 2
        send_keys(&mut ed, &[ctrl('i')]).await;
        assert_eq!(ed.active_buffer, b1);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            last_line
        );

        send_keys(&mut ed, &[ctrl('i')]).await;
        assert_eq!(ed.active_buffer, b1);
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            2
        );
    }

    #[tokio::test]
    async fn e2e_reload_buffer_modified_externally() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("ext.txt");
        std::fs::write(&file, "original\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert_eq!(ed.active().text(), "original\n");

        // Modify file externally on disk; `:e` reloads it cleanly
        std::fs::write(&file, "updated_v1\n").unwrap();
        ed.execute_ex_command("e").await;
        assert_eq!(ed.active().text(), "updated_v1\n");
        assert!(!ed.active().dirty);

        // Make a local unsaved edit, then modify file externally:
        // `:e` refuses to overwrite unsaved edits, `:e!` forces reload!
        send_keys(
            &mut ed,
            &[
                key('i'),
                key('X'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().dirty);
        std::fs::write(&file, "updated_v2\n").unwrap();

        ed.execute_ex_command("e").await;
        assert!(ed.active().text().starts_with('X'));
        assert!(ed.status_message.contains("add !"));

        ed.execute_ex_command("e!").await;
        assert_eq!(ed.active().text(), "updated_v2\n");
        assert!(!ed.active().dirty);
    }

    #[tokio::test]
    async fn e2e_multicursor_neovim_keybindings_ga_restore_align_and_visual_insert() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("mc.txt");
        std::fs::write(&file, "a = 1\nbb = 2\nccc = 3\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Visual-line select all 3 lines (`V2j`) and press `ga` -> 3 cursors on lines 0, 1, 2
        send_keys(&mut ed, &[key('V'), key('j'), key('j'), key('g'), key('a')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().cursors.len(), 3);

        // 2. Insert `let ` simultaneously at all 3 cursors
        send_keys(
            &mut ed,
            &[
                key('i'),
                key('l'),
                key('e'),
                key('t'),
                key(' '),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "let a = 1\nlet bb = 2\nlet ccc = 3\n");

        // 3. `<Esc>` clears cursors; `gV` restores all 3 cursors!
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.active().cursors.len(), 1);
        send_keys(&mut ed, &[key('g'), key('V')]).await;
        assert_eq!(ed.active().cursors.len(), 3);

        // 4. Move all 3 cursors onto `=` (`f=`) and align with `<leader>a`
        send_keys(&mut ed, &[key('f'), key('='), key(' '), key('a')]).await;
        assert_eq!(
            ed.active().text(),
            "let a   = 1\nlet bb  = 2\nlet ccc = 3\n"
        );
    }

    #[tokio::test]
    async fn e2e_fff_live_grep_cycles_regex_mode_with_shift_tab() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_finder(PickerKind::LiveGrep);

        let hint = |ed: &Editor| match &ed.overlay {
            Some(Overlay::Finder { prompt_hint, .. }) => prompt_hint.clone().unwrap_or_default(),
            _ => panic!("expected Finder overlay"),
        };
        assert_eq!(hint(&ed), "<S-Tab> plain");

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)],
        )
        .await;
        assert_eq!(hint(&ed), "<S-Tab> regex");

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)],
        )
        .await;
        assert_eq!(hint(&ed), "<S-Tab> fuzzy");

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::BackTab, KeyModifiers::SHIFT)],
        )
        .await;
        assert_eq!(hint(&ed), "<S-Tab> plain");
    }

    #[tokio::test]
    async fn e2e_treesitter_textobject_delete_function() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("sample.rs");
        std::fs::write(&file, "fn one() {\n    let x = 1;\n}\nfn two() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        if !ed.syntax_registry.is_parser_installed("rust") {
            return;
        }
        assert!(!ed.active().highlights.is_empty());

        if ed
            .syntax_registry
            .get("rust")
            .and_then(|g| g.textobjects_query().map(|_| ()))
            .is_some()
        {
            // Move inside `fn one()` and delete `daf` (delete around function via Tree-sitter!)
            send_keys(&mut ed, &[key('j'), key('d'), key('a'), key('f')]).await;
            assert_eq!(ed.active().text().trim(), "fn two() {}");
        }
    }

    fn alt(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::ALT)
    }

    #[tokio::test]
    async fn e2e_neovim_keybindings_and_themes() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("child");
        std::fs::create_dir(&sub).unwrap();
        let file = sub.join("demo.txt");
        std::fs::write(&file, "    hello (world) foo\nfoo bar foo").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        // Default theme is gruvbox with pure black background (#000000)
        assert_eq!(ed.theme.name, "gruvbox");
        assert_eq!(
            ed.theme.normal.bg,
            crossterm::style::Color::Rgb { r: 0, g: 0, b: 0 }
        );

        // Live theme switching via :theme
        ed.execute_ex_command("theme gruvbox-transparent").await;
        assert_eq!(ed.theme.normal.bg, crossterm::style::Color::Reset);
        ed.execute_ex_command("theme gruvbox").await;
        assert_eq!(
            ed.theme.normal.bg,
            crossterm::style::Color::Rgb { r: 0, g: 0, b: 0 }
        );

        ed.open_path(&file).await.unwrap();

        // `H` jumps to first non-blank ('h' at col 4), `L` jumps to EOL
        send_keys(&mut ed, &[key('H')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 4)
        );
        send_keys(&mut ed, &[key('L')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 20)
        );

        // `gm` jumps to matching bracket
        send_keys(&mut ed, &[key('0'), key('f'), key('('), key('g'), key('m')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 16)
        );

        // `<C-d>` is explicitly unmapped in Neovim config (cursor stays on line 0)
        send_keys(&mut ed, &[ctrl('d')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            0
        );

        // `<A-d>` scrolls down half-page (moves to line 1)
        send_keys(&mut ed, &[alt('d')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            1
        );

        // `gA` adds cursors on ALL occurrences of "foo" (3 total)
        send_keys(&mut ed, &[key('0'), key('g'), key('A')]).await;
        assert_eq!(ed.active().cursors.len(), 3);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.active().cursors.len(), 1);

        // Visual `p` pastes without overwriting unnamed register
        send_keys(&mut ed, &[key('G'), key('0'), key('y'), key('i'), key('w')]).await; // yank "foo" on last line
        send_keys(&mut ed, &[key('w'), key('v'), key('i'), key('w'), key('p')]).await; // replace "bar" with "foo"
        assert!(ed.active().text().contains("foo foo foo"));
        // Unnamed register still holds "foo" (not "bar")!
        assert_eq!(ed.registers.get(None).unwrap().text, "foo");

        // `<leader>o` opens Oil in `child/` with cursor on `sample.rs`; pressing `k` + `l` on `../` navigates to parent
        // and places the cursor on `child/` (the directory we came from, not `../`)!
        send_keys(&mut ed, &[key(' '), key('o')]).await;
        assert!(matches!(ed.active().kind, BufferKind::Oil(_)));
        assert!(ed.active().text().starts_with("../\n"));
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            1
        );
        send_keys(&mut ed, &[key('k'), key('l')]).await;
        if let BufferKind::Oil(p) = &ed.active().kind {
            assert_eq!(*p, dir.path().canonicalize().unwrap());
            let cur_line = ed
                .active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0;
            let line_text = ed.active().rope.line(cur_line).to_string();
            assert!(
                line_text.contains("child/"),
                "expected cursor on 'child/' after going back, got line {cur_line}: {line_text:?}"
            );
        } else {
            panic!("expected Oil buffer after navigating to ../");
        }

        // Entering `child/` again and pressing `h` to go back also lands on `child/`
        send_keys(&mut ed, &[key('l')]).await;
        assert!(matches!(ed.active().kind, BufferKind::Oil(ref p) if p.ends_with("child")));
        send_keys(&mut ed, &[key('h')]).await;
        let cur_line = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0;
        assert!(
            ed.active()
                .rope
                .line(cur_line)
                .to_string()
                .contains("child/")
        );

        // Zen mode starts enabled by default: `<leader>z` toggles it off (showing line numbers) and back on!
        assert!(ed.zen_mode);
        assert!(!ed.config.show_line_numbers);
        assert!(ed.config.show_signcolumn);
        send_keys(&mut ed, &[key(' '), key('z')]).await;
        assert!(!ed.zen_mode);
        assert!(ed.config.show_line_numbers);
        assert!(ed.config.show_signcolumn);
        send_keys(&mut ed, &[key(' '), key('z')]).await;
        assert!(ed.zen_mode);
        assert!(!ed.config.show_line_numbers);
        assert!(ed.config.show_signcolumn);
    }

    #[tokio::test]
    async fn e2e_toml_configurable_theme_and_keybindings() {
        let dir = tempdir().unwrap();
        let toml_cfg = r#"
            theme = "gruvbox-transparent"

            [editor]
            scrolloff = 12
            enable_lsp = false

            [finder]
            width = 0.85
            height = 0.75
            prompt = ">> "
            prompt_position = "top"
            preview_position = "left"
            preview_size = 0.5
            border = "double"

            [keys.normal]
            "<leader>td" = ":theme default"
            "Q" = ["move_down", "goto_line_end"]
            "L" = "no_op"

            [keys.insert]
            "jk" = "normal_mode"
        "#;
        let cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
        assert_eq!(cfg.scrolloff, 12);
        assert_eq!(cfg.theme, "gruvbox-transparent");
        let layout = cfg.finder.to_layout();
        assert!((layout.width - 0.85).abs() < 1e-5);
        assert_eq!(layout.prompt_prefix, ">> ");
        assert_eq!(layout.prompt_position, vee_ui::PromptPosition::Top);
        assert_eq!(layout.preview_position, vee_ui::PreviewPosition::Left);
        assert_eq!(layout.border, vee_ui::BorderStyle::Double);

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        assert_eq!(ed.theme.normal.bg, crossterm::style::Color::Reset);

        let id = ed.create_buffer(BufferKind::Scratch("cfg".into()), "first line\nsecond line");
        ed.switch_buffer(id);

        // User overrode `L` -> `no_op` (cursor stays at col 0)
        send_keys(&mut ed, &[key('L')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 0)
        );

        // User bound `Q` -> macro ["move_down", "goto_line_end"]
        send_keys(&mut ed, &[key('Q')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 10)
        );

        // User bound `<leader>td` -> `:theme default`
        send_keys(&mut ed, &[key(' '), key('t'), key('d')]).await;
        assert_eq!(ed.theme.name, "default");

        // Built-in `<leader>z` still works via fallback even though `<leader>td` is in custom trie!
        assert!(ed.zen_mode);
        send_keys(&mut ed, &[key(' '), key('z')]).await;
        assert!(!ed.zen_mode);
        assert!(ed.config.show_line_numbers);

        // Insert mode `jk` -> `normal_mode`, while `ja` inserts "ja" cleanly!
        send_keys(&mut ed, &[key('i'), key('j'), key('a'), key('j'), key('k')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert!(ed.active().text().contains("ja"));
    }

    #[tokio::test]
    async fn e2e_spider_hop_and_zen_signcolumn() {
        let dir = tempdir().unwrap();
        let runtime_cfg_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/config.toml");
        let mut cfg = EditorConfig::from_file(&runtime_cfg_path).unwrap();
        cfg.enable_lsp = false;
        assert!(cfg.spider.enabled);
        assert!(cfg.spider.subword_movement);
        assert!(!cfg.spider.skip_insignificant_punctuation);
        assert!(cfg.hop.enabled);
        assert_eq!(cfg.hop.keys, "qazwsxedcrfvtgbyhnujmikolp");
        assert!(cfg.zen.show_signcolumn);

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let id = ed.create_buffer(
            BufferKind::Scratch("plugins".into()),
            "let myCamelCase = foo_bar;\nsecondLine targetWord",
        );
        ed.switch_buffer(id);

        // 1. Spider motions: `w` moves "let" -> "my" -> "Camel" -> "Case"
        send_keys(&mut ed, &[key('w')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 4)
        );
        send_keys(&mut ed, &[key('w')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 6)
        );
        send_keys(&mut ed, &[key('w')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 11)
        );
        send_keys(&mut ed, &[key('b')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 6)
        );
        // Spider operator-pending `dw` deletes only "Camel" subword
        send_keys(&mut ed, &[key('d'), key('w')]).await;
        assert!(ed.active().text().starts_with("let myCase = foo_bar;"));

        // 2. Hop camelCase (`sd`) activates hints, renders them onto Surface, and jumps on label key!
        send_keys(&mut ed, &[key('s'), key('d')]).await;
        assert!(ed.hop.is_some());
        let target_label = ed
            .hop
            .as_ref()
            .unwrap()
            .targets
            .iter()
            .find(|t| t.line == 1 && t.col == 11) // "target"
            .expect("expected hop target at 'targetWord'")
            .label
            .clone();

        let mut surface = Surface::new(80, 10);
        ed.render(&mut surface);
        let first_ch = target_label.chars().next().unwrap();
        // signcolumn(2) + no linenr(0) + col(11) = x 13, line 1 = y 1
        assert_eq!(surface.cell_at(13, 1).unwrap().ch, first_ch);

        for ch in target_label.chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert!(ed.hop.is_none());
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 11)
        );

        // 3. Hop line (`sl`) jumps to line 0
        send_keys(&mut ed, &[key('s'), key('l')]).await;
        let line0_label = ed
            .hop
            .as_ref()
            .unwrap()
            .targets
            .iter()
            .find(|t| t.line == 0)
            .unwrap()
            .label
            .clone();
        for ch in line0_label.chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            0
        );

        // 4. Hop char1 (`sf` + 'W') jumps to 'W' in "targetWord"
        send_keys(&mut ed, &[key('s'), key('f'), key('W')]).await;
        let w_label = ed
            .hop
            .as_ref()
            .unwrap()
            .targets
            .iter()
            .find(|t| t.line == 1 && t.col == 17)
            .unwrap()
            .label
            .clone();
        for ch in w_label.chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 17)
        );

        // 5. Zen mode is enabled by default and keeps left virtual text (git status sign) visible on Surface!
        ed.active_mut()
            .git_signs
            .insert(0, vee_core::GitSignKind::Added);
        assert!(ed.zen_mode);
        assert!(ed.config.show_signcolumn);
        assert!(!ed.config.show_line_numbers);
        let mut zen_surface = Surface::new(80, 10);
        ed.render(&mut zen_surface);
        assert_eq!(zen_surface.cell_at(0, 0).unwrap().ch, '+');
        ed.toggle_zen_mode();
        assert!(!ed.zen_mode);
        ed.toggle_zen_mode();
        assert!(ed.zen_mode);
    }

    #[tokio::test]
    async fn e2e_gitsigns_refresh_when_index_changes_while_buffer_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        let file = root.join("main.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();
        vee_git::run_git(root, &["add", "."]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();
        std::fs::write(&file, "fn main() {}\nfn extra() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        let id = ed.open_path(&file).await.unwrap();
        assert!(!ed.buffers[&id].git_signs.is_empty());

        // Hide the buffer (without waiting for the 1s tick), commit outside, then re-open.
        ed.execute_ex_command("Git").await;
        vee_git::run_git(root, &["commit", "-am", "extra"]).unwrap();
        ed.open_path(&file).await.unwrap();
        assert!(
            ed.buffers[&id].git_signs.is_empty(),
            "stale gitsigns linger after commit + open_path: {:?}",
            ed.buffers[&id].git_signs
        );

        // Make another edit, hide via switch_buffer, commit, then return via switch_buffer.
        std::fs::write(&file, "fn main() {}\nfn extra() {}\nfn more() {}\n").unwrap();
        ed.reload_buffer(id, true);
        assert!(!ed.buffers[&id].git_signs.is_empty());
        let scratch = ed.create_buffer(BufferKind::Scratch("other".into()), "");
        ed.switch_buffer(scratch);
        vee_git::run_git(root, &["commit", "-am", "more"]).unwrap();
        ed.switch_buffer(id);
        assert!(
            ed.buffers[&id].git_signs.is_empty(),
            "stale gitsigns linger after commit + switch_buffer: {:?}",
            ed.buffers[&id].git_signs
        );
    }

    /// Rewrites `path` with `text` and bumps its mtime so external-change detection is deterministic.
    fn write_externally(path: &Path, text: &str) {
        std::fs::write(path, text).unwrap();
        let f = std::fs::File::options().write(true).open(path).unwrap();
        f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
            .unwrap();
    }

    async fn dirty_file_editor(text: &str) -> (tempfile::TempDir, PathBuf, Editor) {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        std::fs::write(&file, text).unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        send_keys(&mut ed, &[key('A'), key('!'), KeyEvent::from(KeyCode::Esc)]).await;
        assert!(ed.active().dirty);
        (dir, file, ed)
    }

    #[tokio::test]
    async fn e2e_w12_prompt_keep_or_load_when_dirty_buffer_changes_on_disk() {
        // [O]K keeps buffer edits and acknowledges the new mtime (no re-prompt)
        let (_d, file, mut ed) = dirty_file_editor("one\n").await;
        write_externally(&file, "disk\n");
        ed.check_external_modifications(true);
        assert!(matches!(
            ed.pending_prompt,
            Some(PromptKind::FileChanged { .. })
        ));
        match &ed.overlay {
            Some(Overlay::Confirm { lines, .. }) => {
                assert!(lines[0].starts_with("W12: Warning: File \"a.txt\" has changed"));
            }
            other => panic!("expected W12 window, got {other:?}"),
        }
        send_keys(&mut ed, &[key('o')]).await;
        assert!(ed.pending_prompt.is_none() && ed.overlay.is_none());
        assert_eq!(ed.active().text(), "one!\n");
        ed.check_external_modifications(true);
        assert!(ed.pending_prompt.is_none());
        // After `[O]K`, `:w` must STILL warn because disk mtime differs from read mtime!
        ed.execute_ex_command("w").await;
        assert!(matches!(
            ed.pending_prompt,
            Some(PromptKind::WriteConflict { .. })
        ));
        send_keys(&mut ed, &[key('n')]).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "disk\n");
        // Keys after the prompt behave normally again
        send_keys(&mut ed, &[key('x')]).await;
        assert_eq!(ed.active().text(), "one\n");

        // (L)oad File reloads from disk (triggered via FocusGained)
        let (_d, file, mut ed) = dirty_file_editor("one\n").await;
        ed.set_terminal_focused(false);
        write_externally(&file, "disk\n");
        ed.set_terminal_focused(true);
        assert!(matches!(
            ed.pending_prompt,
            Some(PromptKind::FileChanged { .. })
        ));
        send_keys(&mut ed, &[key('L')]).await;
        assert!(ed.pending_prompt.is_none());
        assert_eq!(ed.active().text(), "disk\n");
        assert!(!ed.active().dirty);
    }

    #[tokio::test]
    async fn e2e_write_conflict_prompt_and_force_write() {
        let (_d, file, mut ed) = dirty_file_editor("one\n").await;
        write_externally(&file, "disk\n");
        // `:w` before the periodic check noticed the change -> (y/n) prompt, `n` aborts
        ed.execute_ex_command("w").await;
        assert!(matches!(
            ed.pending_prompt,
            Some(PromptKind::WriteConflict { .. })
        ));
        send_keys(&mut ed, &[key('n')]).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "disk\n");
        assert!(ed.active().dirty);
        // `y` overwrites
        ed.execute_ex_command("w").await;
        send_keys(&mut ed, &[key('y')]).await;
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one!\n");
        assert!(!ed.active().dirty);
        // `:w!` overwrites without asking
        send_keys(&mut ed, &[key('x')]).await;
        write_externally(&file, "disk2\n");
        ed.execute_ex_command("w!").await;
        assert!(ed.pending_prompt.is_none());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "one\n");
    }

    #[tokio::test]
    async fn e2e_quit_blocks_when_active_or_hidden_buffer_is_modified() {
        let dir = tempfile::tempdir().unwrap();
        let file_a = dir.path().join("a.txt");
        let file_b = dir.path().join("b.txt");
        std::fs::write(&file_a, "alpha\n").unwrap();
        std::fs::write(&file_b, "beta\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let id_a = ed.open_path(&file_a).await.unwrap();
        send_keys(&mut ed, &[key('A'), key('!'), KeyEvent::from(KeyCode::Esc)]).await;
        assert!(ed.buffers[&id_a].dirty);

        // `:q` on dirty active buffer is blocked with E37
        ed.execute_ex_command("q").await;
        assert!(!ed.should_quit);
        assert!(ed.status_message.contains("E37"));

        // Switch to clean buffer B: `:q`, `:wq`, `:q!`, and `:qa` must all refuse to quit
        // because hidden buffer A has unsaved changes, and jump back to A with E162.
        let id_b = ed.open_path(&file_b).await.unwrap();
        assert!(!ed.buffers[&id_b].dirty);

        ed.execute_ex_command("q").await;
        assert!(!ed.should_quit);
        assert_eq!(ed.active_buffer, id_a);
        assert!(ed.status_message.contains("E162"));

        ed.switch_buffer(id_b);
        ed.execute_ex_command("wq").await;
        assert!(!ed.should_quit);
        assert_eq!(ed.active_buffer, id_a);
        assert!(ed.status_message.contains("E162"));

        ed.switch_buffer(id_b);
        ed.execute_ex_command("q!").await;
        assert!(!ed.should_quit);
        assert_eq!(ed.active_buffer, id_a);
        assert!(ed.status_message.contains("E162"));

        ed.switch_buffer(id_b);
        ed.execute_ex_command("qa").await;
        assert!(!ed.should_quit);
        assert_eq!(ed.active_buffer, id_a);

        // `:q!` when only the active buffer is dirty quits immediately
        ed.execute_ex_command("q!").await;
        assert!(ed.should_quit);

        // Saving buffer A allows `:q` from buffer B to quit cleanly
        ed.should_quit = false;
        ed.execute_ex_command("w").await;
        assert!(!ed.buffers[&id_a].dirty);
        ed.switch_buffer(id_b);
        ed.execute_ex_command("q").await;
        assert!(ed.should_quit);
    }

    #[tokio::test]
    async fn e2e_markdown_enter_and_o_after_colon_do_not_add_indent() {
        let dir = tempfile::tempdir().unwrap();
        let md_file = dir.path().join("notes.md");
        std::fs::write(&md_file, "Summary:\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&md_file).await.unwrap();

        // Insert mode: A + Enter + "line" + Esc should NOT indent
        send_keys(
            &mut ed,
            &[
                key('A'),
                KeyEvent::from(KeyCode::Enter),
                key('a'),
                KeyEvent::from(KeyCode::Esc),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "Summary:\na\n");

        // Normal mode `o` on line ending with `:` also should NOT indent
        send_keys(
            &mut ed,
            &[key('k'), key('o'), key('b'), KeyEvent::from(KeyCode::Esc)],
        )
        .await;
        assert_eq!(ed.active().text(), "Summary:\nb\na\n");
    }

    #[tokio::test]
    async fn e2e_fugitive_cc_requires_staged_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        let file = root.join("main.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.which_key.delay_ms = 0;
        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed.open_path(&file).await.unwrap();
        ed.execute_ex_command("Git").await;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

        // With nothing staged, `cc` must NOT open a GitCommit buffer
        send_keys(&mut ed, &[key('c'), key('c')]).await;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
        assert!(ed.status_message.contains("nothing staged"));

        // Stage the untracked file with `s`, then `cc` spawns an async `git commit` job
        send_keys(&mut ed, &[key('s')]).await;
        send_keys(&mut ed, &[key('c'), key('c')]).await;
        assert!(ed.has_active_git_jobs());
        ed.wait_for_git_jobs().await;
    }

    #[tokio::test]
    async fn e2e_fugitive_push_and_which_key() {
        let remote_dir = tempfile::tempdir().unwrap();
        let local_dir = tempfile::tempdir().unwrap();
        let remote = remote_dir.path();
        let root = local_dir.path();

        vee_git::run_git(remote, &["init", "--bare"]).unwrap();
        vee_git::run_git(root, &["init"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        vee_git::run_git(root, &["remote", "add", "origin", remote.to_str().unwrap()]).unwrap();

        let file = root.join("hello.txt");
        std::fs::write(&file, "v1\n").unwrap();
        vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "first commit"]).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.which_key.delay_ms = 0;
        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed.open_path(&file).await.unwrap();
        ed.execute_ex_command("Git").await;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
        assert!(ed.active().text().contains("Unpushed"));

        // 1. Pressing `p` opens `+Fugitive Push` which-key guide
        send_keys(&mut ed, &[key('p')]).await;
        let wk = ed.active_which_key().expect("p should show which-key");
        assert!(wk.title.contains("+Fugitive Push"));
        assert!(wk.items.iter().any(|i| i.key == "p" && i.desc == "Push"));
        assert!(wk.items.iter().any(|i| i.key == "u"));

        // 2. Completing with `u` (`pu`) starts async push with live indicator, then reloads status buffer
        send_keys(&mut ed, &[key('u')]).await;
        assert!(
            ed.is_git_push_in_flight(),
            "push should start asynchronously with in-flight indicator"
        );
        assert!(
            ed.git_push_indicator()
                .is_some_and(|s| s.to_lowercase().contains("push")),
            "push indicator should be active while pushing"
        );
        ed.wait_for_git_push().await;
        assert!(!ed.is_git_push_in_flight());
        assert!(
            ed.status_message.starts_with("git push"),
            "unexpected status after pu: {}",
            ed.status_message
        );
        assert!(
            !ed.active().text().contains("Unpushed"),
            "status buffer should refresh after push:\n{}",
            ed.active().text()
        );

        // 3. Make a second commit, refresh, then `pp` pushes asynchronously and reloads status buffer
        std::fs::write(&file, "v2\n").unwrap();
        vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "second commit"]).unwrap();
        send_keys(&mut ed, &[key('R')]).await;
        assert!(ed.active().text().contains("Unpushed"));

        send_keys(&mut ed, &[key('p'), key('p')]).await;
        assert!(ed.is_git_push_in_flight());
        ed.wait_for_git_push().await;
        assert!(
            ed.status_message.starts_with("git push"),
            "unexpected status after pp: {}",
            ed.status_message
        );
        assert!(!ed.active().text().contains("Unpushed"));

        // 3b. `:Git push` also pushes asynchronously, reloads unfocused Fugitive buffer, and does NOT replace it
        std::fs::write(&file, "v3\n").unwrap();
        vee_git::run_git(root, &["add", "hello.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "third commit"]).unwrap();
        send_keys(&mut ed, &[key('R')]).await;
        let status_buf_id = ed.active_buffer;
        assert!(ed.buffers[&status_buf_id].text().contains("Unpushed"));
        // Focus the window below before running `:Git push`
        let mut surf = Surface::new(100, 30);
        ed.render(&mut surf);
        ed.execute_ex_command("Git push").await;
        assert!(ed.is_git_push_in_flight());
        ed.wait_for_git_push().await;
        assert!(matches!(
            ed.buffers[&status_buf_id].kind,
            BufferKind::GitStatus(_)
        ));
        assert!(
            !ed.buffers[&status_buf_id].text().contains("Unpushed"),
            "status buffer should reload after :Git push:\n{}",
            ed.buffers[&status_buf_id].text()
        );

        // 4. `p?` opens Push help popup, Esc closes it
        send_keys(&mut ed, &[key('p'), key('?')]).await;
        assert!(matches!(ed.overlay, Some(Overlay::Popup { .. })));
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.overlay.is_none());

        // 5. `p<Space>` populates `:Git push ` on command line
        send_keys(&mut ed, &[key('p'), key(' ')]).await;
        assert!(matches!(ed.mode, Mode::Command(CmdKind::Ex)));
        assert_eq!(ed.cmd_input, "Git push ");
    }

    #[tokio::test]
    async fn e2e_fugitive_open_file_replaces_buffer_below() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        let file_a = root.join("a.txt");
        let file_b = root.join("b.txt");
        std::fs::write(&file_a, "alpha\n").unwrap();
        std::fs::write(&file_b, "beta\n").unwrap();
        vee_git::run_git(root, &["add", "a.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "add a"]).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.which_key.delay_ms = 0;
        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed.open_path(&file_a).await.unwrap();
        assert_eq!(ed.windows.window_count(), 1);

        // Open Fugitive in top split (now 2 windows: top = GitStatus, bottom = a.txt)
        ed.execute_ex_command("Git").await;
        assert_eq!(ed.windows.window_count(), 2);
        let fugitive_win = ed.windows.active;
        let fugitive_buf = ed.active_buffer;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

        let mut surf = Surface::new(100, 30);
        ed.render(&mut surf);

        // Cursor starts on untracked `b.txt`; press Enter to open it
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
        )
        .await;

        // Window count MUST remain 2 (did not add a new split)
        assert_eq!(ed.windows.window_count(), 2);
        // Active window is now the window below, showing `b.txt`
        assert_ne!(ed.windows.active, fugitive_win);
        assert_eq!(ed.active().kind.file_path(), Some(file_b.as_path()));
        // Top window still holds the Fugitive GitStatus buffer
        assert_eq!(ed.windows.windows[&fugitive_win].buffer, fugitive_buf);
    }

    #[tokio::test]
    async fn e2e_fugitive_edit_command_refreshes_current_view() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        let file_a = root.join("a.txt");
        std::fs::write(&file_a, "alpha\n").unwrap();
        vee_git::run_git(root, &["add", "a.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "add a"]).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed.open_path(&file_a).await.unwrap();

        // 1. Open Fugitive status window
        ed.execute_ex_command("Git").await;
        let fugitive_buf = ed.active_buffer;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
        assert!(!ed.active().text().contains("new_file.txt"));

        // Make external repo changes, then issue `:e` in the Fugitive status window
        std::fs::write(root.join("new_file.txt"), "hello\n").unwrap();
        std::fs::write(&file_a, "alpha\nbeta\n").unwrap();
        ed.execute_ex_command("e").await;

        assert_eq!(ed.active_buffer, fugitive_buf);
        let status_text = ed.active().text();
        assert!(
            status_text.contains("new_file.txt"),
            "Expected `:e` to refresh GitStatus with new untracked file:\n{status_text}"
        );
        assert!(
            status_text.contains("a.txt"),
            "Expected `:e` to refresh GitStatus with modified file:\n{status_text}"
        );
        assert_eq!(ed.status_message, "Refreshed git status");

        // Stage externally and verify `:e!` refreshes as well
        vee_git::run_git(root, &["add", "new_file.txt"]).unwrap();
        ed.execute_ex_command("e!").await;
        assert!(ed.active().text().contains("Staged (1)"));

        // 2. Open `:Git diff` and verify `:e` updates the diff view in place
        ed.execute_ex_command("Git diff").await;
        let diff_buf = ed.active_buffer;
        assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
        assert!(ed.active().text().contains("+beta"));

        std::fs::write(&file_a, "alpha\ngamma\n").unwrap();
        ed.execute_ex_command("e").await;
        assert_eq!(ed.active_buffer, diff_buf);
        let diff_text = ed.active().text();
        assert!(
            diff_text.contains("+gamma") && !diff_text.contains("+beta"),
            "Expected `:e` to refresh GitDiff:\n{diff_text}"
        );
    }

    #[tokio::test]
    async fn e2e_fugitive_full_workflow_and_highlighting() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        vee_git::run_git(root, &["init"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        vee_git::run_git(
            root,
            &["remote", "add", "origin", "git@github.com:example/repo.git"],
        )
        .unwrap();

        let file = root.join("main.rs");
        std::fs::write(&file, "fn main() {\n    println!(\"hello\");\n}\n").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. `:Git` opens highlighted status buffer positioned on untracked file
        ed.execute_ex_command("Git").await;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
        assert!(ed.active().text().contains("Head:"));
        assert!(ed.active().text().contains("Help: g?"));
        assert!(ed.active().text().contains("Untracked (1)"));
        assert!(!ed.active().highlights.is_empty());
        assert!(
            ed.active()
                .highlights
                .iter()
                .any(|h| h.capture == "fugitive.heading.untracked")
        );

        // 2. `g?` opens Fugitive help popup, Esc closes it
        send_keys(&mut ed, &[key('g'), key('?')]).await;
        assert!(matches!(ed.overlay, Some(Overlay::Popup { .. })));
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.overlay.is_none());

        // 3. `s` stages untracked file -> moves to Staged (1)
        send_keys(&mut ed, &[key('s')]).await;
        assert!(ed.active().text().contains("Staged (1)"));
        assert!(
            ed.active()
                .highlights
                .iter()
                .any(|h| h.capture == "fugitive.heading.staged")
        );

        // 4. Commit staged file via `:Git commit -m "initial commit"` (async runner auto-closes output split)
        ed.execute_ex_command("Git commit -m \"initial commit\"")
            .await;
        ed.wait_for_git_jobs().await;
        // Stays in status buffer with commit in Recent/Unpushed
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

        // 5. Modify file, refresh (`R`), expand inline diff (`=`), verify diff highlights, stash (`czz`) & pop (`czp`)
        std::fs::write(&file, "fn main() {\n    println!(\"world\");\n}\n").unwrap();
        send_keys(&mut ed, &[key('R')]).await;
        assert!(ed.active().text().contains("Unstaged (1)"));
        send_keys(&mut ed, &[key('g'), key('U')]).await;
        send_keys(&mut ed, &[key('=')]).await;
        assert!(ed.active().text().contains("+    println!(\"world\");"));
        assert!(
            ed.active()
                .highlights
                .iter()
                .any(|h| h.capture == "diff.plus")
        );
        assert!(
            ed.active()
                .highlights
                .iter()
                .any(|h| h.capture == "diff.minus")
        );

        // Stash push (`czz`) and verify Stashes (1) appears
        send_keys(&mut ed, &[key('c'), key('z'), key('z')]).await;
        assert!(ed.active().text().contains("Stashes (1)"));

        // Stash pop (`czp`) restores Unstaged (1)
        send_keys(&mut ed, &[key('c'), key('z'), key('p')]).await;
        assert!(ed.active().text().contains("Unstaged (1)"));

        // 6. Test `:Git diff`, `:Git blame`, `:Git log`, `:Git grep`, `:Git edit`, `:Git! browse`
        ed.open_path(&file).await.unwrap();
        ed.execute_ex_command("Git diff").await;
        assert!(matches!(ed.active().kind, BufferKind::GitDiff { .. }));
        assert!(
            ed.active()
                .highlights
                .iter()
                .any(|h| h.capture == "diff.plus")
        );

        ed.open_path(&file).await.unwrap();
        ed.execute_ex_command("Git blame").await;
        assert!(matches!(ed.active().kind, BufferKind::GitBlame { .. }));
        assert!(!ed.active().highlights.is_empty());

        ed.execute_ex_command("Git log").await;
        assert!(matches!(ed.active().kind, BufferKind::GitLog { .. }));
        assert!(
            ed.active()
                .highlights
                .iter()
                .any(|h| h.capture == "fugitive.hash")
        );

        ed.execute_ex_command("Git grep println").await;
        assert!(matches!(ed.active().kind, BufferKind::GitGrep { .. }));
        assert!(ed.active().text().contains("main.rs:"));
        assert!(!ed.active().highlights.is_empty());

        ed.open_path(&file).await.unwrap();
        ed.execute_ex_command("Git edit HEAD:%").await;
        assert!(matches!(ed.active().kind, BufferKind::GitObject { .. }));
        assert!(ed.active().text().contains("println!(\"hello\")"));

        ed.open_path(&file).await.unwrap();
        ed.execute_ex_command("Git! browse").await;
        assert!(
            ed.status_message
                .contains("https://github.com/example/repo/blob/")
        );

        // 7. Legacy `G<command>` aliases are removed; only `:Git <command>` is accepted
        for removed in [
            "G",
            "Gstatus",
            "Gdiff",
            "Gdiffsplit",
            "Gblame",
            "Gwrite",
            "GBrowse",
        ] {
            ed.execute_ex_command(removed).await;
            assert_eq!(
                ed.status_message,
                format!("Not an editor command: {removed}")
            );
        }
        send_keys(&mut ed, &[key(':'), key('G')]).await;
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "Git"));
        assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "G"));
        assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "Gdiff"));
        assert!(!ed.cmd_suggestions.iter().any(|s| s.label == "Gblame"));
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    }

    #[tokio::test]
    async fn e2e_wrapped_line_hjkl_navigates_visual_lines() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("wrap_nav.txt");
        // 30-char line 0 + short line 1
        std::fs::write(&file, "0123456789abcdefghijABCDEFGHIJ\nnext\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        ed.config.wrap = true;
        ed.config.show_line_numbers = false;
        ed.config.show_signcolumn = true; // gutter_w = 2

        // Render into a 12-col surface -> text_w = 10
        let mut surface = Surface::new(12, 8);
        let _ = ed.render(&mut surface);
        assert_eq!(ed.last_viewport_text_width, 10);

        // Move right 2 cols ('2', col 2 on row 0)
        send_keys(&mut ed, &[key('l'), key('l')]).await;
        assert_eq!(ed.active().cursors.primary().head, 2);

        // `j` moves to next wrapped row of the SAME logical line (col 12 = 'c'), NOT line 1!
        send_keys(&mut ed, &[key('j')]).await;
        assert_eq!(ed.active().cursors.primary().head, 12);

        // `j` again moves to third wrapped row (col 22 = 'C')
        send_keys(&mut ed, &[key('j')]).await;
        assert_eq!(ed.active().cursors.primary().head, 22);

        // `j` again moves to logical line 1 ("next"), col 2 ('x')
        send_keys(&mut ed, &[key('j')]).await;
        let (line, col) = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head);
        assert_eq!((line, col), (1, 2));

        // `k` moves back to the last wrapped row of line 0 (col 22 = 'C')
        send_keys(&mut ed, &[key('k')]).await;
        assert_eq!(ed.active().cursors.primary().head, 22);

        // `k` again moves to col 12 ('c')
        send_keys(&mut ed, &[key('k')]).await;
        assert_eq!(ed.active().cursors.primary().head, 12);
    }

    #[tokio::test]
    async fn e2e_trim_trailing_whitespace_on_save() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("trailing.txt");
        std::fs::write(&file, "hello   \nworld\t \n  indented  \n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Disable via `:set notrim` -> `:w` preserves trailing whitespace
        assert!(ed.config.trim_trailing_whitespace);
        ed.execute_ex_command("set notrim").await;
        ed.execute_ex_command("w").await;
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "hello   \nworld\t \n  indented  \n"
        );

        // Re-enable -> `:w` strips trailing spaces/tabs while preserving leading indentation
        ed.execute_ex_command("set trim").await;
        ed.execute_ex_command("w").await;
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "hello\nworld\n  indented\n"
        );
    }

    #[tokio::test]
    async fn e2e_highlight_on_yank_configurable() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("yank.txt");
        std::fs::write(&file, "hello world\nsecond line\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        ed.config.show_line_numbers = false;
        ed.config.show_signcolumn = false;

        // Default highlight_yank = true -> `yy` populates yank_highlight and paints line 0
        send_keys(&mut ed, &[key('y'), key('y')]).await;
        assert!(ed.yank_highlight.is_some());
        let mut surface = Surface::new(30, 6);
        let _ = ed.render(&mut surface);
        assert_eq!(
            surface.cell_at(1, 0).unwrap().style.bg,
            ed.theme.statusline_mode_visual.bg
        );

        // Disabled -> `yy` does NOT set yank_highlight
        ed.yank_highlight = None;
        ed.config.highlight_yank = false;
        send_keys(&mut ed, &[key('y'), key('y')]).await;
        assert!(ed.yank_highlight.is_none());
    }

    #[tokio::test]
    async fn e2e_incremental_search_highlights_and_jumps_as_you_type() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("incsearch.txt");
        std::fs::write(&file, "alpha beta\ngamma needle delta\nneedle again\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert_eq!(ed.active().cursors.primary().head, 0);

        // Type `/nee` without pressing Enter -> live matches populated and cursor previews first match!
        send_keys(&mut ed, &[key('/'), key('n'), key('e'), key('e')]).await;
        assert_eq!(ed.incsearch_matches.len(), 2);
        let first_needle = "alpha beta\ngamma ".len();
        assert_eq!(ed.active().cursors.primary().head, first_needle);

        // Press Esc -> restores cursor back to 0 and clears live matches
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.active().cursors.primary().head, 0);
        assert!(ed.incsearch_matches.is_empty());

        // Type `/needle<Enter>` -> confirms jump to first match
        send_keys(
            &mut ed,
            &[
                key('/'),
                key('n'),
                key('e'),
                key('e'),
                key('d'),
                key('l'),
                key('e'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().cursors.primary().head, first_needle);
        assert!(ed.incsearch_matches.is_empty());
    }

    #[tokio::test]
    async fn e2e_case_insensitive_smartcase_and_regex_search() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("search_regex.txt");
        std::fs::write(&file, "Alpha 10\nbeta 20\nALPHA 30\nalpha_beta 40\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert!(ed.config.ignorecase);
        assert!(ed.config.smartcase);

        // Lowercase `/alpha` matches all 3 case-insensitively during incsearch
        send_keys(
            &mut ed,
            &[key('/'), key('a'), key('l'), key('p'), key('h'), key('a')],
        )
        .await;
        assert_eq!(ed.incsearch_matches.len(), 3);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // Uppercase `/ALPHA` triggers smartcase -> matches only `ALPHA 30`
        send_keys(
            &mut ed,
            &[key('/'), key('A'), key('L'), key('P'), key('H'), key('A')],
        )
        .await;
        assert_eq!(ed.incsearch_matches.len(), 1);
        let alpha_upper = "Alpha 10\nbeta 20\n".len();
        assert_eq!(ed.active().cursors.primary().head, alpha_upper);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // Regex search `/\d+` matches all 4 numbers, `<CR>` jumps to `10`, `n` jumps to `20`
        let enter = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
        send_keys(&mut ed, &[key('/'), key('\\'), key('d'), key('+')]).await;
        assert_eq!(ed.incsearch_matches.len(), 4);
        send_keys(&mut ed, &[enter]).await;
        assert_eq!(ed.active().cursors.primary().head, "Alpha ".len());
        send_keys(&mut ed, &[key('n')]).await;
        assert_eq!(ed.active().cursors.primary().head, "Alpha 10\nbeta ".len());

        // Incomplete/invalid regex `/[` does not panic during incsearch and reports error on Enter
        send_keys(&mut ed, &[key('/'), key('[')]).await;
        assert!(ed.incsearch_matches.is_empty());
        send_keys(&mut ed, &[enter]).await;
        assert!(ed.status_message.starts_with("Invalid regex:"));

        // `:set noic` disables case-insensitive search
        ed.execute_ex_command("set noic").await;
        assert!(!ed.config.ignorecase);
        send_keys(
            &mut ed,
            &[key('/'), key('a'), key('l'), key('p'), key('h'), key('a')],
        )
        .await;
        assert_eq!(ed.incsearch_matches.len(), 1);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // Inline `\c` overrides `:set noic`
        send_keys(
            &mut ed,
            &[
                key('/'),
                key('a'),
                key('l'),
                key('p'),
                key('h'),
                key('a'),
                key('\\'),
                key('c'),
            ],
        )
        .await;
        assert_eq!(ed.incsearch_matches.len(), 3);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
    }

    #[tokio::test]
    async fn e2e_substitute_live_highlights_regex_matches_and_replaces() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.active_mut()
            .set_virtual_content("foo1 bar foo2\nfoo3 baz\n");

        // Typing `:%s/foo\d+` live-highlights all 3 regex matches across the buffer
        send_keys(&mut ed, &[key(':')]).await;
        for ch in r"%s/foo\d+".chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert_eq!(ed.incsearch_matches.len(), 3);

        // Continuing with `/qux_\1` preserves highlights
        for ch in r"/qux_\1".chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert_eq!(ed.incsearch_matches.len(), 3);

        // Pressing Esc clears highlights without modifying the buffer
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.incsearch_matches.is_empty());
        assert_eq!(ed.active().text(), "foo1 bar foo2\nfoo3 baz\n");

        // `:s/foo\d+` (current line only) highlights only the 2 matches on line 0
        send_keys(&mut ed, &[key(':')]).await;
        for ch in r"s/foo\d+/X".chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert_eq!(ed.incsearch_matches.len(), 2);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // Executing `:%s/foo(\d+)/qux_\1` replaces all 3 occurrences and clears highlights
        send_keys(&mut ed, &[key(':')]).await;
        for ch in r"%s/foo(\d+)/qux_\1".chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert_eq!(ed.incsearch_matches.len(), 3);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)]).await;
        assert!(ed.incsearch_matches.is_empty());
        assert_eq!(ed.active().text(), "qux_1 bar qux_2\nqux_3 baz\n");
    }

    #[tokio::test]
    async fn e2e_bdelete_closes_buffers_guards_dirty_and_handles_splits_and_last_buffer() {
        let dir = tempdir().unwrap();
        let file_a = dir.path().join("a.txt");
        let file_b = dir.path().join("b.txt");
        std::fs::write(&file_a, "alpha\n").unwrap();
        std::fs::write(&file_b, "beta\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let scratch_id = ed.active_buffer;
        let a_id = ed.open_path(&file_a).await.unwrap();
        let b_id = ed.open_path(&file_b).await.unwrap();

        // 1. Delete background scratch buffer by numeric ID without changing active buffer
        ed.execute_ex_command(&format!("bd {}", scratch_id.0)).await;
        assert!(!ed.buffers.contains_key(&scratch_id));
        assert_eq!(ed.active_buffer, b_id);

        // 2. Dirty buffer refuses `:bd`, succeeds with `:bd!`
        ed.active_mut().dirty = true;
        ed.execute_ex_command("bd").await;
        assert!(ed.buffers.contains_key(&b_id));
        assert!(ed.status_message.contains("E89"));

        ed.execute_ex_command("bd!").await;
        assert!(!ed.buffers.contains_key(&b_id));
        assert!(!ed.buffer_order.contains(&b_id));
        assert_eq!(ed.active_buffer, a_id);

        // 3. Open b again in a split, then `:bd` closes the split and deletes b
        let b2_id = ed.open_path(&file_b).await.unwrap();
        ed.window_split(SplitDirection::Vertical, SplitPlacement::After, Some(a_id));
        assert_eq!(ed.windows.window_count(), 2);
        ed.execute_ex_command(&format!("bd {}", b2_id.0)).await;
        assert!(!ed.buffers.contains_key(&b2_id));
        assert_eq!(ed.windows.window_count(), 1);
        assert_eq!(ed.active_buffer, a_id);

        // 4. Deleting the last remaining buffer creates a fresh empty `[No Name]` buffer
        ed.execute_ex_command("bd").await;
        assert!(!ed.buffers.contains_key(&a_id));
        assert_eq!(ed.buffers.len(), 1);
        assert_eq!(ed.active().kind.display_name(), "[No Name]");
        assert!(!ed.should_quit);
    }

    #[tokio::test]
    async fn e2e_set_filetype_updates_language_syntax_and_queries() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("Makefile_custom");
        std::fs::write(&file, "fn main() {\n    let x = 42;\n}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert_eq!(ed.active().language, None);

        // `:set ft=rs` normalizes to `rust` and initializes syntax highlighting when installed
        ed.execute_ex_command("set ft=rs").await;
        assert_eq!(ed.active().language.as_deref(), Some("rust"));
        assert_eq!(ed.status_message, "filetype=rust");
        if ed.syntax_registry.is_parser_installed("rust") {
            assert!(
                !ed.active().highlights.is_empty(),
                "expected Tree-sitter highlights after :set ft=rs"
            );
        }

        // `:set ft?` queries current filetype
        ed.execute_ex_command("set ft?").await;
        assert_eq!(ed.status_message, "  filetype=rust");

        // `:setf python` switches filetype
        ed.execute_ex_command("setf python").await;
        assert_eq!(ed.active().language.as_deref(), Some("python"));

        // `:set ft=` clears filetype and syntax highlights
        ed.execute_ex_command("set ft=").await;
        assert_eq!(ed.active().language, None);
        assert!(ed.active().highlights.is_empty());
        assert_eq!(ed.status_message, "filetype=");

        // `:setlocal filetype=toml` works too
        ed.execute_ex_command("setlocal filetype=toml").await;
        assert_eq!(ed.active().language.as_deref(), Some("toml"));
    }

    #[tokio::test]
    async fn e2e_restart_command_guards_dirty_buffers_and_resolves_target() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("restart_test.txt");
        std::fs::write(&file, "hello\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Dirty buffer blocks `:restart` without `!`
        send_keys(
            &mut ed,
            &[
                key('i'),
                key('x'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().dirty);
        ed.execute_ex_command("restart").await;
        assert!(!ed.should_restart);
        assert!(!ed.should_quit);
        assert!(ed.status_message.contains("No write since last change"));

        // `:restart!` overrides dirty check and captures active file path
        ed.execute_ex_command("restart!").await;
        assert!(ed.should_restart);
        assert!(ed.should_quit);
        assert_eq!(ed.restart_args, vec![file.to_string_lossy().into_owned()]);

        // Explicit argument overrides active buffer path on clean buffer
        ed.should_restart = false;
        ed.should_quit = false;
        ed.active_mut().dirty = false;
        ed.execute_ex_command("restart other.rs").await;
        assert!(ed.should_restart);
        assert!(ed.should_quit);
        assert_eq!(ed.restart_args, vec!["other.rs".to_string()]);

        // Linux `/proc/self/exe` `(deleted)` suffix stripping
        let cleaned = resolve_restart_exe(PathBuf::from("/usr/local/bin/vee (deleted)"));
        assert_eq!(cleaned, PathBuf::from("/usr/local/bin/vee"));
    }

    #[tokio::test]
    async fn e2e_live_config_reload_reinitializes_subsystems_and_preserves_on_error() {
        let dir = tempdir().unwrap();
        let cfg_dir = tempdir().unwrap();
        let file = dir.path().join("demo.rs");
        std::fs::write(&file, "fn main() { let x = 42; }\n").unwrap();

        let mut initial_cfg = EditorConfig::default();
        initial_cfg.enable_lsp = false;
        initial_cfg.show_line_numbers = false;
        initial_cfg.wrap = false;
        initial_cfg.zen.start_enabled = true;
        initial_cfg.zen.show_line_numbers = false;

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            initial_cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        ed.active_mut().scroll_col = 12;
        ed.git_aliases_cache = Some((
            dir.path().to_path_buf(),
            vec![("st".into(), "status".into())],
        ));
        assert!(ed.zen_mode);
        assert!(!ed.config.show_line_numbers);

        // Write a new modular config toggling zen off, enabling line numbers + wrap, changing theme & keymaps
        std::fs::write(
            cfg_dir.path().join("config.toml"),
            r#"
theme = "default"

[editor]
show_line_numbers = true
wrap = true
enable_lsp = false
cmdline_completion_delay_ms = 50

[zen]
start_enabled = false
show_line_numbers = false

[keys.normal]
"K" = ":set rnu"
"#,
        )
        .unwrap();

        ed.reload_config_from_dir(cfg_dir.path());
        assert_eq!(ed.theme.name, "default");
        assert!(
            !ed.zen_mode,
            "zen_mode must reinitialize from reloaded zen.start_enabled"
        );
        assert!(ed.config.show_line_numbers);
        assert!(ed.config.wrap);
        assert_eq!(ed.config.cmdline_completion_delay_ms, 50);
        assert_eq!(
            ed.active().scroll_col,
            0,
            "enabling wrap must reset scroll_col"
        );
        assert!(
            ed.git_aliases_cache.is_none(),
            "git completion caches must invalidate"
        );
        if ed.syntax_registry.is_parser_installed("rust") {
            assert!(
                ed.syntax_states.contains_key(&ed.active_buffer),
                "syntax state must be reinitialized for open file buffers"
            );
        }

        // Toggling zen mode on and back off must restore the NEW reloaded show_line_numbers (true)
        ed.toggle_zen_mode();
        assert!(ed.zen_mode);
        assert!(!ed.config.show_line_numbers);
        ed.toggle_zen_mode();
        assert!(!ed.zen_mode);
        assert!(ed.config.show_line_numbers);

        // Invalid TOML must NOT clobber current config; it must report an error in status_message
        std::fs::write(cfg_dir.path().join("config.toml"), "theme = [invalid").unwrap();
        ed.reload_config_from_dir(cfg_dir.path());
        assert!(
            ed.status_message.starts_with("Config reload error:"),
            "unexpected status: {}",
            ed.status_message
        );
        assert_eq!(ed.theme.name, "default");
        assert!(ed.config.show_line_numbers);
    }

    #[tokio::test]
    async fn e2e_ex_command_autocompletion_commands_options_themes_and_paths() {
        let dir = tempdir().unwrap();
        let sub = dir.path().join("src");
        std::fs::create_dir_all(&sub).unwrap();
        let main_rs = sub.join("main.rs");
        std::fs::write(&main_rs, "fn main() {}\n").unwrap();
        std::fs::write(dir.path().join("README.md"), "# hi\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&main_rs).await.unwrap();

        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

        // 1. Command name completion: `:res` -> `restart`
        send_keys(&mut ed, &[key(':'), key('r'), key('e'), key('s')]).await;
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "restart"));
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "restart!"));
        send_keys(&mut ed, &[tab]).await;
        assert_eq!(ed.cmd_input, "restart");
        send_keys(&mut ed, &[esc]).await;

        // 2. Empty `:` stays uncluttered until `<Tab>` is pressed
        send_keys(&mut ed, &[key(':')]).await;
        assert!(ed.cmd_suggestions.is_empty());
        send_keys(&mut ed, &[tab]).await;
        assert!(!ed.cmd_suggestions.is_empty());
        assert!(!ed.cmd_input.is_empty());
        send_keys(&mut ed, &[esc]).await;

        // 3. `:set` option completion
        send_keys(
            &mut ed,
            &[
                key(':'),
                key('s'),
                key('e'),
                key('t'),
                key(' '),
                key('i'),
                key('g'),
                key('n'),
            ],
        )
        .await;
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "ignorecase"));
        send_keys(&mut ed, &[tab]).await;
        assert_eq!(ed.cmd_input, "set ignorecase");
        send_keys(&mut ed, &[esc]).await;

        // 4. `:theme` completion
        send_keys(
            &mut ed,
            &[
                key(':'),
                key('t'),
                key('h'),
                key('e'),
                key('m'),
                key('e'),
                key(' '),
                key('g'),
                key('r'),
            ],
        )
        .await;
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "gruvbox"));
        send_keys(&mut ed, &[tab]).await;
        assert_eq!(ed.cmd_input, "theme gruvbox");
        send_keys(&mut ed, &[esc]).await;

        // 5. Filesystem path completion for `:e src/`
        send_keys(
            &mut ed,
            &[
                key(':'),
                key('e'),
                key(' '),
                key('s'),
                key('r'),
                key('c'),
                key('/'),
            ],
        )
        .await;
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "src/main.rs"));
        send_keys(&mut ed, &[tab]).await;
        assert_eq!(ed.cmd_input, "e src/main.rs");
        send_keys(&mut ed, &[esc]).await;
    }

    #[tokio::test]
    async fn e2e_cmdline_completion_delay_and_immediate_tab_reveal() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("demo.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        assert_eq!(cfg.cmdline_completion_delay_ms, 500);

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        let esc = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);
        let tab = KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE);
        let render_screen = |ed: &mut Editor| -> String {
            let mut surface = Surface::new(100, 24);
            ed.render(&mut surface);
            (0..24)
                .map(|y| {
                    (0..100)
                        .map(|x| surface.cell_at(x, y).unwrap().ch)
                        .collect::<String>()
                })
                .collect::<Vec<_>>()
                .join("\n")
        };

        // 0. Single-char commands like `:w` never schedule an auto-popup (no flicker on save)
        send_keys(&mut ed, &[key(':'), key('w')]).await;
        assert!(!ed.cmd_suggestions.is_empty());
        assert!(ed.cmd_suggestions_ready_at.is_none());
        assert!(!ed.cmdline_suggestions_visible());
        let screen_w = render_screen(&mut ed);
        assert!(
            !screen_w.contains("Write and quit"),
            "`:w` must not render completion popup:\n{screen_w}"
        );
        // Pressing `<Tab>` on `:w` still reveals completions immediately
        send_keys(&mut ed, &[tab]).await;
        assert!(ed.cmdline_suggestions_visible());
        assert!(render_screen(&mut ed).contains("Write and quit"));
        send_keys(&mut ed, &[esc]).await;

        // 1. Typing `:res` computes suggestions, but popup stays hidden until delay elapses
        send_keys(&mut ed, &[key(':'), key('r'), key('e'), key('s')]).await;
        assert!(!ed.cmd_suggestions.is_empty());
        assert!(
            !ed.cmdline_suggestions_visible(),
            "cmdline suggestions must wait for cmdline_completion_delay_ms before showing"
        );
        assert!(!render_screen(&mut ed).contains("restart!"));

        // 2. Once delay elapses, suggestions become visible and render on screen
        ed.cmd_suggestions_ready_at =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
        assert!(ed.cmdline_suggestions_visible());
        assert!(render_screen(&mut ed).contains("restart!"));

        // 3. Continuing to type while visible updates live without hiding/re-delaying
        send_keys(&mut ed, &[key('t')]).await;
        assert!(ed.cmdline_suggestions_visible());
        assert!(ed.cmd_suggestions.iter().any(|s| s.label == "restart"));

        // 4. Esc clears suggestions and timer
        send_keys(&mut ed, &[esc]).await;
        assert!(!ed.cmdline_suggestions_visible());
        assert!(ed.cmd_suggestions_ready_at.is_none());

        // 5. Pressing <Tab> before delay elapses immediately reveals suggestions
        send_keys(&mut ed, &[key(':'), key('t'), key('h')]).await;
        assert!(!ed.cmdline_suggestions_visible());
        send_keys(&mut ed, &[tab]).await;
        assert!(ed.cmdline_suggestions_visible());
        assert_eq!(ed.cmd_input, "theme");
        send_keys(&mut ed, &[esc]).await;
    }

    #[tokio::test]
    async fn e2e_hide_cmdline_replaces_lualine_on_colon() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("cmdline.txt");
        std::fs::write(&file, "line1\nline2\nline3\nline4\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert!(
            ed.config.hide_cmdline,
            "hide_cmdline should be enabled by default"
        );
        ed.config.show_line_numbers = false;
        ed.config.show_signcolumn = false;

        // 5-row surface: rows 0..4 hold 4 lines of text, row 4 (bottom) holds lualine!
        let mut surface = Surface::new(40, 5);
        let _ = ed.render(&mut surface);
        assert_eq!(surface.cell_at(0, 3).unwrap().ch, 'l'); // line4 on row 3
        let bottom_row_normal: String =
            (0..40).map(|x| surface.cell_at(x, 4).unwrap().ch).collect();
        assert!(bottom_row_normal.contains("cmdline.txt"));

        // Press `:w` -> row 4 now shows `:w`, replacing lualine!
        send_keys(&mut ed, &[key(':'), key('w')]).await;
        let mut surface_cmd = Surface::new(40, 5);
        let cursor = ed.render(&mut surface_cmd);
        assert_eq!(surface_cmd.cell_at(0, 4).unwrap().ch, ':');
        assert_eq!(surface_cmd.cell_at(1, 4).unwrap().ch, 'w');
        assert_eq!(cursor, Some((2, 4)));

        // Press Esc -> lualine returns on row 4!
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        let mut surface_after = Surface::new(40, 5);
        let _ = ed.render(&mut surface_after);
        let bottom_row_after: String = (0..40)
            .map(|x| surface_after.cell_at(x, 4).unwrap().ch)
            .collect();
        assert!(bottom_row_after.contains("cmdline.txt"));

        // `:set nohide_cmdline` restores dedicated cmdline on row 4 and moves lualine to row 3
        ed.execute_ex_command("set nohide_cmdline").await;
        assert!(!ed.config.hide_cmdline);
        let mut surface_shown = Surface::new(40, 5);
        let _ = ed.render(&mut surface_shown);
        let row3_lualine: String = (0..40)
            .map(|x| surface_shown.cell_at(x, 3).unwrap().ch)
            .collect();
        assert!(row3_lualine.contains("cmdline.txt"));

        // `:set hide_cmdline` hides cmdline again and moves lualine back to row 4
        ed.execute_ex_command("set hide_cmdline").await;
        assert!(ed.config.hide_cmdline);
    }

    #[tokio::test]
    async fn e2e_unified_buffer_history_across_all_buffer_types() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("alpha.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();
        // Initialize a git repo so GitStatus buffer can open
        let _ = std::process::Command::new("git")
            .current_dir(dir.path())
            .args(["init", "-q"])
            .status();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        let file_id = ed.open_path(&file).await.unwrap();
        let oil_id = ed.open_oil(dir.path(), true).unwrap();
        let undo_id = ed.open_undotree();
        let git_id = ed.open_git_status().unwrap();

        // Open finder on top, press Alt+o -> closes finder, back on GitStatus
        ed.open_finder(PickerKind::Buffers);
        assert!(ed.finder.is_some());
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT)],
        )
        .await;
        assert!(ed.finder.is_none());
        assert_eq!(ed.active_buffer, git_id);

        // Press Alt+o from GitStatus -> UndoTree -> Oil -> File
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(ed.active_buffer, undo_id);

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(ed.active_buffer, oil_id);

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('o'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(ed.active_buffer, file_id);

        // Press Alt+i forward: File -> Oil -> UndoTree -> GitStatus
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(ed.active_buffer, oil_id);

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(ed.active_buffer, undo_id);

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('i'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(ed.active_buffer, git_id);
    }

    #[tokio::test]
    async fn e2e_dap_last_paragraph_keeps_cursor_visible() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("paras.txt");
        std::fs::write(
            &file,
            "first line\nsecond line\n\nlast para 1\nlast para 2\n",
        )
        .unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Move to last paragraph and run `dap`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            ],
        )
        .await;

        assert_eq!(ed.active().text(), "first line\nsecond line\n");
        let mut surface = Surface::new(80, 24);
        let cursor_pos = ed.render(&mut surface);
        assert!(
            cursor_pos.is_some(),
            "cursor must remain visible after dap on last paragraph"
        );
        let (line, _) = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head);
        assert!(line < ed.active().line_count());

        // Also delete the remaining paragraph with `dap` -> buffer empty, cursor still visible
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "");
        let cursor_pos2 = ed.render(&mut surface);
        assert!(
            cursor_pos2.is_some(),
            "cursor must remain visible after dap empties buffer"
        );
    }

    #[tokio::test]
    async fn e2e_zen_mode_hides_invisible_symbols() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("spaces.txt");
        std::fs::write(&file, "a b  \n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.listchars.enabled = true;
        cfg.zen.start_enabled = true;

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        assert!(ed.zen_mode);
        assert!(!ed.config.listchars.enabled);

        // In zen mode, spaces are rendered as plain ' ', not '·'
        let mut zen_surface = Surface::new(40, 10);
        ed.render(&mut zen_surface);
        let row0: String = (0..20)
            .map(|x| zen_surface.cell_at(x, 0).map(|c| c.ch).unwrap_or(' '))
            .collect();
        assert!(
            !row0.contains('·'),
            "zen mode should hide listchars: {row0:?}"
        );

        // Toggle zen mode OFF -> listchars are restored and '·' is rendered
        ed.toggle_zen_mode();
        assert!(!ed.zen_mode);
        assert!(ed.config.listchars.enabled);
        let mut non_zen_surface = Surface::new(40, 10);
        ed.render(&mut non_zen_surface);
        let row0_off: String = (0..20)
            .map(|x| non_zen_surface.cell_at(x, 0).map(|c| c.ch).unwrap_or(' '))
            .collect();
        assert!(
            row0_off.contains('·'),
            "non-zen mode should show listchars: {row0_off:?}"
        );
    }

    #[tokio::test]
    async fn e2e_jk_preserves_column_after_horizontal_motions() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("cols.txt");
        std::fs::write(
            &file,
            "alpha beta gamma\n0123456789abcdef\nshort\n0123456789abcdef\n",
        )
        .unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Press `j` at col 0 (sets sticky_col = Some(0)), then `w` (moves to col 6? actually on line 1 `0123456789abcdef` let's use line 0 -> j -> k -> w -> j)
        // Start line 0 col 0, press `j` then `k` (sticky_col becomes Some(0)), then `w` to col 6 (`beta`),
        // then `j` -> must stay at col 6, NOT snap back to col 0!
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
            ],
        )
        .await;
        let (l0, c0) = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head);
        assert_eq!((l0, c0), (0, 6));

        // Move down to line 1 -> must stay at col 6
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 6)
        );

        // Move down across shorter line ("short", len 5 -> col 4), then down again -> restores col 6!
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (3, 6)
        );

        // Move back up to line 1 -> still col 6!
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 6)
        );
    }

    #[tokio::test]
    async fn e2e_count_prefix_for_paste_operators_and_actions() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("counts.txt");
        std::fs::write(&file, "ab\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.spider.enabled = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg.clone(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Charwise `10p`: yank `a` with `yl`, then `10p` -> `a` + 10*'a' + `b\n`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "aaaaaaaaaaab\n");

        // 2. Linewise `3p`: `yy` then `3p` -> 4 total lines
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().line_count(), 4);

        // 3. `2d3w` multiplies counts (2 * 3 = 6 words, NOT 23!)
        let file2 = dir.path().join("words.txt");
        std::fs::write(&file2, "w1 w2 w3 w4 w5 w6 w7 w8\n").unwrap();
        ed.open_path(&file2).await.unwrap();
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "w7 w8\n");

        // 4. `5rx` replaces 5 characters
        let file3 = dir.path().join("rep.txt");
        std::fs::write(&file3, "abcdefg\n").unwrap();
        ed.open_path(&file3).await.unwrap();
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "xxxxxfg\n");

        // 5. `3J` joins 3 lines
        let file4 = dir.path().join("join.txt");
        std::fs::write(&file4, "one\ntwo\nthree\nfour\n").unwrap();
        ed.open_path(&file4).await.unwrap();
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "one two three\nfour\n");
    }

    #[tokio::test]
    async fn e2e_nvim_surround_add_delete_change_visual_insert_and_keybinds() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("surround.txt");
        std::fs::write(&file, "hello world\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.spider.enabled = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. `ysiw"` -> `"hello" world`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "\"hello\" world\n");

        // 2. `csj'` using custom alias `j` from surround.lua -> `'hello' world`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('\''), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "'hello' world\n");

        // 3. `cs'(` adds padded parens -> `( hello ) world`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('\''), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('('), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "( hello ) world\n");

        // 4. `ds(` removes parens AND inner padding -> `hello world`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('('), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\n");

        // 5. `yss]` surrounds entire line -> `[hello world]`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "[hello world]\n");

        // 6. `dsr` (alias `r` -> `]`) -> `hello world`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\n");

        // 7. Visual `viws"` -> `"hello" world`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "\"hello\" world\n");

        // 8. Insert `<C-g>s)` inserts `()` with cursor inside
        let file2 = dir.path().join("ins.txt");
        std::fs::write(&file2, "").unwrap();
        ed.open_path(&file2).await.unwrap();
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char(')'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "(x)");

        // 9. Verify reference `runtime/config.toml` parses cleanly with surround keybindings & aliases
        let ref_path =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/config.toml");
        let parsed = EditorConfig::from_file(&ref_path).expect("runtime/config.toml must parse");
        assert!(parsed.surround.enabled);
        assert!(parsed.surround.char_aliases().contains_key(&'j'));
    }

    #[tokio::test]
    async fn e2e_surround_change_highlights_delimiters() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("cs_hl.txt");
        std::fs::write(&file, "\"hello\" world\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.config.show_line_numbers = false;
        ed.config.show_signcolumn = false;
        ed.open_path(&file).await.unwrap();
        // Move cursor inside the quotes (onto 'h', col 1)
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)],
        )
        .await;

        // Press `cs"` — should enter SurroundChangeRepl and highlight both `"` cells (col 0 and col 6)
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('"'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(matches!(ed.pending, Pending::SurroundChangeRepl { .. }));

        let mut surface = Surface::new(80, 24);
        ed.render(&mut surface);
        assert_eq!(
            surface.cell_at(0, 0).unwrap().style,
            ed.theme.statusline_mode_visual,
            "opening quote should be highlighted during cs"
        );
        assert_eq!(
            surface.cell_at(6, 0).unwrap().style,
            ed.theme.statusline_mode_visual,
            "closing quote should be highlighted during cs"
        );
        assert_ne!(
            surface.cell_at(2, 0).unwrap().style,
            ed.theme.statusline_mode_visual,
            "inner text should not be highlighted during cs"
        );

        // Press `'` to complete the change — highlight should clear and quotes should become `'`
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('\''), KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().text(), "'hello' world\n");
        assert_eq!(ed.pending, Pending::None);
        ed.render(&mut surface);
        assert_ne!(
            surface.cell_at(0, 0).unwrap().style,
            ed.theme.statusline_mode_visual
        );
        assert_ne!(
            surface.cell_at(6, 0).unwrap().style,
            ed.theme.statusline_mode_visual
        );

        // Press `cs)` when there are no parentheses — should exit immediately to Pending::None
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char(')'), KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.pending, Pending::None);
    }

    #[tokio::test]
    async fn e2e_hop_works_with_default_config_and_surround_enabled() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("hop_default.txt");
        std::fs::write(&file, "alpha beta gamma\ndelta epsilon\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        assert!(cfg.hop.enabled);
        assert!(cfg.surround.enabled);

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // `sd` in Normal mode must activate hop word hints (not be shadowed by SurroundVisual)
        send_keys(&mut ed, &[key('s'), key('d')]).await;
        assert!(
            ed.hop.is_some(),
            "sd should start hop word session with default config"
        );
        let label = ed
            .hop
            .as_ref()
            .unwrap()
            .targets
            .iter()
            .find(|t| t.line == 1 && t.col == 6)
            .expect("epsilon should have a hop target")
            .label
            .clone();
        for ch in label.chars() {
            send_keys(&mut ed, &[key(ch)]).await;
        }
        assert!(ed.hop.is_none());
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 6)
        );

        // `sf` in Normal mode must enter HopChar1
        send_keys(&mut ed, &[key('s'), key('f')]).await;
        assert_eq!(ed.pending, Pending::HopChar1 { for_visual: false });
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // `sl` in Normal mode must activate hop line hints
        send_keys(&mut ed, &[key('s'), key('l')]).await;
        assert!(ed.hop.is_some(), "sl should start hop line session");
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // `s` in Visual mode must still trigger surround visual (`viws"`)
        send_keys(&mut ed, &[key('v'), key('i'), key('w'), key('s'), key('"')]).await;
        assert!(ed.active().text().contains("\"epsilon\""));
    }

    #[tokio::test]
    async fn e2e_window_splits_undotree_left_and_fugitive_top() {
        let dir = tempdir().unwrap();
        let file_a = dir.path().join("a.txt");
        let file_b = dir.path().join("b.txt");
        std::fs::write(&file_a, "alpha\n").unwrap();
        std::fs::write(&file_b, "beta\n").unwrap();

        // Initialize a tiny git repo so Fugitive works
        let _ = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let id_a = ed.open_path(&file_a).await.unwrap();
        let mut surf = Surface::new(100, 30);
        ed.render(&mut surf);

        // 1. `<C-w>v` creates a vertical split and focuses the new right pane
        send_keys(&mut ed, &[ctrl('w'), key('v')]).await;
        assert_eq!(ed.windows.window_count(), 2);
        let id_b = ed.open_path(&file_b).await.unwrap();
        assert_eq!(ed.active_buffer, id_b);
        ed.render(&mut surf);

        // `gh` focuses left pane (id_a); `gl` focuses right pane (id_b)
        send_keys(&mut ed, &[key('g'), key('h')]).await;
        assert_eq!(ed.active_buffer, id_a);
        send_keys(&mut ed, &[key('g'), key('l')]).await;
        assert_eq!(ed.active_buffer, id_b);

        // `:q` closes the active split without quitting the editor
        ed.execute_ex_command("q").await;
        assert!(!ed.should_quit);
        assert_eq!(ed.windows.window_count(), 1);
        assert_eq!(ed.active_buffer, id_a);

        // 2. `<leader>u` opens Undotree in a vertical split on the left
        send_keys(&mut ed, &[key(' '), key('u')]).await;
        assert_eq!(ed.windows.window_count(), 2);
        assert!(matches!(ed.active().kind, BufferKind::UndoTree { .. }));
        let (rects, seps) = ed.windows.layout(Rect::new(0, 0, 100, 29));
        assert_eq!(seps.len(), 1);
        assert!(seps[0].vertical, "Undotree split must be vertical");
        let undo_rect = rects
            .iter()
            .find(|&&(id, _)| id == ed.windows.active)
            .unwrap()
            .1;
        assert_eq!(undo_rect.x, 0, "Undotree must open on the left");

        // Pressing `<leader>u` again toggles Undotree split closed
        send_keys(&mut ed, &[key(' '), key('u')]).await;
        assert_eq!(ed.windows.window_count(), 1);
        assert_eq!(ed.active_buffer, id_a);

        // 3. `<leader>gg` opens Git Fugitive in a horizontal split on top (45-50% height)
        send_keys(&mut ed, &[key(' '), key('g'), key('g')]).await;
        assert_eq!(ed.windows.window_count(), 2);
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));
        let (rects, seps) = ed.windows.layout(Rect::new(0, 0, 100, 40));
        assert_eq!(seps.len(), 1);
        assert!(!seps[0].vertical, "Fugitive split must be horizontal");
        let git_rect = rects
            .iter()
            .find(|&&(id, _)| id == ed.windows.active)
            .unwrap()
            .1;
        assert_eq!(git_rect.y, 0, "Fugitive must open on top");
        assert!(
            (18..=20).contains(&git_rect.height),
            "Fugitive split should be ~45-50% of screen height (got {} of 40)",
            git_rect.height
        );

        // `gj` moves focus down to the file buffer; `<leader><CR>` (`:only`) closes other splits
        ed.render(&mut surf);
        send_keys(&mut ed, &[key('g'), key('j')]).await;
        assert_eq!(ed.active_buffer, id_a);
        send_keys(
            &mut ed,
            &[key(' '), KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.windows.window_count(), 1);
        assert_eq!(ed.active_buffer, id_a);
    }

    #[tokio::test]
    async fn e2e_which_key_updates_live_as_keys_are_typed() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("wk.txt");
        std::fs::write(&file, "hello world\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let mut surf = Surface::new(100, 30);

        // No pending keys -> no which-key popup
        assert!(ed.active_which_key().is_none());
        assert_eq!(ed.config.which_key.delay_ms, 200);

        // Type `<leader>` -> hidden immediately because of default 200ms open delay
        send_keys(&mut ed, &[key(' ')]).await;
        assert!(
            ed.active_which_key().is_none(),
            "which-key should wait for delay_ms before opening"
        );
        assert!(ed.pending_since.is_some());

        // Once delay_ms has elapsed -> shows top-level leader guide with +Git, +Search, Oil, Undotree
        ed.pending_since = Some(std::time::Instant::now() - std::time::Duration::from_millis(250));
        let wk1 = ed
            .active_which_key()
            .expect("leader should show which-key after delay");
        assert!(wk1.title.contains("<leader>"));
        assert!(
            wk1.items
                .iter()
                .any(|i| i.key == "g" && i.is_group && i.desc == "+Git")
        );
        assert!(
            wk1.items
                .iter()
                .any(|i| i.key == "s" && i.is_group && i.desc == "+Search")
        );
        assert!(wk1.items.iter().any(|i| i.key == "u"));

        // Render and verify rounded border popup is drawn in bottom-right (Helix preset)
        ed.render(&mut surf);
        let has_rounded_corner =
            (50..100).any(|x| (0..29).any(|y| surf.cell_at(x, y).is_some_and(|c| c.ch == '╭')));
        assert!(
            has_rounded_corner,
            "Helix preset should draw rounded box in bottom-right"
        );

        // Type `g` next -> live updates to `<leader>g · +Git` without re-delaying
        send_keys(&mut ed, &[key('g')]).await;
        let wk2 = ed
            .active_which_key()
            .expect("leader+g should show Git guide");
        assert!(wk2.title.contains("+Git"));
        assert!(
            wk2.items
                .iter()
                .any(|i| i.key == "g" && i.desc.contains("Fugitive"))
        );

        // Pressing Esc dismisses pending sequence and hides which-key (resets delay timer)
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.active_which_key().is_none());
        assert!(ed.pending_since.is_none());

        // `<C-w>` waits for delay, then shows Window guide
        send_keys(&mut ed, &[ctrl('w')]).await;
        assert!(ed.active_which_key().is_none());
        ed.pending_since = Some(std::time::Instant::now() - std::time::Duration::from_millis(250));
        let wk_win = ed
            .active_which_key()
            .expect("<C-w> should show Window guide after delay");
        assert!(wk_win.title.contains("+Window"));
        assert!(
            wk_win
                .items
                .iter()
                .any(|i| i.key == "v" && i.desc.contains("vertical"))
        );
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.active_which_key().is_none());
    }

    #[tokio::test]
    async fn e2e_system_clipboard_unnamedplus_and_explicit_register() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("clip.txt");
        std::fs::write(&file, "hello world\nsecond line\n").unwrap();

        let shared_clip = Arc::new(MemoryClipboard::new(Some("EXTERNAL")));
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        assert!(
            cfg.uses_system_clipboard(),
            "default config should use system clipboard"
        );

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.clipboard = shared_clip.clone();
        ed.open_path(&file).await.unwrap();

        // 1. Plain `p` pastes directly from the external OS clipboard!
        send_keys(&mut ed, &[key('p')]).await;
        assert!(ed.active().text().starts_with("hEXTERNALello world"));

        // 2. Plain `yy` writes directly to the OS clipboard!
        send_keys(&mut ed, &[key('y'), key('y')]).await;
        assert_eq!(shared_clip.get().as_deref(), Some("hEXTERNALello world\n"));

        // 3. With `clipboard = "none"`, plain `y`/`p` stay internal while `"+y`/`"+p` use OS clipboard
        ed.execute_ex_command("set clipboard=none").await;
        assert!(!ed.config.uses_system_clipboard());
        shared_clip.set("FROM_BROWSER");

        // Plain `p` pastes the internal unnamed register, NOT "FROM_BROWSER"
        send_keys(&mut ed, &[key('p')]).await;
        assert!(!ed.active().text().contains("FROM_BROWSER"));

        // Explicit `"+p` pastes "FROM_BROWSER" from the OS clipboard
        send_keys(&mut ed, &[key('"'), key('+'), key('p')]).await;
        assert!(ed.active().text().contains("FROM_BROWSER"));
    }

    #[tokio::test]
    async fn e2e_splits_do_not_flicker_across_consecutive_frames() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("flicker.rs");
        let content: String = (0..100)
            .map(|i| format!("pub fn compute_{i}(x: usize, y: usize) -> usize {{ x + y + {i} }}\n"))
            .collect();
        std::fs::write(&file, content).unwrap();
        let _ = std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Fugitive top horizontal split on a 30x80 terminal (top split height = 10, scrolloff = 8)
        let mut surf = Surface::new(80, 30);
        let mut sink = Vec::new();
        send_keys(&mut ed, &[key(' '), key('g'), key('g')]).await;
        ed.render(&mut surf);
        assert!(surf.flush(&mut sink).unwrap());
        for frame in 0..5 {
            sink.clear();
            ed.render(&mut surf);
            assert!(
                !surf.flush(&mut sink).unwrap(),
                "Fugitive horizontal split flickered on idle frame {frame}"
            );
        }

        // 2. Vertical split with wrapped lines and cursor scrolled down
        send_keys(&mut ed, &[key(' '), key('g'), key('g')]).await;
        send_keys(&mut ed, &[ctrl('w'), key('v')]).await;
        send_keys(&mut ed, &[key('2'), key('0'), key('j')]).await;
        ed.render(&mut surf);
        let _ = surf.flush(&mut sink).unwrap();
        for frame in 0..5 {
            sink.clear();
            ed.render(&mut surf);
            assert!(
                !surf.flush(&mut sink).unwrap(),
                "Vertical split flickered on idle frame {frame}"
            );
        }

        // 3. Horizontal split on odd-height terminal (31 rows -> uneven split heights 14 & 15)
        let mut surf31 = Surface::new(80, 31);
        send_keys(&mut ed, &[ctrl('w'), key('o'), ctrl('w'), key('s')]).await;
        send_keys(&mut ed, &[key('1'), key('0'), key('j')]).await;
        ed.render(&mut surf31);
        let _ = surf31.flush(&mut sink).unwrap();
        for frame in 0..5 {
            sink.clear();
            ed.render(&mut surf31);
            assert!(
                !surf31.flush(&mut sink).unwrap(),
                "Horizontal split flickered on idle frame {frame}"
            );
        }
    }

    #[tokio::test]
    async fn e2e_vim_join_lines_normal_visual_and_gj() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        let shift_j = KeyEvent::new(KeyCode::Char('J'), KeyModifiers::SHIFT);

        // 1. Normal `J`: strips leading whitespace on joined line, places cursor on space
        let f1 = dir.path().join("j1.txt");
        std::fs::write(&f1, "hello\n    world\n").unwrap();
        ed.open_path(&f1).await.unwrap();
        send_keys(&mut ed, &[shift_j]).await;
        assert_eq!(ed.active().text(), "hello world\n");
        assert_eq!(ed.active().cursors.primary().head, 5); // on the inserted space

        // 2. `J` on last real line is a no-op (never eats trailing newline!)
        send_keys(&mut ed, &[shift_j]).await;
        assert_eq!(ed.active().text(), "hello world\n");

        // 3. Edge cases: empty line, trailing whitespace, empty next line, `)` rule
        let f2 = dir.path().join("j2.txt");
        std::fs::write(&f2, "\nfoo\nbar \n  baz\nfn(\n  )\nqux\n\n").unwrap();
        ed.open_path(&f2).await.unwrap();
        // "" + "foo" -> "foo" (no leading space)
        send_keys(&mut ed, &[shift_j]).await;
        assert!(ed.active().text().starts_with("foo\n"));
        // "bar " + "  baz" -> "bar baz" (no double space)
        send_keys(&mut ed, &[key('j'), shift_j]).await;
        assert!(ed.active().text().contains("bar baz\n"));
        // "fn(" + "  )" -> "fn()" (no space before ')')
        send_keys(&mut ed, &[key('j'), shift_j]).await;
        assert!(ed.active().text().contains("fn()\n"));
        // "qux" + "" -> "qux" (no trailing space)
        send_keys(&mut ed, &[key('j'), shift_j]).await;
        assert!(ed.active().text().ends_with("qux\n"));

        // 4. `3J` is ONE atomic undo step and `.` repeats it
        let f3 = dir.path().join("j3.txt");
        std::fs::write(&f3, "a\nb\nc\nd\ne\nf\n").unwrap();
        ed.open_path(&f3).await.unwrap();
        send_keys(&mut ed, &[key('3'), shift_j]).await;
        assert_eq!(ed.active().text(), "a b c\nd\ne\nf\n");
        // Single `u` restores all 3 lines atomically
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "a\nb\nc\nd\ne\nf\n");
        // Dot-repeat `.` re-runs `3J`
        send_keys(&mut ed, &[key('.')]).await;
        assert_eq!(ed.active().text(), "a b c\nd\ne\nf\n");

        // 5. `gJ` joins without modifying whitespace or inserting spaces
        let f4 = dir.path().join("j4.txt");
        std::fs::write(&f4, "foo\n  bar\n").unwrap();
        ed.open_path(&f4).await.unwrap();
        send_keys(&mut ed, &[key('g'), shift_j]).await;
        assert_eq!(ed.active().text(), "foo  bar\n");

        // 6. Visual `J` joins all selected lines and returns to Normal mode
        let f5 = dir.path().join("j5.txt");
        std::fs::write(&f5, "one\n  two\n  three\nfour\n").unwrap();
        ed.open_path(&f5).await.unwrap();
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
                key('j'),
                key('j'),
                shift_j,
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "one two three\nfour\n");

        // 7. Visual `gJ` joins selected lines without adding/stripping spaces
        let f6 = dir.path().join("j6.txt");
        std::fs::write(&f6, "x\n  y\nz\n").unwrap();
        ed.open_path(&f6).await.unwrap();
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
                key('j'),
                key('g'),
                shift_j,
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "x  y\nz\n");
    }

    #[tokio::test]
    async fn e2e_lsp_diagnostics_clear_on_save_and_undo() {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let dir = tempdir().unwrap();
        let file = dir.path().join("lib.rs");
        std::fs::write(&file, "fn main() {}\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        // Open via relative `./lib.rs` to also exercise path normalization
        ed.open_path("./lib.rs").await.unwrap();

        // Wire an in-process mock LSP server that checks whether the saved document contains "ERR".
        let (client_io, server_io) = tokio::io::duplex(16384);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);

        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            let mut latest_text = String::new();
            let mut latest_ver: i64 = 0;

            async fn read_msg<R: tokio::io::AsyncRead + Unpin>(
                r: &mut BufReader<R>,
            ) -> Option<serde_json::Value> {
                let mut len = None;
                let mut line = String::new();
                loop {
                    line.clear();
                    if r.read_line(&mut line).await.ok()? == 0 {
                        return None;
                    }
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                        len = rest.trim().parse::<usize>().ok();
                    }
                }
                let mut buf = vec![0u8; len?];
                r.read_exact(&mut buf).await.ok()?;
                serde_json::from_slice(&buf).ok()
            }

            while let Some(msg) = read_msg(&mut reader).await {
                let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or("");
                let id = msg.get("id").and_then(|v| v.as_i64());
                match method {
                    "initialize" => {
                        let resp = serde_json::json!({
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
                    "textDocument/didOpen" => {
                        latest_text = msg["params"]["textDocument"]["text"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        latest_ver = msg["params"]["textDocument"]["version"]
                            .as_i64()
                            .unwrap_or(0);
                    }
                    "textDocument/didChange" => {
                        latest_text = msg["params"]["contentChanges"][0]["text"]
                            .as_str()
                            .unwrap_or("")
                            .to_string();
                        latest_ver = msg["params"]["textDocument"]["version"]
                            .as_i64()
                            .unwrap_or(0);
                    }
                    "textDocument/didSave" => {
                        let uri = msg["params"]["textDocument"]["uri"].as_str().unwrap();
                        let text = msg["params"]
                            .get("text")
                            .and_then(|v| v.as_str())
                            .unwrap_or(&latest_text);
                        let diags = if text.contains("ERR") {
                            serde_json::json!([{
                                "range": { "start": { "line": 0, "character": 0 }, "end": { "line": 0, "character": 3 } },
                                "severity": 1,
                                "message": "syntax error: ERR"
                            }])
                        } else {
                            serde_json::json!([])
                        };
                        let notif = serde_json::json!({
                            "jsonrpc": "2.0",
                            "method": "textDocument/publishDiagnostics",
                            "params": {
                                "uri": uri,
                                "version": latest_ver,
                                "diagnostics": diags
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

        let client = Arc::new(LspClient::from_streams(
            "rust",
            c_write,
            c_read,
            ed.lsp_events_tx.clone(),
        ));
        client.initialize(dir.path()).await.unwrap();
        let _ = ed.lsp_events_tx.send(LspEvent::ClientReady {
            language: "rust".into(),
            client,
        });
        ed.poll_lsp_events();

        // 1. Introduce an error and save -> server reports 1 error diagnostic
        send_keys(
            &mut ed,
            &[
                key('i'),
                key('E'),
                key('R'),
                key('R'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        ed.execute_ex_command("w").await;
        for _ in 0..40 {
            ed.poll_lsp_events();
            if !ed.active().diagnostics.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert_eq!(ed.active().diagnostics.len(), 1);
        assert_eq!(ed.active().diagnostics[0].message, "syntax error: ERR");

        // 2. Fix the error via `u` (undo) and save -> resync_after_undo must send didChange,
        //    and didSave must clear diagnostics to empty!
        send_keys(&mut ed, &[key('u')]).await;
        ed.execute_ex_command("w").await;
        for _ in 0..40 {
            ed.poll_lsp_events();
            if ed.active().diagnostics.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(
            ed.active().diagnostics.is_empty(),
            "diagnostics should be cleared after fixing via undo and saving"
        );

        // 3. Stale versioned diagnostic from an older buffer version must be ignored
        let stale_ver = (ed.active().version as i64) - 1;
        let _ = ed.lsp_events_tx.send(LspEvent::Diagnostics {
            path: file.clone(),
            version: Some(stale_ver),
            diagnostics: vec![vee_core::Diagnostic {
                line: 0,
                col: 0,
                end_line: 0,
                end_col: 3,
                severity: DiagnosticSeverity::Error,
                message: "stale error".into(),
                source: None,
                code: None,
            }],
        });
        ed.poll_lsp_events();
        assert!(
            ed.active().diagnostics.is_empty(),
            "stale versioned diagnostics must not overwrite newer buffer state"
        );
    }

    #[tokio::test]
    async fn e2e_persistent_compressed_undo_history_across_restarts() {
        let dir = tempdir().unwrap();
        let undo_dir = dir.path().join("undo-store");
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "initial\n").unwrap();

        let make_cfg = || {
            let mut cfg = EditorConfig::default();
            cfg.enable_lsp = false;
            cfg.undofile = true;
            cfg.undodir = Some(undo_dir.clone());
            cfg
        };

        // Session 1: make edits, fork a branch, and save
        {
            let mut ed = Editor::new(
                dir.path().to_path_buf(),
                make_cfg(),
                LanguagesConfig::default(),
                false,
            );
            ed.open_path(&file).await.unwrap();
            let esc_k = KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE);

            // Edit 1: prepend "A"
            send_keys(&mut ed, &[key('i'), key('A'), esc_k]).await;
            assert_eq!(ed.active().text(), "Ainitial\n");

            // Undo back to "initial\n" and fork Edit 2: prepend "B"
            send_keys(&mut ed, &[key('u')]).await;
            assert_eq!(ed.active().text(), "initial\n");
            send_keys(&mut ed, &[key('i'), key('B'), esc_k]).await;
            assert_eq!(ed.active().text(), "Binitial\n");

            ed.execute_ex_command("w").await;
        }

        // Verify compressed undo file was created on disk
        let undo_path = vee_core::undo_file_path_for(&undo_dir, &file);
        assert!(undo_path.exists(), "compressed undo file should exist");

        // Session 2: reopen in a brand new Editor instance -> full branching history is preserved!
        {
            let mut ed = Editor::new(
                dir.path().to_path_buf(),
                make_cfg(),
                LanguagesConfig::default(),
                false,
            );
            ed.open_path(&file).await.unwrap();
            assert_eq!(ed.active().text(), "Binitial\n");
            assert!(!ed.active().dirty);

            // `u` undoes Edit 2 back to "initial\n"
            send_keys(&mut ed, &[key('u')]).await;
            assert_eq!(ed.active().text(), "initial\n");
            assert!(ed.active().dirty);

            // `g+` traverses across the saved branch from Session 1!
            send_keys(&mut ed, &[key('g'), key('+')]).await;
            assert_eq!(ed.active().text(), "Ainitial\n");
            send_keys(&mut ed, &[key('g'), key('+')]).await;
            assert_eq!(ed.active().text(), "Binitial\n");
            assert!(!ed.active().dirty);
        }

        // Session 3: external modification invalidates persisted undo history safely
        std::fs::write(&file, "externally modified\n").unwrap();
        {
            let mut ed = Editor::new(
                dir.path().to_path_buf(),
                make_cfg(),
                LanguagesConfig::default(),
                false,
            );
            ed.open_path(&file).await.unwrap();
            assert_eq!(ed.active().text(), "externally modified\n");
            assert_eq!(ed.active().undo_tree.nodes().len(), 1);
            send_keys(&mut ed, &[key('u')]).await;
            assert_eq!(ed.active().text(), "externally modified\n");
        }
    }

    #[tokio::test]
    async fn e2e_format_on_save_and_per_language_config() {
        let dir = tempdir().unwrap();
        let file_py = dir.path().join("demo.py");
        std::fs::write(&file_py, "hello world\n").unwrap();
        let file_rs = dir.path().join("skip.rs");
        std::fs::write(&file_rs, "fn main() {}\n").unwrap();

        let toml_cfg = r#"
[editor]
enable_lsp = false
undofile = false

[format]
on_save = true
lsp_fallback = false

[format.formatters.python]
command = "tr"
args = ["a-z", "A-Z"]

[format.formatters.rust]
command = "tr"
args = ["a-z", "A-Z"]
on_save = false
"#;
        let cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        // 1. Python has format_on_save enabled -> `:w` writes immediately & formats asynchronously
        ed.open_path(&file_py).await.unwrap();
        let py_id = ed.active_buffer;
        ed.execute_ex_command("w").await;
        ed.flush_pending_format(py_id).await;
        assert_eq!(ed.active().text(), "HELLO WORLD\n");
        assert_eq!(std::fs::read_to_string(&file_py).unwrap(), "HELLO WORLD\n");
        assert!(!ed.active().dirty);

        // Formatting is a single undoable transaction
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello world\n");

        // 2. Rust has `on_save = false` -> `:w` does NOT format, but manual `:Format` DOES
        ed.open_path(&file_rs).await.unwrap();
        let rs_id = ed.active_buffer;
        ed.execute_ex_command("w").await;
        assert!(!ed.has_pending_async_work());
        assert_eq!(ed.active().text(), "fn main() {}\n");
        ed.execute_ex_command("Format").await;
        ed.flush_pending_format(rs_id).await;
        assert_eq!(ed.active().text(), "FN MAIN() {}\n");

        // 3. `:set noformat_on_save` disables save formatting globally
        ed.open_path(&file_py).await.unwrap();
        std::fs::write(&file_py, "lower again\n").unwrap();
        ed.reload_buffer(ed.active_buffer, true);
        ed.execute_ex_command("set noformat_on_save").await;
        ed.execute_ex_command("w").await;
        assert!(!ed.has_pending_async_work());
        assert_eq!(ed.active().text(), "lower again\n");
    }

    #[tokio::test]
    async fn e2e_async_format_keeps_buffer_responsive_and_guards_stale_edits() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("slow.py");
        std::fs::write(&file, "hello world\nsecond line\n").unwrap();

        let toml_cfg = r#"
[editor]
enable_lsp = false
undofile = false

[format]
on_save = true
lsp_fallback = false

[format.formatters.python]
command = "sh"
args = ["-c", "sleep 0.12 && tr a-z A-Z"]
"#;
        let cfg = EditorConfig::from_toml_str(toml_cfg).unwrap();
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let id = ed.active_buffer;

        // 1. `:w` returns immediately (< 50ms) even though the formatter sleeps 120ms!
        let t0 = std::time::Instant::now();
        ed.execute_ex_command("w").await;
        let save_elapsed = t0.elapsed();
        assert!(
            save_elapsed < std::time::Duration::from_millis(60),
            "save blocked on formatter: {save_elapsed:?}"
        );
        assert!(ed.has_pending_async_work());

        // 2. While formatting is in flight, the buffer is 100% responsive to cursor movement!
        send_keys(&mut ed, &[key('l'), key('l'), key('j')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 2)
        );
        assert_eq!(ed.active().text(), "hello world\nsecond line\n");

        // Wait for async format_after_save to finish and apply via poll_lsp_events
        ed.flush_pending_format(id).await;
        assert_eq!(ed.active().text(), "HELLO WORLD\nSECOND LINE\n");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "HELLO WORLD\nSECOND LINE\n"
        );
        assert!(!ed.active().dirty);

        // 3. Stale-edit guard: trigger `:Format`, then edit the buffer BEFORE formatter finishes
        std::fs::write(&file, "hello again\n").unwrap();
        ed.reload_buffer(id, true);
        let t1 = std::time::Instant::now();
        ed.execute_ex_command("Format").await;
        assert!(t1.elapsed() < std::time::Duration::from_millis(60));
        assert!(ed.has_pending_async_work());

        // User edits buffer while formatter is running (`iX<Esc>`)
        send_keys(
            &mut ed,
            &[
                key('i'),
                key('X'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "Xhello again\n");

        // When the stale format finishes, it MUST NOT clobber the user's new edit!
        ed.flush_pending_format(id).await;
        assert_eq!(ed.active().text(), "Xhello again\n");
    }

    #[tokio::test]
    async fn e2e_grapple_quick_list_per_branch_and_menu() {
        let dir = tempdir().unwrap();
        let repo = dir.path().join("repo");
        let grapple_dir = dir.path().join("grapple-store");
        std::fs::create_dir_all(&repo).unwrap();

        let git = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .args(args)
                .current_dir(&repo)
                .env("GIT_AUTHOR_NAME", "Test")
                .env("GIT_AUTHOR_EMAIL", "test@example.com")
                .env("GIT_COMMITTER_NAME", "Test")
                .env("GIT_COMMITTER_EMAIL", "test@example.com")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {:?} failed", args);
        };

        git(&["init", "-b", "main"]);
        let f1 = repo.join("one.txt");
        let f2 = repo.join("two.txt");
        let f3 = repo.join("three.txt");
        std::fs::write(&f1, "line1\nline2\nline3\n").unwrap();
        std::fs::write(&f2, "two-a\ntwo-b\n").unwrap();
        std::fs::write(&f3, "three-a\n").unwrap();
        git(&["add", "."]);
        git(&["commit", "-m", "initial"]);

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.undofile = false;
        cfg.grapple.save_path = Some(grapple_dir.clone());

        let mut ed = Editor::new(repo.clone(), cfg.clone(), LanguagesConfig::default(), false);

        // 1. Tag one.txt on line 2 via `<leader>ha`
        ed.open_path(&f1).await.unwrap();
        send_keys(&mut ed, &[key('j'), key(' '), key('h'), key('a')]).await;
        assert!(ed.status_message.contains("tagged one.txt"));

        // 2. Tag two.txt via `<leader>ha`
        ed.open_path(&f2).await.unwrap();
        send_keys(&mut ed, &[key(' '), key('h'), key('a')]).await;
        assert!(ed.status_message.contains("tagged two.txt"));

        // 3. Cycle tags with `]h` and `[h` (restores line 2 cursor on one.txt!)
        send_keys(&mut ed, &[key(']'), key('h')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(f1.as_path()));
        let (line, _) = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head);
        assert_eq!(line, 1, "should restore saved 0-based line 1 cursor");

        send_keys(&mut ed, &[key('['), key('h')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(f2.as_path()));

        // 4. Open Grapple menu with `<leader><leader>`, verify overlay renders, quick-select `1`
        send_keys(&mut ed, &[key(' '), key(' ')]).await;
        assert!(ed.grapple_menu.is_some());
        assert!(matches!(ed.overlay, Some(Overlay::Grapple { .. })));
        let mut surf = Surface::new(100, 30);
        ed.render(&mut surf);

        // Quick-select `1` jumps to one.txt and closes the menu
        send_keys(&mut ed, &[key('1')]).await;
        assert!(ed.grapple_menu.is_none());
        assert_eq!(ed.active().kind.file_path(), Some(f1.as_path()));

        // 5. Switch git branch to `feature` -> separate empty quick list!
        git(&["checkout", "-b", "feature"]);
        ed.open_path(&f3).await.unwrap();
        ed.execute_ex_command("Grapple toggle").await;
        assert!(ed.status_message.contains("[feature]"));
        assert!(ed.status_message.contains("1 total"));

        // 6. Switch back to `main` in a fresh Editor -> main's 2 tags are still persisted!
        git(&["checkout", "main"]);
        let mut ed2 = Editor::new(repo.clone(), cfg, LanguagesConfig::default(), false);
        ed2.execute_ex_command("Grapple select 2").await;
        assert_eq!(
            std::fs::canonicalize(ed2.active().kind.file_path().unwrap()).unwrap(),
            std::fs::canonicalize(&f2).unwrap()
        );
    }

    #[tokio::test]
    async fn e2e_cursor_always_visible_across_buffer_edits() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("edit.txt");
        // Deliberately start with an empty file (no trailing newline)
        std::fs::write(&file, "").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let mut surface = Surface::new(80, 24);

        async fn press_and_assert_cursor(
            ed: &mut Editor,
            surface: &mut Surface,
            keys: &[KeyEvent],
            ctx: &str,
        ) {
            for &k in keys {
                ed.handle_key(k).await;
                let pos = ed.render(surface);
                assert!(
                    pos.is_some(),
                    "cursor disappeared during `{ctx}` after key {k:?} (mode={:?}, head={}, text={:?})",
                    ed.mode,
                    ed.active().cursors.primary().head,
                    ed.active().text(),
                );
            }
        }

        // 1. Insert mode Enter / Backspace / Esc on empty buffer & EOF without trailing newline
        press_and_assert_cursor(
            &mut ed,
            &mut surface,
            &[
                KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('f'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('b'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
                // Backspace all chars of last line -> buffer becomes "foo\n" with cursor at EOF
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
            "insert enter/bs/esc",
        )
        .await;

        // 2. `o` on last line without trailing newline + Esc
        std::fs::write(&file, "alpha").unwrap();
        ed.execute_ex_command("e!").await; // reload external rewrite (buffer may be dirty)
        press_and_assert_cursor(
            &mut ed,
            &mut surface,
            &[
                KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
            "open line below without trailing newline",
        )
        .await;

        // 3. `cc`, `S`, `cap`, undo, redo on last line
        std::fs::write(&file, "first\n\nlast line").unwrap();
        ed.execute_ex_command("e!").await;
        press_and_assert_cursor(
            &mut ed,
            &mut surface,
            &[
                KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
            "cc/undo/redo/cap on last line",
        )
        .await;

        // 4. Replace mode to EOL + Esc
        std::fs::write(&file, "ab\n").unwrap();
        ed.execute_ex_command("e!").await;
        press_and_assert_cursor(
            &mut ed,
            &mut surface,
            &[
                KeyEvent::new(KeyCode::Char('R'), KeyModifiers::SHIFT),
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('y'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
            "replace mode to eol",
        )
        .await;

        // 5. Substitute removing last line content
        std::fs::write(&file, "keep\ndrop\n").unwrap();
        ed.execute_ex_command("e!").await;
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT)],
        )
        .await;
        ed.execute_ex_command("%s/drop//g").await;
        assert!(
            ed.render(&mut surface).is_some(),
            "cursor must remain visible after :%s"
        );

        // 6. CRLF file editing
        std::fs::write(&file, "one\r\ntwo\r\n").unwrap();
        ed.execute_ex_command("e!").await;
        press_and_assert_cursor(
            &mut ed,
            &mut surface,
            &[
                KeyEvent::new(KeyCode::Char('$'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            ],
            "crlf edits",
        )
        .await;
    }

    #[tokio::test]
    async fn e2e_cursor_always_visible_with_word_boundary_wrap() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("wrap.txt");
        // 4 lines with words that wrap onto extra visual rows at word boundaries
        std::fs::write(
            &file,
            "short1\nshort2\nabcdefghij 123456789012345 1234567890\nabcdefghij 123456789012345 1234567890\n",
        )
        .unwrap();

        let mut cfg = EditorConfig::default();
        cfg.wrap = true;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Small viewport (26 cols -> ~20 text cols, 8 rows -> 6 text rows)
        let mut surface = Surface::new(26, 8);
        assert!(ed.render(&mut surface).is_some());

        // Move to bottom line, append long words at EOL so word-boundary wrapping pushes past text_h
        let keys = [
            KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char('A'), KeyModifiers::SHIFT),
            KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('w'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('o'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('d'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('3'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('4'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('6'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('8'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('9'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
        ];
        for k in keys {
            ed.handle_key(k).await;
            assert!(
                ed.render(&mut surface).is_some(),
                "cursor disappeared under word-boundary wrap after {k:?}"
            );
        }
    }

    #[tokio::test]
    async fn e2e_fugitive_custom_keybindings_templates_and_git_alias_passthrough() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();
        // Configure repo-local custom aliases (just like user's ~/.gitconfig)
        vee_git::run_git(
            root,
            &[
                "config",
                "alias.auto-commit",
                "!f() { echo \"auto-commit-ran:$1\"; }; f",
            ],
        )
        .unwrap();
        vee_git::run_git(
            root,
            &["config", "alias.stack", "!echo \"main\nfeature/demo\""],
        )
        .unwrap();
        vee_git::run_git(
            root,
            &["config", "alias.echo-info", "!f() { echo \"$1@$2\"; }; f"],
        )
        .unwrap();

        std::fs::write(root.join("a.txt"), "hello\n").unwrap();
        vee_git::run_git(root, &["add", "a.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "initial commit"]).unwrap();
        vee_git::run_git(root, &["branch", "feature/demo"]).unwrap();
        let head_short = vee_git::run_git(root, &["rev-parse", "--short", "HEAD"])
            .unwrap()
            .trim()
            .to_string();

        let toml_cfg = r#"
            [keys.fugitive]
            X = "prompt:Git reset <commit>^"
            rI = ":Git echo-info <commit> <branch>"
        "#;
        let cfg: EditorConfig = toml::from_str(toml_cfg).unwrap();
        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);

        // Open Fugitive status buffer
        ed.execute_ex_command("Git").await;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

        // Move cursor onto the Recent commit line containing `head_short`
        let commit_line = ed
            .git_status_views
            .get(&ed.active_buffer)
            .unwrap()
            .1
            .iter()
            .position(|li| li.commit_hash().is_some())
            .expect("expected a commit line in Fugitive status");
        let ch = ed.active().rope.line_to_char(commit_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));

        // 1. Press `X` -> pastes `Git reset <commit>^` into Ex command line
        ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
            .await;
        assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
        assert_eq!(ed.cmd_input, format!("Git reset {head_short}^"));

        // Escape back to normal mode
        ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.mode, Mode::Normal);

        // 2. Press `rI` -> immediately executes `:Git echo-info <commit> <branch>`
        ed.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::NONE))
            .await;
        ed.handle_key(KeyEvent::new(KeyCode::Char('I'), KeyModifiers::SHIFT))
            .await;
        ed.wait_for_git_jobs().await;
        let echo_out = ed
            .buffers
            .values()
            .find(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
            .map(|b| b.text())
            .unwrap_or_default();
        assert!(
            echo_out.contains(&format!("{head_short}@main")),
            "expected echo-info output, got {echo_out:?}"
        );

        // 3. `:Git ` auto-suggestions include custom aliases (`auto-commit`, `stack`)
        ed.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE))
            .await;
        for c in "Git auto".chars() {
            ed.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
                .await;
        }
        assert!(
            ed.cmd_suggestions
                .iter()
                .any(|s| s.label == "auto-commit" && s.kind == "alias"),
            "expected auto-commit alias in suggestions, got {:?}",
            ed.cmd_suggestions
        );

        // Render suggestions popup after delay elapses and verify it shows `auto-commit`
        ed.cmd_suggestions_ready_at =
            Some(std::time::Instant::now() - std::time::Duration::from_millis(1));
        let mut surface = Surface::new(100, 24);
        ed.render(&mut surface);
        let rendered: String = (0..24)
            .map(|y| {
                (0..100)
                    .map(|x| surface.cell_at(x, y).unwrap().ch)
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("auto-commit"));

        // Press `<Tab>` to complete `auto-commit`, add quoted message, press `<Enter>`
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.cmd_input, "Git auto-commit");
        for c in " \"ship it\"".chars() {
            ed.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
                .await;
        }
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        ed.wait_for_git_jobs().await;
        let out_text = ed
            .buffers
            .values()
            .find(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
            .map(|b| b.text())
            .unwrap_or_default();
        assert!(
            out_text.contains("auto-commit-ran:ship it")
                || ed.status_message.contains("auto-commit-ran:ship it"),
            "expected auto-commit output, status={}, out={out_text:?}",
            ed.status_message
        );

        // 4. `:Git stack` custom alias passthrough + `:Git checkout fe<Tab>` ref completion
        ed.execute_ex_command("Git stack").await;
        ed.wait_for_git_jobs().await;
        let stack_out = ed
            .buffers
            .values()
            .find(|b| matches!(b.kind, BufferKind::GitOutput { .. }))
            .map(|b| b.text())
            .unwrap_or_default();
        assert!(
            stack_out.contains("main") || stack_out.contains("feature/demo"),
            "expected stack alias output, status={}, out={stack_out:?}",
            ed.status_message
        );

        ed.handle_key(KeyEvent::new(KeyCode::Char(':'), KeyModifiers::NONE))
            .await;
        for c in "Git checkout fe".chars() {
            ed.handle_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE))
                .await;
        }
        assert!(
            ed.cmd_suggestions
                .iter()
                .any(|s| s.label == "feature/demo" && s.kind == "ref"),
            "expected feature/demo ref suggestion, got {:?}",
            ed.cmd_suggestions
        );
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.cmd_input, "Git checkout feature/demo");
    }

    #[tokio::test]
    async fn e2e_cursor_popup_preview_hunk_anchors_on_cursor_and_dismisses_on_move() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        let file = root.join("demo.rs");
        std::fs::write(&file, "line1\nline2\nline3\nline4\n").unwrap();
        vee_git::run_git(root, &["add", "demo.rs"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "init"]).unwrap();
        // Modify line 2 to create a git hunk
        std::fs::write(&file, "line1\nline2_modified\nline3\nline4\n").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Move to line 2 (index 1) where the hunk is
        ed.handle_key(key('j')).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            1
        );

        // Trigger `<leader>gp` (preview hunk)
        ed.handle_key(key(' ')).await;
        ed.handle_key(key('g')).await;
        ed.handle_key(key('p')).await;

        let popup = ed
            .cursor_popup
            .as_ref()
            .expect("expected GitHunkPreview cursor popup");
        assert_eq!(popup.kind, CursorPopupKind::GitHunkPreview);
        assert!(!popup.focused);
        let pbuf = &ed.buffers[&popup.buffer_id];
        assert!(pbuf.text().contains("-line2"));
        assert!(pbuf.text().contains("+line2_modified"));
        assert!(
            !pbuf.highlights.is_empty(),
            "hunk preview should have diff syntax highlights"
        );

        // Render and verify it appears right below cursor row (row 1 -> box starts at row 2)
        let mut surface = Surface::new(80, 20);
        ed.render(&mut surface);
        let row2: String = (0..80).map(|x| surface.cell_at(x, 2).unwrap().ch).collect();
        assert!(
            row2.contains("Git Hunk Preview"),
            "expected popup border anchored at row 2 below cursor, got: {row2}"
        );

        // Moving cursor (`j`) immediately dismisses the popup AND still moves cursor to line 3
        ed.handle_key(key('j')).await;
        assert!(
            ed.cursor_popup.is_none(),
            "cursor popup should auto-dismiss when cursor moves"
        );
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            2
        );
    }

    #[tokio::test]
    async fn e2e_lsp_hover_cursor_popup_syntax_highlighting_and_double_k_focus() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("lib.rs");
        std::fs::write(
            &file,
            "pub fn greet(name: &str) -> String {\n    name.to_string()\n}\n",
        )
        .unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let parent_id = ed.active_buffer;

        // Open LSP hover popup with fenced Rust code + Markdown prose
        let hover_md = "```rust\npub fn greet(name: &str) -> String\n```\n---\n# Greeting\nReturns a `String` for **name**.\n";
        ed.open_lsp_hover_popup(hover_md.to_string(), Some("rust"));

        let popup = ed
            .cursor_popup
            .as_ref()
            .expect("expected LspHover cursor popup");
        assert_eq!(popup.kind, CursorPopupKind::LspHover);
        assert!(!popup.focused);
        let hover_buf_id = popup.buffer_id;

        // Verify syntax highlighting on both Rust fenced code and Markdown prose
        let highlights = &ed.buffers[&hover_buf_id].highlights;
        assert!(
            highlights.iter().any(|h| h.capture.starts_with("keyword")),
            "expected Tree-sitter keyword highlight in Rust hover block, got: {highlights:?}"
        );
        if ed.syntax_registry.is_parser_installed("rust") {
            assert!(
                highlights.iter().any(|h| h.capture.starts_with("function")),
                "expected Tree-sitter function highlight in Rust hover block, got: {highlights:?}"
            );
        }
        assert!(
            highlights.iter().any(|h| h.capture == "string"),
            "expected inline code highlight in Markdown prose, got: {highlights:?}"
        );

        // Render unfocused hover popup
        let mut surface = Surface::new(80, 20);
        ed.render(&mut surface);
        let row1: String = (0..80).map(|x| surface.cell_at(x, 1).unwrap().ch).collect();
        assert!(
            row1.contains("LSP Hover"),
            "expected LSP Hover popup anchored at row 1 below cursor, got: {row1}"
        );

        // Press `K` a second time -> enters (focuses) the hover buffer!
        ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT))
            .await;
        assert!(ed.cursor_popup.as_ref().unwrap().focused);
        assert_eq!(ed.active_buffer, hover_buf_id);

        // Navigate inside the focused hover buffer using regular Vim motions (`j`, `w`, `G`)
        ed.handle_key(key('j')).await;
        ed.handle_key(key('w')).await;
        assert_eq!(ed.active_buffer, hover_buf_id);
        assert!(ed.cursor_popup.is_some());
        let (line, col) = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head);
        assert_eq!(line, 1);
        assert!(
            col > 0,
            "expected `w` motion to advance cursor in hover buffer"
        );

        // Render while focused: underlying window still displays parent buffer, popup shows [focused]
        ed.render(&mut surface);
        assert_eq!(ed.windows.active_window().buffer, parent_id);
        let row1_focused: String = (0..80).map(|x| surface.cell_at(x, 1).unwrap().ch).collect();
        assert!(row1_focused.contains("[focused]"));

        // Press `q` to close focused hover buffer and return to parent buffer
        ed.handle_key(key('q')).await;
        assert!(ed.cursor_popup.is_none());
        assert_eq!(ed.active_buffer, parent_id);
        assert!(!ed.buffers.contains_key(&hover_buf_id));

        // Open hover again and move cursor with `l` -> unfocused hover disappears immediately
        ed.open_lsp_hover_popup(hover_md.to_string(), Some("rust"));
        assert!(ed.cursor_popup.is_some());
        ed.handle_key(key('l')).await;
        assert!(
            ed.cursor_popup.is_none(),
            "unfocused LSP hover should dismiss immediately on cursor move"
        );
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .1,
            1
        );
    }

    #[tokio::test]
    async fn e2e_lsp_hover_async_and_range_cache() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

        let dir = tempdir().unwrap();
        let file = dir.path().join("lib.rs");
        std::fs::write(&file, "pub fn compute_0(x: usize) -> usize { x + 1 }\n").unwrap();

        let (client_io, server_io) = tokio::io::duplex(65536);
        let (c_read, c_write) = tokio::io::split(client_io);
        let (s_read, mut s_write) = tokio::io::split(server_io);
        let hover_calls = Arc::new(AtomicUsize::new(0));
        let hover_calls_srv = hover_calls.clone();

        tokio::spawn(async move {
            let mut reader = BufReader::new(s_read);
            let mut header = String::new();
            let mut body = Vec::new();
            loop {
                let mut content_len = None;
                loop {
                    header.clear();
                    let Ok(n) = reader.read_line(&mut header).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    let trimmed = header.trim();
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some(rest) = trimmed.strip_prefix("Content-Length:") {
                        content_len = rest.trim().parse::<usize>().ok();
                    }
                }
                let Some(len) = content_len else { return };
                body.resize(len, 0);
                if reader.read_exact(&mut body).await.is_err() {
                    return;
                }
                let Ok(msg) = serde_json::from_slice::<serde_json::Value>(&body) else {
                    return;
                };
                if msg.get("method").and_then(|v| v.as_str()) == Some("textDocument/hover") {
                    hover_calls_srv.fetch_add(1, Ordering::SeqCst);
                    let id = msg["id"].as_i64().unwrap_or(0);
                    let resp = serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": {
                                "kind": "markdown",
                                "value": "```rust\npub fn compute_0(x: usize) -> usize\n```"
                            },
                            "range": {
                                "start": { "line": 0, "character": 7 },
                                "end": { "line": 0, "character": 16 }
                            }
                        }
                    })
                    .to_string();
                    let framed = format!("Content-Length: {}\r\n\r\n{}", resp.len(), resp);
                    if s_write.write_all(framed.as_bytes()).await.is_err() {
                        return;
                    }
                    let _ = s_write.flush().await;
                }
            }
        });

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let client = Arc::new(LspClient::from_streams(
            "rust",
            c_write,
            c_read,
            ed.lsp_events_tx.clone(),
        ));
        ed.lsp_clients.insert("rust".into(), client);

        // Move cursor onto `compute_0` (col 7)
        send_keys(&mut ed, &[key('w'), key('w')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 7)
        );

        // 1. First `K` dispatches asynchronously without blocking handle_key
        ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT))
            .await;
        assert!(ed.has_pending_async_work());

        for _ in 0..100 {
            ed.poll_lsp_events();
            if ed.cursor_popup.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(2)).await;
        }
        assert!(
            ed.cursor_popup.is_some(),
            "expected async hover popup to open"
        );
        assert_eq!(hover_calls.load(Ordering::SeqCst), 1);

        // 2. Move right 3 chars (still inside HoverRange 7..16 -> col 10), dismisses popup
        send_keys(&mut ed, &[key('l'), key('l'), key('l')]).await;
        assert!(ed.cursor_popup.is_none());
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 10)
        );

        // 3. Pressing `K` at col 10 hits the range-aware cache synchronously (ZERO new LSP calls!)
        ed.handle_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT))
            .await;
        assert!(
            ed.cursor_popup.is_some(),
            "expected instant synchronous cache hit within HoverRange"
        );
        assert!(!ed.has_pending_async_work());
        assert_eq!(hover_calls.load(Ordering::SeqCst), 1);

        // 4. Editing the buffer increments version and invalidates the cached hover
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                key('a'),
                key(' '),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                key('h'),
            ],
        )
        .await;
        assert!(
            ed.hover_cache_lookup(ed.active_buffer, ed.active().version, 0, 10)
                .is_none(),
            "editing buffer must invalidate hover cache for old version"
        );
    }

    #[tokio::test]
    async fn e2e_fugitive_builtin_x_resets_commit_and_discards_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        vee_git::run_git(root, &["init", "-b", "main"]).unwrap();
        vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
        vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

        std::fs::write(root.join("a.txt"), "first\n").unwrap();
        vee_git::run_git(root, &["add", "a.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "first commit"]).unwrap();
        let first_hash = vee_git::run_git(root, &["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();

        std::fs::write(root.join("a.txt"), "second\n").unwrap();
        vee_git::run_git(root, &["add", "a.txt"]).unwrap();
        vee_git::run_git(root, &["commit", "-m", "second commit"]).unwrap();
        let second_short = vee_git::run_git(root, &["rev-parse", "--short", "HEAD"])
            .unwrap()
            .trim()
            .to_string();

        // Default config (NO custom [keys.fugitive] override)
        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );

        ed.execute_ex_command("Git").await;
        assert!(matches!(ed.active().kind, BufferKind::GitStatus(_)));

        // Move cursor onto the second commit line in Recent commits
        let commit_line = ed
            .git_status_views
            .get(&ed.active_buffer)
            .unwrap()
            .1
            .iter()
            .position(|li| li.commit_hash() == Some(second_short.as_str()))
            .expect("expected second commit in Fugitive status");
        let ch = ed.active().rope.line_to_char(commit_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));

        // 1. Pressing `X` on commit pre-fills `:Git reset <hash>^`
        ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
            .await;
        assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
        assert_eq!(ed.cmd_input, format!("Git reset {second_short}^"));

        // 2. Pressing <CR> executes the reset and moves HEAD back to first_hash
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        ed.wait_for_git_jobs().await;
        assert_eq!(ed.mode, Mode::Normal);
        let new_head = vee_git::run_git(root, &["rev-parse", "HEAD"])
            .unwrap()
            .trim()
            .to_string();
        assert_eq!(new_head, first_hash);

        // 3. Pressing `X` on the now-unstaged `a.txt` still discards file changes
        let file_line = ed
            .git_status_views
            .get(&ed.active_buffer)
            .unwrap()
            .1
            .iter()
            .position(|li| li.file_entry().is_some_and(|e| e.path == "a.txt"))
            .expect("expected unstaged a.txt after soft/mixed reset");
        let fch = ed.active().rope.line_to_char(file_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(fch));
        ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
            .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "first\n"
        );

        // 4. Pressing `X` on a commit in `:Git log` also pre-fills `:Git reset <hash>^`
        ed.execute_ex_command("Git log --oneline -n 5").await;
        assert!(matches!(ed.active().kind, BufferKind::GitLog { .. }));
        ed.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
            .await;
        assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));
        assert!(
            ed.cmd_input.starts_with("Git reset ") && ed.cmd_input.ends_with('^'),
            "expected Git reset <hash>^, got {:?}",
            ed.cmd_input
        );

        // 5. Even when [keys.fugitive] maps `X = "prompt:Git reset <commit>^"`,
        // pressing `X` on a modified file in `:Git` falls back to discarding the file.
        std::fs::write(root.join("a.txt"), "dirty again\n").unwrap();
        let cfg: EditorConfig = toml::from_str(
            r#"
            [keys.fugitive]
            X = "prompt:Git reset <commit>^"
            "#,
        )
        .unwrap();
        let mut ed2 = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        ed2.execute_ex_command("Git").await;
        let file_line2 = ed2
            .git_status_views
            .get(&ed2.active_buffer)
            .unwrap()
            .1
            .iter()
            .position(|li| li.file_entry().is_some_and(|e| e.path == "a.txt"))
            .expect("expected unstaged a.txt");
        let fch2 = ed2.active().rope.line_to_char(file_line2);
        ed2.active_mut().cursors = CursorSet::single(Cursor::point(fch2));
        ed2.handle_key(KeyEvent::new(KeyCode::Char('X'), KeyModifiers::SHIFT))
            .await;
        assert_eq!(ed2.mode, Mode::Normal);
        assert_eq!(
            std::fs::read_to_string(root.join("a.txt")).unwrap(),
            "first\n",
            "X on a file line must discard file even when [keys.fugitive] binds X to commit reset"
        );
    }

    #[tokio::test]
    async fn e2e_oil_reports_duplicate_and_existing_entries_immediately_on_save() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("exists.txt"), "hello").unwrap();
        std::fs::write(root.join(".secret"), "shh").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(root, true).unwrap();
        // Create a file externally after Oil opened so it isn't in the buffer
        std::fs::write(root.join("external.txt"), "shh").unwrap();

        // Append a valid new file plus duplicate `dup.txt` twice
        let base_text = ed.active().text();
        ed.active_mut().rope =
            ropey::Rope::from_str(&format!("{base_text}\nvalid_new.txt\ndup.txt\ndup.txt"));
        ed.execute_ex_command("w").await;
        assert!(
            ed.pending_oil_ops.is_none(),
            "duplicate entries must abort and not queue pending_oil_ops"
        );
        match &ed.overlay {
            Some(Overlay::Confirm { title, lines }) => {
                assert!(
                    title.contains("aborted"),
                    "expected aborted oil confirm title, got: {title}"
                );
                let joined = lines.join("\n");
                assert!(
                    joined.contains("duplicate"),
                    "expected duplicate error inside oil operations window, got: {joined}"
                );
            }
            other => panic!("expected Overlay::Confirm error window, got: {other:?}"),
        }
        assert!(
            ed.status_message.contains("duplicate"),
            "expected immediate duplicate status error, got: {}",
            ed.status_message
        );
        // Pressing 'y' on the aborted error window must dismiss it and execute NOTHING
        ed.handle_key(key('y')).await;
        assert!(ed.overlay.is_none());
        assert!(!root.join("dup.txt").exists());
        assert!(
            !root.join("valid_new.txt").exists(),
            "entire batch must be aborted until duplicate is resolved"
        );

        // Try creating `external.txt` which already exists on disk alongside `valid_new.txt`
        ed.active_mut().rope =
            ropey::Rope::from_str(&format!("{base_text}\nvalid_new.txt\nexternal.txt"));
        ed.execute_ex_command("w").await;
        assert!(
            ed.pending_oil_ops.is_none(),
            "existing file must abort and not queue pending_oil_ops"
        );
        match &ed.overlay {
            Some(Overlay::Confirm { lines, .. }) => {
                let joined = lines.join("\n");
                assert!(
                    joined.contains("already exists"),
                    "expected already exists error inside oil operations window, got: {joined}"
                );
            }
            other => panic!("expected Overlay::Confirm error window, got: {other:?}"),
        }
        assert!(
            ed.status_message.contains("already exists"),
            "expected immediate already exists error, got: {}",
            ed.status_message
        );
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert!(ed.overlay.is_none());
        assert!(!root.join("valid_new.txt").exists());

        // Once the conflict is resolved, :w queues operations and 'y' applies them
        ed.active_mut().rope = ropey::Rope::from_str(&format!("{base_text}\nvalid_new.txt"));
        ed.execute_ex_command("w").await;
        assert!(ed.pending_oil_ops.is_some());
        assert!(matches!(ed.overlay, Some(Overlay::Confirm { .. })));
        ed.handle_key(key('y')).await;
        assert!(root.join("valid_new.txt").exists());
    }

    #[tokio::test]
    async fn e2e_oil_blocks_entering_uncreated_file_or_dir() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("real.txt"), "hello").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        let oil_id = ed.open_oil(root, true).unwrap();

        // Add an uncreated file and an uncreated directory to the Oil buffer (without :w)
        let base_text = ed.active().text();
        let edited = format!("{base_text}\nnot_created.rs\nnew_dir/");
        ed.active_mut().rope = ropey::Rope::from_str(&edited);

        // Move cursor to `not_created.rs`
        let uncreated_line = edited.lines().position(|l| l == "not_created.rs").unwrap();
        let ch = ed.active().rope.line_to_char(uncreated_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(ch));

        // Pressing <CR>, `l`, and <C-s> must stay in Oil and report an error
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.active_buffer, oil_id);
        assert!(ed.status_message.contains("does not exist"));

        ed.handle_key(key('l')).await;
        assert_eq!(ed.active_buffer, oil_id);
        assert!(ed.status_message.contains("does not exist"));

        let win_count_before = ed.windows.window_count();
        ed.handle_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL))
            .await;
        assert_eq!(ed.active_buffer, oil_id);
        assert_eq!(ed.windows.window_count(), win_count_before);

        // Move cursor to `new_dir/` -> also blocked
        let new_dir_line = edited.lines().position(|l| l == "new_dir/").unwrap();
        let dch = ed.active().rope.line_to_char(new_dir_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(dch));
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.active_buffer, oil_id);
        assert!(ed.status_message.contains("does not exist"));

        // Move cursor to `real.txt` -> opens normally
        let real_line = edited
            .lines()
            .position(|l| l.ends_with("real.txt"))
            .unwrap();
        let rch = ed.active().rope.line_to_char(real_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(rch));
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert_ne!(ed.active_buffer, oil_id);
        assert!(matches!(ed.active().kind, BufferKind::File(_)));
    }

    #[tokio::test]
    async fn e2e_oil_disables_hl_navigation_in_multicursor_and_visual_modes() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("alpha.txt"), "a").unwrap();
        std::fs::write(root.join("beta.txt"), "b").unwrap();

        // Include explicit [keys.oil] h/l mappings (like runtime/config/keymaps.toml)
        let cfg: EditorConfig = toml::from_str(
            r#"
            [keys.oil]
            l = "oil_select"
            h = "oil_parent"
            "#,
        )
        .unwrap();

        let mut ed = Editor::new(root.to_path_buf(), cfg, LanguagesConfig::default(), false);
        let oil_id = ed.open_oil(root, true).unwrap();
        let text = ed.active().text();
        let l1 = text.lines().position(|l| l.ends_with("alpha.txt")).unwrap();
        let l2 = text.lines().position(|l| l.ends_with("beta.txt")).unwrap();
        let c1 = ed.active().rope.line_to_char(l1) + 5; // on 'a' of alpha.txt
        let c2 = ed.active().rope.line_to_char(l2) + 5; // on 'b' of beta.txt

        // 1. Multicursor mode: `l` and `h` must move both cursors, NOT open/close Oil
        ed.active_mut().cursors =
            CursorSet::from_cursors(vec![Cursor::point(c1), Cursor::point(c2)], 0);
        ed.handle_key(key('l')).await;
        assert_eq!(
            ed.active_buffer, oil_id,
            "l in multicursor must stay in Oil"
        );
        assert_eq!(ed.active().cursors.cursors()[0].head, c1 + 1);
        assert_eq!(ed.active().cursors.cursors()[1].head, c2 + 1);

        ed.handle_key(key('h')).await;
        assert_eq!(
            ed.active_buffer, oil_id,
            "h in multicursor must stay in Oil"
        );
        assert_eq!(ed.active().cursors.cursors()[0].head, c1);
        assert_eq!(ed.active().cursors.cursors()[1].head, c2);

        // 2. Visual mode: `l` and `h` must extend/shrink selection, NOT open/close Oil
        ed.active_mut().cursors = CursorSet::single(Cursor::point(c1));
        ed.handle_key(key('v')).await;
        assert_eq!(ed.mode, Mode::Visual);
        ed.handle_key(key('l')).await;
        assert_eq!(
            ed.active_buffer, oil_id,
            "l in visual mode must stay in Oil"
        );
        assert_eq!(ed.active().cursors.primary().head, c1 + 1);
        ed.handle_key(key('h')).await;
        assert_eq!(
            ed.active_buffer, oil_id,
            "h in visual mode must stay in Oil"
        );
        assert_eq!(ed.active().cursors.primary().head, c1);

        // Exit visual mode -> single-cursor Normal `l` opens alpha.txt again
        ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.mode, Mode::Normal);
        ed.handle_key(key('l')).await;
        assert_ne!(ed.active_buffer, oil_id);
        assert!(matches!(ed.active().kind, BufferKind::File(_)));
    }

    #[tokio::test]
    async fn e2e_multicursor_and_visual_g_ctrl_a_sequence_increment() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("nums.txt");
        std::fs::write(&file, "item 1\nno number\nitem 01\nitem 1\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Place 4 cursors at start of each line
        let c0 = ed.active().rope.line_to_char(0);
        let c1 = ed.active().rope.line_to_char(1);
        let c2 = ed.active().rope.line_to_char(2);
        let c3 = ed.active().rope.line_to_char(3);
        ed.active_mut().cursors = CursorSet::from_cursors(
            vec![
                Cursor::point(c0),
                Cursor::point(c1),
                Cursor::point(c2),
                Cursor::point(c3),
            ],
            0,
        );

        // 1. Multicursor `g<C-a>`: line 0 (+1 -> 2), line 1 (skipped), line 2 (+2 -> 03), line 3 (+3 -> 4)
        send_keys(
            &mut ed,
            &[
                key('g'),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "item 2\nno number\nitem 03\nitem 4\n");

        // 2. Single undo reverts the entire sequence increment atomically
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "item 1\nno number\nitem 01\nitem 1\n");

        // 3. Counted `2g<C-a>`: +2, (skip), +4, +6
        ed.active_mut().cursors = CursorSet::from_cursors(
            vec![
                Cursor::point(c0),
                Cursor::point(c1),
                Cursor::point(c2),
                Cursor::point(c3),
            ],
            0,
        );
        send_keys(
            &mut ed,
            &[
                key('2'),
                key('g'),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "item 3\nno number\nitem 05\nitem 7\n");

        // 4. Multicursor `g<C-x>`: -1, (skip), -2, -3
        send_keys(
            &mut ed,
            &[
                key('g'),
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::CONTROL),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "item 2\nno number\nitem 03\nitem 4\n");

        // 5. Visual-line `Vg<C-a>` across all lines
        ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
                KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
                key('g'),
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "item 3\nno number\nitem 05\nitem 7\n");

        // 6. Plain `<C-a>` on line 0 increments uniformly by 1
        ed.active_mut().cursors = CursorSet::single(Cursor::point(0));
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "item 4\nno number\nitem 05\nitem 7\n");
    }

    #[tokio::test]
    async fn e2e_ex_bang_runs_shell_commands() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("hello.txt"), "world\n").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(root.join("hello.txt")).await.unwrap();

        // 1. Single-line output goes to status_message
        ed.execute_ex_command("!echo hi_vee").await;
        assert_eq!(ed.status_message, "hi_vee");

        // 2. `%` expands to the current file path
        #[cfg(windows)]
        let read_cmd = "!type %";
        #[cfg(not(windows))]
        let read_cmd = "!cat %";
        ed.execute_ex_command(read_cmd).await;
        assert_eq!(ed.status_message, "world");

        // 3. `:!!` repeats the previous shell command
        ed.status_message.clear();
        ed.execute_ex_command("!!").await;
        assert_eq!(ed.status_message, "world");

        // 4. Multi-line output opens a scratch buffer
        #[cfg(windows)]
        let multiline_cmd = "!(echo one&echo two&echo three)";
        #[cfg(not(windows))]
        let multiline_cmd = "!printf 'one\\ntwo\\nthree\\n'";
        ed.execute_ex_command(multiline_cmd).await;
        assert!(matches!(ed.active().kind, BufferKind::Scratch(ref s) if s.starts_with('!')));
        assert_eq!(ed.active().text(), "one\ntwo\nthree\n");

        // 5. Non-zero exit status is reported
        ed.execute_ex_command("!exit 7").await;
        assert!(ed.status_message.contains("7"));

        // 6. Running `:!` in Oil executes in Oil dir and refreshes Oil buffer
        ed.open_oil(root, true).unwrap();
        #[cfg(windows)]
        let create_cmd = "!type nul > from_bang.txt";
        #[cfg(not(windows))]
        let create_cmd = "!touch from_bang.txt";
        ed.execute_ex_command(create_cmd).await;
        assert!(root.join("from_bang.txt").is_file());
        assert!(ed.active().text().contains("from_bang.txt"));
    }

    #[tokio::test]
    async fn e2e_layout_independent_keycode_commands_and_insert() {
        use crate::keyboard::{KeyInput, parse_kitty_csi_u};

        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("layout.txt");
        std::fs::write(&file, "line1\nline2\nline3\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Kitty CSI-u: Greek 'ξ' on physical 'j' moves down 1 line (no Greek table needed!)
        let greek_j = parse_kitty_csi_u(b"\x1b[958::106u").unwrap();
        ed.handle_key_input(greek_j).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            1
        );

        // 2. Fallback Cyrillic without Kitty base_code: 'о' -> 'j' moves to line 2
        ed.handle_key(KeyEvent::new(KeyCode::Char('о'), KeyModifiers::NONE))
            .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            2
        );

        // 3. Kitty CSI-u: Ukrainian 'ш' (U+0448 = 1096) on physical 'i' (105) enters Insert mode
        let ua_i = parse_kitty_csi_u(b"\x1b[1096::105u").unwrap();
        ed.handle_key_input(ua_i).await;
        assert_eq!(ed.mode, Mode::Insert);

        // 4. Inside Insert mode, typing Ukrainian 'о' inserts literal 'о' (NOT 'j'!)
        let ua_o = parse_kitty_csi_u(b"\x1b[1086::106u").unwrap();
        ed.handle_key_input(ua_o).await;
        assert!(ed.active().text().contains("оline3"));

        // 5. Ctrl+h (delete word backward) on Ukrainian layout ('р' on physical 'h') still works in Insert mode
        let ctrl_h_ua = KeyInput::new(
            KeyEvent::new(KeyCode::Char('р'), KeyModifiers::CONTROL),
            Some(KeyCode::Char('h')),
        );
        ed.handle_key_input(ctrl_h_ua).await;
        assert!(!ed.active().text().contains("оline3"));

        // Exit Insert mode with Esc
        ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.mode, Mode::Normal);

        // 6. Shifted Ukrainian 'Ж' on physical ';' enters Ex command mode (`:`)
        let colon_ua = parse_kitty_csi_u(b"\x1b[1078:1046:59;2u").unwrap();
        ed.handle_key_input(colon_ua).await;
        assert_eq!(ed.mode, Mode::Command(CmdKind::Ex));

        // 7. In Ex command line (`:`), non-English keys echo English keys by keycode:
        //    Kitty CSI-u Ukrainian 'ц' (U+0446 = 1094) on physical 'w' (119) -> 'w'
        //    Fallback Cyrillic 'й' (without Kitty base_code) -> 'q'
        let ua_w = parse_kitty_csi_u(b"\x1b[1094::119u").unwrap();
        ed.handle_key_input(ua_w).await;
        ed.handle_key(KeyEvent::new(KeyCode::Char('й'), KeyModifiers::NONE))
            .await;
        assert_eq!(
            ed.cmd_input, "wq",
            "Ex command line must echo English keys by keycode in non-English layouts"
        );
        ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.mode, Mode::Normal);

        // 8. In Search mode (`/`), literal non-English characters are still preserved
        ed.handle_key(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::NONE))
            .await;
        assert_eq!(ed.mode, Mode::Command(CmdKind::SearchForward));
        ed.handle_key_input(ua_o).await;
        assert_eq!(ed.cmd_input, "о");
    }

    #[tokio::test]
    async fn e2e_oil_archive_browse_unpack_and_pack() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let pkg = root.join("pkg");
        std::fs::create_dir_all(pkg.join("sub")).unwrap();
        std::fs::write(pkg.join("readme.md"), "# Hello\n").unwrap();
        std::fs::write(pkg.join("sub/lib.rs"), "pub fn ok() {}\n").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(root, true).unwrap();

        // 1. Move cursor onto `pkg/` and archive it as `.tar.gz` via `:OilArchive tar.gz`
        let text = ed.active().text();
        let pkg_line = text.lines().position(|l| l.ends_with("pkg/")).unwrap();
        let pch = ed.active().rope.line_to_char(pkg_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(pch));
        ed.execute_ex_command("OilArchive tar.gz").await;
        assert!(root.join("pkg.tar.gz").is_file());
        assert!(ed.active().text().contains("pkg.tar.gz"));

        // 2. Press `<CR>` on `pkg.tar.gz` -> opens virtual ArchiveView!
        let text2 = ed.active().text();
        let arc_line = text2
            .lines()
            .position(|l| l.ends_with("pkg.tar.gz"))
            .unwrap();
        let ach = ed.active().rope.line_to_char(arc_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(ach));
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert!(ed.archive_views.contains_key(&ed.active_buffer));
        assert!(ed.active().text().contains("pkg/"));

        // 3. Descend into `pkg/` -> `sub/` -> open `lib.rs` inside the archive
        ed.handle_key(key('j')).await; // on `/001 pkg/`
        ed.handle_key(key('l')).await; // enter `pkg/`
        assert!(ed.active().text().contains("sub/"));
        assert!(ed.active().text().contains("readme.md"));

        let sub_line = ed
            .active()
            .text()
            .lines()
            .position(|l| l.ends_with("sub/"))
            .unwrap();
        let sch = ed.active().rope.line_to_char(sub_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(sch));
        ed.handle_key(key('l')).await; // enter `pkg/sub/`
        assert!(ed.active().text().contains("lib.rs"));

        let rs_line = ed
            .active()
            .text()
            .lines()
            .position(|l| l.ends_with("lib.rs"))
            .unwrap();
        let rch = ed.active().rope.line_to_char(rs_line);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(rch));
        ed.handle_key(key('l')).await; // open `lib.rs` from archive
        assert_eq!(ed.active().text(), "pub fn ok() {}\n");

        // 4. Return to Oil root, remove `pkg/`, and unpack `pkg.tar.gz` via `<leader>7u`
        std::fs::remove_dir_all(&pkg).unwrap();
        ed.open_oil(root, true).unwrap();
        let text3 = ed.active().text();
        let arc_line3 = text3
            .lines()
            .position(|l| l.ends_with("pkg.tar.gz"))
            .unwrap();
        let ach3 = ed.active().rope.line_to_char(arc_line3);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(ach3));
        send_keys(&mut ed, &[key(' '), key('7'), key('u')]).await;
        assert!(root.join("pkg/pkg/sub/lib.rs").is_file());
    }

    #[tokio::test]
    async fn e2e_cmp_inline_completions_buffer_path_and_tab_confirm() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/logo.svg"), "<svg/>").unwrap();
        let file = root.join("notes.txt");
        std::fs::write(&file, "let super_variable_name = 42;\n").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Open a new line and type `sup` -> auto-triggers `buffer` source completion
        send_keys(&mut ed, &[key('o'), key('s'), key('u'), key('p')]).await;
        assert_eq!(ed.mode, Mode::Insert);
        let cmp = ed
            .cmp
            .as_ref()
            .expect("expected inline cmp popup for `sup`");
        assert_eq!(cmp.items[0].label, "super_variable_name");
        assert_eq!(cmp.items[0].source, "buffer");

        // 2. Press `<Tab>` to confirm -> replaces `sup` with `super_variable_name`
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        assert!(ed.cmp.is_none());
        assert!(ed.active().text().contains("\nsuper_variable_name"));

        // 3. Type ` ./ass` -> auto-triggers `path` source with `assets/`
        send_keys(
            &mut ed,
            &[key(' '), key('.'), key('/'), key('a'), key('s'), key('s')],
        )
        .await;
        let cmp_dir = ed.cmp.as_ref().expect("expected path completion for ./ass");
        assert_eq!(cmp_dir.items[0].source, "path");
        assert_eq!(cmp_dir.items[0].label, "assets/");

        // Confirm `assets/` with `<Tab>` -> immediately re-triggers for contents inside `assets/`!
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        let cmp_inner = ed
            .cmp
            .as_ref()
            .expect("expected path completion inside assets/");
        assert_eq!(cmp_inner.items[0].label, "logo.svg");
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        assert!(
            ed.active()
                .text()
                .contains("super_variable_name ./assets/logo.svg")
        );
    }

    #[tokio::test]
    async fn e2e_hop_in_oil_aligns_labels_with_visible_filenames() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::write(root.join("alpha_file.rs"), "").unwrap();
        std::fs::write(root.join("beta_file.rs"), "").unwrap();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(root, true).unwrap();

        // Render once without hop to locate exact screen column of 'a' in `alpha_file.rs`
        let mut base_surface = vee_ui::Surface::new(80, 20);
        ed.render(&mut base_surface);
        let alpha_line = ed
            .active()
            .text()
            .lines()
            .position(|l| l.ends_with("alpha_file.rs"))
            .expect("expected alpha_file.rs line in oil buffer");
        let base_row: String = (0..80)
            .map(|x| base_surface.cell_at(x, alpha_line as u16).unwrap().ch)
            .collect();
        let alpha_byte_idx = base_row
            .find("alpha_file.rs")
            .expect("expected alpha_file.rs rendered in oil surface");
        let alpha_screen_x = base_row[..alpha_byte_idx].chars().count() as u16;
        let file_screen_x = alpha_screen_x + 6; // 'f' in `alpha_file.rs`

        // 1. Trigger `sl` (hop lines) -> label must render directly on 'a' (not shifted +5 right)
        send_keys(&mut ed, &[key('s'), key('l')]).await;
        let sl_label = ed
            .hop
            .as_ref()
            .expect("expected active hop session")
            .targets
            .iter()
            .find(|t| t.line == alpha_line)
            .expect("expected hop target on alpha_file.rs line")
            .label
            .clone();
        let mut hop_surface = vee_ui::Surface::new(80, 20);
        ed.render(&mut hop_surface);
        assert_eq!(
            hop_surface
                .cell_at(alpha_screen_x, alpha_line as u16)
                .unwrap()
                .ch,
            sl_label.chars().next().unwrap(),
            "hop line label in oil must align with first visible char of filename, not offset by concealed /001 prefix"
        );
        ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .await;

        // 2. Trigger `sd` (hop word) -> must NOT target concealed `/001 ` prefix, and 'f' label must sit on 'f'
        send_keys(&mut ed, &[key('s'), key('d')]).await;
        let hop = ed.hop.as_ref().expect("expected active hop word session");
        assert!(
            hop.targets
                .iter()
                .filter(|t| t.line == alpha_line)
                .all(|t| t.col >= 5),
            "hop word must not generate targets inside concealed /001 prefix"
        );
        let f_target = hop
            .targets
            .iter()
            .find(|t| t.line == alpha_line && t.col == 5 + 6)
            .expect("expected hop word target on 'f' of alpha_file.rs")
            .label
            .clone();
        let mut word_surface = vee_ui::Surface::new(80, 20);
        ed.render(&mut word_surface);
        assert_eq!(
            word_surface
                .cell_at(file_screen_x, alpha_line as u16)
                .unwrap()
                .ch,
            f_target.chars().next().unwrap(),
            "hop word label for 'f' must render directly on 'f'"
        );
    }

    #[tokio::test]
    async fn e2e_autopairs_pairs_backspace_and_smart_enter_in_brackets_and_ts_blocks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        // 1. Rust file (4-space indentation): auto-pair `{}`, smart `<CR>` inside `{|}`,
        //    moveright `)`, and `<BS>` deleting empty pair `(|)`.
        let rs_file = root.join("main.rs");
        std::fs::write(&rs_file, "fn existing() {\n    let a = 1;\n}\n").unwrap();
        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&rs_file).await.unwrap();
        // Append a new function at the end
        let end = ed.active().rope.len_chars();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(end));
        ed.mode = Mode::Insert;

        // Type `fn demo(` -> auto-closes `)` and cursor sits between `(` and `)`
        send_keys(
            &mut ed,
            &[
                key('f'),
                key('n'),
                key(' '),
                key('d'),
                key('e'),
                key('m'),
                key('o'),
                key('('),
            ],
        )
        .await;
        assert!(ed.active().text().ends_with("fn demo()"));

        // Backspace deletes both `(` and `)`
        ed.handle_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE))
            .await;
        assert!(ed.active().text().ends_with("fn demo"));

        // Type `()` -> moveright skips over `)`, then ` {` -> auto-closes `}`
        send_keys(&mut ed, &[key('('), key(')'), key(' '), key('{')]).await;
        assert!(ed.active().text().ends_with("fn demo() {}"));

        // Press `<CR>` inside `{|}` -> expands with 4 spaces (matching file formatting)
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert!(
            ed.active().text().ends_with("fn demo() {\n    \n}"),
            "expected 4-space expanded block, got: {:?}",
            ed.active().text()
        );
        // Type `let x = 1;` right where cursor landed (on the indented middle line)
        send_keys(
            &mut ed,
            &[key('l'), key('e'), key('t'), key(' '), key('x'), key(';')],
        )
        .await;
        assert!(ed.active().text().ends_with("fn demo() {\n    let x;\n}"));

        // 2. Tab-indented file: smart `<CR>` inside `{|}` inserts `\t`
        let go_file = root.join("main.go");
        std::fs::write(&go_file, "func main() {\n\tif true {}\n}\n").unwrap();
        ed.open_path(&go_file).await.unwrap();
        let brace_pos = ed.active().text().find("{}").unwrap() + 1;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(brace_pos));
        ed.mode = Mode::Insert;
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert_eq!(
            ed.active().text(),
            "func main() {\n\tif true {\n\t\t\n\t}\n}\n",
            "expected tab-indented expansion in tab-formatted file"
        );

        // 3. Python Tree-sitter block context (`def foo():|`) inserts 4-space indent on `<CR>`
        let py_file = root.join("app.py");
        std::fs::write(&py_file, "def greet():\n    return 1\n\ndef other():").unwrap();
        ed.open_path(&py_file).await.unwrap();
        let py_end = ed.active().rope.len_chars();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(py_end));
        ed.mode = Mode::Insert;
        ed.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE))
            .await;
        assert_eq!(
            ed.active().text(),
            "def greet():\n    return 1\n\ndef other():\n    ",
            "expected smart indent after Python def block opener"
        );
    }

    #[tokio::test]
    async fn e2e_hop_aligns_labels_on_wrapped_lines_and_following_lines() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wrapped.md");
        // Long line 0 wraps onto multiple screen rows at width 45, shifting line 1 down!
        let content = "- [x] alpha beta gamma delta epsilon zeta eta theta iota kappa\n- [x] TARGET_WORD after wrap\n";
        std::fs::write(&file, content).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.wrap = true;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Render base surface at narrow width 45 so line 0 definitely wraps
        let mut base = vee_ui::Surface::new(45, 15);
        ed.render(&mut base);

        let find_word_pos = |surf: &vee_ui::Surface, needle: &str| -> (u16, u16) {
            for y in 0..13u16 {
                let row: String = (0..45u16).map(|x| surf.cell_at(x, y).unwrap().ch).collect();
                if let Some(b) = row.find(needle) {
                    return (row[..b].chars().count() as u16, y);
                }
            }
            panic!("expected {needle:?} on rendered surface");
        };

        let (kappa_x, kappa_y) = find_word_pos(&base, "kappa");
        let (target_x, target_y) = find_word_pos(&base, "TARGET_WORD");
        assert!(
            kappa_y >= 1,
            "expected 'kappa' to wrap onto row >= 1, got y={kappa_y}"
        );
        assert!(
            target_y > kappa_y,
            "expected line 1 ('TARGET_WORD') below wrapped line 0 (y={target_y} <= {kappa_y})"
        );

        // Trigger `sd` (hop word) and verify labels sit directly on 'k' of `kappa` and 'T' of `TARGET_WORD`
        send_keys(&mut ed, &[key('s'), key('d')]).await;
        let hop = ed.hop.as_ref().expect("expected active hop session");
        let kappa_col = content.lines().next().unwrap().find("kappa").unwrap();
        let target_col = content.lines().nth(1).unwrap().find("TARGET_WORD").unwrap();
        let kappa_label = hop
            .targets
            .iter()
            .find(|t| t.line == 0 && t.col == kappa_col)
            .expect("expected hop target on wrapped 'kappa'")
            .label
            .clone();
        let target_label = hop
            .targets
            .iter()
            .find(|t| t.line == 1 && t.col == target_col)
            .expect("expected hop target on 'TARGET_WORD' below wrapped line")
            .label
            .clone();

        let mut hop_surf = vee_ui::Surface::new(45, 15);
        ed.render(&mut hop_surf);
        assert_eq!(
            hop_surf.cell_at(kappa_x, kappa_y).unwrap().ch,
            kappa_label.chars().next().unwrap(),
            "hop label for wrapped word 'kappa' must render at exact wrapped (x, y)"
        );
        assert_eq!(
            hop_surf.cell_at(target_x, target_y).unwrap().ch,
            target_label.chars().next().unwrap(),
            "hop label for 'TARGET_WORD' below wrapped line must render at exact shifted y"
        );
    }

    #[tokio::test]
    async fn e2e_ctrl_backspace_stays_on_current_line() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("block.rs");
        std::fs::write(&file, "foo {\n    \n}\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Move to line 1, append at end of 4-space indentation: `foo {\n    |\n}\n`
        send_keys(&mut ed, &[key('j'), key('A')]).await;
        assert_eq!(ed.mode, Mode::Insert);

        // First Ctrl+Backspace removes only the 4 spaces on line 1, leaving `foo {\n|\n}\n`
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().rope.to_string(), "foo {\n\n}\n");
        assert_eq!(ed.active().cursors.primary().head, 6);

        // Second Ctrl+Backspace at column 0 deletes only the newline, joining with `foo {`
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().rope.to_string(), "foo {\n}\n");
        assert_eq!(ed.active().cursors.primary().head, 5);
    }

    #[tokio::test]
    async fn e2e_indent_and_outdent_operators_normal_and_visual() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("indent.rs");
        std::fs::write(&file, "alpha\n\nbeta\ngamma\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.tab_size = 4;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        let shift_gt = KeyEvent::new(KeyCode::Char('>'), KeyModifiers::SHIFT);
        let shift_lt = KeyEvent::new(KeyCode::Char('<'), KeyModifiers::SHIFT);

        // 1. `>>` indents current line by 4 spaces and places cursor on first non-blank
        send_keys(&mut ed, &[shift_gt, shift_gt]).await;
        assert_eq!(ed.active().rope.to_string(), "    alpha\n\nbeta\ngamma\n");
        assert_eq!(ed.active().cursors.primary().head, 4);

        // 2. `<<` outdents current line back to col 0
        send_keys(&mut ed, &[shift_lt, shift_lt]).await;
        assert_eq!(ed.active().rope.to_string(), "alpha\n\nbeta\ngamma\n");
        assert_eq!(ed.active().cursors.primary().head, 0);

        // 3. `>G` indents all non-empty lines to EOF, leaving empty line untouched
        send_keys(
            &mut ed,
            &[
                shift_gt,
                KeyEvent::new(KeyCode::Char('G'), KeyModifiers::SHIFT),
            ],
        )
        .await;
        assert_eq!(
            ed.active().rope.to_string(),
            "    alpha\n\n    beta\n    gamma\n"
        );
        assert_eq!(ed.active().cursors.primary().head, 4);

        // 4. `2<<` outdents lines 0 and 1 (line 1 is empty, no-op)
        send_keys(&mut ed, &[key('2'), shift_lt, shift_lt]).await;
        assert_eq!(
            ed.active().rope.to_string(),
            "alpha\n\n    beta\n    gamma\n"
        );

        // 5. Visual-line `V j >` indents selected lines and returns to Normal mode;
        //    then `V j 2<` outdents twice (removing up to 8 spaces)
        send_keys(&mut ed, &[key('j'), key('j')]).await; // now on `    beta`
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
                key('j'),
                shift_gt,
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(
            ed.active().rope.to_string(),
            "alpha\n\n        beta\n        gamma\n"
        );

        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('V'), KeyModifiers::SHIFT),
                key('j'),
                key('2'),
                shift_lt,
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().rope.to_string(), "alpha\n\nbeta\ngamma\n");

        // 6. Operator + text object `>ip` indents paragraph (`beta` + `gamma`)
        send_keys(&mut ed, &[shift_gt, key('i'), key('p')]).await;
        assert_eq!(
            ed.active().rope.to_string(),
            "alpha\n\n    beta\n    gamma\n"
        );
    }

    #[tokio::test]
    async fn e2e_unfocused_window_clears_block_fill_for_empty_square_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("focus.rs");
        std::fs::write(&file, "hello world\n").unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Focused in Normal mode: relies on hardware Block cursor without painting solid
        // `theme.cursor_primary` over the cell (preventing double-inversion in terminals like foot).
        let mut surf = vee_ui::Surface::new(40, 10);
        let pos = ed.render(&mut surf).expect("cursor must be visible");
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
        assert_ne!(
            surf.cell_at(pos.0, pos.1).unwrap().style.bg,
            ed.theme.cursor_primary.bg,
            "normal mode must not double-invert primary cursor cell over hardware block cursor"
        );

        // Focused in Visual mode: cell keeps selection bg, not cursor_primary fill
        send_keys(&mut ed, &[key('v')]).await;
        let pos_vis = ed.render(&mut surf).expect("visual cursor must be visible");
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
        assert_eq!(
            surf.cell_at(pos_vis.0, pos_vis.1).unwrap().style.bg,
            ed.theme.selection.bg
        );
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;

        // Unfocused in Normal mode: no solid block fill (so terminal draws native empty square),
        // hardware cursor still positioned & Block shape
        ed.set_terminal_focused(false);
        let pos_unfocused = ed.render(&mut surf).expect("cursor must remain visible");
        assert_eq!(pos_unfocused, pos);
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
        assert_ne!(
            surf.cell_at(pos.0, pos.1).unwrap().style.bg,
            ed.theme.cursor_primary.bg,
            "unfocused window must not paint solid cursor_primary bg over terminal empty square"
        );

        // Unfocused in Insert mode: still requests Block hardware cursor for empty square
        send_keys(&mut ed, &[key('i')]).await;
        assert_eq!(ed.mode, Mode::Insert);
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);

        // Regaining focus restores Insert bar cursor and Normal Block hardware cursor
        ed.set_terminal_focused(true);
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Bar);
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.desired_cursor_shape(), CursorShape::Block);
        let pos_refocused = ed.render(&mut surf).expect("cursor must be visible");
        assert_eq!(pos_refocused, pos);
        assert_ne!(
            surf.cell_at(pos_refocused.0, pos_refocused.1)
                .unwrap()
                .style
                .bg,
            ed.theme.cursor_primary.bg
        );
    }

    #[tokio::test]
    async fn e2e_open_below_o_matches_insert_smart_enter_indentation() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();

        let mut ed = Editor::new(
            root.to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );

        // 1. Rust 4-space file: block opener, indented body line, closing brace, single-line `{}`
        let rs_file = root.join("main.rs");
        std::fs::write(&rs_file, "fn main() {\n    let a = 1;\n}\nfn empty() {}\n").unwrap();
        ed.open_path(&rs_file).await.unwrap();

        // `o` on `fn main() {` (cursor at col 0) -> inserts 4 spaces
        send_keys(
            &mut ed,
            &[
                key('o'),
                key('x'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "fn main() {\n    x\n    let a = 1;\n}\nfn empty() {}\n"
        );

        // `o` on `    let a = 1;` -> preserves 4 spaces
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                key('y'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "fn main() {\n    x\n    let a = 1;\n    y\n}\nfn empty() {}\n"
        );

        // `o` on closing `}` -> 0 spaces (must not over-indent after closed block)
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                key('z'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "fn main() {\n    x\n    let a = 1;\n    y\n}\nz\nfn empty() {}\n"
        );

        // `o` on `fn empty() {}` -> 0 spaces
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                key('w'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "fn main() {\n    x\n    let a = 1;\n    y\n}\nz\nfn empty() {}\nw\n"
        );

        // 2. Tab-indented Go file: `o` on `\tif true {` -> inserts `\t\t`
        let go_file = root.join("main.go");
        std::fs::write(&go_file, "func main() {\n\tif true {\n\t\treturn\n\t}\n}\n").unwrap();
        ed.open_path(&go_file).await.unwrap();
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                key('a'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "func main() {\n\tif true {\n\t\ta\n\t\treturn\n\t}\n}\n"
        );

        // 3. 2-space JS file: `o` on `  if (ok) {` -> inserts 4 spaces
        let js_file = root.join("app.js");
        std::fs::write(
            &js_file,
            "function f() {\n  if (ok) {\n    return 1;\n  }\n}\n",
        )
        .unwrap();
        ed.open_path(&js_file).await.unwrap();
        send_keys(
            &mut ed,
            &[
                key('j'),
                key('o'),
                key('b'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "function f() {\n  if (ok) {\n    b\n    return 1;\n  }\n}\n"
        );

        // 4. Python file: `o` on `def other():` -> inserts 4 spaces
        let py_file = root.join("app.py");
        std::fs::write(&py_file, "def greet():\n    return 1\n\ndef other():\n").unwrap();
        ed.open_path(&py_file).await.unwrap();
        let line3_start = ed.active().rope.line_to_char(3);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(line3_start));
        send_keys(
            &mut ed,
            &[
                key('o'),
                key('p'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "def greet():\n    return 1\n\ndef other():\n    p\n"
        );

        // 5. Multi-cursor `o` across two different lines
        let mc_file = root.join("multi.rs");
        std::fs::write(&mc_file, "fn a() {\n    let x = 1;\n}\n").unwrap();
        ed.open_path(&mc_file).await.unwrap();
        let l0 = ed.active().rope.line_to_char(0);
        let l1 = ed.active().rope.line_to_char(1);
        ed.active_mut().cursors =
            CursorSet::from_cursors(vec![Cursor::point(l0), Cursor::point(l1)], 0);
        send_keys(
            &mut ed,
            &[
                key('o'),
                key('m'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(
            ed.active().text(),
            "fn a() {\n    m\n    let x = 1;\n    m\n}\n"
        );
    }

    #[tokio::test]
    async fn e2e_indent_guides_and_focused_scope_color_change() {
        let dir = tempfile::tempdir().unwrap();
        let lua_file = dir.path().join("lualine.lua");
        let src = concat!(
            "return {\n",
            "  opts = function()\n",
            "    return {\n",
            "      options = {\n",
            "        icons = true,\n",
            "        disabl = {\n",
            "          stat = 1,\n",
            "        },\n",
            "      },\n",
            "    }\n",
            "  end,\n",
            "}\n",
        );
        std::fs::write(&lua_file, src).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.zen.start_enabled = false;
        cfg.show_line_numbers = false;
        cfg.show_signcolumn = false;
        cfg.listchars.enabled = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&lua_file).await.unwrap();

        // Cursor on 'o' of `options = {` (line 3, col 6)
        let opt_pos = ed.active().rope.line_to_char(3) + 6;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(opt_pos));

        let mut surface = Surface::new(60, 16);
        ed.render(&mut surface);

        // Line 4 (`        icons = true,`) has dim guides at cols 0, 2, 4 and focused scope guide at col 6
        for col in [0u16, 2, 4] {
            let c = surface.cell_at(col, 4).unwrap();
            assert_eq!(c.ch, '│');
            assert_eq!(c.style.fg, ed.theme.indent_guide.fg);
        }
        let scope_c = surface.cell_at(6, 4).unwrap();
        assert_eq!(scope_c.ch, '│');
        assert_eq!(scope_c.style.fg, ed.theme.indent_guide_scope.fg);

        // Move cursor to `stat = 1,` (line 6, col 10): focused scope shifts to col 8
        let stat_pos = ed.active().rope.line_to_char(6) + 10;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(stat_pos));
        ed.render(&mut surface);
        assert_eq!(surface.cell_at(8, 6).unwrap().ch, '│');
        assert_eq!(
            surface.cell_at(8, 6).unwrap().style.fg,
            ed.theme.indent_guide_scope.fg
        );
        assert_eq!(
            surface.cell_at(6, 6).unwrap().style.fg,
            ed.theme.indent_guide.fg
        );

        // Disabling indent guides hides them
        ed.config.indent.enabled = false;
        ed.render(&mut surface);
        assert_ne!(surface.cell_at(0, 4).unwrap().ch, '│');
        assert_ne!(surface.cell_at(6, 4).unwrap().ch, '│');
    }

    #[tokio::test]
    async fn e2e_insert_mode_undo_grouping_and_breaks() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("undo.txt");
        std::fs::write(&file, "hello").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Insert session (" world") undone in a single `u`, redone in a single `<C-r>`
        send_keys(
            &mut ed,
            &[
                key('A'),
                key(' '),
                key('w'),
                key('o'),
                key('r'),
                key('l'),
                key('d'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world");

        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello");

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world");

        // 2. `o` + typed text undone in a single `u`
        send_keys(
            &mut ed,
            &[
                key('o'),
                key('l'),
                key('i'),
                key('n'),
                key('e'),
                key('2'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\nline2");
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello world");

        // 3. `<C-g>u` splits an insert session into two undo blocks
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('!'),
                KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL),
                key('u'),
                key('?'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world!?");
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello world!");
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello world");

        // 4. Arrow-key movement inside Insert mode breaks undo block
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('a'),
                key('b'),
                KeyEvent::new(KeyCode::Left, KeyModifiers::NONE),
                key('X'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "hello worldaXb");
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello worldab");
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello world");
    }

    #[tokio::test]
    async fn e2e_insert_backspace_deletes_soft_tab_blocks() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("indent.rs");
        std::fs::write(&file, "").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.tab_size = 4;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // <Tab> inserts 4 spaces; single <BS> removes all 4
        send_keys(
            &mut ed,
            &[
                key('i'),
                KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "        ");

        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().text(), "    ");

        // Add 2 spaces (col 6): <BS> snaps back to col 4, next <BS> removes remaining 4
        send_keys(&mut ed, &[key(' '), key(' ')]).await;
        assert_eq!(ed.active().text(), "      ");
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().text(), "    ");
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().text(), "");

        // Regular characters and single space after text delete 1 char at a time
        send_keys(&mut ed, &[key('a'), key('b'), key(' ')]).await;
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().text(), "ab");
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().text(), "a");

        // 2-space indented buffer detects width 2 and deletes 2 spaces at a time
        let file2 = dir.path().join("two.lua");
        std::fs::write(&file2, "if true then\n  x = 1\n    \nend\n").unwrap();
        ed.open_path(&file2).await.unwrap();
        let line2_end = ed.active().rope.line_to_char(2) + 4;
        ed.active_mut().cursors = CursorSet::single(Cursor::point(line2_end));
        ed.mode = Mode::Insert;
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.active().rope.line(2).to_string(), "  \n");
    }

    #[tokio::test]
    async fn e2e_bracket_space_inserts_blank_lines_below_and_above() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("lines.txt");
        std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Move to "beta" col 2 ('t')
        send_keys(&mut ed, &[key('j'), key('l'), key('l')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 2)
        );

        // `]<Space>` inserts 1 blank line below and keeps cursor at (1, 2) in Normal mode
        send_keys(&mut ed, &[key(']'), key(' ')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "alpha\nbeta\n\ngamma\n");
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 2)
        );

        // `[<Space>` inserts 1 blank line above and keeps cursor on "beta" col 2 (now line 2)
        send_keys(&mut ed, &[key('['), key(' ')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "alpha\n\nbeta\n\ngamma\n");
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (2, 2)
        );

        // `2]<Space>` inserts 2 blank lines below in a single undoable transaction
        send_keys(&mut ed, &[key('2'), key(']'), key(' ')]).await;
        assert_eq!(ed.active().text(), "alpha\n\nbeta\n\n\n\ngamma\n");
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "alpha\n\nbeta\n\ngamma\n");

        // `]o` no longer inserts blank lines
        send_keys(&mut ed, &[key(']'), key('o')]).await;
        assert_eq!(ed.active().text(), "alpha\n\nbeta\n\ngamma\n");
    }

    #[tokio::test]
    async fn e2e_zz_and_half_page_scroll_centering_option() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("scroll.txt");
        let text: String = (0..100).map(|i| format!("line {i}\n")).collect();
        std::fs::write(&file, &text).unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.scrolloff = 2;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        ed.last_viewport_height = 20;

        // Move cursor to line 50 with scroll_line = 48
        let pos50 = ed.active().rope.line_to_char(50);
        ed.active_mut().cursors = CursorSet::single(Cursor::point(pos50));
        ed.active_mut().scroll_line = 48;

        // `zz` centers line 50 in viewport of height 20 -> scroll_line = 40
        send_keys(&mut ed, &[key('z'), key('z')]).await;
        assert_eq!(ed.active().scroll_line, 40);

        // `zt` puts line 50 at top + scrolloff(2) -> scroll_line = 48
        send_keys(&mut ed, &[key('z'), key('t')]).await;
        assert_eq!(ed.active().scroll_line, 48);

        // `zb` puts line 50 at bottom - scrolloff(2) -> scroll_line = 50 + 3 - 20 = 33
        send_keys(&mut ed, &[key('z'), key('b')]).await;
        assert_eq!(ed.active().scroll_line, 33);

        // With center_on_half_page_scroll = false, half_page_down shifts scroll_line by +10
        ed.config.center_on_half_page_scroll = false;
        ed.active_mut().scroll_line = 45;
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('d'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            60
        );
        assert_eq!(ed.active().scroll_line, 55); // shifted by +10, NOT centered to 50

        // With center_on_half_page_scroll = true, half_page_up centers cursor
        ed.config.center_on_half_page_scroll = true;
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('u'), KeyModifiers::ALT)],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head)
                .0,
            50
        );
        assert_eq!(ed.active().scroll_line, 40); // centered to 50 - 10
    }

    #[tokio::test]
    async fn e2e_gcc_and_visual_gc_toggle_comments_across_languages() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        // 1. Rust: gcc comments and uncomments, 2gcc comments 2 lines at min indent, undo in 1 step
        let rs = dir.path().join("main.rs");
        std::fs::write(&rs, "fn main() {\n    let x = 1;\n        let y = 2;\n}\n").unwrap();
        ed.open_path(&rs).await.unwrap();

        send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().rope.line(0).to_string(), "// fn main() {\n");
        send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().rope.line(0).to_string(), "fn main() {\n");

        // Move to line 1 and run `2gcc`
        send_keys(&mut ed, &[key('j'), key('2'), key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().rope.line(1).to_string(), "    // let x = 1;\n");
        assert_eq!(
            ed.active().rope.line(2).to_string(),
            "    //     let y = 2;\n"
        );
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().rope.line(1).to_string(), "    let x = 1;\n");
        assert_eq!(ed.active().rope.line(2).to_string(), "        let y = 2;\n");

        // Visual-line `Vjgc` comments and `Vjgc` uncomments
        send_keys(&mut ed, &[key('V'), key('j'), key('g'), key('c')]).await;
        assert_eq!(ed.active().rope.line(1).to_string(), "    // let x = 1;\n");
        assert_eq!(
            ed.active().rope.line(2).to_string(),
            "    //     let y = 2;\n"
        );
        send_keys(&mut ed, &[key('V'), key('j'), key('g'), key('c')]).await;
        assert_eq!(ed.active().rope.line(1).to_string(), "    let x = 1;\n");
        assert_eq!(ed.active().rope.line(2).to_string(), "        let y = 2;\n");

        // 2. Python (`#`)
        let py = dir.path().join("app.py");
        std::fs::write(&py, "x = 1\n").unwrap();
        ed.open_path(&py).await.unwrap();
        send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().text(), "# x = 1\n");
        send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().text(), "x = 1\n");

        // 3. HTML (`<!-- ... -->`)
        let html = dir.path().join("index.html");
        std::fs::write(&html, "  <div>hi</div>\n").unwrap();
        ed.open_path(&html).await.unwrap();
        send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().text(), "  <!-- <div>hi</div> -->\n");
        send_keys(&mut ed, &[key('g'), key('c'), key('c')]).await;
        assert_eq!(ed.active().text(), "  <div>hi</div>\n");
    }

    #[tokio::test]
    async fn e2e_cmdline_navigation_and_history() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("cmd.txt");
        std::fs::write(&file, "hello\n").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Execute two Ex commands to populate history
        ed.execute_ex_command("set wrap").await;
        ed.execute_ex_command("set nowrap").await;
        assert_eq!(ed.cmd_history, vec!["set wrap", "set nowrap"]);

        // Enter `:` mode, type "foo bar baz", navigate with <A-b>, <A-h>, <Home>, <End>, insert mid-line
        send_keys(&mut ed, &[key(':')]).await;
        for ch in "foo bar baz".chars() {
            ed.handle_key(key(ch)).await;
        }
        assert_eq!(ed.cmd_input, "foo bar baz");
        assert_eq!(ed.cmd_cursor, 11);

        // `<A-b>` jumps to start of "baz" (8), `<A-h>` moves to 7, insert 'X'
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('b'), KeyModifiers::ALT),
                KeyEvent::new(KeyCode::Char('h'), KeyModifiers::ALT),
                key('X'),
            ],
        )
        .await;
        assert_eq!(ed.cmd_input, "foo barX baz");
        assert_eq!(ed.cmd_cursor, 8);

        // Verify rendered cursor column matches prefix(1) + cmd_cursor(8) = 9
        let mut surface = Surface::new(40, 10);
        let cur = ed.render(&mut surface).unwrap();
        assert_eq!(cur.0, 9);

        // `<C-a>` -> start, `<C-d>` deletes "foo " forward, `<C-e>` -> end, `<C-w>` deletes "baz" backward
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL),
                KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL),
            ],
        )
        .await;
        assert_eq!(ed.cmd_input, "barX ");

        // `<Esc>` clears and exits; re-enter `:` and recall history with `<Up>` / `<Down>`
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        send_keys(
            &mut ed,
            &[key(':'), KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)],
        )
        .await;
        assert_eq!(ed.cmd_input, "set nowrap");
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Up, KeyModifiers::NONE)]).await;
        assert_eq!(ed.cmd_input, "set wrap");
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)]).await;
        assert_eq!(ed.cmd_input, "set nowrap");
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Down, KeyModifiers::NONE)]).await;
        assert_eq!(ed.cmd_input, "");
    }

    #[tokio::test]
    async fn e2e_extended_command_mode_q_colon() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("extcmd.txt");
        std::fs::write(&file, "foo bar foo\n").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        let orig_buf = ed.active_buffer;

        // Seed history with one command
        ed.execute_ex_command("set wrap").await;
        assert_eq!(ed.windows.window_count(), 1);

        // Press `q:` -> opens split below with BufferKind::CommandWindow and history
        send_keys(&mut ed, &[key('q'), key(':')]).await;
        assert_eq!(ed.windows.window_count(), 2);
        assert!(matches!(ed.active().kind, BufferKind::CommandWindow));
        assert!(ed.active().text().contains("set wrap"));

        // Enter Insert mode, type a substitution command, press <Esc> -> stays in CommandWindow in Normal mode!
        send_keys(&mut ed, &[key('i')]).await;
        for ch in "%s/foo/baz/g".chars() {
            ed.handle_key(key(ch)).await;
        }
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert!(matches!(ed.active().kind, BufferKind::CommandWindow));
        assert_eq!(ed.windows.window_count(), 2);

        // Save buffer (`:w`) -> executes `%s/foo/baz/g` on original buffer and closes split
        ed.execute_ex_command("w").await;
        assert_eq!(ed.windows.window_count(), 1);
        assert_eq!(ed.active_buffer, orig_buf);
        assert_eq!(ed.active().text(), "baz bar baz\n");

        // Open `q:` again and close with `:q` without executing
        send_keys(&mut ed, &[key('q'), key(':')]).await;
        assert_eq!(ed.windows.window_count(), 2);
        ed.execute_ex_command("q").await;
        assert_eq!(ed.windows.window_count(), 1);
        assert_eq!(ed.active_buffer, orig_buf);
    }

    #[tokio::test]
    async fn e2e_diagnostic_float_popup_and_double_press_focus() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("diag.rs");
        std::fs::write(&file, "let x: i32 = \"oops\";\nlet ok = 1;\n").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();
        ed.last_surface_size = (80, 24);
        let orig_buf = ed.active_buffer;

        ed.active_mut().diagnostics = vec![
            vee_core::Diagnostic {
                line: 0,
                col: 13,
                end_line: 0,
                end_col: 19,
                severity: DiagnosticSeverity::Warning,
                message: "unused variable `x`".into(),
                source: Some("rustc".into()),
                code: Some("unused_variables".into()),
            },
            vee_core::Diagnostic {
                line: 0,
                col: 13,
                end_line: 0,
                end_col: 19,
                severity: DiagnosticSeverity::Error,
                message: "mismatched types: expected `i32`, found `&str` because this string literal cannot be assigned to an integer binding".into(),
                source: Some("rust-analyzer".into()),
                code: Some("E0308".into()),
            },
        ];

        // `<leader>e` opens DiagnosticFloat popup with Error sorted before Warning and wrapped text
        send_keys(&mut ed, &[key(' '), key('e')]).await;
        let popup = ed
            .cursor_popup
            .as_ref()
            .expect("diagnostic float should open");
        assert_eq!(popup.kind, CursorPopupKind::DiagnosticFloat);
        assert!(!popup.focused);
        let popup_text = ed.buffers[&popup.buffer_id].text();
        let err_idx = popup_text.find("ERROR [rust-analyzer E0308]").unwrap();
        let warn_idx = popup_text.find("WARN [rustc unused_variables]").unwrap();
        assert!(
            err_idx < warn_idx,
            "errors should be sorted before warnings"
        );
        assert!(popup_text.lines().all(|l| l.chars().count() <= 80));

        // Second `<leader>e` focuses the popup; `<Esc>` dismisses and restores parent buffer
        send_keys(&mut ed, &[key(' '), key('e')]).await;
        assert!(ed.cursor_popup.as_ref().unwrap().focused);
        assert_ne!(ed.active_buffer, orig_buf);

        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert!(ed.cursor_popup.is_none());
        assert_eq!(ed.active_buffer, orig_buf);

        // On a line without diagnostics, `<leader>e` shows status message and does not open popup
        send_keys(&mut ed, &[key('j'), key(' '), key('e')]).await;
        assert!(ed.cursor_popup.is_none());
        assert!(ed.status_message.contains("No diagnostics"));
    }

    #[tokio::test]
    async fn e2e_auto_save_modes_and_safety_guards() {
        use crate::config::AutoSaveMode;

        // 1. Config TOML parsing of enum values
        let parsed = EditorConfig::from_toml_str(
            "[auto_save]\nmode = \"on_mode_change\"\ndelay_ms = 250\nformat_on_auto_save = true\n",
        )
        .unwrap();
        assert_eq!(parsed.auto_save.mode, AutoSaveMode::OnModeChange);
        assert_eq!(parsed.auto_save.delay_ms, 250);
        assert!(parsed.auto_save.format_on_auto_save);

        let dir = tempdir().unwrap();
        let f1 = dir.path().join("a.txt");
        let f2 = dir.path().join("b.txt");
        std::fs::write(&f1, "hello").unwrap();
        std::fs::write(&f2, "other").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.auto_save.mode = AutoSaveMode::OnModeChange;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let id1 = ed.open_path(&f1).await.unwrap();
        let id2 = ed.open_path(&f2).await.unwrap();
        ed.switch_buffer(id1);

        // 2. OnModeChange: entering Insert + typing + leaving to Normal saves immediately
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('!'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(!ed.active().dirty);
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!");

        // 3. OnFocusLost: stays dirty after InsertLeave, saves when focus is lost
        ed.execute_ex_command("set autosave=on_focus_lost").await;
        assert_eq!(ed.config.auto_save.mode, AutoSaveMode::OnFocusLost);
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('?'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().dirty);
        ed.set_terminal_focused(false);
        assert!(!ed.active().dirty);
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!?");

        // 4. OnBufferSwitch: switching away saves dirty previous buffer
        ed.config.auto_save.mode = AutoSaveMode::OnBufferSwitch;
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('2'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().dirty);
        ed.switch_buffer(id2);
        assert!(!ed.buffers[&id1].dirty);
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!?2");

        // 5. AfterDelay: saves once delay_ms elapses on poll_lsp_events()
        ed.switch_buffer(id1);
        ed.config.auto_save.mode = AutoSaveMode::AfterDelay;
        ed.config.auto_save.delay_ms = 0;
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('3'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.active().dirty);
        ed.poll_lsp_events();
        assert!(!ed.active().dirty);
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "hello!?23");

        // 6. Safety guard: Scratch buffers are never auto-saved
        let scratch = ed.create_buffer(BufferKind::Scratch("tmp".into()), "x");
        ed.switch_buffer(scratch);
        send_keys(
            &mut ed,
            &[
                key('A'),
                key('y'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(!ed.auto_save_buffer(scratch));
    }

    #[tokio::test]
    async fn e2e_lsp_workspace_edit_multifile_and_utf16_and_code_action_menu() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("a.rs");
        let f2 = dir.path().join("b.rs");
        // Line 0 contains a 4-byte emoji (2 UTF-16 code units!) before `foo`
        std::fs::write(&f1, "let s = \"🦀\"; let foo = 1;\n").unwrap();
        std::fs::write(&f2, "fn use_foo() { foo }\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let id1 = ed.open_path(&f1).await.unwrap();

        // Compute UTF-16 column of `foo` in f1: `let s = "` (9) + `🦀` (2 UTF-16) + `"; let ` (7) = 18
        let edit = vee_lsp::WorkspaceEdit {
            file_edits: vec![
                (
                    f1.clone(),
                    vec![vee_lsp::LspTextEdit {
                        start_line: 0,
                        start_col: 18,
                        end_line: 0,
                        end_col: 21,
                        new_text: "bar".into(),
                    }],
                ),
                (
                    f2.clone(),
                    vec![vee_lsp::LspTextEdit {
                        start_line: 0,
                        start_col: 15,
                        end_line: 0,
                        end_col: 18,
                        new_text: "bar".into(),
                    }],
                ),
            ],
            resource_ops: Vec::new(),
        };

        let (files, edits) = ed.apply_workspace_edit(edit, "LSP rename");
        assert_eq!((files, edits), (2, 2));
        assert_eq!(ed.buffers[&id1].text(), "let s = \"🦀\"; let bar = 1;\n");

        // Unopened file f2 was loaded as an undoable dirty buffer with the edit applied
        let id2 = ed
            .buffers
            .iter()
            .find_map(|(&id, b)| (b.kind.file_path() == Some(f2.as_path())).then_some(id))
            .expect("f2 should be loaded into buffers");
        assert_eq!(ed.buffers[&id2].text(), "fn use_foo() { bar }\n");
        assert!(ed.buffers[&id2].dirty);

        // Undo reverts f1 cleanly in 1 step
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.buffers[&id1].text(), "let s = \"🦀\"; let foo = 1;\n");

        // Code action menu navigation (`j` + `<CR>`) applies selected extract action
        ed.open_code_action_menu(
            "LSP Extract".into(),
            "rust".into(),
            vec![
                vee_lsp::CodeActionItem {
                    title: "Extract variable".into(),
                    kind: Some("refactor.extract".into()),
                    is_preferred: false,
                    edit: None,
                    command: None,
                    raw: serde_json::Value::Null,
                },
                vee_lsp::CodeActionItem {
                    title: "Extract into function".into(),
                    kind: Some("refactor.extract".into()),
                    is_preferred: true,
                    edit: Some(vee_lsp::WorkspaceEdit {
                        file_edits: vec![(
                            f1.clone(),
                            vec![vee_lsp::LspTextEdit {
                                start_line: 0,
                                start_col: 24,
                                end_line: 0,
                                end_col: 25,
                                new_text: "compute()".into(),
                            }],
                        )],
                        resource_ops: Vec::new(),
                    }),
                    command: None,
                    raw: serde_json::Value::Null,
                },
            ],
        );
        assert!(ed.code_action_menu.is_some());
        send_keys(
            &mut ed,
            &[key('j'), KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
        )
        .await;
        assert!(ed.code_action_menu.is_none());
        assert!(ed.overlay.is_none());
        assert_eq!(
            ed.buffers[&id1].text(),
            "let s = \"🦀\"; let foo = compute();\n"
        );
    }

    #[tokio::test]
    async fn e2e_lsp_rename_uses_editable_floating_buffer_popup() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("rename.rs");
        std::fs::write(&file, "let old_name = 1;\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let orig_buf = ed.open_path(&file).await.unwrap();

        // Open rename buffer popup pre-filled with a short symbol "x":
        // top border must fit the full `Rename [focused]` title without truncating `focused`.
        ed.open_lsp_rename_popup("x".into());
        let mut surf = Surface::new(60, 14);
        ed.render(&mut surf);
        let rendered_rows: Vec<String> = (0..14)
            .map(|y| (0..60).map(|x| surf.cell_at(x, y).unwrap().ch).collect())
            .collect();
        assert!(
            rendered_rows.iter().any(|r| r.contains("Rename [focused]")),
            "focused rename popup must display full `Rename [focused]` title, got:\n{}",
            rendered_rows.join("\n")
        );

        // Open rename buffer popup pre-filled with "old_name"
        ed.open_lsp_rename_popup("old_name".into());
        assert_eq!(ed.mode, Mode::Insert);
        let popup = ed
            .cursor_popup
            .as_ref()
            .expect("rename popup should be open");
        assert_eq!(popup.kind, CursorPopupKind::LspRename);
        assert!(popup.focused);
        assert_ne!(ed.active_buffer, orig_buf);
        assert_eq!(ed.active().text(), "old_name");

        // Type in Insert mode
        send_keys(&mut ed, &[key('_'), key('v'), key('2')]).await;
        assert_eq!(ed.active().text(), "old_name_v2");
        assert_eq!(ed.buffers[&orig_buf].text(), "let old_name = 1;\n");

        // `<Esc>` exits Insert -> Normal mode inside the rename buffer popup (does not cancel yet)
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert!(ed.cursor_popup.is_some());
        assert_ne!(ed.active_buffer, orig_buf);

        // Full Vim motions work inside the rename popup (`0` then `c$` -> "new_name")
        send_keys(&mut ed, &[key('0'), key('c'), key('$')]).await;
        for ch in "new_name".chars() {
            ed.handle_key(key(ch)).await;
        }
        assert_eq!(ed.active().text(), "new_name");

        // `<Esc>` to Normal then `<Esc>` again cancels and restores parent buffer
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert!(ed.cursor_popup.is_none());
        assert_eq!(ed.active_buffer, orig_buf);
        assert_eq!(ed.mode, Mode::Normal);

        // Re-open and press `<CR>` in Insert mode -> confirms and dismisses popup cleanly
        ed.open_lsp_rename_popup("old_name".into());
        send_keys(
            &mut ed,
            &[key('2'), KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
        )
        .await;
        assert!(ed.cursor_popup.is_none());
        assert_eq!(ed.active_buffer, orig_buf);
        assert_eq!(ed.mode, Mode::Normal);
    }

    #[tokio::test]
    async fn e2e_insert_ctrl_w_deletes_word_backward() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("ctrl_w.txt");
        std::fs::write(&file, "hello world\n    foo bar\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Move to line 1 ("    foo bar") and append at end
        send_keys(&mut ed, &[key('j'), key('A')]).await;
        assert_eq!(ed.mode, Mode::Insert);

        // First `<C-w>` deletes "bar"
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\n    foo \n");

        // Second `<C-w>` deletes "foo "
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\n    \n");

        // Third `<C-w>` deletes leading spaces without crossing the newline
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\n\n");

        // Fourth `<C-w>` at column 0 deletes only the preceding newline
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "hello world\n");

        // `<C-w>` also works inside the floating LSP rename buffer popup
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        ed.open_lsp_rename_popup("my_var".into());
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Char('w'), KeyModifiers::CONTROL)],
        )
        .await;
        assert_eq!(ed.active().text(), "");
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
    }

    #[tokio::test]
    async fn e2e_subword_visual_motions_vis_and_vas() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("subword.rs");
        std::fs::write(&file, "let camelCaseName = snake_case_end;\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Move onto `Case` in `camelCaseName` (col 9) and run `visd` -> deletes only `Case`
        ed.active_mut().cursors = CursorSet::single(Cursor::point(9));
        send_keys(&mut ed, &[key('v'), key('i'), key('s')]).await;
        assert_eq!(ed.mode, Mode::Visual);
        let c = ed.active().cursors.primary();
        assert_eq!((c.anchor, c.head), (9, 12)); // "Case" inclusive
        send_keys(&mut ed, &[key('d')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "let camelName = snake_case_end;\n");

        // Move onto `snake` and run `vasd` -> deletes `snake_`
        let snake_col = ed.active().text().find("snake").unwrap();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(snake_col + 2));
        send_keys(&mut ed, &[key('v'), key('a'), key('s'), key('d')]).await;
        assert_eq!(ed.active().text(), "let camelName = case_end;\n");

        // Move onto `end` (last segment) and run `vasd` -> deletes `_end`
        let end_col = ed.active().text().find("end").unwrap();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(end_col + 1));
        send_keys(&mut ed, &[key('v'), key('a'), key('s'), key('d')]).await;
        assert_eq!(ed.active().text(), "let camelName = case;\n");
    }

    #[tokio::test]
    async fn e2e_cmp_down_inserts_immediately_and_tab_inserts_first_completion() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("cmp_sel.txt");
        // Proximity puts `alpha_one` closest, then `alpha_two`
        std::fs::write(&file, "let alpha_two = 2;\nlet alpha_one = 1;\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        let find_cmp_corner = |ed: &mut Editor| -> (u16, u16, u16) {
            let mut surf = Surface::new(80, 20);
            let (_, cy) = ed.render(&mut surf).expect("cursor should be visible");
            for y in 0..20u16 {
                for x in 0..80u16 {
                    if surf.cell_at(x, y).unwrap().ch == '╭' {
                        return (x, y, cy);
                    }
                }
            }
            panic!("cmp rounded border top-left corner not found");
        };

        // Open line at end and type `al` -> popup opens below cursor with first item preselected
        send_keys(&mut ed, &[key('G'), key('o'), key('a'), key('l')]).await;
        assert_eq!(ed.mode, Mode::Insert);
        let (x_al, y_al, cy_al) = find_cmp_corner(&mut ed);
        assert_eq!(y_al, cy_al + 1, "cmp must open below cursor");

        // Type `p` -> `alp`: popup left anchor & row MUST NOT move as query grows
        send_keys(&mut ed, &[key('p')]).await;
        let (x_alp, y_alp, _) = find_cmp_corner(&mut ed);
        assert_eq!(
            (x_alp, y_alp),
            (x_al, y_al),
            "cmp left edge must stick where opened"
        );

        let cmp = ed.cmp.as_ref().expect("cmp popup should be visible");
        assert_eq!(cmp.selected, 0);
        assert!(!cmp.inserted);
        assert!(cmp.items.len() >= 2);
        let first = cmp.items[0].label.clone();
        let second = cmp.items[1].label.clone();
        assert_eq!(first, "alpha_one");
        assert_eq!(second, "alpha_two");
        assert!(ed.active().text().ends_with("\nalp\n") || ed.active().text().ends_with("\nalp"));

        // Press `<Down>` #1: moves from preselected item 0 to item 1 and inserts `alpha_two` right away,
        // while popup left anchor STILL sticks to the opening column
        ed.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            .await;
        let (x_down, y_down, _) = find_cmp_corner(&mut ed);
        assert_eq!(
            (x_down, y_down),
            (x_al, y_al),
            "cmp left edge must not move on <Down>"
        );
        assert_eq!(ed.cmp.as_ref().map(|c| c.selected), Some(1));
        assert!(ed.cmp.as_ref().unwrap().inserted);
        assert!(
            ed.active().text().contains(&format!("\n{second}")),
            "first <Down> from preselected 0 must immediately insert item 1, got: {:?}",
            ed.active().text()
        );

        // Press `<Up>`: moves back to item 0 and replaces `alpha_two` with `alpha_one` right away
        ed.handle_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE))
            .await;
        assert_eq!(ed.cmp.as_ref().map(|c| c.selected), Some(0));
        assert!(ed.active().text().contains(&format!("\n{first}")));

        // Press `<C-e>`: aborts and restores original `alp`
        ed.handle_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::CONTROL))
            .await;
        assert!(ed.cmp.is_none());
        assert!(
            ed.active().text().ends_with("\nalp\n") || ed.active().text().ends_with("\nalp"),
            "<C-e> must restore original prefix, got: {:?}",
            ed.active().text()
        );

        // Re-trigger and press `<Tab>` with item 0 preselected -> inserts FIRST completion and closes popup
        ed.trigger_cmp(true).await;
        assert_eq!(ed.cmp.as_ref().map(|c| c.selected), Some(0));
        assert!(!ed.cmp.as_ref().unwrap().inserted);
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        assert!(ed.cmp.is_none());
        assert!(
            ed.active().text().contains(&format!("\n{first}")),
            "<Tab> must insert first completion, got: {:?}",
            ed.active().text()
        );

        // Type ` alp`, press `<Down>` once (moves 0 -> 1 and inserts `alpha_two`), then `<Tab>` -> confirms without duplicating
        send_keys(&mut ed, &[key(' '), key('a'), key('l'), key('p')]).await;
        ed.handle_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE))
            .await;
        ed.handle_key(KeyEvent::new(KeyCode::Tab, KeyModifiers::NONE))
            .await;
        assert!(ed.cmp.is_none());
        assert!(
            ed.active().text().contains(&format!("\n{first} {second}")),
            "<Tab> after <Down> must confirm without duplicating, got: {:?}",
            ed.active().text()
        );
    }

    #[tokio::test]
    async fn treesitter_picker_filters_catalog_and_renders_notifications() {
        let dir = tempfile::tempdir().unwrap();
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            EditorConfig::default(),
            LanguagesConfig::default(),
            false,
        );
        ed.ts_catalog = Some(vec![
            ParserSpec {
                name: "json".into(),
                url: "https://github.com/tree-sitter/tree-sitter-json".into(),
                revision: Some("abc".into()),
                branch: None,
                location: None,
                generate: false,
            },
            ParserSpec {
                name: "rust".into(),
                url: "https://github.com/tree-sitter/tree-sitter-rust".into(),
                revision: Some("def".into()),
                branch: None,
                location: None,
                generate: false,
            },
            ParserSpec {
                name: "zig".into(),
                url: "https://github.com/tree-sitter-grammars/tree-sitter-zig".into(),
                revision: Some("ghi".into()),
                branch: None,
                location: None,
                generate: false,
            },
        ]);

        ed.execute_ex_command("treesitter").await;
        assert_eq!(
            ed.finder.as_ref().map(|f| f.kind),
            Some(PickerKind::TreeSitter)
        );
        assert_eq!(ed.finder.as_ref().unwrap().filtered.len(), 3);

        // Fuzzy filter down to "rust"
        send_keys(&mut ed, &[key('r'), key('u'), key('s'), key('t')]).await;
        let filtered = &ed.finder.as_ref().unwrap().filtered;
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].relative_path.as_deref(), Some("rust"));

        // Close picker and verify toast notification lifecycle & rendering
        ed.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE))
            .await;
        assert!(ed.finder.is_none());

        ed.upsert_notification(
            Some("ts:rust".into()),
            "Tree-sitter",
            "rust installed & parsed",
            NotificationLevel::Success,
            Some(std::time::Duration::from_secs(4)),
        );
        assert_eq!(ed.active_notification_toasts().len(), 1);
        let mut surface = Surface::new(100, 30);
        ed.render(&mut surface);
        let rendered: String = (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| surface.cell_at(x, y).map(|c| c.ch).unwrap_or(' '))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("rust installed & parsed"));
    }

    #[tokio::test]
    async fn e2e_wa_writes_all_dirty_buffers_and_guards_disk_conflicts() {
        let dir = tempdir().unwrap();
        let f1 = dir.path().join("one.txt");
        let f2 = dir.path().join("two.txt");
        let f3 = dir.path().join("three.txt");
        std::fs::write(&f1, "one\n").unwrap();
        std::fs::write(&f2, "two\n").unwrap();
        std::fs::write(&f3, "three\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let id1 = ed.open_path(&f1).await.unwrap();
        let id2 = ed.open_path(&f2).await.unwrap();
        let id3 = ed.open_path(&f3).await.unwrap();

        // `:wa` when nothing is dirty emits no notification.
        ed.execute_ex_command("wa").await;
        assert!(ed.status_message.contains("No modified buffers"));
        assert!(ed.active_notification_toasts().is_empty());

        // Modify buffers 1 and 2 (simulating multi-file edits / LSP rename); leave buffer 3 clean.
        ed.apply_tx_to_buffer(
            id1,
            Transaction::from_changes(vec![Change::insert(0, "edited_")]),
            "edit1",
            Assoc::After,
        );
        ed.apply_tx_to_buffer(
            id2,
            Transaction::from_changes(vec![Change::insert(0, "edited_")]),
            "edit2",
            Assoc::After,
        );
        assert!(ed.buffers[&id1].dirty);
        assert!(ed.buffers[&id2].dirty);
        assert!(!ed.buffers[&id3].dirty);

        // `:wa` writes both dirty file buffers, marks them clean, and shows a notification.
        ed.execute_ex_command("wa").await;
        assert!(!ed.buffers[&id1].dirty);
        assert!(!ed.buffers[&id2].dirty);
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "edited_one\n");
        assert_eq!(std::fs::read_to_string(&f2).unwrap(), "edited_two\n");
        assert!(ed.status_message.contains("Wrote 2 buffers"));
        let toasts = ed.active_notification_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].title, "Write All");
        assert_eq!(toasts[0].message, "Saved 2 files");
        assert_eq!(toasts[0].level, NotificationLevel::Success);

        // Running `:wa` again when nothing is dirty is a clean no-op and does not add a notification.
        ed.notifications.clear();
        ed.execute_ex_command("wa").await;
        assert!(ed.status_message.contains("No modified buffers"));
        assert!(ed.active_notification_toasts().is_empty());

        // External disk change on f1 + in-memory edits on f1 & f3:
        // `:wa` saves f3 and skips f1 with a conflict warning; `:wa!` force-writes f1.
        ed.apply_tx_to_buffer(
            id1,
            Transaction::from_changes(vec![Change::insert(0, "local_")]),
            "edit1b",
            Assoc::After,
        );
        ed.apply_tx_to_buffer(
            id3,
            Transaction::from_changes(vec![Change::insert(0, "edited_")]),
            "edit3",
            Assoc::After,
        );
        // Simulate external modification by backdating recorded mtime.
        ed.buffer_mtimes.insert(
            id1,
            std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1),
        );

        ed.execute_ex_command("wa").await;
        assert!(!ed.buffers[&id3].dirty);
        assert_eq!(std::fs::read_to_string(&f3).unwrap(), "edited_three\n");
        assert!(ed.buffers[&id1].dirty);
        assert!(ed.status_message.contains("Wrote 1 buffer"));
        assert!(ed.status_message.contains("1 skipped"));

        ed.execute_ex_command("wa!").await;
        assert!(!ed.buffers[&id1].dirty);
        assert_eq!(std::fs::read_to_string(&f1).unwrap(), "local_edited_one\n");

        // `:wqa` writes remaining dirty buffer and sets should_quit.
        ed.apply_tx_to_buffer(
            id2,
            Transaction::from_changes(vec![Change::insert(0, "final_")]),
            "edit2b",
            Assoc::After,
        );
        ed.execute_ex_command("wqa").await;
        assert!(!ed.buffers[&id2].dirty);
        assert_eq!(std::fs::read_to_string(&f2).unwrap(), "final_edited_two\n");
        assert!(ed.should_quit);
    }

    #[tokio::test]
    async fn e2e_unknown_ex_command_notifies_user() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );

        ed.execute_ex_command("doesnotexist").await;
        assert_eq!(ed.status_message, "Not an editor command: doesnotexist");

        let toasts = ed.active_notification_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].title, "Command");
        assert_eq!(toasts[0].message, "Not an editor command: doesnotexist");
        assert_eq!(toasts[0].level, NotificationLevel::Error);

        let mut surface = Surface::new(100, 30);
        ed.render(&mut surface);
        let rendered: String = (0..30)
            .map(|y| {
                (0..100)
                    .map(|x| surface.cell_at(x, y).map(|c| c.ch).unwrap_or(' '))
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(rendered.contains("Not an editor command: doesnotexist"));

        // Second unknown command updates the toast in-place instead of stacking.
        ed.execute_ex_command("stillinvalid").await;
        let toasts = ed.active_notification_toasts();
        assert_eq!(toasts.len(), 1);
        assert_eq!(toasts[0].message, "Not an editor command: stillinvalid");
    }

    #[tokio::test]
    async fn e2e_gm_ignores_brackets_inside_strings_and_comments() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("sample.rs");
        let src = concat!(
            "fn demo() {\n",
            "    let a = \"}\";\n",
            "    let b = r#\"{\"#;\n",
            "    let c = '}';\n",
            "    // }\n",
            "    let s = \"inner (ok) }\";\n",
            "}\n",
        );
        std::fs::write(&file, src).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        if let Some(home) = std::env::var_os("HOME") {
            let nvim_parsers = PathBuf::from(&home).join(".local/share/nvim/site/parser");
            if nvim_parsers.is_dir() {
                cfg.treesitter.parser_dirs.push(nvim_parsers);
            }
        }

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // Only run Tree-sitter assertions if the rust parser is installed in this environment.
        let active_id = ed.active_buffer;
        if !ed
            .syntax_states
            .get(&active_id)
            .is_some_and(|st| st.has_tree())
        {
            return;
        }

        // Move to `{` on line 0 (`fn demo() {`) and press `gm` -> must jump to `}` on line 6,
        // NOT `}` inside `"}"` on line 1.
        send_keys(&mut ed, &[key('f'), key('{'), key('g'), key('m')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (6, 0)
        );

        // From `}` on line 6, press `gm` -> must jump back to `{` on line 0,
        // NOT `{` inside `r#"{"#` on line 2.
        send_keys(&mut ed, &[key('g'), key('m')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (0, 10)
        );

        // Inside string `"inner (ok) }"` on line 5, `gm` on `(` jumps to `)` within the string.
        send_keys(
            &mut ed,
            &[key('5'), key('j'), key('0'), key('f'), key('('), key('g'), key('m')],
        )
        .await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (5, 22)
        );

        // Stray `}` inside the same string does NOT jump out to `{` on line 0.
        send_keys(&mut ed, &[key('f'), key('}'), key('g'), key('m')]).await;
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (5, 24)
        );
    }

    #[tokio::test]
    async fn e2e_visual_m_multicursor_regex_match() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("mc_match.txt");
        std::fs::write(&file, "foo1 bar2\nbaz3 foo4\nfoo5 keep6\n").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg.clone(),
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Visual-Line select lines 0..=1, press `M`, type `\d+`
        send_keys(&mut ed, &[key('V'), key('j'), key('M')]).await;
        assert_eq!(
            ed.mode,
            Mode::Command(CmdKind::MulticursorMatch {
                visual_kind: VisualKind::Line
            })
        );
        send_keys(&mut ed, &[key('\\'), key('d'), key('+')]).await;
        // Live preview highlights all 4 digits in lines 0..=1, NOT line 2
        assert_eq!(ed.incsearch_matches.len(), 4);

        // Confirm with <Enter> -> 4 visual cursors on 1, 2, 3, 4
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)]).await;
        assert_eq!(ed.mode, Mode::Visual);
        assert_eq!(ed.active().cursors.len(), 4);
        assert!(ed.incsearch_matches.is_empty());

        // Simultaneously replace all 4 matches with `X`
        send_keys(
            &mut ed,
            &[
                key('c'),
                key('X'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.active().text(), "fooX barX\nbazX fooX\nfoo5 keep6\n");

        // Collapse multicursors
        send_keys(&mut ed, &[KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)]).await;
        assert_eq!(ed.active().cursors.len(), 1);

        // 2. Visual char + `M` + `<Esc>` cancels cleanly and preserves Visual mode
        send_keys(
            &mut ed,
            &[
                key('g'),
                key('g'),
                key('v'),
                key('$'),
                key('M'),
                key('f'),
                key('o'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Visual);
        assert!(ed.incsearch_matches.is_empty());

        // 3. Invalid regex reports error and restores Visual mode
        send_keys(
            &mut ed,
            &[
                key('M'),
                key('['),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Visual);
        assert!(ed.status_message.starts_with("Invalid regex:"));

        // 4. Zero matches reports message and restores Visual mode
        send_keys(
            &mut ed,
            &[
                key('M'),
                key('z'),
                key('z'),
                key('z'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Visual);
        assert!(ed.status_message.starts_with("No matches for:"));

        // 5. Visual-Block `<C-v>` only matches within block columns
        let file2 = dir.path().join("mc_block.txt");
        std::fs::write(&file2, "a_a a\na_a a\na_a a\n").unwrap();
        let mut ed2 = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed2.open_path(&file2).await.unwrap();
        send_keys(
            &mut ed2,
            &[
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
                key('j'),
                key('j'),
                key('2'),
                key('l'),
                key('M'),
                key('a'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed2.mode, Mode::Visual);
        assert_eq!(ed2.active().cursors.len(), 6);
        send_keys(
            &mut ed2,
            &[
                key('c'),
                key('Z'),
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            ],
        )
        .await;
        assert_eq!(ed2.active().text(), "Z_Z a\nZ_Z a\nZ_Z a\n");
    }

    #[tokio::test]
    async fn e2e_case_manipulation_visual_and_normal_operators() {
        let dir = tempdir().unwrap();
        let file = dir.path().join("case_ops.txt");
        std::fs::write(&file, "Hello World\nfoo BAR baz\nMiXeD 123\n").unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_path(&file).await.unwrap();

        // 1. Visual char `U` (uppercase), `u` (lowercase), `~` (switch case)
        send_keys(&mut ed, &[key('v'), key('e'), key('U')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "HELLO World\nfoo BAR baz\nMiXeD 123\n");

        send_keys(&mut ed, &[key('v'), key('e'), key('u')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "hello World\nfoo BAR baz\nMiXeD 123\n");

        send_keys(&mut ed, &[key('w'), key('v'), key('e'), key('~')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "hello wORLD\nfoo BAR baz\nMiXeD 123\n");

        // 2. VisualLine `U` and `u`
        send_keys(&mut ed, &[key('j'), key('V'), key('U')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().text(), "hello wORLD\nFOO BAR BAZ\nMiXeD 123\n");

        send_keys(&mut ed, &[key('V'), key('u')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMiXeD 123\n");

        // 3. Normal `gUw`, `guw`, `g~iw`, `gUU`, `guu`, `g~~`
        send_keys(&mut ed, &[key('0'), key('g'), key('U'), key('w')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nFOO bar baz\nMiXeD 123\n");

        send_keys(&mut ed, &[key('g'), key('u'), key('w')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMiXeD 123\n");

        send_keys(&mut ed, &[key('j'), key('g'), key('~'), key('i'), key('w')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nmIxEd 123\n");

        send_keys(&mut ed, &[key('g'), key('U'), key('U')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMIXED 123\n");

        send_keys(&mut ed, &[key('g'), key('u'), key('u')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nmixed 123\n");

        send_keys(&mut ed, &[key('g'), key('~'), key('~')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nMIXED 123\n");

        // Undo reverses last case transform cleanly
        send_keys(&mut ed, &[key('u')]).await;
        assert_eq!(ed.active().text(), "hello wORLD\nfoo bar baz\nmixed 123\n");

        // 4. Visual-Block `<C-v>` + `U` transforms only block columns and exits with 1 cursor
        send_keys(
            &mut ed,
            &[
                key('g'),
                key('g'),
                key('0'),
                KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
                key('j'),
                key('j'),
                key('l'),
                key('U'),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().cursors.len(), 1);
        assert_eq!(ed.active().text(), "HEllo wORLD\nFOo bar baz\nMIxed 123\n");

        // 5. Visual multicursor (via `M`) + `U` transforms all matched cursors simultaneously
        send_keys(
            &mut ed,
            &[
                key('g'),
                key('g'),
                key('V'),
                key('G'),
                key('M'),
                key('b'),
                key('a'),
                key('.'),
                KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                key('U'),
            ],
        )
        .await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().cursors.len(), 2);
        assert_eq!(ed.active().text(), "HEllo wORLD\nFOo BAR BAZ\nMIxed 123\n");

        // 6. No-op visual `u` on already-lowercase text does not mark clean buffer dirty
        ed.active_mut().dirty = false;
        send_keys(
            &mut ed,
            &[
                KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                key('g'),
                key('g'),
                key('0'),
                key('2'),
                key('l'),
                key('v'),
                key('2'),
                key('l'),
                key('u'),
            ],
        )
        .await;
        assert!(!ed.active().dirty);
    }

    #[test]
    fn gf_extract_candidates_and_split_location_unit() {
        // Unquoted Windows env var + backslashes + line:col
        let line = r"open %USERPROFILE%\AppData\Local\init.lua:42:7 please";
        let col = line.find("AppData").unwrap();
        let (cands, idx) = extract_gf_candidates(line, col);
        assert_eq!(cands, vec![r"%USERPROFILE%\AppData\Local\init.lua:42:7"]);
        assert_eq!(idx, 0);
        assert_eq!(
            split_path_and_location(&cands[0]),
            (r"%USERPROFILE%\AppData\Local\init.lua", Some((41, Some(6))))
        );

        // Windows drive letter without line suffix is preserved intact
        let win_line = r"path = C:\Users\david\project\main.rs";
        let (cands, _) = extract_gf_candidates(win_line, win_line.find("david").unwrap());
        assert_eq!(cands, vec![r"C:\Users\david\project\main.rs"]);
        assert_eq!(
            split_path_and_location(&cands[0]),
            (r"C:\Users\david\project\main.rs", None)
        );
        assert_eq!(split_path_and_location("C:123"), ("C:123", None));

        // Windows drive letter WITH line:col suffix
        assert_eq!(
            split_path_and_location(r"C:\Users\david\main.rs:10:3:"),
            (r"C:\Users\david\main.rs", Some((9, Some(2))))
        );

        // Quoted path with spaces
        let quoted_line = r#"open "~/My Docs/notes.md:5" now"#;
        let (cands, idx) = extract_gf_candidates(quoted_line, quoted_line.find("Docs").unwrap());
        assert_eq!(cands[0], "~/My Docs/notes.md:5");
        assert_eq!(idx, 0);

        // Prose inside quotes containing a path prefers unquoted for fallback
        let prose_line = r#"msg = "See ~/missing.md for details""#;
        let (cands, idx) = extract_gf_candidates(prose_line, prose_line.find("missing").unwrap());
        assert_eq!(cands, vec!["See ~/missing.md for details", "~/missing.md"]);
        assert_eq!(idx, 1);

        // Apostrophe inside English word does not break later single-quoted path
        let apos_line = "don't forget '~/notes/todo.md'";
        let (cands, _) = extract_gf_candidates(apos_line, apos_line.find("todo").unwrap());
        assert_eq!(cands, vec!["~/notes/todo.md"]);

        // Braced env var `${HOME}/a.rs` vs wrapper `{src/main.rs}`
        let braced = "see ${HOME}/a.rs and {src/main.rs}";
        let (cands1, _) = extract_gf_candidates(braced, braced.find("HOME").unwrap());
        assert_eq!(cands1, vec!["${HOME}/a.rs"]);
        let (cands2, _) = extract_gf_candidates(braced, braced.find("main").unwrap());
        assert_eq!(cands2, vec!["src/main.rs"]);

        // Prefix `key:path` adds the stripped path candidate
        let prefixed = "include:~/cfg/init.lua:12";
        let (cands, _) = extract_gf_candidates(prefixed, prefixed.find("init").unwrap());
        assert!(cands.contains(&"~/cfg/init.lua:12".to_string()));
    }

    #[tokio::test]
    async fn e2e_gf_path_expansion_visual_location_and_open_path() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.txt");
        std::fs::write(&target, "line1\nline2\n0123456789\nline4\n").unwrap();

        let sub_dir = dir.path().join("sub");
        std::fs::create_dir_all(&sub_dir).unwrap();
        let win_file = sub_dir.join("win.txt");
        std::fs::write(&win_file, "win content\n").unwrap();

        let spaced_dir = dir.path().join("dir with spaces");
        std::fs::create_dir_all(&spaced_dir).unwrap();
        let spaced_file = spaced_dir.join("spaced file.txt");
        std::fs::write(&spaced_file, "spaced content\n").unwrap();

        let var = "VEE_TEST_GF_ROOT_92831";
        unsafe {
            std::env::set_var(var, dir.path());
        }

        let index = dir.path().join("index.txt");
        let index_content = format!(
            "%{var}%/target.txt:3:5\n\
             %vee_test_gf_root_92831%\\sub\\win.txt\n\
             ${var}/target.txt\n\
             ${{{var}}}/target.txt\n\
             open \"%{var}%/dir with spaces/spaced file.txt\" here\n\
             msg = \"See ${var}/target.txt for info\"\n\
             ${var}/dir with spaces/spaced file.txt\n\
             ~\n\
             ~/nonexistent_vee_gf_test_92831.txt\n\
             %VEE_UNSET_GF_VAR_92831%/missing.txt\n"
        );
        std::fs::write(&index, &index_content).unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let index_id = ed.open_path(&index).await.unwrap();

        // 1. `%VAR%/target.txt:3:5` opens target.txt and jumps to line 3 col 5 (0-based 2, 4)
        send_keys(&mut ed, &[key('g'), key('f')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (2, 4)
        );

        // 2. Lowercase `%var%\sub\win.txt` (case-insensitive + backslash normalization)
        ed.switch_buffer(index_id);
        send_keys(&mut ed, &[key('2'), key('G'), key('0'), key('g'), key('f')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(win_file.as_path()));

        // 3. `$VAR/target.txt`
        ed.switch_buffer(index_id);
        send_keys(&mut ed, &[key('3'), key('G'), key('0'), key('g'), key('f')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));

        // 4. `${VAR}/target.txt`
        ed.switch_buffer(index_id);
        send_keys(&mut ed, &[key('4'), key('G'), key('0'), key('g'), key('f')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));

        // 5. Quoted path with spaces (cursor on `spaces`)
        ed.switch_buffer(index_id);
        let line5_start = ed.active().rope.line_to_char(4);
        let line5 = ed.active().rope.line(4).to_string();
        let spaces_col = line5.find("spaces").unwrap();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(line5_start + spaces_col));
        send_keys(&mut ed, &[key('g'), key('f')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(spaced_file.as_path()));

        // 6. Prose inside quotes containing a path resolves the unquoted path under cursor
        ed.switch_buffer(index_id);
        let line6_start = ed.active().rope.line_to_char(5);
        let line6 = ed.active().rope.line(5).to_string();
        let target_col = line6.find("target").unwrap();
        ed.active_mut().cursors = CursorSet::single(Cursor::point(line6_start + target_col));
        send_keys(&mut ed, &[key('g'), key('f')]).await;
        assert_eq!(ed.active().kind.file_path(), Some(target.as_path()));

        // 7. Visual-mode `gf` opens unquoted path with spaces from selection
        ed.switch_buffer(index_id);
        send_keys(&mut ed, &[key('7'), key('G'), key('V'), key('g'), key('f')]).await;
        assert_eq!(ed.mode, Mode::Normal);
        assert_eq!(ed.active().kind.file_path(), Some(spaced_file.as_path()));

        // 8. `~` expands to home directory and opens oil directory buffer
        if let Some(home) = crate::config::home_dir() {
            ed.switch_buffer(index_id);
            send_keys(&mut ed, &[key('8'), key('G'), key('0'), key('g'), key('f')]).await;
            assert!(
                matches!(&ed.active().kind, BufferKind::Oil(p) if paths_match(p, &home)),
                "expected oil buffer at {}, got {:?}",
                home.display(),
                ed.active().kind
            );

            // 9. Missing `~/...` shows expanded path and raw path in status message
            ed.switch_buffer(index_id);
            send_keys(&mut ed, &[key('9'), key('G'), key('0'), key('g'), key('f')]).await;
            assert_eq!(ed.active_buffer, index_id);
            let expected_missing = home.join("nonexistent_vee_gf_test_92831.txt");
            assert!(
                ed.status_message
                    .contains(&expected_missing.display().to_string()),
                "expected expanded missing path in status_message, got: {}",
                ed.status_message
            );
            assert!(
                ed.status_message
                    .contains("(from ~/nonexistent_vee_gf_test_92831.txt)"),
                "expected raw path note in status_message, got: {}",
                ed.status_message
            );
        }

        // 10. Unset env var is preserved verbatim in status message
        ed.switch_buffer(index_id);
        send_keys(
            &mut ed,
            &[key('1'), key('0'), key('G'), key('0'), key('g'), key('f')],
        )
        .await;
        assert_eq!(ed.active_buffer, index_id);
        assert_eq!(
            ed.status_message,
            "File not found: %VEE_UNSET_GF_VAR_92831%/missing.txt"
        );

        // 11. `:e` expands env vars via `open_path`
        ed.execute_ex_command(&format!("e %{var}%/sub/win.txt"))
            .await;
        assert_eq!(ed.active().kind.file_path(), Some(win_file.as_path()));

        unsafe {
            std::env::remove_var(var);
        }
    }

    #[tokio::test]
    async fn e2e_gf_fff_fallback_unique_and_multi_match() {
        let dir = tempdir().unwrap();
        let nested_a = dir.path().join("pkg_a").join("src");
        let nested_b = dir.path().join("pkg_b").join("src");
        std::fs::create_dir_all(&nested_a).unwrap();
        std::fs::create_dir_all(&nested_b).unwrap();

        let unique = nested_a.join("unique_gf_target.rs");
        std::fs::write(&unique, "fn a() {}\nfn b() {}\nfn c() {}\n").unwrap();
        let dup_a = nested_a.join("shared_mod.rs");
        let dup_b = nested_b.join("shared_mod.rs");
        std::fs::write(&dup_a, "line1\nline2_a\nline3_a\n").unwrap();
        std::fs::write(&dup_b, "line1\nline2_b\nline3_b\n").unwrap();

        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "unique_gf_target.rs:2:4\nshared_mod.rs:3:2\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            true,
        );
        if let Some(fff) = &ed.fff {
            assert!(fff.wait_for_initial_scan(std::time::Duration::from_secs(5)));
        }
        let notes_id = ed.open_path(&notes).await.unwrap();

        // 1. Unique fff fallback auto-opens nested file and jumps to `:2:4` (0-based 1, 3)
        send_keys(&mut ed, &[key('g'), key('f')]).await;
        assert!(ed.finder.is_none());
        assert!(
            ed.active()
                .kind
                .file_path()
                .is_some_and(|p| paths_match(p, &unique)),
            "expected {}, got {:?}",
            unique.display(),
            ed.active().kind
        );
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (1, 3)
        );

        // 2. Multiple fff matches open FindFiles picker pre-populated with query and apply `:3:2` on Enter
        ed.switch_buffer(notes_id);
        send_keys(&mut ed, &[key('2'), key('G'), key('0'), key('g'), key('f')]).await;
        let session = ed
            .finder
            .as_ref()
            .expect("expected FindFiles picker to open for multiple matches");
        assert_eq!(session.kind, PickerKind::FindFiles);
        assert_eq!(ed.buffers[&session.prompt_buf].text(), "shared_mod.rs");
        assert!(session.filtered.len() >= 2);
        assert_eq!(session.pending_location, Some((2, Some(1))));

        // Pressing Enter opens selected file and jumps to line 3 col 2 (0-based 2, 1)
        send_keys(
            &mut ed,
            &[KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)],
        )
        .await;
        assert!(ed.finder.is_none());
        let opened = ed.active().kind.file_path().expect("expected file buffer");
        assert!(paths_match(opened, &dup_a) || paths_match(opened, &dup_b));
        assert_eq!(
            ed.active()
                .cursor_line_col(ed.active().cursors.primary().head),
            (2, 1)
        );
    }
}
