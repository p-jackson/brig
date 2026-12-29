use serde::Deserialize;
use topcoat::Result;
use topcoat::asset::{Asset, asset};
use topcoat::context::Cx;
use topcoat::router::content::Form;
use topcoat::router::error::{SeeOther, see_other};
use topcoat::router::{page, route};
use topcoat::view::{View, view};

use crate::page::head_of_every_page;
use crate::session::{coordinator, give, logged};

pub const SCRIPT: Asset = asset!("assets/sign-in.js");

#[derive(Deserialize)]
struct SignIn {
    link: String,
}

#[page("/sign-in")]
async fn sign_in(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>head_of_every_page()</head>
            <body>
                <form id="sign-in" method="post">
                    <input type="hidden" name="link">
                </form>
                <script src=(SCRIPT)></script>
            </body>
        </html>
    })
}

#[route(POST "/sign-in")]
async fn redeem(cx: &Cx, Form(SignIn { link }): Form<SignIn>) -> Result<SeeOther> {
    if let Some(session) = logged(coordinator(cx).redeem_board_link(&link).await)? {
        give(cx, session.as_str())?;
    }
    Ok(see_other("/"))
}
