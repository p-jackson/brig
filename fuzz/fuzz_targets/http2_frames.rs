#![no_main]

use brig_proto::{Frame, FrameReader, NotHttp2};
use libfuzzer_sys::fuzz_target;

const PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

fn read<'a>(pieces: impl Iterator<Item = &'a [u8]>) -> Result<Vec<Frame>, NotHttp2> {
    let mut reader = FrameReader::of_client();
    let mut frames = Vec::new();
    for mut bytes in pieces {
        while let Some(frame) = reader.next(&mut bytes)? {
            frames.push(frame);
        }
        assert_eq!(bytes, []);
    }
    Ok(frames)
}

fn whole_frames(mut sent: &[u8]) -> usize {
    let mut count = 0;
    while let [high, middle, low, _, _, _, _, _, _, rest @ ..] = sent {
        let length = u32::from_be_bytes([0, *high, *middle, *low]) as usize;
        let Some(after) = rest.get(length..) else {
            break;
        };
        count += 1;
        sent = after;
    }
    count
}

fuzz_target!(|sent: (u8, bool, &[u8])| {
    let (at_once, has_preface, bytes) = sent;
    let sent = if has_preface {
        [PREFACE, bytes].concat()
    } else {
        bytes.to_vec()
    };
    let at_once = usize::from(at_once).max(1);
    let in_pieces = read(sent.chunks(at_once));
    assert_eq!(in_pieces, read([sent.as_slice()].into_iter()));
    match in_pieces {
        Ok(frames) => {
            let after_the_preface = sent.get(PREFACE.len()..).unwrap_or_default();
            assert_eq!(frames.len(), whole_frames(after_the_preface));
        }
        Err(NotHttp2) => assert!(!sent.starts_with(PREFACE)),
    }
});
