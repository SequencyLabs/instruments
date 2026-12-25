#![allow(clippy::unwrap_used, clippy::expect_used)]

use sequency_instruments::read_files;

const ACQUS_600: &[u8] = b"##TITLE= Parameter file, TopSpin 4.5.0\n\
##$DATE= 1757057973\n\
##$INSTRUM= <Avance NEO 600>\n\
##$NUC1= <1H>\n\
##$PULPROG= <zg30>\n\
##$SOLVENT= <D2O>\n\
##$SFO1= 600.093706\n\
##$BF1= 600.09\n\
##$SW_h= 11904.7619047619\n\
##$TD= 65536\n\
##END=\n";

fn procs_600(si: usize, offset_ppm: f64) -> Vec<u8> {
    format!(
        "##TITLE= Parameter file, TopSpin 4.5.0\n\
##$BYTORDP= 0\n\
##$DTYPP= 0\n\
##$NC_proc= 0\n\
##$OFFSET= {offset_ppm}\n\
##$SF= 600.09\n\
##$SI= {si}\n\
##$SW_p= 11904.7619047619\n\
##END=\n"
    )
    .into_bytes()
}

fn gaussian(ppm: f64, center: f64, sigma: f64, amp: f64) -> f64 {
    let d = (ppm - center) / sigma;
    amp * (-0.5 * d * d).exp()
}

fn spectrum_1r(
    si: usize,
    first_ppm: f64,
    sw_hz: f64,
    sf_mhz: f64,
    peaks: &[(f64, f64, f64)],
) -> Vec<u8> {
    let step_ppm = sw_hz / ((si as f64) * sf_mhz);
    let mut out = Vec::with_capacity(si * 4);
    for i in 0..si {
        let ppm = first_ppm - (i as f64) * step_ppm;
        let y: f64 = 1000.0
            + peaks
                .iter()
                .map(|&(center, sigma, amp)| gaussian(ppm, center, sigma, amp))
                .sum::<f64>();
        out.extend_from_slice(&(y.round() as i32).to_le_bytes());
    }
    out
}

#[test]
fn bruker_peaklist_xml_preserves_more_than_50_peaks() {
    let mut xml =
        String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<PeakList><PeakList1D>\n");
    for i in 0..65 {
        let ppm = 9.0 - f64::from(i) * 0.1;
        let intensity = 100.0 + f64::from(i);
        xml.push_str(&format!(
            "  <Peak1D F1=\"{ppm:.4}\" intensity=\"{intensity:.2}\" type=\"0\"/>\n"
        ));
    }
    xml.push_str("</PeakList1D></PeakList>\n");

    let reading = read_files(&[
        ("1/acqus", ACQUS_600),
        ("1/pdata/1/peaklist.xml", xml.as_bytes()),
    ])
    .unwrap();

    let picked: Vec<_> = reading
        .peaks
        .iter()
        .filter(|p| p.x.is_some() && p.height.is_some())
        .collect();
    assert_eq!(picked.len(), 65);
    assert!((picked[0].x.unwrap() - 9.0).abs() < 1e-4);
    assert!((picked[64].x.unwrap() - 2.6).abs() < 1e-4);
    assert!((picked[64].height.unwrap() - 1.0).abs() < 1e-6);
}

#[test]
fn bruker_intrng_quiet_baseline_ignores_adjacent_water_peak() {
    let si = 16384;
    let sf = 600.09;
    let sw_hz = 11_904.761_904_761_9;
    let sfo1 = 600.093_706;
    let first_ppm = ((sfo1 - sf) * 1.0e6) / sf + sw_hz / (2.0 * sf);
    let procs = procs_600(si, first_ppm);
    let data_1r = spectrum_1r(
        si,
        first_ppm,
        sw_hz,
        sf,
        &[
            (4.692, 0.002, 15_000_000.0),
            (4.655, 0.002, 400_000.0),
            (2.730, 0.002, 400_000.0),
        ],
    );
    let intrng = b"A 1.0 #regions in PPM\n\
# low field high field bias slope\n\
  4.680 4.630 -0.0 -0.0 # region 1\n\
  2.755 2.705 -0.0 -0.0 # region 2\n";

    let reading = read_files(&[
        ("1/acqus", ACQUS_600),
        ("1/pdata/1/procs", &procs),
        ("1/pdata/1/1r", &data_1r),
        ("1/pdata/1/intrng", intrng),
    ])
    .unwrap();

    let regions: Vec<_> = reading
        .peaks
        .iter()
        .filter(|p| p.start.is_some() && p.end.is_some() && p.area.is_some())
        .collect();
    assert_eq!(regions.len(), 2);
    let ratio = regions[0].area.unwrap() / regions[1].area.unwrap();
    assert!(
        (ratio - 1.0).abs() < 0.08,
        "adjacent water peak should not bias integral ratio, got {ratio}"
    );
}

#[test]
fn bruker_zero_sf_in_procs_falls_back_to_acqus_sfo1() {
    let si = 16384;
    let procs_zero_sf = b"##TITLE= Parameter file, TopSpin 4.5.0\n\
##$BYTORDP= 0\n\
##$DTYPP= 0\n\
##$NC_proc= 0\n\
##$OFFSET= 16\n\
##$SF= 0\n\
##$SI= 16384\n\
##$SW_p= 11904.7619047619\n\
##END=\n";
    let data_1r = spectrum_1r(si, 16.0, 11_904.761_904_761_9, 600.093_706, &[]);

    let reading = read_files(&[
        ("1/acqus", ACQUS_600),
        ("1/pdata/1/procs", procs_zero_sf),
        ("1/pdata/1/1r", &data_1r),
    ])
    .unwrap();
    assert!((reading.method.frequency_mhz.unwrap() - 600.093_706).abs() < 1e-6);
    assert_eq!(reading.traces[0].points.len(), si);
}
