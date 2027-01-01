use std::marker::PhantomData;

use prost::Message;
use prost::bytes::Buf;
use tonic::Status;
use tonic::codec::{Codec, DecodeBuf, Decoder};
use tonic_prost::ProstEncoder;

use crate::worker::{Refusal, RefusalReason};

/// Why [`decode_strict`] refused a message.
#[derive(Debug, thiserror::Error)]
pub enum StrictDecodeError {
    /// The bytes are not the protobuf message they should be.
    #[error("the request is not a valid protobuf message: {0}")]
    Malformed(#[from] prost::DecodeError),
    /// The message has an unknown field, or its bytes are not the ones prost would write for it.
    #[error("the request has an unknown field or is not in its canonical encoding")]
    NotCanonical,
}

impl From<StrictDecodeError> for Status {
    fn from(error: StrictDecodeError) -> Self {
        let reason = match error {
            StrictDecodeError::Malformed(_) => RefusalReason::NotProtobuf,
            StrictDecodeError::NotCanonical => RefusalReason::NotCanonical,
        };
        Refusal::from(reason).status_saying(error.to_string())
    }
}

/// Decodes a message and refuses it unless encoding it again gives the same bytes.
pub fn decode_strict<M: Message + Default>(wire: &[u8]) -> Result<M, StrictDecodeError> {
    let message = M::decode(wire)?;
    if message.encode_to_vec() == wire {
        Ok(message)
    } else {
        Err(StrictDecodeError::NotCanonical)
    }
}

/// The codec of every generated server: requests are read by [`decode_strict`].
///
/// The generated clients use tonic's ordinary codec, so a response is not held to it.
#[derive(Debug, Clone)]
pub struct StrictCodec<T, U>(PhantomData<(T, U)>);

impl<T, U> Default for StrictCodec<T, U> {
    fn default() -> Self {
        Self(PhantomData)
    }
}

impl<T, U> Codec for StrictCodec<T, U>
where
    T: Message + Send + 'static,
    U: Message + Default + Send + 'static,
{
    type Encode = T;
    type Decode = U;
    type Encoder = ProstEncoder<T>;
    type Decoder = StrictDecoder<U>;

    fn encoder(&mut self) -> Self::Encoder {
        ProstEncoder::default()
    }

    fn decoder(&mut self) -> Self::Decoder {
        StrictDecoder(PhantomData)
    }
}

/// The decoding half of [`StrictCodec`].
#[derive(Debug, Clone)]
pub struct StrictDecoder<U>(PhantomData<U>);

impl<U: Message + Default> Decoder for StrictDecoder<U> {
    type Item = U;
    type Error = Status;

    fn decode(&mut self, buffer: &mut DecodeBuf<'_>) -> Result<Option<U>, Status> {
        let wire = buffer.copy_to_bytes(buffer.remaining());
        Ok(Some(decode_strict(&wire)?))
    }
}

#[cfg(test)]
mod tests {
    use prost::Message;
    use tonic::client::{Grpc, GrpcService};
    use tonic::codegen::http::uri::PathAndQuery;
    use tonic::{Code, Request, Response, Status, body, codegen};
    use tonic_prost::ProstCodec;

    use super::{StrictDecodeError, decode_strict};
    use crate::host::host_service_client::HostServiceClient;
    use crate::host::host_service_server::{HostService, HostServiceServer};
    use crate::host::{GetStatusRequest, GetStatusResponse};
    use crate::worker::worker_service_client::WorkerServiceClient;
    use crate::worker::worker_service_server::{WorkerService, WorkerServiceServer};
    use crate::worker::{HelloRequest, HelloResponse};

    const HELLO: &str = "/brig.worker.v1.WorkerService/Hello";
    const GET_STATUS: &str = "/brig.host.v1.HostService/GetStatus";

    struct Stub;

    #[tonic::async_trait]
    impl WorkerService for Stub {
        async fn hello(&self, _: Request<HelloRequest>) -> Result<Response<HelloResponse>, Status> {
            Ok(Response::new(hello_response()))
        }
    }

    #[tonic::async_trait]
    impl HostService for Stub {
        async fn get_status(
            &self,
            _: Request<GetStatusRequest>,
        ) -> Result<Response<GetStatusResponse>, Status> {
            Ok(Response::new(status_response()))
        }
    }

    fn hello_response() -> HelloResponse {
        HelloResponse {
            worker_name: "ada".into(),
            repository_name: Some("brig".into()),
        }
    }

    fn status_response() -> GetStatusResponse {
        GetStatusResponse {
            version: "0.1.0".into(),
            commit: "4147aa2".into(),
            protocol_version: 300,
            uptime_ms: Some(60_000),
            ..GetStatusResponse::default()
        }
    }

    #[derive(Clone, PartialEq, Message)]
    struct UnknownField {
        #[prost(string, tag = "15")]
        value: String,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Inner {
        #[prost(uint32, tag = "1")]
        number: u32,
    }

