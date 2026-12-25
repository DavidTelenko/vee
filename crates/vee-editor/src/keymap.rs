use std::collections::HashMap;

use anyhow::{Result, anyhow};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};

/// Normalized key combination usable as a `HashMap` key in `KeyTrie`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeyCombo {
    pub code: KeyCode,
    pub modifiers: KeyModifiers,
}

impl KeyCombo {
    pub fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        Self::normalize(code, modifiers)
    }

    pub fn from_event(ev: KeyEvent) -> Self {
        Self::normalize(ev.code, ev.modifiers)
    }

    fn normalize(code: KeyCode, mut modifiers: KeyModifiers) -> Self {
        match code {
            KeyCode::Char(c) => {
                // For plain shifted characters (e.g. 'L', '$', 'G', '?'), terminals vary on
                // whether KeyModifiers::SHIFT is set. Strip SHIFT when no Ctrl/Alt is held.
                if !modifiers.contains(KeyModifiers::CONTROL)
                    && !modifiers.contains(KeyModifiers::ALT)
                {
                    modifiers.remove(KeyModifiers::SHIFT);
                    Self {
                        code: KeyCode::Char(c),
                        modifiers,
                    }
                } else if modifiers.contains(KeyModifiers::CONTROL) && c.is_ascii_uppercase() {
                    // Normalize Ctrl+'W' and Ctrl+Shift+'w' to the same KeyCombo
                    modifiers.insert(KeyModifiers::SHIFT);
                    Self {
                        code: KeyCode::Char(c.to_ascii_lowercase()),
                        modifiers,
                    }
                } else {
                    Self {
                        code: KeyCode::Char(c),
                        modifiers,
                    }
                }
            }
            _ => Self { code, modifiers },
        }
    }

    /// Formats a `KeyCombo` for human-readable display in which-key popups.
    pub fn display_label(&self, leader: char) -> String {
        let mut prefix = String::new();
        if self.modifiers.contains(KeyModifiers::CONTROL) {
            prefix.push_str("C-");
        }
        if self.modifiers.contains(KeyModifiers::ALT) {
            prefix.push_str("A-");
        }
        if self.modifiers.contains(KeyModifiers::SHIFT) {
            prefix.push_str("S-");
        }
        let base = match self.code {
            KeyCode::Char(c) if c == leader && prefix.is_empty() => "<leader>".to_string(),
            KeyCode::Char(' ') => "<Space>".to_string(),
            KeyCode::Char(c) => c.to_string(),
            KeyCode::Enter => "<CR>".to_string(),
            KeyCode::Esc => "<Esc>".to_string(),
            KeyCode::Tab => "<Tab>".to_string(),
            KeyCode::Backspace => "<BS>".to_string(),
            KeyCode::Delete => "<Del>".to_string(),
            KeyCode::Up => "<Up>".to_string(),
            KeyCode::Down => "<Down>".to_string(),
            KeyCode::Left => "<Left>".to_string(),
            KeyCode::Right => "<Right>".to_string(),
            KeyCode::F(n) => format!("<F{n}>"),
            other => format!("{other:?}"),
        };
        if prefix.is_empty() {
            base
        } else {
            format!("<{prefix}{}>", base.trim_matches(|c| c == '<' || c == '>'))
        }
    }
}

/// Built-in contextual actions for `vim-fugitive` special buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FugitiveAction {
    // Status normal actions
    Stage,
    Unstage,
    ToggleStage,
    UnstageAll,
    Discard,
    InlineDiffToggle,
    InlineDiffExpand,
    InlineDiffCollapse,
    IntentToAddOrExpand,
    OpenItem,
    Refresh,
    CmdlinePrepopulate,
    Close,
    PrevItem,
    NextItem,
    NextHunkAutoExpand,
    PrevHunkAutoExpand,
    PrevFile,
    NextFile,
    PrevSection,
    NextSection,
    GotoUntracked,
    GotoUnstaged,
    GotoStaged,
    GotoUnpushed,
    GotoUnpulled,
    GotoRecent,
    OpenGitignore,
    AddToExclude,
    Help,
    HelpCommit,
    HelpRevert,
    HelpMerge,
    HelpBranch,
    HelpPush,
    HelpRebase,
    HelpDiff,
    HelpStash,

    // Commit / Revert / Checkout / Stash
    Commit,
    CommitAmend,
    CommitAmendNoEdit,
    CommitReword,
    CommitRewordTarget,
    CommitFixup,
    CommitFixupRebase,
    CommitSquash,
    CommitSquashRebase,
    CommitInstantFixup,
    CommitVerbose,
    CommitVerboseAmend,
    CommitResetAuthorAmend,
    CommitResetAuthorNoEdit,
    CommitResetAuthorReword,
    RevertCommit,
    RevertCommitNoCommit,
    CheckoutCommit,
    StashPush,
    StashPushWorktree,
    StashPushAll,
    StashPop,
    StashApply,
    StashShow,
    StashDrop,

    // Push
    Push,
    PushSetUpstream,
    PushForceWithLease,
    PushForce,
    PushTags,

    // Rebase
    RebaseContinue,
    RebaseSkip,
    RebaseAbort,
    RebaseEditTodo,
    RebaseAutosquash,
    RebaseDrop,
    RebaseInteractive,
    RebaseInteractiveReword,
    RebaseInteractiveModify,

    // Diff
    DiffOpen,
    DiffClose,

    // Visual status actions
    VisualStage,
    VisualUnstage,
    VisualToggleStage,
    VisualDiscard,
    VisualInlineDiffToggle,
    VisualInlineDiffExpand,
    VisualInlineDiffCollapse,

    // Blame / Log / Object / Grep aux actions
    BlameOpenCommit,
    BlameReblame,
    BlameParentTilde,
    BlameParentCaret,
    BlameCmdlinePrepopulate,
    BlameResetParent,
    LogOpenCommit,
    LogResetParent,
    GrepOpenLocation,
}

