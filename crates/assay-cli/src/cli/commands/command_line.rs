//! What Assay shows of a command line. Arguments can hold a token, and output is often kept, for
//! example in a client's log or in an inventory file. So Assay names the program and nothing else.

/// Stands where arguments were left out.
pub(crate) const ARGUMENTS_NOT_SHOWN: &str = "(arguments not shown)";

/// The program, with a note when it has arguments.
pub(crate) fn shown(program: &str, has_arguments: bool) -> String {
    if has_arguments {
        format!("{program} {ARGUMENTS_NOT_SHOWN}")
    } else {
        program.to_owned()
    }
}

/// The same for a command line in one string, where nothing marks the end of the program. Only the
/// first word is shown, so a program path with a space is cut short and never runs into an argument.
pub(crate) fn shown_line(line: &str) -> String {
    let (program, has_arguments) = match line.split_once(char::is_whitespace) {
        Some((program, _)) => (program, true),
        None => (line, false),
    };
    // `TOKEN=value program` starts with a value.
    if program.contains('=') {
        return ARGUMENTS_NOT_SHOWN.to_owned();
    }
    shown(program, has_arguments)
}
