//! Where a fuzz target would call. Nothing here runs a fuzzer: these are
//! harness-shaped functions (`fn(&[u8])`, no panics expected) and a test that
//! calls each once so they are known to compile and run.
#![allow(dead_code)]

use brig_proto::brig::worker::v1::worker_service_server::WorkerServiceServer;
use brig_proto::brig::worker::v1::{NextTaskRequest, NextTaskResponse};
use brig_proto::strict::StrictCodec;
use bytes::Bytes;
use prost::Message;
use tonic::codec::{Codec, Streaming};

/// (a) The protobuf decode of one request type, exactly what tonic-prost's
/// decoder calls: `prost::Message::decode`.
pub fn fuzz_decode_next_task(data: &[u8]) {
    let _ = NextTaskRequest::decode(data);
}

/// (a') The same with the unknown-field refusal applied.
pub fn fuzz_decode_next_task_strict(data: &[u8]) {
    let _ = brig_proto::strict::decode_canonical::<NextTaskRequest>(Bytes::copy_from_slice(data));
}

/// (b) gRPC framing plus decode as tonic does it for a request body:
/// `tonic::codec::Streaming::new_request` reads the 5-byte prefix, applies
/// the size cap, and hands each message to the codec's decoder.
pub fn fuzz_grpc_request_body(runtime: &tokio::runtime::Runtime, data: &[u8]) {
    let body = http_body_util::Full::new(Bytes::copy_from_slice(data));
    let decoder = StrictCodec::<NextTaskResponse, NextTaskRequest>::default().decoder();
    let mut messages = Streaming::new_request(decoder, body, None, Some(64 * 1024));
    runtime.block_on(async {
        while let Ok(Some(_)) = messages.message().await {}
    });
}

/// (c) Everything behind the transport: path matching, framing, the codec
/// and the handler, by calling the generated service as a tower `Service`.
pub fn fuzz_worker_service(runtime: &tokio::runtime::Runtime, path: &str, data: &[u8]) {
    use http_body_util::BodyExt;
    use tower_service::Service;
    let mut service = WorkerServiceServer::new(crate::Coordinator).max_decoding_message_size(64 * 1024);
    let Ok(request) = http::Request::builder()
        .uri(path)
        .body(http_body_util::Full::new(Bytes::copy_from_slice(data)))
    else {
        return;
    };
    runtime.block_on(async {
        let Ok(response) = service.call(request).await;
        let _ = response.into_body().collect().await;
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn harness_shapes_run() {
        let runtime = tokio::runtime::Builder::new_current_thread().build().unwrap();
        let framed = b"\x00\x00\x00\x00\x0a\x0a\x08worker-7";
        super::fuzz_decode_next_task(&framed[5..]);
        super::fuzz_decode_next_task_strict(&framed[5..]);
        super::fuzz_grpc_request_body(&runtime, framed);
        super::fuzz_grpc_request_body(&runtime, b"\x01\xff\xff\xff\xff junk");
        super::fuzz_worker_service(&runtime, "/brig.worker.v1.WorkerService/NextTask", framed);
        super::fuzz_worker_service(&runtime, "/nope", b"\x00");
    }
}
