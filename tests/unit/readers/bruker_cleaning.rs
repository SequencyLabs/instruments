#![allow(clippy::unwrap_used)]

use crate::tests::common::{build_zip, encode_utf16le};
use crate::tests::support::clean::clean_and_verify as clean_bundle;
use sequency_instruments::written;
use sequency_instruments::written::measure::{Shipped, changed};

const MINIMAL_ACQUS: &[u8] =
    b"##TITLE= Parameter file, TopSpin 4.5.0\n##$TD= 65536\n##$NUC1= <1H>\n##END=\n";

fn clean_single(path: &str, data: &[u8]) -> Vec<u8> {
    let files: Vec<(&str, &[u8])> = if path.ends_with("/acqus") || path == "acqus" {
        vec![(path, data)]
    } else {
        vec![("E-1/1/acqus", MINIMAL_ACQUS), (path, data)]
    };
    let out = clean_bundle(&files).pop().unwrap();
    assert_eq!(out.len(), data.len(), "length changed for {path}");
    out
}

#[test]
fn jcamp_parameter_file_cleans_through_cleaner_and_preserves_vendor_and_measures() {
    let acqus = b"##TITLE= Parameter file, TopSpin 4.5.0\r\n\
##JCAMPDX= 5.0\r\n\
##DATATYPE= Parameter Values\r\n\
##NPOINTS= 3\t$$ modification sequence number\r\n\
##ORIGIN= Bruker BioSpin GmbH & Co. KG\r\n\
##OWNER= zhangsan\r\n\
$$ 2026-01-15 10:20:30.123 +0800  zhangsan@NMR-HOST\r\n\
$$ D:/nmr_data/zhangsan/SAMPLE-001/1/acqus\r\n\
$$ process C:\\Bruker\\TopSpin4.5.0\\prog\\mod\\edparproc.exe\r\n\
##$INSTRUM= <Avance NEO 600>\r\n\
##$SOLVENT= <DMSO>\r\n\
##$PULPROG= <zg30>\r\n\
##$TD= 65536\r\n\
##$SFO1= 600.133706\r\n\
##$USERA1= <lisi>\r\n\
##$TI= <line one \xe6\xa0\xb7\xe5\x93\x81\r\n\
line two zhangsan>\r\n\
##$NAME1= <SAMPLE-001>\r\n\
##$DATPATH1= <D:/nmr_data/zhangsan>\r\n\
##$SPNAM= (0..2)\r\n\
<Squa100.1000> <custom_lab_shape> <>\r\n\
##$SUBNAM= (0..1)\r\n\
<\"\"> <sub_sample_01>\r\n\
##$SHL_CALCBW= (0..2)\r\n\
yes no yes\r\n\
##$D= (0..3)\r\n\
0 1.5 0.002 1e-05\r\n\
##$TI=\r\n\
##$USERA2= <>\r\n\
##END=\r\n";

    let clean = clean_single("E-1/1/acqus", acqus);
    let clean_str = std::str::from_utf8(&clean).unwrap();

    assert!(clean_str.contains("Avance NEO 600"));
    assert!(clean_str.contains("DMSO"));
    assert!(clean_str.contains("zg30"));
    assert!(clean_str.contains("65536"));
    assert!(clean_str.contains("600.133706"));
    assert!(clean_str.contains("Squa100.1000"));
    assert!(clean_str.contains("yes no yes"));
    assert!(clean_str.contains("##OWNER= XXXXXXXX\r\n"));
    assert!(clean_str.contains("##$USERA1= <XXXX>"));
    assert!(!clean_str.contains("NMR-HOST"));
    for kept in [
        "SAMPLE-001",
        "custom_lab_shape",
        "sub_sample_01",
        "line two zhangsan",
    ] {
        assert!(
            clean_str.contains(kept),
            "{kept} is no person field, so it ships as written"
        );
    }
}

