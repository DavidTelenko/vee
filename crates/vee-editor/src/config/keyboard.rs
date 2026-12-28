use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyEventState, KeyModifiers};

/// A terminal key event paired with its optional physical US-QWERTY base-layout keycode
/// (reported by terminals supporting the Kitty Keyboard Protocol `REPORT_ALTERNATE_KEYS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    pub event: KeyEvent,
    pub base_code: Option<KeyCode>,
}

impl KeyInput {
    pub fn new(event: KeyEvent, base_code: Option<KeyCode>) -> Self {
        Self { event, base_code }
    }
}

impl From<KeyEvent> for KeyInput {
    fn from(event: KeyEvent) -> Self {
        Self {
            event,
            base_code: None,
        }
    }
}

/// Maps an unshifted US-QWERTY base character to its shifted counterpart.
pub fn shift_us_qwerty(ch: char) -> char {
    match ch {
        'a'..='z' => ch.to_ascii_uppercase(),
        '1' => '!',
        '2' => '@',
        '3' => '#',
        '4' => '$',
        '5' => '%',
        '6' => '^',
        '7' => '&',
        '8' => '*',
        '9' => '(',
        '0' => ')',
        '-' => '_',
        '=' => '+',
        '[' => '{',
        ']' => '}',
        '\\' => '|',
        ';' => ':',
        '\'' => '"',
        ',' => '<',
        '.' => '>',
        '/' => '?',
        '`' => '~',
        other => other,
    }
}

/// Fallback mapping from Cyrillic (Ukrainian + Russian ЙЦУКЕН) characters to US-QWERTY
/// for terminals that do not support Kitty `REPORT_ALTERNATE_KEYS` (e.g. tmux, xterm, SSH).
pub fn fallback_layout_to_qwerty(ch: char) -> Option<char> {
    Some(match ch {
        // Lowercase Ukrainian / Russian ЙЦУКЕН -> US QWERTY
        'й' => 'q',
        'ц' => 'w',
        'у' => 'e',
        'к' => 'r',
        'е' => 't',
        'н' => 'y',
        'г' => 'u',
        'ш' => 'i',
        'щ' => 'o',
        'з' => 'p',
        'х' => '[',
        'ї' | 'ъ' => ']',
        'ф' => 'a',
        'і' | 'ы' => 's',
        'в' => 'd',
        'а' => 'f',
        'п' => 'g',
        'р' => 'h',
        'о' => 'j',
        'л' => 'k',
        'д' => 'l',
        'ж' => ';',
        'є' | 'э' => '\'',
        'я' => 'z',
        'ч' => 'x',
        'с' => 'c',
        'м' => 'v',
        'и' => 'b',
        'т' => 'n',
        'ь' => 'm',
        'б' => ',',
        'ю' => '.',
        'ґ' | 'ё' => '`',
        // Uppercase Ukrainian / Russian ЙЦУКЕН -> shifted US QWERTY
        'Й' => 'Q',
        'Ц' => 'W',
        'У' => 'E',
        'К' => 'R',
        'Е' => 'T',
        'Н' => 'Y',
        'Г' => 'U',
        'Ш' => 'I',
        'Щ' => 'O',
        'З' => 'P',
        'Х' => '{',
        'Ї' | 'Ъ' => '}',
        'Ф' => 'A',
        'І' | 'Ы' => 'S',
        'В' => 'D',
        'А' => 'F',
        'П' => 'G',
        'Р' => 'H',
        'О' => 'J',
        'Л' => 'K',
        'Д' => 'L',
        'Ж' => ':',
        'Є' | 'Э' => '"',
        'Я' => 'Z',
        'Ч' => 'X',
        'С' => 'C',
        'М' => 'V',
        'И' => 'B',
        'Т' => 'N',
        'Ь' => 'M',
        'Б' => '<',
        'Ю' => '>',
        'Ґ' | 'Ё' => '~',
        _ => return None,
    })
}

