//! What Assay shows of a command line. Arguments can hold a token, and output is often kept, for
//! example in a client's log or in an inventory file. So Assay names the program and nothing else.

use std::borrow::Cow;

/// `word` as a shell reads it back. A pack chooses its rule ids, so an id can hold a space or a
/// command, and a user who pastes the hint must run neither. `None` for a word that starts with `-`,
/// which `assay` would read as an option, and on Windows for a word that starts with `@`, which
/// PowerShell reads as a variable, or that needs quotes: `cmd` and PowerShell do not agree on what a
/// quote is.
pub(crate) fn shell_word(word: &str) -> Option<Cow<'_, str>> {
    let plain = |c: char| {
        c.is_ascii_alphanumeric() || "@:./_-+".contains(c) || (cfg!(windows) && c == '\\')
    };
    if word.starts_with('-') || (cfg!(windows) && word.starts_with('@')) {
        None
    } else if !word.is_empty() && word.chars().all(plain) {
        Some(Cow::Borrowed(word))
    } else if cfg!(windows) {
        None
    } else {
        Some(Cow::Owned(format!("'{}'", word.replace('\'', r"'\''"))))
    }
}

/// Stands where arguments were left out.
pub(crate) const ARGUMENTS_NOT_SHOWN: &str = "(arguments not shown)";

/// The program, with a note when anything was left out.
///
/// `program` can hold a whole command line: quoted in a shell, written that way in a client's
/// config, or joined by the process scan. Nothing marks where its program ends, so only the first
/// word is shown. A path with a space is cut short, and an argument never shows.
///
/// The word can reach a terminal. When it holds a character that controls one or cannot be seen, it
/// is shown as `{:?}` shows it. Removing that character instead could leave the name of another
/// program. The cut comes first, because an escaped line break no longer ends the word.
pub(crate) fn shown(program: &str, has_arguments: bool) -> String {
    // Space at the end is not an argument.
    let program = program.trim_end();
    let word = program.split(char::is_whitespace).next().unwrap_or("");
    // `{:?}` escapes what is not printable, and a character that combines with the one before it. It
    // escapes a backslash and a quote too, but on their own they are no reason to use it.
    let as_is = |c: char| matches!(c, '\\' | '\'' | '"') || c.escape_debug().eq([c]);
    let name = if word.chars().all(as_is) {
        word.to_owned()
    } else {
        format!("{word:?}")
    };
    // `TOKEN=value program` starts with a value. An empty first word names nothing, and the next
    // word can be an argument.
    if word.contains('=') || (word.is_empty() && !program.is_empty()) {
        ARGUMENTS_NOT_SHOWN.to_owned()
    } else if has_arguments || word != program {
        format!("{name} {ARGUMENTS_NOT_SHOWN}")
    } else {
        name
    }
}
