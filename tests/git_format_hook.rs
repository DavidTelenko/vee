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
    Command::new(tool)
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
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
