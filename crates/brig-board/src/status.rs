use std::time::Duration;

use brig_coordinator::Update;
use brig_domain::in_words;
use topcoat::Result;
use topcoat::asset::Asset;
use topcoat::context::Cx;
use topcoat::runtime::{SCRIPT, connected, shard};
use topcoat::view::{View, emit, live};

use crate::page::{FOCUS_SCRIPT, LOST_CONNECTION, PANEL_SCRIPT, STYLE, VERDICT_SCRIPT};
use crate::session::{SignedInUpdates, coordinator};
use crate::sign_in;

pub const ASSETS: [Asset; 7] = [
    SCRIPT,
    LOST_CONNECTION,
    FOCUS_SCRIPT,
    PANEL_SCRIPT,
    VERDICT_SCRIPT,
    STYLE,
    sign_in::SCRIPT,
];

const MINUTE: u64 = 60;

#[shard("/board/status")]
pub async fn status(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let coordinator = coordinator(cx);
        let mut updates = SignedInUpdates::follow(cx).await?;
        loop {
            let now = coordinator.status();
            let token = emit! {
                <p id="status">
                    "Version "
                    (now.version)
                    " ("
                    (now.commit)
                    "), up for "
                    (whole_minutes(now.uptime))
                </p>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            updates.wait_for(|update| update == Update::Status).await?;
        }
    })
}

pub fn whole_minutes(uptime: Duration) -> String {
    match uptime.as_secs() / MINUTE {
        0 => "less than a minute".into(),
        minutes => in_words(Duration::from_secs(minutes * MINUTE)),
    }
}
