use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::tempdir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn setup_hook_repo() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    let root = dir.path();

    vee_git::run_git(root, &["init"]).unwrap();
    vee_git::run_git(root, &["config", "user.email", "test@vee.dev"]).unwrap();
    vee_git::run_git(root, &["config", "user.name", "Vee Test"]).unwrap();

    let hooks_dir = root.join(".githooks");
    let scripts_dir = root.join("scripts");
    fs::create_dir_all(&hooks_dir).unwrap();
    fs::create_dir_all(&scripts_dir).unwrap();

    let src_root = repo_root();
    copy_file(
        &src_root.join(".githooks/pre-commit"),
        &hooks_dir.join("pre-commit"),
    );
    copy_file(
        &src_root.join("scripts/format.sh"),
        &scripts_dir.join("format.sh"),
    );

    let install = Command::new("sh")
        .arg(scripts_dir.join("format.sh"))
        .arg("--install-hook")
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        install.status.success(),
        "format.sh --install-hook failed: {}",
        String::from_utf8_lossy(&install.stderr)
    );

    let hooks_path =
        vee_git::run_git(root, &["config", "--local", "--get", "core.hooksPath"]).unwrap();
    assert_eq!(hooks_path.trim(), ".githooks");

    dir
}

fn copy_file(src: &Path, dst: &Path) {
    fs::copy(src, dst).unwrap();
    let perms = fs::metadata(src).unwrap().permissions();
    fs::set_permissions(dst, perms).unwrap();
}

fn has_tool_on_path(tool: &str) -> bool {
    if Command::new(tool)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return true;
    }
    #[cfg(windows)]
    {
        if Command::new("cmd")
            .args(["/C", tool, "--version"])
            .output()
            .is_ok_and(|o| o.status.success())
        {
            return true;
        }
    }
    false
}

fn path_with_shim_replacing(shim_dir: &Path, tool: &str) -> std::ffi::OsString {
    let mut entries = vec![shim_dir.to_path_buf()];
    if let Some(existing) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&existing) {
            let has_tool = [
                tool.to_string(),
                format!("{tool}.exe"),
                format!("{tool}.cmd"),
                format!("{tool}.bat"),
            ]
            .iter()
            .any(|name| dir.join(name).is_file());
            if !has_tool {
                entries.push(dir);
            }
        }
    }
    std::env::join_paths(entries).unwrap()
}

#[test]
fn pre_commit_hook_formats_staged_files_and_skips_partially_staged() {
    let dir = setup_hook_repo();
    let root = dir.path();
    let has_taplo = has_tool_on_path("taplo");

    // 1. Fully staged unformatted Rust (and TOML when `taplo` is on PATH) files are auto-formatted and re-staged.
    let rs_path = root.join("sample.rs");
    fs::write(
        &rs_path,
        "fn   main( ){\nlet x=1+2;\nprintln!(\"{}\",x);\n}\n",
    )
    .unwrap();
    let toml_path = root.join("sample.toml");
    if has_taplo {
        fs::write(&toml_path, "[section]\nkey=\"value\"\nnum =   42\n").unwrap();
        vee_git::run_git(root, &["add", "sample.rs", "sample.toml"]).unwrap();
    } else {
        eprintln!("Skipping TOML pre-commit formatting check: `taplo` not found on PATH");
        vee_git::run_git(root, &["add", "sample.rs"]).unwrap();
    }

    let commit = Command::new("git")
        .args(["commit", "-m", "format test"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        commit.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&commit.stderr)
    );

    let committed_rs = vee_git::run_git(root, &["show", "HEAD:sample.rs"]).unwrap();
    assert_eq!(
        committed_rs,
        "fn main() {\n    let x = 1 + 2;\n    println!(\"{}\", x);\n}\n"
    );

    if has_taplo {
        let committed_toml = vee_git::run_git(root, &["show", "HEAD:sample.toml"]).unwrap();
        assert_eq!(committed_toml, "[section]\nkey = \"value\"\nnum = 42\n");
    }

    let status =
        vee_git::run_git(root, &["status", "--porcelain", "--untracked-files=no"]).unwrap();
    assert!(
        status.trim().is_empty(),
        "working tree should be clean after hook re-stages formatted files, got: {status}"
    );

    // 2. Partially staged Rust file is skipped with a warning and unstaged edits stay intact.
    let partial_staged = "fn main() {\n    let x=1+2;\n}\n";
    let partial_unstaged = "fn main() {\n    let x=1+2;\n    let y=3+4;\n}\n";
    fs::write(&rs_path, partial_staged).unwrap();
    vee_git::run_git(root, &["add", "sample.rs"]).unwrap();
    fs::write(&rs_path, partial_unstaged).unwrap();

    let partial_commit = Command::new("git")
        .args(["commit", "-m", "partial stage test"])
        .current_dir(root)
        .output()
        .unwrap();
    assert!(
        partial_commit.status.success(),
        "partial commit failed: {}",
        String::from_utf8_lossy(&partial_commit.stderr)
    );
    let stderr = String::from_utf8_lossy(&partial_commit.stderr);
    assert!(
        stderr.contains("skipping partially staged file"),
        "expected partial-stage skip warning, got: {stderr}"
    );
    assert_eq!(
        fs::read_to_string(&rs_path).unwrap(),
        partial_unstaged,
        "unstaged edits must not be clobbered by pre-commit hook"
    );
}

