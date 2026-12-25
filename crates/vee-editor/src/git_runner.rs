use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::SyncSender;

use tokio::sync::mpsc::UnboundedSender;

/// Request sent from the `EditorShimServer` to `Editor` when `git` invokes
/// `vee --editor-shim <addr> <file>`.
#[derive(Debug)]
pub struct EditorShimRequest {
    pub path: PathBuf,
    pub reply_tx: SyncSender<i32>,
}

/// Localhost TCP server hosted by `Editor` that handles `GIT_EDITOR` /
/// `GIT_SEQUENCE_EDITOR` invocations from async `git` subprocesses.
pub struct EditorShimServer {
    addr: SocketAddr,
}

impl EditorShimServer {
    pub fn start(req_tx: UnboundedSender<EditorShimRequest>) -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let tx = req_tx.clone();
                std::thread::spawn(move || {
                    handle_shim_connection(stream, tx);
                });
            }
        });
        Ok(Self { addr })
    }

    pub fn addr(&self) -> SocketAddr {
        self.addr
    }
}

fn handle_shim_connection(mut stream: TcpStream, req_tx: UnboundedSender<EditorShimRequest>) {
    let mut reader = BufReader::new(match stream.try_clone() {
        Ok(s) => s,
        Err(e) => {
            tracing::warn!(target: "vee_editor::git_runner", error = %e, "editor shim failed to clone TCP stream");
            return;
        }
    });
    let mut line = String::new();
    if let Err(e) = reader.read_line(&mut line) {
        tracing::warn!(target: "vee_editor::git_runner", error = %e, "editor shim failed to read request line");
        return;
    }
    let path_str = line.trim_end_matches(&['\r', '\n'][..]);
    if path_str.is_empty() {
        tracing::warn!(target: "vee_editor::git_runner", "editor shim received empty path");
        let _ = writeln!(stream, "1");
        let _ = stream.flush();
        return;
    }
    let (reply_tx, reply_rx) = std::sync::mpsc::sync_channel::<i32>(1);
    if req_tx
        .send(EditorShimRequest {
            path: PathBuf::from(path_str),
            reply_tx,
        })
        .is_err()
    {
        tracing::warn!(target: "vee_editor::git_runner", path = %path_str, "editor shim request channel closed");
        let _ = writeln!(stream, "1");
        let _ = stream.flush();
        return;
    }
    let code = reply_rx.recv().unwrap_or_else(|_| {
        tracing::warn!(target: "vee_editor::git_runner", path = %path_str, "editor shim reply channel dropped");
        1
    });
    let _ = writeln!(stream, "{code}");
    let _ = stream.flush();
}

/// Connects to the running `EditorShimServer`, asks `Editor` to open `path`,
/// and blocks until the user closes that buffer, returning the exit code (`0` or `1`).
pub fn run_editor_shim_client(addr: &str, path: &Path) -> i32 {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let mut stream = match TcpStream::connect(addr) {
        Ok(s) => s,
        Err(e) => {
            tracing::error!(target: "vee_editor::git_runner", addr = %addr, error = %e, "editor shim client failed to connect");
            return 1;
        }
    };
    if let Err(e) = writeln!(stream, "{}", abs.display()).and_then(|()| stream.flush()) {
        tracing::error!(target: "vee_editor::git_runner", addr = %addr, error = %e, "editor shim client failed to send path");
        return 1;
    }
    let mut reader = BufReader::new(stream);
    let mut resp = String::new();
    if let Err(e) = reader.read_line(&mut resp) {
        tracing::error!(target: "vee_editor::git_runner", addr = %addr, error = %e, "editor shim client failed to read exit status");
        return 1;
    }
    resp.trim().parse::<i32>().unwrap_or(1)
}

/// CLI entrypoint for `vee --editor-shim <addr> <file>`.
pub fn run_editor_shim_cli(args: &[String]) -> i32 {
    let Some(addr) = args.first() else {
        return 1;
    };
    let Some(file) = args.last() else {
        return 1;
    };
    if args.len() < 2 {
        return 1;
    }
    run_editor_shim_client(addr, Path::new(file))
}

