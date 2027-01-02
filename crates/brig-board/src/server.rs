use std::io;
use std::path::Path;
use std::sync::Arc;

use brig_coordinator::{BoardListener, Coordinator, Stop};
use topcoat::asset::{Asset, AssetBundle, RouterBuilderAssetExt};
use topcoat::router::{BodyLimit, Router, RouterBuilder, RouterBuilderDiscoverExt};
use topcoat::runtime::RuntimeLayer;

use crate::connections::{self, Door};
use crate::seal::Seals;
use crate::session::SessionLayer;
use crate::status::ASSETS;

const MOST_BYTES_OF_AN_ENCODED_BYTE: usize = 6;
const BYTES_OF_THE_OTHER_FIELDS: usize = 16 * 1024;

/// The board with its assets, ready to be served.
pub struct Board {
    assets: AssetBundle,
    seals: Seals,
}

impl Board {
    /// Loads the assets from beside the running program. Refuses a bundle that lacks one, because
    /// a page that names it would fail.
    pub fn load() -> io::Result<Self> {
        Self::with(AssetBundle::load()?)
    }

    /// Loads the assets from `directory`, and refuses the same bundles as [`load`](Self::load).
    pub fn load_from(directory: &Path) -> io::Result<Self> {
        Self::with(AssetBundle::load_dir(directory)?)
    }

    fn with(assets: AssetBundle) -> io::Result<Self> {
        let is_there = |asset: Asset| {
            let file = assets.get(asset.id());
            file.is_some_and(|file| assets.dir().join(file.name()).is_file())
        };
        if ASSETS.into_iter().all(is_there) {
            let seals = Seals::new()?;
            return Ok(Self { assets, seals });
        }
        let directory = assets.dir().display();
        Err(io::Error::other(format!(
            "the asset bundle at {directory} is out of date"
        )))
    }

    /// Serves the board until `stop` completes.
    pub async fn serve(self, coordinator: Arc<Coordinator>, listener: BoardListener, stop: Stop) {
        let origin = coordinator.board_origin();
        let router = router(coordinator, self.seals).assets(self.assets).build();
        connections::serve(Door::new(router, &origin), listener, stop).await;
    }
}

fn router(coordinator: Arc<Coordinator>, seals: Seals) -> RouterBuilder {
    Router::builder()
        .discover()
        .with(BodyLimit::max(most_bytes_of_a_form(&coordinator)))
        .with(coordinator)
        .with(seals)
        .layer(SessionLayer)
        .layer(RuntimeLayer::new())
}

fn most_bytes_of_a_form(coordinator: &Coordinator) -> usize {
    let text = usize::try_from(coordinator.attachment_bytes()).unwrap_or(usize::MAX);
    text.saturating_mul(MOST_BYTES_OF_AN_ENCODED_BYTE)
        .saturating_add(BYTES_OF_THE_OTHER_FIELDS)
}

#[cfg(test)]
pub mod tests {
    use std::cell::Cell;
    use std::fmt::Display;
    use std::path::PathBuf;
    use std::time::Duration;
    use std::{env, fs, thread};

    use brig_coordinator::{COMMIT, Clock, ClockHands, Paths, VERSION, with_coordinator};
    use brig_domain::{FollowUpFilter, TaskFilter, TaskId};
    use brig_testkit::build_scenario;
    use hyper::http::request::Builder;
    use jiff::Timestamp;
    use tokio::runtime;
    use tokio::task::spawn_blocking;
    use topcoat::Result;
    use topcoat::asset::{AssetConfig, Manifest, ManifestEntry, RawAsset};
    use topcoat::context::{Cx, context};
    use topcoat::router::page;
    use topcoat::router::request::Request;
    use topcoat::router::{Body, HeaderMap, HeaderName, Method, StatusCode, header, to_bytes};

    use topcoat::runtime::RUNTIME_HEADER;
    use topcoat::view::{View, view};

    use super::*;
    use crate::all_tasks::tests::part;
    use crate::links::tests::links_outside;

