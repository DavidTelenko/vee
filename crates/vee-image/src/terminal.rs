/// Kitty Graphics Protocol image ID reserved for startup capability probing.
pub const KITTY_QUERY_IMAGE_ID: u32 = 31;

/// Supported terminal graphics protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GraphicsProtocol {
    #[default]
    None,
    Kitty,
}

/// Detected terminal graphics capabilities.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TerminalCapabilities {
    pub protocol: GraphicsProtocol,
    pub in_tmux: bool,
    /// Whether the terminal supports Kitty Graphics Protocol Unicode Placeholders (`U=1` / `U+10EEEE`).
    /// When enabled, images live inside the terminal's normal cell grid and never bleed across
    /// tmux windows/panes or terminal tabs.
    pub unicode_placeholders: bool,
    pub terminal_name: Option<String>,
}

fn supports_unicode_placeholders(terminal_name: Option<&str>) -> bool {
    matches!(
        terminal_name,
        Some("kitty" | "ghostty" | "override" | "kitty-placeholders")
    )
}

impl TerminalCapabilities {
    pub fn unsupported() -> Self {
        Self::default()
    }

    pub fn kitty(in_tmux: bool, terminal_name: Option<String>) -> Self {
        let unicode_placeholders = supports_unicode_placeholders(terminal_name.as_deref());
        Self {
            protocol: GraphicsProtocol::Kitty,
            in_tmux,
            unicode_placeholders,
            terminal_name,
        }
    }

    pub fn kitty_classic(in_tmux: bool, terminal_name: Option<String>) -> Self {
        Self {
            protocol: GraphicsProtocol::Kitty,
            in_tmux,
            unicode_placeholders: false,
            terminal_name,
        }
    }

    pub fn supports_images(&self) -> bool {
        self.protocol != GraphicsProtocol::None
    }
}

/// Result of parsing an active Kitty Graphics Protocol query response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeOutcome {
    /// Terminal explicitly acknowledged the Kitty graphics query (`_Gi=31;OK`).
    Supported,
    /// Terminal answered DA1 (`CSI ? ... c`) without acknowledging Kitty graphics.
    Unsupported,
    /// No decisive response arrived within the probe timeout.
    Inconclusive,
}

/// Physical pixel dimensions of a single terminal character cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TerminalCellSize {
    pub cell_width_px: f64,
    pub cell_height_px: f64,
    pub cols: u16,
    pub rows: u16,
}

impl Default for TerminalCellSize {
    fn default() -> Self {
        Self {
            cell_width_px: 8.0,
            cell_height_px: 16.0,
            cols: 80,
            rows: 24,
        }
    }
}

/// Wraps an escape sequence inside a tmux DCS passthrough envelope (`ESC P tmux; ... ESC \`),
/// doubling every internal `ESC` byte (`0x1b`) as required by tmux.
pub fn wrap_tmux_passthrough(seq: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(seq.len() + 16);
    out.extend_from_slice(b"\x1bPtmux;");
    for &b in seq {
        if b == 0x1b {
            out.push(0x1b);
        }
        out.push(b);
    }
    out.extend_from_slice(b"\x1b\\");
    out
}