/// Formats a `GIT_EDITOR` / `GIT_SEQUENCE_EDITOR` command string invoking `exe`
/// with `--editor-shim <addr>`. Uses forward slashes and single quotes so it
/// works identically under Unix `sh` and Git for Windows' MSYS2 `sh.exe`.
pub fn format_git_editor_command(exe: &Path, addr: SocketAddr) -> String {
    let fwd = exe.to_string_lossy().replace('\\', "/");
    let escaped = fwd.replace('\'', "'\\''");
    format!("'{escaped}' --editor-shim {addr}")
}

/// Specification for an async streaming git subprocess.
#[derive(Debug, Clone)]
pub struct GitJobSpec {
    pub repo_root: PathBuf,
    pub args: Vec<String>,
    pub title: String,
    pub auto_close_on_success: bool,
    pub editor_cmd: Option<String>,
}

/// Streaming events emitted by an async git subprocess.
#[derive(Debug, Clone)]
pub enum GitJobEvent {
    Output {
        job_id: u64,
        chunk: String,
    },
    Finished {
        job_id: u64,
        repo_root: PathBuf,
        title: String,
        exit_code: i32,
        auto_close_on_success: bool,
    },
}

/// Determines whether a `:Git <args>` invocation is a mutating/interactive command
/// whose bottom output split should auto-close on exit code `0`, vs a read-only
/// command (`log`, `show`, `diff`, `status`, `branch`, `-p/--paginate`, etc.)
/// whose output should remain open for inspection.
pub fn is_auto_close_subcommand(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "-p" || a == "--paginate" {
            return false;
        }
        if matches!(a, "-c" | "-C" | "--git-dir" | "--work-tree" | "--namespace") {
            i += 2;
            continue;
        }
        if a.starts_with('-') {
            i += 1;
            continue;
        }
        let rest = &args[i + 1..];
        return match a {
            "commit" | "push" | "pull" | "fetch" | "rebase" | "merge" | "revert"
            | "cherry-pick" | "stash" | "checkout" | "switch" | "reset" | "clean" | "add"
            | "rm" | "mv" | "restore" | "apply" | "am" | "bisect" | "submodule" | "worktree"
            | "gc" | "prune" | "repack" | "init" | "clone" | "notes" => {
                // `stash list` / `stash show` are read-only
                if a == "stash"
                    && rest
                        .first()
                        .is_some_and(|s| matches!(s.as_str(), "list" | "show"))
                {
                    false
                } else {
                    true
                }
            }
            "tag" => rest.iter().any(|f| {
                matches!(
                    f.as_str(),
                    "-a" | "-s" | "-d" | "-f" | "-m" | "--annotate" | "--delete" | "--force"
                )
            }),
            "branch" => rest.iter().any(|f| {
                matches!(
                    f.as_str(),
                    "-d" | "-D"
                        | "-m"
                        | "-M"
                        | "-c"
                        | "-C"
                        | "-u"
                        | "--delete"
                        | "--move"
                        | "--unset-upstream"
                        | "--set-upstream-to"
                )
            }),
            "remote" => rest.first().is_some_and(|s| {
                matches!(
                    s.as_str(),
                    "add" | "remove" | "rm" | "rename" | "set-url" | "prune" | "update"
                )
            }),
            _ => false,
        };
    }
    false
}