    #[derive(Clone, PartialEq, Message)]
    struct Outer {
        #[prost(message, optional, tag = "1")]
        one: Option<Inner>,
        #[prost(message, repeated, tag = "2")]
        many: Vec<Inner>,
        #[prost(uint32, repeated, tag = "3")]
        numbers: Vec<u32>,
    }

    async fn call<S, Q, A>(server: S, path: &'static str, request: Q) -> Result<A, Status>
    where
        S: GrpcService<body::Body>,
        S::Error: Into<codegen::StdError>,
        S::ResponseBody: codegen::Body + Send + 'static,
        <S::ResponseBody as codegen::Body>::Error: Into<codegen::StdError> + Send,
        Q: Message + Send + Sync + 'static,
        A: Message + Default + Send + Sync + 'static,
    {
        let mut client = Grpc::new(server);
        client
            .ready()
            .await
            .map_err(|error| Status::from_error(error.into()))?;
        client
            .unary(
                Request::new(request),
                PathAndQuery::from_static(path),
                ProstCodec::<Q, A>::default(),
            )
            .await
            .map(Response::into_inner)
    }

    fn assert_not_canonical<M: Message + Default>(wire: &[u8]) {
        M::decode(wire).unwrap();
        assert!(
            matches!(
                decode_strict::<M>(wire),
                Err(StrictDecodeError::NotCanonical)
            ),
            "{wire:02x?}"
        );
    }

    #[tokio::test]
    async fn both_halves_answer_their_generated_client() {
        let hello = WorkerServiceClient::new(WorkerServiceServer::new(Stub))
            .hello(HelloRequest {})
            .await
            .unwrap();
        assert_eq!(hello.into_inner(), hello_response());
        let status = HostServiceClient::new(HostServiceServer::new(Stub))
            .get_status(GetStatusRequest {})
            .await
            .unwrap();
        assert_eq!(status.into_inner(), status_response());
    }

    #[tokio::test]
    async fn both_halves_refuse_a_request_with_an_unknown_field() {
        let unknown = UnknownField {
            value: "surprise".into(),
        };
        let worker =
            call::<_, _, HelloResponse>(WorkerServiceServer::new(Stub), HELLO, unknown.clone())
                .await;
        assert_eq!(worker.unwrap_err().code(), Code::InvalidArgument);
        let host =
            call::<_, _, GetStatusResponse>(HostServiceServer::new(Stub), GET_STATUS, unknown)
                .await;
        assert_eq!(host.unwrap_err().code(), Code::InvalidArgument);
    }

    #[test]
    fn prost_output_is_accepted() {
        let hello = hello_response();
        assert_eq!(
            decode_strict::<HelloResponse>(&hello.encode_to_vec()).unwrap(),
            hello
        );
        let status = status_response();
        assert_eq!(
            decode_strict::<GetStatusResponse>(&status.encode_to_vec()).unwrap(),
            status
        );
        let outer = Outer {
            one: Some(Inner { number: 0 }),
            many: vec![Inner { number: 1 }, Inner { number: 0 }],
            numbers: vec![0, 1, 300],
        };
        assert_eq!(
            decode_strict::<Outer>(&outer.encode_to_vec()).unwrap(),
            outer
        );
    }

    #[test]
    fn a_non_canonical_worker_message_is_refused() {
        for wire in [
            &b"\x0a\x00"[..],
            b"\x0a\x01a\x0a\x01b",
            b"\x12\x01r\x0a\x01w",
            b"\x0a\x81\x00w",
        ] {
            assert_not_canonical::<HelloResponse>(wire);
        }
    }

    #[test]
    fn a_non_canonical_host_message_is_refused() {
        for wire in [
            &b"\x18\x00"[..],
            b"\x18\x01\x18\x02",
            b"\x18\x01\x0a\x01v",
            b"\x18\x81\x00",
        ] {
            assert_not_canonical::<GetStatusResponse>(wire);
        }
    }

    #[test]
    fn an_unknown_field_is_refused_at_any_depth() {
        for wire in [&b"\x78\x01"[..], b"\x0a\x02\x78\x01", b"\x12\x02\x78\x01"] {
            assert_not_canonical::<Outer>(wire);
        }
    }

    #[test]
    fn repeated_numbers_are_accepted_in_one_packed_run_only() {
        decode_strict::<Outer>(b"\x1a\x02\x01\x02").unwrap();
        assert_not_canonical::<Outer>(b"\x18\x01\x18\x02");
        assert_not_canonical::<Outer>(b"\x1a\x01\x01\x1a\x01\x02");
    }

    #[test]
    fn bytes_that_are_not_protobuf_are_refused() {
        let error = decode_strict::<HelloResponse>(b"\x0a\x05a").unwrap_err();
        assert!(matches!(error, StrictDecodeError::Malformed(_)));
        assert_eq!(Status::from(error).code(), Code::InvalidArgument);
    }
}
