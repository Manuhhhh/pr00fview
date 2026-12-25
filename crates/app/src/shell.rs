//! Words of a line that a shell reads.

/// `text` as one word of a POSIX shell command.
pub(crate) fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// `text` as one word for any shell of Windows. PowerShell, `cmd` and Git Bash read double
/// quotes alike unless the text has something one of them expands. No quoting serves the
/// three then: `None`.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn quoted_windows(text: &str) -> Option<String> {
    // PowerShell also takes the typographic double quotes as quotes.
    let expanded = |c| "\"$`%!".contains(c) || ('\u{201c}'..='\u{201e}').contains(&c);
    (!text.contains(expanded)).then(|| format!("\"{text}\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_for_windows_is_quoted_only_when_every_shell_reads_it_as_it_is() {
        assert_eq!(
            quoted_windows(r"C:\my work\a&b"),
            Some(r#""C:\my work\a&b""#.into())
        );
        // PowerShell, `cmd` or Git Bash would expand these or end the word at them.
        for name in ["x&calc&$", "a`b", "%PATH%", "a!b", "a\"b", "a\u{201d}&b"] {
            assert_eq!(quoted_windows(name), None, "{name}");
        }
    }
}
