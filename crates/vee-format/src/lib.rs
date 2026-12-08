use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use similar::{ChangeTag, TextDiff};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use vee_core::{Change, Transaction};

/// External formatter specification (e.g., `rustfmt`, `oxfmt`, `stylua`, `black`, `clang-format`).
#[derive(Debug, Clone)]
pub struct FormatterSpec {
    pub command: String,
    pub args: Vec<String>,
    pub cwd: Option<PathBuf>,
    pub timeout_ms: u64,
}

impl FormatterSpec {
    pub fn new(command: impl Into<String>, args: Vec<String>) -> Self {
        Self {
            command: command.into(),
            args,
            cwd: None,
            timeout_ms: 5_000,
        }
    }

    /// Expands `{path}` and `$FILENAME` placeholders in `args` using `file_path`.
    pub fn expanded_args(&self, file_path: Option<&Path>) -> Vec<String> {
        let path_str = file_path
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.args
            .iter()
            .map(|arg| {
                arg.replace("{path}", &path_str)
                    .replace("$FILENAME", &path_str)
            })
            .collect()
    }
}

/// Runs an external formatter by piping `input` on stdin and capturing formatted stdout.
pub async fn run_external_formatter(spec: &FormatterSpec, input: &str) -> Result<String> {
    run_external_formatter_for_path(spec, input, None).await
}

/// Runs an external formatter with `{path}`/`$FILENAME` expansion, optional `cwd`, and timeout.
pub async fn run_external_formatter_for_path(
    spec: &FormatterSpec,
    input: &str,
    file_path: Option<&Path>,
) -> Result<String> {
    let args = spec.expanded_args(file_path);
    let mut cmd = Command::new(&spec.command);
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = &spec.cwd
        && cwd.is_dir()
    {
        cmd.current_dir(cwd);
    }

    let mut child = cmd
        .spawn()
        .with_context(|| format!("spawning formatter `{}`", spec.command))?;

    let input_bytes = input.as_bytes().to_vec();
    let run_fut = async move {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&input_bytes).await;
            drop(stdin);
        }
        child.wait_with_output().await
    };

    let timeout = Duration::from_millis(spec.timeout_ms.max(100));
    let out = tokio::time::timeout(timeout, run_fut)
        .await
        .map_err(|_| anyhow!("formatter `{}` timed out after {}ms", spec.command, spec.timeout_ms))?
        .with_context(|| format!("waiting for formatter `{}`", spec.command))?;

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
        let spec = FormatterSpec::new("tr", vec!["a-z".to_string(), "A-Z".to_string()]);
        let mut buf = Buffer::new(BufferId(1), BufferKind::Scratch("fmt".into()), "hello\nworld\n");
        let formatted = run_external_formatter(&spec, &buf.text()).await.unwrap();
        let tx = diff_to_transaction(&buf.text(), &formatted);
        buf.apply_transaction(tx, "format", Assoc::Before);
        assert_eq!(buf.text(), "HELLO\nWORLD\n");

        buf.undo();
        assert_eq!(buf.text(), "hello\nworld\n");
    }

    #[tokio::test]
    async fn formatter_expands_path_placeholders_and_enforces_timeout() {
        let spec = FormatterSpec::new(
            "stylua",
            vec!["--stdin-filepath".into(), "{path}".into(), "$FILENAME".into()],
        );
        let args = spec.expanded_args(Some(Path::new("/tmp/foo.lua")));
        assert_eq!(args, vec!["--stdin-filepath", "/tmp/foo.lua", "/tmp/foo.lua"]);

        let mut slow = FormatterSpec::new("sleep", vec!["2".into()]);
        slow.timeout_ms = 100;
        let err = run_external_formatter(&slow, "abc").await.unwrap_err();
        assert!(err.to_string().contains("timed out"), "got: {err}");
    }
}
