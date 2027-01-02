# History

## Platform health

- [x] fix: build takes a lot of time on 315/317 (fff-search)
- [x] chore: ensure git pre-commit hook is used.
- [x] feat: refactor HISTORY to match new topic based separation, don't worry about the order, we're still in alpha.
- [x] feat: implement log collection for all plugins and core editor. Store logs `~/.local/share/vee` and standard location equivalent for win32. Add config option for log verbosity and in my personal config set log level to `WARNING`. Every message that prints to popup definitely needs to be logged, any error or unexpected thing covered in code branches should be logged in appropriate place.
- [x] feat: Add image rendering support. This should be a separate nifty crate vee-image. This feature should be implemented only for terminals that support image rendering (e.g ghostty, kitty). Implement image file opening from oil or fuzzy finder.
- [x] chore(config): clean up and actualize `examples/config/` into a self-contained drop-in user config synced with code defaults, removing all personal Neovim/Mason paths, local references, and custom git aliases.
- [x] chore(config): rename `languages` key to `ensure_installed` in `[treesitter]` and `[spell]` and remove obvious/redundant comments from `examples/config/` and local `~/.config/vee/` configs.
- [x] chore(config): remove alpha backwards-compatibility aliases and unused forwarding shims (`languages` serde aliases, `[keys.select]` alias, `"nvim_lsp"` cmp source alias, `ensure_starter_spell_dictionaries`).
- [x] refactor(editor): split monolithic `editor.rs` (~32k lines) into cohesive modular architecture under `crates/vee-editor/src/editor/` (20 domain submodules + 8 thematic test modules, all under 2k lines).
- [x] refactor(core): eliminate all hardcoded keybindings from editor source code (`normal.rs`, `visual.rs`, `insert.rs`, `special_buffer.rs`, `keymap.rs`, `which_key.rs`), replace `examples/config/` with bundled `defaults/` config as the single source of truth, and make `which-key` automatically discover actual configured keys and groups from the resolved keymap tries.
- [x] refactor: clean repository code across all workspace crates — eliminate duplication (`merge_toml_tables`), dead code (`set_status_warn`, stale `crates/vee-oil/PLAN.md`), fix cross-platform Windows drive path resolution in `quickfix.rs`, introduce `IncompleteSequence` and type aliases, and resolve all Clippy warnings (`cargo clippy --workspace --all-targets -- -D warnings`).
- [x] docs: add `README.md` (with GitHub Actions CI status badge) and MIT `LICENSE`.
- [x] chore: remove all hardcoded personal paths and user Neovim/Mason directory probes from tests, benchmarks, rustdoc comments, and `scripts/format.sh`, pinning the invariant with a workspace regression test.
- [x] perf(windows,ui,lsp): optimize input latency on Windows (WezTerm/ConPTY) by caching per-buffer LSP/spell server resolution and short-circuiting dictionary presence checks (`has_any_installed_dictionary`), batch-buffering `Surface` frames into a single atomic direct-ANSI `write_all` + `flush`, draining/batching queued Win32 console events while skipping `KeyEventKind::Release` and idle renders, zero-allocating `cmp` buffer word scanning, and avoiding redundant `buf.text()`/`serde_json::Value` allocations in `didChange` (Criterion 5k-line insert+render: 30.86 ms -> 589 µs, 52.3x faster; Windows ConPTY single-keystroke echo: 83–135 ms -> 15.3 ms, 40-char burst: >5s timeout -> 205 ms; 3.5x faster startup than Helix on 10k/50k files).
- [x] fix(scripts): resolve Windows `.exe`/`.cmd`/`.bat` shims on `PATH` in `scripts/format.sh` (keeping POSIX `sh` compatibility and unchanged Unix behavior) so pre-commit hooks find shims like Mason's `taplo.cmd`, pinned with cross-platform integration tests in `tests/git_format_hook.rs`.

## Core

