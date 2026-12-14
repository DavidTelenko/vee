# Phase 4: Diffsplit, Blame, History & `fugitive://` Object Browsing

## Goal
Complete `vim-fugitive` auxiliary buffer and object-browsing parity under the modern `:Git <subcommand>` surface (without reintroducing obsolete `:G<command>` aliases).

## Steps
1. **`:Git diffsplit` / `:Git vdiffsplit` / `:Git hdiffsplit` (`fugitive.rs`)**:
   - Resolve target object (default `:0:%`, fallback `HEAD:%`) via `resolve_fugitive_object` and open the `BufferKind::GitObject` side-by-side in a vertical (`diffsplit`/`vdiffsplit`) or horizontal (`hdiffsplit`) split alongside the current file.
2. **`:Git split` / `:Git vsplit` / `:Git wq` / `:Git mergetool` (`fugitive.rs`)**:
   - Add `:Git split <obj>` and `:Git vsplit <obj>` reusing `resolve_fugitive_object`.
   - Add `:Git wq [path]` (write + stage + close).
   - Add `:Git mergetool` to open conflicted worktree file alongside `:2:%` (ours) and `:3:%` (theirs) in a 3-way vertical split.
3. **`:Git blame` split & line sync (`fugitive.rs`)**:
   - Open `:Git blame` in a left vertical split alongside the blamed file and sync the blame cursor to the file's current line (while re-blaming via `-`/`~`/`P` updates the blame buffer in place preserving line).
4. **Tests (`tests/fugitive_aux.rs`)**:
   - Cover `:Git diffsplit`, `:Git hdiffsplit`, `:Git split HEAD:%`, `:Git blame` + `~` re-blame + `<CR>` show commit, `:Git log`, `:Git grep` jump, `:Git write`/`:Git wq`/`:Git read`, `:Git mergetool` 3-way conflict split, and verify obsolete `:G*` commands remain rejected.
