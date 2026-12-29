const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
const HEADER_BYTES: usize = 9;
const PAYLOAD_BYTES_KEPT: usize = 8;
const PING: u8 = 6;
const GO_AWAY: u8 = 7;
const ACK: u8 = 1;

/// An HTTP/2 frame, as far as it says why a connection ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    /// A ping, with the value its answer repeats.
    Ping([u8; 8]),
    /// The answer to a ping.
    Pong([u8; 8]),
    /// The last word of the side that ends the connection.
    GoAway {
        /// The last stream it acted on.
        last_stream: u32,
        /// The error code, which is 0 for none.
        error: u32,
    },
    /// Any other frame.
    Other,
}

/// The bytes do not begin the way an HTTP/2 connection does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the connection does not begin as HTTP/2 does")]
pub struct NotHttp2;

/// Follows the frames in one direction of an HTTP/2 connection, however the bytes are cut up.
///
/// It keeps at most 17 bytes, whatever the length a frame claims to have.
#[derive(Debug)]
pub struct FrameReader {
    preface_left: &'static [u8],
    kept: Vec<u8>,
    payload_read: usize,
}

impl FrameReader {
    /// Follows what a client sends, which begins with the connection preface.
    #[must_use]
    pub fn of_client() -> Self {
        Self {
            preface_left: PREFACE,
            kept: Vec::new(),
            payload_read: 0,
        }
    }

    /// Follows what a server sends.
    #[must_use]
    pub fn of_server() -> Self {
        Self {
            preface_left: &[],
            ..Self::of_client()
        }
    }

    /// Takes bytes from the front until a frame is whole. None when they run out before that.
    pub fn next(&mut self, bytes: &mut &[u8]) -> Result<Option<Frame>, NotHttp2> {
        self.pass_preface(bytes)?;
        loop {
            let payload_bytes = self.payload_bytes();
            let wanted = match payload_bytes {
                None => HEADER_BYTES - self.kept.len(),
                Some(length) if length == self.payload_read => {
                    let frame = self.frame(length);
                    self.kept.clear();
                    self.payload_read = 0;
                    return Ok(Some(frame));
                }
                Some(length) => length - self.payload_read,
            };
            if bytes.is_empty() {
                return Ok(None);
            }
            let (taken, rest) = bytes.split_at(wanted.min(bytes.len()));
            *bytes = rest;
            let room = HEADER_BYTES + PAYLOAD_BYTES_KEPT - self.kept.len();
            self.kept.extend(taken.iter().take(room));
            if payload_bytes.is_some() {
                self.payload_read += taken.len();
            }
        }
    }

    fn pass_preface(&mut self, bytes: &mut &[u8]) -> Result<(), NotHttp2> {
        let length = self.preface_left.len().min(bytes.len());
        let (expected, left) = self.preface_left.split_at(length);
        let (found, rest) = bytes.split_at(length);
        if found != expected {
            return Err(NotHttp2);
        }
        self.preface_left = left;
        *bytes = rest;
        Ok(())
    }

    fn payload_bytes(&self) -> Option<usize> {
        match self.kept.as_slice() {
            [high, middle, low, _, _, _, _, _, _, ..] => {
                Some(u32::from_be_bytes([0, *high, *middle, *low]) as usize)
            }
            _ => None,
        }
    }

    fn frame(&self, length: usize) -> Frame {
        let [_, _, _, kind, flags, _, _, _, _, payload @ ..] = self.kept.as_slice() else {
            return Frame::Other;
        };
        let Ok(payload) = <[u8; PAYLOAD_BYTES_KEPT]>::try_from(payload) else {
            return Frame::Other;
        };
        match *kind {
            PING if length == PAYLOAD_BYTES_KEPT && flags & ACK == 0 => Frame::Ping(payload),
            PING if length == PAYLOAD_BYTES_KEPT => Frame::Pong(payload),
            GO_AWAY => {
                let [a, b, c, d, error @ ..] = payload;
                Frame::GoAway {
                    last_stream: u32::from_be_bytes([a, b, c, d]) & (u32::MAX >> 1),
                    error: u32::from_be_bytes(error),
                }
            }
            _ => Frame::Other,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SETTINGS: &[u8] = b"\0\0\x06\x04\0\0\0\0\0\0\x03\0\0\0\x08";
    const PING_BRIGBRIG: &[u8] = b"\0\0\x08\x06\0\0\0\0\0brigbrig";
    const PONG_BRIGBRIG: &[u8] = b"\0\0\x08\x06\x01\0\0\0\0brigbrig";
    const FLOODED: &[u8] = b"\0\0\x0b\x07\0\0\0\0\0\x80\0\0\x05\0\0\0\x0bwhy";

    fn read(reader: &mut FrameReader, sent: &[u8], at_once: usize) -> Result<Vec<Frame>, NotHttp2> {
        let mut frames = Vec::new();
        for mut bytes in sent.chunks(at_once) {
            while let Some(frame) = reader.next(&mut bytes)? {
                frames.push(frame);
            }
            assert_eq!(bytes, []);
            assert!(reader.kept.len() <= HEADER_BYTES + PAYLOAD_BYTES_KEPT);
        }
        Ok(frames)
    }

    #[test]
    fn the_same_frames_are_found_however_the_bytes_are_cut_up() {
        let data = [&b"\0\x01\0\0\0\0\0\0\x01"[..], &[6; 256]].concat();
        let empty_settings = b"\0\0\0\x04\x01\0\0\0\0";
        let sent = [
            SETTINGS,
            empty_settings,
            PING_BRIGBRIG,
            &data,
            PONG_BRIGBRIG,
            FLOODED,
        ]
        .concat();
        let expected = [
            Frame::Other,
            Frame::Other,
            Frame::Ping(*b"brigbrig"),
            Frame::Other,
            Frame::Pong(*b"brigbrig"),
            Frame::GoAway {
                last_stream: 5,
                error: 11,
            },
        ];
        for at_once in 1..=sent.len() {
            let of_server = read(&mut FrameReader::of_server(), &sent, at_once);
            assert_eq!(of_server.unwrap(), expected, "{at_once}");
            let sent = [PREFACE, &sent].concat();
            let of_client = read(&mut FrameReader::of_client(), &sent, at_once);
            assert_eq!(of_client.unwrap(), expected, "{at_once}");
        }
    }

    #[test]
    fn what_does_not_begin_with_the_preface_is_not_http_2() {
        for sent in [
            &b"GET / HTTP/1.1\r\n\r\n"[..],
            b"\x16\x03\x01",
            b"PRI * HTTP/1",
        ] {
            for at_once in 1..=sent.len() {
                let refused = read(&mut FrameReader::of_client(), sent, at_once);
                assert_eq!(refused, Err(NotHttp2));
            }
        }
        for length in 0..=PREFACE.len() {
            let frames = read(&mut FrameReader::of_client(), &PREFACE[..length], 5);
            assert_eq!(frames, Ok(vec![]));
        }
    }

    #[test]
    fn a_ping_or_a_last_word_of_another_length_is_not_one() {
        for sent in [
            &b"\0\0\x07\x06\0\0\0\0\0brigbri"[..],
            b"\0\0\x09\x06\0\0\0\0\0brigbrigb",
            b"\0\0\x04\x07\0\0\0\0\0brig",
        ] {
            let frames = read(&mut FrameReader::of_server(), sent, 3);
            assert_eq!(frames.unwrap(), [Frame::Other]);
        }
    }
}