impl FugitiveAction {
    pub fn description(self) -> &'static str {
        match self {
            Self::Stage | Self::VisualStage => "Stage",
            Self::Unstage | Self::VisualUnstage => "Unstage",
            Self::ToggleStage | Self::VisualToggleStage => "Toggle stage",
            Self::UnstageAll => "Unstage all",
            Self::Discard | Self::VisualDiscard => "Discard / reset",
            Self::InlineDiffToggle | Self::VisualInlineDiffToggle => "Toggle inline diff",
            Self::InlineDiffExpand | Self::VisualInlineDiffExpand => "Expand inline diff",
            Self::InlineDiffCollapse | Self::VisualInlineDiffCollapse => "Collapse inline diff",
            Self::IntentToAddOrExpand => "Intent-to-add / expand",
            Self::OpenItem => "Open item",
            Self::Refresh => "Refresh status",
            Self::CmdlinePrepopulate => "Git command with item",
            Self::Close => "Close fugitive",
            Self::PrevItem => "Prev item",
            Self::NextItem => "Next item",
            Self::NextHunkAutoExpand => "Next hunk",
            Self::PrevHunkAutoExpand => "Prev hunk",
            Self::PrevFile => "Prev file",
            Self::NextFile => "Next file",
            Self::PrevSection => "Prev section",
            Self::NextSection => "Next section",
            Self::GotoUntracked => "Untracked section",
            Self::GotoUnstaged => "Unstaged section",
            Self::GotoStaged => "Staged section",
            Self::GotoUnpushed => "Unpushed section",
            Self::GotoUnpulled => "Unpulled section",
            Self::GotoRecent => "Recent commits",
            Self::OpenGitignore => "Open .git/info/exclude",
            Self::AddToExclude => "Add to .git/info/exclude",
            Self::Help => "Fugitive help",
            Self::HelpCommit => "Commit help",
            Self::HelpRevert => "Revert help",
            Self::HelpMerge => "Merge help",
            Self::HelpBranch => "Branch/Checkout help",
            Self::HelpPush => "Push help",
            Self::HelpRebase => "Rebase help",
            Self::HelpDiff => "Diff help",
            Self::HelpStash => "Stash help",
            Self::Commit => "Commit",
            Self::CommitAmend => "Amend",
            Self::CommitAmendNoEdit => "Amend (no edit)",
            Self::CommitReword => "Reword HEAD",
            Self::CommitRewordTarget => "Reword commit",
            Self::CommitFixup => "Fixup commit",
            Self::CommitFixupRebase => "Fixup + rebase",
            Self::CommitSquash => "Squash commit",
            Self::CommitSquashRebase => "Squash + rebase",
            Self::CommitInstantFixup => "Instant fixup",
            Self::CommitVerbose => "Commit (verbose)",
            Self::CommitVerboseAmend => "Amend (verbose)",
            Self::CommitResetAuthorAmend => "Amend (reset author)",
            Self::CommitResetAuthorNoEdit => "Amend no-edit (reset author)",
            Self::CommitResetAuthorReword => "Reword (reset author)",
            Self::RevertCommit => "Revert commit",
            Self::RevertCommitNoCommit => "Revert (no commit)",
            Self::CheckoutCommit => "Checkout commit",
            Self::StashPush => "Stash push",
            Self::StashPushWorktree => "Stash worktree",
            Self::StashPushAll => "Stash all (untracked)",
            Self::StashPop => "Stash pop",
            Self::StashApply => "Stash apply",
            Self::StashShow => "Stash show",
            Self::StashDrop => "Stash drop",
            Self::Push => "Push",
            Self::PushSetUpstream => "Push (-u origin HEAD)",
            Self::PushForceWithLease => "Push (--force-with-lease)",
            Self::PushForce => "Push (--force)",
            Self::PushTags => "Push (--tags)",
            Self::RebaseContinue => "Rebase continue",
            Self::RebaseSkip => "Rebase skip",
            Self::RebaseAbort => "Rebase abort",
            Self::RebaseEditTodo => "Edit rebase todo",
            Self::RebaseAutosquash => "Rebase autosquash",
            Self::RebaseDrop => "Drop commit",
            Self::RebaseInteractive => "Rebase -i",
            Self::RebaseInteractiveReword => "Rebase -i (reword)",
            Self::RebaseInteractiveModify => "Rebase -i (modify)",
            Self::DiffOpen => "Open diff",
            Self::DiffClose => "Close diff",
            Self::BlameOpenCommit => "Show blamed commit",
            Self::BlameReblame => "Re-blame at commit",
            Self::BlameParentTilde => "Re-blame at parent (~)",
            Self::BlameParentCaret => "Re-blame at parent (^)",
            Self::BlameCmdlinePrepopulate => "Git command with commit",
            Self::BlameResetParent => "Reset to parent",
            Self::LogOpenCommit => "Show commit",
            Self::LogResetParent => "Reset to parent",
            Self::GrepOpenLocation => "Open match",
        }
    }
}

/// Action bound to a key sequence in `config.toml` under `[keys.<mode>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyAction {
    NoOp,
    ExCommand(String),
    /// Prefills the Ex command line without executing (supports template placeholders).
    CmdlinePrefill(String),
    Sequence(Vec<KeyAction>),
    Fugitive(FugitiveAction),

    // Mode / basic actions
    NormalMode,
    SaveIfModified,
    Quit,
    Undo,
    Redo,

    // Motions & Jumps
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    MoveWordForward,
    MoveWordBackward,
    SpiderW,
    SpiderE,
    SpiderB,
    SpiderGe,
    HopWord,
    HopChar1,
    HopLine,
    HopPattern,
    GotoLineStart,
    GotoFirstNonBlank,
    GotoLineEnd,
    MatchBracket,
    HalfPageUp,
    HalfPageDown,
    CenterCursor,
    JumpBack,
    JumpForward,
    BufferPrev,
    BufferNext,
    OpenFileUnderCursor,

    // Insert / Edit helpers
    DeleteWordBackward,
    DeleteWordForward,
    VisualPasteNoYank,

    // Oil
    OpenOil,
    OilSelect,
    OilSelectVsplit,
    OilSelectSplit,
    OilParent,
    OilOpenCwd,
    OilCd,
    OilUnpack,
    OilArchive,
    OilRefresh,
    OilClose,
    OilToggleHidden,
    OilHelp,
    OpenExternal,

    // Image viewer
    ImageZoomIn,
    ImageZoomOut,
    ImageZoomReset,
    ImageReload,
    ImageClose,

    // Finder / Search
    FindFiles,
    LiveGrep,
    LiveGrepSelection,
    FindBuffers,
    FindDiagnostics,
    FindErrors,
    FindDocumentSymbols,
    FindGitCommits,
    FindCurrentBuffer,

    // Git
    ToggleGitStatus,
    ToggleGitDiff,
    GitPreviewHunk,
    GitStageHunk,
    GitResetHunk,
    GitBlameLine,
    GitBlameFile,
    NextGitHunk,
    PrevGitHunk,
    InsertBlankLineBelow,
    InsertBlankLineAbove,

    // LSP / Diagnostics / Format / Refactor
    LspGotoDefinition,
    LspReferences,
    LspHover,
    LspRename,
    LspCodeAction,
    SpellSuggest,
    LspRefactorExtract,
    LspRefactorInline,
    DiagnosticFloat,
    FormatBuffer,
    GrappleToggle,
    GrappleToggleTags,
    GrappleCycleNext,
    GrappleCyclePrev,
    GrappleReset,
    ReplaceWord,
    ReplaceSelection,
    NextDiagnostic,
    PrevDiagnostic,
    NextError,
    PrevError,
    NextWarning,
    PrevWarning,

    // Multicursor
    MulticursorAddNext,
    MulticursorAddPrev,
    MulticursorSkipNext,
    MulticursorSkipPrev,
    MulticursorAddAll,
    MulticursorAddVisual,
    MulticursorMatch,
    MulticursorRestore,
    MulticursorAlign,
    MulticursorToggle,
    MulticursorAddAbove,
    MulticursorAddBelow,
    MulticursorPrevPrimary,
    MulticursorNextPrimary,
    MulticursorDeletePrimary,

    // Buffers & UI
    OpenUndotree,
    UndoTreeJump,
    UndoTreeClose,
    QuickfixToggle,
    QuickfixOpen,
    QuickfixClose,
    QuickfixNext,
    QuickfixPrev,
    QuickfixSelect,
    QuickfixExport,
    QuickfixImport,
    FinderSendToQuickfix,
    ToggleZenMode,
    CloseAllBuffers,
    YankRelativePath,

    // Window splits & navigation
    WindowFocusLeft,
    WindowFocusDown,
    WindowFocusUp,
    WindowFocusRight,
    WindowSplitHorizontal,
    WindowSplitVertical,
    WindowClose,
    WindowOnly,
    WindowNext,
    WindowPrev,
    WindowEqualize,
    WindowSwap,

    // nvim-surround
    SurroundNormal,
    SurroundNormalCur,
    SurroundNormalLine,
    SurroundNormalCurLine,
    SurroundDelete,
    SurroundChange,
    SurroundChangeLine,
    SurroundVisual,
    SurroundVisualLine,
    SurroundInsert,
    SurroundInsertLine,

    // Treesitter text objects swap
    SwapTextObjectNext(String),
    SwapTextObjectPrev(String),
}

