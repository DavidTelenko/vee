# Plan: Enable Zen Mode by Default

1. Set `zen.start_enabled = true` in `runtime/config.toml` and `ZenConfig::default()` in `crates/vee-editor/src/config.rs`.
2. Update `e2e_spider_hop_and_zen_signcolumn` in `crates/vee-editor/src/editor.rs` to verify zen mode is enabled by default on startup while keeping the left signcolumn visible, and that `toggle_zen_mode()` toggles it off and back on.
