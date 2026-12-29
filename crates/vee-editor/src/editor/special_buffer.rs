use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyModifiers};
use vee_core::{Buffer, BufferKind, BufferTraits, SpecialBufferType};

use crate::config::keymap::{KeyCombo, KeyTrie, Keymaps};

/// Trait implemented by special (non-regular) buffer types that provide
/// behavioral traits and config-driven contextual Normal/Visual keymap overlays.
pub trait SpecialBuffer: Send + Sync {
    fn buffer_type(&self) -> SpecialBufferType;

    fn traits(&self) -> BufferTraits;

    /// Default contextual Normal-mode keymap overlay loaded from bundled config.
    fn normal_keymap(&self) -> &KeyTrie;

    /// Default contextual Visual-mode keymap overlay loaded from bundled config.
    fn visual_keymap(&self) -> &KeyTrie;

    /// Dynamic guard allowing a special buffer to yield a key sequence back to
    /// normal/global dispatch in specific states (e.g. `h`/`l` in Oil when
    /// multicursor is active).
    fn should_bypass_key(&self, _seq: &[KeyCombo], _buf: &Buffer) -> bool {
        false
    }
}

struct ConfiguredSpecialBuffer {
    ty: SpecialBufferType,
    traits: BufferTraits,
    normal: KeyTrie,
    visual: KeyTrie,
    bypass_oil_multicursor_hl: bool,
}

impl SpecialBuffer for ConfiguredSpecialBuffer {
    fn buffer_type(&self) -> SpecialBufferType {
        self.ty
    }

    fn traits(&self) -> BufferTraits {
        self.traits
    }

    fn normal_keymap(&self) -> &KeyTrie {
        &self.normal
    }

    fn visual_keymap(&self) -> &KeyTrie {
        &self.visual
    }

    fn should_bypass_key(&self, seq: &[KeyCombo], buf: &Buffer) -> bool {
        self.bypass_oil_multicursor_hl
            && buf.cursors.len() > 1
            && matches!(
                seq,
                [KeyCombo {
                    code: KeyCode::Char('h' | 'l'),
                    modifiers: KeyModifiers::NONE,
                }]
            )
    }
}

/// Registry of `SpecialBuffer` descriptors owned by `Editor`, populated entirely from
/// the bundled default keymaps config (zero hardcoded keybindings).
pub struct SpecialBufferRegistry {
    entries: HashMap<SpecialBufferType, Box<dyn SpecialBuffer>>,
}

impl SpecialBufferRegistry {
    pub fn new(leader: char) -> Self {
        let defaults = crate::config::defaults::bundled_default_keys().compile(leader);
        Self::from_keymaps(&defaults)
    }

    pub fn from_keymaps(defaults: &Keymaps) -> Self {
        let mut reg = Self {
            entries: HashMap::new(),
        };
        let specs: [(SpecialBufferType, BufferTraits, KeyTrie, KeyTrie, bool); 10] = [
            (
                SpecialBufferType::Oil,
                BufferKind::Oil(Default::default()).traits(),
                defaults.oil.clone(),
                KeyTrie::default(),
                true,
            ),
            (
                SpecialBufferType::Image,
                BufferKind::Image(Default::default()).traits(),
                defaults.image.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::UndoTree,
                BufferKind::UndoTree {
                    target: vee_core::BufferId(0),
                }
                .traits(),
                defaults.undotree.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::Quickfix,
                BufferKind::Quickfix.traits(),
                defaults.quickfix.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::GitOutput,
                BufferKind::GitOutput {
                    title: String::new(),
                    repo_root: Default::default(),
                }
                .traits(),
                defaults.git_output.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::GitStatus,
                BufferKind::GitStatus(Default::default()).traits(),
                defaults.fugitive.clone(),
                defaults.fugitive_visual.clone(),
                false,
            ),
            (
                SpecialBufferType::GitBlame,
                BufferKind::GitBlame {
                    path: Default::default(),
                    repo_root: Default::default(),
                    rev: None,
                }
                .traits(),
                defaults.fugitive_blame.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::GitLog,
                BufferKind::GitLog {
                    repo_root: Default::default(),
                }
                .traits(),
                defaults.fugitive_log.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::GitObject,
                BufferKind::GitLog {
                    repo_root: Default::default(),
                }
                .traits(),
                defaults.fugitive_object.clone(),
                KeyTrie::default(),
                false,
            ),
            (
                SpecialBufferType::GitDiff,
                BufferKind::GitDiff {
                    title: String::new(),
                    repo_root: Default::default(),
                }
                .traits(),
                defaults.fugitive_diff.clone(),
                defaults.fugitive_diff_visual.clone(),
                false,
            ),
        ];
        for (ty, traits, normal, visual, bypass_oil_multicursor_hl) in specs {
            reg.register(Box::new(ConfiguredSpecialBuffer {
                ty,
                traits,
                normal,
                visual,
                bypass_oil_multicursor_hl,
            }));
        }
        reg.register(Box::new(ConfiguredSpecialBuffer {
            ty: SpecialBufferType::GitGrep,
            traits: BufferKind::GitGrep {
                query: String::new(),
                repo_root: Default::default(),
            }
            .traits(),
            normal: defaults.fugitive_grep.clone(),
            visual: KeyTrie::default(),
            bypass_oil_multicursor_hl: false,
        }));
        reg.register(Box::new(ConfiguredSpecialBuffer {
            ty: SpecialBufferType::Linked,
            traits: BufferKind::Linked.traits(),
            normal: defaults.linked.clone(),
            visual: KeyTrie::default(),
            bypass_oil_multicursor_hl: false,
        }));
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
    use crate::config::keymap::{KeyAction, KeysConfig, LookupResult};
    use crate::config::{EditorConfig, LanguagesConfig};
    use crate::editor::Editor;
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

        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[q]),
            LookupResult::Matched(KeyAction::NoOp)
        );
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
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[g, g]),
            LookupResult::NoMatch
        );
        assert_eq!(
            KeyTrie::lookup_layered(&layers, &[z]),
            LookupResult::NoMatch
        );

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

        ed.handle_key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::NONE))
            .await;
        assert!(ed.overlay.is_none());

        ed.handle_key(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::NONE))
            .await;
        let wk = ed
            .active_which_key()
            .expect("which-key popup for Oil g prefix");
        assert!(wk.items.iter().any(|it| it.key == "."));
        ed.handle_key(KeyEvent::new(KeyCode::Char('.'), KeyModifiers::NONE))
            .await;
        assert!(ed.active().text().contains(".hidden"));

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

        ed.handle_key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE))
            .await;
        assert_eq!(ed.active_buffer, buf_id);
    }
}
