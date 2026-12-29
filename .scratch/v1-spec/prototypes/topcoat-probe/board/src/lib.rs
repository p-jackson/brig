//! All Topcoat pages, routes, the shard and the asset declarations live in
//! this *library* crate. The `server` binary only builds the router.

use std::sync::Mutex;

use tokio::sync::broadcast;
use topcoat::{
    Result,
    asset::{Asset, asset},
    context::{Cx, context},
    router::{
        error::{SeeOther, see_other},
        page, route,
    },
    runtime::{connected, shard},
    view::{View, emit, live, view},
};

/// Added for question C.2: Rust code unrelated to assets, placed above the
/// asset declarations so their line numbers shift.
pub fn unrelated() -> u32 {
    41 + 1
}

pub const BOARD_JS: Asset = asset!("assets/board.js");
pub const BOARD_CSS: Asset = asset!("assets/board.css");
pub const CONTROL_JS: Asset = asset!("assets/control.js");

#[derive(Clone)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub stage: &'static str,
}

/// Shared state, registered on the router with `.with(BoardState::new())`.
pub struct BoardState {
    tasks: Mutex<Vec<Task>>,
    changed: broadcast::Sender<()>,
}

impl Default for BoardState {
    fn default() -> Self {
        Self::new()
    }
}

impl BoardState {
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(vec![Task {
                id: 1,
                // Untrusted text: must come out escaped.
                title: "<script>window.__xss = 1</script><img src=x onerror=\"window.__xss = 2\">".to_owned(),
                stage: "queued",
            }]),
            changed: broadcast::channel(16).0,
        }
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.tasks.lock().unwrap().clone()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<()> {
        self.changed.subscribe()
    }

    pub fn add(&self) -> u64 {
        let id = {
            let mut tasks = self.tasks.lock().unwrap();
            let id = tasks.len() as u64 + 1;
            tasks.push(Task { id, title: format!("task {id}"), stage: "queued" });
            id
        };
        let _ = self.changed.send(());
        id
    }

    pub fn approve_all(&self) {
        for task in self.tasks.lock().unwrap().iter_mut() {
            task.stage = "approved";
        }
        let _ = self.changed.send(());
    }
}

#[page("/")]
async fn board_page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <title>"probe board"</title>
                topcoat::runtime::script()
                <link rel="stylesheet" href=(BOARD_CSS)>
                <script src=(BOARD_JS)></script>
            </head>
            <body>
                <h1 id="heading">"Board"</h1>
                task_board()
                <form method="post" action="/approve">
                    <button id="approve" type="submit">"Approve all"</button>
                </form>
            </body>
        </html>
    })
}

#[shard]
async fn task_board(cx: &Cx) -> Result<impl View> {
    Ok(live! {
        let state = context::<BoardState>(cx);
        let mut changed = state.subscribe();
        loop {
            let token = emit! {
                <ul id="tasks">
                    for task in state.tasks() {
                        <li id=(format!("task-{}", task.id)) data-stage=(task.stage)>
                            (task.title.clone())
                        </li>
                    }
                </ul>
            }?;
            if !connected(cx) {
                break Ok(token);
            }
            changed.recv().await.ok();
        }
    })
}

/// Control for question A: a page whose live region emits twice *during the
/// HTTP response* (the suspense/streaming case the board page avoids).
#[page("/streamed")]
async fn streamed_page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <title>"probe streamed"</title>
                <link rel="stylesheet" href=(BOARD_CSS)>
            </head>
            <body>
                (live! {
                    emit! { <p id="slow">"loading"</p> }?;
                    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    emit! { <p id="slow">"done"</p> }
                })
            </body>
        </html>
    })
}

/// Control for question A: a page that deliberately breaks the policy three
/// ways (inline script, inline style, `new Function` from a same-origin
/// script), to show the probe's detectors fire when they should.
#[page("/control")]
async fn control_page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                <meta charset="utf-8">
                <title>"probe control"</title>
                <script>"window.__inline = 1;"</script>
                <script src=(CONTROL_JS)></script>
            </head>
            <body>
                <p id="styled" style="color: rgb(255, 0, 0)">"inline style"</p>
            </body>
        </html>
    })
}

/// Plain POST, driven by curl: changes state and fires the channel.
#[route(POST "/api/bump")]
async fn bump(cx: &Cx) -> Result<String> {
    Ok(format!("{}\n", context::<BoardState>(cx).add()))
}

/// Form target: changes state, then POST/redirect/GET.
#[route(POST "/approve")]
async fn approve(cx: &Cx) -> Result<SeeOther> {
    context::<BoardState>(cx).approve_all();
    Ok(see_other("/"))
}

/// Added for question C.2 as well: a new route.
#[route(GET "/health")]
async fn health(cx: &Cx) -> Result<String> {
    let _ = cx;
    Ok(format!("ok {}\n", unrelated()))
}
