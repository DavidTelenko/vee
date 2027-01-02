pub(crate) use std::collections::HashMap;
pub(crate) use std::path::{Path, PathBuf};
pub(crate) use std::sync::Arc;

pub(crate) use anyhow::Result;
pub(crate) use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
pub(crate) use tokio::sync::mpsc;
pub(crate) use vee_core::motion;
pub(crate) use vee_core::{
    Assoc, Buffer, BufferId, BufferKind, Change, Cursor, CursorSet, DiagnosticSeverity,
    HighlightSpan, RegisterBank, RegisterContent, SpecialBufferType, Transaction, UndoNodeId,
};
pub(crate) use vee_finder::{
    FffEngine, FinderGrepMode, PickerItem, PickerKind, filter_items, filter_zoxide_items,
    find_zoxide_binary, load_preview_data, query_zoxide_entries, record_zoxide_visit,
    zoxide_entries_to_picker_items,
};
pub(crate) use vee_format::{FormatterSpec, diff_to_transaction, run_external_formatter_for_path};
pub(crate) use vee_git::{GitHunk, GitStatusView, StatusLineInfo};
pub(crate) use vee_image::{
    CellRect, ImageInfo, ImagePlacementRequest, TerminalCapabilities, clamp_zoom, format_file_size,
    is_image_path, is_svg_path, looks_like_svg, probe_image_info, render_svg_to_png_file,
};
pub(crate) use vee_lsp::{LspClient, LspClientKey, LspEvent, PullDiagnosticsResult};
pub(crate) use vee_oil::{EntryKind, FsOp, OilCache, OilView, execute_operations};
pub(crate) use vee_spell::{DictSpec, SpellInstallEvent};
pub(crate) use vee_syntax::{InstallEvent, ParserSpec, SyntaxRegistry, SyntaxState};
pub(crate) use vee_ui::{
    BorderStyle, CmdSuggestion, GrappleItem, HopHint, IndentScope, NotificationLevel,
    NotificationToast, Overlay, Rect, SubstitutePreview, Surface, Theme, ViewportOptions,
    cursor_popup_rect, finder_preview_inner_rect, render_buffer_in_rect,
    render_cmdline_suggestions, render_cursor_popup, render_notifications, render_overlay,
    render_split_separator, render_statusline_and_cmdline, render_which_key,
};

pub(crate) use crate::config::keymap::{
    CountPolicy, KeyAction, KeyCombo, KeyTrie, Keymaps, LookupResult,
};
pub(crate) use crate::config::{CursorShape, EditorConfig, LanguagesConfig};
pub(crate) use crate::editor::clipboard::{ClipboardBackend, MemoryClipboard, SystemClipboard};
pub(crate) use crate::editor::special_buffer::SpecialBufferRegistry;
pub(crate) use crate::editor::window::{FocusDir, SplitDirection, SplitPlacement, WindowTree};
pub(crate) use crate::features::git::runner::{
    EditorShimRequest, EditorShimServer, GitJobEvent, GitJobSpec, format_git_editor_command,
    is_auto_close_subcommand, spawn_git_job,
};
pub(crate) use crate::features::grapple::{GrappleStore, GrappleTag, resolve_scope};
pub(crate) use crate::features::linked::{
    LinkedBufferState, sanitize_linked_transaction, strip_linked_header_lines,
};
pub(crate) use crate::features::quickfix::{
    QuickfixEntry, QuickfixList, QuickfixTarget, TrimWhitespaceMode, parse_concealed_id,
    shorten_display_path,
};

pub mod clipboard;
pub mod special_buffer;
pub mod window;

mod buffers;
mod command;
mod input;
mod insert;
mod multicursor;
mod navigation;
mod normal;
mod operators;
mod prompt;
mod render;
mod surround;
mod visual;

#[cfg(test)]
use crate::features::lsp::lsp_language_id;
pub use crate::features::popups::highlight_lsp_hover;
pub use buffers::resolve_restart_exe;
pub(crate) use command::{
    LineEditKeyOptions, LineEditOutcome, LineInputMut, normalize_filetype, split_ex_range,
};
#[cfg(test)]
use navigation::{extract_gf_candidates, os_open_command, split_path_and_location};
pub use prompt::PromptKind;
pub(crate) use vee_core::path::{
    normalize_path as normalize_lexical_path, paths_equal as paths_match,
};

#[cfg(test)]
mod tests;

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

