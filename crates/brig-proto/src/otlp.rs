use prost::bytes::Buf;
use tonic::Status;
use tonic::codec::{Codec, DecodeBuf, Decoder};
use tonic_prost::ProstEncoder;

use crate::UnreadExport;

#[expect(
    clippy::allow_attributes_without_reason,
    clippy::doc_markdown,
    clippy::must_use_candidate,
    reason = "tonic generates this code"
)]
pub(crate) mod generated {
    include!(concat!(env!("OUT_DIR"), "/opentelemetry/mod.rs"));
}

#[expect(
    clippy::allow_attributes,
    clippy::allow_attributes_without_reason,
    clippy::default_constructed_unit_structs,
    clippy::default_trait_access,
    clippy::doc_markdown,
    reason = "tonic generates this code"
)]
mod server {
    include!(concat!(
        env!("OUT_DIR"),
        "/opentelemetry-server/opentelemetry.proto.collector.logs.v1.rs"
    ));
}

pub use generated::opentelemetry::proto::collector::logs::v1::*;
pub use generated::opentelemetry::proto::common::v1::*;
pub use generated::opentelemetry::proto::logs::v1::*;
pub use generated::opentelemetry::proto::resource::v1::*;
pub use server::logs_service_server;

/// The codec of the logs service on a Worker's port. It hands an export over as it came in, so that
/// what decodes it is [`UnreadExport::read`] and nothing is copied out of it before.
#[derive(Debug, Clone, Default)]
pub struct UnreadCodec;

impl Codec for UnreadCodec {
    type Encode = ExportLogsServiceResponse;
    type Decode = UnreadExport;
    type Encoder = ProstEncoder<ExportLogsServiceResponse>;
    type Decoder = Self;

    fn encoder(&mut self) -> Self::Encoder {
        ProstEncoder::default()
    }

    fn decoder(&mut self) -> Self {
        Self
    }
}

impl Decoder for UnreadCodec {
    type Item = UnreadExport;
    type Error = Status;

    fn decode(&mut self, buffer: &mut DecodeBuf<'_>) -> Result<Option<UnreadExport>, Status> {
        let wire = buffer.copy_to_bytes(buffer.remaining());
        Ok(Some(UnreadExport::from(wire)))
    }
}