/// Resolves a `KeyInput` into a layout-independent US-QWERTY `KeyEvent` for editor commands/motions.
/// Prefers the terminal-reported Kitty `base_code` (works for ANY language layout automatically),
/// and falls back to `fallback_layout_to_qwerty` when no `base_code` is provided.
pub fn resolve_command_key(input: KeyInput) -> KeyEvent {
    let mut ev = input.event;
    if let Some(KeyCode::Char(base)) = input.base_code {
        let has_ctrl_or_alt = ev.modifiers.contains(KeyModifiers::CONTROL)
            || ev.modifiers.contains(KeyModifiers::ALT);
        let mapped = if ev.modifiers.contains(KeyModifiers::SHIFT) {
            shift_us_qwerty(base)
        } else {
            base
        };
        ev.code = KeyCode::Char(mapped);
        if !has_ctrl_or_alt && mapped != base {
            // Keep SHIFT consistent with crossterm for uppercase letters, strip for punctuation
            if !mapped.is_ascii_uppercase() {
                ev.modifiers.remove(KeyModifiers::SHIFT);
            }
        }
        return ev;
    }

    if let KeyCode::Char(ch) = ev.code
        && !ch.is_ascii()
        && let Some(mapped) = fallback_layout_to_qwerty(ch)
    {
        ev.code = KeyCode::Char(mapped);
        if mapped.is_ascii_uppercase() {
            ev.modifiers.insert(KeyModifiers::SHIFT);
        }
    }
    ev
}

/// Parses a Kitty Keyboard Protocol `CSI ... u` sequence (starting with `\x1b[` and ending with `u`),
/// preserving the 3rd `base_layout_key` field alongside the layout-specific character.
/// Returns `None` for key-release events (`event_type == 3`) or malformed sequences.
pub fn parse_kitty_csi_u(seq: &[u8]) -> Option<KeyInput> {
    if seq.len() < 4 || !seq.starts_with(b"\x1b[") || !seq.ends_with(b"u") {
        return None;
    }
    let body = std::str::from_utf8(&seq[2..seq.len() - 1]).ok()?;
    let mut parts = body.split(';');
    let key_part = parts.next()?;
    let mod_part = parts.next();

    let mut key_fields = key_part.split(':');
    let cp = key_fields.next()?.parse::<u32>().ok()?;
    let shifted_cp = key_fields
        .next()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u32>().ok());
    let base_cp = key_fields
        .next()
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<u32>().ok());

    let mut modifiers = KeyModifiers::NONE;
    let mut event_type = 1u8;
    if let Some(mp) = mod_part
        && !mp.is_empty()
    {
        let mut mfields = mp.split(':');
        if let Some(m) = mfields.next().and_then(|s| s.parse::<u32>().ok()) {
            let mask = m.saturating_sub(1);
            if mask & 1 != 0 {
                modifiers.insert(KeyModifiers::SHIFT);
            }
            if mask & 2 != 0 {
                modifiers.insert(KeyModifiers::ALT);
            }
            if mask & 4 != 0 {
                modifiers.insert(KeyModifiers::CONTROL);
            }
            if mask & 8 != 0 {
                modifiers.insert(KeyModifiers::SUPER);
            }
        }
        if let Some(et) = mfields.next().and_then(|s| s.parse::<u8>().ok()) {
            event_type = et;
        }
    }

    // Ignore key release events (`event_type == 3`)
    if event_type == 3 {
        return None;
    }

    let kind = if event_type == 2 {
        KeyEventKind::Repeat
    } else {
        KeyEventKind::Press
    };

    // Translate functional/special codepoints first
    let code = match cp {
        27 => KeyCode::Esc,
        13 => KeyCode::Enter,
        9 => {
            if modifiers.contains(KeyModifiers::SHIFT) {
                KeyCode::BackTab
            } else {
                KeyCode::Tab
            }
        }
        127 => KeyCode::Backspace,
        57358..=57454 => translate_kitty_functional(cp)?,
        _ => {
            let ch = if modifiers.contains(KeyModifiers::SHIFT) {
                shifted_cp
                    .and_then(char::from_u32)
                    .or_else(|| char::from_u32(cp))?
            } else {
                char::from_u32(cp)?
            };
            KeyCode::Char(ch)
        }
    };

    let base_code = base_cp
        .and_then(char::from_u32)
        .filter(|c| c.is_ascii() && !c.is_ascii_control())
        .map(KeyCode::Char);

    let event = KeyEvent::new_with_kind_and_state(code, modifiers, kind, KeyEventState::NONE);
    Some(KeyInput::new(event, base_code))
}

