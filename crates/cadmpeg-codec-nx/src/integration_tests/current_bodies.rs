// SPDX-License-Identifier: Apache-2.0
//! End-to-end contracts for the selection of current bodies among partition
//! and plain cached-body streams.

use crate::test_support::decode_prt;
use crate::test_support::test_bytes::zlib_compress;
use crate::test_support::test_prt::ug_part_prt;
use crate::test_support::test_streams::partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream;

use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::topology::{BodyKind, Color};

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

/// The part states its lengths in inches, its solid in metres.
#[test]
fn ctc_03_sketch_lines_end_on_the_corners_of_its_solid() {
    const TOLERANCE_MM: f64 = 1e-3;
    let result = decode_prt(CTC_03.to_vec());
    let ir = result.ir();
    let corners = ir
        .geometry
        .points
        .iter()
        .map(|point| point.position().get())
        .collect::<Vec<_>>();
    let mut lines_between_corners = 0;
    for entity in &ir.design.sketch_entities {
        let EntityDefinition::Free(PlanarCurve::Line { start, end }) = &entity.definition else {
            continue;
        };
        let sketch = ir
            .design
            .sketches
            .iter()
            .find(|sketch| sketch.id == entity.sketch)
            .expect("the sketch of the entity");
        let SketchPlane::Placed(plane) = &sketch.plane else {
            continue;
        };
        let Some(frame) = &plane.resolved else {
            continue;
        };
        let origin = frame.origin.get();
        let [x_axis, y_axis] = [frame.x_axis, frame.y_axis].map(Vector3::from);
        let on_corner = |place: &FinitePoint2| {
            let place = place.get();
            let position = [
                origin.x + place.u * x_axis.x + place.v * y_axis.x,
                origin.y + place.u * x_axis.y + place.v * y_axis.y,
                origin.z + place.u * x_axis.z + place.v * y_axis.z,
            ];
            corners.iter().any(|corner| {
                [corner.x, corner.y, corner.z]
                    .into_iter()
                    .zip(position)
                    .all(|(corner, value)| (corner - value).abs() < TOLERANCE_MM)
            })
        };
        if on_corner(start) && on_corner(end) {
            lines_between_corners += 1;
        }
    }
    assert!(lines_between_corners >= 28, "{lines_between_corners}");
}

fn rgb(color: Option<Color>) -> Option<[f64; 3]> {
    color.map(|color| [color.r(), color.g(), color.b()].map(|value| (value * 1e4).round() / 1e4))
}

#[test]
fn ctc_03_gives_its_solid_the_palette_color_of_its_body_record() {
    let result = decode_prt(CTC_03.to_vec());
    let geometry = &result.ir().geometry;
    // Color 129, "Medium Steel", in the palette of the part.
    assert_eq!(
        rgb(geometry.bodies[0].color),
        Some([0.5961, 0.6667, 0.6863])
    );
    // Each face record of the solid states the color of the body.
    assert!(geometry.faces.iter().all(|face| face.color.is_none()));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::DisplayColorUnresolved.kind()));
}

#[test]
fn colors_of_a_part_without_a_segment_index_are_reported() {
    // The part content holds body and face records, and no index before them.
    let mut payload = vec![0; 64];
    payload.extend_from_slice(&[
        0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00, 0x80, 0xd2, 0x02, 0x0c, 0x01, 0x93, 0x8e,
        0x02,
    ]);
    payload.extend_from_slice(&[
        0x47, 0x03, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00, 0x80, 0xd2, 0x02, 0x0c, 0x07, 0x93, 0x8c,
        0x16,
    ]);
    payload.extend(zlib_compress(&partition_stream()));
    let result = decode_prt(ug_part_prt(payload));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::DisplayColorUnresolved.kind()));
}

#[test]
fn a_face_color_that_names_no_face_is_reported() {
    let mut bytes = CTC_03.to_vec();
    // A face record of the solid whose `face_name` is a three-byte token.
    let record = [
        0x47, 0x03, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00, 0xc0, 0x7f, 0xff, 0x02, 0x09, 0xa0,
    ];
    let start = memchr::memmem::rfind(CTC_03, &record).expect("a face record");
    bytes[start + 8..start + 11].copy_from_slice(&[0xa0, 0x00, 0x2c]);
    bytes[start + 14..start + 16].copy_from_slice(&[0xff, 0xff]);
    let result = decode_prt(bytes);
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.color.is_none()));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::DisplayColorUnresolved.kind()));
}

