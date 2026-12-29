use std::io::{self, Write};

use anyhow::Result;
use brig_proto::worker::CheckInRequest;

use crate::client::Coordinator;
use crate::tasks::lost_in_words;

pub async fn run() -> Result<()> {
    let answer = Coordinator::from_environment()?
        .call_without_retrying(async |client| client.check_in(CheckInRequest {}).await)
        .await?;
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "accepted")?;
    match answer.held {
        Some(task) => writeln!(stdout, "Holds Task {}: {}", task.id, task.title)?,
        None => writeln!(stdout, "Holds no Task")?,
    }
    if let Some(lost) = answer.last_held {
        writeln!(stdout, "{}", lost_in_words(&lost))?;
    }
    Ok(())
}
