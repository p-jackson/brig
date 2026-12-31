use std::io::{self, Write};

use brig_proto::{Mark, host};
use serde::Serialize;

use crate::attachment::WorkersText;

#[derive(Serialize)]
pub struct Report {
    attachment_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    branch: Option<WorkersText>,
}

impl From<host::Report> for Report {
    fn from(report: host::Report) -> Self {
        let worker = report.worker;
        Self {
            attachment_id: report.attachment_id,
            commit: report.commit,
            branch: report.branch.map(|text| WorkersText { worker, text }),
        }
    }
}

pub fn print_report(out: &mut impl Write, mark: &Mark, report: Option<&Report>) -> io::Result<()> {
    let Some(report) = report else {
        return Ok(());
    };
    writeln!(out, "Report: Attachment {}", report.attachment_id)?;
    if let Some(commit) = &report.commit {
        writeln!(out, "  Commit: {commit}")?;
    }
    if let Some(WorkersText { worker, text }) = &report.branch {
        writeln!(out, "  Branch:")?;
        write!(out, "{}", mark.around(worker, text))?;
    }
    Ok(())
}