impl KeyAction {
    pub fn parse(raw: &str) -> Result<Self> {
        let s = raw.trim();
        if let Some(rest) = s
            .strip_prefix("prompt:")
            .or_else(|| s.strip_prefix("cmdline:"))
        {
            let cmd = rest.trim_start().trim_start_matches(':');
            return Ok(Self::CmdlinePrefill(cmd.to_string()));
        }
        if let Some(cmd) = s.strip_prefix(':') {
            let trimmed = cmd.trim();
            let stripped = trimmed
                .strip_suffix("<CR>")
                .or_else(|| trimmed.strip_suffix("<cr>"))
                .unwrap_or(trimmed);
            return Ok(Self::ExCommand(stripped.trim().to_string()));
        }
        let lower = s.to_ascii_lowercase();
        let action = match lower.as_str() {
            "no_op" | "nop" | "<nop>" | "none" => Self::NoOp,
            "normal_mode" => Self::NormalMode,
            "save" | "update" | "save_if_modified" => Self::SaveIfModified,
            "quit" => Self::Quit,
            "undo" => Self::Undo,
            "redo" => Self::Redo,

            "move_left" | "move_char_left" => Self::MoveLeft,
            "move_right" | "move_char_right" => Self::MoveRight,
            "move_up" | "move_line_up" => Self::MoveUp,
            "move_down" | "move_line_down" => Self::MoveDown,
            "move_word_forward" | "move_next_word_start" => Self::MoveWordForward,
            "move_word_backward" | "move_prev_word_start" => Self::MoveWordBackward,
            "spider_w" => Self::SpiderW,
            "spider_e" => Self::SpiderE,
            "spider_b" => Self::SpiderB,
            "spider_ge" => Self::SpiderGe,
            "hop_word" | "hop_camel_case" => Self::HopWord,
            "hop_char1" | "hop_char" => Self::HopChar1,
            "hop_line" | "hop_lines" => Self::HopLine,
            "hop_pattern" | "hop_patterns" => Self::HopPattern,
            "goto_line_start" => Self::GotoLineStart,
            "goto_first_nonwhitespace" | "goto_first_non_blank" => Self::GotoFirstNonBlank,
            "goto_line_end" => Self::GotoLineEnd,
            "match_brackets" | "match_bracket" => Self::MatchBracket,
            "half_page_up" | "page_cursor_half_up" => Self::HalfPageUp,
            "half_page_down" | "page_cursor_half_down" => Self::HalfPageDown,
            "center_cursor" => Self::CenterCursor,
            "jump_backward" | "jump_back" => Self::JumpBack,
            "jump_forward" => Self::JumpForward,
            "buffer_prev" | "prev_buffer" => Self::BufferPrev,
            "buffer_next" | "next_buffer" => Self::BufferNext,
            "open_file_under_cursor" | "goto_file" => Self::OpenFileUnderCursor,

            "delete_word_backward" => Self::DeleteWordBackward,
            "delete_word_forward" => Self::DeleteWordForward,
            "visual_paste_no_yank" | "replace_selections_with_clipboard" => Self::VisualPasteNoYank,

            "open_oil" | "oil" => Self::OpenOil,
            "oil_select" => Self::OilSelect,
            "oil_select_vsplit" => Self::OilSelectVsplit,
            "oil_select_split" => Self::OilSelectSplit,
            "oil_parent" => Self::OilParent,
            "oil_open_cwd" => Self::OilOpenCwd,
            "oil_cd" | "oil_set_root" | "oil_tcd" => Self::OilCd,
            "oil_unpack" => Self::OilUnpack,
            "oil_archive" => Self::OilArchive,
            "oil_refresh" => Self::OilRefresh,
            "oil_close" => Self::OilClose,
            "oil_toggle_hidden" => Self::OilToggleHidden,
            "oil_help" => Self::OilHelp,
            "open_external" | "oil_open_external" => Self::OpenExternal,

            "image_zoom_in" => Self::ImageZoomIn,
            "image_zoom_out" => Self::ImageZoomOut,
            "image_zoom_reset" => Self::ImageZoomReset,
            "image_reload" => Self::ImageReload,
            "image_close" => Self::ImageClose,

            "find_files" | "file_picker" => Self::FindFiles,
            "live_grep" | "global_search" => Self::LiveGrep,
            "live_grep_selection" => Self::LiveGrepSelection,
            "find_buffers" | "buffer_picker" => Self::FindBuffers,
            "find_diagnostics" | "diagnostics_picker" => Self::FindDiagnostics,
            "find_errors" => Self::FindErrors,
            "find_document_symbols" | "symbol_picker" => Self::FindDocumentSymbols,
            "find_git_commits" => Self::FindGitCommits,
            "find_current_buffer" => Self::FindCurrentBuffer,

            "toggle_git_status" | "git_status" => Self::ToggleGitStatus,
            "toggle_git_diff" | "git_diff" => Self::ToggleGitDiff,
            "git_preview_hunk" => Self::GitPreviewHunk,
            "git_stage_hunk" => Self::GitStageHunk,
            "git_reset_hunk" => Self::GitResetHunk,
            "git_blame_line" => Self::GitBlameLine,
            "git_blame_file" => Self::GitBlameFile,
            "next_git_hunk" | "goto_next_change" => Self::NextGitHunk,
            "prev_git_hunk" | "goto_prev_change" => Self::PrevGitHunk,
            "insert_blank_line_below" => Self::InsertBlankLineBelow,
            "insert_blank_line_above" => Self::InsertBlankLineAbove,

            "lsp_goto_definition" | "goto_definition" => Self::LspGotoDefinition,
            "lsp_references" | "goto_reference" => Self::LspReferences,
            "lsp_hover" | "hover" => Self::LspHover,
            "lsp_rename" | "rename_symbol" => Self::LspRename,
            "lsp_code_action" | "code_action" => Self::LspCodeAction,
            "spell_suggest" | "spell_suggestions" => Self::SpellSuggest,
            "lsp_refactor_extract" | "refactor_extract" => Self::LspRefactorExtract,
            "lsp_refactor_inline" | "refactor_inline" => Self::LspRefactorInline,
            "diagnostic_float" | "show_diagnostic" => Self::DiagnosticFloat,
            "format_buffer" | "format" => Self::FormatBuffer,
            "grapple_toggle" => Self::GrappleToggle,
            "grapple_toggle_tags" | "grapple_menu" => Self::GrappleToggleTags,
            "grapple_cycle_next" => Self::GrappleCycleNext,
            "grapple_cycle_prev" => Self::GrappleCyclePrev,
            "grapple_reset" => Self::GrappleReset,
            "replace_word" => Self::ReplaceWord,
            "replace_selection" => Self::ReplaceSelection,
            "next_diagnostic" | "goto_next_diag" => Self::NextDiagnostic,
            "prev_diagnostic" | "goto_prev_diag" => Self::PrevDiagnostic,
            "next_error" => Self::NextError,
            "prev_error" => Self::PrevError,
            "next_warning" => Self::NextWarning,
            "prev_warning" => Self::PrevWarning,

            "multicursor_add_next" => Self::MulticursorAddNext,
            "multicursor_add_prev" => Self::MulticursorAddPrev,
            "multicursor_skip_next" => Self::MulticursorSkipNext,
            "multicursor_skip_prev" => Self::MulticursorSkipPrev,
            "multicursor_add_all" => Self::MulticursorAddAll,
            "multicursor_add_visual" => Self::MulticursorAddVisual,
            "multicursor_match" => Self::MulticursorMatch,
            "multicursor_restore" => Self::MulticursorRestore,
            "multicursor_align" => Self::MulticursorAlign,
            "multicursor_toggle" => Self::MulticursorToggle,
            "multicursor_add_above" | "copy_selection_on_prev_line" => Self::MulticursorAddAbove,
            "multicursor_add_below" | "copy_selection_on_next_line" => Self::MulticursorAddBelow,
            "multicursor_prev_primary" => Self::MulticursorPrevPrimary,
            "multicursor_next_primary" => Self::MulticursorNextPrimary,
            "multicursor_delete_primary" => Self::MulticursorDeletePrimary,

            "open_undotree" | "undotree" => Self::OpenUndotree,
            "undotree_jump" => Self::UndoTreeJump,
            "undotree_close" => Self::UndoTreeClose,
            "quickfix_toggle" | "qtoggle" => Self::QuickfixToggle,
            "quickfix_open" | "qopen" => Self::QuickfixOpen,
            "quickfix_close" | "qclose" => Self::QuickfixClose,
            "quickfix_next" | "qnext" => Self::QuickfixNext,
            "quickfix_prev" | "qprev" => Self::QuickfixPrev,
            "quickfix_select" => Self::QuickfixSelect,
            "quickfix_export" | "qexport" => Self::QuickfixExport,
            "quickfix_import" | "qimport" => Self::QuickfixImport,
            "finder_send_to_quickfix" => Self::FinderSendToQuickfix,
            "toggle_zen_mode" | "zen_mode" => Self::ToggleZenMode,
            "close_all_buffers" => Self::CloseAllBuffers,
            "yank_relative_path" => Self::YankRelativePath,

            "window_focus_left" | "wincmd_h" => Self::WindowFocusLeft,
            "window_focus_down" | "wincmd_j" => Self::WindowFocusDown,
            "window_focus_up" | "wincmd_k" => Self::WindowFocusUp,
            "window_focus_right" | "wincmd_l" => Self::WindowFocusRight,
            "window_split_horizontal" | "split" | "hsplit" => Self::WindowSplitHorizontal,
            "window_split_vertical" | "vsplit" => Self::WindowSplitVertical,
            "window_close" | "wincmd_c" => Self::WindowClose,
            "window_only" | "only" => Self::WindowOnly,
            "window_next" | "wincmd_w" => Self::WindowNext,
            "window_prev" | "wincmd_W" => Self::WindowPrev,
            "window_equalize" => Self::WindowEqualize,
            "window_swap" => Self::WindowSwap,

            "surround_normal" => Self::SurroundNormal,
            "surround_normal_cur" => Self::SurroundNormalCur,
            "surround_normal_line" => Self::SurroundNormalLine,
            "surround_normal_cur_line" => Self::SurroundNormalCurLine,
            "surround_delete" => Self::SurroundDelete,
            "surround_change" => Self::SurroundChange,
            "surround_change_line" => Self::SurroundChangeLine,
            "surround_visual" => Self::SurroundVisual,
            "surround_visual_line" => Self::SurroundVisualLine,
            "surround_insert" => Self::SurroundInsert,
            "surround_insert_line" => Self::SurroundInsertLine,
            "swap_parameter_next" => Self::SwapTextObjectNext("parameter.inner".into()),
            "swap_parameter_prev" => Self::SwapTextObjectPrev("parameter.inner".into()),
            "swap_function_next" => Self::SwapTextObjectNext("function.inner".into()),
            "swap_function_prev" => Self::SwapTextObjectPrev("function.inner".into()),
            "swap_class_next" => Self::SwapTextObjectNext("class.inner".into()),
            "swap_class_prev" => Self::SwapTextObjectPrev("class.inner".into()),
            "swap_block_next" => Self::SwapTextObjectNext("block.inner".into()),
            "swap_block_prev" => Self::SwapTextObjectPrev("block.inner".into()),
            _ => return Err(anyhow!("unknown keymap action '{raw}'")),
        };
        Ok(action)
    }

