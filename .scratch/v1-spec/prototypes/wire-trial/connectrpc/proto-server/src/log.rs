//! One log line per request, written when the response head is ready.
use std::{
    convert::Infallible,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    task::{Context, Poll},
    time::{Instant, SystemTime, UNIX_EPOCH},
};

use bytes::Bytes;
use connectrpc::{ConnectRpcBody, ConnectRpcService, Dispatcher};
use http_body::{Body, Frame};
use http_body_util::{BodyExt, Either, Full};
use hyper::{Request, Response, body::Incoming};
use tower_service::Service;

/// Request body wrapper that counts the bytes the service actually pulled.
pub struct Counted {
    inner: Incoming,
    read: Arc<AtomicU64>,
}

impl Body for Counted {
    type Data = Bytes;
    type Error = hyper::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, hyper::Error>>> {
        let polled = Pin::new(&mut self.inner).poll_frame(cx);
        if let Poll::Ready(Some(Ok(frame))) = &polled
            && let Some(data) = frame.data_ref()
        {
            self.read.fetch_add(data.len() as u64, Ordering::Relaxed);
        }
        polled
    }
}

pub type LoggedBody = Either<Full<Bytes>, ConnectRpcBody>;

pub async fn logged<D: Dispatcher>(
    listener: &'static str,
    gate: Option<Arc<crate::auth::BearerAuth>>,
    mut service: ConnectRpcService<D>,
    req: Request<Incoming>,
) -> Result<Response<LoggedBody>, Infallible> {
    let started = Instant::now();
    let header = |name: &str| {
        req.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or("-").to_owned()
    };
    let line = format!(
        "listener={listener} version={:?} method={} target={} host={} content-type={} content-length={} connect-timeout-ms={}",
        req.version(),
        req.method(),
        req.uri(),
        header("host"),
        header("content-type"),
        header("content-length"),
        header("connect-timeout-ms"),
    );
    let read = Arc::new(AtomicU64::new(0));
    let response = match gate.and_then(|auth| auth.gate(req.headers())) {
        Some(rejection) => rejection,
        None => {
            let req = req.map(|inner| Counted { inner, read: Arc::clone(&read) });
            service.call(req).await.unwrap_or_else(|never| match never {})
        }
    };
    let status = response.status();
    let body_read = read.load(Ordering::Relaxed);
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;

    // Error bodies are a small JSON object: buffer them so the Connect error
    // code can go in the log. Successful bodies pass through untouched.
    let (response, outcome) = if status.is_success() {
        (response.map(Either::Right), "ok".to_owned())
    } else {
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.map(|b| b.to_bytes()).unwrap_or_default();
        let outcome = format!("error body={}", String::from_utf8_lossy(&bytes));
        (Response::from_parts(parts, Either::Left(Full::new(bytes))), outcome)
    };
    println!(
        "{} {line} status={} body-read={body_read} elapsed-ms={elapsed_ms:.1} outcome={outcome}",
        now(),
        status.as_u16()
    );
    Ok(response)
}

/// UTC wall-clock time as `YYYY-MM-DDTHH:MM:SS.mmmZ`, without a date crate.
pub fn now() -> String {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let (secs, millis) = (since.as_secs() as i64, since.subsec_millis());
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}
