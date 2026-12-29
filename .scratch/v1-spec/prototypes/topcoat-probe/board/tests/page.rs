//! Question E: in-process `Router::handle` tests of the live page, and what
//! they need so the page's `asset!` / runtime-script URLs can be resolved.

use board::{BOARD_CSS, BOARD_JS, BoardState};
use http::{Method, Request, StatusCode};
use topcoat::{
    asset::{Asset, AssetBundle, AssetConfig, Manifest, ManifestEntry, RawAsset, RouterBuilderAssetExt},
    router::{Body, Router, RouterBuilder, RouterBuilderDiscoverExt, to_bytes},
    runtime::RuntimeLayer,
};

fn builder() -> RouterBuilder {
    Router::builder().discover().with(BoardState::new()).layer(RuntimeLayer::new())
}

async fn send(router: &Router, method: Method, path: &str) -> (StatusCode, String) {
    let request = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
    let response = router.handle(request).await;
    let status = response.status();
    let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

/// Control: no asset config at all. The render panics; the router turns it into a 500.
#[tokio::test]
async fn without_an_asset_config_the_page_is_a_500() {
    let router = builder().build();
    let (status, _) = send(&router, Method::GET, "/").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}

fn stub_entry(id: topcoat::asset::AssetId, n: usize) -> ManifestEntry {
    ManifestEntry { id, file: format!("stub-{n}"), hash: String::new(), content_type: "text/plain".into() }
}

/// Stub A: a catalog built from the asset handles the page uses. No files, no
/// bundle directory, no `topcoat` CLI. Breaks (500) when the page gains an asset
/// that is not listed here.
#[tokio::test]
async fn stub_catalog_from_asset_handles() {
    let handles: [Asset; 3] = [topcoat::runtime::SCRIPT, BOARD_JS, BOARD_CSS];
    let manifest = Manifest {
        version: 1,
        assets: handles.iter().enumerate().map(|(n, asset)| stub_entry(asset.id(), n)).collect(),
    };
    let router = builder().assets(AssetConfig::hosted_at("/stub", manifest)).build();
    let (status, body) = send(&router, Method::GET, "/").await;
    assert_eq!(status, StatusCode::OK);
    assert!(body.contains(r#"<li id="task-1" data-stage="queued">"#), "{body}");
    assert!(body.contains(r#"src="/stub/stub-0""#), "{body}");
    assert!(!body.contains("<script>"), "no inline script in a live-only page: {body}");
}

/// Stub B: the same, but the ids come from scanning the test binary itself,
/// the way the bundler does, so nothing has to be listed by hand.
fn stub_assets_from_this_binary() -> AssetConfig {
    let binary = std::fs::read(std::env::current_exe().unwrap()).unwrap();
    let assets = RawAsset::find_in_binary(&binary)
        .iter()
        .enumerate()
        .map(|(n, raw)| stub_entry(raw.id(), n))
        .collect();
    AssetConfig::hosted_at("/stub", Manifest { version: 1, assets })
}

#[tokio::test]
async fn stub_catalog_from_scanning_the_test_binary() {
    let router = builder().assets(stub_assets_from_this_binary()).build();
    let (status, body) = send(&router, Method::GET, "/").await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // The control page uses a third asset that stub A did not list.
    let (status, _) = send(&router, Method::GET, "/control").await;
    assert_eq!(status, StatusCode::OK);
}

/// A real bundle from a known path. Needs `topcoat asset bundle -p server --bin server`
/// to have run first; fails with NotFound otherwise.
#[tokio::test]
async fn real_bundle_from_a_known_directory() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../target/debug/assets");
    let router = builder().assets(AssetBundle::load_dir(dir).unwrap()).build();
    let (status, body) = send(&router, Method::GET, "/").await;
    assert_eq!(status, StatusCode::OK);
    let script = body.split("src=\"").nth(1).unwrap().split('"').next().unwrap().to_owned();
    assert!(script.starts_with("/_topcoat/assets/topcoat-"), "{script}");
    // With a real bundle the asset routes exist too.
    let (status, js) = send(&router, Method::GET, &script).await;
    assert_eq!(status, StatusCode::OK);
    assert!(js.len() > 40_000);
}

/// The form handler: POST, 303, and the next GET shows the new state.
#[tokio::test]
async fn approve_redirects_and_changes_state() {
    let router = builder().assets(stub_assets_from_this_binary()).build();
    let request = Request::builder().method(Method::POST).uri("/approve").body(Body::empty()).unwrap();
    let response = router.handle(request).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/");
    let (_, body) = send(&router, Method::GET, "/").await;
    assert!(body.contains(r#"data-stage="approved""#), "{body}");
}

/// The `RuntimeLayer` is needed too: without it `topcoat::runtime::script()`
/// panics ("the browser runtime is not set up on this router; add
/// `.layer(RuntimeLayer::new())`") and the page is a 500.
#[tokio::test]
async fn without_the_runtime_layer_the_page_is_a_500() {
    let router = Router::builder().discover().with(BoardState::new()).assets(stub_assets_from_this_binary()).build();
    let (status, _) = send(&router, Method::GET, "/").await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
}