- [x] All buffers should follow same logic if they open you can press alt+o to get to the previous one, so maintain a history for all of them and let switch between all of them like this - remember the first rule "Everything is a buffer"
- [x] Implement window splits. Use same keybindings as in my config and default vim keys. Open undotree in vertical split on the left, open git fugitive window on top split.
- [x] Implement system clipboard and add it as an option to config.toml. In my config set to use system clipboard so I can `p` from and `y` to it right away.
- [x] Preserve history (compress if possible).
- [x] Add restart command.
- [x] Live config reload does not seem to properly reinitialize editor. Same can be said about :restart.
- [x] Add ability to run terminal commands with `!<command>` command.
- [x] Add support for direct keycode inputs instead of char based. The idea is to be able to use editor on any language layout and never have to map keys from one language to another. For commands just interpret the keycode and use whatever english letter would've been.
- [x] when in non-english keyboard layout, echo english keys by keycode in the command line
- [x] fix: Don't let user close the editor before modified buffers are saved.
- [x] feat: Add auto-save option, add configuration for it.
- [x] feat: Add ability to delete (close) buffer (`:bd`).
- [x] feat: add ability to set filetype (vim's `set ft=`) to a file.
- [x] feat: Implement `:wa` (write all) command. If lsp or user changed a lot of files we need to be able to save all of them.
- [x] feat: when `:<command>` does not exist, notify user about it.
- [x] fix: In foot terminal the cursor in normal mode is invisible.
- [x] refactor: remove capitalized and multiword commands (e.g LspInfo), every command should follow (<command> or <category> <command> or if applicable <category> <command> <subcommand...>)
- [x] feat(core): support passing multiple file/directory CLI arguments (rooting workspace at a passed directory) and piping stdin (`cmd | vee` or `vee -`) with `/dev/tty` reattachment; piped buffers don't require saving by default, and `--require-save` marks them dirty and notifies the user.
- [x] feat(core): add `:cd` (`:chdir`) command to change current working directory (supporting relative/absolute paths, `~`, `$VAR`, `..`, `-`, `%:h`, and spaces) with directory autocomplete unified through the editor's `cmp` `"path"` completion source and automatic `zoxide add -- <dir>` score bumping when zoxide is installed.
- [x] feat(core): handle `.env` files (`.env`, `.env.*`, `.env-*`, `.env_*`, `*.env`, `.envrc`, `.envrc.*`, `*.envrc`, plus `env`/`dotenv` filetype aliases) as `sh` (`bash`) with identical Tree-sitter highlighting, `#` commenting, and `shellscript` LSP language ID while preserving explicit non-shell extensions such as `.env.json`/`.env.yaml`/`.env.toml`/`.env.d.ts`.
- [x] fix(core,oil,windows): centralize Windows-to-Linux path normalization (`\\?\` / `\\?\UNC\` verbatim prefix stripping, `\` -> `/` separator replacement, ASCII drive-letter casing, lexical normalization, and native OS output conversion) in `vee_core::path` at entry/output boundaries across all workspace crates, eliminating scattered Windows workarounds and fixing Oil CWD display on Windows (`oil://\\?\C:\...` -> `oil://.`).

## Editor

- [x] Newline in the end of the file seems to be displayed incorrectly, it's absent, however is still displayed.
- [x] When lines are wrapped, let hjkl navigate in wrapped lines as if I go to the next wrapped line, not to the next real line.
- [x] Add support to show invisible symbols replicate, my config, and add toml config for symbols.
- [x] Add option to clear empty symbols at the end of the line (configurable).
- [x] Add highlight on yank (configurable).
- [x] Display search results as you type not only on enter.
- [x] Add option to hide command line and when `:` is pressed just replace lualine.
- [x] After dap (delete around paragraph) the cursor is invisible sometimes.
- [x] In zen mode hide invisible symbol highlight. Show only when it's off.
- [x] Fix jk movement the cursor must stay in the same column instead of resetting to 0.
- [x] Count motion action is broken. It does not work properly for all actions for example I cannot `10p` to paste 10 times.
- [x] fix hide_cmdline, it does not seem to work.
- [x] Implement `J` action from base vim.
- [x] Ensure that wrapped content is always a full word when possible, don't split in the middle of the word.
- [x] Implement proper format on save and provide configuration for formatters per language similar to how lsp right now is configured.
- [x] Optimize formatting logic, let buffer be response while formatting is happening.
- [x] Implement case insensitive and regex search.
- [x] Add command autocompletion.
- [x] Sometimes text from buffers lingers (one semi color). It's rare.
- [x] Add delay for : command completions.
- [x] editor: Last line in file displays ~ even though there's text.
- [x] multicursor: Implement multicursor motion - g^A. When on line with number each next line gets incremented by one.
- [x] ctrl + backspace should remove only characters on one line
- [x] Add > and < motions.
- [x] When window is not focused show cursor as empty square, same as nvim.
- [x] Make `o` motion adhere to same rules as enter in insert mode (insert same "tab" space heuristically)
- [x] fix: Implement W12: Warning: File "<file>" has changed and the buffer was changed in Vim as well See ":help W12" for more info.
- [x] fix: In markdown when I press enter after `:` it should not add tab.
- [x] feat: Ensure backspace in insert mode removes the whole block of spaces if they're treated as "tab".
- [x] feat: Add `]o` and `[o` motions, to add empty line below the current line from normal mode.
- [x] feat: Add extended command mode, when you press `q:` it opens new split buffer below where you can enter your command using the full force of motions, then run it by saving the buffer.
- [x] feat: Add simple navigation in regular command buffer similar to insert mode navigation.
- [x] feat: undo is really cumbersome, every time I enter one letter it is a single operation, so to undo an insert operation I need to hold undo keybind for every letter entered. I think better approach would be to follow neovim's example and record each insert operation as single "get-in" "get-out" cycle, please review nvim's `:help` to get more info about it.
- [x] feat: add `zz` motion and add option to center when scrolling with `half_page_up` / `half_page_down`
- [x] feat: add `gcc` motion to comment current line
- [x] feat: Instead of ]o use ]space, for motion that inserts space below
- [x] feat: Add ^w support for insert buffer.
- [x] feat: Add subword visual motions (vis, vas)
- [x] feat: Add highlight to regex find and replace (%s/foo/bar).
- [x] feat: Add `M` motion for multicursor in visual mode. When pressed it asks for regex and then adds multicursor on each occurrence that matched an expression.
- [x] feat: Implement case manipulation motions `u` lowercase `U` uppercase and `~` switch case.
- [x] feat: expand file paths for `gf` motion. When there's `~` symbol it should expand to home directory, same for windows env var interpolation.
- [x] fix: ^o and ^i does not properly jump to previous jump location (for example when I got to definition of some variable when I press ^o I don't land to the place from where I jumped). Implement proper jump stack for this, so we have a buffer stack iterable with ^o/i and jump stack iterable with alt+o/i, jump stack should span multiple buffers where necessary.
- [x] fix: `vat` and `vit` (tag motions) does not seem to work. grill-me
- [x] feat: implement `:<number>` command which goes to the line number `<number>`.
- [x] feat: implement `:sort` command.
- [x] feat: ensure `:sort` and `:s` work in visual mode. grill-me.
- [x] feat: implement autotag feature toggle-able in settings, when it's active it'll automatically close tags for me in languages with tags (html, xml, svg, tsx, jsx).
- [x] fix: when the buffer has overflowing lines alt+u and alt+d scroll past them normally and we can get to the end of the file, j k on the other hand cannot get to the end of the file, we just scroll invisibly in the end and only cursor position index in lualine updates.
- [x] feat(editor): implement `=` motion (same as in neovim).
- [x] feat(editor): implement `gx` action which opens url under cursor. If run on a file this motion should open it as `start` command does. If run on path of a directory it should open default file explorer (just as `start`).
- [x] feat(editor): implement folds (`z=`), fold based on indentation / paragraph level (markdown).
- [x] feat(editor): implement `:new` command which creates new empty buffer.
- [x] feat(editor): add squiggly line highlighting for errors, warnings and suggestions (same as in neovim).
- [x] fix(editor): after creating file with `:new` and saving with `:w <filename>` I cannot get back to oil parent directory from that file until I close an editor or enter into another buffer through fuzzy finder.
- [x] fix(editor): When folding ensure that treesitter and vertical scrolling motions (j k alt+u alt+d) work properly and never jump around.
- [x] feat(editor): unfold hidden folded lines automatically when searching (`/`, `?`, `n`, `N`, `*`, `#`).
- [x] fix(editor): when an open file is moved or deleted, `Alt+o` and oil parent navigation open the file's new parent directory (if moved) or workspace `pwd` (if deleted) instead of getting stuck in the dead buffer.
- [x] fix(editor): treat closed folds as atomic single lines for `o`, `O`, `]space`, `[space`, `dd`, `yy`, `cc`, `p`, `P`, `>>`, `<<`, `gcc`, `V` visual line selection, and operator motions, while automatically shifting/pruning `folded_ranges` on buffer transactions.
- [x] feat(editor): implement toggle all folds (`fold_toggle_all`, bound to `zA` and `zi` in default Normal and Visual keymaps).
- [x] fix(editor): contain rendered images strictly to vee buffers (never bleeding across tmux tabs/panes or Ghostty/Kitty tabs) via Kitty Unicode Placeholders (`U=1` + `U+10EEEE` integrated into `Surface`), PID-namespaced 24-bit image IDs, scoped per-instance `d=I` cleanup, and classic-mode `FocusLost` hiding.
- [x] feat(editor): implement Zed-inspired linked buffers (`BufferKind::Linked`) opened from quickfix (`<leader>Qb`, `g<CR>` in quickfix, `:quickfix link` / `:qf link` / `:linked`) with exhaustive fuzzy finder-to-quickfix collection (`<C-q>`), protected full-width Zed-style file header banners, per-file local line numbers and Tree-sitter syntax highlighting, per-file folding (`za`/`zM`/`zR`), section navigation (`]]`/`[[`) and standalone file opening (`<CR>`), bidirectional live sync with open buffers, and multi-file persistence (`:w`/`:wa`) preserving LF/CRLF and trailing newlines.
- [x] feat(editor): drive linked buffers directly from quickfix as the single source of truth via `:qf add`/`remove[!]`/`clear[!]` (`<leader>Qa`/`<leader>Qr`), automatically syncing additions/removals/imports/exports into the open linked buffer while preserving unsaved edits and folds and enabling linked buffer serialization for free.
- [x] feat(editor): display dual `<linked>:<current>:<position>` cursor location in linked buffer statuslines and add `:set linkednumber` (`:set lnu`) and `:set linkedrelativenumber` (`:set lrnu`) options (plus `no*`/`!` variants, `:set` completions, and `[editor]` config keys) for whole-buffer absolute and relative line numbering in linked buffers.
- [x] feat(editor): preserve visual selection highlighting while in Ex command mode whenever the command line uses visual-mark ranges (`'<,'>`, `'<+1,'>-1`, `'<`, etc.), keeping exact charwise/linewise/block/multicursor selection highlights alongside live substitute match previews, clearing cleanly when the range is removed or Ex mode exits, and supporting history recall after buffer edits via linewise fallback.
- [x] feat(editor): support Vim visual search motions (`/`, `?`, `n`, `N`) in Visual (`v`), Visual-Line (`V`), and Visual-Block (`<C-v>`) modes, preserving live visual selection highlighting while typing, extending/adjusting the selection head on `<Enter>`/`n`/`N` while staying in the active visual mode (with counts and fold auto-unfolding), and restoring the original visual selection and folds on `<Esc>` or empty `<BS>`.
- [x] feat(editor): render live inline `:s` replacement previews directly inside highlighted buffer words (like Neovim `inccommand=nosplit`) with regex capture group backreference expansion (`\1`/`$1`), deletion preview (`:%s/pat//`), zero-width anchor preview, wrapping/scrolling support, and clean restoration on `<Esc>`.
- [x] feat(editor): render Neovim-matching Nerd Font diagnostic devicons (`󰅚`, `󰀪`, `󰋽`, `󰌶`, with ASCII fallback when `nerd_font = false`) in the sign column via shared `vee_ui::diagnostic_sign_icon`.
- [x] feat(editor): implement platform-level `<count><motion>` architecture via compiler-enforced `CountPolicy` (`Native`, `Repeat`, `PreserveForPending`, `Discard`) on every `KeyAction` and `FugitiveAction`, centralized count lifecycle & no-leak invariants in `run_key_action`, Vim post-prefix counts (`<C-w>3+`, `2<C-w>3+`) alongside pre-prefix counts (`3<C-w>+`, `3<A-o>`, `3<C-o>`, `3]d`, `3u`, `3<C-r>`, `3*`, `2<A-d>`, `3$`, `3"ap`, macro `Sequence`), and comprehensive E2E coverage.
- [x] feat(editor): add live `<count>` visual indicator (`"count"` lualine component displaying bold `{n}×` across pre-count, operator count, and `<C-w>` post-prefix count, plus fallback statusline support) and enable it in `section_x` in bundled defaults and local config.
- [x] perf(editor): optimize really large single-line files by treating giant lines as virtual multi-line buffers for rendering and highlighting via zero-allocation O(1) `LineWrapLayout::VirtualFixed` wrapping/navigation (`vee-core`), windowed viewport virtual-buffer Tree-sitter parsing/highlighting (`GIANT_LINE_SYNTAX_THRESHOLD` + `visible_viewport_byte_range` + span clamping + predicate length short-circuit in `vee-syntax`/`vee-editor`), O(viewport) wrapped/unwrapped rendering & O(log H) highlight seek (`vee-ui`), and 256 KiB per-keystroke git-signs guard, verified with Criterion benchmarks (~1.5 µs virtual `j`/`k`, ~89 µs wrapped / ~36 µs nowrap render, ~150 µs E2E `j`/`k`+render, ~1.86 ms E2E live-highlighted insert+render on 1 MiB single-line JSON vs multi-minute stall before) and `bench-vs-helix.sh`.
- [x] feat(editor): implement svg preview via command `:svg preview`, which renders image and shows in temporary buffer (alt+o/i works normally).
- [x] feat(editor): show active search result count (`<curr>/<total>`) in lualine (`"searchcount"` component in `section_x` and fallback statusline) and keep search matches highlighted in the buffer after confirming a search (`/`/`?`/`*`/`#`/`n`/`N`) with O(1)-cached matches and O(log M) viewport slicing, plus `:nosh` / `:nosearch` commands (with Ex autocomplete) to clear search results/highlights/lualine indicator and pop search-pushed entries from `jumplist` without moving the cursor.
- [x] style(ui,editor): restyle search highlight background to a calm slate-teal tint (`#263c42` in gruvbox, `#23434e` in default, and `diag_info.fg` 28% alpha-blended fallback), add `[editor] hlsearch` config option defaulting to `false` (plus `:set hlsearch`/`nohlsearch`/`hls`/`nohls`/`hlsearch!`/`hls!` and completions) so persistent search highlighting is off by default while keeping live incsearch highlights and lualine `<curr>/<total>`, and rename `:nosh` / `:nosearch` to Neovim-standard `:nohl` / `:nohighlight` (with `:noh` / `:nohlsearch` aliases and Ex completions).

## LSP

- [x] Implement lsp configuration in config.toml. Let user provide the path to lsp binary. In my case piggy back off of mason plugin.
- [x] Report errors over git status in sign column. Also make sure signs and code have at least one empty column between (currently I think it's enough to left align all signs).
- [x] Fix error reporting for lsp, when I save the file and the error is fixed it should not continue reporting it.
- [x] Implement special type of popups "on cursor". For example preview hunk, and LSP hover should be displayed on cursor and if I move it the buffer should be gone. Also add syntax highlighting for lsp hover. If I press `K` binding twice it should get inside the lsp hover buffer so I can use regular vim motions to navigate.
- [x] Measure performance of LSP hover, optimize to tens of millisecond / nanosecond response times.
- [x] feat: implement refactor features for LSPs that support it, rename, extract, inline.
- [x] feat: Add action and keybinding for showing detailed error in floating popup (`<leader>e` in nvim).
- [x] feat(lsp): implement inline color preview via virtual text, handle `textDocument/documentColor` lsp feature. Make it toml configurable.
- [x] feat: For rename feature, change the input field to be buffer query not command one
- [x] fix: When rename buffer is focused the word `focused` is cut, make sure it can fit the prompt no matter what.
- [x] feat: let multiple lsp servers be configured and run at the same time.
- [x] feat: support `display_name` in `lsp.toml` and fix `:LspInfo` (`:lsp info`) to render a floating popup overlay.
- [x] fix(lsp): tsc does not work properly, ensure LSP works for all supported languages. The errors are not reported for tsc, and instead when I hit save with autoformat and blatant issue it reformats the whole file incorrectly.
- [x] feat(lsp): add `:lsp restart <lsp>`, `:lsp stop <lsp>`, and `:lsp start <lsp>` with ex-command autocompletion for active/configured buffer LSP servers and manual-stop tracking.
- [x] feat(lsp): implement proper LSP 3.17 code action support — preserve verbatim per-server raw JSON diagnostics (fixing `tsc` integer diagnostic codes and `diagnostic.data` round-tripping), advertise full `codeAction` capabilities with dynamic `client/registerCapability`/`unregisterCapability` support and `triggerKind: Invoked`, refresh stale pull diagnostics before querying code actions concurrently across attached servers, add client-side `only` kind filtering, `disabled` guards, safe `codeAction/resolve` (never resolving raw `Command` items), ordered `WorkspaceEdit` `documentChanges` + `paths_match` + EOF handling, `VisualLine` full-line selection, scrollable server-attributed code action menu, `:lsp action [kind...]` with `codeActionKinds` completion, and `lsp_source_action` (`<leader>cs`) / `lsp_organize_imports`.

## Treesitter

- [x] Add treesitter queries as submodule from nvim-treesitter. https://github.com/nvim-treesitter/nvim-treesitter/tree/main/runtime/queries.
- [x] Treesitter highlights is not complete, in neovim it's way better (way more colors).
- [x] Remove current treesitter hand maintained queries and use nvim-treesitter queries. Compile parsers and use them. I want support for all languages that are supported in my neovim config. Add config entry for treesitter languages.
- [x] Not all highlights for markdown seem to work.
- [x] fix: `gm` motion can match a matching character inside string, ensure that we can leverage treesitter for such use cases (e.g when I select `{` on the last line of the editor.rs, it jumps to string `}`)
- [x] feat(treesitter): implement treesitter text objects: `daf` (delete around function), `dif` (delete inside function), `dsf` (delete surround function), and others from my config (please see treesitter setup for neovim).
- [x] feat(treesitter,spell): change `languages` in `treesitter.toml` and `spell.toml` from an allowlist to an auto-install list (auto-install missing configured parsers/dictionaries in the background on startup while still using any installed parser/dictionary not listed), document the semantics in example and personal configs, and sync personal configs with Neovim's treesitter languages.

## Completions

- [x] cmp: Implement support for inline code completions replicate https://github.com/hrsh7th/nvim-cmp plugin. Implement similar completion source based config. There should be built-in sources - lsp, paths (real path completions), local buffer words. Sources should be ranked based on buffer the completion is currently showed in and where it is relevant.
- [x] cmp: add colorization, set type of suggestion before the suggestion not after (<type> <suggestion>), add icons, each lsp entity should get it's own and other "sources" should get it too. Review how nvim-cmp works.
- [x] cmp: change the behavior of selection, if on cmp completion window I press <arrow-down> it should insert the completion i land on right away, if I press tab it should insert first completion.
- [x] feat(cmp): add visible scrollbar for completions. Use thicker ASCII table symbol and color it differently for highlight. Ensure it appears when results does not fit the completion popup.
- [x] fix(cmp,lsp): honor LSP `CompletionItem.textEdit` (both `TextEdit` and `InsertReplaceEdit`), `CompletionList.itemDefaults.editRange`/`textEditText`, `filterText`, `additionalTextEdits`, and UTF-16 completion columns so TypeScript optional-chaining completions replace `.` cleanly (`<value>?.<field>` instead of `<value>.?.<field>`) and mixed-range `<Down>`/`<Up>` cycling and `<C-e>` abort remain lossless.

## Fuzzy finder

- [x] In finder results display filenames with devicons. Also modify "pointer symbol" to neat circle.
- [x] Display finder results bottom to top (configurable).
- [x] Show git status in finder results.
- [x] Hide line numbers in finder results (configurable).
- [x] feat: Ensure that search by buffer aligns icons and numbers properly.
- [x] fix: fuzzy finder in large (e.g `~`) directories freak out (that does not happen in nvim). It shows mojibake (don't try to preview binaries) and loads really slow.
- [x] feat: remove the hard limitation of `~` and `/` directories for fuzzy finder. It works fine if optimized.
- [x] fix(fuzzy finder): enable terminal bracketed paste (`EnableBracketedPaste` / `\x1b[200~...\x1b[201~`) and `Editor::handle_paste` so pasting into the fuzzy finder (and command/insert modes) inserts atomically in one step instead of character by character.
- [x] perf(fuzzy finder): decouple `FindFiles` / `LiveGrep` prompt input from search execution with 35ms debouncing and non-blocking background search threads (with generation cancellation and immediate flush on `<Enter>` / `<C-q>`).
- [x] feat(fuzzy finder): auto-detect `zoxide` on `PATH` and automatically register `<leader>sz` (discoverable via `which-key`, plus `:finder zoxide`) to fuzzy-find all zoxide directories with live directory previews, multi-token/frecency ranking, and directory switching (`workspace_root`, git, `fff`, process cwd, and background `zoxide add`).
- [x] feat(fuzzy): add cursor-aware single-line prompt navigation and editing to the fuzzy finder matching command entry (`<Left>`/`<Right>`, `<Home>`/`<End>`, `<C-a>`/`<C-e>`, `<C-Left>`/`<C-Right>`, `<A-h>`/`<A-l>`/`<A-b>`/`<A-w>`/`<A-Left>`/`<A-Right>`, `<A-j>`/`<A-k>`, mid-line insertion/paste, `<Backspace>`/`<Delete>`, `<C-w>`/`<C-h>`/`<C-BS>`/`<A-BS>`, `<C-d>`, `<C-u>`) via a shared `LineInputMut` abstraction, with rendered terminal cursor positioning and horizontal overflow scrolling.

## Statusline

- [x] fix(lualine): trim long filenames to ensure that all the widgets are visible at all times.

## Git integration

- [x] Ensure that fugitive buffer is reloaded after I push, also optimize the UX, benchmark the speed and add push indicator. When I open file from fugitive it should replace the buffer below, not add new one.
- [x] Add custom keybinding support for fugitive screen to run custom commands. Add templating system there, for example if I press `X` it should paste `Git reset <commit>^` into the command. Also implement the fugitive git command passthrough with auto-suggestions. I have custom aliases which I want to invoke from :Git, for example `:Git auto-commit` or `:Git stack`.
- [x] Assign git icon to fugitive buffer
- [x] Remove `G<commands>` commands, use only `Git <command>` commands.
- [x] feat(fugitive): when I hit enter on a diff it should open file (if it still exists) and move the cursor to line under cursor.
- [x] fugitive: `X` does not reset commit under cursor in fugitive view.
- [x] fugitive: discard file on `X` does not work. I think it collides with reset mapping in config.toml.
- [x] fix: If the buffer was closed, then git push of the file opened in buffer, git sign still lingers until I manually reload the buffer with `:w` or `:e`.
- [x] fix: When git status is "changed" on the last line of the file it shows `~` instead of git sign.
- [x] feat: Improve git signs, check my nvim config, instead of lines, use + - ~ symbols.
- [x] fugitive: After COMMIT_EDITMSG is closed and commit is successful delete this buffer.
- [x] fix: don't show gitsigns in gitignored directories/files.
- [x] feat(fugitive): when I peruse git diff (unstaged changes), I want to be able to visually select and stage the hunk.
- [x] feat(git,ui): render git diffs in GitHub style with target-language Tree-sitter syntax highlighting, `+`/`-` sign markers, full-width alpha-tinted addition/deletion/hunk backgrounds (`ui.diff.*` with automatic alpha-blending fallback), and intraline word-diff emphasis across `:git diff`, `:git status` inline hunks, `:git show`, `:git log -p`, `COMMIT_EDITMSG -v`, floating Git Hunk Preview, and `.diff`/`.patch` files.
- [x] feat(fugitive): align git conflict `Staged`/`Unstaged` handling with `vim-fugitive` — render unmerged conflict entries (`UU`, `AA`, `DD`, `AU`, `UA`, `DU`, `UD`) in both `Staged` (`X`) and `Unstaged` (`Y`) sections, fix `u`/`-` unstaging via `git reset -q -- <paths...>` (preventing `git rm --cached` index destruction on unmerged paths), use `git add -A --` for `Unstaged` staging and section guards matching `vim-fugitive`, fix `CountPolicy::Native` on count-consuming Fugitive actions so `2X` (`--ours`) and `3X` (`--theirs`) work including delete-side conflicts (`DU`/`UD`) and bare `X` guidance, guard combined `@@@` conflict hunks, open combined diffs on `dd` from `Staged`, and allow `cc` during `MERGE_HEAD`/`CHERRY_PICK_HEAD`/`REVERT_HEAD`.
- [x] fix(fugitive): route non-interactive commit/amend actions (`ce`, `cRe`, `cf`, `cs`) through `open_git_commit_buffer_with_opts` / `spawn_git_command` so pre-commit hook and git failures surface visibly in the bottom `GitOutput` split (even with `hide_cmdline = true`), avoid blocking the UI thread, and perform full post-commit refresh (`GitStatus`, `git_branch`, `git_signs`, and completion caches).

## Oil

- [x] Display folders with green gruvbox theme color (use theme colors for it).
- [x] Display hidden directories and hidden files in grey. (Similar to oil)
- [x] Implement oil support for symlinks `->` see reference implementation.
- [x] oil: Ensure that oil does not create any files, directories and symlinks that already exist and not tries to create duplicate files and reports it right away.
- [x] oil: Ensure that you cannot enter buffer of a file which is not yet created.
- [x] oil: When in multicursor or visual mode disable h and l as open close and fallback to default motions.
- [x] oil: Add built-in support for archive perusal and actions. We need to be able to open archive to look inside, unpack and archive.
- [x] oil: ensure that if the file that is being created has the same name you report the error on `:w` in the same window where file operations are displayed and abort the whole operation until the issue is resolved.
- [x] oil: Ensure that new file (copy or move target) is always highlighted as a "new" entry. I would suggest editing the icon style and similar style to what you did when creating new directory, grill-me.
- [x] fix: In oil buffer I cannot delete empty lines in insert mode with backspace.
- [x] fix(oil): when new file created in the cwd oil buffer is not updated even with `:e`.
- [x] fix: ensure that buffers of removed oil entries are removed as well, I should not be able to `alt+o` into the buffer of a dead directory or file.
- [x] fix: prevent oil going to the top from `/` (root). When I press `h` I don't want to land on the `.` after `/` is reached, I just want to stop at `/`.
- [x] feat(oil): enable `gx` for files in oil buffer, to open them with default `start`.
- [x] feat(oil): highlight broken/dangling symlinks (pointing to non-existent targets) in red (`theme.diag_error`) across icon, link name, and `-> target` in Oil buffers — reusing `fs::metadata` on directory load (`OilEntry::link_is_broken`), using a zero-allocation fast path for clean Oil buffers, checking unsaved/edited symlink targets live before `:w`, and reporting a clear non-existent target message on `<CR>`.

## Plugins & UI

- [x] Implement nvim-surround functionality, add keybindings configuration and follow my neovim configs to setup for me.
- [x] Add highlight for cs binding for nvim-surround implementation.
- [x] `hop` stopped working after nvim-surround was implemented I guess it's keybinding conflict.
- [x] Implement which key functionality, show guides for each key as they are typed https://github.com/folke/which-key.nvim/tree/main.
- [x] Improve undotree UI, right now it displays everything as new branch, it should display history linearly and only when there's a branch show it like this.
- [x] Add a small delay for which-key window to open.
- [x] Implement quick list (https://github.com/cbochs/grapple.nvim plugin). Save this list per branch, check out local plugin code before implementing.
- [x] hop: it offsets all symbols in the browser.
- [x] implement autopairs plugin like in neovim, add additional feature, when you press enter in brackets or in treesitter block context automatically insert relevant spacer (spaces or tabs depending on the current file formatting)

## Spell

- [x] feat(spell): implement simple cspell-like lsp server for vee. Piggyback off of cspell dictionaries, same exact mechanism as for treesitter (`:spell install/uninstall` with selection of languages right away) with ability to override the directory in config. Make this into it's own crate in the project `vee-spell`.
- [x] fix(spell): fall back to uncompressed `.trie`/`.txt` files when `.gz` returns 404 on `:spell install`, resolve uncompressed files in `cspell-ext.json` discovery, avoid partial installs on error, and fix fallback catalog names.
- [x] feat(spell): implement CSpell high-impact parity (JSONC support, whole-word-first lookup, built-in & language-aware noise filters, random-string heuristic, file-wide inline directives, `:spell install default` bundle) and `cspell.json` / `cspell-ext.json` config parity (`dictionaries` enable/disable, `ignorePaths`, `ignoreRegExpList`, `patterns`, `languageSettings`, `minWordLength`, default lockfile/minified skipping, and per-file problem caps).
- [x] fix(spell): next diagnostic does not correctly work, it skips words on the way forward and backward.
- [x] feat(spell,cmp): implement autocompletion target for spell checker with top N (configurable) words by default.
- [x] feat(spell): Install "starter-pack" default dictionaries when launching editor without it.
- [x] fix(spell): fall back to `cspell-tools.config.yaml` / `src/` word lists when installing dictionaries without committed `.txt.gz`/`.txt` artifacts (e.g. `filetypes`, `sql`).
- [x] feat(spell,ui): add `require_root_markers`, `root_markers`, and `always_enabled_filetypes` options to `[spell]`, and add Neovim-compatible `virtual_text` diagnostic options (`enabled`, `current_line`, `prefix`, `spacing`, `severity`, `source`) to `[editor.virtual_text]` / `[virtual_text]`.
- [x] fix(spell): rebind `z=` to trigger spelling suggestions for the word under cursor (even when already spelled correctly) via `vee-spell` LSP or cached local engine fallback, keeping `za` for fold toggling.
- [x] feat(spell): support all official CSpell config flavours (JSON/JSONC, YAML/YML, TOML, dot-variants, `cspell.config.*`, `.vscode/cspell.*`, `.config/cspell.*`, and `package.json`'s `"cspell"` section), load project `dictionaryDefinitions`/`customDictionaries` (honoring `addWords: true` and `noSuggest: true`), and update "add to dictionary" code actions to write to `addWords: true` project dictionaries and preserve native config formats.
- [x] fix(spell): prevent false-positive spell errors on camelCase/PascalCase identifiers whose sub-words are all shorter than `min_word_length` or filtered (e.g. `toDo`, `spyOn`, `apiKey`, `XMLId`).
- [x] feat(spell): implement CSpell `"import"` inheritance (recursive resolution with cycle detection, scalar overrides, anchored `ignorePaths` with `!` negation, `overrides`, `enableFiletypes`/`enabledFileTypes`/`enabledLanguageIds`), proper `ignoreWords` > `flagWords` > `words`/`userWords` accumulation and precedence, compound/non-alphabetic token matching (`bellsouth.net`, `uuidv4`, `amex-au`, inline `cspell:ignore-words`), dedicated CSpell config/custom-dict self-check skipping, and live LSP config hot-reload across sibling/nested roots via `didSave` and `workspace/didChangeWatchedFiles`.
- [x] feat(spell): support JS/TS CSpell config files (`cspell.config.js`, `.cspell.config.js`, `.cjs`, `.mjs`, `.ts`, `.cts`, `.mts`, and `.config/` variants) across discovery, bidirectional `"import"` chains, CJS/ESM/factory/async exports, native `RegExp`/`Set` serialization, `GlobDef` `ignorePaths`, `require()` local dependency watching + live LSP hot-reload, self-check exclusion, and read-only code-action protection (preserving `addWords: true` dictionaries without overwriting JS/TS configs).
