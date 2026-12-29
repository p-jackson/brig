use std::io;
use std::path::Path;
use std::sync::Arc;

use brig_coordinator::{BoardListener, Coordinator, Stop};
use topcoat::asset::{Asset, AssetBundle, RouterBuilderAssetExt};
use topcoat::router::{Router, RouterBuilder, RouterBuilderDiscoverExt};
use topcoat::runtime::RuntimeLayer;

use crate::connections;
use crate::status::ASSETS;

/// The board with its assets, ready to be served.
pub struct Board {
    assets: AssetBundle,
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
            return Ok(Self { assets });
        }
        let directory = assets.dir().display();
        Err(io::Error::other(format!(
            "the asset bundle at {directory} is out of date"
        )))
    }

    /// Serves the board until `stop` completes.
    pub async fn serve(self, coordinator: Arc<Coordinator>, listener: BoardListener, stop: Stop) {
        let router = router(coordinator).assets(self.assets).build();
        connections::serve(router, listener, stop).await;
    }
}

fn router(coordinator: Arc<Coordinator>) -> RouterBuilder {
    Router::builder()
        .discover()
        .with(coordinator)
        .layer(RuntimeLayer::new())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use std::{env, fs};

    use brig_coordinator::{COMMIT, Clock, Paths, VERSION, with_coordinator};
    use jiff::Timestamp;
    use tokio::sync::watch;
    use topcoat::Result;
    use topcoat::asset::{AssetConfig, Manifest, ManifestEntry, RawAsset};
    use topcoat::context::{Cx, context};
    use topcoat::router::page;
    use topcoat::router::request::Request;
    use topcoat::router::{Body, Method, StatusCode, header, to_bytes};

    use topcoat::view::{View, view};

    use super::*;
    use crate::connections::answer;

    const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' https:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'";

    #[page("/panics")]
    async fn panics(cx: &Cx) -> Result<impl View> {
        let missing = context::<String>(cx);
        Ok(view! { <p>(missing.clone())</p> })
    }

    struct Pages {
        time: watch::Sender<Timestamp>,
        router: Router,
    }

    impl Pages {
        async fn ask(&self, method: Method, path: &str) -> (StatusCode, Option<String>, String) {
            let request = Request::builder().method(method).uri(path);
            self.send(request.body(Body::empty()).unwrap()).await
        }

        async fn send(&self, request: Request) -> (StatusCode, Option<String>, String) {
            let response = answer(&self.router, request).await;
            let status = response.status();
            let policy = response.headers().get(header::CONTENT_SECURITY_POLICY);
            let policy = policy.map(|policy| policy.to_str().unwrap().to_owned());
            let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
            (status, policy, String::from_utf8(body.to_vec()).unwrap())
        }

        async fn board(&self) -> String {
            let (status, _, page) = self.ask(Method::GET, "/").await;
            assert_eq!(status, StatusCode::OK, "{page}");
            page
        }
    }

    async fn on_pages(act: impl AsyncFnOnce(Pages)) {
        let home = tempfile::tempdir().unwrap();
        let (time, clock) = watch::channel(Timestamp::UNIX_EPOCH);
        let paths = Paths::under(home.path());
        with_coordinator(&paths, Clock::set_by(clock), async |coordinator| {
            let router = router(Arc::clone(coordinator))
                .assets(stub_assets())
                .build();
            act(Pages { time, router }).await;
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
                pages.time.send(now).unwrap();
                let page = pages.board().await;
                let expected = format!("Version {VERSION} ({COMMIT}), up for {words}</p>");
                assert!(page.contains(&expected), "{page}");
            }
        })
        .await;
    }

    #[tokio::test]
    async fn the_lost_connection_script_comes_before_the_runtime_and_nothing_is_inline() {
        on_pages(async |pages| {
            let page = pages.board().await;
            let scripts: Vec<&str> = page.split("<script").skip(1).collect();
            assert_eq!(scripts.len(), 2, "{page}");
            assert!(
                scripts[0].contains("lost-connection.js\"></script>"),
                "{page}"
            );
            assert!(scripts[1].contains("type=\"module\""), "{page}");
            assert!(scripts[1].contains("src="), "{page}");
        })
        .await;
    }

    #[tokio::test]
    async fn the_live_region_has_a_fixed_path() {
        on_pages(async |pages| {
            assert!(pages.board().await.contains("/board/status"));
            let (status, ..) = pages.ask(Method::POST, "/board/status").await;
            assert_ne!(status, StatusCode::NOT_FOUND);
        })
        .await;
    }

    #[tokio::test]
    async fn every_response_carries_the_content_security_policy() {
        on_pages(async |pages| {
            for (method, path, expected) in [
                (Method::GET, "/", StatusCode::OK),
                (Method::GET, "/no-such-page", StatusCode::NOT_FOUND),
                (Method::DELETE, "/", StatusCode::METHOD_NOT_ALLOWED),
            ] {
                let (status, policy, _) = pages.ask(method, path).await;
                assert_eq!(status, expected, "{path}");
                assert_eq!(policy.as_deref(), Some(POLICY), "{path}");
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
                (
                    Method::GET,
                    "/panics",
                    "accept",
                    "*/*",
                    StatusCode::INTERNAL_SERVER_ERROR,
                ),
            ] {
                let request = Request::builder().method(method).uri(path);
                let request = request.header(name, value).body(Body::empty()).unwrap();
                let (status, policy, _) = pages.send(request).await;
                assert_eq!(status, expected, "{name}");
                assert_eq!(policy.as_deref(), Some(POLICY), "{name}");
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
