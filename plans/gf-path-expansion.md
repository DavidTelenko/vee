# Plan: Expand File Paths for `gf` Motion (and `open_path`)

1. **Shared path & env-var expansion (`crates/vee-editor/src/config.rs`)**:
   - Enhance `expand_env_vars` / `expand_path_vars` so:
     - `%VAR%` performs exact env lookup first and falls back to ASCII case-insensitive lookup on non-Windows (matching Windows env var semantics).
     - `expand_path_vars` expands leading `~`, then `%VAR%`/`$VAR`/`${VAR}`, and re-runs `expand_tilde` if an env var expanded to a `~`-prefixed path.
     - Unset or empty env vars remain verbatim.

2. **Path extraction & `:line[:col]` parsing (`crates/vee-editor/src/editor.rs`)**:
   - Add pure helper functions (easy to unit-test and benchmark):
     - `extract_gf_candidates(line: &str, col: usize) -> Vec<String>`:
       - Detects balanced quoted spans (`"..."`, `'...'`, `` `...` ``) containing `col` (ignoring apostrophes inside words like `don't`), supporting paths with spaces.
       - Scans unquoted path tokens including `\`, `%`, `$`, `{`, `}`, `:` (for Windows drive letters `C:\...` and `:line[:col]`), `+`, `@`, `#`, `/`, `.`, `_`, `-`, `~`, trimming unmatched outer `{`/`}` and trailing punctuation (`:`).
       - Orders candidates so quoted paths with spaces are tried first on disk while prose strings containing a path still resolve the unquoted token under cursor.
     - `split_path_and_location(raw: &str) -> (&str, Option<(usize, Option<usize>)>)`:
       - Parses optional trailing `:line` or `:line:col` (1-based -> 0-based) without misparsing Windows drive letters (`C:\...`).
     - `resolve_existing_gf_path(expanded: &Path, base: &Path, workspace_root: &Path) -> Option<PathBuf>`:
       - Checks absolute paths directly, then `base.join(expanded)`, then `workspace_root.join(expanded)`, with a non-Windows fallback normalizing `\` -> `/` when a Windows-style path (`~\...`, `%VAR%\...`) doesn't exist verbatim.

3. **Wire `open_path`, Normal/Visual `gf`, `:line[:col]` jump, and `fff` fallback (`crates/vee-editor/src/editor.rs`)**:
   - In `Editor::open_path`: expand `~`, `%VAR%`, `$VAR`, `${VAR}` via `config::expand_path_vars` (skipping expansion on the fast path when an absolute path already exists on disk), so `:e` / `:edit` / `:sp` / `:vsp` / CLI paths automatically benefit.
   - Add `pending_location: Option<(usize, Option<usize>)>` to `FinderSession` so confirming a `FindFiles` result opened via `gf` jumps to the parsed `:line[:col]`.
   - Update `Editor::open_file_under_cursor`:
     - Support Visual / VisualLine / VisualBlock modes (using the selection text, collapsing selection, returning to Normal mode).
     - Wire `KeyCode::Char('f')` under Visual `Pending::G`.
     - Expand and resolve candidate paths on disk (trying exact path before stripping `:line[:col]`), opening files or directories (in `oil`) and jumping to `(line, col)` when present.
     - When no candidate exists on disk, fall back to `self.fff` (`find_files`): open immediately on a single match (with `:line[:col]` jump), open `FindFiles` picker pre-filtered with the query on multiple matches, or report `"File not found: <expanded>"` (plus `(from <raw>)` when expansion changed the string) when zero matches exist.

4. **Tests & Benchmarks**:
   - Add unit tests in `crates/vee-editor/src/config.rs` and `crates/vee-editor/src/editor.rs` covering `~`, `%VAR%` (including case-insensitive), `$VAR`, `${VAR}`, unset vars, quoted paths with spaces, prose strings containing paths, Windows drive letters, `:line` / `:line:col` suffixes, and unmatched braces.
   - Add E2E tests in `crates/vee-editor/src/editor.rs` pinning Normal `gf`, Visual `gf`, `:e` expansion, directory-to-oil opening, `:line:col` jump, `fff` fallback (unique auto-open + multi-match picker), and `"File not found"` status messages.
   - Run `cargo test --workspace` and `./scripts/bench-vs-helix.sh`.
   - Move completed item from `TODO.md` to `HISTORY.md`, commit with co-author trailer, and send `notify-send`.
