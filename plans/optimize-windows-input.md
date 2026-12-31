# Plan: Optimize Input Latency on Windows (WezTerm / ConPTY)

## Root Causes Identified

1. **Per-frame & per-keystroke filesystem storms in LSP / Spell resolution (`vee-editor`, `vee-spell`)**
   - `Editor::resolved_servers_for_buffer()` and `clients_for_buffer()` are called twice on every `Editor::render()`, on every `apply_tx_to_buffer()` (`notify_lsp_did_change()`), and on every Insert-mode keystroke (`trigger_cmp()`).
   - Every call walks ancestor directories for root markers (`Path::exists`, `read_dir`, `canonicalize`), resolves `current_exe()`, scans up to 15 CSpell config filenames, and calls `vee_spell::discover_installed_dictionaries()` which reads & JSON-parses every installed dictionary directory (`cspell-ext.json` across 70+ Mason `@cspell/dict-*` directories) just to check `.is_empty()`.
   - `notify_lsp_did_change()` also allocates `buf.text()` before checking whether any LSP clients are attached.
   - Baseline Criterion benchmark (`5k_line_rust_git_treesitter_insert_and_render`) measures **30.86 ms** per keystroke even without Mason dictionaries or ConPTY flushing.

2. **Unbuffered per-cell `Stdout` writes and `crossterm::queue!` overhead (`vee-ui`)**
   - `Surface::flush*` writes every `MoveTo`, `SetAttribute`, `SetForegroundColor`, `SetBackgroundColor`, and every single `cell.ch` directly into `std::io::Stdout`.
   - On Windows, each `crossterm::queue!` call performs a `SeqCst` atomic check (`supports_ansi()`), splits escape sequences into multiple small `write_all` calls, locks/unlocks `Stdout` per write, and triggers dozens of 1 KiB `LineWriter` -> `WriteConsoleW` IPC flushes to ConPTY/WezTerm mid-frame.

3. **No Windows input batching & double-rendering on `KeyEventKind::Release` (`src/main.rs`)**
   - Windows ConPTY emits both `Press` and `Release` records for every keystroke (plus modifier-only records like `VK_SHIFT` and key bursts on paste/repeat).
   - The crossterm branch in `src/main.rs` reads only one event per loop iteration, and `KeyEventKind::Release` executes `continue`, running a full `poll_lsp_events()` + `editor.render()` + `surface.flush()` for every release event.
   - Additionally, `crossterm::event::poll(Duration::ZERO)` returns `false` early if the next queued Win32 record is an ignored modifier record (e.g. `VK_SHIFT`) even when real keystrokes are already queued behind it.

4. **Unconditional idle / spin re-rendering (`src/main.rs`)**
   - Even when no input arrived and no async event or timer fired (including 2ms polling while `cmp_lsp_pending` is in flight), the main loop unconditionally runs full `editor.render()` + `surface.flush()`.

5. **Secondary per-keystroke CPU hotspots (`vee-editor`)**
   - Measure again after fixes 1–4 and optimize any remaining multi-millisecond hotspot on the Insert/Normal keystroke path (e.g. `collect_buffer_source` word scanning, `detect_indent_unit`, etc.).

## Implementation Steps

1. **Short-circuit & cache LSP/Spell resolution (`vee-spell`, `vee-editor`)**
   - Add `vee_spell::has_any_installed_dictionary(search_dirs)` to stop at the first valid dictionary instead of parsing all installed directories.
   - Cache per-buffer resolved LSP servers, normalized buffer dir, resolved exe path, and spell dictionary availability on `Editor` (self-validating on `(file_path, language, workspace_root)` and explicitly invalidated/refreshed on config reload, buffer close, `:cd`, filetype change, spell install/uninstall, and `ensure_lsp_for_buffer` / `:lsp` commands).
   - Short-circuit `clients_for_buffer()`, `render()` LSP status lookup, and `notify_lsp_did_change()` when `lsp_clients` is empty (skipping `buf.text()` allocation).

2. **Single-write buffered direct-ANSI `Surface` flushing (`vee-ui`)**
   - Add a reusable `frame_buf: Vec<u8>` on `Surface`.
   - Emit ANSI escapes directly into `frame_buf` (combining Reset + FG + BG + attributes into one SGR sequence and fast ASCII/UTF-8 writes without per-cell `crossterm::queue!` or `std::fmt` overhead).
   - Perform exactly one `out.write_all(&self.frame_buf)` + `out.flush()` per frame.

3. **Windows event draining/batching & dirty-frame rendering (`src/main.rs`, `vee-editor`)**
   - Drain all queued crossterm events per frame (up to a bounded batch) using a Win32 `GetNumberOfConsoleInputEvents` check on `#[cfg(windows)]` so modifier-only records never stall draining.
   - Ignore `KeyEventKind::Release` inside the drain loop without marking the frame dirty, and coalesce queued `Event::Resize` events.
   - Return `bool` from `Editor::poll_lsp_events()` and add `Editor::has_due_render_timer()` so idle iterations skip `render()` and `flush()`.

4. **Profile & optimize any remaining Insert-mode hotspots**
   - Re-run Criterion benchmarks and real-config timings; optimize any remaining hotspot keeping keystroke-to-frame latency sub-millisecond.

5. **Test, benchmark against Helix (`hx`), install, and commit**
   - Add unit tests pinning short-circuit dictionary check, server cache invalidation, single-write `Surface` flushing, and Windows event batching/dirty-render behavior.
   - Run `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`.
   - Benchmark against `hx` (Helix) and Criterion, move completed item into `HISTORY.md`, run `cargo install --path .`, commit with coauthor trailer, and send notification.
