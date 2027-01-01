use brig_coordinator::OpenedPullRequest;
use brig_domain::{PullRequestUrl, Ticket, WebAddress};
use topcoat::Result;
use topcoat::context::Cx;
use topcoat::view::{View, component, view};

use crate::session::coordinator;

#[component]
async fn outside(
    cx: &Cx,
    id: String,
    words: String,
    kind: &str,
    address: WebAddress,
) -> Result<impl View> {
    Ok(view! {
        <a
            class="outside"
            id=(id)
            href=(address.as_str())
            target="_blank"
            rel="noopener noreferrer"
            referrerpolicy="no-referrer"
        >
            (words)
            <span class="unseen">
                " ("
                (kind)
                " on "
                (address.site())
                ", opens in a new tab)"
            </span>
        </a>
    })
}

#[component]
pub async fn ticket(cx: &Cx, identifier: &str, id: String) -> Result<impl View> {
    let workspace = coordinator(cx).linear_workspace();
    let parsed = identifier.parse::<Ticket>().ok();
    let address = parsed.and_then(|ticket| ticket.address(workspace));
    Ok(view! {
        if let Some(address) = address {
            outside(id: id, words: identifier.to_owned(), kind: "Ticket", address: address)
        } else {
            (identifier)
        }
    })
}

#[component]
pub async fn pull_requests(cx: &Cx, urls: &[String], id: String) -> Result<impl View> {
    Ok(view! {
        for (place, url) in urls.iter().enumerate() {
            if place > 0 {
                ", "
            }
            if let Ok(url) = url.parse::<PullRequestUrl>() {
                outside(
                    id: format!("{id}-{}", place + 1),
                    words: url.in_short(),
                    kind: "pull request",
                    address: url.address(),
                )
            } else {
                (url)
            }
        }
    })
}

pub fn urls_of(opened: &[OpenedPullRequest]) -> Vec<String> {
    opened.iter().map(|opened| opened.url.clone()).collect()
}

pub const fn pull_request_or_requests(count: usize) -> &'static str {
    if count == 1 {
        "Pull request"
    } else {
        "Pull requests"
    }
}

#[cfg(test)]
pub mod tests {
    use brig_coordinator::Door;
    use brig_domain::TaskFilter;
    use brig_proto::host::edit_task_request::NewTicket;
    use brig_proto::host::{EditTaskRequest, Nothing};

    use crate::all_tasks::tests::{panel, part};
    use crate::server::tests::{Pages, on_configured_pages_of_scenario, on_pages_of_scenario};

    const LINEAR: &str = "linear_workspace = \"corner-shop\"";

    fn link(address: &str, words: &str) -> (String, String) {
        (address.into(), words.into())
    }

    pub fn links_outside(markup: &str) -> Vec<(String, String)> {
        let links = markup.split("<a ").skip(1);
        let links = links.map(|link| link.split_once("</a>").unwrap().0);
        let outside = links.filter(|link| link.contains("href=") && !link.contains("href=\"/"));
        let read = outside.map(|link| {
            for expected in [
                " target=\"_blank\"",
                " rel=\"noopener noreferrer\"",
                " referrerpolicy=\"no-referrer\"",
                ", opens in a new tab)</span>",
            ] {
                assert!(link.contains(expected), "{link}");
            }
            assert!(!link.contains("data-topcoat-link"), "{link}");
            let (address, words) = (part(link, " href=\"", "\""), part(link, ">", "<span"));
            let sites = ["https://github.com/", "https://linear.app/"];
            assert!(sites.iter().any(|site| address.starts_with(site)), "{link}");
            (address.to_owned(), words.to_owned())
        });
        read.collect()
    }

    async fn task_called(pages: &Pages, title: &str) -> i64 {
        let tasks = pages.coordinator.tasks(&TaskFilter::default()).await;
        let tasks = tasks.unwrap().into_iter();
        let mut named = tasks.filter(|task| task.title.starts_with(title));
        named.next().unwrap().id.0
    }