    pub fn from_toml_value(val: &toml::Value) -> Result<Self> {
        match val {
            toml::Value::String(s) => Self::parse(s),
            toml::Value::Array(arr) => {
                let mut actions = Vec::with_capacity(arr.len());
                for item in arr {
                    let s = item
                        .as_str()
                        .ok_or_else(|| anyhow!("keymap macro array items must be strings"))?;
                    actions.push(Self::parse(s)?);
                }
                Ok(Self::Sequence(actions))
            }
            toml::Value::Table(tbl) => Self::from_action_table(tbl),
            _ => Err(anyhow!(
                "keymap value must be a string, array, or nested table"
            )),
        }
    }

    fn is_action_table(tbl: &toml::Table) -> bool {
        if tbl.is_empty() {
            return false;
        }
        let has_cmd_key = tbl.contains_key("prompt")
            || tbl.contains_key("cmdline")
            || tbl.contains_key("run")
            || tbl.contains_key("command");
        if !has_cmd_key {
            return false;
        }
        tbl.keys().all(|k| {
            matches!(
                k.as_str(),
                "prompt" | "cmdline" | "run" | "command" | "execute" | "desc"
            )
        })
    }

    fn from_action_table(tbl: &toml::Table) -> Result<Self> {
        if let Some(s) = tbl
            .get("prompt")
            .or_else(|| tbl.get("cmdline"))
            .and_then(|v| v.as_str())
        {
            let cmd = s.trim_start().trim_start_matches(':');
            return Ok(Self::CmdlinePrefill(cmd.to_string()));
        }
        if let Some(s) = tbl.get("run").and_then(|v| v.as_str()) {
            let cmd = s.trim().trim_start_matches(':');
            return Ok(Self::ExCommand(cmd.to_string()));
        }
        if let Some(s) = tbl.get("command").and_then(|v| v.as_str()) {
            let execute = tbl.get("execute").and_then(|v| v.as_bool()).unwrap_or(true);
            let cmd = s.trim_start().trim_start_matches(':');
            return if execute {
                Ok(Self::ExCommand(cmd.trim().to_string()))
            } else {
                Ok(Self::CmdlinePrefill(cmd.to_string()))
            };
        }
        Err(anyhow!("invalid keymap action table"))
    }

