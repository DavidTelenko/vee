use std::io::Write;
use std::process::{Command, Stdio};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::Deserialize;
use tempfile::tempdir;
use vee_core::BufferKind;
use vee_editor::config::{EditorConfig, LanguagesConfig};
use vee_editor::editor::Editor;

#[derive(Debug, Deserialize)]
struct NvimResult {
    name: String,
    lines: Vec<String>,
    line: usize,
    col: usize,
    reg: String,
}

struct Case {
    name: &'static str,
    text: &'static str,
    /// Key sequence in Vim notation: `<Esc>`, `<CR>`, `<BS>`, or plain chars.
    keys: &'static str,
    check_reg: bool,
}

fn parse_keys_for_vee(keys: &str) -> Vec<KeyEvent> {
    let mut out = Vec::new();
    let mut chars = keys.char_indices().peekable();
    while let Some((idx, ch)) = chars.next() {
        if ch == '<' {
            if let Some(rel_end) = keys[idx + 1..].find('>') {
                let end = idx + 1 + rel_end;
                let tok = &keys[idx + 1..end];
                let ev = match tok.to_ascii_lowercase().as_str() {
                    "esc" => KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
                    "cr" | "enter" => KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
                    "bs" => KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE),
                    "space" => KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE),
                    _ => panic!("unsupported test key token <{tok}>"),
                };
                out.push(ev);
                while let Some(&(next_idx, _)) = chars.peek() {
                    if next_idx <= end {
                        chars.next();
                    } else {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE));
    }
    out
}

