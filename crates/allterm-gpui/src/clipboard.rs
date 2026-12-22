use gpui::Keystroke;

pub fn read_text() -> Option<String> {
    let mut cb = arboard::Clipboard::new().ok()?;
    cb.get_text().ok()
}

pub fn write_text(text: &str) -> bool {
    let Ok(mut cb) = arboard::Clipboard::new() else {
        return false;
    };
    cb.set_text(text.to_string()).is_ok()
}

/// Strips line breaks and NUL bytes for single-line input boxes (hosts, passwords, paths, URLs).
pub fn sanitize_single_line(text: &str) -> String {
    text.chars()
        .filter(|&c| !matches!(c, '\r' | '\n' | '\0'))
        .collect()
}

pub fn is_paste_keystroke(ks: &Keystroke) -> bool {
    let ctrl_v = ks.modifiers.control
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && ks.key.eq_ignore_ascii_case("v");
    let shift_ins = ks.modifiers.shift
        && !ks.modifiers.control
        && !ks.modifiers.alt
        && ks.key.eq_ignore_ascii_case("insert");
    ctrl_v || shift_ins
}

pub fn is_copy_keystroke(ks: &Keystroke) -> bool {
    ks.modifiers.control
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && ks.key.eq_ignore_ascii_case("c")
}

pub fn is_cut_keystroke(ks: &Keystroke) -> bool {
    ks.modifiers.control
        && !ks.modifiers.shift
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && ks.key.eq_ignore_ascii_case("x")
}

/// Handles single-line text editing + clipboard shortcuts (`Ctrl+C`, `Ctrl+V`, `Ctrl+X`,
/// `Shift+Insert`, `Ctrl+Backspace`, `Backspace`, and printable characters).
/// Returns `true` if `buf` was mutated and the view should re-render.
pub fn handle_single_line_key(buf: &mut String, ks: &Keystroke, is_secret: bool) -> bool {
    if is_paste_keystroke(ks) {
        if let Some(txt) = read_text() {
            let clean = sanitize_single_line(&txt);
            if !clean.is_empty() {
                buf.push_str(&clean);
                return true;
            }
        }
        return false;
    }
    if is_copy_keystroke(ks) {
        if !is_secret && !buf.is_empty() {
            write_text(buf);
        }
        return false;
    }
    if is_cut_keystroke(ks) {
        if !is_secret && !buf.is_empty() && write_text(buf) {
            buf.clear();
            return true;
        }
        return false;
    }
    if ks.modifiers.control && ks.key == "backspace" {
        if !buf.is_empty() {
            buf.clear();
            return true;
        }
        return false;
    }
    if ks.key == "backspace" {
        return buf.pop().is_some();
    }
    if !ks.modifiers.control && !ks.modifiers.alt && !ks.modifiers.platform {
        if let Some(ch) = &ks.key_char {
            let clean: String = ch.chars().filter(|c| !c.is_control()).collect();
            if !clean.is_empty() {
                buf.push_str(&clean);
                return true;
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_single_line_strips_newlines_and_nul() {
        assert_eq!(sanitize_single_line("  my-host\r\n"), "  my-host");
        assert_eq!(sanitize_single_line("line1\nline2\0end"), "line1line2end");
        assert_eq!(sanitize_single_line("密码123!"), "密码123!");
    }

    #[test]
    fn detects_copy_paste_cut_keystrokes() {
        let mut ks = Keystroke::parse("ctrl-v").unwrap();
        assert!(is_paste_keystroke(&ks));
        assert!(!is_copy_keystroke(&ks));
        assert!(!is_cut_keystroke(&ks));

        ks = Keystroke::parse("ctrl-shift-v").unwrap();
        assert!(is_paste_keystroke(&ks));

        ks = Keystroke::parse("shift-insert").unwrap();
        assert!(is_paste_keystroke(&ks));

        ks = Keystroke::parse("ctrl-c").unwrap();
        assert!(is_copy_keystroke(&ks));

        ks = Keystroke::parse("ctrl-x").unwrap();
        assert!(is_cut_keystroke(&ks));
    }

    #[test]
    fn single_line_handler_blocks_control_chars_and_clears_on_ctrl_backspace() {
        let mut buf = "hello".to_string();
        let ctrl_c = Keystroke::parse("ctrl-c").unwrap();
        let mut ks_with_ctrl = ctrl_c;
        ks_with_ctrl.key_char = Some("\u{3}".into());
        // Password mode must neither copy nor append control char
        assert!(!handle_single_line_key(&mut buf, &ks_with_ctrl, true));
        assert_eq!(buf, "hello");

        let bs = Keystroke::parse("backspace").unwrap();
        assert!(handle_single_line_key(&mut buf, &bs, false));
        assert_eq!(buf, "hell");

        let ctrl_bs = Keystroke::parse("ctrl-backspace").unwrap();
        assert!(handle_single_line_key(&mut buf, &ctrl_bs, false));
        assert!(buf.is_empty());
    }
}
