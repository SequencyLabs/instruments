#![allow(clippy::unwrap_used)]

use crate::tests::support::clean::clean_and_verify;
use sequency_instruments::masshunter::parse_qual_result;

fn clean_via_real_cleaner(files: &[(&str, &[u8])], target_path: &str) -> Vec<u8> {
    let idx = files.iter().position(|(p, _)| *p == target_path).unwrap();
    clean_and_verify(files).swap_remove(idx)
}

struct NrbfBuilder {
    buf: Vec<u8>,
}

impl NrbfBuilder {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn header(&mut self) -> &mut Self {
        self.buf.extend_from_slice(&[
            0, 1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0, 0, 0, 0, 0,
        ]);
        self
    }

    fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }

    fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }

    fn lps(&mut self, s: &str) -> &mut Self {
        let mut n = s.len();
        loop {
            let mut b = (n & 0x7f) as u8;
            n >>= 7;
            if n != 0 {
                b |= 0x80;
            }
            self.buf.push(b);
            if n == 0 {
                break;
            }
        }
        self.buf.extend_from_slice(s.as_bytes());
        self
    }

    fn library(&mut self, id: i32, name: &str) -> &mut Self {
        self.u8(12).i32(id).lps(name)
    }

    fn string_record(&mut self, id: i32, s: &str) -> &mut Self {
        self.u8(6).i32(id).lps(s)
    }

    fn member_ref(&mut self, id: i32) -> &mut Self {
        self.u8(9).i32(id)
    }

    fn object_null(&mut self) -> &mut Self {
        self.u8(10)
    }

    fn array_single_string(&mut self, id: i32, items: &[Option<&str>], start_id: i32) -> &mut Self {
        self.u8(17).i32(id).i32(items.len() as i32);
        let mut next_id = start_id;
        for item in items {
            match item {
                Some(s) => {
                    self.string_record(next_id, s);
                    next_id += 1;
                }
                None => {
                    self.object_null();
                }
            }
        }
        self
    }

    fn array_single_primitive_f64(&mut self, id: i32, values: &[f64]) -> &mut Self {
        self.u8(15).i32(id).i32(values.len() as i32).u8(6);
        for v in values {
            self.buf.extend_from_slice(&v.to_le_bytes());
        }
        self
    }

    fn class_with_members(
        &mut self,
        tag: u8,
        id: i32,
        name: &str,
        fields: &[(&str, u8)],
        lib: Option<i32>,
    ) -> &mut Self {
        self.u8(tag).i32(id).lps(name).i32(fields.len() as i32);
        for &(f, _) in fields {
            self.lps(f);
        }
        for &(_, t) in fields {
            self.u8(t);
        }
        if let Some(lib_id) = lib {
            self.i32(lib_id);
        }
        self
    }

    fn message_end(&mut self) -> &mut Self {
        self.u8(11)
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

const LIB_CORE_TYPES: &str =
    "CoreTypes, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null";
const LIB_CORE_DEFS: &str =
    "CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null";
const LIB_QUAL_DEFS: &str =
    "QualDefinitions, Version=10.0.10305.10, Culture=neutral, PublicKeyToken=null";

#[test]
fn xml_sample_info_masks_the_operator_and_keeps_other_fields_through_real_cleaner() {
    let xml = concat!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n",
        "<SampleInfo>\n",
        "  <Field><Name>OperatorName</Name><Value>zhangsan</Value></Field>\n",
        "  <Field><Name>Sample Name</Name><Value>SYN-001</Value></Field>\n",
        "  <Field><Name>Data File</Name><Value>D:\\MassHunter\\Data\\zhangsan\\SYN-001.d</Value></Field>\n",
        "  <Field><Name>Method</Name><Value>D:\\MassHunter\\Methods\\LCMS.m</Value></Field>\n",
        "  <Field><Name>Comment</Name><Value>样品备注</Value></Field>\n",
        "  <Field><Name>Sample Type</Name><Value>Sample</Value></Field>\n",
        "  <Field><Name>AcqTime</Name><Value>2026-11-12T14:00:00Z</Value></Field>\n",
        "  <Field><Name>Sample Position</Name><Value>P1-A1</Value></Field>\n",
        "</SampleInfo>\n",
    );
    let cleaned = clean_via_real_cleaner(
        &[("run.d/AcqData/sample_info.xml", xml.as_bytes())],
        "run.d/AcqData/sample_info.xml",
    );
    assert_eq!(
        cleaned,
        xml.replacen("<Value>zhangsan</Value>", "<Value>XXXXXXXX</Value>", 1)
            .into_bytes()
    );
}