    const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

    const A_SMALL_STACK: usize = 1536 * 1024;

    #[page("/panics")]
    async fn panics(cx: &Cx) -> Result<impl View> {
        let missing = context::<String>(cx);
        Ok(view! { <p>(missing.clone())</p> })
    }

    const BROWSER: &str = r#"printf '%s' "$1" > "$0""#;

    pub struct Pages {
        pub time: ClockHands,
        pub coordinator: Arc<Coordinator>,
        opened: PathBuf,
        door: Door,
        session: String,
        seals: Seals,
    }

    pub struct Answer {
        pub status: StatusCode,
        headers: HeaderMap,
        pub body: String,
    }

    impl Answer {
        pub fn header(&self, name: HeaderName) -> Option<&str> {
            let mut values = self.headers.get_all(name).iter();
            let value = values.next().map(|value| value.to_str().unwrap());
            assert_eq!(values.next(), None);
            value
        }

        pub fn assert_signed_out(&self) {
            assert_eq!(self.status, StatusCode::FORBIDDEN);
            assert_eq!(self.header(header::SET_COOKIE), None);
            assert!(self.body.contains("<code>brig board</code>"));
            for shown_when_signed_in in [VERSION, "status", "<script", "Not Found"] {
                assert!(!self.body.contains(shown_when_signed_in), "{}", self.body);
            }
        }
    }

    impl Pages {
        fn origin(&self) -> String {
            self.coordinator.board_origin()
        }

        pub fn request(&self, method: Method, path: &str) -> Builder {
            let origin = self.origin();
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::HOST, origin.strip_prefix("http://").unwrap())
                .header(header::ORIGIN, origin)
        }

        pub fn signed_in(&self, method: Method, path: &str) -> Builder {
            let cookies = format!("theme=dark; brig-session-24700={}", self.session);
            self.request(method, path).header(header::COOKIE, cookies)
        }

        pub async fn send(&self, request: Builder, body: impl Into<Body>) -> Answer {
            let request = request.body(body.into()).unwrap();
            let response = self.door.answer(request).await;
            let (status, headers) = (response.status(), response.headers().clone());
            let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
            let body = String::from_utf8(body.to_vec()).unwrap();
            let answer = Answer {
                status,
                headers,
                body,
            };
            let policy = answer.header(header::CONTENT_SECURITY_POLICY);
            assert_eq!(policy, Some(POLICY));
            let opener = HeaderName::from_static("cross-origin-opener-policy");
            assert_eq!(answer.header(opener), Some("same-origin"));
            answer
        }

        pub fn seal(&self, act: &str, task: i64, of: impl Display) -> String {
            self.seals.of(&self.session, act, TaskId(task), of)
        }

        pub async fn read_in_use(&self, path: &str) -> String {
            let request = self.signed_in(Method::POST, path);
            let request = request.header(header::CONTENT_TYPE, "application/json");
            let request = request.header(RUNTIME_HEADER.clone(), "true");
            let answer = self.send(request, r#"{"signals":{}}"#).await;
            assert_eq!(answer.status, StatusCode::OK, "{path}");
            links_outside(&answer.body);
            answer.body
        }

        pub async fn ask(&self, method: Method, path: &str) -> Answer {
            self.send(self.signed_in(method, path), Body::empty()).await
        }

        async fn board(&self) -> String {
            self.read("/tasks").await
        }

        pub async fn read(&self, path: &str) -> String {
            let answer = self.ask(Method::GET, path).await;
            assert_eq!(answer.status, StatusCode::OK, "{}", answer.body);
            links_outside(&answer.body);
            answer.body
        }

        async fn link(&self) -> String {
            self.coordinator.open_board().await.unwrap();
            let link = fs::read_to_string(&self.opened).unwrap();
            let start = format!("{}/sign-in#", self.origin());
            link.strip_prefix(&start).unwrap().to_owned()
        }

        async fn redeem(&self, link: &str) -> Answer {
            let form = "application/x-www-form-urlencoded";
            let request = self.request(Method::POST, "/sign-in");
            let request = request.header(header::CONTENT_TYPE, form);
            let answer = self.send(request, format!("link={link}")).await;
            assert_eq!(answer.status, StatusCode::SEE_OTHER);
            assert_eq!(answer.header(header::LOCATION), Some("/"));
            answer
        }
    }

