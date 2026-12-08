# Plan: Benchmark & Optimize LSP Hover Latency

## Baseline (Criterion release benchmark, `editor_bench -- lsp_hover`)
- `highlight_lsp_hover_rust_markdown`: ~199.8 µs
- `lsp_client_hover_roundtrip`: ~24.1 µs
- `e2e_k_hover_and_render`: ~388.0 µs (plus blocking the event loop for the full LSP server latency on real servers like `rust-analyzer`)

## Optimizations
1. **`crates/vee-lsp/src/lib.rs`**:
   - Add `HoverRange` and `HoverResponse { text, range }` + `LspClient::hover_detailed(&self, path, line, col)` returning the optional LSP `range` alongside the hover text (keeping `hover` backward-compatible).
   - Replace `tokio::sync::Mutex` on `PendingMap` with `std::sync::Mutex` (held only for O(1) HashMap insert/remove).
   - Cache `PathBuf -> Arc<str>` file URIs inside `LspClient` (`RwLock<HashMap<PathBuf, Arc<str>>>`) to avoid repeated `current_dir()` syscalls and `Url::from_file_path` allocations.
   - Reuse `header: String` and `body: Vec<u8>` buffers across messages in the reader loop, reuse a single framing `Vec<u8>` in the writer task, and serialize `textDocument/hover` requests directly via a typed `#[derive(Serialize)]` struct (no `serde_json::Value` tree allocation).
2. **`crates/vee-syntax/src/lib.rs`**:
   - Add `SyntaxRegistry::highlight_str(&self, lang: &str, text: &str) -> Vec<HighlightSpan>` using a `thread_local!` reused `(Parser, QueryCursor, last_lang)` and parsing `&[u8]` directly without allocating a `Rope` or re-creating Tree-sitter parsers per code block.
3. **`crates/vee-editor/src/editor.rs` & `src/main.rs`**:
   - Wrap `syntax_registry` in `Arc<SyntaxRegistry>` so background tasks can highlight hover snippets off the main thread.
   - Refactor `highlight_lsp_hover` to slice fenced code blocks zero-copy from `text` (`&text[start..end]`), use `registry.highlight_str`, and use `Cow::Borrowed` for Markdown prose captures.
   - Add a bounded, range-aware `HoverCache` keyed by `(BufferId, buffer_version)` + `(range | (line, col))` storing `(Arc<str>, Arc<Vec<HighlightSpan>>)` for nanosecond cache hits when hovering the same symbol/range.
   - Dispatch cache-miss `K` hover requests asynchronously on `tokio::spawn` with a monotonic `hover_request_seq` so the editor never blocks waiting for LSP servers; cancel stale popups if cursor moves while still populating the cache.
   - Add `Editor::has_pending_async_work()` so `src/main.rs` polls at 2ms while async hover/tasks are in flight instead of 16ms.
4. **Tests & Benchmarks**:
   - Added `e2e_lsp_hover_async_and_range_cache` verifying async dispatch, synchronous range-aware cache hit, and version invalidation.
   - Criterion results (`cargo bench -p vee-editor --bench editor_bench -- lsp_hover`):
     - `highlight_lsp_hover_rust_markdown`: 199.75 µs -> 169.56 µs (-15.9%)
     - `lsp_client_hover_roundtrip`: 24.14 µs -> 22.16 µs (-6.9%)
     - `hover_cache_hit_lookup`: 7.47 ns
     - `e2e_k_hover_and_render`: 387.97 µs -> 82.16 µs (-78.8%, 4.7x faster)
