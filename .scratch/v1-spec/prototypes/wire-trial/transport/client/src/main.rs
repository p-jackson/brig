//! Throwaway client for the wire protocol trial: one GET with a Rust HTTP client that has
//! no proxy support (hyper) or one that reads the proxy environment (reqwest).

use http_body_util::{BodyExt, Empty};
use hyper::body::Bytes;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let kind = args.next().ok_or("usage: trial-client hyper|reqwest URL")?;
    let url = args.next().ok_or("usage: trial-client hyper|reqwest URL")?;
    match kind.as_str() {
        "hyper" => {
            let client = Client::builder(TokioExecutor::new()).build_http::<Empty<Bytes>>();
            let res = client.get(url.parse()?).await?;
            println!("hyper: {} {:?}", res.status(), res.version());
            let body = res.into_body().collect().await?.to_bytes();
            print!("{}", String::from_utf8_lossy(&body));
        }
        "reqwest" => {
            let res = reqwest::Client::new().get(&url).send().await?;
            println!("reqwest: {} {:?}", res.status(), res.version());
            print!("{}", res.text().await?);
        }
        other => return Err(format!("unknown client kind {other}").into()),
    }
    Ok(())
}