    fn session_in(answer: &Answer) -> Option<&str> {
        let cookie = answer.header(header::SET_COOKIE)?;
        let (session, attributes) = cookie.split_once("; ").unwrap();
        let expected = "Path=/; Max-Age=34560000; HttpOnly; SameSite=Strict";
        assert_eq!(attributes, expected);
        Some(session.strip_prefix("brig-session-24700=").unwrap())
    }

    pub async fn on_pages(act: impl AsyncFnOnce(Pages)) {
        let home = tempfile::tempdir().unwrap();
        on_pages_of(home.path(), Timestamp::UNIX_EPOCH, "", act).await;
    }

    pub async fn on_pages_of_scenario(name: &'static str, act: impl AsyncFnOnce(Pages)) {
        on_configured_pages_of_scenario(name, "", act).await;
    }

    pub async fn on_configured_pages_of_scenario(
        name: &'static str,
        settings: &str,
        act: impl AsyncFnOnce(Pages),
    ) {
        let home = tempfile::tempdir().unwrap();
        let paths = Paths::under(home.path());
        let built = spawn_blocking(move || build_scenario(name, &paths));
        built.await.unwrap().unwrap();
        on_pages_of(home.path(), Timestamp::now(), settings, act).await;
    }

    async fn on_pages_of(
        home: &Path,
        now: Timestamp,
        settings: &str,
        act: impl AsyncFnOnce(Pages),
    ) {
        let (time, clock) = Clock::set_at(now);
        let paths = Paths::under(home);
        let opened = home.join("opened");
        let config = format!(
            "worker_ports = \"os\"\nalert_command = []\nbrowser_command = [\"sh\", \"-c\", {BROWSER:?}, {opened:?}]\n{settings}"
        );
        fs::write(paths.config_file(), config).unwrap();
        with_coordinator(&paths, clock, async |coordinator| {
            let seals = Seals::new().unwrap();
            let router = router(Arc::clone(coordinator), seals.clone())
                .assets(stub_assets())
                .build();
            let mut pages = Pages {
                time,
                coordinator: Arc::clone(coordinator),
                opened,
                seals,
                door: Door::new(router, &coordinator.board_origin()),
                session: String::new(),
            };
            let redeemed = pages.redeem(&pages.link().await).await;
            session_in(&redeemed)
                .unwrap()
                .clone_into(&mut pages.session);
            act(pages).await;
        })
        .await
        .unwrap();
    }

    fn stub_assets() -> AssetConfig {
        let this_program = fs::read(env::current_exe().unwrap()).unwrap();
        let assets = RawAsset::find_in_binary(&this_program)
            .iter()
            .map(|asset| ManifestEntry {
                id: asset.id(),
                file: asset.path().to_string(),
                hash: String::new(),
                content_type: "text/plain".into(),
            })
            .collect();
        AssetConfig::hosted_at("/stub", Manifest { version: 1, assets })
    }

    #[tokio::test]
    async fn the_board_shows_the_version_and_how_long_the_coordinator_has_been_up() {
        on_pages(async |pages| {
            for (uptime, words) in [
                (0, "less than a minute"),
                (59, "less than a minute"),
                (60, "1m"),
                (3 * 3600 + 5 * 60 + 59, "3h 5m"),
            ] {
                let now = Timestamp::UNIX_EPOCH + Duration::from_secs(uptime);
                pages.time.set(now);
                let page = pages.board().await;
                let expected = format!("Version {VERSION} ({COMMIT}), up for {words}</p>");
                assert!(page.contains(&expected), "{page}");
            }
        })
        .await;
    }