/// Builds the official Kitty Graphics Protocol capability query (`i=31,s=1,v=1,a=q,t=d,f=24;AAAA`),
/// wrapped in tmux passthrough if `in_tmux` is `true`.
pub fn kitty_graphics_query_bytes(in_tmux: bool) -> Vec<u8> {
    let raw = format!("\x1b_Gi={KITTY_QUERY_IMAGE_ID},s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\");
    if in_tmux {
        wrap_tmux_passthrough(raw.as_bytes())
    } else {
        raw.into_bytes()
    }
}

/// Parses raw terminal probe response bytes for Kitty graphics support (`_Gi=31;OK`)
/// or a DA1 terminator (`CSI ? ... c`) indicating no graphics reply was produced.
pub fn parse_kitty_graphics_probe(resp: &[u8]) -> ProbeOutcome {
    let ok_marker = format!("\x1b_Gi={KITTY_QUERY_IMAGE_ID};OK");
    if find_subslice(resp, ok_marker.as_bytes()).is_some() {
        return ProbeOutcome::Supported;
    }
    // Check if DA1 (`ESC [ ? ... c`) arrived without a Kitty OK response.
    if contains_da1_response(resp) {
        return ProbeOutcome::Unsupported;
    }
    ProbeOutcome::Inconclusive
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn contains_da1_response(resp: &[u8]) -> bool {
    let mut i = 0;
    while i + 3 < resp.len() {
        if resp[i] == 0x1b && resp[i + 1] == b'[' && resp[i + 2] == b'?' {
            let mut j = i + 3;
            while j < resp.len() && (resp[j].is_ascii_digit() || resp[j] == b';') {
                j += 1;
            }
            if j < resp.len() && resp[j] == b'c' {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Detects terminal image capabilities purely from environment variables.
pub fn detect_from_env<F>(lookup: F) -> TerminalCapabilities
where
    F: Fn(&str) -> Option<String>,
{
    let get = |k: &str| lookup(k).filter(|v| !v.is_empty());
    let in_tmux = get("TMUX").is_some();

    // Explicit user/test override takes highest priority.
    if let Some(override_val) = get("VEE_IMAGE_PROTOCOL") {
        let lower = override_val.trim().to_ascii_lowercase();
        return match lower.as_str() {
            "kitty" | "kitty-placeholders" | "1" | "true" | "on" => {
                TerminalCapabilities::kitty(in_tmux, Some("override".into()))
            }
            "kitty-classic" | "classic" => {
                TerminalCapabilities::kitty_classic(in_tmux, Some("override-classic".into()))
            }
            _ => TerminalCapabilities {
                protocol: GraphicsProtocol::None,
                in_tmux,
                unicode_placeholders: false,
                terminal_name: Some("disabled".into()),
            },
        };
    }

    // Zellij does not reliably support Kitty graphics passthrough.
    if get("ZELLIJ").is_some() {
        return TerminalCapabilities {
            protocol: GraphicsProtocol::None,
            in_tmux: false,
            unicode_placeholders: false,
            terminal_name: Some("zellij".into()),
        };
    }

    let term = get("TERM").unwrap_or_default().to_ascii_lowercase();
    if term == "dumb" {
        return TerminalCapabilities {
            protocol: GraphicsProtocol::None,
            in_tmux,
            unicode_placeholders: false,
            terminal_name: Some("dumb".into()),
        };
    }

    let term_program = get("TERM_PROGRAM").unwrap_or_default().to_ascii_lowercase();

    // Identify terminals known to support the Kitty Graphics Protocol.
    if get("KITTY_WINDOW_ID").is_some() || term.contains("kitty") || term_program == "kitty" {
        return TerminalCapabilities::kitty(in_tmux, Some("kitty".into()));
    }
    if get("GHOSTTY_RESOURCES_DIR").is_some()
        || get("GHOSTTY_BIN_DIR").is_some()
        || term.contains("ghostty")
        || term_program == "ghostty"
    {
        return TerminalCapabilities::kitty(in_tmux, Some("ghostty".into()));
    }
    if get("WEZTERM_EXECUTABLE").is_some() || term.contains("wezterm") || term_program == "wezterm"
    {
        return TerminalCapabilities::kitty(in_tmux, Some("wezterm".into()));
    }
    if get("KONSOLE_VERSION").is_some() {
        return TerminalCapabilities::kitty(in_tmux, Some("konsole".into()));
    }

    let fallback_name = if !term_program.is_empty() {
        Some(term_program)
    } else if !term.is_empty() {
        Some(term)
    } else {
        None
    };

    TerminalCapabilities {
        protocol: GraphicsProtocol::None,
        in_tmux,
        unicode_placeholders: false,
        terminal_name: fallback_name,
    }
}

/// Combines environment heuristics with an active terminal graphics probe outcome.
pub fn resolve_capabilities(
    env_caps: TerminalCapabilities,
    probe: ProbeOutcome,
) -> TerminalCapabilities {
    // Respect explicit overrides and Zellij/dumb disables unconditionally.
    if matches!(
        env_caps.terminal_name.as_deref(),
        Some("override" | "override-classic" | "disabled" | "zellij" | "dumb")
    ) {
        return env_caps;
    }

    match probe {
        ProbeOutcome::Supported => {
            let terminal_name = env_caps
                .terminal_name
                .or_else(|| Some("kitty-compatible".into()));
            TerminalCapabilities::kitty(env_caps.in_tmux, terminal_name)
        }
        ProbeOutcome::Unsupported => TerminalCapabilities {
            protocol: GraphicsProtocol::None,
            in_tmux: env_caps.in_tmux,
            unicode_placeholders: false,
            terminal_name: env_caps.terminal_name,
        },
        ProbeOutcome::Inconclusive => {
            // Inside tmux, an inconclusive probe means passthrough did not reply; only trust
            // direct (non-tmux) env detection on inconclusive probes (e.g. slow PTY startup).
            if env_caps.in_tmux {
                TerminalCapabilities {
                    protocol: GraphicsProtocol::None,
                    in_tmux: true,
                    unicode_placeholders: false,
                    terminal_name: env_caps.terminal_name,
                }
            } else {
                env_caps
            }
        }
    }
}

/// Information queried from a running `tmux` server for the active pane/client.
#[derive(Debug, Clone, PartialEq)]
pub struct TmuxInfo {
    pub client_termname: String,
    pub client_termtype: String,
    pub allow_passthrough: bool,
    pub cell_width_px: Option<f64>,
    pub cell_height_px: Option<f64>,
    /// Outer terminal column offset of the active tmux pane (0-based).
    pub pane_offset_x: u16,
    /// Outer terminal row offset of the active tmux pane (0-based, including top status bar).
    pub pane_offset_y: u16,
}

fn parse_status_rows(status: &str, status_position: &str) -> u16 {
    if !status_position.trim().eq_ignore_ascii_case("top") {
        return 0;
    }
    let s = status.trim().to_ascii_lowercase();
    match s.as_str() {
        "" | "off" | "0" => 0,
        "on" => 1,
        other => other.parse::<u16>().unwrap_or(1),
    }
}

fn identify_kitty_compatible_name(s: &str) -> Option<&'static str> {
    let lower = s.to_ascii_lowercase();
    if lower.contains("kitty") {
        Some("kitty")
    } else if lower.contains("ghostty") {
        Some("ghostty")
    } else if lower.contains("wezterm") {
        Some("wezterm")
    } else if lower.contains("konsole") {
        Some("konsole")
    } else {
        None
    }
}

fn is_passthrough_enabled(val: &str) -> bool {
    matches!(val.trim().to_ascii_lowercase().as_str(), "on" | "all")
}

/// Parses tab-separated output from
/// `tmux display-message -p "#{client_termname}\t#{client_termtype}\t#{client_cell_width}\t#{client_cell_height}\t#{allow-passthrough}"`.
pub fn parse_tmux_display_output(output: &str, fallback_passthrough: Option<&str>) -> TmuxInfo {
    let line = output.lines().next().unwrap_or("").trim_end_matches('\r');
    let mut fields = line.split('\t');
    let client_termname = fields.next().unwrap_or("").trim().to_string();
    let client_termtype = fields.next().unwrap_or("").trim().to_string();
    let cell_width_px = fields
        .next()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|&v| v > 0.0);
    let cell_height_px = fields
        .next()
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|&v| v > 0.0);
    let passthrough_field = fields.next().map(str::trim).filter(|s| !s.is_empty());
    let allow_passthrough = passthrough_field
        .or(fallback_passthrough)
        .is_some_and(is_passthrough_enabled);
    let pane_left = fields
        .next()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(0);
    let pane_top = fields
        .next()
        .and_then(|s| s.trim().parse::<u16>().ok())
        .unwrap_or(0);
    let status = fields.next().unwrap_or("");
    let status_pos = fields.next().unwrap_or("");
    let top_bar_rows = parse_status_rows(status, status_pos);

    TmuxInfo {
        client_termname,
        client_termtype,
        allow_passthrough,
        cell_width_px,
        cell_height_px,
        pane_offset_x: pane_left,
        pane_offset_y: pane_top.saturating_add(top_bar_rows),
    }
}

/// Queries the active `tmux` server for the attached outer terminal identity,
/// cell pixel dimensions, effective `allow-passthrough` setting, and outer pane offset.
pub fn query_tmux_info() -> Option<TmuxInfo> {
    let out = std::process::Command::new("tmux")
        .args([
            "display-message",
            "-p",
            "#{client_termname}\t#{client_termtype}\t#{client_cell_width}\t#{client_cell_height}\t#{allow-passthrough}\t#{pane_left}\t#{pane_top}\t#{status}\t#{status-position}",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let has_passthrough_field = text
        .lines()
        .next()
        .and_then(|l| l.split('\t').nth(4))
        .is_some_and(|s| !s.trim().is_empty());
    let fallback = if has_passthrough_field {
        None
    } else {
        // Older tmux versions (< 3.4) don't expand `#{allow-passthrough}` in format strings;
        // query pane -> window -> global option explicitly.
        ["-pv", "-wv", "-gv"].iter().find_map(|flag| {
            let opt = std::process::Command::new("tmux")
                .args(["show-options", flag, "allow-passthrough"])
                .output()
                .ok()?;
            if !opt.status.success() {
                return None;
            }
            let val = String::from_utf8_lossy(&opt.stdout).trim().to_string();
            (!val.is_empty()).then_some(val)
        })
    };
    Some(parse_tmux_display_output(&text, fallback.as_deref()))
}

/// Resolves terminal image capabilities when running inside `tmux`.
///
/// `tmux` consumes inbound APC replies from the outer terminal and answers DA1 (`CSI c`)
/// itself, so active APC probing cannot succeed through `tmux`. Instead we combine
/// environment indicators with `tmux`'s reported outer client terminal and `allow-passthrough`.
pub fn detect_tmux_capabilities(
    env_caps: TerminalCapabilities,
    tmux: &TmuxInfo,
) -> TerminalCapabilities {
    if matches!(
        env_caps.terminal_name.as_deref(),
        Some("override" | "override-classic" | "disabled" | "zellij" | "dumb")
    ) {
        return env_caps;
    }

    let outer_kitty_name = identify_kitty_compatible_name(&tmux.client_termtype)
        .or_else(|| identify_kitty_compatible_name(&tmux.client_termname));

    let outer_supported = outer_kitty_name.is_some() || env_caps.supports_images();
    let terminal_name = outer_kitty_name
        .map(str::to_string)
        .or(env_caps.terminal_name)
        .or_else(|| {
            (!tmux.client_termtype.is_empty())
                .then(|| tmux.client_termtype.clone())
                .or_else(|| {
                    (!tmux.client_termname.is_empty()).then(|| tmux.client_termname.clone())
                })
        });

    if outer_supported && tmux.allow_passthrough {
        TerminalCapabilities::kitty(true, terminal_name)
    } else {
        TerminalCapabilities {
            protocol: GraphicsProtocol::None,
            in_tmux: true,
            unicode_placeholders: false,
            terminal_name,
        }
    }
}

/// Queries the terminal's character cell pixel geometry via Unix `TIOCGWINSZ`,
/// falling back to a standard 8×16 cell aspect ratio when pixel dimensions are unavailable.
pub fn query_terminal_cell_size() -> TerminalCellSize {
    query_terminal_cell_size_with_tmux(None)
}

/// Queries character cell pixel dimensions via `TIOCGWINSZ`, falling back to `tmux`'s
/// `#{client_cell_width}x#{client_cell_height}` when `TIOCGWINSZ` reports zero pixels.
pub fn query_terminal_cell_size_with_tmux(tmux: Option<&TmuxInfo>) -> TerminalCellSize {
    #[cfg(unix)]
    {
        let mut ws: libc::winsize = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::ioctl(libc::STDOUT_FILENO, libc::TIOCGWINSZ, &mut ws) };
        if rc == 0 && ws.ws_col > 0 && ws.ws_row > 0 {
            let (cell_w, cell_h) = if ws.ws_xpixel > 0 && ws.ws_ypixel > 0 {
                (
                    ws.ws_xpixel as f64 / ws.ws_col as f64,
                    ws.ws_ypixel as f64 / ws.ws_row as f64,
                )
            } else if let Some((cw, ch)) = tmux.and_then(|t| t.cell_width_px.zip(t.cell_height_px))
            {
                (cw, ch)
            } else {
                (8.0, 16.0)
            };
            return TerminalCellSize {
                cell_width_px: cell_w.max(1.0),
                cell_height_px: cell_h.max(1.0),
                cols: ws.ws_col,
                rows: ws.ws_row,
            };
        }
    }
    if let Some((cw, ch)) = tmux.and_then(|t| t.cell_width_px.zip(t.cell_height_px)) {
        return TerminalCellSize {
            cell_width_px: cw.max(1.0),
            cell_height_px: ch.max(1.0),
            ..TerminalCellSize::default()
        };
    }
    TerminalCellSize::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env_map(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
            .collect();
        move |k: &str| map.get(k).cloned()
    }

    #[test]
    fn detects_ghostty_kitty_wezterm_and_rejects_unsupported_terminals() {
        let ghostty = detect_from_env(env_map(&[
            ("TERM", "xterm-ghostty"),
            ("GHOSTTY_RESOURCES_DIR", "/usr/share/ghostty"),
        ]));
        assert!(ghostty.supports_images());
        assert!(ghostty.unicode_placeholders);
        assert!(!ghostty.in_tmux);
        assert_eq!(ghostty.terminal_name.as_deref(), Some("ghostty"));

        let kitty = detect_from_env(env_map(&[("KITTY_WINDOW_ID", "1")]));
        assert!(kitty.supports_images());
        assert!(kitty.unicode_placeholders);
        assert_eq!(kitty.terminal_name.as_deref(), Some("kitty"));

        let wezterm = detect_from_env(env_map(&[("TERM_PROGRAM", "WezTerm")]));
        assert!(wezterm.supports_images());
        assert!(!wezterm.unicode_placeholders);
        assert_eq!(wezterm.terminal_name.as_deref(), Some("wezterm"));

        let foot = detect_from_env(env_map(&[("TERM", "foot")]));
        assert!(!foot.supports_images());
        assert!(!foot.unicode_placeholders);

        let alacritty = detect_from_env(env_map(&[("TERM", "alacritty")]));
        assert!(!alacritty.supports_images());

        let zellij = detect_from_env(env_map(&[("ZELLIJ", "0"), ("KITTY_WINDOW_ID", "1")]));
        assert!(!zellij.supports_images());

        let forced_off = detect_from_env(env_map(&[
            ("VEE_IMAGE_PROTOCOL", "none"),
            ("KITTY_WINDOW_ID", "1"),
        ]));
        assert!(!forced_off.supports_images());

        let forced_on = detect_from_env(env_map(&[
            ("VEE_IMAGE_PROTOCOL", "kitty"),
            ("TERM", "dumb"),
        ]));
        assert!(forced_on.supports_images());
        assert!(forced_on.unicode_placeholders);

        let forced_classic = detect_from_env(env_map(&[
            ("VEE_IMAGE_PROTOCOL", "kitty-classic"),
            ("TERM", "xterm-ghostty"),
        ]));
        assert!(forced_classic.supports_images());
        assert!(!forced_classic.unicode_placeholders);
    }

    #[test]
    fn parses_kitty_graphics_probe_and_resolves_capabilities() {
        assert_eq!(
            parse_kitty_graphics_probe(b"\x1b[?0u\x1b_Gi=31;OK\x1b\\\x1b[?62;22c"),
            ProbeOutcome::Supported
        );
        assert_eq!(
            parse_kitty_graphics_probe(b"\x1b[?62;22c"),
            ProbeOutcome::Unsupported
        );
        assert_eq!(parse_kitty_graphics_probe(b""), ProbeOutcome::Inconclusive);

        // Unknown terminal that actively replies OK is promoted to Kitty support.
        let unknown = detect_from_env(env_map(&[("TERM", "xterm-256color")]));
        assert!(!unknown.supports_images());
        let promoted = resolve_capabilities(unknown, ProbeOutcome::Supported);
        assert!(promoted.supports_images());

        // Ghostty inside tmux with passthrough disabled (DA1 without OK) is marked unsupported.
        let tmux_ghostty = detect_from_env(env_map(&[
            ("TMUX", "/tmp/tmux-1000/default,1,0"),
            ("GHOSTTY_RESOURCES_DIR", "/usr/share/ghostty"),
            ("TERM", "tmux-256color"),
        ]));
        assert!(tmux_ghostty.in_tmux);
        let rejected = resolve_capabilities(tmux_ghostty.clone(), ProbeOutcome::Unsupported);
        assert!(!rejected.supports_images());
        assert!(rejected.in_tmux);

        // Ghostty inside tmux with passthrough enabled (OK reply) is supported.
        let accepted = resolve_capabilities(tmux_ghostty, ProbeOutcome::Supported);
        assert!(accepted.supports_images());
        assert!(accepted.in_tmux);
    }

    #[test]
    fn wraps_tmux_passthrough_with_doubled_escapes() {
        let raw = b"\x1b_Ga=d,d=a,q=2\x1b\\";
        let wrapped = wrap_tmux_passthrough(raw);
        assert_eq!(wrapped, b"\x1bPtmux;\x1b\x1b_Ga=d,d=a,q=2\x1b\x1b\\\x1b\\");
    }

    #[test]
    fn parses_tmux_info_and_detects_ghostty_with_passthrough() {
        let info = parse_tmux_display_output(
            "xterm-ghostty\tghostty 1.3.1\t29\t63\ton\t10\t2\ton\ttop\n",
            None,
        );
        assert_eq!(info.client_termname, "xterm-ghostty");
        assert_eq!(info.client_termtype, "ghostty 1.3.1");
        assert!(info.allow_passthrough);
        assert_eq!(info.cell_width_px, Some(29.0));
        assert_eq!(info.cell_height_px, Some(63.0));
        assert_eq!(info.pane_offset_x, 10);
        assert_eq!(info.pane_offset_y, 3); // pane_top (2) + top status bar (1)

        let bottom_bar = parse_tmux_display_output(
            "xterm-ghostty\tghostty 1.3.1\t29\t63\ton\t0\t0\ton\tbottom\n",
            None,
        );
        assert_eq!(bottom_bar.pane_offset_y, 0);

        // Even when outer env vars are absent (e.g. reattached session), tmux client_termtype enables Kitty graphics
        let env_caps = detect_from_env(env_map(&[
            ("TMUX", "/tmp/tmux-1000/default,1,0"),
            ("TERM", "tmux-256color"),
        ]));
        let caps = detect_tmux_capabilities(env_caps.clone(), &info);
        assert!(caps.supports_images());
        assert!(caps.in_tmux);
        assert!(caps.unicode_placeholders);
        assert_eq!(caps.terminal_name.as_deref(), Some("ghostty"));

        // When allow-passthrough is off, tmux images are disabled cleanly
        let off_info =
            parse_tmux_display_output("xterm-ghostty\tghostty 1.3.1\t29\t63\toff\n", None);
        let disabled = detect_tmux_capabilities(env_caps.clone(), &off_info);
        assert!(!disabled.supports_images());
        assert!(disabled.in_tmux);

        // Older tmux without `#{allow-passthrough}` falls back to `show-options` value
        let legacy_info =
            parse_tmux_display_output("xterm-kitty\tkitty 0.36\t10\t20\t\n", Some("all"));
        let legacy_caps = detect_tmux_capabilities(env_caps, &legacy_info);
        assert!(legacy_caps.supports_images());
        assert_eq!(legacy_caps.terminal_name.as_deref(), Some("kitty"));
    }
}
