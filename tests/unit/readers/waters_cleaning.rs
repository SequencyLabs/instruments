#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::tests::support::clean::clean_and_verify as clean_bundle;
use sequency_instruments::written;

fn build_full_header(sample: &str, user: &str, method_dir: &str) -> Vec<u8> {
    format!(
        "$$ Version: 01.00\r\n\
         $$ Acquired Name: {sample}\r\n\
         $$ Acquired Date: 16-Apr-2025\r\n\
         $$ Acquired Time: 11:10:56\r\n\
         $$ Job Code: JOB-001\r\n\
         $$ Task Code: TASK-2\r\n\
         $$ User Name: {user}\r\n\
         $$ Instrument: SQ Detector 2\r\n\
         $$ Conditions: ambient\r\n\
         $$ Laboratory Name: Synthetic Lab\r\n\
         $$ Sample Description: 合成样品 note\r\n\
         $$ Solvent Delay: 0.0000\r\n\
         $$ Submitter: chemist-a\r\n\
         $$ SampleID: SID-9\r\n\
         $$ Bottle Number: 39\r\n\
         $$ Plate Desc: Plate-1\r\n\
         $$ Cal MS1 Static: 3.801357684374833e-1,9.998779127692007e-1,T0\r\n\
         $$ Cal MS2 Static: 0.000000000000000e0,1.000000000000000e0,T0\r\n\
         $$ Associated Datafile: {method_dir}\\assoc.raw\r\n\
         $$ Cal MS1 Static Params: 130,1974,0.00,5.00,25.0,14.7,0.5,Naics2,STAT\r\n\
         $$ Cal MS1 Dynamic Params: 100,2000,8.0000,0.10,25.0,14.7,0.5,NaFormatePosES,SCN\r\n\
         $$ Cal MS1 Fast Params: 100,2000,1.0000,0.10,25.0,14.7,0.5,Naics2,FAST\r\n\
         $$ Cal MS2 Static Params: 0,0,0.00,0.00,0.0,0.0,0.0,,\r\n\
         $$ Cal MS2 Dynamic Params: 0,0,0.0000,0.00,0.0,0.0,0.0,,\r\n\
         $$ Cal MS2 Fast Params: 0,0,0.0000,0.00,0.0,0.0,0.0,,\r\n\
         $$ Cal Time: 18:31\r\n\
         $$ Cal Date: 11/15/24\r\n\
         $$ Analog Channel 1 Offset: 0.000\r\n\
         $$ Analog Channel 2 Offset: 0.000\r\n\
         $$ Analog Channel 3 Offset: 0.000\r\n\
         $$ Analog Channel 4 Offset: 0.000\r\n\
         $$ Mux Stream: 0\r\n\
         $$ Cal Temperature: 0.0000000\r\n\
         $$ Inlet Method: {method_dir}\\inlet.inlet\r\n\
         $$ Inlet Prerun Method: \r\n\
         $$ Inlet Postrun Method: \r\n\
         $$ Inlet Switch Method: \r\n\
         $$ HPLC Method: \r\n\
         $$ MS Method: {method_dir}\\ms.exp\r\n\
         $$ Tune Method: {method_dir}\\tune.ipr\r\n\
         $$ FractionLynx Method: \r\n\
         $$ Spare1: \r\n\
         $$ Spare2: \r\n\
         $$ Spare3: \r\n\
         $$ Spare4: \r\n\
         $$ Spare5: extra-note\r\n\
         $$ Reinjections: 0\r\n\
         $$ PIC MRM Function:  \r\n\
         $$ PIC Scan Function: 0,0\r\n\
         $$ ScanWave Func List: \r\n\
         $$ Calibration File: {method_dir}\\cal.cal\r\n\
         $$ Cal Function 1: 3.134199723796110e-1,9.988401521584496e-1,T0\r\n\
         $$ Cal Function 2: 3.134199723796110e-1,9.988401521584496e-1,T0\r\n\
         $$ Cal StdDev Function 1: 1.932246407306977e-2\r\n\
         $$ Cal StdDev Function 2: -1.#IND00000000000e0\r\n\
         $$ Cal CoVar 1: 0.000000000000000e0,0.000000000000000e0\r\n\
         $$ Cal CoVar 2: 0.000000000000000e0,0.000000000000000e0\r\n"
    )
    .into_bytes()
}

#[test]
fn header_txt_cleans_by_role_preserves_measurements_and_round_trips() {
    let raw = build_full_header(
        "20250416-SYN-01",
        "analyst_alice",
        "D:\\data\\alice.PRO\\ACQUDB",
    );
    let out = clean_bundle(&[("run.raw/_HEADER.TXT", &raw)]);
    let values = written::read(written::Format::Waters, "run.raw/_HEADER.TXT", &out[0]).unwrap();
    assert!(
        values
            .iter()
            .all(|v| v.value.iter().all(|c| b"X\0 ".contains(c))),
        "unmasked value remained in run.raw/_HEADER.TXT"
    );
    let want = String::from_utf8(raw)
        .unwrap()
        .replacen("User Name: analyst_alice", "User Name: XXXXXXXXXXXXX", 1)
        .replacen("Submitter: chemist-a", "Submitter: XXXXXXXXX", 1);
    assert_eq!(String::from_utf8(out[0].clone()).unwrap(), want);
}