    #[tokio::test]
    async fn every_ticket_and_pull_request_leads_to_the_address_it_names() {
        on_configured_pages_of_scenario("follow-ups", LINEAR, async |pages| {
            let shop = "https://github.com/corner-shop/shop";
            let charge = [
                link(&format!("{shop}/issues/12"), "corner-shop/shop#12"),
                link(&format!("{shop}/pull/41"), "corner-shop/shop#41"),
                link(&format!("{shop}/pull/42"), "corner-shop/shop#42"),
            ];
            let in_linear = |ticket: &str| {
                let address = format!("https://linear.app/corner-shop/issue/{ticket}");
                link(&address, ticket)
            };
            let website = link(
                "https://github.com/corner-shop/website/issues/31",
                "corner-shop/website#31",
            );
            let id = task_called(&pages, "Charge a card").await;
            let page = pages.read(&format!("/tasks?task={id}")).await;
            let listed = part(&page, "<main", "</main>");
            let every: Vec<_> = (charge.iter().cloned())
                .chain([in_linear("SHOP-7"), in_linear("SHOP-8"), website.clone()])
                .collect();
            assert_eq!(links_outside(listed), every);
            assert_eq!(links_outside(panel(&page)), charge);
            assert!(listed.contains(" (pull request on GitHub, opens"), "{page}");
            assert!(listed.contains(" (Ticket on Linear, opens"), "{page}");

            let id = task_called(&pages, "Remove the settings").await;
            let page = pages.read(&format!("/in-progress?task={id}")).await;
            let cards = part(&page, "<main", "</main>");
            assert_eq!(links_outside(cards), [in_linear("SHOP-8"), website]);
            assert_eq!(links_outside(panel(&page)), [in_linear("SHOP-8")]);
            assert!(panel(&page).contains("part of <a"), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn no_link_is_inside_another() {
        on_configured_pages_of_scenario("follow-ups", LINEAR, async |pages| {
            for path in ["/tasks?task=1", "/in-progress?task=3", "/follow-ups?task=1"] {
                let page = pages.read(path).await;
                let mut is_open = false;
                for tag in page.split('<') {
                    if tag.starts_with("a ") {
                        assert!(!is_open, "{tag}");
                        is_open = true;
                    } else if tag.starts_with("button") {
                        assert!(!is_open, "{tag}");
                    } else if tag.starts_with("/a>") {
                        is_open = false;
                    }
                }
            }
        })
        .await;
    }

    #[tokio::test]
    async fn without_a_workspace_a_ticket_in_linear_is_plain_text() {
        on_pages_of_scenario("follow-ups", async |pages| {
            let id = task_called(&pages, "Remove the settings").await;
            for view in ["/tasks", "/in-progress"] {
                let page = pages.read(&format!("{view}?task={id}")).await;
                assert!(!page.contains("linear.app"), "{page}");
                assert!(panel(&page).contains("part of SHOP-8"), "{page}");
                let listed = part(&page, "<main", "</main>");
                assert!(listed.contains("Ticket SHOP-8"), "{page}");
                assert!(page.contains("/corner-shop/website/issues/31"), "{page}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn a_ticket_that_was_edited_is_linked_as_it_was_and_as_it_is() {
        on_configured_pages_of_scenario("follow-ups", LINEAR, async |pages| {
            let id = pages.add("shop", "Look", &[]).await;
            for new_ticket in [
                NewTicket::Ticket("SHOP-9".into()),
                NewTicket::Ticket("corner-shop/shop#9".into()),
                NewTicket::NoTicket(Nothing {}),
            ] {
                let edit = EditTaskRequest {
                    id,
                    new_ticket: Some(new_ticket),
                    ..Default::default()
                };
                let edit = edit.try_into().unwrap();
                let edited = pages.coordinator.edit_task(&edit, Door::Socket);
                edited.await.unwrap();
            }
            let page = pages.read(&format!("/tasks?task={id}")).await;
            let history = part(panel(&page), "<ol class=\"history\"", "</ol>");
            let old = "https://linear.app/corner-shop/issue/SHOP-9";
            let new = link(
                "https://github.com/corner-shop/shop/issues/9",
                "corner-shop/shop#9",
            );
            let expected = [link(old, "SHOP-9"), link(old, "SHOP-9"), new.clone(), new];
            assert_eq!(links_outside(history), expected);
            for none in ["</span>none</del>", "</span>none</ins>"] {
                assert!(history.contains(none), "{history}");
            }
        })
        .await;
    }
}
