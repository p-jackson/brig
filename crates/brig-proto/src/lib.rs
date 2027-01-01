//! The messages that cross between the Coordinator, the host CLI and a Worker, and the strict codec that reads them.

mod calls;
mod frames;
mod hold;
mod marked;
mod pane;
mod refusal;
mod strict;
mod usage_export;
mod version;

#[cfg(test)]
mod schema_rules;

pub use calls::{EXPORT_CALL, EXPORT_PATH, worker_call_name};
pub use frames::{Frame, FrameReader, NotHttp2};
pub use hold::LONGEST_HOLD;
pub use marked::Mark;
pub use refusal::RefusalKind;
pub use strict::{StrictCodec, StrictDecodeError, StrictDecoder, decode_strict};
pub use usage_export::{Given, NotAnExport, RequestEvent, UnreadExport};
pub use version::{
    PROTOCOL_VERSION, PROTOCOL_VERSION_HEADER, has_supported_protocol_version,
    send_protocol_version,
};

/// OpenTelemetry's logs service, which brings Usage, and its messages.
pub mod otlp;

/// The host half, `brig.host.v1`.
#[expect(
    clippy::allow_attributes,
    clippy::allow_attributes_without_reason,
    clippy::default_trait_access,
    clippy::doc_markdown,
    clippy::must_use_candidate,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    reason = "tonic generates this code"
)]
pub mod host {
    include!(concat!(env!("OUT_DIR"), "/brig.host.v1.rs"));
    include!(concat!(env!("OUT_DIR"), "/clients/brig.host.v1.rs"));
}

/// The Worker half, `brig.worker.v1`.
#[expect(
    clippy::allow_attributes,
    clippy::allow_attributes_without_reason,
    clippy::default_trait_access,
    clippy::doc_markdown,
    clippy::must_use_candidate,
    clippy::too_many_lines,
    reason = "tonic generates this code"
)]
pub mod worker {
    include!(concat!(env!("OUT_DIR"), "/brig.worker.v1.rs"));
    include!(concat!(env!("OUT_DIR"), "/clients/brig.worker.v1.rs"));
}
