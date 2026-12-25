# Plan: Config-Driven Keybindings, Bundled Defaults, and Automatic Which-Key

## Goal
Make configuration the single source of truth for every keybinding in `vee`:
1. Replace `examples/config/` with a clean bundled `defaults/` config directory embedded into `vee-editor` at compile time.
2. Eliminate all hardcoded keybindings from editor source code (`normal.rs`, `visual.rs`, `insert.rs`, `special_buffer.rs`, `which_key.rs`), mapping all keybindings exclusively from config (`defaults/config/keymaps.toml` overlaid with user config).
3. Make `which-key` automatically discover every bound key and prefix from the resolved keymap tries and display the actual configured keys and descriptions.

## Steps
1. **Bundled `defaults/` config**:
   - Move `examples/config/` to `defaults/` (removing `examples/`).
   - Add `crates/vee-editor/src/defaults.rs` embedding `defaults/config.toml` and `defaults/config/*.toml` via `include_str!` and exposing a cached merged `toml::Table`.
   - Update `EditorConfig::default()`, `from_toml_str()`, and `from_file()` to start from the bundled default table and merge user overrides on top.
   - Ensure `Keymaps::from_config` overlays user keymaps cleanly on top of bundled default keymaps (handling both flat `"gd"` and nested `[keys.normal.g] d` overrides, and suppressing `"no_op"` bindings from `which-key`).

2. **Expand `KeyAction` & `KeysConfig` to cover 100% of editor & special-buffer bindings**:
   - Add all Normal, Visual, and Insert editing/motion/mode/operator-trigger/fold/search/window/TS-jump actions to `KeyAction` (`keymap.rs`) and dispatch them in `Editor::execute_key_action` (`editor/input.rs`).
   - Add `FugitiveAction::parse` so all Fugitive status/diff/blame/log/object/grep bindings are declared in `defaults/config/keymaps.toml` under `[keys.fugitive*]` instead of hardcoded in `special_buffer.rs`.
   - Move all Oil, Image, UndoTree, Quickfix, GitOutput, and Finder bindings into `defaults/config/keymaps.toml` (`[keys.oil]`, `[keys.image]`, `[keys.undotree]`, `[keys.quickfix]`, `[keys.git_output]`, `[keys.finder]`).
   - Update `special_buffer.rs` so special buffer descriptors own buffer traits and dynamic bypass guards (e.g., Oil multicursor `h`/`l` bypass), reading their keymaps from `Keymaps` (config).

3. **Remove hardcoded key dispatch from `normal.rs`, `visual.rs`, `insert.rs`**:
   - Update `handle_key_resolved` in `editor/input.rs` to:
     - Accumulate numeric counts (`1`..`9`, and `0` when count active) in Normal/Visual mode before trie lookup (when not mid-sequence).
     - Route ALL Normal, Visual, and non-literal Insert keys through the active layered `KeyTrie` (with count & register preserved!).
     - Only fall back to literal character insertion in Insert/Replace mode, or argument-taking `Pending` states (`Operator`, `OperatorTextObj`, `VisualTextObj`, `FindChar`, `ReplaceChar`, `Register`, `HopChar1`, `Surround*`).
   - Delete all hardcoded prefix states from `Pending` (`Leader`, `LeaderSearch`, `LeaderGit`, `LeaderRefactor`, `LeaderFile`, `LeaderGrapple`, `LeaderArchive`, `G`, `Z`, `Q`, `CtrlW`, `BracketNext`, `BracketPrev`, `HopPrefix`, `InsertCtrlG`).

4. **Automatic `which-key` discovery**:
   - Add configurable `[which_key.groups]` (prefix -> group label) in `WhichKeyConfig` with defaults in `defaults/config/plugins.toml`.
   - Rewrite `which_key.rs` to discover all prefix children automatically from the active layered `KeyTrie` (`custom_keymap_children`), filtering out `KeyAction::NoOp` and displaying actual configured keys + action descriptions.
   - Keep only minimal argument-hint popups for genuine argument-taking `Pending` states (operators, text objects, find char, replace char, register, surround delimiter).

5. **Update local user config & tests**:
   - Sync `~/.config/vee/` (and update any tests referencing `examples/config`).
   - Add unit tests pinning:
     - Bundled `defaults/` parses cleanly and matches code defaults.
     - Rebinding a key in user config changes both execution and what `which-key` displays (actual bound key shown, old key gone or rebound).
     - Setting a key to `"no_op"` disables it and hides it from `which-key`.
     - Zero hardcoded keybinding fallback when a key is unbound in config.
