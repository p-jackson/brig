//! Refuse a message unless re-encoding it gives back the bytes that arrived.
//!
//! prost 0.14 drops unknown fields while decoding and has no option to keep
//! or reject them, so the decoded message cannot say whether it had any. The
//! bytes can: prost's encoder writes known fields only, so if the re-encoded
//! message equals the input, the input had no unknown field.
//!
//! `StrictCodec` is named in build.rs (`codec_path`), which makes every
//! generated method use it, client side included. `STRICT` is off by default
//! so that clients (and the server's baseline run) decode exactly as
//! tonic_prost::ProstCodec does; the server switches it on.
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::{Buf, Bytes};
use prost::Message;
use tonic::Status;
use tonic::codec::{Codec, DecodeBuf, Decoder};
use tonic_prost::{ProstDecoder, ProstEncoder};

pub static STRICT: AtomicBool = AtomicBool::new(false);

/// The check itself, usable outside tonic (tests, fuzz targets).
pub fn decode_canonical<M: Message + Default>(wire: Bytes) -> Result<M, Status> {
    let message = M::decode(wire.clone()).map_err(|e| Status::invalid_argument(e.to_string()))?;
    if message.encode_to_vec() != wire {
        return Err(Status::invalid_argument("message is not in canonical form (unknown field?)"));
    }
    Ok(message)
}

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

pub struct StrictDecoder<U>(PhantomData<U>);

impl<U: Message + Default> Decoder for StrictDecoder<U> {
    type Item = U;
    type Error = Status;

    fn decode(&mut self, buf: &mut DecodeBuf<'_>) -> Result<Option<U>, Status> {
        if !STRICT.load(Ordering::Relaxed) {
            return ProstDecoder::<U>::default().decode(buf);
        }
        // `buf` holds exactly one message: tonic has already taken the
        // 5-byte prefix and waited for the declared length to arrive.
        decode_canonical(buf.copy_to_bytes(buf.remaining())).map(Some)
    }
}
