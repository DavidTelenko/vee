# Plan: Improve Undotree UI (Linear History + True Branching Only)

1. `crates/vee-core/src/undotree.rs`:
   - Refactor `UndoTree::render_tree` / `render_subtree` so single-child chains render linearly at the same column (`● #id ...`) without adding branch connectors or staircase indentation.
   - Only emit branch connectors (`├─●` / `└─●`) and branch continuation prefixes (`│ ` / `  `) when a node actually has multiple children (`children.len() > 1`), keeping linear chains inside each branch vertical as well.
   - Add unit tests verifying linear history stays unindented (no `├─`/`└─`) and branching history shows branch connectors only at fork points.
2. `crates/vee-editor/src/editor.rs`:
   - In `open_undotree`, place the cursor on the line matching the target buffer's current undo node.
