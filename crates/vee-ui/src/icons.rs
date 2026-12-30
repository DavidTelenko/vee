use crossterm::style::Color;
use vee_core::DiagnosticSeverity;

mod data {
    include!(concat!(env!("OUT_DIR"), "/icons_data.rs"));
}

/// A Nerd Font icon glyph paired with its `nvim-web-devicons` foreground color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevIcon {
    pub glyph: char,
    pub color: Color,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb { r, g, b }
}

pub(crate) const fn icon(glyph: char, r: u8, g: u8, b: u8) -> DevIcon {
    DevIcon {
        glyph,
        color: rgb(r, g, b),
    }
}

/// Default directory highlight color (matches Gruvbox bright green `#b8bb26` / `Directory`).
pub const DIR_COLOR: Color = rgb(0xb8, 0xbb, 0x26);

/// Default folder icon used by `oil.nvim` (`nf-fa-folder`, U+F07B).
pub const DIRECTORY_ICON: DevIcon = DevIcon {
    glyph: '\u{f07b}', // 
    color: DIR_COLOR,
};

/// Default file icon used by `oil.nvim` / `nvim-web-devicons` (`nf-fa-file_o`, U+F016).
pub const DEFAULT_FILE_ICON: DevIcon = icon('\u{f016}', 0x6d, 0x80, 0x86); // 

/// Symlink icon (`nf-oct-file_symlink_file`, U+F481).
pub const SYMLINK_ICON: DevIcon = icon('\u{f481}', 0x8e, 0xc0, 0x7c); // 

/// Git icon used for Fugitive buffers and git config files (`nf-dev-git`, U+E702).
pub const GIT_ICON: DevIcon = icon('\u{e702}', 0xf5, 0x4d, 0x27); // 

/// Diagnostic sign-column & popup icon matching Neovim's `vim.diagnostic.config` signs:
/// - Error: `󰅚` (`U+F015A`) / `E`
/// - Warning: `󰀪` (`U+F002A`) / `W`
/// - Info: `󰋽` (`U+F02FD`) / `I`
/// - Hint: `󰌶` (`U+F0336`) / `H`
pub const fn diagnostic_sign_icon(severity: DiagnosticSeverity, nerd_font: bool) -> char {
    match (severity, nerd_font) {
        (DiagnosticSeverity::Error, true) => '\u{f015a}', // 󰅚
        (DiagnosticSeverity::Warning, true) => '\u{f002a}', // 󰀪
        (DiagnosticSeverity::Info, true) => '\u{f02fd}',  // 󰋽
        (DiagnosticSeverity::Hint, true) => '\u{f0336}',  // 󰌶
        (DiagnosticSeverity::Error, false) => 'E',
        (DiagnosticSeverity::Warning, false) => 'W',
        (DiagnosticSeverity::Info, false) => 'I',
        (DiagnosticSeverity::Hint, false) => 'H',
    }
}

#[inline]
fn lookup_icon(table: &[(&str, DevIcon)], key: &str) -> Option<DevIcon> {
    table
        .binary_search_by_key(&key, |(k, _)| *k)
        .ok()
        .map(|i| table[i].1)
}

#[inline]
fn lookup_ext(ext: &str) -> Option<DevIcon> {
    if let Some(ic) = lookup_icon(data::ICONS_BY_EXTENSION, ext) {
        return Some(ic);
    }
    if ext.bytes().any(|b| b.is_ascii_uppercase()) {
        let lower = ext.to_ascii_lowercase();
        return lookup_icon(data::ICONS_BY_EXTENSION, &lower);
    }
    None
}

/// Iterates multi-dotted extensions from longest to shortest (matching `nvim-web-devicons`
/// `iterate_multi_dotted_extension`: e.g. `app.spec.ts` -> `spec.ts`, then `ts`).
fn lookup_multi_dotted_extension(basename: &str) -> Option<DevIcon> {
    // Skip a leading dot on dotfiles (e.g. `.gitignore` has no extension unless it has another dot)
    let search_start = if basename.starts_with('.') { 1 } else { 0 };
    let mut rest = &basename[search_start..];
    while let Some(dot) = rest.find('.') {
        let ext = &rest[dot + 1..];
        if ext.is_empty() {
            break;
        }
        if let Some(ic) = lookup_ext(ext) {
            return Some(ic);
        }
        rest = ext;
    }
    None
}

/// Returns the Nerd Font icon for a directory entry (e.g. `../`, `src/`).
pub fn directory_icon(_name: &str) -> DevIcon {
    DIRECTORY_ICON
}

/// Returns the Nerd Font icon for an oil entry (directory or file).
pub fn icon_for_entry(name: &str, is_dir: bool) -> DevIcon {
    if is_dir {
        directory_icon(name)
    } else {
        file_icon(name)
    }
}