/// Spawns `git` asynchronously and streams stdout/stderr chunks to `event_tx`.
pub fn spawn_git_job(job_id: u64, spec: GitJobSpec, event_tx: UnboundedSender<GitJobEvent>) {
    std::thread::spawn(move || {
        let mut cmd = Command::new("git");
        cmd.args(&spec.args)
            .current_dir(&spec.repo_root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat");

        if let Some(ref editor_cmd) = spec.editor_cmd {
            cmd.env("GIT_EDITOR", editor_cmd)
                .env("GIT_SEQUENCE_EDITOR", editor_cmd)
                .env("VISUAL", editor_cmd)
                .env("EDITOR", editor_cmd);
        }

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                tracing::error!(
                    target: "vee_editor::git_runner",
                    job_id,
                    title = %spec.title,
                    error = %e,
                    "failed to spawn git background job"
                );
                let _ = event_tx.send(GitJobEvent::Output {
                    job_id,
                    chunk: format!("Failed to spawn git: {e}\n"),
                });
                let _ = event_tx.send(GitJobEvent::Finished {
                    job_id,
                    repo_root: spec.repo_root,
                    title: spec.title,
                    exit_code: 1,
                    auto_close_on_success: spec.auto_close_on_success,
                });
                return;
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let tx_out = event_tx.clone();
        let out_handle = std::thread::spawn(move || {
            if let Some(out) = stdout {
                stream_reader(out, job_id, tx_out);
            }
        });

        let tx_err = event_tx.clone();
        let err_handle = std::thread::spawn(move || {
            if let Some(err) = stderr {
                stream_reader(err, job_id, tx_err);
            }
        });

        let exit_code = child.wait().ok().and_then(|s| s.code()).unwrap_or(1);
        if exit_code != 0 {
            tracing::warn!(
                target: "vee_editor::git_runner",
                job_id,
                title = %spec.title,
                exit_code,
                "git background job exited with non-zero status"
            );
        } else {
            tracing::debug!(
                target: "vee_editor::git_runner",
                job_id,
                title = %spec.title,
                "git background job completed"
            );
        }

        let _ = out_handle.join();
        let _ = err_handle.join();

        let _ = event_tx.send(GitJobEvent::Finished {
            job_id,
            repo_root: spec.repo_root,
            title: spec.title,
            exit_code,
            auto_close_on_success: spec.auto_close_on_success,
        });
    });
}

fn stream_reader<R: std::io::Read>(reader: R, job_id: u64, tx: UnboundedSender<GitJobEvent>) {
    let mut buf = BufReader::new(reader);
    let mut line = Vec::new();
    loop {
        line.clear();
        match buf.read_until(b'\n', &mut line) {
            Ok(0) => break,
            Ok(_) => {
                let text = String::from_utf8_lossy(&line)
                    .replace("\r\n", "\n")
                    .replace('\r', "\n");
                let _ = tx.send(GitJobEvent::Output {
                    job_id,
                    chunk: text,
                });
            }
            Err(_) => break,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_close_classifies_mutating_vs_readonly_git_commands() {
        let s = |xs: &[&str]| xs.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert!(is_auto_close_subcommand(&s(&["commit"])));
        assert!(is_auto_close_subcommand(&s(&["push", "origin", "main"])));
        assert!(is_auto_close_subcommand(&s(&["pull", "--rebase"])));
        assert!(is_auto_close_subcommand(&s(&["fetch", "--all"])));
        assert!(is_auto_close_subcommand(&s(&["rebase", "-i", "HEAD~2"])));
        assert!(is_auto_close_subcommand(&s(&["stash", "push"])));
        assert!(is_auto_close_subcommand(&s(&["branch", "-d", "feat"])));

        assert!(!is_auto_close_subcommand(&s(&["log", "-n", "5"])));
        assert!(!is_auto_close_subcommand(&s(&["show", "HEAD"])));
        assert!(!is_auto_close_subcommand(&s(&["diff"])));
        assert!(!is_auto_close_subcommand(&s(&["status"])));
        assert!(!is_auto_close_subcommand(&s(&["branch"])));
        assert!(!is_auto_close_subcommand(&s(&["stash", "list"])));
        assert!(!is_auto_close_subcommand(&s(&["-p", "push"])));
        assert!(!is_auto_close_subcommand(&s(&["--paginate", "commit"])));
    }

    #[test]
    fn format_git_editor_command_normalizes_windows_separators() {
        let addr: SocketAddr = "127.0.0.1:45678".parse().unwrap();
        let cmd = format_git_editor_command(Path::new(r"C:\Users\dev\vee.exe"), addr);
        assert_eq!(cmd, "'C:/Users/dev/vee.exe' --editor-shim 127.0.0.1:45678");
    }

    #[test]
    fn editor_shim_roundtrips_path_and_exit_code() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let server = EditorShimServer::start(tx).unwrap();
        let addr = server.addr().to_string();

        let client_handle = std::thread::spawn(move || {
            run_editor_shim_client(&addr, Path::new("/tmp/COMMIT_EDITMSG"))
        });

        let req = rx.blocking_recv().expect("shim request received");
        assert!(req.path.ends_with("COMMIT_EDITMSG"));
        req.reply_tx.send(0).unwrap();

        let code = client_handle.join().unwrap();
        assert_eq!(code, 0);
    }
}