#[test]
fn bruker_audit_trail_and_sidecar_metadata_mask_person_fields() {
    let audit = b"##TITLE= Audit trail, TOPSPIN\t\tVersion 4.5.0\n\
##JCAMPDX= 5.01\n\
##DATATYPE= Audit trail\n\
##ORIGIN= Bruker BioSpin GmbH & Co. KG\n\
##OWNER= zhangsan\n\
$$ 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\n\
$$ D:/nmr_data/zhangsan/SAMPLE-01/1/audita.txt\n\
##AUDIT TRAIL=  $$ (NUMBER, WHEN, WHO, WHERE, PROCESS, VERSION, WHAT)\n\
(   1,<2026-01-15T10:20:30.000+0800>,<zhangsan>,<HOST1>,<go4>,<TopSpin 4.5.0>,\n\
      <ICON-NMR User ID: lisi\n\
       created 'x' (HOST2) by user 'wangwu' on host 'HOST1'\n\
       data hash MD5: 64K>)\n\
##END=\n";
    let clean_audit = clean_single("E-1/1/audita.txt", audit);
    let audit_str = std::str::from_utf8(&clean_audit).unwrap();
    for person in ["##OWNER= zhangsan", "<zhangsan>", "lisi", "wangwu"] {
        assert!(!audit_str.contains(person), "leaked {person}");
    }
    assert!(audit_str.contains("TopSpin 4.5.0"));
    assert!(audit_str.contains("data hash MD5: 64K"));

    let uxnmr_info = b"CONFIGURATION INFORMATION\n=========================\n\
User: zhangsan\nHost: LAB-NMR1\nPath: D:/nmr_data/zhangsan/conf\n\
Date: Thu Jan 15 10:20:30 2026\nSpectrometer: Avance NEO\nSystem: Avance Neo 600 NMR spectrometer\n";
    let clean_info = clean_single("E-1/1/uxnmr.info", uxnmr_info);
    let info_str = std::str::from_utf8(&clean_info).unwrap();
    assert!(info_str.contains("User: XXXXXXXX\n"));
    assert!(info_str.contains("Avance Neo 600 NMR spectrometer"));

    let peak_xml = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<PeakList modified=\"2026-01-15T10:20:30\">\n\
  <PeakList1D>\n\
    <PeakList1DHeader creator=\"zhangsan\" date=\"2026-01-15\" expNo=\"1\" name=\"SAMPLE-\xe6\xa0\xb7\xe5\x93\x81\" owner=\"lisi\" procNo=\"1\" source=\"D:/nmr_data/zhangsan/SAMPLE-01\">\n\
      <PeakPickDetails>F1=16.0ppm, F2=-3.0ppm, MI=0.10cm, MAXI=10000.00cm</PeakPickDetails>\n\
    </PeakList1DHeader>\n\
    <Peak1D F1=\"7.260\" intensity=\"10.5\" type=\"0\"/>\n\
  </PeakList1D>\n\
</PeakList>\n";
    let clean_xml = clean_single("E-1/1/pdata/1/peaklist.xml", peak_xml);
    let xml_str = std::str::from_utf8(&clean_xml).unwrap();
    assert!(xml_str.contains("creator=\"XXXXXXXX\""));
    assert!(xml_str.contains("owner=\"XXXX\""));
    assert!(xml_str.contains("F1=\"7.260\""));

    let mult = b"# 2026-01-15 10:20:30.000 +0800  zhangsan@HOST1\r\n# TOPSPIN Multiplet Table\r\n1  7.26  s\r\n";
    let clean_mult = clean_single("E-1/1/pdata/1/multiplet.txt", mult);
    assert!(!clean_mult.windows(14).any(|w| w == b"zhangsan@HOST1"));

    let parm = b"Current Data Parameters\nNAME     SAMPLE-01\nUSER     zhangsan\nSOLVENT  DMSO\n";
    let clean_parm = clean_single("E-1/1/pdata/1/parm.txt", parm);
    let parm_str = std::str::from_utf8(&clean_parm).unwrap();
    assert!(parm_str.contains("USER     XXXXXXXX\n"));
    assert!(parm_str.contains("NAME     SAMPLE-01\n"));
}

#[test]
fn utf16le_masking_in_shared_cleaner_never_produces_u5858() {
    let xml = "<?xml version=\"1.0\" encoding=\"utf-16\"?><Root><RunOperator>\u{5f20}\u{4f1f}</RunOperator></Root>";
    let mut xml_bytes = b"\xff\xfe".to_vec();
    xml_bytes.extend_from_slice(&encode_utf16le(xml));
    let zip = build_zip(&[("method.xml", &xml_bytes, false)]);
    let result = written::clean(&[("run.rslt/S1.amx", zip.as_slice())])
        .expect("OpenLab UTF-16LE XML should clean");
    let cleaned = result[0]
        .changed
        .as_deref()
        .expect("UTF-16LE operator should be masked");
    let expected = encode_utf16le("<RunOperator>XX</RunOperator>");
    assert!(cleaned.windows(expected.len()).any(|w| w == expected));
    let han_5858 = encode_utf16le("\u{5858}");
    assert!(!cleaned.windows(han_5858.len()).any(|w| w == han_5858));
    let diffs = changed(&[Shipped {
        path: "run.rslt/S1.amx",
        lab: zip.as_slice(),
        copy: Some(cleaned),
    }])
    .expect("measure::changed should succeed on UTF-16LE masked output");
    assert!(diffs.is_empty(), "unexpected measure diffs: {diffs:?}");
}
