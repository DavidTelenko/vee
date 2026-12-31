use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use similar::{ChangeTag, TextDiff};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
    let mut cmd = Command::new(vee_core::path::to_os_path(&spec.command));
    cmd.args(&args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(cwd) = &spec.cwd
        && cwd.is_dir()
    {
        cmd.current_dir(vee_core::path::to_os_path(cwd));
    }

    let mut child = cmd.spawn().map_err(|e| {
        tracing::error!(
            target: "vee_format",
            command = %spec.command,
            error = %e,
            "failed to spawn formatter"
        );
        anyhow!("spawning formatter `{}`: {e}", spec.command)
    })?;

    let input_bytes = input.as_bytes().to_vec();
    let run_fut = async move {
        let stdin_pipe = child.stdin.take();
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();

        // Drive stdin write and stdout/stderr reads concurrently so large buffers (>64KB pipe
        // capacity) never deadlock streaming formatters.
        let write_stdin = async move {
            if let Some(mut stdin) = stdin_pipe {
                let _ = stdin.write_all(&input_bytes).await;
                let _ = stdin.shutdown().await;
            }
        };
        let read_stdout = async move {
            let mut buf = Vec::new();
            if let Some(mut out) = stdout_pipe {
                let _ = out.read_to_end(&mut buf).await;
            }
            buf
        };
        let read_stderr = async move {
            let mut buf = Vec::new();
            if let Some(mut err) = stderr_pipe {
                let _ = err.read_to_end(&mut buf).await;
            }
            buf
        };

        let (_, stdout, stderr) = tokio::join!(write_stdin, read_stdout, read_stderr);
        let status = child.wait().await?;
        Ok::<_, std::io::Error>(std::process::Output {
            status,
            stdout,
            stderr,
        })
    };

    let timeout = Duration::from_millis(spec.timeout_ms.max(100));
    let out = tokio::time::timeout(timeout, run_fut)
        .await
        .map_err(|_| {
            tracing::warn!(
                target: "vee_format",
                command = %spec.command,
                timeout_ms = spec.timeout_ms,
                "formatter timed out"
            );
            anyhow!(
                "formatter `{}` timed out after {}ms",
                spec.command,
                spec.timeout_ms
            )
        })?
        .with_context(|| format!("waiting for formatter `{}`", spec.command))?;

    if !out.status.success() {
        let stderr_msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        tracing::warn!(
            target: "vee_format",
            command = %spec.command,
            status = ?out.status.code(),
            stderr = %stderr_msg,
            "formatter exited with non-zero status"
        );
        return Err(anyhow!(
            "formatter `{}` failed: {}",
            spec.command,
            stderr_msg
        ));
    }
    tracing::debug!(
        target: "vee_format",
        command = %spec.command,
        path = ?file_path,
        "formatted buffer with external formatter"
    );
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Converts a formatted string into a minimal `vee_core::Transaction` against `original`,
/// preserving cursor positions and recording cleanly in the `UndoTree`.
///
/// Uses O(N) common-prefix / common-suffix line trimming before diffing so localized formatting
/// changes on large files only run `TextDiff` over the modified middle slice.
pub fn diff_to_transaction(original: &str, formatted: &str) -> Transaction {
    if original == formatted {
        return Transaction::empty();
    }

    // 1. Strip identical leading lines (byte-level scan, advancing char offset)
    let orig_bytes = original.as_bytes();
    let fmt_bytes = formatted.as_bytes();
    let min_len = orig_bytes.len().min(fmt_bytes.len());
    let mut prefix_byte = 0usize;
    let mut i = 0usize;
    while i < min_len && orig_bytes[i] == fmt_bytes[i] {
        if orig_bytes[i] == b'\n' {
            prefix_byte = i + 1;
        }
        i += 1;
    }

    // 2. Strip identical trailing lines (staying after `prefix_byte`)
    let mut orig_end = orig_bytes.len();
    let mut fmt_end = fmt_bytes.len();
    let mut suffix_orig_end = orig_end;
    let mut suffix_fmt_end = fmt_end;
    while orig_end > prefix_byte
        && fmt_end > prefix_byte
        && orig_bytes[orig_end - 1] == fmt_bytes[fmt_end - 1]
    {
        orig_end -= 1;
        fmt_end -= 1;
        if orig_bytes[orig_end] == b'\n' {
            suffix_orig_end = orig_end + 1;
            suffix_fmt_end = fmt_end + 1;
        }
    }
    if suffix_orig_end < prefix_byte {
        suffix_orig_end = prefix_byte;
    }
    if suffix_fmt_end < prefix_byte {
        suffix_fmt_end = prefix_byte;
    }

    let orig_mid = &original[prefix_byte..suffix_orig_end];
    let fmt_mid = &formatted[prefix_byte..suffix_fmt_end];
    if orig_mid == fmt_mid {
        return Transaction::empty();
    }

    let diff = TextDiff::from_lines(orig_mid, fmt_mid);
    let mut changes = Vec::new();
    let mut char_pos = original[..prefix_byte].chars().count();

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
        let mut buf = Buffer::new(
            BufferId(1),
            BufferKind::Scratch("fmt".into()),
            "hello\nworld\n",
        );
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
            vec![
                "--stdin-filepath".into(),
                "{path}".into(),
                "$FILENAME".into(),
            ],
        );
        let args = spec.expanded_args(Some(Path::new("/tmp/foo.lua")));
        assert_eq!(
            args,
            vec!["--stdin-filepath", "/tmp/foo.lua", "/tmp/foo.lua"]
        );

        let mut slow = FormatterSpec::new("sleep", vec!["2".into()]);
        slow.timeout_ms = 100;
        let err = run_external_formatter(&slow, "abc").await.unwrap_err();
        assert!(err.to_string().contains("timed out"), "got: {err}");
    }

    #[tokio::test]
    async fn large_buffer_pipes_concurrently_without_deadlock_and_trims_diff() {
        // >128KB payload exceeds default 64KB Linux pipe buffer
        let mut orig = String::with_capacity(200_000);
        for i in 0..4_000 {
            orig.push_str(&format!("let line_{i:04} = \"hello world {i}\";\n"));
        }
        let spec = FormatterSpec::new("tr", vec!["a-z".to_string(), "A-Z".to_string()]);
        let formatted = run_external_formatter(&spec, &orig).await.unwrap();
        assert_eq!(formatted.len(), orig.len());
        assert!(formatted.starts_with("LET LINE_0000"));

        // Localized single-line edit in a 4,000-line file produces an exact minimal Transaction
        let mut modified = orig.clone();
        modified = modified.replacen("hello world 2000", "HELLO WORLD 2000", 1);
        let tx = diff_to_transaction(&orig, &modified);
        assert_eq!(tx.changes().len(), 1);
        let mut buf = Buffer::new(BufferId(2), BufferKind::Scratch("big".into()), &orig);
        buf.apply_transaction(tx, "format", Assoc::Before);
        assert_eq!(buf.text(), modified);
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn run_external_formatter_executes_cmd_shim() {
        let tmp = std::env::temp_dir().join(format!("vee-fmt-cmd-test-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();
        let shim = tmp.join("fake-mason-fmt.cmd");
        // Mimic a Mason .cmd wrapper that forwards args and emits formatted stdout
        std::fs::write(&shim, "@ECHO off\r\nECHO formatted:%~1\r\n").unwrap();

        let spec = FormatterSpec::new(
            shim.to_string_lossy().into_owned(),
            vec!["{path}".to_string()],
        );
        let out =
            run_external_formatter_for_path(&spec, "raw input\n", Some(Path::new("demo.lua")))
                .await
                .unwrap();
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(out.trim(), "formatted:demo.lua");
    }
}