#[cfg(windows)]
#[test]
fn format_script_and_hook_resolve_windows_cmd_shim_on_path() {
    let dir = setup_hook_repo();
    let root = dir.path();

    // Place a `taplo.cmd` shim (no `taplo` or `taplo.exe`) inside a directory with spaces.
    let shim_dir = root.join("shim bin");
    fs::create_dir_all(&shim_dir).unwrap();
    let shim_path = shim_dir.join("taplo.cmd");
    fs::write(
        &shim_path,
        concat!(
            "@ECHO off\r\n",
            "if not \"%~1\"==\"fmt\" exit /b 1\r\n",
            "if \"%~2\"==\"--check\" goto check\r\n",
            "(echo [section]& echo key = \"value\") > \"%~2\"\r\n",
            "exit /b 0\r\n",
            ":check\r\n",
            "findstr /C:\"key = \" \"%~3\" >NUL\r\n",
            "if errorlevel 1 exit /b 1\r\n",
            "exit /b 0\r\n",
        ),
    )
    .unwrap();

    let test_path = path_with_shim_replacing(&shim_dir, "taplo");
    let toml_path = root.join("sample.toml");
    fs::write(&toml_path, "[section]\nkey=\"value\"\n").unwrap();

    // 1. `format.sh --check` resolves `taplo.cmd` and propagates non-zero exit status.
    let check_fail = Command::new("sh")
        .args(["scripts/format.sh", "--check", "sample.toml"])
        .current_dir(root)
        .env("PATH", &test_path)
        .output()
        .unwrap();
    assert!(
        !check_fail.status.success(),
        "expected --check to fail on unformatted TOML"
    );
    let check_stderr = String::from_utf8_lossy(&check_fail.stderr);
    assert!(
        !check_stderr.contains("not found on PATH"),
        "expected taplo.cmd shim to be resolved, got stderr: {check_stderr}"
    );

    // 2. `git commit` triggers `.githooks/pre-commit` -> `scripts/format.sh` -> `taplo.cmd`.
    vee_git::run_git(root, &["add", "sample.toml"]).unwrap();
    let commit = Command::new("git")
        .args(["commit", "-m", "format via cmd shim"])
        .current_dir(root)
        .env("PATH", &test_path)
        .output()
        .unwrap();
    assert!(
        commit.status.success(),
        "git commit failed via taplo.cmd shim: {}",
        String::from_utf8_lossy(&commit.stderr)
    );

    let committed = vee_git::run_git(root, &["show", "HEAD:sample.toml"]).unwrap();
    let normalized = committed.replace("\r\n", "\n");
    assert_eq!(normalized, "[section]\nkey = \"value\"\n");
}

#[cfg(not(windows))]
#[test]
fn format_script_unix_ignores_cmd_shims_and_resolves_executables() {
    use std::os::unix::fs::PermissionsExt;

    let dir = setup_hook_repo();
    let root = dir.path();

    let shim_dir = root.join("shim bin");
    fs::create_dir_all(&shim_dir).unwrap();
    fs::write(shim_dir.join("taplo.cmd"), "#!/bin/sh\nexit 0\n").unwrap();
    fs::set_permissions(
        shim_dir.join("taplo.cmd"),
        fs::Permissions::from_mode(0o755),
    )
    .unwrap();

    let test_path = path_with_shim_replacing(&shim_dir, "taplo");
    let toml_path = root.join("sample.toml");
    fs::write(&toml_path, "[section]\nkey=\"value\"\n").unwrap();

    // On Unix, a `.cmd` file must NOT be treated as `taplo`.
    let missing = Command::new("sh")
        .args(["scripts/format.sh", "--check", "sample.toml"])
        .current_dir(root)
        .env("PATH", &test_path)
        .output()
        .unwrap();
    assert!(!missing.status.success());
    assert!(
        String::from_utf8_lossy(&missing.stderr).contains("not found on PATH"),
        "expected Unix format.sh to ignore taplo.cmd, got: {}",
        String::from_utf8_lossy(&missing.stderr)
    );

    // Placing an executable `taplo` script on PATH resolves and runs cleanly.
    let bin_path = shim_dir.join("taplo");
    fs::write(
        &bin_path,
        "#!/bin/sh\nprintf '[section]\\nkey = \"value\"\\n' > \"$2\"\n",
    )
    .unwrap();
    fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).unwrap();

    let ok = Command::new("sh")
        .args(["scripts/format.sh", "sample.toml"])
        .current_dir(root)
        .env("PATH", &test_path)
        .output()
        .unwrap();
    assert!(
        ok.status.success(),
        "expected Unix format.sh to run executable taplo: {}",
        String::from_utf8_lossy(&ok.stderr)
    );
    assert_eq!(
        fs::read_to_string(&toml_path).unwrap(),
        "[section]\nkey = \"value\"\n"
    );
}