    /// Human-readable description for which-key guides.
    pub fn description(&self) -> String {
        match self {
            Self::NoOp => "No-op".into(),
            Self::ExCommand(cmd) => format!(":{cmd}"),
            Self::CmdlinePrefill(cmd) => format!(":{cmd}…"),
            Self::Sequence(seq) => seq
                .iter()
                .map(|a| a.description())
                .collect::<Vec<_>>()
                .join(", "),
            Self::NormalMode => "Normal mode".into(),
            Self::SaveIfModified => "Save buffer".into(),
            Self::Quit => "Quit / Close split".into(),
            Self::Undo => "Undo".into(),
            Self::Redo => "Redo".into(),
            Self::OpenOil => "Open parent dir (Oil)".into(),
            Self::OilSelect => "Open entry".into(),
            Self::OilSelectVsplit => "Open in vsplit".into(),
            Self::OilSelectSplit => "Open in split".into(),
            Self::OilParent => "Parent directory".into(),
            Self::OilOpenCwd => "Open workspace root".into(),
            Self::OilCd => "Set cwd to directory".into(),
            Self::OilUnpack => "Unpack archive".into(),
            Self::OilArchive => "Archive entry".into(),
            Self::OilRefresh => "Refresh Oil".into(),
            Self::OilClose => "Close Oil".into(),
            Self::OilToggleHidden => "Toggle hidden files".into(),
            Self::OilHelp => "Oil help".into(),
            Self::OpenExternal => "Open externally".into(),
            Self::ImageZoomIn => "Zoom in image".into(),
            Self::ImageZoomOut => "Zoom out image".into(),
            Self::ImageZoomReset => "Reset image zoom".into(),
            Self::ImageReload => "Reload image".into(),
            Self::ImageClose => "Close image".into(),
            Self::FindFiles => "Find files".into(),
            Self::LiveGrep => "Live grep".into(),
            Self::LiveGrepSelection => "Live grep selection".into(),
            Self::FindBuffers => "Buffers".into(),
            Self::FindDiagnostics => "Diagnostics".into(),
            Self::FindErrors => "Errors".into(),
            Self::FindDocumentSymbols => "Document symbols".into(),
            Self::FindGitCommits => "Git commits".into(),
            Self::FindCurrentBuffer => "Search current buffer".into(),
            Self::ToggleGitStatus => "Git status (Fugitive)".into(),
            Self::ToggleGitDiff => "Toggle Git diff".into(),
            Self::GitPreviewHunk => "Preview hunk".into(),
            Self::GitStageHunk => "Stage hunk".into(),
            Self::GitResetHunk => "Reset hunk".into(),
            Self::GitBlameLine => "Blame line".into(),
            Self::GitBlameFile => "Blame file".into(),
            Self::NextGitHunk => "Next git hunk".into(),
            Self::PrevGitHunk => "Prev git hunk".into(),
            Self::InsertBlankLineBelow => "Insert blank line below".into(),
            Self::InsertBlankLineAbove => "Insert blank line above".into(),
            Self::LspGotoDefinition => "Goto definition".into(),
            Self::LspReferences => "References".into(),
            Self::LspHover => "Hover docs".into(),
            Self::LspRename => "LSP rename".into(),
            Self::LspCodeAction => "LSP code action".into(),
            Self::SpellSuggest => "Spell suggestions".into(),
            Self::LspRefactorExtract => "LSP extract".into(),
            Self::LspRefactorInline => "LSP inline".into(),
            Self::DiagnosticFloat => "Show diagnostic".into(),
            Self::FormatBuffer => "Format buffer".into(),
            Self::GrappleToggle => "Toggle Grapple tag".into(),
            Self::GrappleToggleTags => "Open Grapple menu".into(),
            Self::GrappleCycleNext => "Next Grapple tag".into(),
            Self::GrappleCyclePrev => "Prev Grapple tag".into(),
            Self::GrappleReset => "Reset Grapple tags".into(),
            Self::ReplaceWord => "Replace word".into(),
            Self::ReplaceSelection => "Replace selection".into(),
            Self::NextDiagnostic => "Next diagnostic".into(),
            Self::PrevDiagnostic => "Prev diagnostic".into(),
            Self::NextError => "Next error".into(),
            Self::PrevError => "Prev error".into(),
            Self::NextWarning => "Next warning".into(),
            Self::PrevWarning => "Prev warning".into(),
            Self::OpenUndotree => "Undotree".into(),
            Self::UndoTreeJump => "Jump to undo node".into(),
            Self::UndoTreeClose => "Close undotree".into(),
            Self::QuickfixToggle => "Toggle quickfix".into(),
            Self::QuickfixOpen => "Open quickfix".into(),
            Self::QuickfixClose => "Close quickfix".into(),
            Self::QuickfixNext => "Next quickfix item".into(),
            Self::QuickfixPrev => "Prev quickfix item".into(),
            Self::QuickfixSelect => "Jump to quickfix item".into(),
            Self::QuickfixExport => "Export quickfix list".into(),
            Self::QuickfixImport => "Import quickfix list".into(),
            Self::FinderSendToQuickfix => "Send finder results to quickfix".into(),
            Self::ToggleZenMode => "Zen mode".into(),
            Self::CloseAllBuffers => "Close all buffers".into(),
            Self::YankRelativePath => "Yank relative path".into(),
            Self::WindowFocusLeft => "Left pane".into(),
            Self::WindowFocusDown => "Bottom pane".into(),
            Self::WindowFocusUp => "Top pane".into(),
            Self::WindowFocusRight => "Right pane".into(),
            Self::WindowSplitHorizontal => "Split horizontal".into(),
            Self::WindowSplitVertical => "Split vertical".into(),
            Self::WindowClose => "Close window".into(),
            Self::WindowOnly => "Focus current window".into(),
            Self::WindowNext => "Next window".into(),
            Self::WindowPrev => "Prev window".into(),
            Self::WindowEqualize => "Equalize windows".into(),
            Self::WindowSwap => "Swap windows".into(),
            Self::MatchBracket => "Matching bracket".into(),
            Self::OpenFileUnderCursor => "Open file under cursor".into(),
            Self::HopWord => "Hop word".into(),
            Self::HopChar1 => "Hop char".into(),
            Self::HopLine => "Hop line".into(),
            Self::HopPattern => "Hop pattern".into(),
            Self::SurroundNormal => "Add surround".into(),
            Self::SurroundNormalCur => "Add surround line".into(),
            Self::SurroundNormalLine => "Add surround (newline)".into(),
            Self::SurroundNormalCurLine => "Add surround line (newline)".into(),
            Self::SurroundDelete => "Delete surround".into(),
            Self::SurroundChange => "Change surround".into(),
            Self::SurroundChangeLine => "Change surround (newline)".into(),
            Self::SurroundVisual => "Surround selection".into(),
            Self::SurroundVisualLine => "Surround selection (newline)".into(),
            Self::SurroundInsert => "Surround insert".into(),
            Self::SurroundInsertLine => "Surround insert (newline)".into(),
            Self::SwapTextObjectNext(cap) => format!("Swap next {cap}"),
            Self::SwapTextObjectPrev(cap) => format!("Swap previous {cap}"),
            Self::Fugitive(f) => f.description().into(),
            other => format!("{other:?}"),
        }
    }
}

