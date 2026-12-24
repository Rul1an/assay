//! What Assay shows of a command line. Arguments can hold a token, and output is often kept, for
//! example in a client's log or in an inventory file. So Assay names the program and nothing else.

/// Stands where arguments were left out.
pub(crate) const ARGUMENTS_NOT_SHOWN: &str = "(arguments not shown)";

/// The program, with a note when anything was left out.
///
/// `program` can hold a whole command line: quoted in a shell, written that way in a client's
/// config, or joined by the process scan. Nothing marks where its program ends, so only the first
/// word is shown. A path with a space is cut short, and an argument never shows.
pub(crate) fn shown(program: &str, has_arguments: bool) -> String {
    // Space at the end is not an argument.
    let program = program.trim_end();
    let word = program.split(char::is_whitespace).next().unwrap_or("");
    // `TOKEN=value program` starts with a value. An empty first word names nothing, and the next
    // word can be an argument.
    if word.contains('=') || (word.is_empty() && !program.is_empty()) {
        ARGUMENTS_NOT_SHOWN.to_owned()
    } else if has_arguments || word != program {
        format!("{word} {ARGUMENTS_NOT_SHOWN}")
    } else {
        word.to_owned()
    }
}
