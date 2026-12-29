//! Bearer-token check, compared in constant time. Two placements, both tried
//! (select with BRIG_AUTH=head|layer):
//!
//! * `head`: connectrpc's `Interceptor::intercept_head`, which runs after
//!   the request head is parsed and before any of the body is read. It only
//!   sees requests that got past content negotiation.
//! * `layer`: `gate`, called in front of the whole `ConnectRpcService`, so it
//!   sees every request, whatever its method or content type. It also
//!   narrows the port to the Connect unary binary codec.
use connectrpc::{ConnectError, ConnectRpcBody, Interceptor, RequestHead};
use http::{HeaderMap, Response};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub struct BearerAuth {
    expected: [u8; 32],
}

impl BearerAuth {
    pub fn new(token: &str) -> Self {
        Self { expected: Sha256::digest(format!("Bearer {token}")).into() }
    }

    fn check(&self, headers: &HeaderMap) -> Result<(), ConnectError> {
        let presented = headers.get("authorization").map(|v| v.as_bytes()).unwrap_or_default();
        // Hash first so the comparison is fixed-length, then compare in
        // constant time.
        let presented: [u8; 32] = Sha256::digest(presented).into();
        if bool::from(presented.ct_eq(&self.expected)) {
            Ok(())
        } else {
            Err(ConnectError::unauthenticated("missing or invalid bearer token"))
        }
    }

    /// Layer placement: `Some(response)` if the request must not reach the service.
    ///
    /// After the token check it also admits only `application/proto`, the
    /// Connect unary binary codec. Without that, the service on this port
    /// still answers gRPC, gRPC-Web and Connect-streaming framing, which
    /// connectrpc 0.10.0 has no switch to turn off.
    pub fn gate(&self, headers: &HeaderMap) -> Option<Response<ConnectRpcBody>> {
        if let Err(err) = self.check(headers) {
            return Some(err.into_http_response(headers));
        }
        let content_type = headers.get("content-type").map(|v| v.as_bytes());
        if content_type != Some(b"application/proto".as_slice()) {
            let mut refusal = ConnectError::new(
                connectrpc::ErrorCode::Unknown,
                "only content-type application/proto is served here",
            )
            .into_http_response(&HeaderMap::new());
            *refusal.status_mut() = http::StatusCode::UNSUPPORTED_MEDIA_TYPE;
            return Some(refusal);
        }
        None
    }
}

#[connectrpc::async_trait]
impl Interceptor for BearerAuth {
    async fn intercept_head(&self, head: &mut RequestHead<'_>) -> Result<(), ConnectError> {
        self.check(head.headers())
    }
}
