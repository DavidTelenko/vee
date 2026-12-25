use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyModifiers};
use vee_core::{Buffer, BufferKind, BufferTraits, SpecialBufferType};

use crate::keymap::{FugitiveAction, KeyAction, KeyCombo, KeyTrie};

/// Trait implemented by special (non-regular) buffer types that provide
/// behavioral traits and contextual Normal/Visual keymap overlays.
pub trait SpecialBuffer: Send + Sync {
    fn buffer_type(&self) -> SpecialBufferType;

    fn traits(&self) -> BufferTraits;

    /// Built-in contextual Normal-mode keymap overlay for this buffer type.
    fn normal_keymap(&self) -> &KeyTrie;

    /// Built-in contextual Visual-mode keymap overlay for this buffer type.
    fn visual_keymap(&self) -> &KeyTrie;

    /// Dynamic guard allowing a special buffer to yield a key sequence back to
    /// normal/global dispatch in specific states (e.g. `h`/`l` in Oil when
    /// multicursor is active).
    fn should_bypass_key(&self, _seq: &[KeyCombo], _buf: &Buffer) -> bool {
        false
    }
}

/// Special buffer descriptor for `oil.nvim` directory buffers (`BufferKind::Oil`).
pub struct OilSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl OilSpecialBuffer {
    pub fn new(leader: char) -> Self {
        let mut normal = KeyTrie::default();
        normal.bind("<CR>", leader, KeyAction::OilSelect);
        normal.bind("l", leader, KeyAction::OilSelect);
        normal.bind("h", leader, KeyAction::OilParent);
        normal.bind("-", leader, KeyAction::OilParent);
        normal.bind("_", leader, KeyAction::OilOpenCwd);
        normal.bind("~", leader, KeyAction::OilCd);
        normal.bind("?", leader, KeyAction::OilHelp);
        normal.bind("g?", leader, KeyAction::OilHelp);
        normal.bind("g.", leader, KeyAction::OilToggleHidden);
        normal.bind("gx", leader, KeyAction::OpenExternal);
        normal.bind("<C-l>", leader, KeyAction::OilRefresh);
        normal.bind("<C-c>", leader, KeyAction::OilClose);
        normal.bind("<C-s>", leader, KeyAction::OilSelectVsplit);
        normal.bind("<C-h>", leader, KeyAction::OilSelectSplit);
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for OilSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::Oil
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::Oil(Default::default()).traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }

    fn should_bypass_key(&self, seq: &[KeyCombo], buf: &Buffer) -> bool {
        buf.cursors.len() > 1
            && matches!(
                seq,
                [KeyCombo {
                    code: KeyCode::Char('h' | 'l'),
                    modifiers: KeyModifiers::NONE,
                }]
            )
    }
}

