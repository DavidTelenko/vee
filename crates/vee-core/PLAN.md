# Plan: Prevent No-Op Edits / Case-Toggle (`~`) from Marking Buffer Modified

1. In `crates/vee-core/src/buffer.rs`: guard `Buffer::apply_transaction` so that if every `Change` in a `Transaction` replaces its range with identical text, no undo node is recorded, `version` is unchanged, and `dirty` remains unchanged.
2. In `crates/vee-editor/src/editor.rs`: in normal-mode `~` (toggle case), skip emitting changes when the toggled slice is identical to the original text, while still advancing the cursor (matching Neovim behavior) without marking the buffer dirty.
3. Add unit tests verifying no-op transactions and `~` on punctuation/digits leave `buf.dirty == false`.
