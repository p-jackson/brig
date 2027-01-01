use std::error::Error;
use std::sync::Arc;
use std::time::Duration;

use brig_coordinator::{BOARD_SIGN_IN_PATH, Coordinator, StoreError, Update, Updates};
use tokio::time::sleep;
use topcoat::Result;
use topcoat::context::{Cx, context};
use topcoat::router::error::redirect;
use topcoat::router::request::headers;
use topcoat::router::response::{IntoResponse, Response, response_headers};
use topcoat::router::{
    Body, HeaderMap, HeaderValue, Layer, LayerFuture, Next, Path, StatusCode, header, try_endpoint,
};
use topcoat::runtime::connected_untracked;
use topcoat::view::{ViewExt, view};

use crate::page::head_of_every_page;

const COOKIE_SECONDS: u32 = 400 * 24 * 60 * 60;
pub const BEFORE_ASKING_AGAIN: Duration = Duration::from_secs(1);
const ASSETS_PATH: &str = "/_topcoat/assets/";
const SIGNED_OUT_PATH: &str = "/";
const ASKED_FROM: &str = "sec-fetch-site";

pub struct SessionLayer;

struct Session(String);

impl Layer for SessionLayer {
    fn path(&self) -> Option<&Path> {
        None
    }

    fn handle<'a>(&'a self, cx: &'a Cx, body: Body, next: Next<'a>) -> LayerFuture<'a> {
        Box::pin(async move {
            let path = try_endpoint(cx).map(|endpoint| endpoint.path().as_str());
            if path.is_some_and(|path| path.starts_with(ASSETS_PATH)) {
                return next.run(cx, body).await;
            }
            let no_store = HeaderValue::from_static("no-store");
            response_headers(cx).append(header::CACHE_CONTROL, no_store);
            if is_asked_for_by_another_site(headers(cx)) {
                return not_from_elsewhere(cx).await;
            }
            if path == Some(BOARD_SIGN_IN_PATH) {
                return next.run(cx, body).await;
            }
            if let Some(secret) = shown(headers(cx), &cookie_name(cx))
                && is_signed_in(cx, secret).await?
            {
                give(cx, secret)?;
                let cx = cx.with(Session(secret.to_owned()));
                return next.run(&cx, body).await;
            }
            if connected_untracked(cx) {
                return Err(redirect(SIGNED_OUT_PATH).into());
            }
            signed_out(cx).await
        })
    }
}

pub struct SignedInUpdates<'a> {
    cx: &'a Cx,
    secret: &'a str,
    updates: Updates,
}

impl<'a> SignedInUpdates<'a> {
    pub async fn follow(cx: &'a Cx) -> Result<Self> {
        let Session(secret) = context(cx);
        let signed_in = Self {
            cx,
            secret,
            updates: coordinator(cx).updates(),
        };
        signed_in.leave_when_signed_out().await?;
        Ok(signed_in)
    }

    pub async fn wait_for(&mut self, wanted: impl Fn(Update) -> bool) -> Result<()> {
        loop {
            let update = self.updates.next().await;
            let is_wanted = update.is_none_or(&wanted);
            if is_wanted {
                self.updates.skip_to_now();
            }
            self.leave_when_signed_out().await?;
            if is_wanted {
                return Ok(());
            }
        }
    }

    pub async fn read<T, E, Reading>(&self, read: impl Fn() -> Reading) -> Result<T>
    where
        E: Error + Send + Sync + 'static,
        Reading: Future<Output = Result<T, E>>,
    {
        loop {
            match logged(read().await) {
                Err(_) if connected_untracked(self.cx) => {
                    sleep(BEFORE_ASKING_AGAIN).await;
                    self.leave_when_signed_out().await?;
                }
                answer => return Ok(answer?),
            }
        }
    }

    pub async fn leave_when_signed_out(&self) -> Result<()> {
        if is_still_signed_in(self.cx, self.secret).await? {
            Ok(())
        } else {
            Err(redirect(SIGNED_OUT_PATH).into())
        }
    }
}

pub fn coordinator(cx: &Cx) -> &Arc<Coordinator> {
    context(cx)
}

pub fn secret_of_the_session(cx: &Cx) -> &str {
    let Session(secret) = context(cx);
    secret
}

pub fn give(cx: &Cx, secret: &str) -> Result<()> {
    let name = cookie_name(cx);
    let cookie =
        format!("{name}={secret}; Path=/; Max-Age={COOKIE_SECONDS}; HttpOnly; SameSite=Strict");
    response_headers(cx).append(header::SET_COOKIE, cookie.try_into()?);
    Ok(())
}

pub fn logged<T, E: Error + 'static>(result: Result<T, E>) -> Result<T, E> {
    result.inspect_err(|error| {
        let error: &dyn Error = error;
        tracing::error!(error, "the board could not read or write what it needed");
    })
}

async fn is_signed_in(cx: &Cx, secret: &str) -> Result<bool, StoreError> {
    match logged(coordinator(cx).use_board_session(secret).await) {
        Err(_) if connected_untracked(cx) => is_still_signed_in(cx, secret).await,
        answer => answer,
    }
}

async fn is_still_signed_in(cx: &Cx, secret: &str) -> Result<bool, StoreError> {
    loop {
        match logged(coordinator(cx).is_board_session(secret).await) {
            Err(_) if connected_untracked(cx) => sleep(BEFORE_ASKING_AGAIN).await,
            answer => return answer,
        }
    }
}

fn cookie_name(cx: &Cx) -> String {
    format!("brig-session-{}", coordinator(cx).board_port())
}

fn shown<'a>(headers: &'a HeaderMap, cookie: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|cookies| cookies.to_str().ok())
        .flat_map(|cookies| cookies.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(name, value)| (name == cookie).then_some(value))
}

fn is_asked_for_by_another_site(headers: &HeaderMap) -> bool {
    let mut asked_from = headers.get_all(ASKED_FROM).iter();
    asked_from.any(|from| from != "none" && from != "same-origin")
}

async fn not_from_elsewhere(cx: &Cx) -> Result<Response> {
    let page = view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>head_of_every_page()</head>
            <body>
                <main id="from-elsewhere">
                    <h1>"Brig"</h1>
                    <p>
                        "Another page led here, and the board does not open from one. To open it, \
                         run "
                        <code>"brig board"</code>
                        " in a terminal on this computer, or type its address."
                    </p>
                </main>
            </body>
        </html>
    };
    (StatusCode::FORBIDDEN, page.single().await?).into_response(cx)
}

async fn signed_out(cx: &Cx) -> Result<Response> {
    let page = view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>head_of_every_page()</head>
            <body>
                <main id="signed-out">
                    <h1>"Brig"</h1>
                    <p>
                        "You are signed out. To open the board, run "
                        <code>"brig board"</code>
                        " in a terminal on this computer."
                    </p>
                </main>
            </body>
        </html>
    };
    (StatusCode::FORBIDDEN, page.single().await?).into_response(cx)
}
