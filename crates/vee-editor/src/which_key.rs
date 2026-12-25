use vee_ui::{BorderStyle, WhichKeyItem, WhichKeyPopup, WhichKeyPreset};

use crate::editor::{Editor, Operator, Pending};

fn item(key: &str, desc: &str) -> WhichKeyItem {
    WhichKeyItem {
        key: key.to_string(),
        desc: desc.to_string(),
        is_group: false,
        icon: None,
    }
}

fn item_icon(key: &str, desc: &str, icon: &str) -> WhichKeyItem {
    WhichKeyItem {
        key: key.to_string(),
        desc: desc.to_string(),
        is_group: false,
        icon: Some(icon.to_string()),
    }
}

fn group(key: &str, name: &str) -> WhichKeyItem {
    WhichKeyItem {
        key: key.to_string(),
        desc: format!("+{name}"),
        is_group: true,
        icon: None,
    }
}

fn group_name_for_prefix(prefix: &str) -> Option<&'static str> {
    match prefix {
        "<leader>s" => Some("Search"),
        "<leader>g" => Some("Git"),
        "<leader>gD" => Some("Diffview"),
        "<leader>r" => Some("Refactor"),
        "<leader>f" => Some("File"),
        "<leader>c" => Some("Code"),
        "<leader>Q" => Some("Quickfix"),
        "<leader>d" => Some("Debug"),
        "<leader>w" => Some("Workspace"),
        "<leader>t" => Some("Terminal"),
        "g" => Some("Go to"),
        "gr" => Some("LSP defaults"),
        "<C-w>" => Some("Window"),
        "c" => Some("Fugitive Commit"),
        "cv" => Some("Fugitive Commit Verbose"),
        "cR" => Some("Fugitive Reset Author"),
        "cr" => Some("Fugitive Revert"),
        "cm" => Some("Fugitive Merge"),
        "cb" => Some("Fugitive Branch"),
        "co" => Some("Fugitive Checkout"),
        "cz" => Some("Fugitive Stash"),
        "p" => Some("Fugitive Push"),
        "r" => Some("Fugitive Rebase"),
        "d" => Some("Fugitive Diff"),
        "[" => Some("Prev"),
        "]" => Some("Next"),
        _ => None,
    }
}

impl Editor {
    /// Builds the active `which-key.nvim` popup guide for any in-progress key sequence,
    /// returning `None` when disabled, waiting for `delay_ms`, or no prefix is pending.
    pub fn active_which_key(&self) -> Option<WhichKeyPopup> {
        if !self.config.which_key.enabled || self.overlay.is_some() || self.hop.is_some() {
            return None;
        }
        if self.config.which_key.delay_ms > 0 {
            let since = self.pending_since?;
            if since.elapsed().as_millis() < u128::from(self.config.which_key.delay_ms) {
                return None;
            }
        }

        let preset = WhichKeyPreset::parse(&self.config.which_key.preset);
        let border = BorderStyle::parse(&self.config.which_key.border);
        let nerd = self.config.nerd_font;

        // 1. Layered keymap overlay prefix (user buffer-local -> special buffer -> user global)
        if !self.pending_custom_keys.is_empty() {
            let combos: Vec<_> = self.pending_custom_keys.iter().map(|(c, _)| *c).collect();
            let mut children = self.custom_keymap_children(&combos);
            if !children.is_empty() {
                let prefix_str: String = combos
                    .iter()
                    .map(|c| c.display_label(self.config.leader))
                    .collect();
                children
                    .sort_by_key(|(c, act)| (act.is_some(), c.display_label(self.config.leader)));
                let mut items: Vec<WhichKeyItem> = children
                    .into_iter()
                    .map(|(combo, act)| {
                        let key_lbl = combo.display_label(self.config.leader);
                        match act {
                            Some(a) => item(&key_lbl, &a.description()),
                            None => {
                                let full = format!("{prefix_str}{key_lbl}");
                                let name = group_name_for_prefix(&full).unwrap_or("group");
                                group(&key_lbl, name)
                            }
                        }
                    })
                    .collect();
                // Merge built-in prefix items when the custom trie shares a built-in prefix
                // (e.g. `<leader>`, `[`, `]`), letting custom/overlay entries win on collisions.
                let builtin_pending = match prefix_str.as_str() {
                    "<leader>" => Some(Pending::Leader),
                    "[" => Some(Pending::BracketPrev),
                    "]" => Some(Pending::BracketNext),
                    _ => None,
                };
                if let Some(bp) = builtin_pending
                    && let Some((_, builtin_items)) = self.builtin_which_key(&bp, nerd)
                {
                    for bi in builtin_items {
                        if !items.iter().any(|existing| existing.key == bi.key) {
                            items.push(bi);
                        }
                    }
                }
                let title = match group_name_for_prefix(&prefix_str) {
                    Some(g) => format!(" {prefix_str} · +{g} "),
                    None => format!(" {prefix_str} "),
                };
                return Some(WhichKeyPopup {
                    title,
                    items,
                    preset,
                    border,
                });
            }
        }

        // 2. Built-in `Pending` state guides (matches `which-key.lua` groups & icons)
        let (title, items) = self.builtin_which_key(&self.pending, nerd)?;

        Some(WhichKeyPopup {
            title,
            items,
            preset,
            border,
        })
    }

