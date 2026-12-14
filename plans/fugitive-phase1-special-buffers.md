# Phase 1: Special Buffer Abstraction & Keymap Overlay (+ Oil & UndoTree Migration)

## Goal
Introduce a unified `SpecialBuffer` trait/descriptor and layered contextual keymap overlay system so special buffers declare their traits and buffer-local keybindings cleanly on top of global keymaps, without ad-hoc key-interception hooks in `editor.rs`. Migrate `Oil` and `UndoTree` to this abstraction.

## Steps
1. **`vee-core/src/buffer.rs`**:
   - Add `SpecialBufferType` enum (`Oil`, `UndoTree`, `GitStatus`, `GitDiff`, `GitBlame`, `GitLog`, `GitObject`, `GitGrep`, `GitOutput`, `Finder`, `CommandWindow`) and `BufferTraits` (`modifiable`, `listed`, `reloadable`, `auto_save`).
   - Add `BufferKind::special_type(&self)`, `BufferKind::is_special(&self)`, and `BufferKind::traits(&self)`.
   - Add `BufferKind::GitOutput { title: String, repo_root: PathBuf }` (ready for Phase 2).
2. **`vee-editor/src/keymap.rs`**:
   - Add `KeyAction::UndoTreeJump` and `KeyAction::UndoTreeClose` (with string parsing & descriptions).
   - Add `undotree: toml::Table` / `undotree: KeyTrie` to `KeysConfig` / `Keymaps`.
   - Add `lookup_layered(tries: &[&KeyTrie], seq: &[KeyCombo]) -> LookupResult` and `children_layered(tries: &[&KeyTrie], prefix: &[KeyCombo]) -> Vec<(KeyCombo, Option<KeyAction>)>` helpers to `KeyTrie`.
3. **`vee-editor/src/special_buffer.rs`**:
   - Define `SpecialBuffer` trait (`buffer_type`, `traits`, `normal_keymap`, `visual_keymap`, `should_bypass_key`).
   - Implement `OilSpecialBuffer`, `UndoTreeSpecialBuffer`, and `SpecialBufferRegistry`.
4. **`vee-editor/src/editor.rs` & `which_key.rs`**:
   - Store `special_buffers: SpecialBufferRegistry` on `Editor`.
   - Route `has_custom_keymaps_for_current_mode`, `lookup_custom_keymap`, and `active_which_key` through layered overlay resolution:
     1. User buffer-local overrides (`keymaps.oil` / `keymaps.undotree` / `keymaps.fugitive`)
     2. Built-in `SpecialBuffer` contextual overlay (Normal / Visual)
     3. User global overrides (`keymaps.normal` / `keymaps.visual` / `keymaps.insert`)
     4. Built-in modal dispatch
   - Remove `handle_oil_normal_key`, `handle_undotree_normal_key`, and the `BufferKind::Oil` `g.`/`g?` special cases in `Pending::G`.
   - Implement `execute_key_action` for `UndoTreeJump` and `UndoTreeClose`.
5. **Tests & Verification**:
   - Unit tests for `SpecialBufferType`, `BufferTraits`, `lookup_layered`, `children_layered`, and `SpecialBufferRegistry`.
   - Headless `Editor` tests pinning:
     - Oil contextual keymaps (`<CR>`, `l`, `h`, `-`, `_`, `~`, `g.`, `g?`, `?`, `<C-l>`, `<C-c>`, `<C-s>`, `<C-h>`), multicursor `h`/`l` bypass, fallback to normal motions (`gg`, `j`, `k`), and user `[keys.oil]` overriding built-in Oil bindings.
     - UndoTree contextual keymaps (`<CR>`, `q`), fallback to normal motions (`j`, `k`), and user `[keys.undotree]` overrides.
   - Run `cargo test --workspace`.
