//! Build-time codegen for `icons_data.rs` directly from the vendored
//! `vendor/nvim-web-devicons/lua/nvim-web-devicons` tables (zero external build-dependencies).

use std::collections::BTreeMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest_dir =
        PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR set by cargo"));
    let src_dir = manifest_dir.join("../../vendor/nvim-web-devicons/lua/nvim-web-devicons");
    let default_dir = src_dir.join("default");

    println!("cargo:rerun-if-changed=build.rs");
    if !default_dir.is_dir() {
        panic!(
            "Vendored nvim-web-devicons directory not found at `{}`. \
             Run `git submodule update --init --recursive`.",
            default_dir.display()
        );
    }

    let filename_lua = default_dir.join("icons_by_filename.lua");
    let extension_lua = default_dir.join("icons_by_file_extension.lua");
    let os_lua = default_dir.join("icons_by_operating_system.lua");
    let de_lua = default_dir.join("icons_by_desktop_environment.lua");
    let wm_lua = default_dir.join("icons_by_window_manager.lua");
    let filetypes_lua = src_dir.join("filetypes.lua");

    for path in [
        &filename_lua,
        &extension_lua,
        &os_lua,
        &de_lua,
        &wm_lua,
        &filetypes_lua,
    ] {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let by_filename = parse_icon_table(&filename_lua, true);
    let by_ext = parse_icon_table(&extension_lua, false);
    let by_os = parse_icon_table(&os_lua, true);
    let by_de = parse_icon_table(&de_lua, true);
    let by_wm = parse_icon_table(&wm_lua, true);
    let filetypes = parse_filetypes(&filetypes_lua);

    assert!(
        !by_filename.is_empty() && !by_ext.is_empty() && !filetypes.is_empty(),
        "Parsed empty devicons tables from `{}`",
        src_dir.display()
    );

    let mut out = String::with_capacity(64 * 1024);
    out.push_str(
        "// @generated at build time by crates/vee-ui/build.rs from vendor/nvim-web-devicons.\n",
    );
    out.push_str("use super::{DevIcon, icon};\n\n");
    emit_icon_slice(&mut out, "ICONS_BY_FILENAME", &by_filename);
    out.push('\n');
    emit_icon_slice(&mut out, "ICONS_BY_EXTENSION", &by_ext);
    out.push('\n');
    emit_icon_slice(&mut out, "ICONS_BY_OS", &by_os);
    out.push('\n');
    emit_icon_slice(&mut out, "ICONS_BY_DE", &by_de);
    out.push('\n');
    emit_icon_slice(&mut out, "ICONS_BY_WM", &by_wm);
    out.push('\n');
    emit_ft_slice(&mut out, "FILETYPE_TO_KEY", &filetypes);

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR set by cargo"));
    let out_path = out_dir.join("icons_data.rs");
    fs::write(&out_path, out).unwrap_or_else(|e| panic!("write {}: {e}", out_path.display()));
}

fn parse_icon_table(path: &Path, lowercase_keys: bool) -> BTreeMap<String, (char, u8, u8, u8)> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let mut entries = BTreeMap::new();

    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(after_bracket) = trimmed.strip_prefix("[\"") else {
            continue;
        };
        let Some((raw_key, rest)) = after_bracket.split_once("\"]") else {
            continue;
        };
        let Some(body_start) = rest.find('{') else {
            continue;
        };
        let body = &rest[body_start..];
        let Some(icon_str) = extract_field_string(body, "icon") else {
            continue;
        };
        let Some(color_str) = extract_field_string(body, "color") else {
            continue;
        };
        let mut chars = icon_str.chars();
        let glyph = chars
            .next()
            .unwrap_or_else(|| panic!("Empty icon glyph for {raw_key:?} in {}", path.display()));
        assert!(
            chars.next().is_none(),
            "Expected 1-char icon for {raw_key:?} in {}, got {icon_str:?}",
            path.display()
        );
        let hex = color_str.strip_prefix('#').unwrap_or_else(|| {
            panic!(
                "Expected #RRGGBB color for {raw_key:?} in {}, got {color_str:?}",
                path.display()
            )
        });
        assert_eq!(
            hex.len(),
            6,
            "Expected 6-digit hex color for {raw_key:?} in {}, got {color_str:?}",
            path.display()
        );
        let r = u8::from_str_radix(&hex[0..2], 16).expect("valid hex red");
        let g = u8::from_str_radix(&hex[2..4], 16).expect("valid hex green");
        let b = u8::from_str_radix(&hex[4..6], 16).expect("valid hex blue");

        let key = if lowercase_keys {
            raw_key.to_ascii_lowercase()
        } else {
            raw_key.to_string()
        };
        entries.insert(key, (glyph, r, g, b));
    }

    entries
}

fn parse_filetypes(path: &Path) -> BTreeMap<String, String> {
    let text = fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let mut entries = BTreeMap::new();

    for line in text.lines() {
        let trimmed = line.trim_start();
        let Some(after_bracket) = trimmed.strip_prefix("[\"") else {
            continue;
        };
        let Some((raw_ft, rest)) = after_bracket.split_once("\"]") else {
            continue;
        };
        let Some(after_eq) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let rhs = after_eq.trim_start();
        let Some(after_q) = rhs.strip_prefix('"') else {
            continue;
        };
        let Some((val, _)) = after_q.split_once('"') else {
            continue;
        };
        entries.insert(raw_ft.to_ascii_lowercase(), val.to_string());
    }

    entries
}

fn extract_field_string<'a>(body: &'a str, field: &str) -> Option<&'a str> {
    let mut search_from = 0usize;
    while let Some(rel) = body[search_from..].find(field) {
        let pos = search_from + rel;
        search_from = pos + field.len();
        if pos > 0 {
            let prev = body.as_bytes()[pos - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' {
                continue;
            }
        }
        let rest = body[pos + field.len()..].trim_start();
        let Some(after_eq) = rest.strip_prefix('=') else {
            continue;
        };
        let rhs = after_eq.trim_start();
        let Some(after_q) = rhs.strip_prefix('"') else {
            continue;
        };
        let (val, _) = after_q.split_once('"')?;
        return Some(val);
    }
    None
}

fn emit_icon_slice(out: &mut String, name: &str, items: &BTreeMap<String, (char, u8, u8, u8)>) {
    let _ = writeln!(out, "pub(crate) const {name}: &[(&str, DevIcon)] = &[");
    for (key, &(glyph, r, g, b)) in items {
        let cp = glyph as u32;
        let _ = writeln!(
            out,
            "    ({key:?}, icon('\\u{{{cp:x}}}', 0x{r:02x}, 0x{g:02x}, 0x{b:02x})),"
        );
    }
    out.push_str("];\n");
}

fn emit_ft_slice(out: &mut String, name: &str, items: &BTreeMap<String, String>) {
    let _ = writeln!(out, "pub(crate) const {name}: &[(&str, &str)] = &[");
    for (ft, key) in items {
        let _ = writeln!(out, "    ({ft:?}, {key:?}),");
    }
    out.push_str("];\n");
}