fn translate_kitty_functional(cp: u32) -> Option<KeyCode> {
    Some(match cp {
        57376 => KeyCode::F(13),
        57399..=57408 => KeyCode::Char(char::from_u32(('0' as u32) + (cp - 57399))?),
        57409 => KeyCode::Char('.'),
        57410 => KeyCode::Char('/'),
        57411 => KeyCode::Char('*'),
        57412 => KeyCode::Char('-'),
        57413 => KeyCode::Char('+'),
        57414 => KeyCode::Enter,
        57415 => KeyCode::Char('='),
        57417 => KeyCode::Left,
        57418 => KeyCode::Right,
        57419 => KeyCode::Up,
        57420 => KeyCode::Down,
        57421 => KeyCode::PageUp,
        57422 => KeyCode::PageDown,
        57423 => KeyCode::Home,
        57424 => KeyCode::End,
        57425 => KeyCode::Insert,
        57426 => KeyCode::Delete,
        _ => return None,
    })
}

/// Decoded terminal input event from raw stdin (Kitty CSI-u / CSI / SS3 / legacy bytes / bracketed paste).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalEvent {
    Key(KeyInput),
    Paste(String),
    FocusGained,
    FocusLost,
}

/// Returned when the input byte buffer contains an incomplete terminal sequence
/// and the caller should wait for more bytes before re-parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncompleteSequence;

