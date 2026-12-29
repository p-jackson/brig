//! Question B: the only mention of `board` is `use board as _;`.
use board as _;
use topcoat::router::{Router, RouterBuilderDiscoverExt};

fn main() {
    let router = Router::builder().discover().build();
    let mut paths: Vec<String> = router.routes().map(|route| route.path().as_str().to_owned()).collect();
    paths.sort();
    println!("{} routes\n{}", paths.len(), paths.join("\n"));
}
