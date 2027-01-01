use std::io::{self, Write};

use anyhow::Result;
use brig_coordinator::Paths;
use brig_proto::host::TestAlertRequest;

use crate::client::call;

pub fn test(paths: &Paths) -> Result<()> {
    call(paths, async |client| {
        client.test_alert(TestAlertRequest {}).await
    })?;
    writeln!(io::stdout(), "sent: the Alert command worked")?;
    Ok(())
}
