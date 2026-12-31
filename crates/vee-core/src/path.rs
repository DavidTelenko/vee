//! Unified cross-platform path boundary module.
//!
//! All OS paths entering `vee` (CLI args, `current_dir`, `canonicalize`, env vars,
//! `file://` URIs, `git`, `zoxide`, `fff`, `read_link`) are normalized here once into
//! canonical forward-slash paths (with Windows `\\?\` verbatim prefixes stripped and
//! ASCII drive letters uppercased). Thereafter the entire editor treats paths uniformly
//! with `/` separators like Linux, converting back to native OS separators via
//! [`to_os_path`] / [`to_os_path_string`] only at OS/shell output boundaries.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Normalizes a Windows path string into canonical forward-slash form:
/// - Strips `\\?\UNC\` -> `//` and `\\?\` -> `""`
/// - Replaces all `\` with `/`
/// - Uppercases ASCII drive letter prefix (`c:/...` -> `C:/...`, `c:...` -> `C:...`)
/// - Lexically cleans `.`, `..`, duplicate `/`, and trailing `/` (while preserving
///   roots `/`, `C:/`, and UNC share roots `//server/share`)
pub fn normalize_windows_path_str(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }

    // 1. Strip Windows verbatim prefixes (`\\?\UNC\...` and `\\?\...`), also accepting
    //    already-slashed equivalents (`//?/UNC/...` and `//?/...`).
    let (forced_unc, body) = if let Some(rest) = raw
        .strip_prefix(r"\\?\UNC\")
        .or_else(|| raw.strip_prefix(r"\\?\unc\"))
        .or_else(|| raw.strip_prefix("//?/UNC/"))
        .or_else(|| raw.strip_prefix("//?/unc/"))
    {
        (true, rest)
    } else if let Some(rest) = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
    {
        (false, rest)
    } else {
        (false, raw)
    };

    // 2. Replace all backslashes with forward slashes.
    let slashed: std::borrow::Cow<'_, str> = if body.contains('\\') {
        std::borrow::Cow::Owned(body.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(body)
    };
    let s = slashed.as_ref();

    // 3. Identify prefix / root kind.
    if forced_unc || s.starts_with("//") {
        let rest = s.trim_start_matches('/');
        let mut parts = rest.split('/').filter(|p| !p.is_empty());
        let Some(server) = parts.next() else {
            return "//".to_string();
        };
        let Some(share) = parts.next() else {
            return format!("//{server}");
        };
        let mut segs: Vec<&str> = Vec::new();
        for part in parts {
            match part {
                "." => {}
                ".." => {
                    segs.pop();
                }
                normal => segs.push(normal),
            }
        }
        let mut out = format!("//{server}/{share}");
        for seg in segs {
            out.push('/');
            out.push_str(seg);
        }
        return out;
    }

    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = bytes[0].to_ascii_uppercase() as char;
        let after_colon = &s[2..];
        let is_rooted = after_colon.starts_with('/');
        let mut segs: Vec<&str> = Vec::new();
        for part in after_colon.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if is_rooted || segs.last().is_some_and(|&prev| prev != "..") {
                        segs.pop();
                    } else {
                        segs.push("..");
                    }
                }
                normal => segs.push(normal),
            }
        }
        let mut out = String::with_capacity(s.len().max(3));
        out.push(drive);
        out.push(':');
        if is_rooted {
            out.push('/');
        }
        for (i, seg) in segs.iter().enumerate() {
            if i > 0 {
                out.push('/');
            }
            out.push_str(seg);
        }
        return out;
    }

    normalize_unix_path_str(s)
}

