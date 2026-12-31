use std::io::{self, Write};

use brig_proto::{Mark, host};
use serde::Serialize;

use crate::attachment::WorkersText;

#[derive(Serialize)]
pub struct PullRequest {
    change: String,
    url: String,
    branch: WorkersText,
    head: String,
}

impl From<host::PullRequest> for PullRequest {
    fn from(opened: host::PullRequest) -> Self {
        Self {
            change: opened.change,
            url: opened.url,
            branch: WorkersText {
                worker: opened.worker,
                text: opened.branch,
            },
            head: opened.head,
        }
    }
}

pub fn print_pull_requests(
    out: &mut impl Write,
    mark: &Mark,
    pull_requests: &[PullRequest],
) -> io::Result<()> {
    if !pull_requests.is_empty() {
        writeln!(out, "Pull requests:")?;
    }
    for opened in pull_requests {
        let WorkersText { worker, text } = &opened.branch;
        writeln!(out, "  {}", opened.change)?;
        writeln!(out, "    URL: {}", opened.url)?;
        writeln!(out, "    Head: {}", opened.head)?;
        writeln!(out, "    Branch:")?;
        write!(out, "{}", mark.around(worker, text))?;
    }
    Ok(())
}
