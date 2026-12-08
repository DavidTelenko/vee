# Plan: Enable Spider.nvim Motions by Default

1. Change `SpiderConfig::default()` in `crates/vee-editor/src/config.rs` so `enabled = true` (matching `~/.configs/configs/nvim/lua/plugins/motions/spider.lua` and `runtime/config.toml`), so spider subword motions (`w`, `e`, `b`, `ge`) work out of the box even without a custom `~/.config/vee/config.toml`.
2. Explicitly set `cfg.spider.enabled = false` in `crates/vee-editor/tests/neovim_parity.rs` (which compares vanilla Neovim motions without plugins).
3. Add an E2E test verifying `Editor::new` with `EditorConfig::default()` performs spider subword motions on `camelCase` and `snake_case` identifiers in Normal, Visual, and Operator-pending modes.