/// Normalizes a Unix-style path string lexically (cleans `.`, `..`, duplicate `/`,
/// and trailing `/` while preserving root `/` and relative `..` segments).
/// Preserves literal `\` characters on Unix since they are valid filename bytes.
pub fn normalize_unix_path_str(raw: &str) -> String {
    if raw.is_empty() {
        return String::new();
    }

    let is_rooted = raw.starts_with('/');
    let mut segs: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if is_rooted || segs.last().is_some_and(|&prev| prev != "..") {
                    segs.pop();
                } else {
                    segs.push("..");
                }
            }
            normal => segs.push(normal),
        }
    }

    if is_rooted {
        if segs.is_empty() {
            "/".to_string()
        } else {
            let mut out = String::with_capacity(raw.len());
            for seg in segs {
                out.push('/');
                out.push_str(seg);
            }
            out
        }
    } else if segs.is_empty() {
        ".".to_string()
    } else {
        segs.join("/")
    }
}

/// Entry boundary: normalizes any OS `Path` into internal canonical forward-slash form.
///
/// - On Windows: strips `\\?\` / `\\?\UNC\`, converts `\` -> `/`, uppercases ASCII drive
///   letters, and lexically cleans `.` / `..` / redundant separators.
/// - On Unix: lexically cleans `.` / `..` / redundant `/` without disturbing valid `\` bytes.
pub fn normalize_path(path: impl AsRef<Path>) -> PathBuf {
    let p = path.as_ref();
    if p.as_os_str().is_empty() {
        return PathBuf::new();
    }
    if let Some(s) = p.to_str() {
        #[cfg(windows)]
        {
            return PathBuf::from(normalize_windows_path_str(s));
        }
        #[cfg(not(windows))]
        {
            return PathBuf::from(normalize_unix_path_str(s));
        }
    }
    // Non-UTF-8 fallback: lexical component cleanup.
    use std::path::Component;
    let mut out = PathBuf::new();
    let mut is_rooted = false;
    let mut normal_depth = 0usize;
    for comp in p.components() {
        match comp {
            Component::Prefix(pre) => out.push(pre.as_os_str()),
            Component::RootDir => {
                is_rooted = true;
                out.push(comp.as_os_str());
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if normal_depth > 0 {
                    out.pop();
                    normal_depth -= 1;
                } else if !is_rooted {
                    out.push(comp.as_os_str());
                }
            }
            Component::Normal(seg) => {
                out.push(seg);
                normal_depth += 1;
            }
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

/// Entry boundary for `std::fs::canonicalize`: resolves symlinks / short paths on disk
/// and normalizes the result (never returning Windows `\\?\` verbatim paths or `\`).
pub fn try_canonicalize_path(path: impl AsRef<Path>) -> std::io::Result<PathBuf> {
    std::fs::canonicalize(path.as_ref()).map(normalize_path)
}

/// Resolves `path` via `std::fs::canonicalize` when it exists on disk, falling back to
/// [`normalize_path`]. Always returns a clean forward-slash path without `\\?\`.
pub fn canonicalize_path(path: impl AsRef<Path>) -> PathBuf {
    let p = path.as_ref();
    if p.as_os_str().is_empty() {
        return PathBuf::new();
    }
    match std::fs::canonicalize(p) {
        Ok(canon) => normalize_path(canon),
        Err(_) => normalize_path(p),
    }
}

/// Canonicalizes `path` if it exists; otherwise canonicalizes its nearest existing ancestor
/// and appends the remaining normalized segments with `/`.
pub fn canonicalize_existing_or_parent(path: impl AsRef<Path>) -> PathBuf {
    let norm = normalize_path(path.as_ref());
    if norm.as_os_str().is_empty() {
        return norm;
    }
    if let Ok(canon) = try_canonicalize_path(&norm) {
        return canon;
    }
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    let mut cur = norm.as_path();
    while let Some(name) = cur.file_name() {
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        tail.push(name.to_os_string());
        if let Ok(canon_parent) = try_canonicalize_path(parent) {
            let mut out = canon_parent;
            for seg in tail.into_iter().rev() {
                out = join_path(&out, Path::new(&seg));
            }
            return out;
        }
        cur = parent;
    }
    norm
}

/// Entry boundary for `std::env::current_dir`, returning a normalized forward-slash path.
pub fn current_dir() -> std::io::Result<PathBuf> {
    std::env::current_dir().map(normalize_path)
}

/// Joins `base` and `child` while preserving forward-slash `/` separators on all platforms.
/// If `child` is absolute, returns `normalize_path(child)`.
pub fn join_path(base: impl AsRef<Path>, child: impl AsRef<Path>) -> PathBuf {
    let base = base.as_ref();
    let child = child.as_ref();
    if child.as_os_str().is_empty() {
        return normalize_path(base);
    }
    if base.as_os_str().is_empty() {
        return normalize_path(child);
    }
    if let (Some(b), Some(c)) = (base.to_str(), child.to_str()) {
        #[cfg(windows)]
        {
            let norm_c = normalize_windows_path_str(c);
            if Path::new(&norm_c).is_absolute() {
                return PathBuf::from(norm_c);
            }
            let norm_b = normalize_windows_path_str(b);
            let joined = if norm_b.ends_with('/') {
                format!("{norm_b}{norm_c}")
            } else {
                format!("{norm_b}/{norm_c}")
            };
            return PathBuf::from(normalize_windows_path_str(&joined));
        }
        #[cfg(not(windows))]
        {
            let norm_c = normalize_unix_path_str(c);
            if norm_c.starts_with('/') {
                return PathBuf::from(norm_c);
            }
            let norm_b = normalize_unix_path_str(b);
            let joined = if norm_b.ends_with('/') {
                format!("{norm_b}{norm_c}")
            } else {
                format!("{norm_b}/{norm_c}")
            };
            return PathBuf::from(normalize_unix_path_str(&joined));
        }
    }
    normalize_path(base.join(child))
}

/// Returns the forward-slash display string of `path` (normalized so Windows `\\?\`
/// prefixes and `\` separators never appear in UI, URLs, or logs).
pub fn display_path(path: impl AsRef<Path>) -> String {
    let p = path.as_ref();
    #[cfg(windows)]
    {
        if let Some(s) = p.to_str() {
            return normalize_windows_path_str(s);
        }
        normalize_windows_path_str(&p.to_string_lossy())
    }
    #[cfg(not(windows))]
    {
        p.to_string_lossy().into_owned()
    }
}

/// Strips `base` from `path` using normalized forward-slash paths.
/// Returns `Some(PathBuf::new())` when `path` equals `base`.
/// On Windows, compares path segments ASCII case-insensitively and handles raw `\\?\` / `\`.
pub fn strip_prefix_normalized(path: impl AsRef<Path>, base: impl AsRef<Path>) -> Option<PathBuf> {
    let p = path.as_ref();
    let b = base.as_ref();
    let norm_p = normalize_path(p);
    let norm_b = normalize_path(b);

    if let Ok(rel) = norm_p.strip_prefix(&norm_b) {
        return Some(if rel.as_os_str().is_empty() {
            PathBuf::new()
        } else {
            normalize_path(rel)
        });
    }

    #[cfg(windows)]
    {
        if let (Some(ps), Some(bs)) = (norm_p.to_str(), norm_b.to_str()) {
            return strip_prefix_windows_str(ps, bs).map(PathBuf::from);
        }
    }

    None
}

/// Case-insensitive forward-slash prefix stripping for already-normalized Windows path strings.
pub fn strip_prefix_windows_str(norm_path: &str, norm_base: &str) -> Option<String> {
    let p = normalize_windows_path_str(norm_path);
    let b = normalize_windows_path_str(norm_base);
    if b.is_empty() {
        return Some(p);
    }
    if p.eq_ignore_ascii_case(&b) {
        return Some(String::new());
    }
    let b_trimmed = b.trim_end_matches('/');
    if p.len() > b_trimmed.len()
        && p.is_char_boundary(b_trimmed.len())
        && p[..b_trimmed.len()].eq_ignore_ascii_case(b_trimmed)
        && p.as_bytes()[b_trimmed.len()] == b'/'
    {
        return Some(p[b_trimmed.len() + 1..].to_string());
    }
    None
}

/// Formats `path` relative to `root` with `/` separators if `path` is under `root`,
/// otherwise returns [`display_path(path)`].
pub fn relative_display_path(path: impl AsRef<Path>, root: impl AsRef<Path>) -> String {
    let path = path.as_ref();
    let root = root.as_ref();
    if let Some(rel) = strip_prefix_normalized(path, root) {
        return display_path(&rel);
    }
    display_path(path)
}

/// Returns `true` if `a` and `b` refer to the same path (normalized fast path with
/// `canonicalize_path` fallback for symlinks / Windows short paths).
pub fn paths_equal(a: impl AsRef<Path>, b: impl AsRef<Path>) -> bool {
    let a = a.as_ref();
    let b = b.as_ref();
    let na = normalize_path(a);
    let nb = normalize_path(b);
    if na == nb {
        return true;
    }
    #[cfg(windows)]
    if let (Some(sa), Some(sb)) = (na.to_str(), nb.to_str())
        && sa.eq_ignore_ascii_case(sb)
    {
        return true;
    }
    match (try_canonicalize_path(&na), try_canonicalize_path(&nb)) {
        (Ok(ca), Ok(cb)) => {
            if ca == cb {
                return true;
            }
            #[cfg(windows)]
            if let (Some(sa), Some(sb)) = (ca.to_str(), cb.to_str()) {
                return sa.eq_ignore_ascii_case(sb);
            }
            false
        }
        _ => false,
    }
}

/// Output boundary: converts an internal forward-slash path to a native OS path
/// (`/` -> `\` on Windows; no-op on Unix) for OS/shell tools that require native separators
/// (e.g., `cmd.exe`, `start`, `zoxide add`, subprocess `current_dir`, Windows symlinks).
pub fn to_os_path(path: impl AsRef<Path>) -> PathBuf {
    #[cfg(windows)]
    {
        let p = path.as_ref();
        if let Some(s) = p.to_str() {
            return PathBuf::from(to_windows_os_path_str(s));
        }
        p.to_path_buf()
    }
    #[cfg(not(windows))]
    {
        path.as_ref().to_path_buf()
    }
}

/// Output boundary returning a native OS path string (`/` -> `\` on Windows; no-op on Unix).
pub fn to_os_path_string(path: impl AsRef<Path>) -> String {
    to_os_path(path).to_string_lossy().into_owned()
}

/// Pure Windows output conversion (`/` -> `\`) for cross-platform testing.
pub fn to_windows_os_path_str(path: &str) -> String {
    path.replace('/', "\\")
}

/// Reads a non-empty environment variable as a normalized path.
pub fn env_path(key: &str) -> Option<PathBuf> {
    std::env::var_os(key)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .map(normalize_path)
}

/// Returns the user's home directory (`$HOME`, falling back to `%USERPROFILE%`),
/// normalized to forward slashes at entry.
pub fn home_dir() -> Option<PathBuf> {
    env_path("HOME").or_else(|| env_path("USERPROFILE"))
}

/// Normalizes an optional `OsStr` environment variable value into a normalized `PathBuf`.
pub fn normalize_os_str(val: &OsStr) -> PathBuf {
    normalize_path(Path::new(val))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_verbatim_and_backslash_normalization() {
        assert_eq!(
            normalize_windows_path_str(r"\\?\C:\Users\dev\projects\vee"),
            "C:/Users/dev/projects/vee"
        );
        assert_eq!(normalize_windows_path_str(r"\\?\c:\"), "C:/");
        assert_eq!(
            normalize_windows_path_str(r"\\?\UNC\server\share\dir\file.rs"),
            "//server/share/dir/file.rs"
        );
        assert_eq!(
            normalize_windows_path_str(r"\\server\share\a\..\b\"),
            "//server/share/b"
        );
        assert_eq!(
            normalize_windows_path_str(r"\\server\share\..\..\x"),
            "//server/share/x"
        );
        assert_eq!(
            normalize_windows_path_str(r"c:\Users\dev\.\sub\..\main.rs"),
            "C:/Users/dev/main.rs"
        );
        assert_eq!(normalize_windows_path_str(r"c:\"), "C:/");
        assert_eq!(normalize_windows_path_str("c:///"), "C:/");
        assert_eq!(normalize_windows_path_str("C:/.."), "C:/");
        assert_eq!(normalize_windows_path_str(r"src\main.rs"), "src/main.rs");
        assert_eq!(normalize_windows_path_str(r".\src\main.rs"), "src/main.rs");
        assert_eq!(normalize_windows_path_str(r"..\..\a\b"), "../../a/b");
        assert_eq!(normalize_windows_path_str("."), ".");
        assert_eq!(normalize_windows_path_str(""), "");
    }

    #[test]
    fn unix_lexical_normalization_preserves_backslashes() {
        assert_eq!(normalize_unix_path_str(""), "");
        assert_eq!(normalize_unix_path_str("/"), "/");
        assert_eq!(normalize_unix_path_str("///a//b/./c/../d/"), "/a/b/d");
        assert_eq!(normalize_unix_path_str("/.."), "/");
        assert_eq!(normalize_unix_path_str("../../a"), "../../a");
        assert_eq!(normalize_unix_path_str("./a/b"), "a/b");
        assert_eq!(normalize_unix_path_str("a/.."), ".");
        assert_eq!(normalize_unix_path_str("."), ".");
        assert_eq!(
            normalize_unix_path_str("/tmp/file\\with\\slash"),
            "/tmp/file\\with\\slash"
        );
    }

    #[test]
    fn windows_strip_prefix_handles_verbatim_and_case() {
        assert_eq!(
            strip_prefix_windows_str(r"\\?\C:\Users\dev\repo", r"C:\Users\dev\repo").as_deref(),
            Some("")
        );
        assert_eq!(
            strip_prefix_windows_str(r"\\?\C:\Users\dev\repo\src\main.rs", "c:/users/dev/repo")
                .as_deref(),
            Some("src/main.rs")
        );
        assert_eq!(
            strip_prefix_windows_str(r"C:\Users\dev\repo-other\a.rs", "C:/Users/dev/repo"),
            None
        );
        assert_eq!(
            strip_prefix_windows_str(r"C:\foo\bar", "C:/").as_deref(),
            Some("foo/bar")
        );
        assert_eq!(
            strip_prefix_windows_str(r"\\?\C:\", "C:/").as_deref(),
            Some("")
        );
    }

    #[test]
    fn windows_output_conversion() {
        assert_eq!(
            to_windows_os_path_str("C:/Users/dev/repo/src/main.rs"),
            r"C:\Users\dev\repo\src\main.rs"
        );
        assert_eq!(
            to_windows_os_path_str("//server/share/file.txt"),
            r"\\server\share\file.txt"
        );
    }

    #[test]
    fn canonicalize_and_join_never_contain_backslashes_or_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let canon = canonicalize_path(dir.path());
        let s = canon.to_string_lossy();
        assert!(
            !s.starts_with(r"\\?\"),
            "canonicalize_path leaked verbatim prefix: {s}"
        );
        #[cfg(windows)]
        assert!(
            !s.contains('\\'),
            "canonicalize_path leaked backslash on Windows: {s}"
        );

        let sub = join_path(&canon, "crates/vee-core/src");
        let sub_s = sub.to_string_lossy();
        #[cfg(windows)]
        assert!(
            !sub_s.contains('\\'),
            "join_path leaked backslash on Windows: {sub_s}"
        );
        assert_eq!(
            strip_prefix_normalized(&sub, &canon).as_deref(),
            Some(Path::new("crates/vee-core/src"))
        );
        assert_eq!(
            strip_prefix_normalized(&canon, &canon).as_deref(),
            Some(Path::new(""))
        );
    }
}
