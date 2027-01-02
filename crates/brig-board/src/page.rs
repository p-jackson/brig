use topcoat::Result;
use topcoat::asset::{Asset, asset};
use topcoat::context::Cx;
use topcoat::runtime::{PrefetchMode, link_attrs, script};
use topcoat::view::{Child, View as Markup, component, view};

use crate::address::{Address, PANEL, View};
use crate::counts::counts;
use crate::follow_ups::how_many_to_deal_with;
use crate::panel::panel;
use crate::refusals::how_many_to_be_seen;
use crate::status::status;
use crate::usage::usage;

pub const STYLE: Asset = asset!("assets/board.css");
pub const LOST_CONNECTION: Asset = asset!("assets/lost-connection.js");
pub const FOCUS_SCRIPT: Asset = asset!("assets/focus.js");
pub const PANEL_SCRIPT: Asset = asset!("assets/panel.js");
pub const VERDICT_SCRIPT: Asset = asset!("assets/verdict.js");

#[component]
pub async fn head_of_every_page(cx: &Cx) -> Result<impl Markup> {
    Ok(view! {
        <meta charset="utf-8">
        <meta name="viewport" content="width=device-width, initial-scale=1">
        <title>"Brig"</title>
        <link rel="stylesheet" href=(STYLE)>
    })
}

#[component]
pub async fn frame(cx: &Cx, address: Address, child: Child<'_>) -> Result<impl Markup> {
    let shown = address.view;
    let counted = address.clone();
    let drawn_for = address.without_a_fragment();
    let used_for = address.picked.filter(|_| address.opened.is_none());
    let in_the_panel = address.picked.map(|task| match address.opened {
        Some(attachment) => format!("{task}/{attachment}"),
        None => task.to_string(),
    });
    Ok(view! {
        <!DOCTYPE html>
        <html lang="en">
            <head>
                head_of_every_page()
                <script src=(LOST_CONNECTION)></script>
                <script src=(PANEL_SCRIPT)></script>
                <script src=(FOCUS_SCRIPT)></script>
                <script src=(VERDICT_SCRIPT)></script>
                script()
            </head>
            <body class="board" data-address=(drawn_for)>
                <p id="lost-connection" role="alert" hidden="">
                    "The Coordinator is not answering. This is how things stood at "
                    <time></time>
                    "."
                </p>
                <header>
                    <nav aria-label="Views">
                        #[key(view.id())]
                        for view in View::EVERY {
                            <a
                                id=(view.id())
                                (link_attrs(cx, view.path(), PrefetchMode::Never))
                                if view == shown {
                                    aria-current="page"
                                }
                            >
                                (view.name())
                                if view == View::FollowUps {
                                    how_many_to_deal_with()
                                }
                                if view == View::Refusals {
                                    how_many_to_be_seen()
                                }
                            </a>
                        }
                    </nav>
                    counts(address: counted)
                    status()
                </header>
                <main tabindex="-1">(child)</main>
                <aside
                    id=(PANEL)
                    aria-label="Picked Task"
                    tabindex="-1"
                    if let Some(shown) = &in_the_panel {
                        data-shown=(shown)
                    } else {
                        class="empty"
                    }
                >
                    panel(address: address)
                    if let Some(task) = used_for {
                        usage(task: task)
                    }
                </aside>
                <p id="said" role="status"></p>
            </body>
        </html>
    })
}
