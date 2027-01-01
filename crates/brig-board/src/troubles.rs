use brig_coordinator::{AlertCommandStanding, Update};
use brig_domain::with_hidden_shown;
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::connected;
use topcoat::view::{View, component, emit, live};

use crate::follow_ups::{MOST_DRAWN, more_than};
use crate::leftovers::command;
use crate::session::{SignedInUpdates, coordinator};
use crate::workers::port_taken;

#[derive(PartialEq)]
struct Shown {
    alert_command: Option<String>,
    all: usize,
    ports_taken: Vec<(String, u16)>,
}

impl Shown {
    fn is_nothing(&self) -> bool {
        self.alert_command.is_none() && self.all == 0
    }
}

async fn read(cx: &Cx, updates: &SignedInUpdates<'_>) -> Result<Shown> {
    let coordinator = coordinator(cx);
    let workers = updates.read(|| coordinator.workers()).await?.into_iter();
    let taken = workers.filter_map(|worker| {
        let port = port_taken(&worker)?;
        Some((worker.name, port))
    });
    let mut ports_taken: Vec<_> = taken.collect();
    let all = ports_taken.len();
    ports_taken.truncate(MOST_DRAWN);
    Ok(Shown {
        alert_command: why_alerts_fail(coordinator.status().alert_command),
        all,
        ports_taken,
    })
}

fn why_alerts_fail(standing: AlertCommandStanding) -> Option<String> {
    match standing {
        AlertCommandStanding::Failed(why) => Some(with_hidden_shown(&why)),
        AlertCommandStanding::Off | AlertCommandStanding::NotRun | AlertCommandStanding::Worked => {
            None
        }
    }
}

const fn changes_a_trouble(update: Update) -> bool {
    matches!(update, Update::Status | Update::Workers)
}

#[component]
pub async fn troubles(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let mut updates = SignedInUpdates::follow(cx).await?;
        let mut shown = read(cx, &updates).await?;
        loop {
            let token = emit! {
                if !shown.is_nothing() {
                    <section class="project" id="troubles">
                        <h2 tabindex="-1">"Not working"</h2>
                        if let Some(why) = &shown.alert_command {
                            <div class="notice" id="alert-command">
                                <p>
                                    <strong>"The last Alert did not reach you"</strong>
                                    ": "
                                    (why)
                                    ". "
                                    <code>"alert_command"</code>
                                    " in the configuration file is what sends one. This line goes \
                                     once an Alert is sent again."
                                </p>
                                command(
                                    id: "test-alerts".to_owned(),
                                    words: "brig alert test".to_owned(),
                                    does: "sends a sample.",
                                )
                            </div>
                        }
                        for (worker, port) in &shown.ports_taken {
                            <p class="notice" id=(format!("port-of-{worker}"))>
                                <strong>"Worker " (worker) ": port " (port.to_string()) " taken"</strong>
                                ". Another program had this Worker\u{2019}s port when the Coordinator \
                                 started, so the Worker cannot reach it. Stop that program, and then \
                                 start the Coordinator again."
                            </p>
                        }
                        if let Some(more) = more_than(shown.all, &shown.ports_taken) {
                            <p class="hint" id="more-ports">
                                (more)
                                " "
                                <code>"brig worker list"</code>
                                " lists every Worker."
                            </p>
                        }
                    </section>
                }
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            loop {
                updates.wait_for(changes_a_trouble).await?;
                let now = read(cx, &updates).await?;
                if now != shown {
                    shown = now;
                    break;
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_command_that_failed_is_a_trouble() {
        for standing in [
            AlertCommandStanding::Off,
            AlertCommandStanding::NotRun,
            AlertCommandStanding::Worked,
        ] {
            assert_eq!(why_alerts_fail(standing), None);
        }
        let failed = AlertCommandStanding::Failed("could not start `a\u{202e}b`".into());
        let why = why_alerts_fail(failed);
        assert_eq!(why.as_deref(), Some("could not start `a[U+202E]b`"));
    }
}
