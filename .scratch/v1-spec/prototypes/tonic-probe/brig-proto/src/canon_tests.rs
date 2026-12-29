//! What the re-encode-and-compare refusal accepts and refuses, on
//! hand-encoded `probe.v1.Canon` bytes. Run with `--nocapture` for the table.
use bytes::Bytes;
use prost::Message;

use crate::probe::v1::{Canon, Inner, canon::Choice};
use crate::strict::decode_canonical;

fn verdict(bytes: &[u8]) -> &'static str {
    // Each case must be valid protobuf for stock prost, or the case proves nothing.
    Canon::decode(bytes).expect("stock prost decodes every case");
    match decode_canonical::<Canon>(Bytes::copy_from_slice(bytes)) {
        Ok(_) => "accept",
        Err(_) => "REFUSE",
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn canonical_form_table() {
    // (name, bytes, expected)
    let cases: &[(&str, &[u8], &str)] = &[
        ("empty message", b"", "accept"),
        ("s then n, in field order", b"\x0a\x01a\x10\x07", "accept"),
        ("unknown field 15 at top level", b"\x0a\x01a\x78\x01", "REFUSE"),
        ("unknown field 15 inside nested inner", b"\x22\x05\x0a\x01x\x78\x01", "REFUSE"),
        ("unknown field 15 inside a repeated nested", b"\x4a\x05\x0a\x01x\x78\x01", "REFUSE"),
        ("unknown length-delimited field 15", b"\x7a\x02hi", "REFUSE"),
        ("n then s (fields out of numeric order)", b"\x10\x07\x0a\x01a", "REFUSE"),
        ("n = 0 written explicitly (default value)", b"\x10\x00", "REFUSE"),
        ("s = \"\" written explicitly (default value)", b"\x0a\x00", "REFUSE"),
        ("nums packed [1,2]", b"\x1a\x02\x01\x02", "accept"),
        ("nums unpacked [1,2]", b"\x18\x01\x18\x02", "REFUSE"),
        ("nums as two packed runs [1],[2]", b"\x1a\x01\x01\x1a\x01\x02", "REFUSE"),
        ("n = 1 as a two-byte varint (non-minimal)", b"\x10\x81\x00", "REFUSE"),
        ("n written twice (last wins)", b"\x10\x01\x10\x02", "REFUSE"),
        ("inner written as two pieces (merged)", b"\x22\x03\x0a\x01x\x22\x02\x10\x05", "REFUSE"),
        ("inner present but empty", b"\x22\x00", "accept"),
        ("optional maybe = 0 written explicitly", b"\x30\x00", "accept"),
        ("one map entry", b"\x2a\x06\x0a\x01k\x12\x01v", "accept"),
        ("map entry with value before key", b"\x2a\x06\x12\x01v\x0a\x01k", "REFUSE"),
        ("map entry with empty value written out", b"\x2a\x05\x0a\x01k\x12\x00", "REFUSE"),
        ("oneof early(7) then between(8)", b"\x3a\x01e\x40\x01", "accept"),
        ("between(8) then oneof late(10): numeric order", b"\x40\x01\x52\x01l", "REFUSE"),
        ("oneof late(10) then between(8): prost's order", b"\x52\x01l\x40\x01", "accept"),
    ];
    let mut wrong = 0;
    for (name, bytes, expected) in cases {
        let got = verdict(bytes);
        let mark = if *expected == got { "" } else { "   <-- UNEXPECTED" };
        if !mark.is_empty() {
            wrong += 1;
        }
        println!("{got:6}  {:44} {name}{mark}", hex(bytes));
    }
    assert_eq!(wrong, 0);
}

/// Does a prost-built client produce bytes the check refuses?
#[test]
fn prost_output_roundtrips() {
    let full = Canon {
        s: "a".into(),
        n: 7,
        nums: vec![1, 2, 300],
        inner: Some(Inner { name: "x".into(), n: 0 }),
        labels: Default::default(),
        sorted_labels: Default::default(),
        maybe: Some(0),
        between: 3,
        inners: vec![Inner::default(), Inner { name: "y".into(), n: 9 }],
        choice: Some(Choice::Late("l".into())),
    };
    let wire = full.encode_to_vec();
    println!("prost output, no map:   {} -> {}", hex(&wire), verdict(&wire));
    assert_eq!(verdict(&wire), "accept");

    // Field order prost writes when a oneof straddles another field.
    let straddle =
        Canon { between: 1, choice: Some(Choice::Late("l".into())), ..Default::default() };
    println!("prost output, between + late: {}", hex(&straddle.encode_to_vec()));

    // Maps: prost's default map type is HashMap, whose iteration order
    // differs between two maps with the same content.
    let (mut refused_hash, mut refused_btree) = (0, 0);
    let runs = 200;
    for _ in 0..runs {
        let (mut hash, mut btree) = (Canon::default(), Canon::default());
        for i in 0..8 {
            hash.labels.insert(format!("k{i}"), "v".into());
            btree.sorted_labels.insert(format!("k{i}"), "v".into());
        }
        refused_hash += (verdict(&hash.encode_to_vec()) == "REFUSE") as u32;
        refused_btree += (verdict(&btree.encode_to_vec()) == "REFUSE") as u32;
    }
    println!("prost output, 8-entry map as HashMap:  refused {refused_hash} of {runs}");
    println!("prost output, 8-entry map as BTreeMap: refused {refused_btree} of {runs}");
    assert_eq!(refused_btree, 0);
    let one = Canon { labels: [("k".to_string(), "v".to_string())].into(), ..Default::default() };
    assert_eq!(verdict(&one.encode_to_vec()), "accept");
}