/// Special buffer descriptor for image viewer buffers (`BufferKind::Image`).
/// Preserves `-` for navigating back to the parent Oil directory.
pub struct ImageSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl ImageSpecialBuffer {
    pub fn new(leader: char) -> Self {
        let mut normal = KeyTrie::default();
        normal.bind("+", leader, KeyAction::ImageZoomIn);
        normal.bind("=", leader, KeyAction::ImageZoomIn);
        normal.bind("_", leader, KeyAction::ImageZoomOut);
        normal.bind("0", leader, KeyAction::ImageZoomReset);
        normal.bind("r", leader, KeyAction::ImageReload);
        normal.bind("q", leader, KeyAction::ImageClose);
        normal.bind("gx", leader, KeyAction::OpenExternal);
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for ImageSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::Image
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::Image(Default::default()).traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:Undotree` buffers (`BufferKind::UndoTree`).
pub struct UndoTreeSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl UndoTreeSpecialBuffer {
    pub fn new(leader: char) -> Self {
        let mut normal = KeyTrie::default();
        normal.bind("<CR>", leader, KeyAction::UndoTreeJump);
        normal.bind("q", leader, KeyAction::UndoTreeClose);
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for UndoTreeSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::UndoTree
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::UndoTree {
            target: vee_core::BufferId(0),
        }
        .traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:qopen` / `<leader>q` quickfix list buffers (`BufferKind::Quickfix`).
pub struct QuickfixSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl QuickfixSpecialBuffer {
    pub fn new(leader: char) -> Self {
        let mut normal = KeyTrie::default();
        normal.bind("<CR>", leader, KeyAction::QuickfixSelect);
        normal.bind("q", leader, KeyAction::QuickfixClose);
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for QuickfixSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::Quickfix
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::Quickfix.traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:Git` streaming output splits (`BufferKind::GitOutput`).
pub struct GitOutputSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl GitOutputSpecialBuffer {
    pub fn new(leader: char) -> Self {
        let mut normal = KeyTrie::default();
        normal.bind("q", leader, KeyAction::WindowClose);
        normal.bind("gq", leader, KeyAction::WindowClose);
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for GitOutputSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::GitOutput
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::GitOutput {
            title: String::new(),
            repo_root: Default::default(),
        }
        .traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

fn bind_fugitive_commit_and_rebase(normal: &mut KeyTrie, leader: char) {
    use FugitiveAction as F;
    // Commit (`c*`)
    normal.bind("cc", leader, KeyAction::Fugitive(F::Commit));
    normal.bind("c<CR>", leader, KeyAction::Fugitive(F::Commit));
    normal.bind("ca", leader, KeyAction::Fugitive(F::CommitAmend));
    normal.bind("ce", leader, KeyAction::Fugitive(F::CommitAmendNoEdit));
    normal.bind("cw", leader, KeyAction::Fugitive(F::CommitReword));
    normal.bind("cW", leader, KeyAction::Fugitive(F::CommitRewordTarget));
    normal.bind("cf", leader, KeyAction::Fugitive(F::CommitFixup));
    normal.bind("cF", leader, KeyAction::Fugitive(F::CommitFixupRebase));
    normal.bind("cs", leader, KeyAction::Fugitive(F::CommitSquash));
    normal.bind("cS", leader, KeyAction::Fugitive(F::CommitSquashRebase));
    normal.bind("cn", leader, KeyAction::Fugitive(F::CommitInstantFixup));
    normal.bind(
        "c<Space>",
        leader,
        KeyAction::CmdlinePrefill("git commit ".into()),
    );
    normal.bind("c?", leader, KeyAction::Fugitive(F::HelpCommit));

    // Verbose commit (`cv*`)
    normal.bind("cvc", leader, KeyAction::Fugitive(F::CommitVerbose));
    normal.bind("cv<CR>", leader, KeyAction::Fugitive(F::CommitVerbose));
    normal.bind("cva", leader, KeyAction::Fugitive(F::CommitVerboseAmend));
    normal.bind(
        "cv<Space>",
        leader,
        KeyAction::CmdlinePrefill("git commit -v ".into()),
    );

    // Reset-author commit (`cR*`)
    normal.bind(
        "cRa",
        leader,
        KeyAction::Fugitive(F::CommitResetAuthorAmend),
    );
    normal.bind(
        "cRe",
        leader,
        KeyAction::Fugitive(F::CommitResetAuthorNoEdit),
    );
    normal.bind(
        "cRw",
        leader,
        KeyAction::Fugitive(F::CommitResetAuthorReword),
    );

    // Revert (`cr*`)
    normal.bind("crc", leader, KeyAction::Fugitive(F::RevertCommit));
    normal.bind("crn", leader, KeyAction::Fugitive(F::RevertCommitNoCommit));
    normal.bind(
        "cr<Space>",
        leader,
        KeyAction::CmdlinePrefill("git revert ".into()),
    );
    normal.bind(
        "cr<CR>",
        leader,
        KeyAction::CmdlinePrefill("git revert ".into()),
    );
    normal.bind("cr?", leader, KeyAction::Fugitive(F::HelpRevert));

    // Merge / Branch / Checkout (`cm*`, `cb*`, `co*`)
    normal.bind(
        "cm<Space>",
        leader,
        KeyAction::CmdlinePrefill("git merge ".into()),
    );
    normal.bind(
        "cm<CR>",
        leader,
        KeyAction::CmdlinePrefill("git merge ".into()),
    );
    normal.bind("cmt", leader, KeyAction::ExCommand("git mergetool".into()));
    normal.bind("cm?", leader, KeyAction::Fugitive(F::HelpMerge));

    normal.bind(
        "cb<Space>",
        leader,
        KeyAction::CmdlinePrefill("git branch ".into()),
    );
    normal.bind(
        "cb<CR>",
        leader,
        KeyAction::CmdlinePrefill("git branch ".into()),
    );
    normal.bind("cb?", leader, KeyAction::Fugitive(F::HelpBranch));

    normal.bind("coo", leader, KeyAction::Fugitive(F::CheckoutCommit));
    normal.bind(
        "co<Space>",
        leader,
        KeyAction::CmdlinePrefill("git checkout ".into()),
    );
    normal.bind(
        "co<CR>",
        leader,
        KeyAction::CmdlinePrefill("git checkout ".into()),
    );
    normal.bind("co?", leader, KeyAction::Fugitive(F::HelpBranch));

    // Stash (`cz*`)
    normal.bind("czz", leader, KeyAction::Fugitive(F::StashPush));
    normal.bind("czw", leader, KeyAction::Fugitive(F::StashPushWorktree));
    normal.bind("czA", leader, KeyAction::Fugitive(F::StashPushAll));
    normal.bind("czp", leader, KeyAction::Fugitive(F::StashPop));
    normal.bind("cza", leader, KeyAction::Fugitive(F::StashApply));
    normal.bind("czs", leader, KeyAction::Fugitive(F::StashShow));
    normal.bind("czd", leader, KeyAction::Fugitive(F::StashDrop));
    normal.bind(
        "cz<Space>",
        leader,
        KeyAction::CmdlinePrefill("git stash ".into()),
    );
    normal.bind("cz?", leader, KeyAction::Fugitive(F::HelpStash));

    // Rebase (`r*`)
    normal.bind("rr", leader, KeyAction::Fugitive(F::RebaseContinue));
    normal.bind("rs", leader, KeyAction::Fugitive(F::RebaseSkip));
    normal.bind("ra", leader, KeyAction::Fugitive(F::RebaseAbort));
    normal.bind("re", leader, KeyAction::Fugitive(F::RebaseEditTodo));
    normal.bind("rf", leader, KeyAction::Fugitive(F::RebaseAutosquash));
    normal.bind("rd", leader, KeyAction::Fugitive(F::RebaseDrop));
    normal.bind("rk", leader, KeyAction::Fugitive(F::RebaseDrop));
    normal.bind("rx", leader, KeyAction::Fugitive(F::RebaseDrop));
    normal.bind("ri", leader, KeyAction::Fugitive(F::RebaseInteractive));
    normal.bind(
        "ru",
        leader,
        KeyAction::CmdlinePrefill("git rebase -i @{upstream}".into()),
    );
    normal.bind(
        "rp",
        leader,
        KeyAction::CmdlinePrefill("git rebase -i @{push}".into()),
    );
    normal.bind(
        "rw",
        leader,
        KeyAction::Fugitive(F::RebaseInteractiveReword),
    );
    normal.bind(
        "rm",
        leader,
        KeyAction::Fugitive(F::RebaseInteractiveModify),
    );
    normal.bind(
        "r<Space>",
        leader,
        KeyAction::CmdlinePrefill("git rebase ".into()),
    );
    normal.bind(
        "r<CR>",
        leader,
        KeyAction::CmdlinePrefill("git rebase ".into()),
    );
    normal.bind("r?", leader, KeyAction::Fugitive(F::HelpRebase));
}

/// Special buffer descriptor for `:Git` status buffers (`BufferKind::GitStatus`).
pub struct FugitiveStatusSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl FugitiveStatusSpecialBuffer {
    pub fn new(leader: char) -> Self {
        use FugitiveAction as F;
        let mut normal = KeyTrie::default();

        // Staging / unstaging / discarding
        normal.bind("s", leader, KeyAction::Fugitive(F::Stage));
        normal.bind("u", leader, KeyAction::Fugitive(F::Unstage));
        normal.bind("-", leader, KeyAction::Fugitive(F::ToggleStage));
        normal.bind("U", leader, KeyAction::Fugitive(F::UnstageAll));
        normal.bind("X", leader, KeyAction::Fugitive(F::Discard));

        // Inline diffs
        normal.bind("=", leader, KeyAction::Fugitive(F::InlineDiffToggle));
        normal.bind(">", leader, KeyAction::Fugitive(F::InlineDiffExpand));
        normal.bind("<", leader, KeyAction::Fugitive(F::InlineDiffCollapse));
        normal.bind("I", leader, KeyAction::Fugitive(F::IntentToAddOrExpand));
        normal.bind("P", leader, KeyAction::Fugitive(F::IntentToAddOrExpand));

        // Open item / refresh / cmdline / close
        normal.bind("<CR>", leader, KeyAction::Fugitive(F::OpenItem));
        normal.bind("o", leader, KeyAction::Fugitive(F::OpenItem));
        normal.bind("O", leader, KeyAction::Fugitive(F::OpenItem));
        normal.bind("gO", leader, KeyAction::Fugitive(F::OpenItem));
        normal.bind("R", leader, KeyAction::Fugitive(F::Refresh));
        normal.bind(".", leader, KeyAction::Fugitive(F::CmdlinePrepopulate));
        normal.bind("q", leader, KeyAction::Fugitive(F::Close));
        normal.bind("gq", leader, KeyAction::Fugitive(F::Close));
        normal.bind("g?", leader, KeyAction::Fugitive(F::Help));

        // Navigation
        normal.bind("<C-p>", leader, KeyAction::Fugitive(F::PrevItem));
        normal.bind("<C-n>", leader, KeyAction::Fugitive(F::NextItem));
        normal.bind("(", leader, KeyAction::Fugitive(F::PrevItem));
        normal.bind(")", leader, KeyAction::Fugitive(F::NextItem));
        normal.bind("i", leader, KeyAction::Fugitive(F::NextHunkAutoExpand));
        normal.bind("J", leader, KeyAction::Fugitive(F::NextHunkAutoExpand));
        normal.bind("K", leader, KeyAction::Fugitive(F::PrevHunkAutoExpand));
        normal.bind("[c", leader, KeyAction::Fugitive(F::PrevHunkAutoExpand));
        normal.bind("]c", leader, KeyAction::Fugitive(F::NextHunkAutoExpand));
        normal.bind("[/", leader, KeyAction::Fugitive(F::PrevFile));
        normal.bind("[m", leader, KeyAction::Fugitive(F::PrevFile));
        normal.bind("]/", leader, KeyAction::Fugitive(F::NextFile));
        normal.bind("]m", leader, KeyAction::Fugitive(F::NextFile));
        normal.bind("[[", leader, KeyAction::Fugitive(F::PrevSection));
        normal.bind("]]", leader, KeyAction::Fugitive(F::NextSection));

        // Section jumps & exclude (`g*`) — `gg` is NOT bound so it falls through cleanly!
        normal.bind("gu", leader, KeyAction::Fugitive(F::GotoUntracked));
        normal.bind("gU", leader, KeyAction::Fugitive(F::GotoUnstaged));
        normal.bind("gs", leader, KeyAction::Fugitive(F::GotoStaged));
        normal.bind("gp", leader, KeyAction::Fugitive(F::GotoUnpushed));
        normal.bind("gP", leader, KeyAction::Fugitive(F::GotoUnpulled));
        normal.bind("gr", leader, KeyAction::Fugitive(F::GotoRecent));
        normal.bind("gi", leader, KeyAction::Fugitive(F::OpenGitignore));
        normal.bind("gI", leader, KeyAction::Fugitive(F::AddToExclude));

        // Push (`p*`)
        normal.bind("pp", leader, KeyAction::Fugitive(F::Push));
        normal.bind("p<CR>", leader, KeyAction::Fugitive(F::Push));
        normal.bind("pu", leader, KeyAction::Fugitive(F::PushSetUpstream));
        normal.bind("pf", leader, KeyAction::Fugitive(F::PushForceWithLease));
        normal.bind("pF", leader, KeyAction::Fugitive(F::PushForce));
        normal.bind("pt", leader, KeyAction::Fugitive(F::PushTags));
        normal.bind(
            "p<Space>",
            leader,
            KeyAction::CmdlinePrefill("git push ".into()),
        );
        normal.bind("p?", leader, KeyAction::Fugitive(F::HelpPush));

        // Diff (`d*`)
        normal.bind("dd", leader, KeyAction::Fugitive(F::DiffOpen));
        normal.bind("dv", leader, KeyAction::Fugitive(F::DiffOpen));
        normal.bind("ds", leader, KeyAction::Fugitive(F::DiffOpen));
        normal.bind("dh", leader, KeyAction::Fugitive(F::DiffOpen));
        normal.bind("dp", leader, KeyAction::Fugitive(F::DiffOpen));
        normal.bind("dq", leader, KeyAction::Fugitive(F::DiffClose));
        normal.bind("d?", leader, KeyAction::Fugitive(F::HelpDiff));

        // Commit / Revert / Merge / Branch / Checkout / Stash / Rebase
        bind_fugitive_commit_and_rebase(&mut normal, leader);

        let mut visual = KeyTrie::default();
        visual.bind("s", leader, KeyAction::Fugitive(F::VisualStage));
        visual.bind("u", leader, KeyAction::Fugitive(F::VisualUnstage));
        visual.bind("-", leader, KeyAction::Fugitive(F::VisualToggleStage));
        visual.bind("X", leader, KeyAction::Fugitive(F::VisualDiscard));
        visual.bind("=", leader, KeyAction::Fugitive(F::VisualInlineDiffToggle));
        visual.bind(">", leader, KeyAction::Fugitive(F::VisualInlineDiffExpand));
        visual.bind(
            "<",
            leader,
            KeyAction::Fugitive(F::VisualInlineDiffCollapse),
        );

        Self { normal, visual }
    }
}

impl SpecialBuffer for FugitiveStatusSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::GitStatus
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::GitStatus(Default::default()).traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:Git blame` buffers (`BufferKind::GitBlame`).
pub struct FugitiveBlameSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl FugitiveBlameSpecialBuffer {
    pub fn new(leader: char) -> Self {
        use FugitiveAction as F;
        let mut normal = KeyTrie::default();
        normal.bind("<CR>", leader, KeyAction::Fugitive(F::BlameOpenCommit));
        normal.bind("o", leader, KeyAction::Fugitive(F::BlameOpenCommit));
        normal.bind("O", leader, KeyAction::Fugitive(F::BlameOpenCommit));
        normal.bind("gO", leader, KeyAction::Fugitive(F::BlameOpenCommit));
        normal.bind("-", leader, KeyAction::Fugitive(F::BlameReblame));
        normal.bind("s", leader, KeyAction::Fugitive(F::BlameReblame));
        normal.bind("u", leader, KeyAction::Fugitive(F::BlameReblame));
        normal.bind("~", leader, KeyAction::Fugitive(F::BlameParentTilde));
        normal.bind("P", leader, KeyAction::Fugitive(F::BlameParentCaret));
        normal.bind(".", leader, KeyAction::Fugitive(F::BlameCmdlinePrepopulate));
        normal.bind("X", leader, KeyAction::Fugitive(F::BlameResetParent));
        normal.bind("q", leader, KeyAction::Fugitive(F::Close));
        normal.bind("gq", leader, KeyAction::Fugitive(F::Close));
        normal.bind("g?", leader, KeyAction::Fugitive(F::Help));
        bind_fugitive_commit_and_rebase(&mut normal, leader);
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for FugitiveBlameSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::GitBlame
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::GitBlame {
            path: Default::default(),
            repo_root: Default::default(),
            rev: None,
        }
        .traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:Git log` and `fugitive://` object buffers.
pub struct FugitiveLogSpecialBuffer {
    ty: SpecialBufferType,
    normal: KeyTrie,
    visual: KeyTrie,
}

impl FugitiveLogSpecialBuffer {
    pub fn new(ty: SpecialBufferType, leader: char) -> Self {
        use FugitiveAction as F;
        let mut normal = KeyTrie::default();
        normal.bind("<CR>", leader, KeyAction::Fugitive(F::LogOpenCommit));
        normal.bind("o", leader, KeyAction::Fugitive(F::LogOpenCommit));
        normal.bind("X", leader, KeyAction::Fugitive(F::LogResetParent));
        normal.bind("q", leader, KeyAction::Fugitive(F::Close));
        normal.bind("gq", leader, KeyAction::Fugitive(F::Close));
        normal.bind("g?", leader, KeyAction::Fugitive(F::Help));
        bind_fugitive_commit_and_rebase(&mut normal, leader);
        Self {
            ty,
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for FugitiveLogSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        self.ty
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::GitLog {
            repo_root: Default::default(),
        }
        .traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:Git diff` buffers (`BufferKind::GitDiff`).
pub struct FugitiveDiffSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl FugitiveDiffSpecialBuffer {
    pub fn new(leader: char) -> Self {
        use FugitiveAction as F;
        let mut normal = KeyTrie::default();
        normal.bind("s", leader, KeyAction::Fugitive(F::Stage));
        normal.bind("u", leader, KeyAction::Fugitive(F::Unstage));
        normal.bind("-", leader, KeyAction::Fugitive(F::ToggleStage));
        normal.bind("X", leader, KeyAction::Fugitive(F::Discard));
        normal.bind("R", leader, KeyAction::Fugitive(F::Refresh));
        normal.bind("]c", leader, KeyAction::Fugitive(F::NextHunkAutoExpand));
        normal.bind("[c", leader, KeyAction::Fugitive(F::PrevHunkAutoExpand));
        normal.bind("q", leader, KeyAction::Fugitive(F::Close));
        normal.bind("gq", leader, KeyAction::Fugitive(F::Close));
        normal.bind("g?", leader, KeyAction::Fugitive(F::Help));

        let mut visual = KeyTrie::default();
        visual.bind("s", leader, KeyAction::Fugitive(F::VisualStage));
        visual.bind("u", leader, KeyAction::Fugitive(F::VisualUnstage));
        visual.bind("-", leader, KeyAction::Fugitive(F::VisualToggleStage));
        visual.bind("X", leader, KeyAction::Fugitive(F::VisualDiscard));

        Self { normal, visual }
    }
}

impl SpecialBuffer for FugitiveDiffSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::GitDiff
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::GitDiff {
            title: String::new(),
            repo_root: Default::default(),
        }
        .traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Special buffer descriptor for `:Git grep` buffers (`BufferKind::GitGrep`).
pub struct FugitiveGrepSpecialBuffer {
    normal: KeyTrie,
    visual: KeyTrie,
}

impl FugitiveGrepSpecialBuffer {
    pub fn new(leader: char) -> Self {
        use FugitiveAction as F;
        let mut normal = KeyTrie::default();
        normal.bind("<CR>", leader, KeyAction::Fugitive(F::GrepOpenLocation));
        normal.bind("o", leader, KeyAction::Fugitive(F::GrepOpenLocation));
        normal.bind("q", leader, KeyAction::Fugitive(F::Close));
        normal.bind("gq", leader, KeyAction::Fugitive(F::Close));
        Self {
            normal,
            visual: KeyTrie::default(),
        }
    }
}

impl SpecialBuffer for FugitiveGrepSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        SpecialBufferType::GitGrep
    }

    fn traits(&self) -> BufferTraits {
        BufferKind::GitGrep {
            query: String::new(),
            repo_root: Default::default(),
        }
        .traits()
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }
}

/// Registry of built-in `SpecialBuffer` descriptors owned by `Editor`.
pub struct SpecialBufferRegistry {
    entries: HashMap<SpecialBufferType, Box<dyn SpecialBuffer>>,
}

impl SpecialBufferRegistry {
    pub fn new(leader: char) -> Self {
        let mut reg = Self {
            entries: HashMap::new(),
        };
        reg.register(Box::new(OilSpecialBuffer::new(leader)));
        reg.register(Box::new(ImageSpecialBuffer::new(leader)));
        reg.register(Box::new(UndoTreeSpecialBuffer::new(leader)));
        reg.register(Box::new(QuickfixSpecialBuffer::new(leader)));
        reg.register(Box::new(GitOutputSpecialBuffer::new(leader)));
        reg.register(Box::new(FugitiveStatusSpecialBuffer::new(leader)));
        reg.register(Box::new(FugitiveBlameSpecialBuffer::new(leader)));
        reg.register(Box::new(FugitiveLogSpecialBuffer::new(
            SpecialBufferType::GitLog,
            leader,
        )));
        reg.register(Box::new(FugitiveLogSpecialBuffer::new(
            SpecialBufferType::GitObject,
            leader,
        )));
        reg.register(Box::new(FugitiveDiffSpecialBuffer::new(leader)));
        reg.register(Box::new(FugitiveGrepSpecialBuffer::new(leader)));
        reg
    }

    pub fn register(&mut self, spec: Box<dyn SpecialBuffer>) {
        self.entries.insert(spec.buffer_type(), spec);
    }

    pub fn get(&self, ty: SpecialBufferType) -> Option<&dyn SpecialBuffer> {
        self.entries.get(&ty).map(|b| b.as_ref())
    }

    pub fn for_kind(&self, kind: &BufferKind) -> Option<&dyn SpecialBuffer> {
        kind.special_type().and_then(|ty| self.get(ty))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{EditorConfig, LanguagesConfig};
    use crate::editor::Editor;
    use crate::keymap::{KeysConfig, LookupResult};
    use crossterm::event::KeyEvent;
    use tempfile::tempdir;
    use vee_core::{BufferId, Cursor};

    #[test]
    fn oil_special_buffer_registers_expected_overlays_and_multicursor_bypass() {
        let reg = SpecialBufferRegistry::new(' ');
        let oil = reg.get(SpecialBufferType::Oil).expect("oil registered");
        assert!(oil.traits().modifiable);
        assert!(!oil.traits().auto_save);

        let cr = KeyCombo::new(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            oil.normal_keymap().lookup(&[cr]),
            LookupResult::Matched(KeyAction::OilSelect)
        );
        let g = KeyCombo::new(KeyCode::Char('g'), KeyModifiers::NONE);
        let dot = KeyCombo::new(KeyCode::Char('.'), KeyModifiers::NONE);
        assert_eq!(oil.normal_keymap().lookup(&[g]), LookupResult::Pending);
        assert_eq!(
            oil.normal_keymap().lookup(&[g, dot]),
            LookupResult::Matched(KeyAction::OilToggleHidden)
        );

        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Oil("/tmp".into()),
            "a.txt\nb.txt\n",
        );
        let l = KeyCombo::new(KeyCode::Char('l'), KeyModifiers::NONE);
        assert!(!oil.should_bypass_key(&[l], &buf));

        buf.cursors.add_cursor(Cursor::point(6));
        assert!(oil.should_bypass_key(&[l], &buf));
    }

    #[test]
    fn undotree_special_buffer_registers_enter_and_q() {
        let reg = SpecialBufferRegistry::new(' ');
        let ut = reg
            .get(SpecialBufferType::UndoTree)
            .expect("undotree registered");
        assert!(!ut.traits().modifiable);
        assert!(!ut.traits().listed);

        let cr = KeyCombo::new(KeyCode::Enter, KeyModifiers::NONE);
        let q = KeyCombo::new(KeyCode::Char('q'), KeyModifiers::NONE);
        assert_eq!(
            ut.normal_keymap().lookup(&[cr]),
            LookupResult::Matched(KeyAction::UndoTreeJump)
        );
        assert_eq!(
            ut.normal_keymap().lookup(&[q]),
            LookupResult::Matched(KeyAction::UndoTreeClose)
        );
    }

    #[test]
    fn layered_lookup_respects_priority_pending_and_fallback() {
        let mut user_buf = KeyTrie::default();
        user_buf.bind("q", ' ', KeyAction::NoOp);
        user_buf.bind("gx", ' ', KeyAction::Quit);

        let mut builtin_buf = KeyTrie::default();
        builtin_buf.bind("q", ' ', KeyAction::UndoTreeClose);
        builtin_buf.bind("g.", ' ', KeyAction::OilToggleHidden);

        let mut user_global = KeyTrie::default();
        user_global.bind("gm", ' ', KeyAction::MatchBracket);

        let layers = [&user_buf, &builtin_buf, &user_global];
        let q = KeyCombo::new(KeyCode::Char('q'), KeyModifiers::NONE);
        let g = KeyCombo::new(KeyCode::Char('g'), KeyModifiers::NONE);
        let x = KeyCombo::new(KeyCode::Char('x'), KeyModifiers::NONE);
        let dot = KeyCombo::new(KeyCode::Char('.'), KeyModifiers::NONE);
        let m = KeyCombo::new(KeyCode::Char('m'), KeyModifiers::NONE);
        let z = KeyCombo::new(KeyCode::Char('z'), KeyModifiers::NONE);

        // User buffer-local overrides built-in buffer-local
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[q]),
            LookupResult::Matched(KeyAction::NoOp)
        );
        // Shared prefix `g` is Pending and resolves across all three layers
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[g]),
            LookupResult::Pending
        );
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[g, x]),
            LookupResult::Matched(KeyAction::Quit)
        );
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[g, dot]),
            LookupResult::Matched(KeyAction::OilToggleHidden)
        );
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[g, m]),
            LookupResult::Matched(KeyAction::MatchBracket)
        );
        // Unmatched sequence returns NoMatch so built-in dispatch handles it (e.g. `gg`)
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[g, g]),
            LookupResult::NoMatch
        );
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[z]),
            LookupResult::NoMatch
        );

        // Layered children merge keys across all layers with higher priority winning
        let children = KeyTrie::children_layered(&layers, &[g]);
        assert_eq!(children.len(), 3);
    }

    #[tokio::test]
    async fn oil_overlay_preserves_normal_motions_and_supports_user_overrides() {
        let dir = tempdir().unwrap();
        std::fs::write(dir.path().join("alpha.txt"), "alpha\n").unwrap();
        std::fs::write(dir.path().join("beta.txt"), "beta\n").unwrap();
        std::fs::write(dir.path().join(".hidden"), "secret\n").unwrap();

        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        cfg.which_key.delay_ms = 0;
        let raw_keys = r#"
            [oil]
            "?" = "no_op"
        "#;
        cfg.keys = toml::from_str::<KeysConfig>(raw_keys).unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        ed.open_oil(dir.path(), false).unwrap();
        assert!(matches!(ed.active().kind, BufferKind::Oil(_)));
        assert!(!ed.active().text().contains(".hidden"));

        // User `[keys.oil]` override (`?` = no_op) beats built-in Oil `?` -> help
        ed.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE))
            .await;
        assert!(ed.overlay.is_none());

        // Built-in Oil multi-key `g.` toggles hidden files, and `g` triggers which-key
        ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
            .await;
        let wk = ed
            .active_which_key()
            .expect("which-key popup for Oil g prefix");
        assert!(wk.items.iter().any(|it| it.key == "."));
        ed.handle_key(KeyEvent::new(KeyCode::Char('.'), KeyModifiers::NONE))
            .await;
        assert!(ed.active().text().contains(".hidden"));

        // Unmatched `gg` falls through to built-in goto-top motion
        ed.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
            .await;
        ed.handle_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE))
            .await;
        let line_before = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0;
        assert!(line_before >= 2);
        ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
            .await;
        ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
            .await;
        let line_after = ed
            .active()
            .cursor_line_col(ed.active().cursors.primary().head)
            .0;
        assert_eq!(line_after, 0);
    }

    #[tokio::test]
    async fn undotree_overlay_jumps_and_respects_user_override() {
        let dir = tempdir().unwrap();
        let mut cfg = EditorConfig::default();
        cfg.enable_lsp = false;
        let raw_keys = r#"
            [undotree]
            "x" = "undotree_close"
        "#;
        cfg.keys = toml::from_str::<KeysConfig>(raw_keys).unwrap();

        let mut ed = Editor::new(
            dir.path().to_path_buf(),
            cfg,
            LanguagesConfig::default(),
            false,
        );
        let buf_id = ed.create_buffer(BufferKind::Scratch("ut".into()), "hello\n");
        ed.switch_buffer(buf_id);
        ed.open_undotree();
        assert!(matches!(ed.active().kind, BufferKind::UndoTree { .. }));

        // Custom `[keys.undotree]` binding `x` closes undotree and returns to target buffer
        ed.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE))
            .await;
        assert_eq!(ed.active_buffer, buf_id);
    }
}
