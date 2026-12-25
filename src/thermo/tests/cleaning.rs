use super::{Log, Method, Raw, file_header, fixed, pstr, seq_row, utf16};
use crate::thermo::parse_document;
use crate::thermo::types::FILE_TYPE_SLD;
use crate::written;

fn audit_log() -> Log {
    let widths = [20, 30, 20, 20, 20];
    let record = |time: f32, texts: [&str; 5]| -> Vec<u8> {
        let texts = texts.iter().zip(widths).flat_map(|(t, w)| fixed(t, 2 * w));
        time.to_le_bytes().into_iter().chain(texts).collect()
    };
    Log {
        fields: ["User", "Message", "Text", "Property name", "Property value"]
            .into_iter()
            .zip(widths)
            .map(|(label, width)| (13, width as u32, label))
            .collect(),
        records: 2,
        bytes: [
            record(
                0.1,
                [
                    "LAB\\audit_user",
                    "Started by 王小明",
                    "AuditDetail",
                    "UserName",
                    "SecretOperator",
                ],
            ),
            record(0.2, ["", "", "", "Flow.Nominal", "1.000"]),
        ]
        .concat(),
    }
}

fn lab(mini: bool) -> Vec<u8> {
    Raw {
        logins: ["LAB\\chemist", "王小明", "Xcalibur_System", "PC\\TSQ9610"],
        row: vec![
            (1, "王小明样品-01"),
            (3, "备注-测试"),
            (11, "C:\\TraceFinderData\\Projects\\17F\\sample.raw"),
            (12, "C:\\TraceFinderData\\Projects\\17F"),
        ],
        method: Some(Method { mini }),
        aux: Some(audit_log()),
        ..Raw::default()
    }
    .build()
}

fn sld_row(sample: &str, comment: &str, file: &str) -> Vec<u8> {
    seq_row(&[
        (1, sample),
        (3, comment),
        (11, file),
        (12, "C:\\数据\\王小明"),
    ])
}

fn sld(version: u32) -> Vec<u8> {
    let rows = [
        sld_row("TBP-001", "测试样品", "C:\\数据\\王小明\\TBP-001.raw"),
        sld_row("TBP-002", "", "TBP-002.raw"),
    ];
    let mut out = file_header(
        FILE_TYPE_SLD,
        ["LAB\\alice", "王小明", "LAB\\bob", "OPERATOR01"],
    );
    for w in [1, version, 0] {
        out.extend(w.to_le_bytes());
    }
    out.extend((0..21).flat_map(|_| 80i16.to_le_bytes()));
    out.extend((0..21u16).flat_map(u16::to_le_bytes));
    out.extend(0u32.to_le_bytes());
    for heading in ["Study", "Client", "实验室", "Company", "Phone"] {
        out.extend(pstr(heading));
    }
    out.extend([0u8; 64]);
    out.extend((rows.len() as u32).to_le_bytes());
    out.extend(rows.concat());
    if version == 4 {
        out.extend(0u32.to_le_bytes());
    }
    out
}

fn span(haystack: &[u8], needle: &[u8]) -> (usize, usize) {
    let at = memchr::memmem::find(haystack, needle).expect("needle");
    (at, at + needle.len())
}

fn clean_single(name: &str, data: &[u8]) -> Vec<u8> {
    let mut cleaned = written::clean(&[(name, data)]).expect(name);
    assert_eq!(cleaned.len(), 1);
    let copy = cleaned.remove(0).changed;
    let shipped = written::measure::Shipped {
        lab: data,
        path: name,
        copy: copy.as_deref(),
    };
    let changed = written::measure::changed(&[shipped]).expect(name);
    assert!(changed.is_empty(), "{name}: {changed:?}");
    copy.unwrap_or_else(|| data.to_vec())
}

#[test]
fn a_run_or_sequence_cleans_to_a_file_that_reparses_with_only_its_persons_masked() {
    let run = lab(false);
    let kept = vec![
        span(&run, &utf16("Flow.Nominal")),
        span(&run, b"Off\0"),
        span(&run, b"LEFTOVER_SLACK_BYTES"),
    ];
    let v2 = sld(2);
    let cases = [
        ("run.raw", kept, run),
        ("mini.raw", vec![], lab(true)),
        ("v2.sld", vec![span(&v2, &utf16("TBP-001"))], v2),
        ("v4.sld", vec![], [sld(4), vec![0; 16]].concat()),
    ];
    for (name, kept, data) in cases {
        let cleaned = clean_single(name, &data);
        assert_eq!(cleaned.len(), data.len(), "{name}");
        let reparsed = parse_document(&cleaned).expect(name);
        assert!(!format!("{reparsed:?}").contains('\u{5858}'), "{name}");
        let persons = written::read(written::Format::Thermo, name, &data).expect(name);
        assert!(!persons.is_empty(), "{name}");
        for v in persons {
            let at = v.at.expect("thermo fields are placed");
            let masked = &cleaned[at..at + v.value.len()];
            assert!(masked.iter().all(|&b| b == 0 || b == b'X'), "{name}");
        }
        for (start, end) in kept {
            assert_eq!(cleaned[start..end], data[start..end], "{name}");
        }
        assert_eq!(
            clean_single(name, &cleaned),
            cleaned,
            "{name} is idempotent"
        );
    }
}