    fn builtin_which_key(
        &self,
        pending: &Pending,
        nerd: bool,
    ) -> Option<(String, Vec<WhichKeyItem>)> {
        let res: (String, Vec<WhichKeyItem>) = match pending {
            Pending::None => return None,
            Pending::Leader => {
                let mut v = vec![
                    group("s", "Search"),
                    group("g", "Git"),
                    group("r", "Refactor"),
                    group("f", "File"),
                    group("h", "Grapple"),
                    item("<leader>", "Open Grapple menu"),
                    if nerd {
                        item_icon("o", "Open parent dir (Oil)", "")
                    } else {
                        item("o", "Open parent dir (Oil)")
                    },
                    item("u", "Undotree (left split)"),
                    if nerd {
                        item_icon("z", "Zen mode", "")
                    } else {
                        item("z", "Zen mode")
                    },
                    item("e", "Show diagnostic"),
                    item("<CR>", "Focus current window"),
                ];
                if self.active().cursors.is_multi() {
                    v.push(item("a", "Align multicursors"));
                    v.push(item("x", "Remove primary cursor"));
                }
                (" <leader> ".into(), v)
            }
            Pending::LeaderSearch => (
                " <leader>s · +Search ".into(),
                vec![
                    item("f", "Find files"),
                    item("g", "Live grep"),
                    item("b", "Buffers"),
                    item("d", "Diagnostics"),
                    item("e", "Errors"),
                    item("s", "Document symbols"),
                    item("c", "Git commits"),
                    item("/", "Search current buffer"),
                ],
            ),
            Pending::LeaderGit => (
                " <leader>g · +Git ".into(),
                vec![
                    item("g", "Git status (Fugitive)"),
                    item("d", "Toggle Git diff"),
                    item("p", "Preview hunk"),
                    item("s", "Stage hunk"),
                    item("r", "Reset hunk"),
                    item("b", "Blame line"),
                    item("B", "Blame file"),
                ],
            ),
            Pending::LeaderRefactor => (
                " <leader>r · +Refactor ".into(),
                vec![
                    item("f", "Format buffer"),
                    item("r", "Replace word"),
                    item("n", "LSP rename"),
                    item("e", "LSP extract"),
                    item("i", "LSP inline"),
                ],
            ),
            Pending::LeaderFile => (
                " <leader>f · +File ".into(),
                vec![
                    item("x", "Delete all buffers"),
                    item("y", "Yank relative path"),
                ],
            ),
            Pending::LeaderGrapple => (
                " <leader>h · +Grapple ".into(),
                vec![
                    item("a", "Toggle Grapple tag"),
                    item("x", "Reset Grapple tags"),
                ],
            ),
            Pending::G => (
                " g · +Go to ".into(),
                vec![
                    item("g", "First line"),
                    item("h", "Left pane"),
                    item("j", "Bottom pane"),
                    item("k", "Top pane"),
                    item("l", "Right pane"),
                    item("m", "Matching bracket"),
                    item("d", "Goto definition"),
                    item("R", "References"),
                    item("f", "Open file under cursor"),
                    item("x", "Open URL/file/dir externally"),
                    item("e", "Word end backward"),
                    item("-", "Undo earlier"),
                    item("+", "Undo later"),
                    item("q", "Format buffer"),
                    item("c", "Comment (gcc / gc<motion>)"),
                    item("u", "Lowercase (guu / gu<motion>)"),
                    item("U", "Uppercase (gUU / gU<motion>)"),
                    item("~", "Switch case (g~~ / g~<motion>)"),
                    item("A", "Multicursor all"),
                    item("V", "Restore multicursors"),
                ],
            ),
            Pending::Q => (
                " q · +Command Window ".into(),
                vec![item(":", "Open extended command buffer")],
            ),
            Pending::Z => (
                " z · +Viewport / Fold / Spell ".into(),
                vec![
                    item("z", "Center cursor line"),
                    item("t", "Cursor line to top"),
                    item("b", "Cursor line to bottom"),
                    item("=", "Spell suggestions"),
                    item("a", "Toggle fold"),
                    item("c", "Close fold"),
                    item("o", "Open fold"),
                    item("M", "Close all folds"),
                    item("R", "Open all folds"),
                ],
            ),
            Pending::CtrlW => (
                " <C-w> · +Window ".into(),
                vec![
                    item("s", "Split horizontal"),
                    item("v", "Split vertical"),
                    item("h", "Focus left"),
                    item("j", "Focus down"),
                    item("k", "Focus up"),
                    item("l", "Focus right"),
                    item("w", "Next window"),
                    item("W", "Previous window"),
                    item("c", "Close window"),
                    item("q", "Quit window"),
                    item("o", "Only this window"),
                    item("=", "Equalize splits"),
                    item("+", "Increase height"),
                    item("-", "Decrease height"),
                    item(">", "Increase width"),
                    item("<", "Decrease width"),
                    item("x", "Swap windows"),
                ],
            ),
            Pending::LeaderArchive => (
                " <leader>7 · +Archive ".into(),
                vec![item("u", "Unpack archive"), item("a", "Archive entry (7z)")],
            ),
            Pending::BracketNext => (
                " ] · +Next ".into(),
                vec![
                    item("c", "Next git hunk"),
                    item("d", "Next diagnostic"),
                    item("e", "Next error"),
                    item("w", "Next warning"),
                    item("h", "Next Grapple tag"),
                    item("t", "End of tag"),
                    item("s", "Multicursor add next"),
                    item("n", "Multicursor skip next"),
                    item("<Space>", "Blank line below"),
                ],
            ),
            Pending::BracketPrev => (
                " [ · +Previous ".into(),
                vec![
                    item("c", "Prev git hunk"),
                    item("d", "Prev diagnostic"),
                    item("e", "Prev error"),
                    item("w", "Prev warning"),
                    item("h", "Prev Grapple tag"),
                    item("t", "Start of tag"),
                    item("s", "Multicursor add prev"),
                    item("n", "Multicursor skip prev"),
                    item("<Space>", "Blank line above"),
                ],
            ),
            Pending::HopPrefix => (
                " s · +Hop ".into(),
                vec![
                    item("d", "Hop word"),
                    item("f", "Hop char"),
                    item("l", "Hop line"),
                    item("/", "Hop pattern"),
                ],
            ),
            Pending::HopChar1 { .. } => (
                " sf · Hop char ".into(),
                vec![item("<char>", "Jump to character")],
            ),
            Pending::Operator { op, .. } => {
                let (sym, name) = match op {
                    Operator::Delete => ("d", "Delete"),
                    Operator::Change => ("c", "Change"),
                    Operator::Yank => ("y", "Yank"),
                    Operator::Indent => (">", "Indent"),
                    Operator::Outdent => ("<", "Outdent"),
                    Operator::AutoIndent => ("=", "Auto-indent"),
                    Operator::Comment => ("gc", "Comment"),
                    Operator::Case(vee_core::motion::CaseOp::Lower) => ("gu", "Lowercase"),
                    Operator::Case(vee_core::motion::CaseOp::Upper) => ("gU", "Uppercase"),
                    Operator::Case(vee_core::motion::CaseOp::Toggle) => ("g~", "Switch case"),
                };
                let mut v = vec![
                    item(sym, &format!("{name} line")),
                    item("w", "Word"),
                    item("e", "End of word"),
                    item("b", "Back word"),
                    item("$", "To end of line"),
                    item("0", "To start of line"),
                    group("i", "Inside textobj"),
                    group("a", "Around textobj"),
                    item("f", "Find char"),
                    item("t", "Till char"),
                ];
                if self.config.surround.enabled {
                    match op {
                        Operator::Yank => v.push(item("s", "Add surround")),
                        Operator::Delete => v.push(item("s", "Delete surround")),
                        Operator::Change => v.push(item("s", "Change surround")),
                        Operator::Indent
                        | Operator::Outdent
                        | Operator::AutoIndent
                        | Operator::Comment
                        | Operator::Case(_) => {}
                    }
                }
                (format!(" {sym} · +{name} "), v)
            }
            Pending::OperatorTextObj(_, inner) | Pending::VisualTextObj(inner) => {
                let (pfx, label) = if *inner {
                    ("i", "Inside")
                } else {
                    ("a", "Around")
                };
                (
                    format!(" {pfx} · +{label} "),
                    vec![
                        item("w", "Word"),
                        item("W", "WORD"),
                        item("s", "Subword"),
                        item("(", "Parentheses ()"),
                        item("[", "Brackets []"),
                        item("{", "Braces {}"),
                        item("<", "Angle <>"),
                        item("\"", "Double quotes"),
                        item("'", "Single quotes"),
                        item("`", "Backticks"),
                        item("f", "Function"),
                        item("c", "Class"),
                        item("p", "Paragraph"),
                        item("t", "Tag"),
                    ],
                )
            }
            Pending::OperatorG(_) => (
                " g · Motion ".into(),
                vec![
                    item("g", "First line"),
                    item("e", "Word end backward"),
                    item("_", "Last non-blank"),
                ],
            ),
            Pending::FindChar { forward, till }
            | Pending::OperatorFindChar { forward, till, .. } => {
                let key = match (forward, till) {
                    (true, false) => "f",
                    (false, false) => "F",
                    (true, true) => "t",
                    (false, true) => "T",
                };
                (
                    format!(" {key} · Find char "),
                    vec![item("<char>", "Target character")],
                )
            }
            Pending::ReplaceChar => (
                " r · Replace ".into(),
                vec![item("<char>", "Replacement char")],
            ),
            Pending::Register => (
                " \" · Registers ".into(),
                vec![
                    item("\"", "Unnamed register"),
                    item("+", "System clipboard"),
                    item("0", "Last yank"),
                    item("_", "Black hole"),
                    item("a-z", "Named register"),
                ],
            ),
            Pending::SurroundAddMotion { .. } => (
                " ys · Surround motion ".into(),
                vec![
                    item("s", "Current line"),
                    item("w", "Word"),
                    group("i", "Inside textobj"),
                    group("a", "Around textobj"),
                ],
            ),
            Pending::SurroundAddTextObj { inner, .. } => (
                format!(" ys{} · Textobj ", if *inner { "i" } else { "a" }),
                vec![
                    item("w", "Word"),
                    item("(", "Parentheses"),
                    item("\"", "Quotes"),
                ],
            ),
            Pending::SurroundAddChar { .. }
            | Pending::SurroundDelete
            | Pending::SurroundChangeTarget { .. }
            | Pending::SurroundChangeRepl { .. }
            | Pending::SurroundVisual { .. }
            | Pending::SurroundInsert { .. } => (
                " Surround · Delimiter ".into(),
                vec![
                    item("( / )", "Parentheses"),
                    item("[ / ]", "Brackets"),
                    item("{ / }", "Braces"),
                    item("\" / ' / `", "Quotes"),
                    item("j", "Any quote alias"),
                    item("t", "HTML tag"),
                ],
            ),
            Pending::InsertCtrlG => (
                " <C-g> · Insert surround ".into(),
                vec![
                    item("s", "Surround pair"),
                    item("S", "Surround pair (newline)"),
                ],
            ),
        };

        Some(res)
    }
}