/// Parses a single key token in either Helix (`C-S-w`, `A-u`, `space`, `ret`) or
/// Neovim angle-bracket (`<C-S-w>`, `<A-u>`, `<Space>`, `<CR>`, `<leader>`) notation.
pub fn parse_key_token(token: &str, leader: char) -> Result<KeyCombo> {
    let inner = token
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(token);

    if inner.eq_ignore_ascii_case("leader") {
        return Ok(KeyCombo::new(KeyCode::Char(leader), KeyModifiers::NONE));
    }

    let mut modifiers = KeyModifiers::NONE;
    let mut rest = inner;

    // Parse modifier prefixes like C-, S-, A-, M-
    loop {
        if let Some(after) = rest.strip_prefix("C-").or_else(|| rest.strip_prefix("c-")) {
            modifiers.insert(KeyModifiers::CONTROL);
            rest = after;
        } else if let Some(after) = rest
            .strip_prefix("A-")
            .or_else(|| rest.strip_prefix("a-"))
            .or_else(|| rest.strip_prefix("M-"))
            .or_else(|| rest.strip_prefix("m-"))
        {
            modifiers.insert(KeyModifiers::ALT);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("S-").or_else(|| rest.strip_prefix("s-")) {
            modifiers.insert(KeyModifiers::SHIFT);
            rest = after;
        } else {
            break;
        }
    }

    let lower = rest.to_ascii_lowercase();
    let code = match lower.as_str() {
        "space" => KeyCode::Char(' '),
        "ret" | "cr" | "enter" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "bs" | "backspace" => KeyCode::Backspace,
        "tab" => KeyCode::Tab,
        "del" | "delete" => KeyCode::Delete,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        _ if lower.starts_with('f') && lower.len() <= 3 => {
            if let Ok(n) = lower[1..].parse::<u8>() {
                KeyCode::F(n)
            } else {
                let mut chars = rest.chars();
                let ch = chars.next().ok_or_else(|| anyhow!("empty key token"))?;
                if chars.next().is_some() {
                    return Err(anyhow!("invalid key token '{token}'"));
                }
                KeyCode::Char(ch)
            }
        }
        _ => {
            let mut chars = rest.chars();
            let ch = chars.next().ok_or_else(|| anyhow!("empty key token"))?;
            if chars.next().is_some() {
                return Err(anyhow!("invalid key token '{token}'"));
            }
            KeyCode::Char(ch)
        }
    };

    Ok(KeyCombo::new(code, modifiers))
}

/// Parses a key sequence string into `Vec<KeyCombo>`.
/// Supports `<leader>sf`, `C-S-w`, `<A-u>`, `gm`, `]s`, `space`, `ret`, etc.
pub fn parse_key_sequence(spec: &str, leader: char) -> Result<Vec<KeyCombo>> {
    if spec.is_empty() {
        return Err(anyhow!("empty key sequence"));
    }

    // Single Helix-style token (e.g. "C-d", "A-u", "C-S-w", "space", "ret", "pageup", "F1")
    if !spec.contains('<') && (spec.contains('-') || spec.len() > 1) {
        if let Ok(single) = parse_key_token(spec, leader) {
            return Ok(vec![single]);
        }
    }

    let mut out = Vec::new();
    let mut chars = spec.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '<' {
            if let Some(rel_end) = spec[idx + 1..].find('>') {
                let end = idx + 1 + rel_end;
                let tok = &spec[idx..=end];
                out.push(parse_key_token(tok, leader)?);
                while let Some(&(next_idx, _)) = chars.peek() {
                    if next_idx <= end {
                        chars.next();
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(KeyCombo::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }

    if out.is_empty() {
        return Err(anyhow!("empty key sequence '{spec}'"));
    }
    Ok(out)
}

#[derive(Debug, Clone)]
enum KeyNode {
    Action(KeyAction),
    Prefix(HashMap<KeyCombo, KeyNode>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LookupResult {
    Matched(KeyAction),
    Pending,
    NoMatch,
}

/// Prefix tree for arbitrary-depth key sequences.
#[derive(Debug, Clone, Default)]
pub struct KeyTrie {
    root: HashMap<KeyCombo, KeyNode>,
}

impl KeyTrie {
    pub fn is_empty(&self) -> bool {
        self.root.is_empty()
    }

    pub fn insert(&mut self, seq: &[KeyCombo], action: KeyAction) {
        if seq.is_empty() {
            return;
        }
        insert_into(&mut self.root, seq, action);
    }

    /// Parses a key sequence specification and inserts `action` into the trie.
    pub fn bind(&mut self, spec: &str, leader: char, action: KeyAction) {
        if let Ok(seq) = parse_key_sequence(spec, leader) {
            self.insert(&seq, action);
        }
    }

    /// Resolves `seq` across a prioritized slice of keymap tries (highest priority first).
    ///
    /// A higher-priority `Matched` wins immediately; a higher-priority `Pending` defers
    /// lower-priority matches so longer overlay sequences can complete; `NoMatch` falls
    /// through to the next layer.
    pub fn lookup_layered(tries: &[&KeyTrie], seq: &[KeyCombo]) -> LookupResult {
        let mut any_pending = false;
        for trie in tries {
            match trie.lookup(seq) {
                LookupResult::Matched(action) => {
                    if !any_pending {
                        return LookupResult::Matched(action);
                    }
                }
                LookupResult::Pending => {
                    any_pending = true;
                }
                LookupResult::NoMatch => {}
            }
        }
        if any_pending {
            LookupResult::Pending
        } else {
            LookupResult::NoMatch
        }
    }

    /// Collects merged immediate children under `prefix` across prioritized tries
    /// (for which-key guides). Earlier tries win on duplicate key combos.
    pub fn children_layered(
        tries: &[&KeyTrie],
        prefix: &[KeyCombo],
    ) -> Vec<(KeyCombo, Option<KeyAction>)> {
        let mut merged: HashMap<KeyCombo, Option<KeyAction>> = HashMap::new();
        for trie in tries {
            for (combo, act) in trie.children(prefix) {
                merged.entry(combo).or_insert(act);
            }
        }
        merged.into_iter().collect()
    }

    pub fn lookup(&self, seq: &[KeyCombo]) -> LookupResult {
        if seq.is_empty() {
            return LookupResult::NoMatch;
        }
        let mut map = &self.root;
        for (i, combo) in seq.iter().enumerate() {
            match map.get(combo) {
                Some(KeyNode::Action(act)) => {
                    if i + 1 == seq.len() {
                        return LookupResult::Matched(act.clone());
                    } else {
                        return LookupResult::NoMatch;
                    }
                }
                Some(KeyNode::Prefix(next)) => {
                    if i + 1 == seq.len() {
                        return LookupResult::Pending;
                    }
                    map = next;
                }
                None => return LookupResult::NoMatch,
            }
        }
        LookupResult::NoMatch
    }

    /// Returns the immediate children under `prefix` in the trie (for which-key guides).
    /// Each entry is `(next_key, Some(action))` for a leaf or `(next_key, None)` for a subgroup.
    pub fn children(&self, prefix: &[KeyCombo]) -> Vec<(KeyCombo, Option<KeyAction>)> {
        let mut map = &self.root;
        for combo in prefix {
            match map.get(combo) {
                Some(KeyNode::Prefix(next)) => map = next,
                _ => return Vec::new(),
            }
        }
        map.iter()
            .map(|(&combo, node)| match node {
                KeyNode::Action(act) => (combo, Some(act.clone())),
                KeyNode::Prefix(_) => (combo, None),
            })
            .collect()
    }

    /// Loads a Helix-style TOML table (supporting both flat keys like `"<leader>sf"` and
    /// nested prefix tables like `[keys.normal.g] m = "match_brackets"`).
    pub fn load_toml_table(&mut self, table: &toml::Table, leader: char) {
        load_table_recursive(self, &[], table, leader);
    }
}

fn insert_into(map: &mut HashMap<KeyCombo, KeyNode>, seq: &[KeyCombo], action: KeyAction) {
    let first = seq[0];
    if seq.len() == 1 {
        map.insert(first, KeyNode::Action(action));
        return;
    }
    let entry = map
        .entry(first)
        .or_insert_with(|| KeyNode::Prefix(HashMap::new()));
    if !matches!(entry, KeyNode::Prefix(_)) {
        *entry = KeyNode::Prefix(HashMap::new());
    }
    if let KeyNode::Prefix(child) = entry {
        insert_into(child, &seq[1..], action);
    }
}

fn load_table_recursive(
    trie: &mut KeyTrie,
    prefix: &[KeyCombo],
    table: &toml::Table,
    leader: char,
) {
    for (k, v) in table {
        let Ok(mut seq) = parse_key_sequence(k, leader) else {
            continue;
        };
        let mut full = prefix.to_vec();
        full.append(&mut seq);
        match v {
            toml::Value::Table(sub) if !KeyAction::is_action_table(sub) => {
                load_table_recursive(trie, &full, sub, leader);
            }
            other => {
                if let Ok(action) = KeyAction::from_toml_value(other) {
                    trie.insert(&full, action);
                }
            }
        }
    }
}

/// Raw `[keys]` section deserialized from `config.toml` (Helix-compatible).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct KeysConfig {
    pub normal: toml::Table,
    pub insert: toml::Table,
    #[serde(alias = "select")]
    pub visual: toml::Table,
    pub oil: toml::Table,
    pub undotree: toml::Table,
    pub fugitive: toml::Table,
    pub quickfix: toml::Table,
    pub finder: toml::Table,
}

/// Compiled user keybinding overrides per mode.
#[derive(Debug, Clone, Default)]
pub struct Keymaps {
    pub normal: KeyTrie,
    pub insert: KeyTrie,
    pub visual: KeyTrie,
    pub oil: KeyTrie,
    pub undotree: KeyTrie,
    pub fugitive: KeyTrie,
    pub quickfix: KeyTrie,
    pub finder: KeyTrie,
}

impl KeysConfig {
    pub fn compile(&self, leader: char) -> Keymaps {
        let mut km = Keymaps::default();
        // Seed configurable defaults first so user `[keys.*]` tables always override them.
        km.normal
            .bind("<leader>q", leader, KeyAction::QuickfixToggle);
        km.normal.bind("]q", leader, KeyAction::QuickfixNext);
        km.normal.bind("[q", leader, KeyAction::QuickfixPrev);
        km.normal
            .bind("<leader>Qs", leader, KeyAction::QuickfixExport);
        km.normal
            .bind("<leader>Ql", leader, KeyAction::QuickfixImport);
        km.finder
            .bind("<C-q>", leader, KeyAction::FinderSendToQuickfix);
        // Treesitter text object swaps (matching nvim-treesitter-textobjects config)
        km.normal.bind(
            "<leader>Sa",
            leader,
            KeyAction::SwapTextObjectNext("parameter.inner".into()),
        );
        km.normal.bind(
            "<leader>SA",
            leader,
            KeyAction::SwapTextObjectPrev("parameter.inner".into()),
        );
        km.normal.bind(
            "<leader>Sf",
            leader,
            KeyAction::SwapTextObjectNext("function.inner".into()),
        );
        km.normal.bind(
            "<leader>SF",
            leader,
            KeyAction::SwapTextObjectPrev("function.inner".into()),
        );
        km.normal.bind(
            "<leader>Sc",
            leader,
            KeyAction::SwapTextObjectNext("class.inner".into()),
        );
        km.normal.bind(
            "<leader>SC",
            leader,
            KeyAction::SwapTextObjectPrev("class.inner".into()),
        );
        km.normal.bind(
            "<leader>Sb",
            leader,
            KeyAction::SwapTextObjectNext("block.inner".into()),
        );
        km.normal.bind(
            "<leader>SB",
            leader,
            KeyAction::SwapTextObjectPrev("block.inner".into()),
        );

        km.normal.load_toml_table(&self.normal, leader);
        km.insert.load_toml_table(&self.insert, leader);
        km.visual.load_toml_table(&self.visual, leader);
        km.oil.load_toml_table(&self.oil, leader);
        km.undotree.load_toml_table(&self.undotree, leader);
        km.fugitive.load_toml_table(&self.fugitive, leader);
        km.quickfix.load_toml_table(&self.quickfix, leader);
        km.finder.load_toml_table(&self.finder, leader);
        km
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_helix_and_neovim_key_notations() {
        assert_eq!(
            parse_key_sequence("C-d", ' ').unwrap(),
            vec![KeyCombo::new(KeyCode::Char('d'), KeyModifiers::CONTROL)]
        );
        assert_eq!(
            parse_key_sequence("<A-u>", ' ').unwrap(),
            vec![KeyCombo::new(KeyCode::Char('u'), KeyModifiers::ALT)]
        );
        assert_eq!(
            parse_key_sequence("C-S-w", ' ').unwrap(),
            vec![KeyCombo::new(
                KeyCode::Char('w'),
                KeyModifiers::CONTROL | KeyModifiers::SHIFT
            )]
        );
        assert_eq!(
            parse_key_sequence("<leader>sf", ' ').unwrap(),
            vec![
                KeyCombo::new(KeyCode::Char(' '), KeyModifiers::NONE),
                KeyCombo::new(KeyCode::Char('s'), KeyModifiers::NONE),
                KeyCombo::new(KeyCode::Char('f'), KeyModifiers::NONE),
            ]
        );
    }

    #[test]
    fn trie_supports_nested_tables_flat_sequences_and_macros() {
        let raw = r#"
            [normal]
            "<leader>w" = ":w"
            "C-q" = [":w", ":q"]
            [normal.g]
            m = "match_brackets"
            [insert]
            "jk" = "normal_mode"
        "#;
        let cfg: KeysConfig = toml::from_str(raw).unwrap();
        let km = cfg.compile(' ');

        let space = KeyCombo::new(KeyCode::Char(' '), KeyModifiers::NONE);
        let w = KeyCombo::new(KeyCode::Char('w'), KeyModifiers::NONE);
        assert_eq!(km.normal.lookup(&[space]), LookupResult::Pending);
        assert_eq!(
            km.normal.lookup(&[space, w]),
            LookupResult::Matched(KeyAction::ExCommand("w".into()))
        );

        let g = KeyCombo::new(KeyCode::Char('g'), KeyModifiers::NONE);
        let m = KeyCombo::new(KeyCode::Char('m'), KeyModifiers::NONE);
        assert_eq!(
            km.normal.lookup(&[g, m]),
            LookupResult::Matched(KeyAction::MatchBracket)
        );

        let cq = KeyCombo::new(KeyCode::Char('q'), KeyModifiers::CONTROL);
        assert_eq!(
            km.normal.lookup(&[cq]),
            LookupResult::Matched(KeyAction::Sequence(vec![
                KeyAction::ExCommand("w".into()),
                KeyAction::ExCommand("q".into()),
            ]))
        );

        let j = KeyCombo::new(KeyCode::Char('j'), KeyModifiers::NONE);
        let k = KeyCombo::new(KeyCode::Char('k'), KeyModifiers::NONE);
        assert_eq!(km.insert.lookup(&[j]), LookupResult::Pending);
        assert_eq!(
            km.insert.lookup(&[j, k]),
            LookupResult::Matched(KeyAction::NormalMode)
        );
    }

    #[test]
    fn fugitive_keymaps_support_prompt_prefill_tables_and_prefixes() {
        let raw = r#"
            [fugitive]
            X = "prompt:Git reset <commit>^"
            rI = ":Git restack<CR>"
            gp = { prompt = "Git push --force-with-lease <branch>" }
            gc = { command = "Git show {commit}", execute = false }
            [fugitive.g]
            d = ":Git show <cword>"
        "#;
        let cfg: KeysConfig = toml::from_str(raw).unwrap();
        let km = cfg.compile(' ');

        let x = KeyCombo::new(KeyCode::Char('X'), KeyModifiers::NONE);
        assert_eq!(
            km.fugitive.lookup(&[x]),
            LookupResult::Matched(KeyAction::CmdlinePrefill("Git reset <commit>^".into()))
        );

        let r = KeyCombo::new(KeyCode::Char('r'), KeyModifiers::NONE);
        let big_i = KeyCombo::new(KeyCode::Char('I'), KeyModifiers::NONE);
        assert_eq!(
            km.fugitive.lookup(&[r, big_i]),
            LookupResult::Matched(KeyAction::ExCommand("Git restack".into()))
        );

        let g = KeyCombo::new(KeyCode::Char('g'), KeyModifiers::NONE);
        let p = KeyCombo::new(KeyCode::Char('p'), KeyModifiers::NONE);
        let c = KeyCombo::new(KeyCode::Char('c'), KeyModifiers::NONE);
        let d = KeyCombo::new(KeyCode::Char('d'), KeyModifiers::NONE);
        assert_eq!(
            km.fugitive.lookup(&[g, p]),
            LookupResult::Matched(KeyAction::CmdlinePrefill(
                "Git push --force-with-lease <branch>".into()
            ))
        );
        assert_eq!(
            km.fugitive.lookup(&[g, c]),
            LookupResult::Matched(KeyAction::CmdlinePrefill("Git show {commit}".into()))
        );
        assert_eq!(
            km.fugitive.lookup(&[g, d]),
            LookupResult::Matched(KeyAction::ExCommand("Git show <cword>".into()))
        );
    }
}
