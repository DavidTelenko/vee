use vee_ui::{BorderStyle, WhichKeyItem, WhichKeyPopup, WhichKeyPreset};

use crate::config::keymap::KeyAction;
use crate::editor::{Editor, Operator, Pending};

fn item(key: &str, desc: &str) -> WhichKeyItem {
    WhichKeyItem {
        key: key.to_string(),
        desc: desc.to_string(),
        is_group: false,
        icon: None,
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

impl Editor {
    fn which_key_group_name<'a>(&'a self, prefix: &str) -> Option<&'a str> {
        self.config.which_key.groups.get(prefix).map(String::as_str)
    }

    /// Builds the active `which-key.nvim` popup guide for any in-progress key sequence,
    /// returning `None` when disabled, waiting for `delay_ms`, or no prefix is pending.
    ///
    /// All prefix keys and bindings are discovered automatically from the active layered
    /// config keymaps (user buffer-local -> default buffer-local -> user global -> default global),
    /// displaying actual configured keys and filtering out `no_op` bindings.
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

        // 1. Discover all active prefix children automatically from resolved config keymaps
        if !self.pending_custom_keys.is_empty() {
            let combos: Vec<_> = self.pending_custom_keys.iter().map(|(c, _)| *c).collect();
            let mut children: Vec<_> = self
                .custom_keymap_children(&combos)
                .into_iter()
                .filter(|(_, act)| !matches!(act, Some(KeyAction::NoOp)))
                .collect();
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
                                let name = self.which_key_group_name(&full).unwrap_or("group");
                                group(&key_lbl, name)
                            }
                        }
                    })
                    .collect();

                // If this prefix is also an operator (e.g. `d` with child `ds`), include
                // operator-target hints without colliding with any bound child key.
                if let Some(op) = self
                    .exact_custom_keymap_action(&combos)
                    .and_then(|a| match a {
                        KeyAction::OperatorDelete => Some(Operator::Delete),
                        KeyAction::OperatorChange => Some(Operator::Change),
                        KeyAction::OperatorYank => Some(Operator::Yank),
                        KeyAction::OperatorIndent => Some(Operator::Indent),
                        KeyAction::OperatorOutdent => Some(Operator::Outdent),
                        KeyAction::OperatorAutoIndent => Some(Operator::AutoIndent),
                        KeyAction::OperatorComment => Some(Operator::Comment),
                        KeyAction::OperatorLowercase => {
                            Some(Operator::Case(vee_core::motion::CaseOp::Lower))
                        }
                        KeyAction::OperatorUppercase => {
                            Some(Operator::Case(vee_core::motion::CaseOp::Upper))
                        }
                        KeyAction::OperatorToggleCase => {
                            Some(Operator::Case(vee_core::motion::CaseOp::Toggle))
                        }
                        _ => None,
                    })
                {
                    for hint in self.operator_target_hints(&op, &prefix_str) {
                        if !items.iter().any(|existing| existing.key == hint.key) {
                            items.push(hint);
                        }
                    }
                }

                let title = match self.which_key_group_name(&prefix_str) {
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

        // 2. Argument-taking pending states (operators, text objects, find char, register, surround)
        let (title, items) = self.pending_argument_which_key(&self.pending)?;

        Some(WhichKeyPopup {
            title,
            items,
            preset,
            border,
        })
    }

    fn operator_target_hints(&self, op: &Operator, line_key: &str) -> Vec<WhichKeyItem> {
        let name = match op {
            Operator::Delete => "Delete",
            Operator::Change => "Change",
            Operator::Yank => "Yank",
            Operator::Indent => "Indent",
            Operator::Outdent => "Outdent",
            Operator::AutoIndent => "Auto-indent",
            Operator::Comment => "Comment",
            Operator::Case(vee_core::motion::CaseOp::Lower) => "Lowercase",
            Operator::Case(vee_core::motion::CaseOp::Upper) => "Uppercase",
            Operator::Case(vee_core::motion::CaseOp::Toggle) => "Switch case",
        };
        vec![
            item(line_key, &format!("{name} line")),
            item("w", "Word"),
            item("e", "End of word"),
            item("b", "Back word"),
            item("$", "To end of line"),
            item("0", "To start of line"),
            group("i", "Inside textobj"),
            group("a", "Around textobj"),
            item("f", "Find char"),
            item("t", "Till char"),
        ]
    }

    fn pending_argument_which_key(&self, pending: &Pending) -> Option<(String, Vec<WhichKeyItem>)> {
        let res: (String, Vec<WhichKeyItem>) = match pending {
            Pending::None => return None,
            Pending::HopChar1 { .. } => (
                " Hop char ".into(),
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
                (
                    format!(" {sym} · +{name} "),
                    self.operator_target_hints(op, sym),
                )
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
                " Surround motion ".into(),
                vec![
                    item("s", "Current line"),
                    item("w", "Word"),
                    group("i", "Inside textobj"),
                    group("a", "Around textobj"),
                ],
            ),
            Pending::SurroundAddTextObj { inner, .. } => (
                format!(" Surround {} · Textobj ", if *inner { "i" } else { "a" }),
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
        };

        Some(res)
    }
}