/// Parses one complete terminal event (key or focus change) from the front of `buf`,
/// draining the consumed bytes.
/// Returns `Ok(Some(event))` when an event is parsed, `Ok(None)` when a sequence was consumed
/// but produced no event (e.g. key release), and `Err(IncompleteSequence)` when more bytes are needed.
pub fn parse_next_terminal_event(
    buf: &mut Vec<u8>,
) -> Result<Option<TerminalEvent>, IncompleteSequence> {
    if buf.is_empty() {
        return Err(IncompleteSequence);
    }
    let b0 = buf[0];
    if b0 == 0x1b {
        if buf.len() == 1 {
            // Standalone Esc (caller already waited/drained available bytes)
            buf.remove(0);
            return Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Esc,
                KeyModifiers::NONE,
            )))));
        }
        match buf[1] {
            b'[' => {
                // Bracketed paste: `ESC [ 2 0 0 ~ <payload> ESC [ 2 0 1 ~`
                const PASTE_START: &[u8] = b"\x1b[200~";
                const PASTE_END: &[u8] = b"\x1b[201~";
                if buf.len() < PASTE_START.len() && PASTE_START.starts_with(buf) {
                    return Err(IncompleteSequence);
                }
                if buf.starts_with(PASTE_START) {
                    let payload = &buf[PASTE_START.len()..];
                    if let Some(end_rel) = payload
                        .windows(PASTE_END.len())
                        .position(|w| w == PASTE_END)
                    {
                        let text = String::from_utf8_lossy(&payload[..end_rel]).into_owned();
                        buf.drain(..PASTE_START.len() + end_rel + PASTE_END.len());
                        return Ok(Some(TerminalEvent::Paste(text)));
                    }
                    return Err(IncompleteSequence);
                }

                // CSI sequence: `ESC [ <params 0x30..0x3f>* <interm 0x20..0x2f>* <final 0x40..0x7e>`
                let mut idx = 2;
                while idx < buf.len() && !(0x40..=0x7e).contains(&buf[idx]) {
                    idx += 1;
                }
                if idx >= buf.len() {
                    return Err(IncompleteSequence);
                }
                let seq: Vec<u8> = buf.drain(..=idx).collect();
                if seq == b"\x1b[I" {
                    return Ok(Some(TerminalEvent::FocusGained));
                }
                if seq == b"\x1b[O" {
                    return Ok(Some(TerminalEvent::FocusLost));
                }
                let final_byte = *seq.last().unwrap();
                if final_byte == b'u' {
                    return Ok(parse_kitty_csi_u(&seq).map(TerminalEvent::Key));
                }
                return Ok(parse_csi_other(&seq).map(TerminalEvent::Key));
            }
            b'O' => {
                // SS3 sequence: `ESC O <final>`
                if buf.len() < 3 {
                    return Err(IncompleteSequence);
                }
                let seq: Vec<u8> = buf.drain(..3).collect();
                let code = match seq[2] {
                    b'A' => KeyCode::Up,
                    b'B' => KeyCode::Down,
                    b'C' => KeyCode::Right,
                    b'D' => KeyCode::Left,
                    b'H' => KeyCode::Home,
                    b'F' => KeyCode::End,
                    b'P' => KeyCode::F(1),
                    b'Q' => KeyCode::F(2),
                    b'R' => KeyCode::F(3),
                    b'S' => KeyCode::F(4),
                    _ => return Ok(None),
                };
                return Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                    code,
                    KeyModifiers::NONE,
                )))));
            }
            b'_' if buf.len() >= 3 && buf[2] == b'G' => {
                // Kitty Graphics Protocol APC reply (`ESC _ G ... ESC \` or `BEL`): consume & discard.
                let mut idx = 3;
                while idx < buf.len() {
                    if buf[idx] == 0x07 {
                        buf.drain(..=idx);
                        return Ok(None);
                    }
                    if buf[idx] == 0x1b && idx + 1 < buf.len() && buf[idx + 1] == b'\\' {
                        buf.drain(..=idx + 1);
                        return Ok(None);
                    }
                    idx += 1;
                }
                return Err(IncompleteSequence);
            }
            0x1b => {
                buf.remove(0);
                return Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                    KeyCode::Esc,
                    KeyModifiers::NONE,
                )))));
            }
            _ => {
                // Alt + char (UTF-8)
                buf.remove(0);
                if let Some(ch) = drain_utf8_char(buf)? {
                    let mods = if ch.is_ascii_uppercase() {
                        KeyModifiers::ALT | KeyModifiers::SHIFT
                    } else {
                        KeyModifiers::ALT
                    };
                    return Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                        KeyCode::Char(ch),
                        mods,
                    )))));
                }
                return Ok(None);
            }
        }
    }

    // Legacy control bytes / single-byte ASCII / UTF-8
    match b0 {
        b'\r' | b'\n' => {
            buf.remove(0);
            Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Enter,
                KeyModifiers::NONE,
            )))))
        }
        b'\t' => {
            buf.remove(0);
            Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Tab,
                KeyModifiers::NONE,
            )))))
        }
        0x7f | 0x08 => {
            buf.remove(0);
            Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Backspace,
                KeyModifiers::NONE,
            )))))
        }
        0x01..=0x1a => {
            buf.remove(0);
            let ch = (b'a' + (b0 - 1)) as char;
            Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Char(ch),
                KeyModifiers::CONTROL,
            )))))
        }
        0x1e => {
            buf.remove(0);
            Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Char('^'),
                KeyModifiers::CONTROL,
            )))))
        }
        _ => {
            let ch = drain_utf8_char(buf)?.ok_or(IncompleteSequence)?;
            let mods = if ch.is_ascii_uppercase() {
                KeyModifiers::SHIFT
            } else {
                KeyModifiers::NONE
            };
            Ok(Some(TerminalEvent::Key(KeyInput::from(KeyEvent::new(
                KeyCode::Char(ch),
                mods,
            )))))
        }
    }
}