#[test]
fn ctc_03_gives_each_face_the_color_that_its_face_record_states() {
    let mut bytes = CTC_03.to_vec();
    // A face record of the solid: blank, the color of the body, disposition `02`.
    let record = [
        0x47, 0x03, 0x04, 0x01, 0xc0, 0x44, 0x04, 0x00, 0xc0, 0x7f, 0xff, 0x02,
    ];
    let starts = memchr::memmem::find_iter(CTC_03, &record).collect::<Vec<_>>();
    assert!(!starts.is_empty());
    for start in starts {
        // The three-byte token of color 44, "Light Gray".
        bytes[start + 8..start + 11].copy_from_slice(&[0xa0, 0x00, 0x2c]);
    }
    let result = decode_prt(bytes);
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), CTC_03_FACE_COUNT);
    for face in &geometry.faces {
        assert_eq!(rgb(face.color), Some([0.8; 3]));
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

/// A part whose segment table holds the model section and one partition for each
/// `(blank, stream)`. The record of each partition states a solid.
fn part_with_recorded_partitions(partitions: &[(u8, Vec<u8>)]) -> Vec<u8> {
    const FIRST_PARTITION: u32 = 11;
    let mut model = Vec::new();
    let mut segments = Vec::new();
    for (id, (blank, stream)) in (FIRST_PARTITION..).zip(partitions) {
        let name = u8::try_from(id + 1).expect("one-byte body name");
        model.extend_from_slice(&[0x47, 0x01, 0x04, 0x01, 0xc0, 0x44, 0x04, *blank, 0x01, 0x02]);
        model.extend_from_slice(&[name, 0x01, 0x93, 0x8e, 0x02]);
        let member = zlib_compress(stream);
        let mut wrapper = 0x8000_0000_u32.to_le_bytes().to_vec();
        wrapper.extend_from_slice(&u32::try_from(member.len()).unwrap().to_le_bytes());
        wrapper.extend_from_slice(&member);
        segments.push((id, 16_u32, wrapper));
    }
    segments.insert(0, (1, 1, model));

    let count = u32::try_from(segments.len()).unwrap();
    let mut payload = [2, count, 99].map(u32::to_le_bytes).concat();
    let mut offset = 12 + 20 * segments.len() + 4;
    for (id, kind, bytes) in &segments {
        payload.extend_from_slice(&id.to_le_bytes());
        payload.extend_from_slice(&kind.to_le_bytes());
        payload.extend_from_slice(&u64::try_from(offset).unwrap().to_le_bytes());
        payload.extend_from_slice(&[0; 4]);
        offset += bytes.len();
    }
    payload.extend_from_slice(&[0xc0, 0xd1, 0xf1, 0xed]);
    for (_, _, bytes) in segments {
        payload.extend(bytes);
    }
    ug_part_prt(payload)
}

#[test]
fn an_assumed_exclusion_is_reported_when_the_selected_stream_has_no_body() {
    let decode = |blank| {
        let result = decode_prt(part_with_recorded_partitions(&[
            (blank, topology_partition_stream()),
            (0, partition_stream()),
        ]));
        let assumed = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == NxLossCode::BodyRecordStateAssumed.kind());
        let first_stream_body = result
            .ir()
            .geometry
            .bodies
            .iter()
            .any(|body| body.id.as_str() == "nx:s0:body#2");
        (first_stream_body, assumed)
    };
    assert_eq!(decode(0), (true, false));
    assert_eq!(decode(4), (false, true));
}

/// The labels of the features of a part, by whether the part suppresses them.
fn labels_by_suppression(bytes: Vec<u8>) -> [Vec<String>; 3] {
    use cadmpeg_ir::design::dimension::Dimension;

    let result = decode_prt(bytes);
    let mut labels = [Vec::new(), Vec::new(), Vec::new()];
    for feature in &result.ir().design.features {
        let slot = match feature.suppressed {
            Some(Dimension::Literal(false)) => 0,
            Some(Dimension::Literal(true)) => 1,
            _ => 2,
        };
        labels[slot].push(feature.name.clone().expect("an operation label"));
    }
    labels
}

#[test]
fn ctc_03_states_that_its_features_are_not_suppressed() {
    let [active, suppressed, unstated] = labels_by_suppression(CTC_03.to_vec());
    assert!(active.len() > 100, "{}", active.len());
    assert_eq!(suppressed, Vec::<String>::new());
    assert!(unstated.iter().all(|label| label == "DELETE"));
}

#[test]
fn the_state_byte_of_one_operation_suppresses_its_feature_alone() {
    /// The state byte of a `BLEND` operation.
    const BLEND_STATE: usize = 664_069;
    let mut bytes = CTC_03.to_vec();
    let [active_before, _, unstated_before] = labels_by_suppression(bytes.clone());
    assert_eq!(bytes[BLEND_STATE], 0x01);
    for state in [0x02, 0x12] {
        bytes[BLEND_STATE] = state;
        let [active, suppressed, unstated] = labels_by_suppression(bytes.clone());
        assert_eq!(active.len(), active_before.len() - 1);
        assert_eq!(suppressed, ["BLEND"]);
        assert_eq!(unstated, unstated_before);
    }
    for state in [0x05, 0x11] {
        bytes[BLEND_STATE] = state;
        let [active, ..] = labels_by_suppression(bytes.clone());
        assert_eq!(active, active_before);
    }
}
