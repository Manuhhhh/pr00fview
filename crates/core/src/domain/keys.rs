//! What a key press or a paste sends to a terminal program (xterm conventions). Pure rules.

/// One key press, as the window reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyPress {
    /// Lowercase name, such as `a`, `up` or `f5`.
    pub key: String,
    /// The text it types, when it types any.
    pub text: Option<String>,
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    /// The system key, which belongs to the window manager.
    pub platform: bool,
}

/// The bytes a program receives for `press`; `None` when the key sends nothing.
/// `app_cursor` is the mode a program selects to get `ESC O` arrows.
pub fn encode_key(press: &KeyPress, app_cursor: bool) -> Option<Vec<u8>> {
    if press.platform {
        return None;
    }
    // xterm's modifier parameter: 1 + shift + 2·alt + 4·control.
    let modifier =
        1 + u8::from(press.shift) + 2 * u8::from(press.alt) + 4 * u8::from(press.control);
    let escaped = |bytes: &[u8]| {
        let mut out = if press.alt { vec![0x1b] } else { Vec::new() };
        out.extend_from_slice(bytes);
        out
    };
    let cursor = |last: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{last}")
        } else if app_cursor {
            format!("\x1bO{last}")
        } else {
            format!("\x1b[{last}")
        }
        .into_bytes()
    };
    let tilde = |code: u8| {
        if modifier > 1 {
            format!("\x1b[{code};{modifier}~")
        } else {
            format!("\x1b[{code}~")
        }
        .into_bytes()
    };
    let function = |last: char| {
        if modifier > 1 {
            format!("\x1b[1;{modifier}{last}")
        } else {
            format!("\x1bO{last}")
        }
        .into_bytes()
    };
    Some(match press.key.as_str() {
        "up" => cursor('A'),
        "down" => cursor('B'),
        "right" => cursor('C'),
        "left" => cursor('D'),
        "home" => cursor('H'),
        "end" => cursor('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => function('P'),
        "f2" => function('Q'),
        "f3" => function('R'),
        "f4" => function('S'),
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        // Shift+Enter as ESC CR, which agent prompts read as "new line".
        "enter" if press.shift => b"\x1b\r".to_vec(),
        "enter" => escaped(b"\r"),
        "escape" => escaped(b"\x1b"),
        "tab" if press.shift => b"\x1b[Z".to_vec(),
        "tab" => escaped(b"\t"),
        "backspace" if press.control => escaped(b"\x08"),
        "backspace" => escaped(b"\x7f"),
        key => {
            if press.control {
                escaped(&[control_code(key)?])
            } else {
                let text = match &press.text {
                    Some(text) if !text.is_empty() => text.as_str(),
                    _ if key == "space" => " ",
                    _ if key.chars().count() == 1 => key,
                    _ => return None,
                };
                escaped(text.as_bytes())
            }
        }
    })
}

fn control_code(key: &str) -> Option<u8> {
    if key == "space" {
        return Some(0);
    }
    let mut chars = key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return None;
    };
    match c {
        'a'..='z' | 'A'..='Z' | '@' | '[' | '\\' | ']' | '^' | '_' => Some(c as u8 & 0x1f),
        '2' => Some(0),
        '3'..='7' => Some(c as u8 - b'3' + 0x1b),
        '8' | '?' => Some(0x7f),
        '/' => Some(0x1f),
        _ => None,
    }
}

/// One wheel step over a cell, for a program that captures the mouse: the SGR form, or
/// the older one, whose coordinates stop at column and row 223.
pub fn encode_wheel(up: bool, column: u16, row: u16, sgr: bool) -> Vec<u8> {
    let button: u8 = if up { 64 } else { 65 };
    encode_mouse(button, false, column, row, sgr)
}

/// A button report over a cell. `button` carries the protocol's motion and modifier bits;
/// only the SGR form can say which button was released.
pub fn encode_mouse(button: u8, released: bool, column: u16, row: u16, sgr: bool) -> Vec<u8> {
    if sgr {
        let (column, row) = (u32::from(column) + 1, u32::from(row) + 1);
        let end = if released { 'm' } else { 'M' };
        return format!("\x1b[<{button};{column};{row}{end}").into_bytes();
    }
    // Releasing is button 3, keeping the modifiers.
    let button = if released { button | 3 } else { button };
    let byte = |cell: u16| 33 + u8::try_from(cell.min(222)).unwrap_or(222);
    vec![0x1b, b'[', b'M', 32 + button, byte(column), byte(row)]
}

/// Pasted text. Escape characters are dropped from a bracketed paste, so the text cannot
/// close the bracket and run as typed input; unbracketed line breaks arrive as Enter.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', "")).into_bytes()
    } else {
        text.replace("\r\n", "\r").replace('\n', "\r").into_bytes()
    }
}