/// Looks up the Nerd Font icon and color for a filename/path, mirroring `nvim-web-devicons`
/// across all 795 built-in filename, extension (including multi-dotted), OS, DE, and WM icons.
pub fn file_icon(path_or_name: &str) -> DevIcon {
    let trimmed = path_or_name.trim().trim_end_matches('/');
    if trimmed.starts_with("fugitive://") {
        return GIT_ICON;
    }
    let basename = trimmed.rsplit('/').next().unwrap_or(trimmed);
    if basename.is_empty() {
        return DEFAULT_FILE_ICON;
    }

    let lower = basename.to_ascii_lowercase();

    // 1. Filename table (lowercased keys, matching `nvim-web-devicons`)
    if let Some(ic) = lookup_icon(data::ICONS_BY_FILENAME, &lower) {
        return ic;
    }

    // 2. Multi-dotted & single extension lookup (exact case first for `R`/`Dockerfile`, then lower)
    if let Some(ic) = lookup_multi_dotted_extension(basename) {
        return ic;
    }

    // 3. Direct key match against extension / OS / DE / WM tables (non-strict fallback)
    if let Some(ic) = lookup_ext(basename)
        .or_else(|| lookup_icon(data::ICONS_BY_OS, &lower))
        .or_else(|| lookup_icon(data::ICONS_BY_DE, &lower))
        .or_else(|| lookup_icon(data::ICONS_BY_WM, &lower))
    {
        return ic;
    }

    DEFAULT_FILE_ICON
}

/// Looks up the Nerd Font icon for a Neovim filetype / language name (e.g. `"rust"`, `"typescriptreact"`).
pub fn filetype_icon(filetype: &str) -> DevIcon {
    let lower = filetype.trim().to_ascii_lowercase();
    if let Ok(idx) = data::FILETYPE_TO_KEY.binary_search_by_key(&lower.as_str(), |(k, _)| *k) {
        let key = data::FILETYPE_TO_KEY[idx].1;
        if let Some(ic) = lookup_icon(data::ICONS_BY_FILENAME, &key.to_ascii_lowercase())
            .or_else(|| lookup_ext(key))
            .or_else(|| lookup_icon(data::ICONS_BY_OS, &key.to_ascii_lowercase()))
        {
            return ic;
        }
    }
    if let Some(ic) = lookup_ext(&lower) {
        return ic;
    }
    DEFAULT_FILE_ICON
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_sorted<T>(slice: &[(&str, T)], name: &str) {
        for pair in slice.windows(2) {
            assert!(
                pair[0].0 < pair[1].0,
                "{name} not strictly sorted: {:?} >= {:?}",
                pair[0].0,
                pair[1].0
            );
        }
    }

    #[test]
    fn static_tables_are_sorted_and_complete() {
        assert_sorted(data::ICONS_BY_FILENAME, "ICONS_BY_FILENAME");
        assert_sorted(data::ICONS_BY_EXTENSION, "ICONS_BY_EXTENSION");
        assert_sorted(data::ICONS_BY_OS, "ICONS_BY_OS");
        assert_sorted(data::ICONS_BY_DE, "ICONS_BY_DE");
        assert_sorted(data::ICONS_BY_WM, "ICONS_BY_WM");
        assert_sorted(data::FILETYPE_TO_KEY, "FILETYPE_TO_KEY");

        assert!(data::ICONS_BY_FILENAME.len() >= 200);
        assert!(data::ICONS_BY_EXTENSION.len() >= 450);
        assert!(data::FILETYPE_TO_KEY.len() >= 200);
    }

    #[test]
    fn resolves_directory_and_common_file_icons() {
        assert_eq!(directory_icon("src"), DIRECTORY_ICON);
        assert_eq!(icon_for_entry("../", true), DIRECTORY_ICON);

        assert_eq!(file_icon("main.rs").glyph, '\u{e68b}');
        assert_eq!(file_icon("nested/path/lib.rs").glyph, '\u{e68b}');
        assert_eq!(file_icon("Cargo.toml").glyph, '\u{e6b2}');
        assert_eq!(file_icon("Dockerfile").glyph, '\u{f0868}');
        assert_eq!(file_icon(".gitignore").glyph, '\u{e702}');
        assert_eq!(file_icon("fugitive://status"), GIT_ICON);
        assert_eq!(file_icon("fugitive://diff/src/main.rs"), GIT_ICON);
        assert_eq!(file_icon("fugitive://commit"), GIT_ICON);
        assert_eq!(file_icon("fugitive://log"), GIT_ICON);
        assert_eq!(file_icon("README.md").glyph, '\u{f00ba}');
        assert_eq!(file_icon("script.PY").glyph, '\u{e606}');
        assert_eq!(file_icon("app.tsx").glyph, '\u{e7ba}');
        assert_eq!(file_icon("unknown_file_without_ext"), DEFAULT_FILE_ICON);

        // Multi-dotted compound extensions from nvim-web-devicons
        assert_ne!(file_icon("types.d.ts"), file_icon("index.ts"));
        assert_ne!(file_icon("app.spec.ts"), file_icon("app.ts"));
        assert_ne!(file_icon("view.blade.php"), file_icon("index.php"));

        // Additional languages supported by nvim-web-devicons
        assert_ne!(file_icon("flake.nix"), DEFAULT_FILE_ICON);
        assert_ne!(file_icon("main.zig"), DEFAULT_FILE_ICON);
        assert_ne!(file_icon("app.gleam"), DEFAULT_FILE_ICON);
        assert_ne!(file_icon("stats.R"), DEFAULT_FILE_ICON);

        // Filetype lookup
        assert_eq!(filetype_icon("rust"), file_icon("main.rs"));
        assert_eq!(filetype_icon("typescriptreact"), file_icon("app.tsx"));
    }
}
