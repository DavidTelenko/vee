use std::process::Stdio;

use anyhow::{Context, Result, anyhow};
use similar::{ChangeTag, TextDiff};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use vee_core::{Change, Transaction};

/// External formatter specification (e.g., `rustfmt`, `prettier`, `ruff format`, `clang-format`).
#[derive(Debug, Clone)]
pub struct FormatterSpec {
    pub command: String,
    pub args: Vec<String>,
}

/// Runs an external formatter by piping `input` on stdin and capturing formatted stdout.
pub async fn run_external_formatter(spec: &FormatterSpec, input: &str) -> Result<String> {
    let mut child = Command::new(&spec.command)
        .args(&spec.args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("spawning formatter `{}`", spec.command))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(input.as_bytes()).await?;
        drop(stdin);
    }

    let out = child.wait_with_output().await?;
    if !out.status.success() {
        return Err(anyhow!(
            "formatter `{}` failed: {}",
            spec.command,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Converts a formatted string into a minimal `vee_core::Transaction` against `original`,
/// preserving cursor positions and recording cleanly in the `UndoTree`.
pub fn diff_to_transaction(original: &str, formatted: &str) -> Transaction {
    if original == formatted {
        return Transaction::empty();
    }
    let diff = TextDiff::from_lines(original, formatted);
    let mut changes = Vec::new();
    let mut char_pos = 0usize;

    let mut del_start: Option<usize> = None;
    let mut del_end = 0usize;
    let mut ins_buf = String::new();

    let flush = |del_start: &mut Option<usize>,
                 del_end: usize,
                 ins_buf: &mut String,
                 changes: &mut Vec<Change>| {
        if let Some(s) = del_start.take() {
            changes.push(Change::new(s, del_end, std::mem::take(ins_buf)));
        }
    };

    for change in diff.iter_all_changes() {
        let len = change.value().chars().count();
        match change.tag() {
            ChangeTag::Equal => {
                flush(&mut del_start, del_end, &mut ins_buf, &mut changes);
                char_pos += len;
            }
            ChangeTag::Delete => {
                if del_start.is_none() {
                    del_start = Some(char_pos);
                }
                char_pos += len;
                del_end = char_pos;
            }
            ChangeTag::Insert => {
                if del_start.is_none() {
                    del_start = Some(char_pos);
                    del_end = char_pos;
                }
                ins_buf.push_str(change.value());
            }
        }
    }
    flush(&mut del_start, del_end, &mut ins_buf, &mut changes);

    Transaction::from_changes(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use vee_core::{Assoc, Buffer, BufferId, BufferKind};

    #[tokio::test]
    async fn external_formatter_produces_undoable_transaction() {
        let spec = FormatterSpec {
            command: "tr".to_string(),
            args: vec!["a-z".to_string(), "A-Z".to_string()],
        };
        let mut buf = Buffer::new(BufferId(1), BufferKind::Scratch("fmt".into()), "hello\nworld\n");
        let formatted = run_external_formatter(&spec, &buf.text()).await.unwrap();
        let tx = diff_to_transaction(&buf.text(), &formatted);
        buf.apply_transaction(tx, "format", Assoc::Before);
        assert_eq!(buf.text(), "HELLO\nWORLD\n");

        buf.undo();
        assert_eq!(buf.text(), "hello\nworld\n");
    }
}
