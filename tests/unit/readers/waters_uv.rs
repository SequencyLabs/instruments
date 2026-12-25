#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::{read_files, waters};

use crate::tests::common::waters_idx_record;

fn gaussian(t: f64, center: f64, sigma: f64, amplitude: f64) -> f64 {
    let z = (t - center) / sigma;
    amplitude * (-0.5 * z * z).exp()
}

fn encode_dat4(value: f64) -> [u8; 4] {
    let scaled = (value.max(0.0) * 1024.0).round() as u32;
    let raw = (10u32 << 22) | (scaled & 0x1F_FFFF);
    raw.to_le_bytes()
}

fn functns_record(func_type: u8, wavelengths: &[f32]) -> [u8; 416] {
    let mut rec = [0u8; 416];
    rec[0] = func_type;
    for (idx, &wl) in wavelengths.iter().enumerate() {
        let start = 160 + idx * 4;
        rec[start..start + 4].copy_from_slice(&wl.to_le_bytes());
    }
    rec
}

#[test]
fn waters_raw_bundle_extracts_per_wavelength_uv_traces() {
    let header =
        b"$$ Acquired Date: 06-Aug-2026\r\n$$ Acquired Time: 14:32:38\r\n$$ Instrument: SQ Detector 2\r\n";
    let extern_inf = b"Instrument Parameters - Function 1:\r\nPolarity\tES+\r\nInstrument Parameters - Function 2:\r\nPolarity\tES-\r\n";

    let mut functns = Vec::new();
    functns.extend_from_slice(&functns_record(0, &[]));
    functns.extend_from_slice(&functns_record(0, &[]));
    functns.extend_from_slice(&functns_record(12, &[210.0, 254.0]));

    let mut ms_dat = Vec::new();
    let mut ms_idx = Vec::new();
    for i in 0..30u32 {
        let t = (i as f32) * 0.15;
        ms_idx.extend_from_slice(&waters_idx_record(ms_dat.len() as u32, 1, t));
        let intensity = if i == 12 { 1000i16 } else { 10i16 };
        ms_dat.extend_from_slice(&intensity.to_le_bytes());
        ms_dat.extend_from_slice(&((301u32 << 9) | (23u32 << 4)).to_le_bytes());
    }

    let mut uv_dat = Vec::new();
    let mut uv_idx = Vec::new();
    for i in 0..270u32 {
        let t = f64::from(i) / 60.0;
        uv_idx.extend_from_slice(&waters_idx_record(uv_dat.len() as u32, 2, t as f32));
        let uv210 = 10.0 + gaussian(t, 1.87, 0.06, 500.0);
        let uv254 = 5.0 + gaussian(t, 1.87, 0.06, 400.0);
        uv_dat.extend_from_slice(&encode_dat4(uv210));
        uv_dat.extend_from_slice(&encode_dat4(uv254));
    }

    let files: Vec<(&str, &[u8])> = vec![
        ("run.raw/_HEADER.TXT", header),
        ("run.raw/_EXTERN.INF", extern_inf),
        ("run.raw/_FUNCTNS.INF", &functns),
        ("run.raw/_FUNC001.DAT", &ms_dat),
        ("run.raw/_FUNC001.IDX", &ms_idx),
        ("run.raw/_FUNC002.DAT", &ms_dat),
        ("run.raw/_FUNC002.IDX", &ms_idx),
        ("run.raw/_FUNC003.DAT", &uv_dat),
        ("run.raw/_FUNC003.IDX", &uv_idx),
    ];

    let reading = read_files(&files).unwrap();
    let uv_traces: Vec<_> = reading.traces.iter().filter(|t| t.y_unit == "AU").collect();
    assert_eq!(uv_traces.len(), 2);
    assert_eq!(uv_traces[0].wavelength_nm, Some(210.0));
    assert_eq!(uv_traces[1].wavelength_nm, Some(254.0));
    assert_eq!(uv_traces[1].points.len(), 270);

    let polarities = waters::parse_polarities(&files, 0.1).unwrap();
    let pos = &polarities[&sequency_instruments::Polarity::Positive];
    assert_eq!(pos.uv.len(), 2);
    assert_eq!(pos.uv[0].wavelength, 210.0);
    assert_eq!(pos.uv[1].wavelength, 254.0);
}

#[test]
fn waters_parse_polarities_combines_multiple_uv_functions_with_matching_times() {
    let extern_inf = b"Instrument Parameters - Function 1:\r\nPolarity\tES+\r\n";
    let mut functns = Vec::new();
    functns.extend_from_slice(&functns_record(0, &[]));
    functns.extend_from_slice(&functns_record(12, &[210.0]));
    functns.extend_from_slice(&functns_record(12, &[254.0]));

    let mut ms_dat = Vec::new();
    let mut ms_idx = Vec::new();
    let mut uv2_dat = Vec::new();
    let mut uv2_idx = Vec::new();
    let mut uv3_dat = Vec::new();
    let mut uv3_idx = Vec::new();
    for i in 0..120u32 {
        let t = f64::from(i) / 60.0;
        ms_idx.extend_from_slice(&waters_idx_record(ms_dat.len() as u32, 1, t as f32));
        ms_dat.extend_from_slice(&100i16.to_le_bytes());
        ms_dat.extend_from_slice(&((250u32 << 9) | (23u32 << 4)).to_le_bytes());

        uv2_idx.extend_from_slice(&waters_idx_record(uv2_dat.len() as u32, 1, t as f32));
        uv2_dat.extend_from_slice(&encode_dat4(10.0 + gaussian(t, 1.0, 0.05, 500.0)));

        uv3_idx.extend_from_slice(&waters_idx_record(uv3_dat.len() as u32, 1, t as f32));
        uv3_dat.extend_from_slice(&encode_dat4(10.0 + gaussian(t, 1.5, 0.05, 300.0)));
    }

    let files: Vec<(&str, &[u8])> = vec![
        ("run.raw/_EXTERN.INF", extern_inf),
        ("run.raw/_FUNCTNS.INF", &functns),
        ("run.raw/_FUNC001.DAT", &ms_dat),
        ("run.raw/_FUNC001.IDX", &ms_idx),
        ("run.raw/_FUNC002.DAT", &uv2_dat),
        ("run.raw/_FUNC002.IDX", &uv2_idx),
        ("run.raw/_FUNC003.DAT", &uv3_dat),
        ("run.raw/_FUNC003.IDX", &uv3_idx),
    ];

    let polarities = waters::parse_polarities(&files, 0.1).unwrap();
    let pos = &polarities[&sequency_instruments::Polarity::Positive];
    let wavelengths: Vec<f64> = pos.uv.iter().map(|c| c.wavelength).collect();
    assert_eq!(wavelengths, vec![210.0, 254.0]);
}
