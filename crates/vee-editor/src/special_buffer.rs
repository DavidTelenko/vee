use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyModifiers};
use vee_core::{Buffer, BufferKind, BufferTraits, SpecialBufferType};

use crate::keymap::{KeyAction, KeyCombo, KeyTrie};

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
        reg.register(Box::new(UndoTreeSpecialBuffer::new(leader)));
        reg.register(Box::new(GitOutputSpecialBuffer::new(leader)));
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

        let mut buf = Buffer::new(BufferId(1), BufferKind::Oil("/tmp".into()), "a.txt\nb.txt\n");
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
        assert_eq!(KeyTrie::lookup_layered(&layers, &[g]), LookupResult::Pending);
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
        assert_eq!(KeyTrie::lookup_layered(&layers, &[z]), LookupResult::NoMatch);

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
        let wk = ed.active_which_key().expect("which-key popup for Oil g prefix");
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
