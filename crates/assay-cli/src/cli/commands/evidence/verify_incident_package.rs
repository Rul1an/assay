//! Read-only offline verifier for Incident Package v1 outer archives.
//!
//! Defaults to an `assay.incident.verify.v1` verification report.
//! Returns exit code 0 for `package_verified`, 2 for `package_refused` or `verification_unavailable`.

use std::path::PathBuf;

use anyhow::Result;
use assay_evidence::{
    incident_package::verify::verify_incident_package_file_with_decisions,
    sanitize::sanitize_terminal_line, IncidentOutcome, IncidentReason, IncidentVerifyReport,
};
use clap::{Args, ValueEnum};

use crate::exit_codes;
use crate::output_write::{map_write_result, write_document};

#[derive(Debug, Args, Clone)]
pub struct VerifyIncidentPackageArgs {
    /// Incident package archive (.tar)
    #[arg(value_name = "PACKAGE")]
    pub package: PathBuf,

    /// Output format
    #[arg(long, value_enum, default_value_t = IncidentPackageFormat::Json)]
    pub format: IncidentPackageFormat,

    /// Optional external ContextInput JSON file
    #[arg(long, value_name = "CONTEXT")]
    pub context: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, ValueEnum, PartialEq, Eq)]
pub enum IncidentPackageFormat {
    #[default]
    Json,
    /// Preview up to 20 examined proxy decisions after verification.
    Human,
}

pub fn cmd_verify_incident_package(args: VerifyIncidentPackageArgs) -> Result<i32> {
    let mut view = DecisionView::default();
    let mut collect = |event: &serde_json::Value| view.push(&event["data"]);
    let visit: Option<&mut dyn FnMut(&serde_json::Value)> = match args.format {
        IncidentPackageFormat::Json => None,
        IncidentPackageFormat::Human => Some(&mut collect),
    };
    let report = verify(&args, visit);
    let rendered = match args.format {
        IncidentPackageFormat::Json => serde_json::to_string_pretty(&report)?,
        IncidentPackageFormat::Human => view.render(&report),
    };
    let status = map_write_result("stdout", write_document(&mut std::io::stdout(), &rendered));
    if status != exit_codes::EXIT_SUCCESS {
        return Ok(status);
    }
    Ok(if report.outcome == IncidentOutcome::PackageVerified {
        exit_codes::OK
    } else {
        2
    })
}

fn verify(
    args: &VerifyIncidentPackageArgs,
    visit: Option<&mut dyn FnMut(&serde_json::Value)>,
) -> IncidentVerifyReport {
    let context = match super::incident_input::read_context(args.context.as_deref()) {
        Ok(context) => context,
        Err(reason) => return super::incident_input::failure(reason),
    };
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    // Reject FIFOs after opening instead of blocking until a writer appears.
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    match options.open(&args.package) {
        Ok(file) => verify_incident_package_file_with_decisions(file, &context, visit),
        Err(_) => super::incident_input::failure(IncidentReason::IoUnavailable),
    }
}

const MAX_ROWS: usize = 20;
const MAX_CELL_CHARS: usize = 80;

#[derive(Default)]
struct DecisionView {
    rows: Vec<String>,
    total: usize,
}

impl DecisionView {
    fn push(&mut self, data: &serde_json::Value) {
        self.total += 1;
        if self.rows.len() == MAX_ROWS {
            return;
        }
        let cells = [
            "tool",
            "typed_decision",
            "decision",
            "matched_rule",
            "reason_code",
            "tool_call_id",
        ]
        .map(|field| {
            let text = data[field].as_str().unwrap_or_default();
            let safe = sanitize_terminal_line(text, MAX_CELL_CHARS).replace('|', "�");
            if safe.trim().is_empty() {
                "unknown".to_owned()
            } else {
                safe
            }
        });
        self.rows.push(cells.join(" | "));
    }

    fn render(self, report: &IncidentVerifyReport) -> String {
        if report.outcome != IncidentOutcome::PackageVerified {
            let status = if report.outcome == IncidentOutcome::PackageRefused {
                "Package refused"
            } else {
                "Verification unavailable"
            };
            return format!(
                "{status} ({})",
                serde_json::json!(report.reason)
                    .as_str()
                    .unwrap_or("unknown")
            );
        }
        let digest = report
            .artifact_sha256
            .as_deref()
            .expect("verified package digest");
        let mut lines = vec![format!("Package verified\nSHA-256: {digest}")];
        if self.total == 0 {
            lines.push("No examined proxy decisions to show.".into());
        } else {
            lines.push(format!(
                "\nExamined proxy decisions (showing {} of {}, assessment order)",
                self.rows.len(),
                self.total
            ));
            lines.push("Tool | Policy | Forwarding | Rule | Reason | Call ID".into());
            lines.extend(self.rows);
            lines.push("\nForwarding 'allow' permits sending a call. It does not confirm delivery.\nIn a dry run, the policy can deny a call while forwarding is allowed.".into());
        }
        lines.push("Enforcement mode: not established by the decision log\nExternal effect: not established by a decision".into());
        lines.push("Verification does not establish completeness or trust in the sender.".into());
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_bounds_rows_and_cells_and_keeps_untrusted_text_in_one_column() {
        let mut view = DecisionView::default();
        let data = serde_json::json!({
            "tool": format!("read|\n\u{1b}[31m\u{202e}{}", "x".repeat(200)),
            "decision": "allow", "reason": "private text"
        });
        for _ in 0..=MAX_ROWS {
            view.push(&data);
        }
        assert_eq!(view.total, MAX_ROWS + 1);
        assert_eq!(view.rows.len(), MAX_ROWS);
        let row = &view.rows[0];
        assert_eq!(row.matches('|').count(), 5);
        assert!(!row.contains(['\n', '\u{1b}', '\u{202e}']));
        assert!(!row.contains("private text"));
        assert!(row.split(" | ").next().unwrap().chars().count() <= MAX_CELL_CHARS);
    }
}
