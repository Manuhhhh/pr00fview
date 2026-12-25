//! Words of a line that a shell reads.

/// `text` as one word of a POSIX shell command.
pub(crate) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `text` as one word for a shell of Windows. Double quotes are read alike by PowerShell,
/// `cmd` and Git Bash unless the text has something one of them expands; then it is quoted as
/// PowerShell, the one terminals open first, takes it.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn quoted_windows(text: &str) -> String {
    if !text.contains(|c| "\"$`%!".contains(c) || ('\u{201c}'..='\u{201e}').contains(&c)) {
        return format!("\"{text}\"");
    }
    // PowerShell also takes the typographic single quotes as quotes.
    let mut out = String::from("'");
    for c in text.chars() {
        if c == '\'' || ('\u{2018}'..='\u{201b}').contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_for_windows_is_quoted_so_that_nothing_in_it_is_expanded() {
        assert_eq!(quoted_windows(r"C:\my work\a&b"), r#""C:\my work\a&b""#);
        assert_eq!(quoted_windows("it's $(x)"), "'it''s $(x)'");
        assert_eq!(quoted_windows("a%PATH%"), "'a%PATH%'");
        assert_eq!(quoted_windows("$\u{2019}"), "'$\u{2019}\u{2019}'");
    }
}
