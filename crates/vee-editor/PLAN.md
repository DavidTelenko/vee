# Plan: Remove `G<commands>` in Favor of `Git <command>`

1. Update `execute_fugitive_ex_command` in `crates/vee-editor/src/fugitive.rs` to dispatch only `:Git` / `:Git!` and remove all `:G` / `:G<command>` aliases (`:G`, `:Gstatus`, `:Gwrite`, `:Gw`, `:Gwq`, `:Gread`, `:Gr`, `:Gedit`, `:Ge`, `:Gsplit`, `:Gvsplit`, `:Gtabedit`, `:Gpedit`, `:Gdrop`, `:GMove`, `:GRename`, `:GDelete`, `:GRemove`, `:GUnlink`, `:Gblame`, `:Gclog`, `:Gllog`, `:Glog`, `:Ggrep`, `:Glgrep`, `:Gdiff`, `:Gdiffsplit`, `:Gvdiffsplit`, `:Gvdiff`, `:Ghdiffsplit`, `:Gsdiff`, `:Gcd`, `:Glcd`, `:GBrowse`, `:Gcommit`, `:Gpush`, `:Gpull`, `:Gfetch`, `:Gmerge`, `:Grebase`, `:Grevert`).
2. Route all Fugitive buffer-aware operations through `execute_git_subcommand` (`:Git write`, `:Git read`, `:Git edit`, `:Git move`, `:Git rename`, `:Git delete`, `:Git cd`, `:Git browse`, plus existing `status`, `diff`, `blame`, `commit`, `show`, `log`, `grep`, `push`, and generic git passthrough).
3. Update `EX_COMMANDS`, `strip_git_cmd_prefix`, path completion, `STANDARD_GIT_SUBCOMMANDS` (in `crates/vee-git/src/ops.rs`), and `show_fugitive_help` to expose only `:Git <command>`.
4. Update internal keybindings (`ToggleGitDiff`, `GitBlameFile`) in `crates/vee-editor/src/editor.rs` from `Gdiff`/`Gblame` to `Git diff`/`Git blame`.
5. Update E2E tests to exercise `:Git <command>` and verify removed `G<command>` commands are rejected and absent from completions.
6. Run workspace tests and Helix benchmark, then commit with co-author.
