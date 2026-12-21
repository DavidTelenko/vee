use std::path::Path;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=.githooks/pre-commit");

    if !Path::new(".githooks/pre-commit").is_file() || !Path::new(".git").exists() {
        return;
    }

    if let Some(config_path) = git_output(&["rev-parse", "--git-path", "config"])
        && Path::new(&config_path).is_file()
    {
        println!("cargo:rerun-if-changed={config_path}");
    }

    let hooks_path = git_output(&["config", "--local", "--get", "core.hooksPath"]);
    if hooks_path.as_deref().is_some_and(|v| !v.is_empty()) {
        return;
    }

    let _ = Command::new("git")
        .args(["config", "--local", "core.hooksPath", ".githooks"])
        .status();
}

fn git_output(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}
