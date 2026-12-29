//! Question B control: depends on `board` in Cargo.toml but never names it.
use topcoat::router::{Router, RouterBuilderDiscoverExt};

fn main() {
    let router = Router::builder().discover().build();
    let mut paths: Vec<String> = router.routes().map(|route| route.path().as_str().to_owned()).collect();
    paths.sort();
    println!("{} routes\n{}", paths.len(), paths.join("\n"));
}
