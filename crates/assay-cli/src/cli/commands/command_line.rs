//! What Assay shows of a command line. Arguments can hold a token, and output is often kept, for
//! example in a client's log or in an inventory file. So Assay names the program and nothing else.

use assay_evidence::sanitize::sanitize_terminal_line;

/// Stands where arguments were left out.
pub(crate) const ARGUMENTS_NOT_SHOWN: &str = "(arguments not shown)";

/// The program, with a note when anything was left out.
///
/// `program` can hold a whole command line: quoted in a shell, written that way in a client's
/// config, or joined by the process scan. Nothing marks where its program ends, so only the first
/// word is shown. A path with a space is cut short, and an argument never shows.
///
/// The word can reach a terminal, so control characters in it are removed or replaced. That happens
/// after the cut: replacing a line break first would join the next word to the program.
pub(crate) fn shown(program: &str, has_arguments: bool) -> String {
    // Space at the end is not an argument.
    let program = program.trim_end();
    let word = program.split(char::is_whitespace).next().unwrap_or("");
    let name = sanitize_terminal_line(word, usize::MAX);
    // `TOKEN=value program` starts with a value. An empty name says nothing, and the next word can
    // be an argument.
    if word.contains('=') || (name.is_empty() && !program.is_empty()) {
        ARGUMENTS_NOT_SHOWN.to_owned()
    } else if has_arguments || word != program {
        format!("{name} {ARGUMENTS_NOT_SHOWN}")
    } else {
        name
    }
}
