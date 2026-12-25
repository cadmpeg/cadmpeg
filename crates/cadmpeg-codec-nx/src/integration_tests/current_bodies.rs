// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts for the selection of current bodies among partition
//! and plain cached-body streams.

use crate::test_support::decode_prt;

use cadmpeg_ir::topology::BodyKind;

use crate::loss::NxLossCode;

/// The vertex box of the one solid in the NIST CTC-03 revision C STEP export.
const CTC_03_VERTEX_BOX_MM: [[f64; 3]; 2] = [
    [-249.561_087_143, 0.0, 0.0],
    [53.402_246_443, 485.4448, 162.680_149_731],
];
const CTC_03_FACE_COUNT: usize = 139;
const CTC_03_VERTEX_BOX_TOLERANCE_MM: f64 = 1e-6;

const CTC_03: &[u8] =
    include_bytes!("../../../../corpus/nist-pmi/nx/nist_ctc_03_asme1_nx1980_rc.prt");

/// The CTC-03 part with the prefix of each body record changed, so that the
/// part states no selection of its bodies.
pub(super) fn ctc_03_without_body_records() -> Vec<u8> {
    let mut bytes = CTC_03.to_vec();
    let prefix = [0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04];
    let starts = memchr::memmem::find_iter(CTC_03, &prefix).collect::<Vec<_>>();
    assert!(!starts.is_empty());
    for start in starts {
        bytes[start] = 0x46;
    }
    bytes
}

#[test]
fn ctc_03_exports_the_solid_that_its_body_records_name() {
    let result = decode_prt(CTC_03.to_vec());
    let geometry = &result.ir().geometry;

    // The body records name the partition solid and state the sheets as not
    // exported, so no image is withheld for want of evidence.
    let source = result.ir().source.as_ref().expect("source metadata");
    assert!(source
        .attributes
        .values()
        .any(|value| value.contains("model_body_records")));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::PlainHistoryImagesWithheld.kind()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::SubBodyCompositionUnresolved.kind()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::BodyRecordStateAssumed.kind()));
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(geometry.faces.len(), CTC_03_FACE_COUNT);
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in &geometry.points {
        let position = point.position().get();
        for (axis, value) in [position.x, position.y, position.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
    }
    for axis in 0..3 {
        assert!((low[axis] - CTC_03_VERTEX_BOX_MM[0][axis]).abs() < CTC_03_VERTEX_BOX_TOLERANCE_MM);
        assert!(
            (high[axis] - CTC_03_VERTEX_BOX_MM[1][axis]).abs() < CTC_03_VERTEX_BOX_TOLERANCE_MM
        );
    }
}

#[test]
fn ctc_03_reports_a_selection_that_rests_on_an_assumed_disposition() {
    let mut bytes = CTC_03.to_vec();
    // The record of the partition solid: blank, color, disposition `02`.
    let record = [
        0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00, 0x80, 0x81, 0x02,
    ];
    let starts = memchr::memmem::find_iter(CTC_03, &record).collect::<Vec<_>>();
    assert!(!starts.is_empty());
    for start in starts {
        bytes[start + record.len() - 1] = 0x03;
    }
    let result = decode_prt(bytes);

    let geometry = &result.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.faces.len(), CTC_03_FACE_COUNT);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == NxLossCode::BodyRecordStateAssumed.kind())
            .count(),
        1
    );
}

#[test]
fn ctc_03_keeps_the_partition_solid_and_drops_plain_history_images() {
    let result = decode_prt(ctc_03_without_body_records());
    let geometry = &result.ir().geometry;

    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::PlainHistoryImagesWithheld.kind()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::SubBodyCompositionUnresolved.kind()));
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(geometry.faces.len(), CTC_03_FACE_COUNT);
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in &geometry.points {
        let position = point.position().get();
        for (axis, value) in [position.x, position.y, position.z].into_iter().enumerate() {
            low[axis] = low[axis].min(value);
            high[axis] = high[axis].max(value);
        }
    }
    for axis in 0..3 {
        assert!((low[axis] - CTC_03_VERTEX_BOX_MM[0][axis]).abs() < CTC_03_VERTEX_BOX_TOLERANCE_MM);
        assert!(
            (high[axis] - CTC_03_VERTEX_BOX_MM[1][axis]).abs() < CTC_03_VERTEX_BOX_TOLERANCE_MM
        );
    }
}
