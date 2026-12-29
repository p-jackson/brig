use std::sync::Arc;
use std::time::Duration;

use brig_coordinator::{Coordinator, Update};
use brig_domain::in_words;
use topcoat::Result;
use topcoat::asset::{Asset, asset};
use topcoat::context::{Cx, context};
use topcoat::router::page;
use topcoat::runtime::{SCRIPT, connected, script, shard};
use topcoat::view::{View, emit, live, view};

const LOST_CONNECTION: Asset = asset!("assets/lost-connection.js");
const STYLE: Asset = asset!("assets/board.css");
pub const ASSETS: [Asset; 3] = [SCRIPT, LOST_CONNECTION, STYLE];

const MINUTE: u64 = 60;

#[page("/")]
async fn board(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <meta name="viewport" content="width=device-width, initial-scale=1">
                <title>"Brig"</title>
                <link rel="stylesheet" href=(STYLE)>
                <script src=(LOST_CONNECTION)></script>
                script()
            </head>
            <body>
                <p id="lost-connection" role="alert" hidden="">
                    "The Coordinator is not answering. This is how things stood at "
                    <time></time>
                    "."
                </p>
                <main>
                    <h1>"Brig"</h1>
                    status()
                </main>
            </body>
        </html>
    })
}

#[shard("/board/status")]
async fn status(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let coordinator = context::<Arc<Coordinator>>(cx);
        let mut updates = coordinator.updates();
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
            updates.wait_for(Update::Status).await;
        }
    })
}

fn whole_minutes(uptime: Duration) -> String {
    match uptime.as_secs() / MINUTE {
        0 => "less than a minute".into(),
        minutes => in_words(Duration::from_secs(minutes * MINUTE)),
    }
}