#[derive(Debug, Clone)]
pub(crate) struct LastVisualSelection {
    pub kind: VisualKind,
    /// Inclusive 0-based line range (`'<`..=`'>`) for Ex range resolution.
    pub line_range: (usize, usize),
    /// Inclusive char ranges `(start, end)` from `Cursor::range()` when visual mode ended.
    pub char_ranges: Vec<(usize, usize)>,
    /// Buffer version when this selection was recorded.
    pub buf_version: u64,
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
    pub items: Vec<(LspClientKey, vee_lsp::CodeActionItem)>,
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
    AutoIndent,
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
    FindChar {
        forward: bool,
        till: bool,
    },
    ReplaceChar,
    Register,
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
    SurroundInsert {
        linewise: bool,
    },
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

pub(crate) type PreviewCacheKey = (Option<PathBuf>, Option<usize>, String);
pub(crate) type CachedPreviewData = (
    String,
    Vec<String>,
    Option<usize>,
    Option<usize>,
    Vec<HighlightSpan>,
);

/// Completed background search result for `FindFiles` / `LiveGrep`.
pub struct FinderSearchResult {
    pub generation: u64,
    pub items: Vec<PickerItem>,
    pub grep_regex_error: Option<String>,
}

/// Active Telescope-style finder session backed by unified buffers.
pub struct FinderSession {
    pub kind: PickerKind,
    pub prompt_buf: BufferId,
    /// Char index of the cursor within `prompt_buf`.
    pub prompt_cursor: usize,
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
    /// Debounce deadline for `FindFiles` / `LiveGrep` background search.
    pub search_debounce_deadline: Option<std::time::Instant>,
    /// Monotonic counter used to discard stale background search completions.
    pub search_generation: u64,
    /// True while a background `fff` search thread is in flight for `search_generation`.
    pub search_in_flight: bool,
    /// Channel receiving completed background search results.
    pub search_rx: Option<std::sync::mpsc::Receiver<FinderSearchResult>>,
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
pub(crate) struct HoverCacheEntry {
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_version: u64,
    pub(crate) line: usize,
    pub(crate) col: usize,
    pub(crate) range: Option<vee_lsp::HoverRange>,
    pub(crate) text: Arc<str>,
    pub(crate) highlights: Arc<Vec<HighlightSpan>>,
}

/// Async result delivered from a background `textDocument/hover` + highlight task.
pub(crate) type HoverResult = (
    Option<vee_lsp::HoverRange>,
    Arc<str>,
    Arc<Vec<HighlightSpan>>,
);
pub(crate) type YankHighlight = (BufferId, Vec<(usize, usize)>, std::time::Instant);
pub(crate) type CmpLspReceiver = tokio::sync::oneshot::Receiver<(
    Vec<vee_lsp::LspCompletionItem>,
    Vec<vee_lsp::LspCompletionItem>,
)>;
pub(crate) type CmpLspPending = (BufferId, u64, usize, usize, bool, CmpLspReceiver);

pub(crate) struct HoverReady {
    pub(crate) seq: u64,
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_version: u64,
    pub(crate) cursor_head: usize,
    pub(crate) line: usize,
    pub(crate) col: usize,
    pub(crate) result: Option<HoverResult>,
}

pub(crate) const HOVER_CACHE_CAPACITY: usize = 64;

/// Outcome of a background formatting job (external formatter or LSP fallback).
pub(crate) enum FormatOutcome {
    Applied {
        tx: Transaction,
        formatter_name: String,
    },
    Failed(String),
    Skipped,
}

/// Async result delivered from a background formatting task.
pub(crate) struct FormatReady {
    pub(crate) seq: u64,
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_version: u64,
    pub(crate) on_save: bool,
    pub(crate) save_path: Option<PathBuf>,
    pub(crate) outcome: FormatOutcome,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GitIndexStamp {
    pub(crate) mtime: Option<std::time::SystemTime>,
    pub(crate) len: u64,
    #[cfg(unix)]
    pub(crate) ino: u64,
}

pub(crate) fn read_git_index_stamp(repo_root: &Path) -> Option<GitIndexStamp> {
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

/// Cached match ranges for the currently active confirmed search pattern.
#[derive(Debug, Clone)]
pub(crate) struct ActiveSearchCache {
    pub(crate) buffer_id: BufferId,
    pub(crate) buffer_version: u64,
    pub(crate) pattern: String,
    pub(crate) ignorecase: bool,
    pub(crate) smartcase: bool,
    pub(crate) matches: Vec<(usize, usize)>,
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

pub(crate) enum TreeSitterAsyncEvent {
    CatalogLoaded {
        specs: Vec<ParserSpec>,
        open_picker_if_active: bool,
    },
    CatalogFailed(String),
    Install(InstallEvent),
}

pub(crate) enum SpellAsyncEvent {
    CatalogLoaded {
        specs: Vec<DictSpec>,
        open_picker_if_active: bool,
    },
    CatalogFailed(String),
    Install(SpellInstallEvent),
}

pub(crate) enum SaveFileOutcome {
    Written { target: PathBuf, bytes: usize },
    Conflict,
    Error(String),
}

#[derive(Debug, Clone)]
pub(crate) struct SearchOrigin {
    pub(crate) buffer: BufferId,
    pub(crate) cursors: CursorSet,
    pub(crate) scroll_line: usize,
    pub(crate) scroll_sub_row: usize,
    pub(crate) scroll_col: usize,
    pub(crate) folded_ranges: Vec<(usize, usize)>,
    pub(crate) visual_kind: Option<VisualKind>,
    pub(crate) count: usize,
}

pub struct Editor {
    pub config: EditorConfig,
    pub languages: LanguagesConfig,
    pub workspace_root: PathBuf,
    pub(crate) previous_workspace_root: Option<PathBuf>,
    pub buffers: HashMap<BufferId, Buffer>,
    pub buffer_order: Vec<BufferId>,
    pub active_buffer: BufferId,
    pub previous_buffer: Option<BufferId>,
    pub windows: WindowTree,
    pub(crate) last_surface_size: (u16, u16),
    pub(crate) next_buf_id: usize,

    pub mode: Mode,
    pub pending: Pending,
    pub count: Option<usize>,
    /// Numeric count accumulated after a compound command prefix (e.g. `<C-w>3+` or `2<C-w>3+`).
    pub(crate) pending_prefix_count: Option<usize>,
    pub active_register: Option<char>,
    pub registers: RegisterBank,
    pub clipboard: Arc<dyn ClipboardBackend>,
    pub cmd_input: String,
    pub cmd_cursor: usize,
    pub cmd_history: Vec<String>,
    pub(crate) cmd_history_idx: Option<usize>,
    pub(crate) cmd_history_draft: String,
    pub(crate) cmdwin_origin: Option<(crate::editor::window::WindowId, BufferId)>,
    pub(crate) last_shell_cmd: Option<String>,
    pub cmd_suggestions: Vec<CmdSuggestion>,
    pub cmd_suggestion_idx: Option<usize>,
    pub(crate) cmd_suggestion_base: String,
    /// Earliest instant at which `cmd_suggestions` should be rendered (debounce delay).
    pub cmd_suggestions_ready_at: Option<std::time::Instant>,
    pub(crate) cmd_suggestions_rendered: bool,
    pub last_search: String,
    pub last_search_forward: bool,
    /// True once a search has been confirmed (`/<CR>`, `?<CR>`, `*`, `#`, `n`, `N`) until `:nohl`/`:nohighlight`.
    pub search_active: bool,
    pub(crate) active_search_cache: Option<ActiveSearchCache>,
    pub last_find_char: Option<(char, bool, bool)>,

    pub status_message: String,
    pub should_quit: bool,
    pub should_restart: bool,
    pub restart_args: Vec<String>,
    pub theme: Theme,
    pub default_keymaps: Keymaps,
    pub keymaps: Keymaps,
    pub special_buffers: SpecialBufferRegistry,
    pub(crate) pending_custom_keys: Vec<(KeyCombo, KeyEvent)>,
    pub(super) last_action_trigger: Option<KeyEvent>,
    pub(crate) pending_since: Option<std::time::Instant>,
    pub(crate) which_key_rendered: bool,
    pub(crate) last_git_spinner_frame: Option<usize>,
    pub overlay: Option<Overlay>,
    pub cursor_popup: Option<CursorPopupState>,
    pub(crate) code_action_menu: Option<CodeActionMenuState>,

    // Navigation & UI state (cross-buffer jump stack + buffer stack + Zen mode + viewport height)
    pub jumplist: Vec<(BufferId, usize)>,
    /// Parallel to `jumplist`: `true` for entries pushed by search jumps, removed on `:nohl`/`:nohighlight`.
    pub(crate) jumplist_is_search: Vec<bool>,
    pub jump_index: usize,
    pub buffer_history: Vec<BufferId>,
    pub buffer_history_idx: usize,
    pub buffer_mtimes: HashMap<BufferId, std::time::SystemTime>,
    /// File/image buffers whose parent directory changed via an Oil move/rename,
    /// so `Alt+o` opens their new parent directory instead of the stale old one.
    pub(crate) moved_file_buffers: std::collections::HashSet<BufferId>,
    /// Tracks last edit timestamp per buffer for `AutoSaveMode::AfterDelay`.
    pub(crate) last_edit_at: HashMap<BufferId, std::time::Instant>,
    /// Last disk mtime for which a `W12` prompt was already shown for a buffer, kept separate
    /// from `buffer_mtimes` (read/written mtime) so `:w` still warns after choosing `[O]K`.
    pub(crate) buffer_w12_mtimes: HashMap<BufferId, std::time::SystemTime>,
    pub(crate) last_mtime_check: std::time::Instant,
    /// Last observed stamp (mtime/len/inode) of the git index; a change (stage/commit/checkout/pull,
    /// inside or outside the editor) re-reads cached index bases so stale gitsigns never linger.
    pub(crate) git_index_stamp: Option<Option<GitIndexStamp>>,
    pub saved_multicursors: Option<(BufferId, CursorSet)>,
    pub zen_mode: bool,
    pub(crate) saved_line_numbers: bool,
    pub(crate) saved_signcolumn: bool,
    pub(crate) saved_listchars_enabled: bool,
    pub(crate) last_viewport_height: usize,
    pub(crate) last_viewport_text_width: usize,
    /// Temporary highlight-on-yank overlay: `(buffer_id, char_ranges, expires_at)`.
    pub yank_highlight: Option<YankHighlight>,
    /// Saved cursor, scroll & fold state before incremental search (`/` or `?`) for Esc restoration.
    pub(crate) search_origin: Option<SearchOrigin>,
    /// Live match char ranges highlighted while typing a `/` or `?` search query.
    pub incsearch_matches: Vec<(usize, usize)>,
    /// Live inline replacement previews rendered in-place while typing `:s/pat/rep`.
    pub substitute_previews: Vec<SubstitutePreview>,

    // Subsystem state
    pub oil_cache: OilCache,
    pub oil_views: HashMap<BufferId, OilView>,
    pub archive_views: HashMap<BufferId, vee_oil::ArchiveView>,
    pub pending_oil_ops: Option<(BufferId, Vec<FsOp>)>,
    pub quickfix: QuickfixList,
    pub quickfix_buffer: Option<BufferId>,
    pub(crate) quickfix_syntax_states: HashMap<String, SyntaxState>,
    pub linked_views: HashMap<BufferId, LinkedBufferState>,
    pub linked_buffer: Option<BufferId>,
    pub(crate) syncing_linked: bool,
    /// Blocking Vim-style choice prompt (`W12`, write conflict, ...).
    pub pending_prompt: Option<PromptKind>,

    pub git_root: Option<PathBuf>,
    pub git_branch: Option<String>,
    pub git_status_views: HashMap<BufferId, (GitStatusView, Vec<StatusLineInfo>)>,
    pub git_hunks: HashMap<BufferId, Vec<GitHunk>>,
    /// Cached git index (`:0:<path>`) text per buffer so typing never spawns a git subprocess.
    pub(crate) git_base_cache: HashMap<BufferId, Option<String>>,
    /// Localhost TCP server and active sessions for `GIT_EDITOR` / `GIT_SEQUENCE_EDITOR` shim.
    pub(crate) git_shim_server: Option<EditorShimServer>,
    pub(crate) git_shim_tx: mpsc::UnboundedSender<EditorShimRequest>,
    pub(crate) git_shim_rx: mpsc::UnboundedReceiver<EditorShimRequest>,
    pub(crate) git_editor_sessions: HashMap<BufferId, std::sync::mpsc::SyncSender<i32>>,
    pub(crate) git_closed_commit_buffers: Vec<BufferId>,
    pub(crate) git_editor_exe_override: Option<PathBuf>,
    /// Active background streaming git jobs (`:Git ...`, commit, push, pull, fetch, rebase).
    pub(crate) git_active_jobs: HashMap<u64, GitJobState>,
    pub(crate) git_next_job_id: u64,
    pub(crate) git_job_tx: mpsc::UnboundedSender<GitJobEvent>,
    pub(crate) git_job_rx: mpsc::UnboundedReceiver<GitJobEvent>,
    /// Lazy caches for `:Git` command-line auto-suggestions.
    pub(crate) git_aliases_cache: Option<(PathBuf, Vec<(String, String)>)>,
    pub(crate) git_refs_cache: Option<(PathBuf, Vec<String>)>,
    pub(crate) git_files_cache: Option<(PathBuf, Vec<String>)>,

    pub undotree_maps: HashMap<BufferId, (BufferId, Vec<Option<UndoNodeId>>)>,

    pub syntax_registry: Arc<SyntaxRegistry>,
    pub syntax_states: HashMap<BufferId, SyntaxState>,
    pub(crate) syntax_ready_tx: mpsc::UnboundedSender<(BufferId, SyntaxState)>,
    pub(crate) syntax_ready_rx: mpsc::UnboundedReceiver<(BufferId, SyntaxState)>,
    /// Tracks `(buffer_version, scroll_line, viewport_height)` of the last viewport highlight pass.
    pub(crate) highlight_cache: HashMap<BufferId, (u64, usize, usize)>,
    /// Tracks whether the last visual operation selected a tag text object (`vit`/`vat`),
    /// allowing repeated `it`/`at` to expand outward even from a 1-char tag body.
    pub(crate) visual_tag_selected: bool,
    /// Per-buffer last visual selection & marks (`'<`..=`'>`).
    pub(crate) last_visual_selection: HashMap<BufferId, LastVisualSelection>,
    pub notifications: Vec<EditorNotification>,
    pub ts_catalog: Option<Vec<ParserSpec>>,
    pub(crate) ts_catalog_loading: bool,
    pub(crate) ts_installing: std::collections::HashSet<String>,
    pub(crate) ts_event_tx: mpsc::UnboundedSender<TreeSitterAsyncEvent>,
    pub(crate) ts_event_rx: mpsc::UnboundedReceiver<TreeSitterAsyncEvent>,
    pub spell_catalog: Option<Vec<DictSpec>>,
    pub(crate) spell_catalog_loading: bool,
    pub(crate) spell_installing: std::collections::HashSet<String>,
    pub(crate) spell_picker_uninstall_mode: bool,
    pub(crate) local_spell_engine: Option<vee_spell::SpellEngine>,
    pub(crate) spell_event_tx: mpsc::UnboundedSender<SpellAsyncEvent>,
    pub(crate) spell_event_rx: mpsc::UnboundedReceiver<SpellAsyncEvent>,

    pub fff: Option<std::sync::Arc<FffEngine>>,
    pub(crate) fff_enabled: bool,
    pub fff_init_error: Option<String>,
    pub(crate) fff_last_scan_refresh: std::time::Instant,
    pub(crate) fff_was_scanning: bool,
    pub finder: Option<FinderSession>,
    pub hop: Option<HopSession>,
    pub grapple_menu: Option<GrappleSession>,
    pub(crate) grapple_store: Option<GrappleStore>,

    pub lsp_clients: HashMap<LspClientKey, Arc<LspClient>>,
    pub(crate) lsp_spawning: std::collections::HashSet<LspClientKey>,
    /// Client keys explicitly stopped by `:lsp stop` so `ensure_lsp_for_buffer` does not respawn them.
    pub(crate) lsp_manually_stopped: std::collections::HashSet<LspClientKey>,
    pub(crate) lsp_spawn_errors: HashMap<LspClientKey, String>,
    pub(crate) lsp_opened_docs: std::collections::HashSet<(LspClientKey, PathBuf)>,
    pub(crate) lsp_diagnostics:
        HashMap<(BufferId, LspClientKey), (Option<i64>, Vec<vee_lsp::LspDiagnostic>)>,
    pub(crate) lsp_document_colors: HashMap<(BufferId, LspClientKey), Vec<vee_core::DocumentColor>>,
    pub(crate) lsp_server_display_names: HashMap<String, String>,
    /// Cached per-buffer resolved LSP server bindings + normalized directory to avoid
    /// repeating filesystem root walks / `canonicalize()` / dictionary discovery on hot paths.
    pub(crate) lsp_buffer_cache:
        std::cell::RefCell<HashMap<BufferId, crate::features::lsp::CachedBufferLsp>>,
    /// Cached result of `vee_spell::has_any_installed_dictionary` for the active config.
    pub(crate) spell_has_dicts_cache: std::cell::Cell<Option<bool>>,
    /// Cached resolved path of the current `vee` executable (used for `--spell-lsp`).
    pub(crate) resolved_exe_path: PathBuf,
    pub lsp_events_tx: mpsc::UnboundedSender<LspEvent>,
    pub lsp_events_rx: mpsc::UnboundedReceiver<LspEvent>,
    /// Active inline `nvim-cmp` completion popup state.
    pub cmp: Option<crate::features::cmp::CmpState>,
    /// Non-blocking in-flight LSP completion request `(buf_id, version, line, col, manual, rx)`.
    pub(crate) cmp_lsp_pending: Option<CmpLspPending>,
    pub(crate) hover_cache: Vec<HoverCacheEntry>,
    pub(crate) hover_request_seq: u64,
    pub(crate) hover_in_flight: Option<u64>,
    pub(crate) hover_ready_tx: mpsc::UnboundedSender<HoverReady>,
    pub(crate) hover_ready_rx: mpsc::UnboundedReceiver<HoverReady>,
    pub(crate) format_seq: u64,
    pub(crate) format_in_flight: HashMap<BufferId, u64>,
    pub(crate) format_ready_tx: mpsc::UnboundedSender<FormatReady>,
    pub(crate) format_ready_rx: mpsc::UnboundedReceiver<FormatReady>,

    // Terminal window focus state (tracks DECSET 1004 FocusGained / FocusLost)
    pub terminal_focused: bool,

    // Terminal image rendering state (`vee-image`)
    pub image_capabilities: TerminalCapabilities,
    pub(crate) image_zooms: HashMap<BufferId, f32>,
    pub(crate) image_infos: HashMap<BufferId, ImageInfo>,
    pub(crate) image_placements: Vec<ImagePlacementRequest>,
    pub(crate) image_invalidations: Vec<PathBuf>,
    pub(crate) svg_preview_sources: HashMap<BufferId, SvgPreviewSource>,

    // Optional zoxide CLI integration (auto-detected on PATH)
    pub(crate) zoxide_bin: Option<PathBuf>,

    // Dot-repeat buffer
    pub(crate) recording_edit: bool,
    pub(crate) current_edit_keys: Vec<KeyEvent>,
    pub(crate) last_edit_keys: Vec<KeyEvent>,
}

impl Editor {
    pub fn new(
        workspace_root: PathBuf,
        config: EditorConfig,
        languages: LanguagesConfig,
        init_fff: bool,
    ) -> Self {
        let workspace_root = vee_core::path::canonicalize_path(&workspace_root);
        let (lsp_events_tx, lsp_events_rx) = mpsc::unbounded_channel();
        let (hover_ready_tx, hover_ready_rx) = mpsc::unbounded_channel();
        let (format_ready_tx, format_ready_rx) = mpsc::unbounded_channel();
        let (syntax_ready_tx, syntax_ready_rx) = mpsc::unbounded_channel();
        let (ts_event_tx, ts_event_rx) = mpsc::unbounded_channel();
        let (spell_event_tx, spell_event_rx) = mpsc::unbounded_channel();
        let (git_shim_tx, git_shim_rx) = mpsc::unbounded_channel();
        let (git_job_tx, git_job_rx) = mpsc::unbounded_channel();
        let git_root = vee_git::find_repo_root(&workspace_root);
        let git_branch = git_root.as_deref().and_then(vee_git::current_branch);

        let (fff, fff_init_error) = if init_fff {
            Self::init_fff_engine(&workspace_root)
        } else {
            (None, None)
        };

        let theme = crate::config::load_theme(&config.theme);
        let zoxide_bin = find_zoxide_binary();
        let default_keymaps = Self::compile_default_keymaps(config.leader, zoxide_bin.is_some());
        let keymaps = config.keys.compile(config.leader);
        let special_buffers = SpecialBufferRegistry::from_keymaps(&default_keymaps);
        let saved_line_numbers = config.show_line_numbers;
        let saved_signcolumn = config.show_signcolumn;
        let saved_listchars_enabled = config.listchars.enabled;
        let syntax_cfg = config.treesitter.to_syntax_config();

        let mut ed = Self {
            config,
            languages,
            workspace_root,
            previous_workspace_root: None,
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
            pending_prefix_count: None,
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
            cmd_suggestions_rendered: false,
            last_search: String::new(),
            last_search_forward: true,
            search_active: false,
            active_search_cache: None,
            last_find_char: None,
            status_message: String::new(),
            should_quit: false,
            should_restart: false,
            restart_args: Vec::new(),
            theme,
            default_keymaps,
            keymaps,
            special_buffers,
            pending_custom_keys: Vec::new(),
            last_action_trigger: None,
            pending_since: None,
            which_key_rendered: false,
            last_git_spinner_frame: None,
            overlay: None,
            cursor_popup: None,
            code_action_menu: None,
            jumplist: Vec::new(),
            jumplist_is_search: Vec::new(),
            jump_index: 0,
            buffer_history: Vec::new(),
            buffer_history_idx: 0,
            buffer_mtimes: HashMap::new(),
            moved_file_buffers: std::collections::HashSet::new(),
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
            substitute_previews: Vec::new(),
            oil_cache: OilCache::new(),
            oil_views: HashMap::new(),
            archive_views: HashMap::new(),
            pending_oil_ops: None,
            quickfix: QuickfixList::default(),
            quickfix_buffer: None,
            quickfix_syntax_states: HashMap::new(),
            linked_views: HashMap::new(),
            linked_buffer: None,
            syncing_linked: false,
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
            visual_tag_selected: false,
            last_visual_selection: HashMap::new(),
            notifications: Vec::new(),
            ts_catalog: None,
            ts_catalog_loading: false,
            ts_installing: std::collections::HashSet::new(),
            ts_event_tx,
            ts_event_rx,
            spell_catalog: None,
            spell_catalog_loading: false,
            spell_installing: std::collections::HashSet::new(),
            spell_picker_uninstall_mode: false,
            local_spell_engine: None,
            spell_event_tx,
            spell_event_rx,
            fff,
            fff_enabled: init_fff,
            fff_init_error,
            fff_last_scan_refresh: std::time::Instant::now(),
            fff_was_scanning: false,
            finder: None,
            hop: None,
            grapple_menu: None,
            grapple_store: None,
            lsp_clients: HashMap::new(),
            lsp_spawning: std::collections::HashSet::new(),
            lsp_manually_stopped: std::collections::HashSet::new(),
            lsp_spawn_errors: HashMap::new(),
            lsp_opened_docs: std::collections::HashSet::new(),
            lsp_diagnostics: HashMap::new(),
            lsp_document_colors: HashMap::new(),
            lsp_server_display_names: HashMap::new(),
            lsp_buffer_cache: std::cell::RefCell::new(HashMap::new()),
            spell_has_dicts_cache: std::cell::Cell::new(None),
            resolved_exe_path: resolve_restart_exe(
                std::env::current_exe().unwrap_or_else(|_| PathBuf::from("vee")),
            ),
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
            image_capabilities: TerminalCapabilities::unsupported(),
            image_zooms: HashMap::new(),
            image_infos: HashMap::new(),
            image_placements: Vec::new(),
            image_invalidations: Vec::new(),
            svg_preview_sources: HashMap::new(),
            zoxide_bin,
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

    /// Compiles bundled default keymaps plus conditionally auto-registered integrations
    /// (such as `<leader>sz` when `zoxide` is installed on `PATH`).
    pub(crate) fn compile_default_keymaps(leader: char, zoxide_installed: bool) -> Keymaps {
        let mut keymaps = crate::config::defaults::bundled_default_keys().compile(leader);
        if zoxide_installed {
            keymaps
                .normal
                .bind("<leader>sz", leader, KeyAction::FindZoxide);
        }
        keymaps
    }

    /// Returns whether `zoxide` integration is active.
    pub fn zoxide_installed(&self) -> bool {
        self.zoxide_bin.is_some()
    }

    /// Overrides the detected `zoxide` binary path (rebuilding auto-registered defaults).
    pub fn set_zoxide_binary(&mut self, bin: Option<PathBuf>) {
        self.zoxide_bin = bin;
        self.default_keymaps =
            Self::compile_default_keymaps(self.config.leader, self.zoxide_bin.is_some());
        self.special_buffers = SpecialBufferRegistry::from_keymaps(&self.default_keymaps);
    }

    pub fn active(&self) -> &Buffer {
        &self.buffers[&self.active_buffer]
    }

    pub fn active_mut(&mut self) -> &mut Buffer {
        self.buffers.get_mut(&self.active_buffer).unwrap()
    }

    /// Returns `true` when any background async task (hover, formatting, git job) is in flight
    /// so the main event loop can use a tighter poll interval for near-instant display.
    pub fn has_pending_async_work(&self) -> bool {
        let fff_scanning_open_finder = self
            .finder
            .as_ref()
            .is_some_and(|s| matches!(s.kind, PickerKind::FindFiles | PickerKind::LiveGrep))
            && self.fff.as_ref().is_some_and(|f| f.scan_progress().0);
        let finder_search_pending = self
            .finder
            .as_ref()
            .is_some_and(|s| s.search_debounce_deadline.is_some() || s.search_in_flight);
        self.hover_in_flight.is_some()
            || !self.format_in_flight.is_empty()
            || !self.git_active_jobs.is_empty()
            || self.cmp_lsp_pending.is_some()
            || self.ts_catalog_loading
            || !self.ts_installing.is_empty()
            || self.spell_catalog_loading
            || !self.spell_installing.is_empty()
            || fff_scanning_open_finder
            || finder_search_pending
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
        let is_linked = self
            .buffers
            .get(&id)
            .is_some_and(|b| matches!(b.kind, BufferKind::Linked));
        let tx = if is_linked && !self.syncing_linked {
            if let (Some(buf), Some(state)) = (self.buffers.get(&id), self.linked_views.get(&id)) {
                let (sanitized, blocked) =
                    sanitize_linked_transaction(&buf.rope, &state.sections, tx);
                if sanitized.is_empty() {
                    if blocked {
                        self.status_message =
                            "Linked: cannot modify protected header or read-only section".into();
                    }
                    return;
                }
                sanitized
            } else {
                tx
            }
        } else {
            tx
        };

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
        // Update git signs purely in memory (only for buffers <= 2k lines & <= 256 KiB per keystroke; larger buffers refresh on save)
        if self.buffers.get(&id).is_some_and(|b| {
            !matches!(b.kind, BufferKind::Linked)
                && b.line_count() <= 2_000
                && b.rope.len_bytes() <= 256 * 1024
        }) {
            self.refresh_git_signs(id);
        }
        // Notify all attached LSP clients for this buffer
        self.notify_lsp_did_change(id);

        if is_linked {
            self.sync_linked_after_edit(id);
        } else if !self.syncing_linked
            && self
                .buffers
                .get(&id)
                .is_some_and(|b| matches!(b.kind, BufferKind::File(_) | BufferKind::Scratch(_)))
        {
            self.sync_open_buffer_to_linked(id);
        }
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

    pub(crate) fn clear_count(&mut self) {
        self.count = None;
        self.pending_prefix_count = None;
    }

    /// Combines any post-prefix count (e.g. `<C-w>3+` or `2<C-w>3+`) into `self.count`
    /// using Vim's multiplicative count rule.
    pub(crate) fn finalize_pending_prefix_count(&mut self) {
        if let Some(post) = self.pending_prefix_count.take() {
            let combined = match self.count {
                Some(pre) => pre.max(1).saturating_mul(post.max(1)),
                None => post,
            };
            self.count = Some(combined);
        }
    }

    pub(crate) fn take_count(&mut self) -> usize {
        self.finalize_pending_prefix_count();
        self.count.take().unwrap_or(1).max(1)
    }

    /// Returns the currently active numeric count (if any) across pre-count, operator count,
    /// and mid-prefix count (`<C-w>3+`).
    pub(crate) fn active_count(&self) -> Option<usize> {
        let op_count = match self.pending {
            Pending::Operator { op_count, .. } => op_count,
            _ => None,
        };
        match (op_count, self.count, self.pending_prefix_count) {
            (Some(a), Some(b), _) => Some(a.max(1).saturating_mul(b.max(1))),
            (Some(a), None, _) => Some(a),
            (None, Some(a), Some(b)) => Some(a.max(1).saturating_mul(b.max(1))),
            (None, Some(a), None) => Some(a),
            (None, None, Some(b)) => Some(b),
            (None, None, None) => None,
        }
    }

    fn resync_after_undo(&mut self) {
        let id = self.active_buffer;
        self.resync_buffer_after_undo(id);
    }

    pub(crate) fn resync_buffer_after_undo(&mut self, id: BufferId) {
        if id == self.active_buffer {
            self.clamp_normal_cursors();
        }
        if let Some(state) = self.syntax_states.get_mut(&id) {
            let buf = self.buffers.get(&id).unwrap();
            state.parse_full(&buf.rope);
        }
        self.highlight_cache.remove(&id);
        if self
            .buffers
            .get(&id)
            .is_some_and(|b| matches!(b.kind, BufferKind::Linked))
        {
            self.sync_linked_after_edit(id);
            return;
        }
        self.refresh_git_signs(id);
        self.notify_lsp_did_change(id);
        if !self.syncing_linked {
            self.sync_open_buffer_to_linked(id);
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

    pub(crate) fn set_status_error(&mut self, msg: impl Into<String>) {
        let msg = msg.into();
        tracing::error!(target: "vee_editor::status", "{msg}");
        self.status_message = msg;
    }

    pub(crate) fn set_popup_overlay(&mut self, title: impl Into<String>, lines: Vec<String>) {
        let title = title.into();
        let body = lines.join("\n");
        tracing::info!(target: "vee_editor::popup", title = %title, "{body}");
        self.overlay = Some(Overlay::Popup { title, lines });
    }

    pub(crate) fn set_confirm_overlay(
        &mut self,
        title: impl Into<String>,
        lines: Vec<String>,
        level: vee_core::LogLevel,
    ) {
        let title = title.into();
        let body = lines.join("\n");
        match level {
            vee_core::LogLevel::Error => {
                tracing::error!(target: "vee_editor::popup", title = %title, "{body}");
            }
            vee_core::LogLevel::Warn => {
                tracing::warn!(target: "vee_editor::popup", title = %title, "{body}");
            }
            _ => {
                tracing::info!(target: "vee_editor::popup", title = %title, "{body}");
            }
        }
        self.overlay = Some(Overlay::Confirm { title, lines });
    }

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
        match level {
            NotificationLevel::Error => {
                tracing::error!(target: "vee_editor::popup", key = ?key, title = %title, "{message}");
            }
            NotificationLevel::Info | NotificationLevel::Progress | NotificationLevel::Success => {
                tracing::info!(target: "vee_editor::popup", key = ?key, title = %title, level = ?level, "{message}");
            }
        }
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

    /// Returns `true` when any time-based UI element (yank highlight expiry, which-key delay,
    /// command-line suggestion debounce, or git job spinner tick) is due for a redraw.
    pub fn has_due_render_timer(&self) -> bool {
        let now = std::time::Instant::now();
        if self
            .yank_highlight
            .as_ref()
            .is_some_and(|(_, _, exp)| now >= *exp)
        {
            return true;
        }
        if !self.which_key_rendered
            && self.config.which_key.enabled
            && self.pending_since.is_some_and(|since| {
                since.elapsed().as_millis() >= u128::from(self.config.which_key.delay_ms)
            })
        {
            return true;
        }
        if !self.cmd_suggestions_rendered && self.cmdline_suggestions_visible() {
            return true;
        }
        if let Some(state) = self.git_active_jobs.values().next() {
            let frame = ((state.started_at.elapsed().as_millis() / 80) as usize) % 10;
            if self.last_git_spinner_frame != Some(frame) {
                return true;
            }
        } else if self.last_git_spinner_frame.is_some() {
            return true;
        }
        false
    }

    pub fn prune_expired_notifications(&mut self) -> bool {
        let before = self.notifications.len();
        let now = std::time::Instant::now();
        self.notifications
            .retain(|n| n.expires_at.is_none_or(|exp| exp > now));
        self.notifications.len() != before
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
}

/// Origin metadata for a temporary SVG preview buffer (`:svg preview`).
#[derive(Debug, Clone)]
pub(crate) struct SvgPreviewSource {
    pub temp_png_path: PathBuf,
    pub display_name: String,
    pub source_buffer: Option<BufferId>,
    pub source_path: Option<PathBuf>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        let mut parent_dir: Option<PathBuf> = None;
        for src in self.svg_preview_sources.values() {
            if parent_dir.is_none() {
                parent_dir = src.temp_png_path.parent().map(PathBuf::from);
            }
            let _ = std::fs::remove_file(&src.temp_png_path);
        }
        if let Some(dir) = parent_dir {
            let _ = std::fs::remove_dir(dir);
        }
    }
}
