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

/// Declares how the central key dispatcher handles a numeric `<count>` prefix for an action.
///
/// Every `KeyAction` and `FugitiveAction` must exhaustively specify its policy so that:
/// - repeatable motions and compound commands (`3<C-w>+`, `<C-w>3+`, `3<A-o>`, `3]d`, ...)
///   automatically honor `<count>` with zero per-action boilerplate;
/// - specialized actions (`3gg`, `3dd`, `3p`, `3<A-d>`, ...) consume `<count>` atomically;
/// - argument-taking transitions (`3f`, `3"`, `3d`, `3/`) preserve `<count>` for `Pending`;
/// - non-countable actions discard any leftover `<count>` so stale counts never leak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CountPolicy {
    /// Action consumes `self.count` directly with specialized or atomic semantics.
    Native,
    /// Dispatcher takes the effective count and invokes the action `count` times.
    Repeat,
    /// Action transitions into an argument-taking `Pending` or search state and preserves `self.count`.
    PreserveForPending,
    /// Action is non-countable; dispatcher clears any active count before running.
    Discard,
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
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "fugitive_stage" => Self::Stage,
            "fugitive_unstage" => Self::Unstage,
            "fugitive_toggle_stage" => Self::ToggleStage,
            "fugitive_unstage_all" => Self::UnstageAll,
            "fugitive_discard" => Self::Discard,
            "fugitive_inline_diff_toggle" => Self::InlineDiffToggle,
            "fugitive_inline_diff_expand" => Self::InlineDiffExpand,
            "fugitive_inline_diff_collapse" => Self::InlineDiffCollapse,
            "fugitive_intent_to_add_or_expand" => Self::IntentToAddOrExpand,
            "fugitive_open_item" => Self::OpenItem,
            "fugitive_refresh" => Self::Refresh,
            "fugitive_cmdline_prepopulate" => Self::CmdlinePrepopulate,
            "fugitive_close" => Self::Close,
            "fugitive_prev_item" => Self::PrevItem,
            "fugitive_next_item" => Self::NextItem,
            "fugitive_next_hunk" => Self::NextHunkAutoExpand,
            "fugitive_prev_hunk" => Self::PrevHunkAutoExpand,
            "fugitive_prev_file" => Self::PrevFile,
            "fugitive_next_file" => Self::NextFile,
            "fugitive_prev_section" => Self::PrevSection,
            "fugitive_next_section" => Self::NextSection,
            "fugitive_goto_untracked" => Self::GotoUntracked,
            "fugitive_goto_unstaged" => Self::GotoUnstaged,
            "fugitive_goto_staged" => Self::GotoStaged,
            "fugitive_goto_unpushed" => Self::GotoUnpushed,
            "fugitive_goto_unpulled" => Self::GotoUnpulled,
            "fugitive_goto_recent" => Self::GotoRecent,
            "fugitive_open_gitignore" => Self::OpenGitignore,
            "fugitive_add_to_exclude" => Self::AddToExclude,
            "fugitive_help" => Self::Help,
            "fugitive_help_commit" => Self::HelpCommit,
            "fugitive_help_revert" => Self::HelpRevert,
            "fugitive_help_merge" => Self::HelpMerge,
            "fugitive_help_branch" => Self::HelpBranch,
            "fugitive_help_push" => Self::HelpPush,
            "fugitive_help_rebase" => Self::HelpRebase,
            "fugitive_help_diff" => Self::HelpDiff,
            "fugitive_help_stash" => Self::HelpStash,
            "fugitive_commit" => Self::Commit,
            "fugitive_commit_amend" => Self::CommitAmend,
            "fugitive_commit_amend_no_edit" => Self::CommitAmendNoEdit,
            "fugitive_commit_reword" => Self::CommitReword,
            "fugitive_commit_reword_target" => Self::CommitRewordTarget,
            "fugitive_commit_fixup" => Self::CommitFixup,
            "fugitive_commit_fixup_rebase" => Self::CommitFixupRebase,
            "fugitive_commit_squash" => Self::CommitSquash,
            "fugitive_commit_squash_rebase" => Self::CommitSquashRebase,
            "fugitive_commit_instant_fixup" => Self::CommitInstantFixup,
            "fugitive_commit_verbose" => Self::CommitVerbose,
            "fugitive_commit_verbose_amend" => Self::CommitVerboseAmend,
            "fugitive_commit_reset_author_amend" => Self::CommitResetAuthorAmend,
            "fugitive_commit_reset_author_no_edit" => Self::CommitResetAuthorNoEdit,
            "fugitive_commit_reset_author_reword" => Self::CommitResetAuthorReword,
            "fugitive_revert_commit" => Self::RevertCommit,
            "fugitive_revert_commit_no_commit" => Self::RevertCommitNoCommit,
            "fugitive_checkout_commit" => Self::CheckoutCommit,
            "fugitive_stash_push" => Self::StashPush,
            "fugitive_stash_push_worktree" => Self::StashPushWorktree,
            "fugitive_stash_push_all" => Self::StashPushAll,
            "fugitive_stash_pop" => Self::StashPop,
            "fugitive_stash_apply" => Self::StashApply,
            "fugitive_stash_show" => Self::StashShow,
            "fugitive_stash_drop" => Self::StashDrop,
            "fugitive_push" => Self::Push,
            "fugitive_push_set_upstream" => Self::PushSetUpstream,
            "fugitive_push_force_with_lease" => Self::PushForceWithLease,
            "fugitive_push_force" => Self::PushForce,
            "fugitive_push_tags" => Self::PushTags,
            "fugitive_rebase_continue" => Self::RebaseContinue,
            "fugitive_rebase_skip" => Self::RebaseSkip,
            "fugitive_rebase_abort" => Self::RebaseAbort,
            "fugitive_rebase_edit_todo" => Self::RebaseEditTodo,
            "fugitive_rebase_autosquash" => Self::RebaseAutosquash,
            "fugitive_rebase_drop" => Self::RebaseDrop,
            "fugitive_rebase_interactive" => Self::RebaseInteractive,
            "fugitive_rebase_interactive_reword" => Self::RebaseInteractiveReword,
            "fugitive_rebase_interactive_modify" => Self::RebaseInteractiveModify,
            "fugitive_diff_open" => Self::DiffOpen,
            "fugitive_diff_close" => Self::DiffClose,
            "fugitive_visual_stage" => Self::VisualStage,
            "fugitive_visual_unstage" => Self::VisualUnstage,
            "fugitive_visual_toggle_stage" => Self::VisualToggleStage,
            "fugitive_visual_discard" => Self::VisualDiscard,
            "fugitive_visual_inline_diff_toggle" => Self::VisualInlineDiffToggle,
            "fugitive_visual_inline_diff_expand" => Self::VisualInlineDiffExpand,
            "fugitive_visual_inline_diff_collapse" => Self::VisualInlineDiffCollapse,
            "fugitive_blame_open_commit" => Self::BlameOpenCommit,
            "fugitive_blame_reblame" => Self::BlameReblame,
            "fugitive_blame_parent_tilde" => Self::BlameParentTilde,
            "fugitive_blame_parent_caret" => Self::BlameParentCaret,
            "fugitive_blame_cmdline_prepopulate" => Self::BlameCmdlinePrepopulate,
            "fugitive_blame_reset_parent" => Self::BlameResetParent,
            "fugitive_log_open_commit" => Self::LogOpenCommit,
            "fugitive_log_reset_parent" => Self::LogResetParent,
            "fugitive_grep_open_location" => Self::GrepOpenLocation,
            _ => return None,
        })
    }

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

    /// Exhaustive count-handling policy for Fugitive actions.
    pub fn count_policy(self) -> CountPolicy {
        match self {
            // Repeatable navigation inside Fugitive buffers
            Self::PrevItem
            | Self::NextItem
            | Self::NextHunkAutoExpand
            | Self::PrevHunkAutoExpand
            | Self::PrevFile
            | Self::NextFile
            | Self::PrevSection
            | Self::NextSection => CountPolicy::Repeat,

            // Actions that natively interpret numeric count prefixes
            // (e.g. `2X` = `--ours`, `3X` = `--theirs`, `2gs`, `1gi`, `1czz`, `2~`)
            Self::Discard
            | Self::VisualDiscard
            | Self::GotoUntracked
            | Self::GotoUnstaged
            | Self::GotoStaged
            | Self::GotoUnpushed
            | Self::GotoUnpulled
            | Self::GotoRecent
            | Self::OpenGitignore
            | Self::AddToExclude
            | Self::StashPush
            | Self::StashPushWorktree
            | Self::StashPop
            | Self::StashApply
            | Self::StashShow
            | Self::StashDrop
            | Self::BlameParentTilde
            | Self::BlameParentCaret => CountPolicy::Native,

            // Non-countable mutations, views, and help actions
            Self::Stage
            | Self::Unstage
            | Self::ToggleStage
            | Self::UnstageAll
            | Self::InlineDiffToggle
            | Self::InlineDiffExpand
            | Self::InlineDiffCollapse
            | Self::IntentToAddOrExpand
            | Self::OpenItem
            | Self::Refresh
            | Self::CmdlinePrepopulate
            | Self::Close
            | Self::Help
            | Self::HelpCommit
            | Self::HelpRevert
            | Self::HelpMerge
            | Self::HelpBranch
            | Self::HelpPush
            | Self::HelpRebase
            | Self::HelpDiff
            | Self::HelpStash
            | Self::Commit
            | Self::CommitAmend
            | Self::CommitAmendNoEdit
            | Self::CommitReword
            | Self::CommitRewordTarget
            | Self::CommitFixup
            | Self::CommitFixupRebase
            | Self::CommitSquash
            | Self::CommitSquashRebase
            | Self::CommitInstantFixup
            | Self::CommitVerbose
            | Self::CommitVerboseAmend
            | Self::CommitResetAuthorAmend
            | Self::CommitResetAuthorNoEdit
            | Self::CommitResetAuthorReword
            | Self::RevertCommit
            | Self::RevertCommitNoCommit
            | Self::CheckoutCommit
            | Self::StashPushAll
            | Self::Push
            | Self::PushSetUpstream
            | Self::PushForceWithLease
            | Self::PushForce
            | Self::PushTags
            | Self::RebaseContinue
            | Self::RebaseSkip
            | Self::RebaseAbort
            | Self::RebaseEditTodo
            | Self::RebaseAutosquash
            | Self::RebaseDrop
            | Self::RebaseInteractive
            | Self::RebaseInteractiveReword
            | Self::RebaseInteractiveModify
            | Self::DiffOpen
            | Self::DiffClose
            | Self::VisualStage
            | Self::VisualUnstage
            | Self::VisualToggleStage
            | Self::VisualInlineDiffToggle
            | Self::VisualInlineDiffExpand
            | Self::VisualInlineDiffCollapse
            | Self::BlameOpenCommit
            | Self::BlameReblame
            | Self::BlameCmdlinePrepopulate
            | Self::BlameResetParent
            | Self::LogOpenCommit
            | Self::LogResetParent
            | Self::GrepOpenLocation => CountPolicy::Discard,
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
    EnterInsert,
    EnterInsertLineStart,
    EnterInsertAfter,
    EnterInsertLineEnd,
    OpenLineBelow,
    OpenLineAbove,
    EnterReplace,
    EnterVisual,
    EnterVisualLine,
    EnterVisualBlock,
    EnterCommand,
    OpenCommandWindow,
    SaveIfModified,
    Quit,
    Undo,
    UndoEarlier,
    UndoLater,
    Redo,
    RepeatLastEdit,

    // Motions & Jumps
    MoveLeft,
    MoveRight,
    MoveUp,
    MoveDown,
    MoveLeftOrMulticursorPrev,
    MoveRightOrMulticursorNext,
    MoveUpOrMulticursorAbove,
    MoveDownOrMulticursorBelow,
    MoveWordForward,
    MoveWordEnd,
    MoveWordBackward,
    MoveWordEndBackward,
    MoveBigWordForward,
    MoveBigWordEnd,
    MoveBigWordBackward,
    MoveBigWordEndBackward,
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
    GotoLastNonBlank,
    GotoFirstLine,
    GotoLastLine,
    MatchBracket,
    MoveParagraphNext,
    MoveParagraphPrev,
    HalfPageUp,
    HalfPageDown,
    CenterCursor,
    ScrollCursorTop,
    ScrollCursorBottom,
    FindCharForward,
    FindCharBackward,
    TillCharForward,
    TillCharBackward,
    RepeatFindChar,
    RepeatFindCharReverse,
    JumpBack,
    JumpForward,
    BufferPrev,
    BufferNext,
    OpenFileUnderCursor,

    // Search
    SearchForward,
    SearchBackward,
    SearchNext,
    SearchPrev,
    SearchWordForward,
    SearchWordBackward,

    // Folds
    FoldToggle,
    FoldToggleAll,
    FoldClose,
    FoldOpen,
    FoldCloseAll,
    FoldOpenAll,

    // Normal/Visual editing & operators
    DeleteChar,
    DeleteCharBackward,
    DeleteToEol,
    ChangeToEol,
    YankToEol,
    SubstituteLine,
    ReplaceChar,
    PasteAfter,
    PasteBefore,
    JoinLines,
    JoinLinesNoSpace,
    ToggleCharCase,
    IncrementNumber,
    DecrementNumber,
    IncrementNumbersSequential,
    DecrementNumbersSequential,
    SelectRegister,
    OperatorDelete,
    OperatorChange,
    OperatorYank,
    OperatorIndent,
    OperatorOutdent,
    OperatorAutoIndent,
    OperatorComment,
    OperatorLowercase,
    OperatorUppercase,
    OperatorToggleCase,

    // Visual-specific actions
    VisualSwapAnchor,
    VisualDelete,
    VisualChange,
    VisualYank,
    VisualPaste,
    VisualIndent,
    VisualOutdent,
    VisualAutoIndent,
    VisualComment,
    VisualLowercase,
    VisualUppercase,
    VisualToggleCase,
    VisualTextObjInner,
    VisualTextObjAround,
    VisualInsertStart,
    VisualInsertEnd,

    // Insert / Edit helpers
    InsertNewline,
    InsertBackspace,
    InsertDelete,
    InsertTab,
    InsertTriggerCompletion,
    InsertBreakUndoGroup,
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
    FindZoxide,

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
    LspSourceAction,
    LspOrganizeImports,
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
    QuickfixAdd,
    QuickfixRemove,
    QuickfixOpenLinked,
    LinkedOpenFile,
    LinkedNextSection,
    LinkedPrevSection,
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
    WindowHeightIncrease,
    WindowHeightDecrease,
    WindowWidthIncrease,
    WindowWidthDecrease,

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

    // Treesitter text objects jump & swap
    JumpTextObjectNextStart(String),
    JumpTextObjectNextEnd(String),
    JumpTextObjectPrevStart(String),
    JumpTextObjectPrevEnd(String),
    NextTag,
    PrevTag,
    NextGitHunkOrClass,
    PrevGitHunkOrClass,
    SwapTextObjectNext(String),
    SwapTextObjectPrev(String),
}

impl KeyAction {
    /// Exhaustive platform-level count policy for every editor action.
    /// No wildcard arm is used so adding a new `KeyAction` forces an explicit count decision.
    pub fn count_policy(&self) -> CountPolicy {
        match self {
            // Delegate Fugitive actions to their own exhaustive policy
            Self::Fugitive(act) => act.count_policy(),

            // Actions that consume `self.count` natively (atomic undo step, line addressing, etc.)
            Self::UndoEarlier
            | Self::UndoLater
            | Self::MoveLeft
            | Self::MoveRight
            | Self::MoveUp
            | Self::MoveDown
            | Self::MoveLeftOrMulticursorPrev
            | Self::MoveRightOrMulticursorNext
            | Self::MoveUpOrMulticursorAbove
            | Self::MoveDownOrMulticursorBelow
            | Self::MoveWordForward
            | Self::MoveWordEnd
            | Self::MoveWordBackward
            | Self::MoveWordEndBackward
            | Self::MoveBigWordForward
            | Self::MoveBigWordEnd
            | Self::MoveBigWordBackward
            | Self::MoveBigWordEndBackward
            | Self::GotoLineEnd
            | Self::GotoFirstLine
            | Self::GotoLastLine
            | Self::MoveParagraphNext
            | Self::MoveParagraphPrev
            | Self::HalfPageUp
            | Self::HalfPageDown
            | Self::RepeatFindChar
            | Self::RepeatFindCharReverse
            | Self::SearchWordForward
            | Self::SearchWordBackward
            | Self::DeleteChar
            | Self::DeleteCharBackward
            | Self::DeleteToEol
            | Self::ChangeToEol
            | Self::YankToEol
            | Self::SubstituteLine
            | Self::PasteAfter
            | Self::PasteBefore
            | Self::JoinLines
            | Self::JoinLinesNoSpace
            | Self::ToggleCharCase
            | Self::IncrementNumber
            | Self::DecrementNumber
            | Self::IncrementNumbersSequential
            | Self::DecrementNumbersSequential
            | Self::VisualIndent
            | Self::VisualOutdent
            | Self::InsertBlankLineBelow
            | Self::InsertBlankLineAbove => CountPolicy::Native,

            // Inherently repeatable actions & compound motions: dispatcher repeats `count` times
            Self::Sequence(_)
            | Self::Undo
            | Self::Redo
            | Self::RepeatLastEdit
            | Self::SpiderW
            | Self::SpiderE
            | Self::SpiderB
            | Self::SpiderGe
            | Self::JumpBack
            | Self::JumpForward
            | Self::BufferPrev
            | Self::BufferNext
            | Self::SearchNext
            | Self::SearchPrev
            | Self::OilParent
            | Self::ImageZoomIn
            | Self::ImageZoomOut
            | Self::NextGitHunk
            | Self::PrevGitHunk
            | Self::GrappleCycleNext
            | Self::GrappleCyclePrev
            | Self::NextDiagnostic
            | Self::PrevDiagnostic
            | Self::NextError
            | Self::PrevError
            | Self::NextWarning
            | Self::PrevWarning
            | Self::MulticursorAddNext
            | Self::MulticursorAddPrev
            | Self::MulticursorSkipNext
            | Self::MulticursorSkipPrev
            | Self::MulticursorAddAbove
            | Self::MulticursorAddBelow
            | Self::MulticursorPrevPrimary
            | Self::MulticursorNextPrimary
            | Self::QuickfixNext
            | Self::QuickfixPrev
            | Self::LinkedNextSection
            | Self::LinkedPrevSection
            | Self::WindowFocusLeft
            | Self::WindowFocusDown
            | Self::WindowFocusUp
            | Self::WindowFocusRight
            | Self::WindowNext
            | Self::WindowPrev
            | Self::WindowSwap
            | Self::WindowHeightIncrease
            | Self::WindowHeightDecrease
            | Self::WindowWidthIncrease
            | Self::WindowWidthDecrease
            | Self::JumpTextObjectNextStart(_)
            | Self::JumpTextObjectNextEnd(_)
            | Self::JumpTextObjectPrevStart(_)
            | Self::JumpTextObjectPrevEnd(_)
            | Self::NextTag
            | Self::PrevTag
            | Self::NextGitHunkOrClass
            | Self::PrevGitHunkOrClass
            | Self::SwapTextObjectNext(_)
            | Self::SwapTextObjectPrev(_) => CountPolicy::Repeat,

            // Transitions into argument-taking `Pending` or search states that consume `self.count`
            Self::FindCharForward
            | Self::FindCharBackward
            | Self::TillCharForward
            | Self::TillCharBackward
            | Self::SearchForward
            | Self::SearchBackward
            | Self::ReplaceChar
            | Self::SelectRegister
            | Self::OperatorDelete
            | Self::OperatorChange
            | Self::OperatorYank
            | Self::OperatorIndent
            | Self::OperatorOutdent
            | Self::OperatorAutoIndent
            | Self::OperatorComment
            | Self::OperatorLowercase
            | Self::OperatorUppercase
            | Self::OperatorToggleCase
            | Self::VisualTextObjInner
            | Self::VisualTextObjAround
            | Self::SurroundNormal
            | Self::SurroundNormalCur
            | Self::SurroundNormalLine
            | Self::SurroundNormalCurLine
            | Self::SurroundDelete
            | Self::SurroundChange
            | Self::SurroundChangeLine
            | Self::SurroundVisual
            | Self::SurroundVisualLine
            | Self::SurroundInsert
            | Self::SurroundInsertLine => CountPolicy::PreserveForPending,

            // Non-countable modal, toggle, UI, and single-shot actions (clear stale count)
            Self::NoOp
            | Self::ExCommand(_)
            | Self::CmdlinePrefill(_)
            | Self::NormalMode
            | Self::EnterInsert
            | Self::EnterInsertLineStart
            | Self::EnterInsertAfter
            | Self::EnterInsertLineEnd
            | Self::OpenLineBelow
            | Self::OpenLineAbove
            | Self::EnterReplace
            | Self::EnterVisual
            | Self::EnterVisualLine
            | Self::EnterVisualBlock
            | Self::EnterCommand
            | Self::OpenCommandWindow
            | Self::SaveIfModified
            | Self::Quit
            | Self::HopWord
            | Self::HopChar1
            | Self::HopLine
            | Self::HopPattern
            | Self::GotoLineStart
            | Self::GotoFirstNonBlank
            | Self::GotoLastNonBlank
            | Self::MatchBracket
            | Self::CenterCursor
            | Self::ScrollCursorTop
            | Self::ScrollCursorBottom
            | Self::OpenFileUnderCursor
            | Self::FoldToggle
            | Self::FoldToggleAll
            | Self::FoldClose
            | Self::FoldOpen
            | Self::FoldCloseAll
            | Self::FoldOpenAll
            | Self::VisualSwapAnchor
            | Self::VisualDelete
            | Self::VisualChange
            | Self::VisualYank
            | Self::VisualPaste
            | Self::VisualAutoIndent
            | Self::VisualComment
            | Self::VisualLowercase
            | Self::VisualUppercase
            | Self::VisualToggleCase
            | Self::VisualInsertStart
            | Self::VisualInsertEnd
            | Self::InsertNewline
            | Self::InsertBackspace
            | Self::InsertDelete
            | Self::InsertTab
            | Self::InsertTriggerCompletion
            | Self::InsertBreakUndoGroup
            | Self::DeleteWordBackward
            | Self::DeleteWordForward
            | Self::VisualPasteNoYank
            | Self::OpenOil
            | Self::OilSelect
            | Self::OilSelectVsplit
            | Self::OilSelectSplit
            | Self::OilOpenCwd
            | Self::OilCd
            | Self::OilUnpack
            | Self::OilArchive
            | Self::OilRefresh
            | Self::OilClose
            | Self::OilToggleHidden
            | Self::OilHelp
            | Self::OpenExternal
            | Self::ImageZoomReset
            | Self::ImageReload
            | Self::ImageClose
            | Self::FindFiles
            | Self::LiveGrep
            | Self::LiveGrepSelection
            | Self::FindBuffers
            | Self::FindDiagnostics
            | Self::FindErrors
            | Self::FindDocumentSymbols
            | Self::FindGitCommits
            | Self::FindCurrentBuffer
            | Self::FindZoxide
            | Self::ToggleGitStatus
            | Self::ToggleGitDiff
            | Self::GitPreviewHunk
            | Self::GitStageHunk
            | Self::GitResetHunk
            | Self::GitBlameLine
            | Self::GitBlameFile
            | Self::LspGotoDefinition
            | Self::LspReferences
            | Self::LspHover
            | Self::LspRename
            | Self::LspCodeAction
            | Self::LspSourceAction
            | Self::LspOrganizeImports
            | Self::SpellSuggest
            | Self::LspRefactorExtract
            | Self::LspRefactorInline
            | Self::DiagnosticFloat
            | Self::FormatBuffer
            | Self::GrappleToggle
            | Self::GrappleToggleTags
            | Self::GrappleReset
            | Self::ReplaceWord
            | Self::ReplaceSelection
            | Self::MulticursorAddAll
            | Self::MulticursorAddVisual
            | Self::MulticursorMatch
            | Self::MulticursorRestore
            | Self::MulticursorAlign
            | Self::MulticursorToggle
            | Self::MulticursorDeletePrimary
            | Self::OpenUndotree
            | Self::UndoTreeJump
            | Self::UndoTreeClose
            | Self::QuickfixToggle
            | Self::QuickfixOpen
            | Self::QuickfixClose
            | Self::QuickfixSelect
            | Self::QuickfixExport
            | Self::QuickfixImport
            | Self::QuickfixAdd
            | Self::QuickfixRemove
            | Self::QuickfixOpenLinked
            | Self::LinkedOpenFile
            | Self::FinderSendToQuickfix
            | Self::ToggleZenMode
            | Self::CloseAllBuffers
            | Self::YankRelativePath
            | Self::WindowSplitHorizontal
            | Self::WindowSplitVertical
            | Self::WindowClose
            | Self::WindowOnly
            | Self::WindowEqualize => CountPolicy::Discard,
        }
    }

    pub fn parse(raw: &str) -> Result<Self> {
        let trimmed_start = raw.trim_start();
        if let Some(rest) = trimmed_start
            .strip_prefix("prompt:")
            .or_else(|| trimmed_start.strip_prefix("cmdline:"))
        {
            let cmd = rest.trim_start().trim_start_matches(':');
            return Ok(Self::CmdlinePrefill(cmd.to_string()));
        }
        let s = trimmed_start.trim_end();
        if let Some(cmd) = s.strip_prefix(':') {
            let trimmed = cmd.trim();
            let stripped = trimmed
                .strip_suffix("<CR>")
                .or_else(|| trimmed.strip_suffix("<cr>"))
                .unwrap_or(trimmed);
            return Ok(Self::ExCommand(stripped.trim().to_string()));
        }
        let lower = s.to_ascii_lowercase();
        if let Some(fugitive) = FugitiveAction::parse(&lower) {
            return Ok(Self::Fugitive(fugitive));
        }
        let action = match lower.as_str() {
            "no_op" | "nop" | "<nop>" | "none" => Self::NoOp,
            "normal_mode" => Self::NormalMode,
            "enter_insert" => Self::EnterInsert,
            "enter_insert_line_start" => Self::EnterInsertLineStart,
            "enter_insert_after" => Self::EnterInsertAfter,
            "enter_insert_line_end" => Self::EnterInsertLineEnd,
            "open_line_below" => Self::OpenLineBelow,
            "open_line_above" => Self::OpenLineAbove,
            "enter_replace" => Self::EnterReplace,
            "enter_visual" => Self::EnterVisual,
            "enter_visual_line" => Self::EnterVisualLine,
            "enter_visual_block" => Self::EnterVisualBlock,
            "enter_command" => Self::EnterCommand,
            "open_command_window" => Self::OpenCommandWindow,
            "save" | "update" | "save_if_modified" => Self::SaveIfModified,
            "quit" => Self::Quit,
            "undo" => Self::Undo,
            "undo_earlier" => Self::UndoEarlier,
            "undo_later" => Self::UndoLater,
            "redo" => Self::Redo,
            "repeat_last_edit" => Self::RepeatLastEdit,

            "move_left" | "move_char_left" => Self::MoveLeft,
            "move_right" | "move_char_right" => Self::MoveRight,
            "move_up" | "move_line_up" => Self::MoveUp,
            "move_down" | "move_line_down" => Self::MoveDown,
            "move_left_or_multicursor_prev" => Self::MoveLeftOrMulticursorPrev,
            "move_right_or_multicursor_next" => Self::MoveRightOrMulticursorNext,
            "move_up_or_multicursor_above" => Self::MoveUpOrMulticursorAbove,
            "move_down_or_multicursor_below" => Self::MoveDownOrMulticursorBelow,
            "move_word_forward" | "move_next_word_start" => Self::MoveWordForward,
            "move_word_end" => Self::MoveWordEnd,
            "move_word_backward" | "move_prev_word_start" => Self::MoveWordBackward,
            "move_word_end_backward" => Self::MoveWordEndBackward,
            "move_big_word_forward" => Self::MoveBigWordForward,
            "move_big_word_end" => Self::MoveBigWordEnd,
            "move_big_word_backward" => Self::MoveBigWordBackward,
            "move_big_word_end_backward" => Self::MoveBigWordEndBackward,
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
            "goto_last_nonwhitespace" | "goto_last_non_blank" => Self::GotoLastNonBlank,
            "goto_first_line" => Self::GotoFirstLine,
            "goto_last_line" => Self::GotoLastLine,
            "match_brackets" | "match_bracket" => Self::MatchBracket,
            "move_paragraph_next" => Self::MoveParagraphNext,
            "move_paragraph_prev" => Self::MoveParagraphPrev,
            "half_page_up" | "page_cursor_half_up" => Self::HalfPageUp,
            "half_page_down" | "page_cursor_half_down" => Self::HalfPageDown,
            "center_cursor" => Self::CenterCursor,
            "scroll_cursor_top" => Self::ScrollCursorTop,
            "scroll_cursor_bottom" => Self::ScrollCursorBottom,
            "find_char_forward" => Self::FindCharForward,
            "find_char_backward" => Self::FindCharBackward,
            "till_char_forward" => Self::TillCharForward,
            "till_char_backward" => Self::TillCharBackward,
            "repeat_find_char" => Self::RepeatFindChar,
            "repeat_find_char_reverse" => Self::RepeatFindCharReverse,
            "jump_backward" | "jump_back" => Self::JumpBack,
            "jump_forward" => Self::JumpForward,
            "buffer_prev" | "prev_buffer" => Self::BufferPrev,
            "buffer_next" | "next_buffer" => Self::BufferNext,
            "open_file_under_cursor" | "goto_file" => Self::OpenFileUnderCursor,

            "search_forward" => Self::SearchForward,
            "search_backward" => Self::SearchBackward,
            "search_next" => Self::SearchNext,
            "search_prev" => Self::SearchPrev,
            "search_word_forward" => Self::SearchWordForward,
            "search_word_backward" => Self::SearchWordBackward,

            "fold_toggle" => Self::FoldToggle,
            "fold_toggle_all" => Self::FoldToggleAll,
            "fold_close" => Self::FoldClose,
            "fold_open" => Self::FoldOpen,
            "fold_close_all" => Self::FoldCloseAll,
            "fold_open_all" => Self::FoldOpenAll,

            "delete_char" => Self::DeleteChar,
            "delete_char_backward" => Self::DeleteCharBackward,
            "delete_to_eol" => Self::DeleteToEol,
            "change_to_eol" => Self::ChangeToEol,
            "yank_to_eol" => Self::YankToEol,
            "substitute_line" => Self::SubstituteLine,
            "replace_char" => Self::ReplaceChar,
            "paste_after" => Self::PasteAfter,
            "paste_before" => Self::PasteBefore,
            "join_lines" => Self::JoinLines,
            "join_lines_no_space" => Self::JoinLinesNoSpace,
            "toggle_char_case" => Self::ToggleCharCase,
            "increment_number" => Self::IncrementNumber,
            "decrement_number" => Self::DecrementNumber,
            "increment_numbers_sequential" => Self::IncrementNumbersSequential,
            "decrement_numbers_sequential" => Self::DecrementNumbersSequential,
            "select_register" => Self::SelectRegister,
            "operator_delete" => Self::OperatorDelete,
            "operator_change" => Self::OperatorChange,
            "operator_yank" => Self::OperatorYank,
            "operator_indent" => Self::OperatorIndent,
            "operator_outdent" => Self::OperatorOutdent,
            "operator_auto_indent" => Self::OperatorAutoIndent,
            "operator_comment" => Self::OperatorComment,
            "operator_lowercase" => Self::OperatorLowercase,
            "operator_uppercase" => Self::OperatorUppercase,
            "operator_toggle_case" => Self::OperatorToggleCase,

            "visual_swap_anchor" => Self::VisualSwapAnchor,
            "visual_delete" => Self::VisualDelete,
            "visual_change" => Self::VisualChange,
            "visual_yank" => Self::VisualYank,
            "visual_paste" => Self::VisualPaste,
            "visual_indent" => Self::VisualIndent,
            "visual_outdent" => Self::VisualOutdent,
            "visual_auto_indent" => Self::VisualAutoIndent,
            "visual_comment" => Self::VisualComment,
            "visual_lowercase" => Self::VisualLowercase,
            "visual_uppercase" => Self::VisualUppercase,
            "visual_toggle_case" => Self::VisualToggleCase,
            "visual_textobj_inner" => Self::VisualTextObjInner,
            "visual_textobj_around" => Self::VisualTextObjAround,
            "visual_insert_start" => Self::VisualInsertStart,
            "visual_insert_end" => Self::VisualInsertEnd,

            "insert_newline" => Self::InsertNewline,
            "insert_backspace" => Self::InsertBackspace,
            "insert_delete" => Self::InsertDelete,
            "insert_tab" => Self::InsertTab,
            "insert_trigger_completion" | "trigger_completion" => Self::InsertTriggerCompletion,
            "insert_break_undo_group" | "break_undo_group" => Self::InsertBreakUndoGroup,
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
            "find_zoxide" | "zoxide" => Self::FindZoxide,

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
            "lsp_source_action" | "source_action" => Self::LspSourceAction,
            "lsp_organize_imports" | "organize_imports" => Self::LspOrganizeImports,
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
            "quickfix_add" | "qadd" => Self::QuickfixAdd,
            "quickfix_remove" | "qremove" => Self::QuickfixRemove,
            "quickfix_open_linked" | "quickfix_link" => Self::QuickfixOpenLinked,
            "linked_open_file" => Self::LinkedOpenFile,
            "linked_next_section" => Self::LinkedNextSection,
            "linked_prev_section" => Self::LinkedPrevSection,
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
            "window_height_increase" => Self::WindowHeightIncrease,
            "window_height_decrease" => Self::WindowHeightDecrease,
            "window_width_increase" => Self::WindowWidthIncrease,
            "window_width_decrease" => Self::WindowWidthDecrease,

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
            "next_function_start" => Self::JumpTextObjectNextStart("function.outer".into()),
            "next_function_end" => Self::JumpTextObjectNextEnd("function.outer".into()),
            "prev_function_start" => Self::JumpTextObjectPrevStart("function.outer".into()),
            "prev_function_end" => Self::JumpTextObjectPrevEnd("function.outer".into()),
            "next_class_start" => Self::JumpTextObjectNextStart("class.outer".into()),
            "next_class_end" => Self::JumpTextObjectNextEnd("class.outer".into()),
            "prev_class_start" => Self::JumpTextObjectPrevStart("class.outer".into()),
            "prev_class_end" => Self::JumpTextObjectPrevEnd("class.outer".into()),
            "next_parameter_start" => Self::JumpTextObjectNextStart("parameter.outer".into()),
            "next_parameter_end" => Self::JumpTextObjectNextEnd("parameter.outer".into()),
            "prev_parameter_start" => Self::JumpTextObjectPrevStart("parameter.outer".into()),
            "prev_parameter_end" => Self::JumpTextObjectPrevEnd("parameter.outer".into()),
            "next_block_start" => Self::JumpTextObjectNextStart("block.outer".into()),
            "next_block_end" => Self::JumpTextObjectNextEnd("block.outer".into()),
            "prev_block_start" => Self::JumpTextObjectPrevStart("block.outer".into()),
            "prev_block_end" => Self::JumpTextObjectPrevEnd("block.outer".into()),
            "next_tag" => Self::NextTag,
            "prev_tag" => Self::PrevTag,
            "next_git_hunk_or_class" => Self::NextGitHunkOrClass,
            "prev_git_hunk_or_class" => Self::PrevGitHunkOrClass,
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
            Self::EnterInsert => "Insert mode".into(),
            Self::EnterInsertLineStart => "Insert at line start".into(),
            Self::EnterInsertAfter => "Append after cursor".into(),
            Self::EnterInsertLineEnd => "Append at line end".into(),
            Self::OpenLineBelow => "Open line below".into(),
            Self::OpenLineAbove => "Open line above".into(),
            Self::EnterReplace => "Replace mode".into(),
            Self::EnterVisual => "Visual mode".into(),
            Self::EnterVisualLine => "Visual line mode".into(),
            Self::EnterVisualBlock => "Visual block mode".into(),
            Self::EnterCommand => "Command line".into(),
            Self::OpenCommandWindow => "Extended command window".into(),
            Self::SaveIfModified => "Save buffer".into(),
            Self::Quit => "Quit / Close split".into(),
            Self::Undo => "Undo".into(),
            Self::UndoEarlier => "Undo earlier".into(),
            Self::UndoLater => "Undo later".into(),
            Self::Redo => "Redo".into(),
            Self::RepeatLastEdit => "Repeat last edit".into(),
            Self::MoveLeft | Self::MoveLeftOrMulticursorPrev => "Move left".into(),
            Self::MoveRight | Self::MoveRightOrMulticursorNext => "Move right".into(),
            Self::MoveUp | Self::MoveUpOrMulticursorAbove => "Move up".into(),
            Self::MoveDown | Self::MoveDownOrMulticursorBelow => "Move down".into(),
            Self::MoveWordForward => "Next word".into(),
            Self::MoveWordEnd => "End of word".into(),
            Self::MoveWordBackward => "Previous word".into(),
            Self::MoveWordEndBackward => "Word end backward".into(),
            Self::MoveBigWordForward => "Next WORD".into(),
            Self::MoveBigWordEnd => "End of WORD".into(),
            Self::MoveBigWordBackward => "Previous WORD".into(),
            Self::MoveBigWordEndBackward => "WORD end backward".into(),
            Self::GotoLineStart => "Start of line".into(),
            Self::GotoFirstNonBlank => "First non-blank".into(),
            Self::GotoLineEnd => "End of line".into(),
            Self::GotoLastNonBlank => "Last non-blank".into(),
            Self::GotoFirstLine => "First line".into(),
            Self::GotoLastLine => "Last line".into(),
            Self::MoveParagraphNext => "Next paragraph".into(),
            Self::MoveParagraphPrev => "Previous paragraph".into(),
            Self::HalfPageUp => "Half page up".into(),
            Self::HalfPageDown => "Half page down".into(),
            Self::CenterCursor => "Center cursor line".into(),
            Self::ScrollCursorTop => "Cursor line to top".into(),
            Self::ScrollCursorBottom => "Cursor line to bottom".into(),
            Self::FindCharForward => "Find char forward".into(),
            Self::FindCharBackward => "Find char backward".into(),
            Self::TillCharForward => "Till char forward".into(),
            Self::TillCharBackward => "Till char backward".into(),
            Self::RepeatFindChar => "Repeat find char".into(),
            Self::RepeatFindCharReverse => "Repeat find char reverse".into(),
            Self::JumpBack => "Jump backward".into(),
            Self::JumpForward => "Jump forward".into(),
            Self::BufferPrev => "Previous buffer".into(),
            Self::BufferNext => "Next buffer".into(),
            Self::SearchForward => "Search forward".into(),
            Self::SearchBackward => "Search backward".into(),
            Self::SearchNext => "Next search match".into(),
            Self::SearchPrev => "Previous search match".into(),
            Self::SearchWordForward => "Search word forward".into(),
            Self::SearchWordBackward => "Search word backward".into(),
            Self::FoldToggle => "Toggle fold".into(),
            Self::FoldToggleAll => "Toggle all folds".into(),
            Self::FoldClose => "Close fold".into(),
            Self::FoldOpen => "Open fold".into(),
            Self::FoldCloseAll => "Close all folds".into(),
            Self::FoldOpenAll => "Open all folds".into(),
            Self::DeleteChar => "Delete character".into(),
            Self::DeleteCharBackward => "Delete char backward".into(),
            Self::DeleteToEol => "Delete to end of line".into(),
            Self::ChangeToEol => "Change to end of line".into(),
            Self::YankToEol => "Yank to end of line".into(),
            Self::SubstituteLine => "Substitute line".into(),
            Self::ReplaceChar => "Replace character".into(),
            Self::PasteAfter => "Paste after".into(),
            Self::PasteBefore => "Paste before".into(),
            Self::JoinLines => "Join lines".into(),
            Self::JoinLinesNoSpace => "Join lines (no space)".into(),
            Self::ToggleCharCase => "Toggle case".into(),
            Self::IncrementNumber => "Increment number".into(),
            Self::DecrementNumber => "Decrement number".into(),
            Self::IncrementNumbersSequential => "Increment numbers sequentially".into(),
            Self::DecrementNumbersSequential => "Decrement numbers sequentially".into(),
            Self::SelectRegister => "Select register".into(),
            Self::OperatorDelete => "Delete".into(),
            Self::OperatorChange => "Change".into(),
            Self::OperatorYank => "Yank".into(),
            Self::OperatorIndent => "Indent".into(),
            Self::OperatorOutdent => "Outdent".into(),
            Self::OperatorAutoIndent => "Auto-indent".into(),
            Self::OperatorComment => "Comment".into(),
            Self::OperatorLowercase => "Lowercase".into(),
            Self::OperatorUppercase => "Uppercase".into(),
            Self::OperatorToggleCase => "Switch case".into(),
            Self::VisualSwapAnchor => "Swap visual anchor".into(),
            Self::VisualDelete => "Delete selection".into(),
            Self::VisualChange => "Change selection".into(),
            Self::VisualYank => "Yank selection".into(),
            Self::VisualPaste | Self::VisualPasteNoYank => "Paste over selection".into(),
            Self::VisualIndent => "Indent selection".into(),
            Self::VisualOutdent => "Outdent selection".into(),
            Self::VisualAutoIndent => "Auto-indent selection".into(),
            Self::VisualComment => "Comment selection".into(),
            Self::VisualLowercase => "Lowercase selection".into(),
            Self::VisualUppercase => "Uppercase selection".into(),
            Self::VisualToggleCase => "Toggle case selection".into(),
            Self::VisualTextObjInner => "Inside text object".into(),
            Self::VisualTextObjAround => "Around text object".into(),
            Self::VisualInsertStart => "Insert at selection start".into(),
            Self::VisualInsertEnd => "Append at selection end".into(),
            Self::InsertNewline => "Insert newline".into(),
            Self::InsertBackspace => "Backspace".into(),
            Self::InsertDelete => "Delete forward".into(),
            Self::InsertTab => "Insert tab".into(),
            Self::InsertTriggerCompletion => "Trigger completion".into(),
            Self::InsertBreakUndoGroup => "Break undo group".into(),
            Self::DeleteWordBackward => "Delete word backward".into(),
            Self::DeleteWordForward => "Delete word forward".into(),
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
            Self::FindZoxide => "Zoxide".into(),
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
            Self::LspSourceAction => "LSP source action".into(),
            Self::LspOrganizeImports => "LSP organize imports".into(),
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
            Self::QuickfixAdd => "Add to quickfix list".into(),
            Self::QuickfixRemove => "Remove from quickfix list".into(),
            Self::QuickfixOpenLinked => "Open quickfix as linked buffer".into(),
            Self::LinkedOpenFile => "Open linked file at cursor".into(),
            Self::LinkedNextSection => "Next linked file".into(),
            Self::LinkedPrevSection => "Previous linked file".into(),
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
            Self::WindowHeightIncrease => "Increase window height".into(),
            Self::WindowHeightDecrease => "Decrease window height".into(),
            Self::WindowWidthIncrease => "Increase window width".into(),
            Self::WindowWidthDecrease => "Decrease window width".into(),
            Self::MulticursorAddNext => "Multicursor add next".into(),
            Self::MulticursorAddPrev => "Multicursor add prev".into(),
            Self::MulticursorSkipNext => "Multicursor skip next".into(),
            Self::MulticursorSkipPrev => "Multicursor skip prev".into(),
            Self::MulticursorAddAll => "Multicursor all".into(),
            Self::MulticursorAddVisual => "Multicursor visual".into(),
            Self::MulticursorMatch => "Multicursor regex match".into(),
            Self::MulticursorRestore => "Restore multicursors".into(),
            Self::MulticursorAlign => "Align multicursors".into(),
            Self::MulticursorDeletePrimary => "Remove primary cursor".into(),
            Self::MulticursorAddAbove => "Add cursor above".into(),
            Self::MulticursorAddBelow => "Add cursor below".into(),
            Self::JumpTextObjectNextStart(cap) => format!("Next {cap} start"),
            Self::JumpTextObjectNextEnd(cap) => format!("Next {cap} end"),
            Self::JumpTextObjectPrevStart(cap) => format!("Prev {cap} start"),
            Self::JumpTextObjectPrevEnd(cap) => format!("Prev {cap} end"),
            Self::NextTag => "End of tag".into(),
            Self::PrevTag => "Start of tag".into(),
            Self::NextGitHunkOrClass => "Next git hunk / class".into(),
            Self::PrevGitHunkOrClass => "Prev git hunk / class".into(),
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
    if !spec.contains('<')
        && (spec.contains('-') || spec.len() > 1)
        && let Ok(single) = parse_key_token(spec, leader)
    {
        return Ok(vec![single]);
    }

    let mut out = Vec::new();
    let mut chars = spec.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '<'
            && let Some(rel_end) = spec[idx + 1..].find('>')
        {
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
        out.push(KeyCombo::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }

    if out.is_empty() {
        return Err(anyhow!("empty key sequence '{spec}'"));
    }
    Ok(out)
}

#[derive(Debug, Clone, Default)]
struct KeyNode {
    action: Option<KeyAction>,
    children: HashMap<KeyCombo, KeyNode>,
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

    /// Returns the longest prefix of `seq` that has a bound action (ignoring pending children)
    /// across prioritized tries. Used when an ambiguous prefix (e.g. `d` vs `ds`) receives
    /// a non-matching follow-up key (e.g. `dw` -> executes `d` then replays `w`).
    pub fn longest_prefix_action_layered(
        tries: &[&KeyTrie],
        seq: &[KeyCombo],
    ) -> Option<(usize, KeyAction)> {
        for len in (1..seq.len()).rev() {
            let prefix = &seq[..len];
            for trie in tries {
                if let Some(act) = trie.exact_action(prefix) {
                    return Some((len, act));
                }
            }
        }
        None
    }

    /// Returns the action bound directly at `prefix` (even if `prefix` also has children).
    pub fn exact_action(&self, seq: &[KeyCombo]) -> Option<KeyAction> {
        if seq.is_empty() {
            return None;
        }
        let mut map = &self.root;
        for (i, combo) in seq.iter().enumerate() {
            let node = map.get(combo)?;
            if i + 1 == seq.len() {
                return node.action.clone();
            }
            map = &node.children;
        }
        None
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
            let Some(node) = map.get(combo) else {
                return LookupResult::NoMatch;
            };
            if i + 1 == seq.len() {
                if !node.children.is_empty() {
                    return LookupResult::Pending;
                }
                return match &node.action {
                    Some(act) => LookupResult::Matched(act.clone()),
                    None => LookupResult::NoMatch,
                };
            }
            map = &node.children;
        }
        LookupResult::NoMatch
    }

    /// Returns the immediate children under `prefix` in the trie (for which-key guides).
    /// Each entry is `(next_key, Some(action))` for a leaf or `(next_key, None)` for a subgroup.
    pub fn children(&self, prefix: &[KeyCombo]) -> Vec<(KeyCombo, Option<KeyAction>)> {
        let mut map = &self.root;
        for combo in prefix {
            match map.get(combo) {
                Some(node) if !node.children.is_empty() => map = &node.children,
                _ => return Vec::new(),
            }
        }
        map.iter()
            .filter_map(|(&combo, node)| {
                if !node.children.is_empty() {
                    Some((combo, None))
                } else {
                    node.action.as_ref().map(|act| (combo, Some(act.clone())))
                }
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
    let entry = map.entry(first).or_default();
    if seq.len() == 1 {
        entry.action = Some(action);
        return;
    }
    insert_into(&mut entry.children, &seq[1..], action);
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
    pub visual: toml::Table,
    pub oil: toml::Table,
    pub image: toml::Table,
    pub undotree: toml::Table,
    pub quickfix: toml::Table,
    pub linked: toml::Table,
    pub git_output: toml::Table,
    pub fugitive_common: toml::Table,
    pub fugitive: toml::Table,
    pub fugitive_visual: toml::Table,
    pub fugitive_diff: toml::Table,
    pub fugitive_diff_visual: toml::Table,
    pub fugitive_blame: toml::Table,
    pub fugitive_log: toml::Table,
    pub fugitive_object: toml::Table,
    pub fugitive_grep: toml::Table,
    pub finder: toml::Table,
}

/// Compiled keybindings per mode and special buffer type.
#[derive(Debug, Clone, Default)]
pub struct Keymaps {
    pub normal: KeyTrie,
    pub insert: KeyTrie,
    pub visual: KeyTrie,
    pub oil: KeyTrie,
    pub image: KeyTrie,
    pub undotree: KeyTrie,
    pub quickfix: KeyTrie,
    pub linked: KeyTrie,
    pub git_output: KeyTrie,
    pub fugitive_common: KeyTrie,
    pub fugitive: KeyTrie,
    pub fugitive_visual: KeyTrie,
    pub fugitive_diff: KeyTrie,
    pub fugitive_diff_visual: KeyTrie,
    pub fugitive_blame: KeyTrie,
    pub fugitive_log: KeyTrie,
    pub fugitive_object: KeyTrie,
    pub fugitive_grep: KeyTrie,
    pub finder: KeyTrie,
}

impl KeysConfig {
    /// Compiles only the keymaps explicitly present in this `KeysConfig` (no hardcoded defaults).
    pub fn compile(&self, leader: char) -> Keymaps {
        let mut km = Keymaps::default();
        km.normal.load_toml_table(&self.normal, leader);
        km.insert.load_toml_table(&self.insert, leader);
        km.visual.load_toml_table(&self.visual, leader);
        km.oil.load_toml_table(&self.oil, leader);
        km.image.load_toml_table(&self.image, leader);
        km.undotree.load_toml_table(&self.undotree, leader);
        km.quickfix.load_toml_table(&self.quickfix, leader);
        km.linked.load_toml_table(&self.linked, leader);
        km.git_output.load_toml_table(&self.git_output, leader);
        km.fugitive_common
            .load_toml_table(&self.fugitive_common, leader);
        km.fugitive.load_toml_table(&self.fugitive_common, leader);
        km.fugitive.load_toml_table(&self.fugitive, leader);
        km.fugitive_visual
            .load_toml_table(&self.fugitive_visual, leader);
        km.fugitive_diff
            .load_toml_table(&self.fugitive_diff, leader);
        km.fugitive_diff_visual
            .load_toml_table(&self.fugitive_diff_visual, leader);
        km.fugitive_blame
            .load_toml_table(&self.fugitive_common, leader);
        km.fugitive_blame
            .load_toml_table(&self.fugitive_blame, leader);
        km.fugitive_log
            .load_toml_table(&self.fugitive_common, leader);
        km.fugitive_log.load_toml_table(&self.fugitive_log, leader);
        km.fugitive_object
            .load_toml_table(&self.fugitive_common, leader);
        km.fugitive_object
            .load_toml_table(&self.fugitive_object, leader);
        km.fugitive_grep
            .load_toml_table(&self.fugitive_grep, leader);
        km.finder.load_toml_table(&self.finder, leader);
        km
    }

    /// Returns all non-empty mode/buffer tables with their section name for validation.
    pub fn all_sections(&self) -> [(&'static str, &toml::Table); 19] {
        [
            ("normal", &self.normal),
            ("insert", &self.insert),
            ("visual", &self.visual),
            ("oil", &self.oil),
            ("image", &self.image),
            ("undotree", &self.undotree),
            ("quickfix", &self.quickfix),
            ("linked", &self.linked),
            ("git_output", &self.git_output),
            ("fugitive_common", &self.fugitive_common),
            ("fugitive", &self.fugitive),
            ("fugitive_visual", &self.fugitive_visual),
            ("fugitive_diff", &self.fugitive_diff),
            ("fugitive_diff_visual", &self.fugitive_diff_visual),
            ("fugitive_blame", &self.fugitive_blame),
            ("fugitive_log", &self.fugitive_log),
            ("fugitive_object", &self.fugitive_object),
            ("fugitive_grep", &self.fugitive_grep),
            ("finder", &self.finder),
        ]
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
