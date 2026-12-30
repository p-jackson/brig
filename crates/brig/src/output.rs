use std::io::{self, Write};

use anyhow::Result;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Serialize;

pub fn print_json(value: &impl Serialize) -> Result<()> {
    writeln!(io::stdout(), "{}", serde_json::to_string_pretty(value)?)?;
    Ok(())
}

pub fn local_time(at_ms: i64) -> Result<String> {
    let at = Timestamp::from_millisecond(at_ms)?.to_zoned_datetime(TimeZone::system());
    Ok(at.strftime("%Y-%m-%d %H:%M:%S").to_string())
}

pub fn warn(message: &str) {
    let _ = writeln!(io::stderr(), "warning: {message}");
}
