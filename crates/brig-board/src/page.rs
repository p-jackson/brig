use topcoat::Result;
use topcoat::asset::{Asset, asset};
use topcoat::context::Cx;
use topcoat::view::{View, component, view};

pub const STYLE: Asset = asset!("assets/board.css");

#[component]
pub async fn head_of_every_page(cx: &Cx) -> Result<impl View> {
    Ok(view! {
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <title>"Brig"</title>
        <link rel="stylesheet" href=(STYLE)>
    })
}
