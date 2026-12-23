// SPDX-License-Identifier: Apache-2.0
use super::super::*;
use crate::wire::records::consolidated_records;

fn padded_payload(leading: usize, control: u8) -> Vec<u8> {
    let mut bytes = vec![5, 0x7e];
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([21, 17]);
    if leading == 0 {
        bytes.push(0x0c);
    } else {
        bytes.extend([0x08, u8::try_from(4 * leading + 1).expect("leading spans")]);
    }
    for t in [0.0_f64, 1.0, 2.0, 3.0] {
        bytes.extend(t.to_le_bytes());
    }
    let knots = [vec![0.0; 6], vec![1.0; 3], vec![2.0; 3], vec![3.0; 6]].concat();
    for i in 0..12 {
        let t = knots[i + 1..i + 6].iter().sum::<f64>() / 5.0;
        bytes.extend(t.to_le_bytes());
        bytes.extend((2.0 * t).to_le_bytes());
    }
    bytes.extend([
        u8::try_from(4 * (2 - leading) + 1).expect("trailing spans"),
        control,
    ]);
    bytes
}

#[test]
fn padded_terminal_reading_keeps_the_stored_spline_and_active_interval() {
    for leading in [0, 2] {
        let payload = padded_payload(leading, 9);
        assert!(trim_curves::spline(&payload).is_none());
        let mut bytes = vec![
            0xb2,
            3,
            0x21,
            u8::try_from(payload.len()).expect("payload"),
            5,
        ];
        bytes.extend(payload);
        let records = consolidated_records(&bytes);
        assert_eq!(records.len(), 1);
        let source = Source {
            bytes: &bytes,
            records: &records,
            resolve: |_, _| None,
            physical: Some,
            tensors: &BTreeMap::new(),
            rolling: RollingSupports::default(),
        };
        let mut notes = LaneRefusals::new();
        let (curve, range) = source
            .spline_pcurve(&records[0], &mut notes)
            .expect("padded terminal");
        let start = f64::from(u32::try_from(leading).expect("span"));
        assert_eq!(range, [start, start + 1.0]);
        for t in [start, start + 0.5, start + 1.0] {
            let p = eval::decode::pcurve_uv(EvaluationAdmission::Standard, &curve, t)
                .expect("point")
                .get();
            assert!((p.u - t).abs() < 1e-12);
            assert!((p.v - 2.0 * t).abs() < 1e-12);
        }
        let notes = notes.take_notes();
        assert_eq!(notes.len(), 1);
        assert_eq!(
            notes[0].code,
            crate::loss::CatiaLossCode::GeometryPcurveTerminalReadingInferred.kind()
        );
        assert!(notes[0].message.contains("terminal control 2"));
    }
}

#[test]
fn padded_terminal_reading_requires_complete_padding_and_controls() {
    for control in [1, 5, 13, 0xfd] {
        assert!(trim_curves::padded_spline(&padded_payload(0, control)).is_none());
    }
    let mut bytes = padded_payload(0, 9);
    let tail = bytes.len() - 2;
    bytes[tail] = 13;
    assert!(trim_curves::padded_spline(&bytes).is_none());
    let bytes = padded_payload(0, 9);
    for len in [1, 16, bytes.len() - 1] {
        assert!(trim_curves::padded_spline(&bytes[..len]).is_none());
    }
    let mut unpadded = vec![5, 0x7e];
    unpadded.extend(1.0_f64.to_le_bytes());
    unpadded.extend([21, 9, 0x0c]);
    for t in [0.0_f64, 1.0] {
        unpadded.extend(t.to_le_bytes());
    }
    for i in 0_u32..6 {
        unpadded.extend(f64::from(i).to_le_bytes());
        unpadded.extend(0.0_f64.to_le_bytes());
    }
    unpadded.extend([1, 9]);
    assert!(trim_curves::padded_spline(&unpadded).is_none());
}
