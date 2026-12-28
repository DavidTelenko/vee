# Fix Spell False Positives on Short-Part CamelCase Identifiers

## Problem
CamelCase/PascalCase identifiers whose individual sub-words are all filtered out (e.g. shorter than `min_word_length = 4`, short ALL-CAPS acronyms, or inline-ignored words) — such as `toDo` (`to` + `Do`), `spyOn` (`spy` + `On`), `apiKey` (`api` + `Key`), `useRef` (`use` + `Ref`), or `XMLId` (`XML` + `Id`) — produced a `TokenGroup` with `full: Some(...)` and `parts: []`.
Because `SpellEngine::check_document` checked `if group.parts.is_empty()` to decide whether to flag an unknown `full` token, these valid camelCase identifiers were falsely reported as spelling errors even though `cspell` ignores sub-words shorter than `minWordLength`.

## Plan
1. Add `pub was_split: bool` to `TokenGroup` in `crates/vee-spell/src/tokenizer.rs`.
2. Have `split_camel_case` return whether at least one camelCase/PascalCase boundary was encountered (regardless of whether the resulting sub-words were subsequently filtered out by `min_word_length`, ALL-CAPS acronym filtering, or inline-ignore directives).
3. Update `tokenize_document` to emit `parts` whenever `g.was_split` is true, and `full` only when `!g.was_split`.
4. Update `SpellEngine::check_document` in `crates/vee-spell/src/engine.rs` so that when `full` is `LookupResult::Unknown`, it only reports `full` as an issue if `!group.was_split && group.parts.is_empty()`. (Whole-word `Valid` and `Forbidden` checks still run first.)
5. Add unit and integration tests in `crates/vee-spell/tests/spell_tests.rs` covering `toDo`, `spyOn`, `apiKey`, `useRef`, `XMLId`, `flagWords` on `toDo`, and mixed short + misspelled parts like `spyOnwrd`.