    async fn every_box_is_open_once(pages: &Pages) -> usize {
        pages.time.pass(Duration::from_mins(15));
        let everything = TaskFilter::default();
        let tasks = pages.coordinator.tasks(&everything).await.unwrap();
        let mut boxes = 0;
        for summary in tasks {
            let task = pages.coordinator.task(summary.id).await.unwrap();
            let attachments = task
                .attachments
                .iter()
                .map(|it| format!("attachment={}", it.id));
            let mut shown = vec![String::new()];
            shown.extend(attachments);
            if let Some(verdict) = &task.verdict {
                let kinds = ["approve", "send-back", "reject"];
                shown.extend(kinds.map(|kind| format!("{kind}={}", verdict.id)));
            }
            if let Some(claim) = &task.summary.claim {
                let claim = crate::release::shown(claim);
                shown.push(format!("release={claim}"));
            }
            for view in ["/in-progress", "/tasks", "/refusals"] {
                for shown in &shown {
                    let path = format!("{view}?task={}&{shown}", summary.id);
                    let page = pages.read_in_use(&path).await;
                    boxes += page.matches("data-box=").count();
                    boxes += page.matches("data-seen=").count();
                }
            }
        }
        let all = FollowUpFilter {
            includes_dealt_with: true,
            ..FollowUpFilter::default()
        };
        for follow_up in pages.coordinator.follow_ups(&all).await.unwrap() {
            let (id, task) = (follow_up.id, follow_up.task);
            let path = format!("/follow-ups?task={task}&attachment={id}&add={id}&dealt-with=shown");
            let page = pages.read_in_use(&path).await;
            boxes += page.matches("data-box=").count();
        }
        boxes
    }

    #[test]
    fn every_page_is_drawn_on_a_much_smaller_stack_than_the_coordinators() {
        for (scenario, fewest_boxes) in [
            ("verdicts", 20),
            ("all-tasks", 6),
            ("follow-ups", 7),
            ("refusals", 2),
            ("usage-by-stage", 1),
        ] {
            let home = tempfile::tempdir().unwrap();
            build_scenario(scenario, &Paths::under(home.path())).unwrap();
            let draws = move || {
                let boxes = Cell::new(0);
                let draws = on_pages_of(home.path(), Timestamp::now(), "", async |pages| {
                    boxes.set(every_box_is_open_once(&pages).await);
                });
                let runtime = runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(Box::pin(draws));
                boxes.get()
            };
            let thread = thread::Builder::new().stack_size(A_SMALL_STACK);
            let boxes = thread.spawn(draws).unwrap().join().unwrap();
            assert!(boxes >= fewest_boxes, "{scenario} has {boxes} boxes");
        }
    }

    #[tokio::test]
    async fn the_board_opens_at_its_first_view() {
        on_pages(async |pages| {
            let answer = pages.ask(Method::GET, "/").await;
            assert_eq!(answer.status, StatusCode::SEE_OTHER);
            assert_eq!(answer.header(header::LOCATION), Some("/in-progress"));
            for (path, current) in [
                ("/in-progress", 0),
                ("/tasks", 1),
                ("/follow-ups", 2),
                ("/refusals", 3),
            ] {
                let page = pages.read(path).await;
                let views: Vec<_> = part(&page, "<nav", "</nav>").split("</a>").collect();
                let [first, second, third, fourth, _] = views[..] else {
                    panic!("{views:?}");
                };
                assert!(first.contains("href=\"/in-progress\""), "{first}");
                assert!(first.ends_with(">In progress"), "{first}");
                assert!(second.contains("href=\"/tasks\""), "{second}");
                assert!(second.ends_with(">All Tasks"), "{second}");
                assert!(third.contains("href=\"/follow-ups\""), "{third}");
                assert!(third.contains(">Follow-ups"), "{third}");
                assert!(fourth.contains("href=\"/refusals\""), "{fourth}");
                assert!(fourth.contains(">Refusals and leftovers"), "{fourth}");
                let is_current = |view: &&str| view.contains("aria-current=\"page\"");
                assert_eq!(views.iter().position(is_current), Some(current));
            }
        })
        .await;
    }

