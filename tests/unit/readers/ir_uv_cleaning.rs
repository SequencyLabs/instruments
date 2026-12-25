#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::support::clean::clean_and_verify;
use sequency_instruments::written;

fn gbk(text: &str) -> Vec<u8> {
    let (cow, _, had_errors) = encoding_rs::GBK.encode(text);
    assert!(!had_errors, "GBK encode failed for {text:?}");
    cow.into_owned()
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn write_pascal_slot(buf: &mut [u8], slot_idx: usize, text: &[u8], stale_tail: &[u8]) {
    let off = slot_idx * 21;
    assert!(text.len() <= 20);
    buf[off] = u8::try_from(text.len()).unwrap();
    buf[off + 1..off + 1 + text.len()].copy_from_slice(text);
    let tail_start = off + 1 + text.len();
    let tail_len = stale_tail.len().min(20 - text.len());
    buf[tail_start..tail_start + tail_len].copy_from_slice(&stale_tail[..tail_len]);
}

fn build_rich_uv_spe() -> Vec<u8> {
    let mut header = vec![0u8; 1050];
    write_pascal_slot(&mut header, 0, b"2025-01-01", b"");
    write_pascal_slot(&mut header, 5, b"ug/l", b"");
    write_pascal_slot(&mut header, 8, b"PROJ-99", b"");
    write_pascal_slot(&mut header, 9, &gbk("紫外测试"), b"");
    write_pascal_slot(&mut header, 16, b"alice", b"");
    write_pascal_slot(&mut header, 17, b"lab-note", b"");
    write_pascal_slot(&mut header, 18, b"\xa2_tail", b"");

    let mut rec0 = vec![0u8; 525];
    write_pascal_slot(&mut rec0, 0, b"1", b"");
    write_pascal_slot(&mut rec0, 1, b"SAMPLE-001", b"STALE-01");
    write_pascal_slot(&mut rec0, 2, b"0.4309", b"");
    write_pascal_slot(&mut rec0, 3, b"0.0000", b"");
    write_pascal_slot(&mut rec0, 4, b"0.4309", b"");
    write_pascal_slot(&mut rec0, 5, b"10:00:00:000", b"");
    write_pascal_slot(&mut rec0, 6, b"1.2500", b"");
    write_pascal_slot(&mut rec0, 7, b"0.5%", b"");
    write_pascal_slot(&mut rec0, 8, b"250101 10:00:00", b"PROJ9");
    write_pascal_slot(&mut rec0, 9, b"NOTE-1", &gbk("紫外测试"));
    write_pascal_slot(&mut rec0, 10, b"0.43,0.44", b"");
    write_pascal_slot(&mut rec0, 16, b"", b"alice");
    write_pascal_slot(&mut rec0, 17, b"", b"lab-note");
    write_pascal_slot(&mut rec0, 18, b"", b"\xa2_tail");

    let mut rec1 = vec![0u8; 525];
    write_pascal_slot(&mut rec1, 0, b"2", b"");
    write_pascal_slot(&mut rec1, 1, b"", b"LEFTOVER-ID");
    write_pascal_slot(&mut rec1, 2, b"0.1234", b"");
    write_pascal_slot(&mut rec1, 5, b"0", b"g/l");

    let mut rec2 = vec![0u8; 525];
    write_pascal_slot(&mut rec2, 0, b"3", b"");
    write_pascal_slot(&mut rec2, 1, b" ", b"B-ACN-SECRET");
    write_pascal_slot(&mut rec2, 2, b"-0.0012", b"");
    write_pascal_slot(&mut rec2, 5, b"10:10:00:000", b"");
    write_pascal_slot(&mut rec2, 16, b"bob", b"");

    [header, rec0, rec1, rec2].concat()
}

#[test]
fn uv_spe_masks_its_operators_and_keeps_its_measurements() {
    let raw = build_rich_uv_spe();
    let out = clean_and_verify(&[("quant.spe", raw.as_slice())])
        .pop()
        .unwrap();
    assert_eq!(out.len(), raw.len());
    let fields = written::read(written::Format::Uv, "quant.spe", &raw).unwrap();
    assert!(!fields.is_empty());
    for v in &fields {
        let at = v.at.unwrap();
        assert!(
            out[at..at + v.value.len()]
                .iter()
                .all(|&b| b == b'X' || b == 0),
            "person field at {at} survived"
        );
    }
    for kept in [&b"0.4309"[..], b"1.2500", b"-0.0012", b"0.43,0.44"] {
        assert!(contains_bytes(&out, kept));
    }
}
