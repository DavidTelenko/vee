# Plan: Case Manipulation Motions (`u`, `U`, `~`, `gu`, `gU`, `g~`)

1. **Reusable case transformation helper in `crates/vee-core/src/motion.rs`**:
   - Add `#[derive(Debug, Clone, Copy, PartialEq, Eq)] pub enum CaseOp { Lower, Upper, Toggle }` with `label(self) -> &'static str`.
   - Add `pub fn transform_case(text: &str, op: CaseOp) -> String` with an ASCII fast path (`to_ascii_lowercase` / `to_ascii_uppercase`) and full Unicode fallback (`to_lowercase` / `to_uppercase`, preserving multi-char mappings like `ß` -> `SS`).
2. **Operator & Visual mode wiring in `crates/vee-editor`**:
   - Add `Operator::Case(motion::CaseOp)` to `Operator` in `crates/vee-editor/src/editor.rs`.
   - Wire Normal `Pending::G`:
     - `gu` -> `Pending::Operator { op: Operator::Case(CaseOp::Lower), op_count }`
     - `gU` -> `Pending::Operator { op: Operator::Case(CaseOp::Upper), op_count }`
     - `g~` -> `Pending::Operator { op: Operator::Case(CaseOp::Toggle), op_count }`
   - Wire doubled linewise forms in `handle_operator_motion`: `guu`, `gUU`, `g~~` (and `gu`+`j`/`k`/`G`/etc. via `apply_linewise_line_ranges`).
   - Wire Visual mode (`Visual`, `VisualLine`, `VisualBlock`, including multicursors) in `handle_visual_key`:
     - `u` -> `apply_visual_case(CaseOp::Lower)`
     - `U` -> `apply_visual_case(CaseOp::Upper)`
     - `~` -> `apply_visual_case(CaseOp::Toggle)`
   - Reuse `visual_selection_ranges` and a single shared `apply_case_ranges(&mut self, case_op: CaseOp, ranges: Vec<(usize, usize)>)` helper across charwise operators, linewise operators, and visual mode.
   - Guard non-modifiable buffers, skip recording empty transactions when text is unchanged (preserving clean buffer state), and reuse `motion::transform_case` in Normal `~`.
   - Update `crates/vee-editor/src/which_key.rs` with `gu`, `gU`, `g~` labels.
3. **Tests & Benchmark**:
   - Unit tests in `crates/vee-core/src/motion.rs` for `transform_case` (ASCII, Unicode/Cyrillic/`ß`, mixed/digits).
   - E2E tests in `crates/vee-editor/src/editor.rs` for:
     - Visual char, VisualLine, VisualBlock, and multicursor `u`, `U`, `~`
     - Normal `guw`, `guiw`, `guu`, `2guu`, `gUw`, `gUU`, `g~w`, `g~~`, `~` / `3~`
     - No-op case transforms do not mark buffer dirty
     - Undo reverses case transforms cleanly
   - Benchmark `transform_case` in `crates/vee-core/benches/core_bench.rs`.
4. **Update `TODO.md`** to check off the item and commit.
