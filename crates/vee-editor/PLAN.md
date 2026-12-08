# Plan: Enable `wrap` and `trim_trailing_whitespace` by Default

1. In `crates/vee-editor/src/config.rs`:
   - Set `wrap: true` and `trim_trailing_whitespace: true` in `EditorConfig::default()`.
2. In `runtime/config.toml`:
   - Set `wrap = true` alongside `trim_trailing_whitespace = true` under `[editor]`.
3. In `crates/vee-editor/src/editor.rs`:
   - Update `e2e_set_wrap_and_nowrap_ex_commands` and `e2e_trim_trailing_whitespace_on_save` to verify both options are enabled by default and configurable via `:set nowrap` / `:set notrim`.