#[test]
fn qual_result_masks_its_user_name_and_keeps_paths_vendor_and_numeric_bytes_through_real_cleaner() {
    let mut b = NrbfBuilder::new();
    b.header();
    b.library(2, LIB_CORE_TYPES)
        .library(3, LIB_CORE_DEFS)
        .library(4, LIB_QUAL_DEFS);

    b.u8(16).i32(1).i32(9);

    b.class_with_members(
        5,
        10,
        "Agilent.MassSpectrometry.DataAnalysis.XYProcessingHistory",
        &[("m_userName", 1)],
        Some(2),
    )
    .member_ref(500);
    b.class_with_members(
        5,
        20,
        "Agilent.MassSpectrometry.DataAnalysis.AcqDataSource",
        &[("DataSource+m_sourcePath", 1), ("m_deviceName", 1)],
        Some(4),
    )
    .string_record(21, "D:\\Data\\zhangsan\\run01.d")
    .string_record(22, "QTOF");
    b.class_with_members(
        5,
        30,
        "Agilent.MassSpectrometry.DataAnalysis.StringParameter",
        &[
            ("Parameter+m_displayName", 1),
            ("Parameter+m_usageKey", 1),
            ("m_value", 1),
        ],
        Some(2),
    )
    .string_record(31, "显示名称")
    .string_record(32, "CefPath")
    .string_record(33, "D:\\Cef\\SynthTag-42.cef");
    b.class_with_members(
        5,
        40,
        "Agilent.MassSpectrometry.DataAnalysis.StringCollectionParameter",
        &[
            ("Parameter+m_displayName", 1),
            ("Parameter+m_usageKey", 1),
            ("m_value", 2),
        ],
        Some(2),
    )
    .string_record(41, "File Paths")
    .string_record(48, "LibraryPaths");
    b.class_with_members(5, 42, "Agilent.MassSpectrometry.DataAnalysis.CoreList`1[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]", &[("CoreList<T>+m_list", 2)], Some(2));
    b.class_with_members(4, 43, "System.Collections.Generic.List`1[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]", &[("_items", 2)], None)
        .array_single_string(44, &[Some("C:\\Lab\\secret.cef"), None], 45);
    b.class_with_members(
        5,
        50,
        "Agilent.MassSpectrometry.DataAnalysis.ResultAttributeValueDictionary",
        &[
            ("ResultAttributeValueDictionaryKey0", 2),
            ("ResultAttributeValueDictionaryValue0", 1),
            ("ResultAttributeValueDictionaryKey1", 2),
            ("ResultAttributeValueDictionaryValue1", 1),
            ("ResultAttributeValueDictionaryKey2", 2),
            ("ResultAttributeValueDictionaryValue2", 1),
        ],
        Some(2),
    );
    b.class_with_members(
        5,
        51,
        "Agilent.MassSpectrometry.DataAnalysis.ResultAttribute",
        &[("value__", 0)],
        None,
    )
    .u8(8)
    .i32(3)
    .i32(23)
    .string_record(52, "SYN-001.d")
    .u8(1)
    .i32(53)
    .i32(51)
    .i32(2)
    .string_record(54, "FindByFormula")
    .u8(1)
    .i32(55)
    .i32(51)
    .i32(138)
    .string_record(56, "12.345");
    b.class_with_members(
        5,
        60,
        "Agilent.MassSpectrometry.DataAnalysis.Qualitative.DataItem",
        &[("m_xmlAttrKeyValueKey", 2), ("m_xmlAttrKeyValueValue", 2)],
        Some(4),
    )
    .array_single_string(
        61,
        &[Some("DI_ATTR_ANALYSIS_PATH"), Some("DI_ATTR_TYPE")],
        62,
    )
    .array_single_string(
        64,
        &[Some("D:\\Lab\\zhangsan\\a.d"), Some("Chromatogram")],
        65,
    );
    b.class_with_members(4, 70, "System.Collections.Generic.KeyValuePair`2[[Agilent.MassSpectrometry.DataAnalysis.DataView, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null],[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089]]", &[("key", 2), ("value", 1)], None)
        .object_null()
        .string_record(71, "SYN-001.d");
    b.class_with_members(4, 80, "System.Collections.Generic.KeyValuePair`2[[System.String, mscorlib, Version=4.0.0.0, Culture=neutral, PublicKeyToken=b77a5c561934e089],[Agilent.MassSpectrometry.DataAnalysis.IParameter, CoreDefinitions, Version=10.0.10305.0, Culture=neutral, PublicKeyToken=null]]", &[("key", 1), ("value", 2)], None)
        .string_record(500, "zhangsan")
        .object_null();

    let spectrum = [101.25_f64, 250.5_f64, 399.75_f64];
    b.array_single_primitive_f64(90, &spectrum);
    b.message_end();

    let data = b.finish();
    let parsed = parse_qual_result(&data).unwrap();
    assert!(
        parsed
            .mask_spans
            .iter()
            .any(|m| &data[m.start..m.end] == b"zhangsan")
    );

    let sample_info =
        b"<SampleInfo><Field><Name>OperatorName</Name><Value>zhangsan</Value></Field></SampleInfo>";
    let qual_path = "run.d/Results/Qual/Version2/QualResult.bin";
    let cleaned = clean_via_real_cleaner(
        &[
            ("run.d/AcqData/sample_info.xml", sample_info.as_slice()),
            (qual_path, data.as_slice()),
        ],
        qual_path,
    );
    assert_eq!(cleaned.len(), data.len());

    for m in &parsed.mask_spans {
        assert!(
            cleaned[m.start..m.end].iter().all(|&b| b == b'X'),
            "person field survived real cleaner: {:?}",
            String::from_utf8_lossy(&data[m.start..m.end])
        );
    }

    let spec_bytes: Vec<u8> = spectrum.iter().flat_map(|v| v.to_le_bytes()).collect();
    for kept in [
        &b"D:\\Data\\zhangsan\\run01.d"[..],
        &b"SYN-001.d"[..],
        &b"QTOF"[..],
        &b"FindByFormula"[..],
        &b"12.345"[..],
        &b"DI_ATTR_TYPE"[..],
        &b"Chromatogram"[..],
        spec_bytes.as_slice(),
    ] {
        assert!(
            cleaned.windows(kept.len()).any(|w| w == kept),
            "expected vendor/numeric bytes to be preserved: {:?}",
            String::from_utf8_lossy(kept)
        );
    }
}
