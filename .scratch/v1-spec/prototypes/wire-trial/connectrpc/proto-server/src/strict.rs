//! Refuse any request whose message carries an unknown protobuf field.
//!
//! Two ways, both tried (select with BRIG_STRICT=interceptor|handler|off):
//!
//! * `RefuseUnknownFields`: one generic interceptor for every method. It
//!   lowers the decode's unknown-field allowance to zero, so the dispatcher's
//!   own decode fails. It needs no per-method code and cannot be forgotten,
//!   but `RequestContext::{decode_options, with_decode_options}` are
//!   `#[doc(hidden)]` in connectrpc 0.10.0.
//! * `refuse_unknown_fields`: a helper each handler calls. Public API only,
//!   at the cost of a second (zero-copy) decode walk and one line per handler.
use connectrpc::interceptor::{UnaryRequest, UnaryResponse};
use connectrpc::{ConnectError, HasMessageView, Interceptor, Next, ServiceRequest};

pub struct RefuseUnknownFields;

#[connectrpc::async_trait]
impl Interceptor for RefuseUnknownFields {
    async fn intercept_unary(
        &self,
        mut req: UnaryRequest,
        next: Next<'_>,
    ) -> Result<UnaryResponse, ConnectError> {
        let strict = req.ctx.decode_options().clone().with_unknown_field_limit(0);
        req.ctx = req.ctx.with_decode_options(strict);
        next.run(req).await
    }
}

pub fn refuse_unknown_fields<Req: HasMessageView>(
    req: &ServiceRequest<'_, Req>,
) -> Result<(), ConnectError> {
    buffa::DecodeOptions::new()
        .with_unknown_field_limit(0)
        .decode_view::<Req::View<'_>>(req.bytes())
        .map(|_| ())
        .map_err(|e| ConnectError::invalid_argument(format!("request refused: {e}")))
}
