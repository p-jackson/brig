use brig_coordinator::{ChangeSize, Task, TaskChange};
use brig_domain::{AttachmentId, ChangeInVerdict, Examination, Outcome, Reviewer, TaskState};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, link_attrs};
use topcoat::view::{View, component, view};

use crate::address::{Address, PANEL};
use crate::results::{Moves, outcome_in_words, still_counts};
use crate::verdict::list_of_files;

const EXAMINATIONS: [Examination; 4] = [
    Examination::Checks,
    Examination::Review(Reviewer::Code),
    Examination::Review(Reviewer::Security),
    Examination::Review(Reviewer::Interface),
];
const COLUMNS: usize = 2 + EXAMINATIONS.len();
const DIGITS_OF_A_SHORT_COMMIT: usize = 12;

struct LatestResult {
    outcome: Outcome,
    round: u32,
    counts: bool,
    attachment: Option<AttachmentId>,
}

enum Cell {
    NotNeeded,
    NotDone,
    Done(LatestResult),
}

impl Cell {
    fn of(change: &TaskChange, examination: Examination, moves: &Moves) -> Self {
        let (latest, is_needed) = match examination {
            Examination::Checks => {
                let checks = change.checks;
                (checks.map(|it| (it.result.into(), it.round)), true)
            }
            Examination::Review(reviewer) => {
                let mut reviews = change.reviews.iter();
                let review = reviews.find(|review| review.reviewer == reviewer);
                let is_needed = change.required_reviews.contains(&reviewer);
                (review.map(|it| (it.result.into(), it.round)), is_needed)
            }
        };
        let Some((outcome, round)) = latest else {
            return if is_needed {
                Self::NotDone
            } else {
                Self::NotNeeded
            };
        };
        let mut handed_in = moves.iter();
        let attachment = handed_in.find(|(_, handed_in)| {
            let result = handed_in.result.as_ref();
            handed_in.change.as_ref() == Some(&change.key)
                && result.is_some_and(|result| result.latest.contains(&examination))
        });
        Self::Done(LatestResult {
            outcome,
            round,
            counts: still_counts(change, examination),
            attachment: attachment.map(|(id, _)| *id),
        })
    }
}

fn said_of<'a>(task: &'a Task, change: &TaskChange) -> Option<&'a ChangeInVerdict> {
    if task.summary.state != TaskState::WaitingForReview {
        return None;
    }
    let said = task.verdict.as_ref()?.changes.iter();
    let mut said = said.filter(|(key, _)| key.as_str() == change.key);
    said.next().map(|(_, said)| said)
}

fn size_in_words(size: ChangeSize) -> String {
    let files = if size.files == 1 { "file" } else { "files" };
    let counted = format!(
        "{} {files}, +{} \u{2212}{}",
        size.files, size.lines_added, size.lines_removed
    );
    match size.files_not_counted {
        0 => counted,
        1 => format!("{counted}, without the lines of 1 file that is not text or is too large"),
        more => {
            format!(
                "{counted}, without the lines of {more} files that are not text or are too large"
            )
        }
    }
}

const fn read_in_words(said: &ChangeInVerdict) -> &'static str {
    match (said.should_be_read, said.files.is_empty()) {
        (false, _) => "no",
        (true, true) => "yes, all of it",
        (true, false) => "yes, these files",
    }
}

#[component]
pub async fn table_of_changes(
    cx: &Cx,
    task: &Task,
    moves: &Moves,
    address: &Address,
) -> Result<impl View> {
    let worker = task.changes.first().map(|change| change.worker.as_str());
    Ok(view! {
        if let Some(worker) = worker {
            <h3 id="changes">"Changes"</h3>
            <p class="dim">
                "The results of the checks and the reviews are the own account of Worker "
                (worker)
                ". The Coordinator ran none of them."
            </p>
            <div class="wide">
                <table class="changes" aria-labelledby="changes">
                    <thead>
                        <tr>
                            <th scope="col">"Change"</th>
                            <th scope="col">"Risk"</th>
                            <th scope="col">"Checks"</th>
                            <th scope="col">"Code"</th>
                            <th scope="col">"Security"</th>
                            <th scope="col">"Interface"</th>
                        </tr>
                    </thead>
                    for change in &task.changes {
                        row_of(
                            change: change,
                            said: said_of(task, change),
                            moves: moves,
                            address: address,
                        )
                    }
                </table>
            </div>
        }
    })
}

#[component]
async fn row_of(
    cx: &Cx,
    change: &TaskChange,
    said: Option<&ChangeInVerdict>,
    moves: &Moves,
    address: &Address,
) -> Result<impl View> {
    let id = format!("change-{}", change.key);
    let of_the_files = format!("{id}.file");
    Ok(view! {
        <tbody id=(&id)>
            <tr>
                <th scope="rowgroup"><code>(&change.key)</code></th>
                <td data-risk=(change.values.risk_level.as_str())>
                    (change.values.risk_level.as_str())
                </td>
                for examination in EXAMINATIONS {
                    <td>
                        cell(cell: Cell::of(change, examination, moves), address: address)
                    </td>
                }
            </tr>
            <tr>
                <td colspan=(COLUMNS.to_string())>
                    if let Some(built) = &change.implemented {
                        <p>
                            "Commit "
                            <code title=(&built.head)>
                                (built.head.get(..DIGITS_OF_A_SHORT_COMMIT).unwrap_or(&built.head))
                            </code>
                            ", "
                            if let Some(size) = built.size {
                                (size_in_words(size))
                            } else {
                                "its size was not kept"
                            }
                        </p>
                        if built.is_due_again {
                            <p>"Due again: what is below it has changed"</p>
                        }
                    } else {
                        <p>"No commit: it is not built"</p>
                    }
                    if let Some(said) = said {
                        <p>"To read: " (read_in_words(said))</p>
                        list_of_files(
                            files: &said.files,
                            of: of_the_files,
                            label: format!("Files of {} to read", change.key),
                        )
                    }
                </td>
            </tr>
        </tbody>
    })
}

#[component]
async fn cell(cx: &Cx, cell: Cell, address: &Address) -> Result<impl View> {
    Ok(view! {
        match &cell {
            Cell::NotNeeded => <span class="dim">"not needed"</span>,
            Cell::NotDone => {
                <span class="marks">
                    <span data-outcome=(outcome_in_words(Outcome::Missing))>
                        (outcome_in_words(Outcome::Missing))
                    </span>
                </span>
            },
            Cell::Done(result) => {
                if let Some(attachment) = result.attachment {
                    <a (link_attrs(cx, address.opening(attachment, PANEL), PrefetchMode::Never))>
                        result_in_the_table(result: result)
                    </a>
                } else {
                    result_in_the_table(result: result)
                }
            },
        }
    })
}

#[component]
async fn result_in_the_table(cx: &Cx, result: &LatestResult) -> Result<impl View> {
    let LatestResult {
        outcome,
        round,
        counts,
        ..
    } = result;
    Ok(view! {
        <span class="marks">
            <span
                if *counts {
                    data-outcome=(outcome_in_words(*outcome))
                }
            >
                (outcome_in_words(*outcome))
            </span>
            " "
            <span class="dim">
                "round "
                (round.to_string())
                if !counts {
                    ", out of date"
                }
            </span>
        </span>
    })
}
