# Plan: Port `oil.nvim` Test Suite & Run Benchmarks

1. Create `crates/vee-oil/tests/oil_nvim_parity.rs` porting the Lua test suites from
   `/home/david/.local/share/nvim/lazy/oil.nvim/tests/`:
   - `parser_spec.lua`: all new/delete/rename/type-change/symlink/error/feat-rename-move tests.
   - `mutator_spec.lua`: action building, MOVE+CREATE ordering, move-loop resolution, parent/child
     dependency ordering, parent-into-self loop rejection, brace alternations, nested dedup.
   - `files_spec.lua` & `regression_spec.lua`: real-FS create/delete/move/copy, recursive dir copy,
     cross-dir move/copy with shared `OilCache`, multi-copy, cut+double-paste, hidden-file safety.
2. Run full workspace test suite (`cargo test --workspace`) to verify zero regressions.
3. Run Helix performance benchmark (per `AGENTS.md`).
4. Commit with co-author and send succinct `notify-send`.