fn run_nvim_oracle(cases: &[Case]) -> Option<Vec<NvimResult>> {
    // Check if nvim is installed
    if Command::new("nvim").arg("--version").output().is_err() {
        return None;
    }

    let payload: Vec<serde_json::Value> = cases
        .iter()
        .map(|c| {
            let lines: Vec<&str> = c.text.split('\n').collect();
            serde_json::json!({
                "name": c.name,
                "lines": lines,
                "keys": c.keys,
            })
        })
        .collect();
    let payload_json = serde_json::to_string(&payload).unwrap();

    let lua_script = r#"
local input = io.read("*a")
local cases = vim.json.decode(input)
local results = {}

for _, c in ipairs(cases) do
  vim.cmd("enew!")
  vim.bo.autoindent = false
  vim.bo.smartindent = false
  vim.bo.cindent = false
  vim.fn.setreg('"', '')
  vim.api.nvim_buf_set_lines(0, 0, -1, false, c.lines)
  vim.cmd("let &ul = &ul")
  vim.api.nvim_win_set_cursor(0, {1, 0})

  local termcodes = vim.api.nvim_replace_termcodes(c.keys, true, false, true)
  vim.api.nvim_feedkeys(termcodes, "mx", false)

  local pos = vim.api.nvim_win_get_cursor(0)
  local out_lines = vim.api.nvim_buf_get_lines(0, 0, -1, false)
  local reg = vim.fn.getreg('"')

  table.insert(results, {
    name = c.name,
    lines = out_lines,
    line = pos[1] - 1,
    col = pos[2],
    reg = reg,
  })
end

io.stdout:write(vim.json.encode(results) .. "\n")
vim.cmd("qa!")
"#;

    let tmp = tempdir().unwrap();
    let script_path = tmp.path().join("oracle.lua");
    std::fs::write(&script_path, lua_script).unwrap();

    let mut child = Command::new("nvim")
        .args([
            "--headless",
            "--clean",
            "-n",
            "-i",
            "NONE",
            "-c",
            &format!("luafile {}", script_path.display()),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn nvim");

    child
        .stdin
        .as_mut()
        .unwrap()
        .write_all(payload_json.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "nvim oracle failed (status {:?}):\nstdout: {stdout}\nstderr: {stderr}",
        output.status
    );
    let json_line = stdout
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('['))
        .unwrap_or_else(|| panic!("no JSON output from nvim:\nstdout: {stdout}\nstderr: {stderr}"));
    Some(serde_json::from_str(json_line).expect("failed to parse nvim oracle JSON"))
}

async fn run_vee_case(case: &Case) -> (Vec<String>, usize, usize, String) {
    let dir = tempdir().unwrap();
    let mut cfg = EditorConfig::default();
    cfg.spider.enabled = false;
    cfg.enable_lsp = false;
    let mut ed = Editor::new(
        dir.path().to_path_buf(),
        cfg,
        LanguagesConfig::default(),
        false,
    );
    let id = ed.create_buffer(BufferKind::Scratch("test".into()), case.text);
    ed.switch_buffer(id);

    for ev in parse_keys_for_vee(case.keys) {
        ed.handle_key(ev).await;
    }

    let text = ed.active().text();
    let lines: Vec<String> = text.split('\n').map(String::from).collect();
    let (line, col) = ed
        .active()
        .cursor_line_col(ed.active().cursors.primary().head);
    let reg = ed
        .registers
        .get(None)
        .map(|r| r.text.clone())
        .unwrap_or_default();
    (lines, line, col, reg)
}

#[tokio::test]
async fn cross_test_baseline_motions_against_real_neovim() {
    let sample =
        "  fn alpha(x: i32) -> i32 {\n    let beta_gamma = x + 1;\n\n    beta_gamma * 2\n}";
    let words = "foo bar.baz  qux\n\nhello_world 123";
    let three_lines = "first line\nsecond line\nthird line";

    let cases = vec![
        // Basic h/j/k/l, 0, ^, $, g_
        Case {
            name: "basic_hjkl",
            text: sample,
            keys: "3lj2k",
            check_reg: false,
        },
        Case {
            name: "line_start_0",
            text: sample,
            keys: "5l0",
            check_reg: false,
        },
        Case {
            name: "first_non_blank_caret",
            text: sample,
            keys: "$^",
            check_reg: false,
        },
        Case {
            name: "line_end_dollar",
            text: sample,
            keys: "$",
            check_reg: false,
        },
        Case {
            name: "last_non_blank_g_",
            text: "  hello world   \nnext",
            keys: "g_",
            check_reg: false,
        },
        // Word motions: w, W, b, B, e, E, ge, gE (including empty lines!)
        Case {
            name: "word_w_1",
            text: words,
            keys: "w",
            check_reg: false,
        },
        Case {
            name: "word_w_2",
            text: words,
            keys: "2w",
            check_reg: false,
        },
        Case {
            name: "word_w_3_punct",
            text: words,
            keys: "3w",
            check_reg: false,
        },
        Case {
            name: "word_w_empty_line",
            text: words,
            keys: "5w",
            check_reg: false,
        },
        Case {
            name: "word_w_past_empty_line",
            text: words,
            keys: "6w",
            check_reg: false,
        },
        Case {
            name: "word_W",
            text: words,
            keys: "2W",
            check_reg: false,
        },
        Case {
            name: "word_e",
            text: words,
            keys: "e",
            check_reg: false,
        },
        Case {
            name: "word_2e",
            text: words,
            keys: "2e",
            check_reg: false,
        },
        Case {
            name: "word_E",
            text: words,
            keys: "2E",
            check_reg: false,
        },
        Case {
            name: "word_b_from_end",
            text: words,
            keys: "$b",
            check_reg: false,
        },
        Case {
            name: "word_2b",
            text: words,
            keys: "$2b",
            check_reg: false,
        },
        Case {
            name: "word_B",
            text: words,
            keys: "$B",
            check_reg: false,
        },
        Case {
            name: "word_b_across_empty",
            text: words,
            keys: "Gb",
            check_reg: false,
        },
        Case {
            name: "word_ge",
            text: words,
            keys: "$ge",
            check_reg: false,
        },
        Case {
            name: "word_gE",
            text: words,
            keys: "$gE",
            check_reg: false,
        },
        // File / paragraph / bracket motions
        Case {
            name: "goto_G",
            text: sample,
            keys: "G",
            check_reg: false,
        },
        Case {
            name: "goto_1G",
            text: sample,
            keys: "G1G",
            check_reg: false,
        },
        Case {
            name: "goto_2G",
            text: sample,
            keys: "2G",
            check_reg: false,
        },
        Case {
            name: "goto_gg",
            text: sample,
            keys: "Ggg",
            check_reg: false,
        },
        Case {
            name: "goto_4gg",
            text: sample,
            keys: "4gg",
            check_reg: false,
        },
        Case {
            name: "paragraph_down",
            text: sample,
            keys: "}",
            check_reg: false,
        },
        Case {
            name: "paragraph_up",
            text: sample,
            keys: "G{",
            check_reg: false,
        },
        Case {
            name: "match_bracket_pct",
            text: sample,
            keys: "f(%",
            check_reg: false,
        },
        // Find char: f, F, t, T, ;, ,
        Case {
            name: "find_f_and_semi",
            text: "ab_cd_ef_gh",
            keys: "f_;",
            check_reg: false,
        },
        Case {
            name: "find_t_and_semi",
            text: "ab_cd_ef_gh",
            keys: "t_;",
            check_reg: false,
        },
        Case {
            name: "find_F_and_comma",
            text: "ab_cd_ef_gh",
            keys: "$F_,",
            check_reg: false,
        },
        Case {
            name: "find_T",
            text: "ab_cd_ef_gh",
            keys: "$T_",
            check_reg: false,
        },
        // Linewise yy / dd / cc / p / P (including last line!)
        Case {
            name: "yy_first_line_p",
            text: three_lines,
            keys: "yyp",
            check_reg: true,
        },
        Case {
            name: "yy_last_line_p",
            text: three_lines,
            keys: "Gyyp",
            check_reg: true,
        },
        Case {
            name: "yy_last_line_P",
            text: three_lines,
            keys: "GyyP",
            check_reg: true,
        },
        Case {
            name: "2yy_p",
            text: three_lines,
            keys: "2yyp",
            check_reg: true,
        },
        Case {
            name: "dd_first_line",
            text: three_lines,
            keys: "dd",
            check_reg: true,
        },
        Case {
            name: "dd_middle_line",
            text: three_lines,
            keys: "jdd",
            check_reg: true,
        },
        Case {
            name: "dd_last_line",
            text: three_lines,
            keys: "Gdd",
            check_reg: true,
        },
        Case {
            name: "2dd",
            text: three_lines,
            keys: "2dd",
            check_reg: true,
        },
        Case {
            name: "cc_line",
            text: three_lines,
            keys: "jccreplaced<Esc>",
            check_reg: true,
        },
        Case {
            name: "Y_yank_to_eol",
            text: "hello world",
            keys: "wY",
            check_reg: true,
        },
        // Open line o / O
        Case {
            name: "open_o_first",
            text: three_lines,
            keys: "onew<Esc>",
            check_reg: false,
        },
        Case {
            name: "open_o_last",
            text: three_lines,
            keys: "Gonew<Esc>",
            check_reg: false,
        },
        Case {
            name: "open_O_first",
            text: three_lines,
            keys: "Otop<Esc>",
            check_reg: false,
        },
        Case {
            name: "open_O_middle",
            text: three_lines,
            keys: "jOmid<Esc>",
            check_reg: false,
        },
        // Visual mode + `o` swap!
        Case {
            name: "visual_o_swap_and_delete",
            text: "abcdef",
            keys: "2lveohd",
            check_reg: true,
        },
        Case {
            name: "visual_line_y_p",
            text: three_lines,
            keys: "Vjyp",
            check_reg: true,
        },
        Case {
            name: "visual_find_f_d",
            text: "hello (world)!",
            keys: "f(vf)d",
            check_reg: true,
        },
        // Operators + motions
        Case {
            name: "op_dw",
            text: "one two three",
            keys: "dw",
            check_reg: true,
        },
        Case {
            name: "op_d2w",
            text: "one two three",
            keys: "d2w",
            check_reg: true,
        },
        Case {
            name: "op_2dw",
            text: "one two three",
            keys: "2dw",
            check_reg: true,
        },
        Case {
            name: "op_cw",
            text: "one two three",
            keys: "cwONE<Esc>",
            check_reg: true,
        },
        Case {
            name: "op_de",
            text: "one two three",
            keys: "de",
            check_reg: true,
        },
        Case {
            name: "op_db",
            text: "one two three",
            keys: "wdb",
            check_reg: true,
        },
        Case {
            name: "op_d_dollar",
            text: "one two three",
            keys: "wd$",
            check_reg: true,
        },
        Case {
            name: "op_d0",
            text: "one two three",
            keys: "wd0",
            check_reg: true,
        },
        Case {
            name: "op_dj",
            text: three_lines,
            keys: "dj",
            check_reg: true,
        },
        Case {
            name: "op_dk",
            text: three_lines,
            keys: "Gdk",
            check_reg: true,
        },
        Case {
            name: "op_df",
            text: "hello, world!",
            keys: "df,",
            check_reg: true,
        },
        Case {
            name: "op_dt",
            text: "hello, world!",
            keys: "dt,",
            check_reg: true,
        },
        Case {
            name: "op_diw",
            text: "foo bar baz",
            keys: "wdiw",
            check_reg: true,
        },
        Case {
            name: "op_daw",
            text: "foo bar baz",
            keys: "wdaw",
            check_reg: true,
        },
        Case {
            name: "op_di_quote",
            text: "say \"hello world\" now",
            keys: "f\"ldi\"",
            check_reg: true,
        },
        Case {
            name: "op_da_paren",
            text: "call(a, b) + 1",
            keys: "f(lda(",
            check_reg: true,
        },
        Case {
            name: "op_x_X_tilde",
            text: "abcdef",
            keys: "2lxX~",
            check_reg: false,
        },
        Case {
            name: "op_D_eol",
            text: "hello world",
            keys: "wD",
            check_reg: true,
        },
        Case {
            name: "op_join_J",
            text: "hello\n   world",
            keys: "J",
            check_reg: false,
        },
        // Insert-mode undo grouping
        Case {
            name: "undo_insert_session",
            text: "hello",
            keys: "A world<Esc>u",
            check_reg: false,
        },
        Case {
            name: "undo_open_line_session",
            text: "hello",
            keys: "osecond<Esc>u",
            check_reg: false,
        },
        Case {
            name: "undo_change_word_session",
            text: "one two",
            keys: "cwONE<Esc>u",
            check_reg: false,
        },
    ];

    let Some(nvim_results) = run_nvim_oracle(&cases) else {
        eprintln!("Skipping Neovim cross-test: `nvim` not found in PATH");
        return;
    };
    assert_eq!(nvim_results.len(), cases.len());

    let mut failures = Vec::new();
    for (case, expected) in cases.iter().zip(nvim_results.iter()) {
        assert_eq!(case.name, expected.name);
        let (lines, line, col, reg) = run_vee_case(case).await;
        let mut diffs = Vec::new();
        if lines != expected.lines {
            diffs.push(format!("lines: vee={lines:?} != nvim={:?}", expected.lines));
        }
        if (line, col) != (expected.line, expected.col) {
            diffs.push(format!(
                "cursor: vee=({line}, {col}) != nvim=({}, {})",
                expected.line, expected.col
            ));
        }
        if case.check_reg && reg != expected.reg {
            diffs.push(format!("reg: vee={reg:?} != nvim={:?}", expected.reg));
        }
        if !diffs.is_empty() {
            failures.push(format!(
                "[{}] ({}): {}",
                case.name,
                case.keys,
                diffs.join("; ")
            ));
        }
    }

    assert!(
        failures.is_empty(),
        "Neovim parity mismatches ({} / {}):\n{}",
        failures.len(),
        cases.len(),
        failures.join("\n")
    );
}
