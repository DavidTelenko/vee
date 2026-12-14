use vee_ui::{BorderStyle, WhichKeyItem, WhichKeyPopup, WhichKeyPreset};

use crate::editor::{Editor, Mode, Operator, Pending};
use crate::fugitive::FugitivePrefix;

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
        "<leader>d" => Some("Debug"),
        "<leader>w" => Some("Workspace"),
        "<leader>t" => Some("Terminal"),
        "g" => Some("Go to"),
        "gr" => Some("LSP defaults"),
        "<C-w>" => Some("Window"),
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

        // 1. Custom keymap trie prefix (e.g. from `[keys.*]` in `config.toml`)
        if !self.pending_custom_keys.is_empty() {
            let trie = match self.mode {
                Mode::Insert => &self.keymaps.insert,
                Mode::Visual | Mode::VisualLine | Mode::VisualBlock => &self.keymaps.visual,
                _ => &self.keymaps.normal,
            };
            let combos: Vec<_> = self.pending_custom_keys.iter().map(|(c, _)| *c).collect();
            let mut children = trie.children(&combos);
            if !children.is_empty() {
                let prefix_str: String = combos
                    .iter()
                    .map(|c| c.display_label(self.config.leader))
                    .collect();
                children.sort_by_key(|(c, act)| {
                    (act.is_some(), c.display_label(self.config.leader))
                });
                let items: Vec<WhichKeyItem> = children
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
        let (title, items): (String, Vec<WhichKeyItem>) = match &self.pending {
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
                    item("e", "Word end backward"),
                    item("-", "Undo earlier"),
                    item("+", "Undo later"),
                    item("q", "Format buffer"),
                    item("c", "Comment (gcc / gc<motion>)"),
                    item("A", "Multicursor all"),
                    item("V", "Restore multicursors"),
                ],
            ),
            Pending::Q => (
                " q · +Command Window ".into(),
                vec![item(":", "Open extended command buffer")],
            ),
            Pending::Z => (
                " z · +Viewport ".into(),
                vec![
                    item("z", "Center cursor line"),
                    item("t", "Cursor line to top"),
                    item("b", "Cursor line to bottom"),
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
                vec![
                    item("u", "Unpack archive"),
                    item("a", "Archive entry (7z)"),
                ],
            ),
            Pending::BracketNext => (
                " ] · +Next ".into(),
                vec![
                    item("c", "Next git hunk"),
                    item("d", "Next diagnostic"),
                    item("e", "Next error"),
                    item("w", "Next warning"),
                    item("h", "Next Grapple tag"),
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
                    Operator::Comment => ("gc", "Comment"),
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
                        Operator::Indent | Operator::Outdent | Operator::Comment => {}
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
            Pending::FindChar { forward, till } | Pending::OperatorFindChar { forward, till, .. } => {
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
            Pending::FugitivePrefix(fp) => match fp {
                FugitivePrefix::C => (
                    " c · +Fugitive Commit ".into(),
                    vec![
                        item("c", "Commit"),
                        item("a", "Amend"),
                        item("e", "Amend (no edit)"),
                        item("f", "Fixup"),
                        item("s", "Squash"),
                        item("v", "Revert"),
                    ],
                ),
                FugitivePrefix::P => (
                    " p · +Fugitive Push ".into(),
                    vec![
                        item("p", "Push"),
                        item("u", "Push & set upstream"),
                        item("f", "Force push (with lease)"),
                        item("F", "Force push"),
                        item("t", "Push tags"),
                        item("<Space>", "Git push ..."),
                        item("?", "Push help"),
                    ],
                ),
                FugitivePrefix::R => (
                    " r · +Fugitive Rebase ".into(),
                    vec![
                        item("i", "Interactive rebase"),
                        item("r", "Continue"),
                        item("a", "Abort"),
                        item("s", "Skip"),
                    ],
                ),
                FugitivePrefix::D => (
                    " d · +Fugitive Diff ".into(),
                    vec![
                        item("d", "Diff split"),
                        item("v", "Diff vsplit"),
                        item("s", "Diff staged"),
                    ],
                ),
                FugitivePrefix::G => (
                    " g · +Fugitive ".into(),
                    vec![
                        item("q", "Close Fugitive"),
                        item("?", "Fugitive help"),
                        item("O", "Open entry"),
                        item("h", "Left pane"),
                        item("j", "Bottom pane"),
                        item("k", "Top pane"),
                        item("l", "Right pane"),
                        item("u", "Untracked/Unstaged"),
                        item("s", "Staged"),
                    ],
                ),
                FugitivePrefix::BracketNext | FugitivePrefix::BracketPrev => (
                    " Fugitive Nav ".into(),
                    vec![
                        item("c", "Next/Prev hunk"),
                        item("m", "Next/Prev file"),
                        item("[ / ]", "Next/Prev section"),
                    ],
                ),
                _ => (
                    " Fugitive ".into(),
                    vec![item("?", "Help")],
                ),
            },
        };

        Some(WhichKeyPopup {
            title,
            items,
            preset,
            border,
        })
    }
}
