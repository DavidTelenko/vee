use crossterm::style::Color;

/// A Nerd Font icon glyph paired with its `nvim-web-devicons` foreground color.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevIcon {
    pub glyph: char,
    pub color: Color,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb { r, g, b }
}

const fn icon(glyph: char, r: u8, g: u8, b: u8) -> DevIcon {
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

/// Looks up the Nerd Font icon and color for a filename/path, mirroring `nvim-web-devicons`.
pub fn file_icon(path_or_name: &str) -> DevIcon {
    let trimmed = path_or_name.trim().trim_end_matches('/');
    if trimmed.starts_with("fugitive://") {
        return GIT_ICON;
    }
    let basename = trimmed.rsplit('/').next().unwrap_or(trimmed);
    if basename.is_empty() {
        return DEFAULT_FILE_ICON;
    }

    // 1. Exact filename matches (case-sensitive, then case-insensitive)
    if let Some(ic) = icon_by_exact_filename(basename) {
        return ic;
    }
    let lower = basename.to_ascii_lowercase();
    if let Some(ic) = icon_by_lower_filename(&lower) {
        return ic;
    }

    // 2. Extension matches (ignore leading dot on dotfiles like `.bashrc`)
    if let Some(dot) = lower.rfind('.')
        && dot > 0
        && dot + 1 < lower.len()
        && let Some(ic) = icon_by_extension(&lower[dot + 1..])
    {
        return ic;
    }

    DEFAULT_FILE_ICON
}

fn icon_by_exact_filename(name: &str) -> Option<DevIcon> {
    let ic = match name {
        "Cargo.toml" => icon('\u{e6b2}', 0x9c, 0x42, 0x21),     // 
        "Cargo.lock" => icon('\u{e6b2}', 0x9c, 0x42, 0x21),     // 
        "CMakeLists.txt" => icon('\u{e794}', 0xdc, 0xe3, 0xeb), // 
        "Dockerfile" | "Containerfile" => icon('\u{f308}', 0x45, 0x8e, 0xe6), // 
        "Makefile" | "GNUmakefile" => icon('\u{e779}', 0x6d, 0x80, 0x86),     // 
        "Justfile" | "justfile" => icon('\u{f0ad}', 0x6d, 0x80, 0x86),        // 
        "LICENSE" | "COPYING" => icon('\u{e60a}', 0xcb, 0xcb, 0x41),          // 
        "README" | "README.md" | "README.txt" => icon('\u{f48a}', 0xed, 0xed, 0xed), // 
        "Gemfile" | "Rakefile" => icon('\u{e791}', 0x70, 0x15, 0x16),         // 
        "Vagrantfile" => icon('\u{f2b8}', 0x15, 0x63, 0xff),                  // 
        "BUILD" | "BUILD.bazel" | "WORKSPACE" => icon('\u{e63a}', 0x89, 0xe0, 0x51), // 
        _ => return None,
    };
    Some(ic)
}

fn icon_by_lower_filename(name: &str) -> Option<DevIcon> {
    let ic = match name {
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".gitconfig" | ".gitkeep" => GIT_ICON,
        ".editorconfig" => icon('\u{e652}', 0xff, 0xf2, 0xf2), // 
        ".env" | ".env.local" | ".env.example" | ".env.development" | ".env.production" => {
            icon('\u{f462}', 0xfa, 0xf7, 0x43) // 
        }
        ".bashrc" | ".bash_profile" | ".bash_logout" | ".zshrc" | ".zshenv" | ".zprofile"
        | ".profile" => icon('\u{e795}', 0x89, 0xe0, 0x51), // 
        ".vimrc" | ".gvimrc" | "init.vim" => icon('\u{e62b}', 0x01, 0x98, 0x33), // 
        ".tmux.conf" | "tmux.conf" => icon('\u{ebc8}', 0x14, 0xba, 0x19),        // 
        ".dockerignore" | "dockerfile" | "containerfile" | "docker-compose.yml"
        | "docker-compose.yaml" | "compose.yml" | "compose.yaml" => {
            icon('\u{f308}', 0x45, 0x8e, 0xe6) // 
        }
        "makefile" => icon('\u{e779}', 0x6d, 0x80, 0x86), // 
        "license" | "license.md" | "license.txt" | "copying" => {
            icon('\u{e60a}', 0xcb, 0xcb, 0x41) // 
        }
        "readme" | "readme.md" | "readme.txt" => icon('\u{f48a}', 0xed, 0xed, 0xed), // 
        "package.json" | "package-lock.json" | ".npmrc" | ".npmignore" => {
            icon('\u{e71e}', 0xe8, 0x27, 0x4b) // 
        }
        "tsconfig.json" => icon('\u{e628}', 0x51, 0x9a, 0xba), // 
        "flake.nix" | "flake.lock" => icon('\u{f313}', 0x7e, 0xba, 0xe4), // 
        "go.mod" | "go.sum" => icon('\u{e627}', 0x51, 0x9a, 0xba), // 
        "pyproject.toml" | "requirements.txt" => icon('\u{e606}', 0xff, 0xbc, 0x03), // 
        "rustfmt.toml" | ".rustfmt.toml" => icon('\u{e68b}', 0xde, 0xa5, 0x84), // 
        _ => return None,
    };
    Some(ic)
}

fn icon_by_extension(ext: &str) -> Option<DevIcon> {
    let ic = match ext {
        // Systems & compiled languages
        "rs" => icon('\u{e68b}', 0xde, 0xa5, 0x84),                     // 
        "c" => icon('\u{e61e}', 0x59, 0x9e, 0xff),                      // 
        "h" => icon('\u{f0fd}', 0xa0, 0x74, 0xc4),                      // 
        "cpp" | "cc" | "cxx" | "c++" => icon('\u{e61d}', 0xf3, 0x4b, 0x7d), // 
        "hpp" | "hh" | "hxx" | "h++" => icon('\u{f0fd}', 0xa0, 0x74, 0xc4), // 
        "go" => icon('\u{e627}', 0x51, 0x9a, 0xba),                     // 
        "zig" => icon('\u{e6a9}', 0xf6, 0x9a, 0x1b),                    // 
        "swift" => icon('\u{e755}', 0xe3, 0x79, 0x33),                  // 
        "java" => icon('\u{e738}', 0xcc, 0x3e, 0x44),                   // 
        "kt" | "kts" => icon('\u{e634}', 0x7f, 0x52, 0xff),             // 
        "cs" => icon('\u{e648}', 0x59, 0x67, 0x06),                     // 
        "scala" | "sbt" => icon('\u{e737}', 0xcc, 0x3e, 0x44),          // 
        "dart" => icon('\u{e798}', 0x03, 0x58, 0x9c),                   // 
        "wasm" | "wat" => icon('\u{e6a1}', 0x5c, 0x4c, 0xdb),           // 

        // Scripting & functional languages
        "py" | "pyi" | "pyc" | "pyd" | "pyo" => icon('\u{e606}', 0xff, 0xbc, 0x03), // 
        "lua" => icon('\u{e620}', 0x51, 0xa0, 0xcf),                                // 
        "rb" | "rake" | "gemspec" => icon('\u{e791}', 0x70, 0x15, 0x16),            // 
        "php" => icon('\u{e608}', 0xa0, 0x74, 0xc4),                                // 
        "pl" | "pm" => icon('\u{e769}', 0x51, 0x9a, 0xba),                          // 
        "hs" | "lhs" => icon('\u{e61f}', 0xa0, 0x74, 0xc4),                         // 
        "ex" | "exs" | "heex" => icon('\u{e62d}', 0xa0, 0x74, 0xc4),                // 
        "erl" | "hrl" => icon('\u{e7b1}', 0xb8, 0x39, 0x98),                        // 
        "ml" | "mli" => icon('\u{e67a}', 0xe3, 0x79, 0x33),                         // 
        "clj" | "cljs" | "cljc" | "edn" => icon('\u{e768}', 0x8d, 0xc1, 0x49),      // 
        "jl" => icon('\u{e624}', 0xa2, 0x70, 0xba),                                 // 
        "r" => icon('\u{e68a}', 0x22, 0x66, 0xba),                                  // 
        "vim" => icon('\u{e62b}', 0x01, 0x98, 0x33),                                // 
        "nix" => icon('\u{f313}', 0x7e, 0xba, 0xe4),                                // 
        "sh" | "bash" | "zsh" | "fish" | "ksh" => icon('\u{e795}', 0x89, 0xe0, 0x51), // 

        // Web languages
        "js" | "mjs" | "cjs" => icon('\u{e60c}', 0xcb, 0xcb, 0x41),     // 
        "jsx" => icon('\u{e625}', 0x20, 0xc2, 0xe3),                    // 
        "ts" | "mts" | "cts" => icon('\u{e628}', 0x51, 0x9a, 0xba),     // 
        "tsx" => icon('\u{e7ba}', 0x13, 0x54, 0xbf),                    // 
        "html" | "htm" => icon('\u{e736}', 0xe4, 0x4d, 0x26),           // 
        "css" => icon('\u{e749}', 0x42, 0xa5, 0xf5),                    // 
        "scss" | "sass" => icon('\u{e603}', 0xf5, 0x53, 0x85),          // 
        "less" => icon('\u{e614}', 0x56, 0x3d, 0x7c),                   // 
        "vue" => icon('\u{e6a0}', 0x8d, 0xc1, 0x49),                    // 
        "svelte" => icon('\u{e697}', 0xff, 0x3e, 0x00),                 // 
        "astro" => icon('\u{e6b3}', 0xef, 0x85, 0x47),                  // 
        "graphql" | "gql" => icon('\u{f20e}', 0xe5, 0x35, 0xab),        // 

        // Config, data & markup
        "json" | "jsonc" | "jsonl" => icon('\u{e60b}', 0xcb, 0xcb, 0x41), // 
        "toml" => icon('\u{e6b2}', 0x9c, 0x42, 0x21),                     // 
        "yaml" | "yml" => icon('\u{e615}', 0x6d, 0x80, 0x86),             // 
        "xml" | "plist" | "xaml" => icon('\u{e619}', 0xe3, 0x79, 0x33),   // 
        "svg" => icon('\u{e60d}', 0xff, 0xb1, 0x3b),                      // 
        "md" | "markdown" | "mdx" => icon('\u{f48a}', 0xdd, 0xdd, 0xdd),  // 
        "txt" | "text" => icon('\u{f15c}', 0x89, 0xe0, 0x51),             // 
        "org" => icon('\u{e633}', 0x77, 0xaa, 0x99),                      // 
        "tex" | "bib" => icon('\u{e69b}', 0x3d, 0x61, 0x17),              // 
        "sql" | "sqlite" | "db" => icon('\u{e706}', 0xda, 0xd8, 0xd8),    // 
        "csv" | "tsv" => icon('\u{e64a}', 0x89, 0xe0, 0x51),              // 
        "conf" | "cfg" | "ini" => icon('\u{e615}', 0x6d, 0x80, 0x86),     // 
        "env" => icon('\u{f462}', 0xfa, 0xf7, 0x43),                      // 
        "lock" => icon('\u{f023}', 0xbb, 0xbb, 0xbb),                     // 
        "log" => icon('\u{f18d}', 0xdd, 0xdd, 0xdd),                      // 
        "diff" | "patch" => icon('\u{e728}', 0x41, 0x53, 0x5b),           // 
        "git" => GIT_ICON,
        "tf" | "tfvars" => icon('\u{e69a}', 0x5f, 0x43, 0xe9),            // 
        "mk" => icon('\u{e779}', 0x6d, 0x80, 0x86),                       // 
        "dockerfile" => icon('\u{f308}', 0x45, 0x8e, 0xe6),               // 

        // Media, documents & archives
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "avif" => {
            icon('\u{e60d}', 0xa0, 0x74, 0xc4) // 
        }
        "pdf" => icon('\u{eaeb}', 0xb3, 0x0b, 0x00), // 
        "zip" | "tar" | "gz" | "bz2" | "xz" | "7z" | "rar" | "zst" => {
            icon('\u{f410}', 0xec, 0xa5, 0x17) // 
        }
        "mp3" | "wav" | "flac" | "ogg" | "m4a" => icon('\u{f001}', 0x00, 0xaf, 0xff), // 
        "mp4" | "mkv" | "webm" | "avi" | "mov" => icon('\u{f03d}', 0xfd, 0x97, 0x1f), // 
        "ttf" | "otf" | "woff" | "woff2" => icon('\u{f031}', 0xec, 0xec, 0xec),       // 
        _ => return None,
    };
    Some(ic)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_directory_and_common_file_icons() {
        assert_eq!(directory_icon("src"), DIRECTORY_ICON);
        assert_eq!(icon_for_entry("../", true), DIRECTORY_ICON);

        assert_eq!(file_icon("main.rs").glyph, '\u{e68b}');
        assert_eq!(file_icon("nested/path/lib.rs").glyph, '\u{e68b}');
        assert_eq!(file_icon("Cargo.toml").glyph, '\u{e6b2}');
        assert_eq!(file_icon("Dockerfile").glyph, '\u{f308}');
        assert_eq!(file_icon(".gitignore").glyph, '\u{e702}');
        assert_eq!(file_icon("fugitive://status"), GIT_ICON);
        assert_eq!(file_icon("fugitive://diff/src/main.rs"), GIT_ICON);
        assert_eq!(file_icon("fugitive://commit"), GIT_ICON);
        assert_eq!(file_icon("fugitive://log"), GIT_ICON);
        assert_eq!(file_icon("README.md").glyph, '\u{f48a}');
        assert_eq!(file_icon("script.PY").glyph, '\u{e606}');
        assert_eq!(file_icon("app.tsx").glyph, '\u{e7ba}');
        assert_eq!(file_icon("unknown_file_without_ext"), DEFAULT_FILE_ICON);
    }
}
