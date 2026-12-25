use std::sync::OnceLock;

use crate::keymap::KeysConfig;

pub const DEFAULT_CONFIG_TOML: &str = include_str!("../../../defaults/config.toml");
pub const DEFAULT_TREESITTER_TOML: &str = include_str!("../../../defaults/config/treesitter.toml");
pub const DEFAULT_LSP_TOML: &str = include_str!("../../../defaults/config/lsp.toml");
pub const DEFAULT_FORMAT_TOML: &str = include_str!("../../../defaults/config/format.toml");
pub const DEFAULT_PLUGINS_TOML: &str = include_str!("../../../defaults/config/plugins.toml");
pub const DEFAULT_SPELL_TOML: &str = include_str!("../../../defaults/config/spell.toml");
pub const DEFAULT_KEYMAPS_TOML: &str = include_str!("../../../defaults/config/keymaps.toml");

#[derive(serde::Deserialize)]
struct KeymapsFile {
    #[serde(default)]
    keys: KeysConfig,
}

/// Returns the bundled default `KeysConfig` parsed from `defaults/config/keymaps.toml`.
pub fn bundled_default_keys() -> &'static KeysConfig {
    static KEYS: OnceLock<KeysConfig> = OnceLock::new();
    KEYS.get_or_init(|| {
        let parsed: KeymapsFile = toml::from_str(DEFAULT_KEYMAPS_TOML)
            .expect("bundled defaults/config/keymaps.toml must parse");
        parsed.keys
    })
}

/// Returns the merged bundled default settings table (excluding `[keys]`, which is layered
/// separately so user keymaps always override bundled defaults cleanly regardless of notation).
pub fn bundled_default_settings_table() -> &'static toml::Table {
    static TABLE: OnceLock<toml::Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut merged = toml::Table::new();
        for (name, src) in [
            ("treesitter.toml", DEFAULT_TREESITTER_TOML),
            ("lsp.toml", DEFAULT_LSP_TOML),
            ("format.toml", DEFAULT_FORMAT_TOML),
            ("plugins.toml", DEFAULT_PLUGINS_TOML),
            ("spell.toml", DEFAULT_SPELL_TOML),
            ("config.toml", DEFAULT_CONFIG_TOML),
        ] {
            let mut tbl: toml::Table = toml::from_str(src)
                .unwrap_or_else(|e| panic!("bundled defaults/{name} must parse: {e}"));
            tbl.remove("imports");
            merge_tables(&mut merged, tbl);
        }
        merged
    })
}

fn merge_tables(base: &mut toml::Table, overlay: toml::Table) {
    for (k, v) in overlay {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(base_tbl)), toml::Value::Table(overlay_tbl)) => {
                merge_tables(base_tbl, overlay_tbl);
            }
            (_, val) => {
                base.insert(k, val);
            }
        }
    }
}