/// Parses one complete key event from the front of `buf`, draining the consumed bytes.
/// Non-key events (such as focus gain/loss) are consumed and return `Ok(None)`.
pub fn parse_next_terminal_key(buf: &mut Vec<u8>) -> Result<Option<KeyInput>, IncompleteSequence> {
    match parse_next_terminal_event(buf)? {
        Some(TerminalEvent::Key(k)) => Ok(Some(k)),
        _ => Ok(None),
    }
}

fn drain_utf8_char(buf: &mut Vec<u8>) -> Result<Option<char>, IncompleteSequence> {
    if buf.is_empty() {
        return Err(IncompleteSequence);
    }
    let b0 = buf[0];
    let needed = if b0 < 0x80 {
        1
    } else if b0 & 0xE0 == 0xC0 {
        2
    } else if b0 & 0xF0 == 0xE0 {
        3
    } else if b0 & 0xF8 == 0xF0 {
        4
    } else {
        buf.remove(0);
        return Ok(None);
    };
    if buf.len() < needed {
        return Err(IncompleteSequence);
    }
    let bytes: Vec<u8> = buf.drain(..needed).collect();
    Ok(std::str::from_utf8(&bytes)
        .ok()
        .and_then(|s| s.chars().next()))
}

fn parse_csi_other(seq: &[u8]) -> Option<KeyInput> {
    let final_byte = *seq.last()?;
    let body = std::str::from_utf8(&seq[2..seq.len() - 1]).ok()?;
    let mut parts = body.split(';');
    let p1 = parts.next().unwrap_or("");
    let p2 = parts.next();

    let mut modifiers = KeyModifiers::NONE;
    let mut event_type = 1u8;
    if let Some(mp) = p2 {
        let mut mf = mp.split(':');
        if let Some(m) = mf.next().and_then(|s| s.parse::<u32>().ok()) {
            let mask = m.saturating_sub(1);
            if mask & 1 != 0 {
                modifiers.insert(KeyModifiers::SHIFT);
            }
            if mask & 2 != 0 {
                modifiers.insert(KeyModifiers::ALT);
            }
            if mask & 4 != 0 {
                modifiers.insert(KeyModifiers::CONTROL);
            }
            if mask & 8 != 0 {
                modifiers.insert(KeyModifiers::SUPER);
            }
        }
        if let Some(et) = mf.next().and_then(|s| s.parse::<u8>().ok()) {
            event_type = et;
        }
    }
    if event_type == 3 {
        return None;
    }

    let code = match final_byte {
        b'A' => KeyCode::Up,
        b'B' => KeyCode::Down,
        b'C' => KeyCode::Right,
        b'D' => KeyCode::Left,
        b'H' => KeyCode::Home,
        b'F' => KeyCode::End,
        b'Z' => KeyCode::BackTab,
        b'P' => KeyCode::F(1),
        b'Q' => KeyCode::F(2),
        b'R' => KeyCode::F(3),
        b'S' => KeyCode::F(4),
        b'~' => {
            let num: u32 = p1.split(':').next()?.parse().ok()?;
            match num {
                1 | 7 => KeyCode::Home,
                2 => KeyCode::Insert,
                3 => KeyCode::Delete,
                4 | 8 => KeyCode::End,
                5 => KeyCode::PageUp,
                6 => KeyCode::PageDown,
                11 => KeyCode::F(1),
                12 => KeyCode::F(2),
                13 => KeyCode::F(3),
                14 => KeyCode::F(4),
                15 => KeyCode::F(5),
                17 => KeyCode::F(6),
                18 => KeyCode::F(7),
                19 => KeyCode::F(8),
                20 => KeyCode::F(9),
                21 => KeyCode::F(10),
                23 => KeyCode::F(11),
                24 => KeyCode::F(12),
                _ => return None,
            }
        }
        _ => return None,
    };

    Some(KeyInput::from(KeyEvent::new(code, modifiers)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kitty_csi_u_preserves_base_layout_key_for_any_language() {
        // Ukrainian 'о' (U+043E = 1086) on physical 'j' (106)
        let inp = parse_kitty_csi_u(b"\x1b[1086::106u").unwrap();
        assert_eq!(inp.event.code, KeyCode::Char('о'));
        assert_eq!(inp.base_code, Some(KeyCode::Char('j')));
        let resolved = resolve_command_key(inp);
        assert_eq!(resolved.code, KeyCode::Char('j'));

        // Greek 'ξ' (U+03BE = 958) on physical 'j' (106) -> works with ZERO Greek table!
        let greek = parse_kitty_csi_u(b"\x1b[958::106u").unwrap();
        assert_eq!(greek.event.code, KeyCode::Char('ξ'));
        assert_eq!(resolve_command_key(greek).code, KeyCode::Char('j'));

        // Shifted Ukrainian 'Ж' (U+0416 = 1046) on physical ';' (59) with SHIFT (mod=2) -> ':'
        let colon = parse_kitty_csi_u(b"\x1b[1078:1046:59;2u").unwrap();
        assert_eq!(colon.event.code, KeyCode::Char('Ж'));
        let resolved_colon = resolve_command_key(colon);
        assert_eq!(resolved_colon.code, KeyCode::Char(':'));

        // Ctrl+Ukrainian 'о' -> Ctrl+j
        let ctrl_j = parse_kitty_csi_u(b"\x1b[1086::106;5u").unwrap();
        let resolved_ctrl = resolve_command_key(ctrl_j);
        assert_eq!(resolved_ctrl.code, KeyCode::Char('j'));
        assert_eq!(resolved_ctrl.modifiers, KeyModifiers::CONTROL);

        // Key release (`event_type == 3`) is ignored
        assert!(parse_kitty_csi_u(b"\x1b[1086::106;1:3u").is_none());
    }

    #[test]
    fn fallback_cyrillic_maps_without_kitty_base_code() {
        let ev = KeyEvent::new(KeyCode::Char('о'), KeyModifiers::NONE);
        assert_eq!(
            resolve_command_key(KeyInput::from(ev)).code,
            KeyCode::Char('j')
        );

        let ev_colon = KeyEvent::new(KeyCode::Char('Ж'), KeyModifiers::SHIFT);
        assert_eq!(
            resolve_command_key(KeyInput::from(ev_colon)).code,
            KeyCode::Char(':')
        );
    }

    #[test]
    fn focus_in_and_focus_out_sequences_parse() {
        let mut buf = b"\x1b[O\x1b[Ij".to_vec();
        assert_eq!(
            parse_next_terminal_event(&mut buf),
            Ok(Some(TerminalEvent::FocusLost))
        );
        assert_eq!(
            parse_next_terminal_event(&mut buf),
            Ok(Some(TerminalEvent::FocusGained))
        );
        assert!(matches!(
            parse_next_terminal_event(&mut buf),
            Ok(Some(TerminalEvent::Key(k))) if k.event.code == KeyCode::Char('j')
        ));
    }

    #[test]
    fn kitty_graphics_apc_reply_is_consumed_without_emitting_key() {
        let mut buf = b"\x1b_Gi=31;OK\x1b\\k".to_vec();
        assert_eq!(parse_next_terminal_event(&mut buf), Ok(None));
        assert!(matches!(
            parse_next_terminal_event(&mut buf),
            Ok(Some(TerminalEvent::Key(k))) if k.event.code == KeyCode::Char('k')
        ));
    }

    #[test]
    fn bracketed_paste_parses_complete_and_chunked_payloads() {
        // Chunked arrival returns IncompleteSequence until ESC[201~ arrives
        let mut buf = b"\x1b[200~hello world".to_vec();
        assert_eq!(parse_next_terminal_event(&mut buf), Err(IncompleteSequence));
        buf.extend_from_slice(b"!\x1b[201~x");
        assert_eq!(
            parse_next_terminal_event(&mut buf),
            Ok(Some(TerminalEvent::Paste("hello world!".to_string())))
        );
        assert!(matches!(
            parse_next_terminal_event(&mut buf),
            Ok(Some(TerminalEvent::Key(k))) if k.event.code == KeyCode::Char('x')
        ));
    }
}