    #[tokio::test]
    async fn the_lost_connection_script_comes_before_the_runtime_and_nothing_is_inline() {
        on_pages(async |pages| {
            let page = pages.board().await;
            let scripts: Vec<&str> = page.split("<script").skip(1).collect();
            assert_eq!(scripts.len(), 5, "{page}");
            assert!(
                scripts[0].contains("lost-connection.js\"></script>"),
                "{page}"
            );
            assert!(scripts[1].contains("panel.js\"></script>"), "{page}");
            assert!(scripts[2].contains("focus.js\"></script>"), "{page}");
            assert!(scripts[3].contains("verdict.js\"></script>"), "{page}");
            assert!(scripts[4].contains("type=\"module\""), "{page}");
            assert!(scripts[4].contains("src="), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn the_live_region_has_a_fixed_path() {
        on_pages(async |pages| {
            assert!(pages.board().await.contains("/board/status"));
            let answer = pages.ask(Method::POST, "/board/status").await;
            assert_ne!(answer.status, StatusCode::NOT_FOUND);
        })
        .await;
    }

    #[tokio::test]
    async fn every_answer_to_a_session_carries_the_policy_and_is_not_kept() {
        on_pages(async |pages| {
            for (method, path, expected) in [
                (Method::GET, "/", StatusCode::SEE_OTHER),
                (Method::GET, "/in-progress", StatusCode::OK),
                (Method::GET, "/tasks", StatusCode::OK),
                (Method::GET, "/follow-ups", StatusCode::OK),
                (Method::GET, "/refusals", StatusCode::OK),
                (Method::GET, "/follow-up-text", StatusCode::NOT_FOUND),
                (Method::GET, "/sign-in", StatusCode::OK),
                (Method::GET, "/no-such-page", StatusCode::NOT_FOUND),
                (Method::DELETE, "/", StatusCode::METHOD_NOT_ALLOWED),
                (Method::GET, "/panics", StatusCode::INTERNAL_SERVER_ERROR),
            ] {
                let answer = pages.ask(method, path).await;
                assert_eq!(answer.status, expected, "{path}");
                if path != "/panics" {
                    let kept = answer.header(header::CACHE_CONTROL);
                    assert_eq!(kept, Some("no-store"), "{path}");
                }
            }
        })
        .await;
    }

    #[tokio::test]
    async fn an_answer_from_outside_the_pages_carries_the_policy_too() {
        on_pages(async |pages| {
            for (method, path, name, value, expected) in [
                (
                    Method::POST,
                    "/board/status",
                    "sec-fetch-site",
                    "cross-site",
                    StatusCode::FORBIDDEN,
                ),
                (
                    Method::GET,
                    "/",
                    "sec-websocket-protocol",
                    "topcoat-runtime",
                    StatusCode::BAD_REQUEST,
                ),
                (
                    Method::GET,
                    "/",
                    "x-topcoat-identity",
                    "not an identity",
                    StatusCode::BAD_REQUEST,
                ),
            ] {
                let request = pages.signed_in(method, path).header(name, value);
                let answer = pages.send(request, Body::empty()).await;
                assert_eq!(answer.status, expected, "{name}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn no_page_opens_from_another_site_or_another_port() {
        on_pages(async |pages| {
            let paths = [
                "/",
                "/in-progress",
                "/tasks?task=1",
                "/follow-ups?add=1",
                "/refusals",
                "/follow-up-text?id=1",
                "/sign-in",
                "/nowhere",
            ];
            for path in paths {
                for from in ["same-site", "cross-site", "anything"] {
                    let request = pages.signed_in(Method::GET, path);
                    let request = request.header("sec-fetch-site", from);
                    let answer = pages.send(request, Body::empty()).await;
                    assert_eq!(answer.status, StatusCode::FORBIDDEN, "{path} {from}");
                    assert!(answer.body.contains("Another page led here"), "{path}");
                    assert!(answer.body.contains("<code>brig board</code>"), "{path}");
                    assert!(!answer.body.contains("<script"), "{path}");
                    assert_eq!(answer.header(header::SET_COOKIE), None);
                }
                let expected = pages.ask(Method::GET, path).await.status;
                for from in ["none", "same-origin"] {
                    let request = pages.signed_in(Method::GET, path);
                    let request = request.header("sec-fetch-site", from);
                    let answer = pages.send(request, Body::empty()).await;
                    assert_eq!(answer.status, expected, "{path} {from}");
                }
            }
        })
        .await;
    }

    #[tokio::test]
    async fn without_a_session_every_path_shows_how_to_sign_in_and_nothing_else() {
        on_pages(async |pages| {
            for (method, path) in [
                (Method::GET, "/"),
                (Method::GET, "/in-progress"),
                (Method::GET, "/tasks?task=1"),
                (Method::GET, "/follow-ups"),
                (Method::GET, "/refusals"),
                (Method::GET, "/follow-up-text?id=1"),
                (Method::GET, "/no-such-page"),
                (Method::GET, "/_topcoat/assets/no-such-asset"),
                (Method::GET, "/sign-in/more"),
                (Method::DELETE, "/"),
                (Method::POST, "/board/status"),
                (Method::GET, "/board/status"),
                (Method::GET, "/panics"),
            ] {
                let request = pages.request(method, path);
                let answer = pages.send(request, Body::empty()).await;
                answer.assert_signed_out();
            }
            let session = pages.session.as_str();
            for cookies in [
                "brig-session-24700=".to_owned(),
                format!("brig-session-24700={}", session.to_uppercase()),
                format!("session={session}"),
                format!("brig-session-1={session}"),
                session.to_owned(),
            ] {
                let request = pages.request(Method::GET, "/");
                let request = request.header(header::COOKIE, cookies);
                pages.send(request, Body::empty()).await.assert_signed_out();
            }
            let request = pages.request(Method::POST, "/tasks");
            let request = request.header("x-topcoat-runtime", "true");
            let request = request.header(header::CONTENT_TYPE, "application/json");
            pages.send(request, "{}").await.assert_signed_out();
        })
        .await;
    }

    #[tokio::test]
    async fn a_link_signs_in_once_and_only_when_it_is_posted() {
        on_pages(async |pages| {
            let link = pages.link().await;
            for path in ["/sign-in".to_owned(), format!("/sign-in?link={link}")] {
                let request = pages.request(Method::GET, &path);
                let answer = pages.send(request, Body::empty()).await;
                assert_eq!(answer.status, StatusCode::OK);
                assert_eq!(session_in(&answer), None);
                assert!(!answer.body.contains(&link));
            }
            let redeemed = pages.redeem(&link).await;
            let session = session_in(&redeemed).unwrap();
            assert_ne!(session, link);
            assert_ne!(session, pages.session);
            for shown in [link.as_str(), "", session] {
                assert_eq!(session_in(&pages.redeem(shown).await), None);
            }
        })
        .await;
    }

    #[tokio::test]
    async fn using_the_board_keeps_the_session() {
        on_pages(async |pages| {
            let answer = pages.ask(Method::GET, "/").await;
            assert_eq!(session_in(&answer), Some(pages.session.as_str()));
            pages.coordinator.end_board_sessions().await.unwrap();
            pages.ask(Method::GET, "/").await.assert_signed_out();
        })
        .await;
    }

    #[tokio::test]
    async fn another_host_or_origin_is_refused() {
        on_pages(async |pages| {
            let origin = pages.origin();
            let host = origin.strip_prefix("http://").unwrap();
            let cookie = format!("brig-session-24700={}", pages.session);
            let (get, post) = (Method::GET, Method::POST);
            let page = "/tasks";
            let region = "/board/status";
            let other_uri = "http://brig.example/tasks";
            let web_socket = ("upgrade", "websocket");
            for (method, uri, headers, is_refused) in [
                (&get, page, vec![("host", host)], false),
                (&get, page, vec![("host", host), ("origin", &origin)], false),
                (
                    &post,
                    region,
                    vec![("host", host), ("origin", &origin)],
                    false,
                ),
                (&get, page, vec![], true),
                (&get, page, vec![("host", "brig.example")], true),
                (&get, page, vec![("host", "127.0.0.1")], true),
                (&get, page, vec![("host", "localhost:24700")], true),
                (&get, page, vec![("host", host), ("host", host)], true),
                (&get, other_uri, vec![("host", host)], true),
                (&get, page, vec![("host", host), ("origin", "null")], true),
                (&get, page, vec![("host", host), web_socket], true),
                (&post, region, vec![("host", host)], true),
                (
                    &post,
                    region,
                    vec![("host", host), ("origin", "null")],
                    true,
                ),
                (
                    &post,
                    region,
                    vec![("host", host), ("origin", "http://127.0.0.1:3000")],
                    true,
                ),
                (
                    &post,
                    region,
                    vec![("host", host), ("origin", &origin), ("origin", &origin)],
                    true,
                ),
            ] {
                let mut request = Request::builder().method(method).uri(uri);
                request = request.header(header::COOKIE, &cookie);
                for &(name, value) in &headers {
                    request = request.header(name, value);
                }
                let answer = pages.send(request, Body::empty()).await;
                let words = format!("The board is at {origin} and answers nothing else.");
                assert_eq!(answer.body == words, is_refused, "{method} {headers:?}");
                assert_eq!(answer.status == StatusCode::FORBIDDEN, is_refused);
            }
        })
        .await;
    }

    #[tokio::test]
    async fn the_assets_need_no_session() {
        on_pages(async |pages| {
            let directory = tempfile::tempdir().unwrap();
            let router = router(Arc::clone(&pages.coordinator), pages.seals.clone())
                .assets(bundle(directory.path(), &ASSETS))
                .build();
            let door = Door::new(router, &pages.origin());
            let pages = Pages { door, ..pages };
            for file in [
                "0.txt", "1.txt", "2.txt", "3.txt", "4.txt", "5.txt", "6.txt",
            ] {
                let path = format!("/_topcoat/assets/{file}");
                let request = pages.request(Method::GET, &path);
                let answer = pages.send(request, Body::empty()).await;
                assert_eq!(answer.status, StatusCode::OK);
                let kept = answer.header(header::CACHE_CONTROL).unwrap();
                assert!(kept.contains("immutable"), "{kept}");
            }
        })
        .await;
    }

    fn bundle(directory: &Path, assets: &[Asset]) -> AssetBundle {
        let assets = assets.iter().zip(0..).map(|(asset, number)| {
            let file = format!("{number}.txt");
            fs::write(directory.join(&file), "").unwrap();
            ManifestEntry {
                id: asset.id(),
                file,
                hash: String::new(),
                content_type: "text/plain".into(),
            }
        });
        let assets = assets.collect();
        let manifest = Manifest { version: 1, assets };
        manifest.save(directory.join("manifest.toml")).unwrap();
        AssetBundle::load_dir(directory).unwrap()
    }

    #[test]
    fn a_bundle_that_lacks_an_asset_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        Board::with(bundle(directory.path(), &ASSETS)).unwrap();

        let error = Board::with(bundle(directory.path(), &ASSETS[1..])).err();
        assert!(error.unwrap().to_string().ends_with("is out of date"));

        let without_a_file = bundle(directory.path(), &ASSETS);
        fs::remove_file(directory.path().join("1.txt")).unwrap();
        assert!(Board::with(without_a_file).is_err());
    }

    #[test]
    fn every_asset_the_board_names_is_looked_for() {
        let this_program = fs::read(env::current_exe().unwrap()).unwrap();
        for asset in RawAsset::find_in_binary(&this_program) {
            let is_looked_for = ASSETS.iter().any(|known| known.id() == asset.id());
            assert!(is_looked_for, "{}", asset.path());
        }
    }
}
