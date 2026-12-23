//! Tests for the `axes` module.

use super::super::curves::compact_bounded_curve_tangent;
use super::super::endpoints::roster_curve_endpoint_markers;
use super::super::{
    CLASS_MARKER, LEGACY_EXTENDED_SKETCH_MARKER, LEGACY_SKETCH_MARKER, SKETCH_MARKER,
};
use super::{
    bounded_profile_axis_endpoints, common_generated_surface_axis,
    compact_line_reference_directions, enrich_history_revolution_inputs,
    profile_roster_construction_axis, profile_roster_origin_axis_endpoints,
    profile_roster_principal_axis_endpoints,
    revolution_line_reference_inputs as typed_revolution_line_reference_inputs,
    temporary_axis_reference as typed_temporary_axis_reference, AxisSource, PlacedProfile,
};
use crate::design_read::sketches::Sketch;
use crate::layout::temporary_axis_reference_nine_scalar as temporary_axis;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, SketchInputEntity,
    SketchInputKind, SketchRelationKind,
};
use crate::test_support::put_f64_fields;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::SurfaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3, UnitVector3};
use std::collections::{BTreeMap, HashSet};

fn compact_line_reference_directions_test(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    excluded_handles: &[usize],
) -> Vec<cadmpeg_ir::units::UnitVector3> {
    compact_line_reference_directions(payload, object_start, object_end, excluded_handles)
}

fn enrich_history_revolution_inputs_test(
    histories: &mut [FeatureHistory],
    lanes: &[FeatureInputLane],
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    enrich_history_revolution_inputs(histories, lanes, None)
}

fn revolution_line_reference_inputs(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
    profile_sources: &HashSet<u32>,
) -> Option<(u32, Point3, Vector3)> {
    typed_revolution_line_reference_inputs(payload, object_start, object_end, profile_sources).map(
        |reference| {
            (
                reference.source,
                reference.origin.get(),
                *reference.direction.as_raw(),
            )
        },
    )
}

fn profile_roster_construction_axis_test(
    lane: &FeatureInputLane,
    profile_native: &str,
    sketch: &Sketch,
    surfaces: &[Surface],
) -> Option<(FinitePoint3, NonzeroVector3)> {
    let profile = PlacedProfile {
        record: profile_native,
        sketch: &sketch.id,
        frame: sketch.resolved_placement()?,
    };
    let (axis, _) = profile_roster_construction_axis(lane, &profile, surfaces)?;
    Some((axis.origin, axis.direction.into()))
}

/// The source of the axis that [`profile_roster_construction_axis`] takes from
/// `lane`'s markers.
fn profile_axis_source_test(
    lane: &FeatureInputLane,
    profile_native: &str,
    sketch: &Sketch,
    surfaces: &[Surface],
) -> Option<AxisSource> {
    let profile = PlacedProfile {
        record: profile_native,
        sketch: &sketch.id,
        frame: sketch.resolved_placement()?,
    };
    profile_roster_construction_axis(lane, &profile, surfaces).map(|(_, source)| source)
}

fn temporary_axis_reference(
    payload: &[u8],
    object_start: usize,
    object_end: usize,
) -> Option<(Point3, Vector3)> {
    typed_temporary_axis_reference(payload, object_start, object_end)
        .map(|(origin, direction)| (origin.get(), *direction.as_raw()))
}

#[test]
fn compact_line_reference_rejects_conflicting_eight_and_nine_scalar_directions() {
    const HANDLES: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    let mut payload = vec![0; 112];
    payload[..8].copy_from_slice(&HANDLES);
    payload[12..16].copy_from_slice(&7000u32.to_le_bytes());
    put_f64_fields(
        &mut payload,
        0,
        &[
            (24, 0.1f64),
            (32, 0.2),
            (40, 0.3),
            (48, 0.4),
            (56, 0.5),
            (64, 1.0),
            (72, 0.0),
            (80, 0.0),
            (88, 1.0),
        ],
    );

    assert!(compact_line_reference_directions_test(&payload, 0, payload.len(), &[]).is_empty());
}

#[test]
fn compact_line_reference_rejects_conflicting_layout_candidates() {
    let mut payload = vec![0; 136];
    let handles = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    payload[..8].copy_from_slice(&handles);
    payload[12..16].copy_from_slice(&7000u32.to_le_bytes());
    put_f64_fields(
        &mut payload,
        0,
        &[
            (56, 1.0f64),
            (64, 0.0),
            (72, 0.0),
            (80, 0.0),
            (88, f64::from_bits(0x3ff0_0000_0000_0001)),
        ],
    );
    payload[96..104].copy_from_slice(&[1, 0, 0, 0, 1, 0, 0, 0]);
    payload[116..118].copy_from_slice(&0x8200u16.to_le_bytes());
    payload[134..136].copy_from_slice(&[0xff; 2]);

    assert!(compact_line_reference_directions_test(&payload, 0, payload.len(), &[]).is_empty());
}

const SOURCE: u32 = word(0);

const fn word(index: u32) -> u32 {
    60_013 + 1_009 * index
}

const fn token(index: u16) -> u16 {
    0xa011 + 0x0102 * index
}

fn length(index: usize) -> f64 {
    const PRIMES: [u32; 16] = [
        11, 13, 17, 19, 23, 29, 31, 37, 41, 43, 47, 53, 59, 61, 67, 71,
    ];
    f64::from(PRIMES[index]) / 7000.0
}

fn mm(index: usize) -> f64 {
    length(index) * 1000.0
}

fn write_values(payload: &mut [u8], frame: usize, values: &[f64]) {
    for (index, value) in values.iter().enumerate() {
        let offset = frame + index * 8;
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
}

fn write_source_cell(payload: &mut [u8], source: usize, identity: u32, token: u16) {
    payload[source..source + 4].copy_from_slice(&SOURCE.to_le_bytes());
    payload[source + 4..source + 8].copy_from_slice(&identity.to_le_bytes());
    payload[source + 8..source + 10].copy_from_slice(&token.to_le_bytes());
    payload[source + 12..source + 16].copy_from_slice(&[0xff; 4]);
}

const TEN_SCALAR_VALUES: [f64; 10] = [0.0, 0.0, 0.0, 0.025, 0.01, -0.02, 0.03, 0.0, 0.0, -1.0];

fn ten_scalar_axis() -> (u32, Point3, Vector3) {
    (
        SOURCE,
        Point3::new(10.0, -20.0, 30.0),
        Vector3::new(0.0, 0.0, -1.0),
    )
}

fn nine_scalar_values() -> [f64; 9] {
    [
        0.0,
        0.0,
        length(2),
        length(3),
        -length(4),
        length(5),
        0.0,
        1.0,
        0.0,
    ]
}

fn nine_scalar_axis() -> (u32, Point3, Vector3) {
    (
        SOURCE,
        Point3::new(mm(3), -mm(4), mm(5)),
        Vector3::new(0.0, 1.0, 0.0),
    )
}

#[test]
fn ten_scalar_axis_reference_binds_the_profile_and_axis() {
    use crate::test_support::history::revolution_axis_reference;

    let values = TEN_SCALAR_VALUES;
    for handles in [2, 3] {
        for padding in [0, 4, 8] {
            for declared in [false, true] {
                let payload =
                    revolution_axis_reference(SOURCE, handles, padding, &values, 1, declared);
                assert_eq!(
                    revolution_line_reference_inputs(
                        &payload,
                        0,
                        payload.len(),
                        &HashSet::from([SOURCE])
                    ),
                    Some(ten_scalar_axis())
                );
                assert_eq!(
                    revolution_line_reference_inputs(&payload, 0, payload.len(), &HashSet::new()),
                    None
                );
                let record_end = 64 + handles * 4 + 8 + padding + values.len() * 8;
                assert_eq!(
                    revolution_line_reference_inputs(
                        &payload,
                        0,
                        record_end - 8,
                        &HashSet::from([SOURCE])
                    ),
                    None
                );
            }
        }
    }
}

#[test]
fn shorter_axis_records_followed_by_zero_padding_keep_their_own_axis() {
    use crate::test_support::history::revolution_axis_reference;

    let nine = nine_scalar_values();
    let eight = [
        0.0,
        length(1),
        -length(2),
        length(3),
        length(4),
        0.0,
        0.0,
        1.0,
    ];
    let eight_axis = Some((
        SOURCE,
        Point3::new(-mm(2), mm(3), mm(4)),
        Vector3::new(0.0, 0.0, 1.0),
    ));
    for (values, axis) in [
        (nine.as_slice(), Some(nine_scalar_axis())),
        (eight.as_slice(), eight_axis),
    ] {
        for handles in [2, 3] {
            for trailing_zeros in [8, 16] {
                let payload =
                    revolution_axis_reference(SOURCE, handles, 0, values, trailing_zeros, false);
                assert_eq!(
                    revolution_line_reference_inputs(
                        &payload,
                        0,
                        payload.len(),
                        &HashSet::from([SOURCE])
                    ),
                    axis,
                    "{} values, {handles} handles, {trailing_zeros} zero bytes",
                    values.len()
                );
            }
        }
    }
}

#[test]
fn ten_scalar_axis_reference_requires_zero_leading_values() {
    use crate::test_support::history::revolution_axis_reference;

    for index in 0..3 {
        let mut values = TEN_SCALAR_VALUES;
        values[index] = -length(index);
        let payload = revolution_axis_reference(SOURCE, 2, 8, &values, 1, false);
        assert_eq!(
            revolution_line_reference_inputs(&payload, 0, payload.len(), &HashSet::from([SOURCE])),
            None
        );
    }
}

#[test]
fn ten_scalar_axis_reference_rejects_invalid_records() {
    use crate::test_support::history::revolution_axis_reference;

    let sources = HashSet::from([SOURCE, word(1)]);
    for padding in [0, 4, 8] {
        let valid = revolution_axis_reference(SOURCE, 2, padding, &TEN_SCALAR_VALUES, 8, false);
        assert_eq!(
            revolution_line_reference_inputs(&valid, 0, valid.len(), &sources),
            Some(ten_scalar_axis())
        );

        let record_end = 64 + 2 * 4 + 8 + padding + TEN_SCALAR_VALUES.len() * 8;
        let mut padded = valid.clone();
        padded[record_end + 3] = 1;
        assert_eq!(
            revolution_line_reference_inputs(&padded, 0, padded.len(), &sources),
            None
        );

        let mut values = TEN_SCALAR_VALUES;
        values[9] = -2.0;
        let non_unit = revolution_axis_reference(SOURCE, 2, padding, &values, 8, false);
        assert_eq!(
            revolution_line_reference_inputs(&non_unit, 0, non_unit.len(), &sources),
            None
        );

        let mut conflicting = valid.clone();
        conflicting[..4].copy_from_slice(&word(1).to_le_bytes());
        conflicting[4..8].copy_from_slice(&word(2).to_le_bytes());
        conflicting[8..10].copy_from_slice(&token(0).to_le_bytes());
        conflicting[12..16].copy_from_slice(&[0xff; 4]);
        assert_eq!(
            revolution_line_reference_inputs(&conflicting, 0, conflicting.len(), &sources),
            None
        );
        assert_eq!(
            revolution_line_reference_inputs(
                &conflicting,
                0,
                conflicting.len(),
                &HashSet::from([SOURCE])
            ),
            Some(ten_scalar_axis())
        );

        let mut other = TEN_SCALAR_VALUES;
        other[4] = length(6);
        let mut two_records = valid.clone();
        two_records.extend(revolution_axis_reference(
            SOURCE, 3, padding, &other, 8, false,
        ));
        assert_eq!(
            revolution_line_reference_inputs(&two_records, 0, two_records.len(), &sources),
            None
        );
    }
}

/// The axis line ends at the start plus the length times the direction; two
/// records of one axis with different lengths state no end.
#[test]
fn axis_reference_states_the_end_of_its_line_where_its_records_agree() {
    use crate::test_support::history::revolution_axis_reference;

    let sources = HashSet::from([SOURCE]);
    let end = |payload: &[u8]| {
        typed_revolution_line_reference_inputs(payload, 0, payload.len(), &sources)
            .map(|reference| reference.end.map(FinitePoint3::get))
    };
    let one = revolution_axis_reference(SOURCE, 2, 0, &TEN_SCALAR_VALUES, 8, false);
    assert_eq!(end(&one), Some(Some(Point3::new(10.0, -20.0, 5.0))));

    let mut longer = TEN_SCALAR_VALUES;
    longer[3] = 0.05;
    let mut two_lengths = one;
    two_lengths.extend(revolution_axis_reference(SOURCE, 3, 0, &longer, 8, false));
    assert_eq!(end(&two_lengths), Some(None));
    assert_eq!(
        revolution_line_reference_inputs(&two_lengths, 0, two_lengths.len(), &sources),
        Some(ten_scalar_axis())
    );
}

#[test]
fn axis_record_boundary_may_lie_past_the_object_end() {
    use crate::test_support::history::revolution_axis_reference;

    let mut payload = revolution_axis_reference(SOURCE, 2, 0, &nine_scalar_values(), 1, false);
    payload.truncate(payload.len() - 2);
    let marker = payload.len();
    payload.extend_from_slice(CLASS_MARKER);
    payload.extend_from_slice(&[0; 16]);
    for end in marker..marker + CLASS_MARKER.len() {
        assert_eq!(
            revolution_line_reference_inputs(&payload, 0, end, &HashSet::from([SOURCE])),
            Some(nine_scalar_axis()),
            "object end {end}"
        );
    }
    assert_eq!(
        revolution_line_reference_inputs(&payload, 0, marker - 2, &HashSet::from([SOURCE])),
        None
    );
}

#[test]
fn revolution_binds_the_profile_and_axis_of_a_ten_scalar_line_reference() {
    use crate::test_support::history::revolution_axis_reference;

    let mut payload = vec![0; 200];
    payload.extend(revolution_axis_reference(
        23,
        2,
        8,
        &TEN_SCALAR_VALUES,
        1,
        false,
    ));
    let (mut histories, mut lane) = revolution_with_payload(payload);
    lane.names.remove(0);

    let notes = enrich_history_revolution_inputs_test(&mut histories, &[lane]);

    let revolution = &histories[0].features[1];
    assert_eq!(revolution.properties.get("Profile"), Some(&"23".into()));
    assert_eq!(
        revolution.properties.get("AxisOrigin"),
        Some(&"10mm,-20mm,30mm".into())
    );
    assert_eq!(
        revolution.properties.get("AxisDirection"),
        Some(&"0,0,-1".into())
    );
    assert!(notes.is_empty(), "{notes:?}");
}

#[test]
fn revolution_line_reference_inputs_decode_profile_owner_and_placed_axis() {
    let mut payload = vec![0; 240];
    let handles = 96;
    write_source_cell(&mut payload, 64, word(1), token(0));
    payload[handles..handles + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 4..handles + 8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 12..handles + 16].copy_from_slice(&word(2).to_le_bytes());
    write_values(
        &mut payload,
        handles + 16,
        &[length(0), length(1), -length(2), length(3), 0.0, 1.0, 0.0],
    );
    payload[handles + 73..handles + 77].copy_from_slice(CLASS_MARKER);
    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(mm(1), -mm(2), mm(3)),
            Vector3::new(0.0, 1.0, 0.0)
        ))
    );

    payload[handles + 8..handles + 12].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 12..handles + 16].copy_from_slice(&[0; 4]);
    payload[handles + 16..handles + 20].copy_from_slice(&word(2).to_le_bytes());
    payload[handles + 73..handles + 77].copy_from_slice(&[0; 4]);
    // Nine values: two zero values and a scalar, then the axis line. The
    // first triple (0, 0, scalar) is not a point on the axis.
    write_values(
        &mut payload,
        handles + 20,
        &[
            0.0,
            0.0,
            length(4),
            length(1),
            -length(2),
            length(3),
            0.0,
            0.0,
            -1.0,
        ],
    );
    payload[handles + 93..handles + 97].copy_from_slice(CLASS_MARKER);
    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(mm(1), -mm(2), mm(3)),
            Vector3::new(0.0, 0.0, -1.0)
        ))
    );

    payload.fill(0);
    write_source_cell(&mut payload, 64, word(1), token(0));
    payload[handles..handles + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 4..handles + 8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 12..handles + 16].copy_from_slice(&word(2).to_le_bytes());
    // Eight values: one zero value and a scalar, then the axis line.
    write_values(
        &mut payload,
        handles + 16,
        &[
            0.0,
            length(4),
            length(1),
            -length(2),
            length(3),
            0.0,
            1.0,
            0.0,
        ],
    );
    payload[handles + 81..handles + 85].copy_from_slice(CLASS_MARKER);
    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(mm(1), -mm(2), mm(3)),
            Vector3::new(0.0, 1.0, 0.0)
        ))
    );
}

/// The u16 after the class token of the source cell is the position of the
/// axis line among the line records of the profile sketch; two cells that
/// name different positions name no line.
#[test]
fn revolution_line_reference_source_cell_names_the_axis_line() {
    let record = |line: u16| {
        let mut payload = vec![0; 240];
        let handles = 96;
        write_source_cell(&mut payload, 64, word(1), token(0));
        payload[64 + 10..64 + 12].copy_from_slice(&line.to_le_bytes());
        payload[handles..handles + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        payload[handles + 4..handles + 8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        payload[handles + 12..handles + 16].copy_from_slice(&word(2).to_le_bytes());
        write_values(
            &mut payload,
            handles + 16,
            &[length(0), length(1), -length(2), length(3), 0.0, 1.0, 0.0],
        );
        payload[handles + 73..handles + 77].copy_from_slice(CLASS_MARKER);
        payload
    };
    let read = |payload: &[u8]| {
        typed_revolution_line_reference_inputs(payload, 32, payload.len(), &HashSet::from([SOURCE]))
            .map(|reference| (reference.source, reference.line))
    };
    assert_eq!(read(&record(4)), Some((SOURCE, Some(4))));
    let mut twice = record(4);
    twice.copy_within(64..80, 40);
    twice[40 + 10..40 + 12].copy_from_slice(&6_u16.to_le_bytes());
    assert_eq!(read(&twice), Some((SOURCE, None)));
}

#[test]
fn revolution_line_reference_inputs_decode_repeated_instance_frame() {
    let mut payload = vec![0; 240];
    let handles = 96;
    write_source_cell(&mut payload, 64, word(3), token(1));
    payload[handles..handles + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 4..handles + 8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 12..handles + 16].copy_from_slice(&word(4).to_le_bytes());
    write_values(
        &mut payload,
        handles + 24,
        &[length(5), length(1), -length(2), length(3), 0.0, 0.0, 1.0],
    );
    payload[handles + 81..handles + 83].copy_from_slice(&token(2).to_le_bytes());

    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(mm(1), -mm(2), mm(3)),
            Vector3::new(0.0, 0.0, 1.0)
        ))
    );
}

#[test]
fn revolution_line_reference_inputs_decode_declared_pre_handle_address() {
    let mut payload = vec![0; 240];
    let handles = 108;
    let source = handles - 44;
    write_source_cell(&mut payload, source, word(5), token(3));
    payload[source + 16..source + 20].copy_from_slice(&1u32.to_le_bytes());
    payload[source + 20..source + 24].copy_from_slice(&1u32.to_le_bytes());
    payload[source + 28..source + 32].copy_from_slice(&word(6).to_le_bytes());
    payload[handles..handles + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    payload[handles + 4..handles + 8].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);

    // Seven values, the scalar and the axis line whose last value is zero,
    // end one zero byte before the class declaration.
    write_values(
        &mut payload,
        handles + 24,
        &[length(6), 0.0, length(7), 0.0, 0.0, -1.0, 0.0],
    );
    payload[handles + 81..handles + 85].copy_from_slice(CLASS_MARKER);
    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(0.0, mm(7), 0.0),
            Vector3::new(0.0, -1.0, 0.0)
        ))
    );
}

#[test]
fn revolution_line_reference_inputs_decode_declared_three_handle_layouts() {
    let make_payload = |versioned: bool| {
        let mut payload = vec![0; 320];
        let handles = 128;
        let source = handles - 48;
        write_source_cell(&mut payload, source, word(7), token(4));
        payload[source + 20..source + 24]
            .copy_from_slice(&(if versioned { word(8) } else { word(9) }).to_le_bytes());
        payload[source + 24..source + 28].copy_from_slice(&1u32.to_le_bytes());
        payload[source + 32..source + 36].copy_from_slice(&word(10).to_le_bytes());
        for offset in [handles, handles + 4, handles + 8] {
            payload[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        }
        let handles_end = handles + 12;
        let (frame, values, marker) = if versioned {
            payload[handles_end + 4..handles_end + 8].copy_from_slice(&word(11).to_le_bytes());
            payload[handles_end + 20..handles_end + 24].copy_from_slice(&[0xff; 4]);
            (
                handles_end + 24,
                vec![0.0, length(8), 0.0, length(9), 0.0, 0.0, 0.0, 1.0],
                handles_end + 89,
            )
        } else {
            (
                handles_end + 4,
                vec![0.0, 0.0, 0.0, length(10), 0.0, 0.0, 0.0, 0.0, 1.0],
                handles_end + 85,
            )
        };
        write_values(&mut payload, frame, &values);
        payload[marker..marker + 4].copy_from_slice(CLASS_MARKER);
        payload
    };

    assert_eq!(
        revolution_line_reference_inputs(&make_payload(true), 32, 320, &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(0.0, mm(9), 0.0),
            Vector3::new(0.0, 0.0, 1.0)
        ))
    );
    assert_eq!(
        revolution_line_reference_inputs(&make_payload(false), 32, 320, &HashSet::from([SOURCE])),
        // The record holds ten values: the class declaration follows one zero
        // byte after a tenth zero value, so the axis line is the last six.
        Some((
            SOURCE,
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0)
        ))
    );
}

#[test]
fn revolution_line_reference_inputs_decode_extended_two_handle_layouts() {
    let mut declared = vec![0; 280];
    let handles = 112;
    let source = handles - 48;
    write_source_cell(&mut declared, source, word(12), token(5));
    declared[source + 20..source + 24].copy_from_slice(&word(13).to_le_bytes());
    declared[source + 24..source + 28].copy_from_slice(&1u32.to_le_bytes());
    declared[source + 32..source + 36].copy_from_slice(&word(14).to_le_bytes());
    for offset in [handles, handles + 4] {
        declared[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    write_values(
        &mut declared,
        handles + 8,
        &[0.0, 0.0, 0.0, length(11), 0.0, 0.0, 0.0, 1.0],
    );
    declared[handles + 89..handles + 93].copy_from_slice(CLASS_MARKER);
    assert_eq!(
        revolution_line_reference_inputs(&declared, 32, declared.len(), &HashSet::from([SOURCE])),
        // Ten values end one zero byte before the class declaration: two
        // zero values follow the eight written here.
        Some((
            SOURCE,
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        ))
    );
    let mut tokened = declared.clone();
    tokened[handles + 89..handles + 91].copy_from_slice(&token(6).to_le_bytes());
    tokened[handles + 91..handles + 93].copy_from_slice(&[0x01, 0x00]);
    assert_eq!(
        revolution_line_reference_inputs(&tokened, 32, tokened.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        ))
    );

    let mut nested = vec![0; 300];
    let handles = 132;
    let source = handles - 44;
    write_source_cell(&mut nested, source, word(15), token(7));
    nested[source + 16..source + 20].copy_from_slice(&word(16).to_le_bytes());
    nested[source + 20..source + 24].copy_from_slice(&1u32.to_le_bytes());
    nested[source + 28..source + 32].copy_from_slice(&word(17).to_le_bytes());
    for offset in [handles, handles + 4] {
        nested[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    nested[handles + 12..handles + 16].copy_from_slice(&word(18).to_le_bytes());
    write_values(
        &mut nested,
        handles + 24,
        &[length(12), -length(13), -length(14), 0.0, 1.0, 0.0, 0.0],
    );
    nested[handles + 85] = word(19).to_le_bytes()[0];
    assert_eq!(
        revolution_line_reference_inputs(&nested, 32, nested.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(-mm(13), -mm(14), 0.0),
            Vector3::new(1.0, 0.0, 0.0)
        ))
    );
}

#[test]
fn revolution_line_reference_inputs_decode_declared_post_handle_address() {
    let mut payload = vec![0; 300];
    let handles = 128;
    let source = handles - 48;
    write_source_cell(&mut payload, source, word(20), token(8));
    payload[source + 20..source + 24].copy_from_slice(&1u32.to_le_bytes());
    payload[source + 24..source + 28].copy_from_slice(&1u32.to_le_bytes());
    payload[source + 32..source + 36].copy_from_slice(&word(21).to_le_bytes());
    for offset in [handles, handles + 4, handles + 8] {
        payload[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    payload[handles + 16..handles + 20].copy_from_slice(&word(22).to_le_bytes());
    write_values(
        &mut payload,
        handles + 24,
        &[0.0, 0.0, length(15), length(10), 0.0, 0.0, -1.0, 0.0, 0.0],
    );
    payload[handles + 97..handles + 101].copy_from_slice(CLASS_MARKER);

    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(mm(10), 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0)
        ))
    );
}

/// A two-handle record with the pre-handle words `0`, `1`, `1`: its scalar
/// record at handle `+16` holds `[source cell ... handles, 0, address]`
/// followed by eight or nine values and one zero byte before the next class.
fn two_handle_axis_payload(values: &[f64]) -> Vec<u8> {
    two_handle_axis_payload_padded(values, 1)
}

/// [`two_handle_axis_payload`] with `padding` zero bytes before the next class.
fn two_handle_axis_payload_padded(values: &[f64], padding: usize) -> Vec<u8> {
    let mut payload = vec![0; 320];
    let handles = 128;
    let source = handles - 48;
    write_source_cell(&mut payload, source, word(23), token(9));
    payload[source + 20..source + 24].copy_from_slice(&1u32.to_le_bytes());
    payload[source + 24..source + 28].copy_from_slice(&1u32.to_le_bytes());
    payload[source + 32..source + 36].copy_from_slice(&word(24).to_le_bytes());
    for offset in [handles, handles + 4] {
        payload[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
    }
    payload[handles + 12..handles + 16].copy_from_slice(&word(25).to_le_bytes());
    write_values(&mut payload, handles + 16, values);
    let class = handles + 16 + values.len() * 8 + padding;
    payload[class..class + 4].copy_from_slice(CLASS_MARKER);
    payload
}

#[test]
fn two_handle_axis_record_takes_nine_values_over_eight() {
    // Nine values whose last is zero also end an eight-value read in zero
    // bytes before the class declaration.
    let nine = two_handle_axis_payload(&[0.0, 0.0, length(5), 0.0, 0.0, 0.0, -1.0, 0.0, 0.0]);
    assert_eq!(
        revolution_line_reference_inputs(&nine, 32, nine.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(-1.0, 0.0, 0.0)
        ))
    );

    let eight = two_handle_axis_payload(&[0.0, length(6), 0.0, -length(7), 0.0, 0.0, 1.0, 0.0]);
    assert_eq!(
        revolution_line_reference_inputs(&eight, 32, eight.len(), &HashSet::from([SOURCE])),
        Some((
            SOURCE,
            Point3::new(0.0, -mm(7), 0.0),
            Vector3::new(0.0, 1.0, 0.0)
        ))
    );
}

#[test]
fn two_handle_eight_value_record_keeps_its_axis_before_long_zero_padding() {
    // Sixteen zero bytes after an eight-value record also end a nine-value
    // read; that read starts with a nonzero second value, so it is not the
    // record.
    let values = [0.0, length(6), 0.0, -length(7), 0.0, 0.0, 1.0, 0.0];
    let expected = Some((
        SOURCE,
        Point3::new(0.0, -mm(7), 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    ));
    let short = two_handle_axis_payload_padded(&values, 1);
    assert_eq!(
        revolution_line_reference_inputs(&short, 32, short.len(), &HashSet::from([SOURCE])),
        expected
    );
    let padded = two_handle_axis_payload_padded(&values, 16);
    assert_eq!(
        revolution_line_reference_inputs(&padded, 32, padded.len(), &HashSet::from([SOURCE])),
        expected
    );
}

#[test]
fn axis_record_direction_must_be_stored_with_unit_length() {
    let subnormal = f64::from_bits(1);
    let payload = two_handle_axis_payload(&[
        0.0,
        0.0,
        length(5),
        0.0,
        0.0,
        0.0,
        subnormal,
        0.0,
        subnormal,
    ]);
    assert_eq!(
        revolution_line_reference_inputs(&payload, 32, payload.len(), &HashSet::from([SOURCE])),
        None
    );
}

fn authored_temporary_axis(point: [f64; 3], compact: bool) -> Vec<u8> {
    let mut payload = vec![0; 360];
    payload[..4].copy_from_slice(&temporary_axis::CLASS_MARKER_VALUE);
    payload[4..6].copy_from_slice(&temporary_axis::NAME_LENGTH_VALUE.to_le_bytes());
    payload[6..21].copy_from_slice(&temporary_axis::NAME_VALUE);
    payload[223..231].copy_from_slice(&temporary_axis::HANDLES_VALUE);
    for (index, value) in [
        0.09, -0.08, 0.07, point[0], point[1], point[2], 0.0, 1.0, 0.0,
    ]
    .into_iter()
    .enumerate()
    {
        let offset = temporary_axis::AXIS_FRAME + index * 8;
        payload[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
    }
    if compact {
        payload[318..324].copy_from_slice(&[255, 254, 255, 0, 4, 0]);
    } else {
        payload[312..318].copy_from_slice(&[255, 255, 1, 0, 11, 0]);
        payload[318..329].copy_from_slice(b"AxisChild_c");
    }
    payload
}

#[test]
fn temporary_axis_reference_decodes_middle_point_and_zero_address() {
    for compact in [false, true] {
        for address in [0u32, 5000] {
            for start in [0, 40] {
                let mut record = authored_temporary_axis([0.011, -0.023, 0.037], compact);
                record[temporary_axis::VERSION..temporary_axis::VERSION + 4]
                    .copy_from_slice(&address.to_le_bytes());
                let mut payload = vec![0; start];
                payload.extend(record);
                assert_eq!(
                    temporary_axis_reference(&payload, start, payload.len()),
                    Some((Point3::new(11.0, -23.0, 37.0), Vector3::new(0.0, 1.0, 0.0)))
                );
            }
        }
    }
}

#[test]
fn temporary_axis_reference_requires_complete_exact_boundary() {
    let valid = authored_temporary_axis([0.011, -0.023, 0.037], true);
    for offset in 311..324 {
        let mut payload = valid.clone();
        payload[offset] ^= 1;
        assert_eq!(temporary_axis_reference(&payload, 0, payload.len()), None);
    }
    assert_eq!(temporary_axis_reference(&valid, 0, 323), None);
    let declared = authored_temporary_axis([0.011, -0.023, 0.037], false);
    assert_eq!(temporary_axis_reference(&declared, 0, 328), None);
    let mut empty_name = declared.clone();
    empty_name[316..318].fill(0);
    assert_eq!(
        temporary_axis_reference(&empty_name, 0, empty_name.len()),
        None
    );
    for offset in [311, 312, 313, 314, 315, 317, 318] {
        let mut payload = declared.clone();
        if offset == 318 {
            payload[offset] = b'!';
        } else {
            payload[offset] ^= 1;
        }
        assert_eq!(temporary_axis_reference(&payload, 0, payload.len()), None);
    }
}

#[test]
fn temporary_axis_reference_does_not_extend_eight_scalar_body() {
    let mut payload = authored_temporary_axis([0.011, -0.023, 0.037], true);
    payload[303..324].fill(0);
    payload[310..316].copy_from_slice(&[255, 254, 255, 0, 4, 0]);
    assert_eq!(temporary_axis_reference(&payload, 0, payload.len()), None);
}

#[test]
fn temporary_axis_reference_rejects_conflicting_records() {
    let mut payload = authored_temporary_axis([0.011, -0.023, 0.037], true);
    payload.extend(authored_temporary_axis([0.021, -0.023, 0.037], true));
    assert_eq!(temporary_axis_reference(&payload, 0, payload.len()), None);
}

#[test]
fn indexed_profile_construction_line_places_a_revolution_axis() {
    let mut payload = vec![0; 300];
    for offset in [0, 100, 200] {
        payload[offset..offset + 5].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    }
    payload[217..221].copy_from_slice(&2u32.to_le_bytes());
    payload[256..258].copy_from_slice(&0u16.to_le_bytes());
    payload[258..260].copy_from_slice(&2u16.to_le_bytes());
    payload[260..264].copy_from_slice(&[1, 0, 0, 0]);
    let marker =
        |id: &str, offset: u64, object_index: Option<u32>, coordinates_m: Option<[f64; 2]>| {
            let marker_id: String = id.into();
            let marker_parent: String = "lane".into();
            let mut constructed_marker = SketchInputEntity::new(
                marker_id,
                marker_parent,
                object_index.unwrap_or(3),
                offset,
                SketchInputKind::Point,
            );
            constructed_marker.feature_ref = Some("profile-native".into());
            constructed_marker = constructed_marker.with_test_identity(object_index, None);
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m =
                coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
            constructed_marker.links = None;
            constructed_marker
        };
    let mut lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: vec![
            marker("first", 0, Some(1), Some([0.0, 0.0195])),
            marker("relation", 50, None, None),
            marker("second", 100, Some(2), Some([0.008, 0.0195])),
            marker("axis", 200, None, None),
        ],
    };
    lane.sketch_entities[1].reclassify(SketchInputKind::Relation(SketchRelationKind::Distance));
    lane.sketch_entities[3].reclassify(SketchInputKind::LineOrCircle);
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };

    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 19.5)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        ))
    );
    assert!(matches!(
        profile_axis_source_test(&lane, "profile-native", &sketch, &[]),
        Some(AxisSource::SelectedChord(_))
    ));
    let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
    assert_eq!(
        roster_curve_endpoint_markers(&lane.native_payload, &lane.sketch_entities[3], &markers)
            .into_iter()
            .map(crate::records::SketchInputEntity::id)
            .collect::<Vec<_>>(),
        ["first", "second"]
    );

    lane.native_payload.resize(400, 0);
    lane.native_payload[200..292].fill(0);
    lane.native_payload[200..205].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.native_payload[205..213].fill(0xff);
    lane.native_payload[213..217].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    lane.native_payload[217..221].copy_from_slice(&4u32.to_le_bytes());
    lane.native_payload[223..227].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    lane.native_payload[227..229].copy_from_slice(&2u16.to_le_bytes());
    lane.native_payload[231..239]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x0c, 0x00]);
    lane.native_payload[248..256].copy_from_slice(&1.0f64.to_le_bytes());
    lane.native_payload[264..266].copy_from_slice(&0u16.to_le_bytes());
    lane.native_payload[266..268].copy_from_slice(&1u16.to_le_bytes());
    lane.native_payload[272..280].copy_from_slice(&(-1.0f64).to_le_bytes());
    lane.native_payload[292..297].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.sketch_entities[3].reclassify(SketchInputKind::Relation(SketchRelationKind::Horizontal));
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 19.5)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        ))
    );

    lane.native_payload[200..292].fill(0);
    lane.native_payload[200..205].copy_from_slice(SKETCH_MARKER);
    lane.native_payload[205..213].fill(0xff);
    lane.native_payload[213..217].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    lane.native_payload[217..221].copy_from_slice(&5u32.to_le_bytes());
    lane.native_payload[223..227].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    lane.native_payload[227..229].copy_from_slice(&2u16.to_le_bytes());
    lane.native_payload[231..239]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x0c, 0x00]);
    lane.native_payload[248..256].copy_from_slice(&1.0f64.to_le_bytes());
    lane.native_payload[256..258].copy_from_slice(&0u16.to_le_bytes());
    lane.native_payload[258..260].copy_from_slice(&1u16.to_le_bytes());
    lane.native_payload[264..272].copy_from_slice(&(-1.0f64).to_le_bytes());
    lane.native_payload[284..289].copy_from_slice(SKETCH_MARKER);
    lane.sketch_entities[3].reclassify(SketchInputKind::Relation(SketchRelationKind::Vertical));
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 19.5)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        ))
    );

    lane.native_payload[200..312].fill(0);
    lane.native_payload[200..205].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.native_payload[205..213].fill(0xff);
    lane.native_payload[213..217].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    lane.native_payload[217..221].copy_from_slice(&4u32.to_le_bytes());
    lane.native_payload[223..227].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    lane.native_payload[227..231].copy_from_slice(&[1, 0, 1, 0]);
    lane.native_payload[231..239]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    lane.native_payload[248..256].copy_from_slice(&1.0f64.to_le_bytes());
    lane.native_payload[264..266].copy_from_slice(&0u16.to_le_bytes());
    lane.native_payload[266..268].copy_from_slice(&1u16.to_le_bytes());
    lane.native_payload[268..272].copy_from_slice(&1u32.to_le_bytes());
    lane.native_payload[272..280].copy_from_slice(&(-1.0f64).to_le_bytes());
    lane.native_payload[280..284].copy_from_slice(&u32::MAX.to_le_bytes());
    lane.native_payload[284..286].copy_from_slice(&1u16.to_le_bytes());
    for offset in (286..302).step_by(4) {
        lane.native_payload[offset..offset + 4].copy_from_slice(&(-2i32).to_le_bytes());
    }
    lane.native_payload[312..317].copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.sketch_entities[3].reclassify(SketchInputKind::Relation(SketchRelationKind::Horizontal));
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 19.5)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        ))
    );

    // The sketch marks two construction lines as its axis. The second line
    // states no endpoints, so no record states which chord is the axis: the
    // axis comes from the one line and no chord states it.
    lane.sketch_entities
        .push(marker("axis-two", 200, None, Some([0.05, 0.0195])));
    lane.sketch_entities[4].reclassify(SketchInputKind::LineOrCircle);
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 19.5)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        ))
    );
    assert_eq!(
        profile_axis_source_test(&lane, "profile-native", &sketch, &[]),
        Some(AxisSource::Derived)
    );
}

#[test]
fn compact_profile_construction_role_places_a_revolution_axis() {
    let mut payload = vec![0; 300];
    for offset in [0, 100, 200] {
        payload[offset..offset + 5].copy_from_slice(LEGACY_SKETCH_MARKER);
    }
    payload[205..213].fill(0xff);
    payload[213..217].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[217..221].copy_from_slice(&0u32.to_le_bytes());
    payload[223..227].copy_from_slice(&[0x05, 0x00, 0x01, 0x00]);
    payload[227..229].copy_from_slice(&2u16.to_le_bytes());
    payload[231..239].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x0d, 0x00]);
    payload[248..256].copy_from_slice(&1.0f64.to_le_bytes());
    payload[264..266].copy_from_slice(&0u16.to_le_bytes());
    payload[266..268].copy_from_slice(&1u16.to_le_bytes());
    payload[272..280].copy_from_slice(&(-1.0f64).to_le_bytes());
    payload[292..297].copy_from_slice(LEGACY_SKETCH_MARKER);
    let marker =
        |id: &str, offset: u64, object_index: Option<u32>, coordinates_m: Option<[f64; 2]>| {
            let marker_id: String = id.into();
            let marker_parent: String = "lane".into();
            let mut constructed_marker = SketchInputEntity::new(
                marker_id,
                marker_parent,
                object_index.unwrap_or(3),
                offset,
                SketchInputKind::Point,
            );
            constructed_marker.feature_ref = Some("profile-native".into());
            constructed_marker = constructed_marker.with_test_identity(object_index, None);
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m =
                coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
            constructed_marker.links = None;
            constructed_marker
        };
    let mut lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: vec![
            marker("first", 0, Some(1), Some([0.0, 0.0195])),
            marker("second", 100, Some(2), Some([0.008, 0.0195])),
            marker("axis", 200, None, None),
        ],
    };
    lane.sketch_entities[2].reclassify(SketchInputKind::LineOrCircle);
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };

    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 19.5)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        ))
    );
    lane.sketch_entities[0].reclassify(SketchInputKind::Arc);
    assert!(profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]).is_some());
}

#[test]
fn bounded_profile_chords_place_implicit_revolution_axes() {
    let curve = 300;
    let mut payload = vec![0; curve + 180];
    payload[curve..curve + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    payload[curve + 5..curve + 13].fill(0xff);
    payload[curve + 13..curve + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    payload[curve + 17..curve + 21].copy_from_slice(&2u32.to_le_bytes());
    payload[curve + 23..curve + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[curve + 27..curve + 29].copy_from_slice(&1u16.to_le_bytes());
    payload[curve + 31..curve + 39]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[curve + 48..curve + 56].copy_from_slice(&1.0f64.to_le_bytes());
    payload[curve + 56..curve + 58].copy_from_slice(&0u16.to_le_bytes());
    payload[curve + 58..curve + 60].copy_from_slice(&1u16.to_le_bytes());
    payload[curve + 84..curve + 84 + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    let marker =
        |id: &str, offset: u64, object_index: Option<u32>, coordinates_m: Option<[f64; 2]>| {
            let marker_id: String = id.into();
            let marker_parent: String = "lane".into();
            let mut constructed_marker = SketchInputEntity::new(
                marker_id,
                marker_parent,
                object_index.unwrap_or(4),
                offset,
                SketchInputKind::Point,
            );
            constructed_marker.feature_ref = Some("profile-native".into());
            constructed_marker = constructed_marker.with_test_identity(object_index, None);
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m =
                coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
            constructed_marker.links = None;
            constructed_marker
        };
    let mut lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: vec![
            marker("first", 0, Some(1), Some([0.0, 0.0])),
            marker("second", 100, Some(2), Some([0.0, 0.02])),
            marker("profile-point", 200, Some(3), Some([-0.01, 0.01])),
            marker(
                "axis-chord",
                cadmpeg_core::decode::u64_from_index(curve),
                None,
                None,
            ),
        ],
    };
    lane.sketch_entities[3].reclassify(SketchInputKind::Arc);
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };

    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap()
        ))
    );

    lane.sketch_entities.push(marker(
        "opposite-profile-point",
        250,
        Some(4),
        Some([0.01, 0.01]),
    ));
    let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
    assert!(!bounded_profile_axis_endpoints(
        "profile-native",
        &markers,
        &HashSet::from(["profile-point", "opposite-profile-point"]),
        [&lane.sketch_entities[0], &lane.sketch_entities[1]],
    ));
    lane.sketch_entities[4] =
        lane.sketch_entities[4].with_test_identity(None, lane.sketch_entities[4].local_id());
    let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
    assert!(bounded_profile_axis_endpoints(
        "profile-native",
        &markers,
        &HashSet::from(["profile-point", "opposite-profile-point"]),
        [&lane.sketch_entities[0], &lane.sketch_entities[1]],
    ));
    lane.sketch_entities.pop();

    lane.sketch_entities[2].reclassify(SketchInputKind::LineOrCircle);
    assert!(profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]).is_some());

    lane.sketch_entities[2].reclassify(SketchInputKind::Point);
    lane.sketch_entities[2].coordinates_m = cadmpeg_ir::units::FiniteVector::new([-0.01, 0.01]);

    lane.native_payload[curve + 56..curve + 60].fill(0);
    lane.native_payload[curve + 64..curve + 66].copy_from_slice(&0u16.to_le_bytes());
    lane.native_payload[curve + 66..curve + 68].copy_from_slice(&1u16.to_le_bytes());
    lane.native_payload[curve + 68..curve + 72].copy_from_slice(&[1, 0, 0, 0]);
    lane.native_payload[curve + 72..curve + 80].copy_from_slice(&(-1.0f64).to_le_bytes());
    lane.native_payload[curve + 84..curve + 92].fill(0);
    lane.native_payload[curve + 92..curve + 92 + SKETCH_MARKER.len()]
        .copy_from_slice(SKETCH_MARKER);
    assert!(profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]).is_some());

    lane.native_payload[curve..curve + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.native_payload[curve + 17..curve + 21].copy_from_slice(&0u32.to_le_bytes());
    lane.native_payload[curve + 56..curve + 58].copy_from_slice(&0u16.to_le_bytes());
    lane.native_payload[curve + 58..curve + 60].copy_from_slice(&1u16.to_le_bytes());
    lane.native_payload[curve + 60..curve + 64].copy_from_slice(&1u32.to_le_bytes());
    lane.native_payload[curve + 64..curve + 80].fill(0);
    let detail = curve + 84;
    lane.native_payload[detail..detail + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.native_payload[detail + 5..detail + 13]
        .copy_from_slice(&[0xff, 0xff, 0xff, 0xff, 0x04, 0x00, 0xff, 0xff]);
    lane.native_payload[detail + 13..detail + 17].copy_from_slice(&[0x00, 0x00, 0x80, 0xbf]);
    lane.native_payload[detail + 23..detail + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    lane.native_payload[detail + 27..detail + 29].copy_from_slice(&2u16.to_le_bytes());
    lane.native_payload[detail + 31..detail + 39]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x0c, 0x00]);
    lane.native_payload[detail + 48..detail + 56].copy_from_slice(&1.0f64.to_le_bytes());
    lane.native_payload[detail + 64..detail + 72].copy_from_slice(&(-1.0f64).to_le_bytes());
    lane.native_payload[detail + 72..detail + 80].copy_from_slice(&0.0f64.to_le_bytes());
    assert_eq!(
        compact_bounded_curve_tangent(&lane.native_payload, curve),
        Some([-1.0, 0.0])
    );
    assert!(profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]).is_some());

    lane.native_payload[curve..curve + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    lane.native_payload[detail..detail + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
    assert!(profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]).is_some());

    lane.native_payload[curve..curve + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.native_payload[detail..detail + LEGACY_EXTENDED_SKETCH_MARKER.len()]
        .copy_from_slice(LEGACY_EXTENDED_SKETCH_MARKER);
    lane.native_payload[curve + 17..curve + 21].copy_from_slice(&2u32.to_le_bytes());
    assert!(profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]).is_some());

    lane.native_payload[curve + 17..curve + 21].copy_from_slice(&1u32.to_le_bytes());
    lane.sketch_entities[0].coordinates_m = cadmpeg_ir::units::FiniteVector::new([-0.01, 0.0]);
    lane.sketch_entities[1].coordinates_m = cadmpeg_ir::units::FiniteVector::new([-0.01, 0.02]);
    lane.sketch_entities[2].reclassify(SketchInputKind::LineOrCircle);
    lane.sketch_entities
        .push(marker("axis-start", 450, None, Some([0.0, 0.0])));
    lane.sketch_entities
        .push(marker("axis-end", 460, None, Some([0.0, 0.02])));
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap()
        ))
    );

    lane.sketch_entities.truncate(4);
    lane.sketch_entities[0].coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.0, 0.0]);
    lane.sketch_entities[1].coordinates_m = cadmpeg_ir::units::FiniteVector::new([-0.01, 0.01]);
    lane.sketch_entities
        .push(marker("selected-axis-end", 50, None, Some([0.0, 0.02])));
    lane.native_payload[126..130].copy_from_slice(&1u32.to_le_bytes());
    lane.native_payload[curve + 58..curve + 60].copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap()
        ))
    );

    lane.native_payload[76..80].copy_from_slice(&1u32.to_le_bytes());
    lane.native_payload[curve + 56..curve + 58].copy_from_slice(&2u16.to_le_bytes());
    lane.native_payload[curve + 58..curve + 60].copy_from_slice(&3u16.to_le_bytes());
    assert_eq!(
        profile_roster_construction_axis_test(&lane, "profile-native", &sketch, &[]),
        Some((
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::NonzeroVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap()
        ))
    );
}

#[test]
fn generated_revolution_axis_requires_multiple_coaxial_surfaces() {
    let cylinder = |id: &str, origin: Point3| Surface {
        id: SurfaceId::mint(format!("test:model:entity#{id}")).expect("identity grammar"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                origin,
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                5.0,
            )
            .unwrap(),
        )),
        source_object: None,
    };
    let first = cylinder("first", Point3::new(0.0, 0.0, 0.0));
    let second = cylinder("second", Point3::new(10.0, 0.0, 0.0));

    assert_eq!(
        common_generated_surface_axis(std::slice::from_ref(&first)),
        None
    );
    assert_eq!(
        common_generated_surface_axis(&[first.clone(), second]),
        Some(AxisValue {
            origin: cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
            direction: UnitVector3::X_AXIS,
        })
    );
    assert_eq!(
        common_generated_surface_axis(&[first, cylinder("offset", Point3::new(0.0, 1.0, 0.0)),]),
        None
    );
}

#[test]
fn omitted_origin_and_principal_axes_use_unique_maximum_incidence_support_lines() {
    let mut payload = vec![0; 700];
    let curve = |payload: &mut [u8], offset: usize, start: u16, end: u16| {
        payload[offset..offset + SKETCH_MARKER.len()].copy_from_slice(SKETCH_MARKER);
        payload[offset + 5..offset + 13].fill(0xff);
        payload[offset + 13..offset + 17].copy_from_slice(&[0, 0, 0x80, 0xbf]);
        payload[offset + 23..offset + 27].copy_from_slice(&[4, 0, 2, 0]);
        payload[offset + 27..offset + 29].copy_from_slice(&1u16.to_le_bytes());
        payload[offset + 31..offset + 39].copy_from_slice(&[0, 0, 0x80, 0xbf, 0, 0, 4, 0]);
        payload[offset + 48..offset + 56].copy_from_slice(&1.0f64.to_le_bytes());
        payload[offset + 56..offset + 58].copy_from_slice(&start.to_le_bytes());
        payload[offset + 58..offset + 60].copy_from_slice(&end.to_le_bytes());
        payload[offset + 60..offset + 64].copy_from_slice(&1u32.to_le_bytes());
    };
    curve(&mut payload, 400, 0, 1);
    curve(&mut payload, 484, 1, 2);
    curve(&mut payload, 568, 2, 0);
    let marker = |id: &str, offset, object_index, coordinates_m: Option<[f64; 2]>| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker = SketchInputEntity::new(
            marker_id,
            marker_parent,
            u32::try_from(offset).unwrap(),
            offset,
            SketchInputKind::Point,
        );
        constructed_marker.feature_ref = Some("profile-native".into());
        constructed_marker = constructed_marker.with_test_identity(object_index, None);
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m =
            coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
        constructed_marker.links = None;
        constructed_marker
    };
    let mut entities = vec![
        marker("vertical-near", 0, Some(1), Some([0.0, 0.01])),
        marker("vertical-far", 100, Some(2), Some([0.0, 0.02])),
        marker("tangent", 200, Some(3), Some([-0.01, 0.01])),
        marker("origin", 300, Some(4), Some([0.0, 0.0])),
        marker("curve-a", 400, None, None),
        marker("curve-b", 484, None, None),
        marker("curve-c", 568, None, None),
    ];
    for entity in &mut entities[4..] {
        entity.reclassify(SketchInputKind::LineOrCircle);
    }
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: entities,
    };
    let markers = lane.sketch_entities.iter().collect::<Vec<_>>();
    assert_eq!(
        profile_roster_origin_axis_endpoints(&lane, "profile-native", &markers),
        Some([[0.0, 0.0], [0.0, 0.01]])
    );
    assert_eq!(
        profile_roster_principal_axis_endpoints(&lane, "profile-native", &markers),
        Some([[0.0, 0.0], [0.0, 1.0]])
    );
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(0.0, 0.0, -1.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };
    assert_eq!(
        profile_axis_source_test(&lane, "profile-native", &sketch, &[]),
        Some(AxisSource::Derived)
    );
}

#[test]
fn revolution_consumes_the_preceding_profile_object() {
    let feature = |id: &str, source: &str, class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("test feature source id")),
        ordinal: 0,
        name: id.to_string(),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let mut histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("profile", "23", "moProfileFeature_c"),
            feature("revolution", "28", "moRevolution_c"),
            feature("cut-profile", "29", "moProfileFeature_c"),
            feature("cut", "30", "moRevCut_c"),
        ],
    }];
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: vec![0; 256].into(),
        classes: Vec::new(),
        names: vec![
            FeatureInputName {
                id: "profile-name".into(),
                parent: "lane".into(),
                ordinal: 0,
                offset: 100,
                object_id: ObjectId::from_value(23),
                value: "profile".into(),
            },
            FeatureInputName {
                id: "revolution-name".into(),
                parent: "lane".into(),
                ordinal: 1,
                offset: 200,
                object_id: ObjectId::from_value(28),
                value: "revolution".into(),
            },
            FeatureInputName {
                id: "cut-profile-name".into(),
                parent: "lane".into(),
                ordinal: 2,
                offset: 220,
                object_id: ObjectId::from_value(29),
                value: "cut-profile".into(),
            },
            FeatureInputName {
                id: "cut-name".into(),
                parent: "lane".into(),
                ordinal: 3,
                offset: 240,
                object_id: ObjectId::from_value(30),
                value: "cut".into(),
            },
        ],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };

    enrich_history_revolution_inputs_test(&mut histories, std::slice::from_ref(&lane));

    assert_eq!(
        histories[0].features[1].properties.get("Profile"),
        Some(&"23".into())
    );
    assert_eq!(
        histories[0].features[3].properties.get("Profile"),
        Some(&"29".into())
    );

    for feature in &mut histories[0].features {
        feature.source_id = None;
        feature.properties.clear();
    }
    enrich_history_revolution_inputs_test(&mut histories, &[lane]);
    assert_eq!(
        histories[0].features[1].properties.get("Profile"),
        Some(&"23".into())
    );
    assert_eq!(
        histories[0].features[3].properties.get("Profile"),
        Some(&"29".into())
    );
}

/// A profile object and a revolution object whose interval holds, at each
/// handle offset, an `moLineRef_w` record without a source cell: two handle
/// words, 24 zero bytes and a tail stating `point` (metres) and `direction`,
/// with its zero byte before a class declaration.
fn revolution_with_tail_records(
    records: &[(usize, [f64; 3], [f64; 3])],
) -> ([FeatureHistory; 1], FeatureInputLane) {
    let mut payload = vec![0; 640];
    for &(handles, point, direction) in records {
        for offset in [handles, handles + 4] {
            payload[offset..offset + 4].copy_from_slice(&[0xc7, 0xcf, 0xff, 0xff]);
        }
        let tail = handles + 8 + 24;
        let values = std::iter::once(length(8))
            .chain(point)
            .chain(direction)
            .collect::<Vec<_>>();
        write_values(&mut payload, tail, &values);
        payload[tail + 57..tail + 61].copy_from_slice(CLASS_MARKER);
    }
    revolution_with_payload(payload)
}

/// A profile object named at lane offset 100 and a revolution object named
/// at offset 200, whose interval runs to the end of `payload`.
fn revolution_with_payload(payload: Vec<u8>) -> ([FeatureHistory; 1], FeatureInputLane) {
    let feature = |id: &str, source: &str, class: &str| Feature {
        id: id.into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: Some(FeatureSource::try_from(source).expect("test feature source id")),
        ordinal: 0,
        name: id.to_string(),
        kind: String::new(),
        input_class: Some(class.into()),
        suppressed: false,
        parameters: BTreeMap::default(),
        dimension_properties: BTreeMap::default(),
        properties: BTreeMap::default(),
        text: None,
        content: Vec::new(),
    };
    let histories = [FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::default(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![
            feature("profile", "23", "moProfileFeature_c"),
            feature("revolution", "28", "moRevolution_c"),
        ],
    }];
    let name = |id: &str, ordinal, offset, source| FeatureInputName {
        id: format!("{id}-name"),
        parent: "lane".into(),
        ordinal,
        offset,
        object_id: ObjectId::from_value(source),
        value: id.into(),
    };
    let lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: payload.into(),
        classes: Vec::new(),
        names: vec![name("profile", 0, 100, 23), name("revolution", 1, 200, 28)],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    (histories, lane)
}

#[test]
fn revolution_takes_the_axis_from_the_tail_of_an_unread_line_reference_record() {
    let (mut histories, lane) =
        revolution_with_tail_records(&[(300, [0.0, length(9), 0.0], [0.0, 0.0, -1.0])]);

    let notes = enrich_history_revolution_inputs_test(&mut histories, &[lane]);

    let revolution = &histories[0].features[1];
    assert_eq!(
        revolution.properties.get("AxisOrigin"),
        Some(&format!("0mm,{}mm,0mm", mm(9)))
    );
    assert_eq!(
        revolution.properties.get("AxisDirection"),
        Some(&"0,0,-1".into())
    );
    let [note] = notes.as_slice() else {
        panic!("one note: {notes:?}");
    };
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::FeatureRevolveAxisRecordPrefixUnread.kind()
    );
    assert!(note
        .message
        .starts_with("1 revolution(s) take their axis from the tail"));
    assert!(note.message.ends_with("DI-86): revolution."));
}

#[test]
fn unread_line_reference_records_with_different_tails_give_no_axis() {
    let (mut histories, lane) = revolution_with_tail_records(&[
        (300, [0.0, length(9), 0.0], [0.0, 0.0, -1.0]),
        (420, [0.0, length(9), 0.0], [0.0, 1.0, 0.0]),
    ]);

    let notes = enrich_history_revolution_inputs_test(&mut histories, &[lane]);

    let revolution = &histories[0].features[1];
    assert_eq!(revolution.properties.get("AxisOrigin"), None);
    assert_eq!(revolution.properties.get("AxisDirection"), None);
    let [note] = notes.as_slice() else {
        panic!("one note: {notes:?}");
    };
    assert_eq!(
        note.code,
        crate::loss::SldprtLossCode::FeatureRevolveAxisRecordPrefixUnread.kind()
    );
    assert!(note
        .message
        .starts_with("1 revolution(s) hold `moLineRef_w` records"));
    assert!(note.message.ends_with("DI-86): revolution."));
}

#[test]
fn temporary_axis_handles_are_not_read_as_a_line_reference_tail() {
    let mut declaration = vec![0; 340];
    declaration[..4].copy_from_slice(&temporary_axis::CLASS_MARKER_VALUE);
    declaration[4..6].copy_from_slice(&temporary_axis::NAME_LENGTH_VALUE.to_le_bytes());
    declaration[6..21].copy_from_slice(&temporary_axis::NAME_VALUE);
    declaration[temporary_axis::HANDLES..temporary_axis::HANDLES + 8]
        .copy_from_slice(&temporary_axis::HANDLES_VALUE);
    write_values(
        &mut declaration,
        temporary_axis::AXIS_FRAME,
        &[
            0.0,
            0.0,
            length(12),
            length(13),
            0.0,
            -length(14),
            0.0,
            1.0,
            0.0,
        ],
    );
    declaration[312..316].copy_from_slice(CLASS_MARKER);
    declaration[316..318].copy_from_slice(&11u16.to_le_bytes());
    declaration[318..329].copy_from_slice(b"AxisChild_c");
    let mut payload = vec![0; 240];
    payload.extend(declaration);
    let (mut histories, lane) = revolution_with_payload(payload);

    let notes = enrich_history_revolution_inputs_test(&mut histories, &[lane]);

    let revolution = &histories[0].features[1];
    assert_eq!(
        revolution.properties.get("AxisOrigin"),
        Some(&format!("{}mm,0mm,{}mm", mm(13), -mm(14)))
    );
    assert_eq!(
        revolution.properties.get("AxisDirection"),
        Some(&"0,1,0".into())
    );
    assert!(notes.is_empty(), "{notes:?}");
}

/// [`revolution_with_tail_records`] of one tail axis along `direction`, with
/// a turn block whose reverse byte is `reverse` at lane offset 220.
fn revolution_turning(
    direction: [f64; 3],
    reverse: Option<u8>,
) -> ([FeatureHistory; 1], FeatureInputLane) {
    let (histories, mut lane) =
        revolution_with_tail_records(&[(300, [0.0, length(9), 0.0], direction)]);
    if let Some(reverse) = reverse {
        let mut payload = lane.native_payload.to_vec();
        let mut block = vec![0, 0, reverse, 0, 0, 0, 0, 0, 0, 0x52, 0x80, 0, 0];
        block.extend(3u32.to_le_bytes());
        block.extend(1u32.to_le_bytes());
        block.extend(CLASS_MARKER);
        payload[220..220 + block.len()].copy_from_slice(&block);
        lane.native_payload = payload.into();
    }
    (histories, lane)
}

#[test]
fn the_reverse_byte_turns_the_stored_axis_direction() {
    for (reverse, direction, sense) in [
        (Some(0), "0,0,-1", Some("Stored")),
        (Some(1), "0,0,1", Some("Reversed")),
        (None, "0,0,-1", None),
    ] {
        let (mut histories, lane) = revolution_turning([0.0, 0.0, -1.0], reverse);
        enrich_history_revolution_inputs_test(&mut histories, &[lane]);
        let revolution = &histories[0].features[1];
        assert_eq!(
            revolution
                .properties
                .get("AxisDirection")
                .map(String::as_str),
            Some(direction)
        );
        assert_eq!(
            revolution.properties.get("TurnSense").map(String::as_str),
            sense
        );
    }
}

#[test]
fn lanes_that_disagree_on_the_turn_state_no_sense() {
    let (mut histories, stored) = revolution_turning([0.0, 0.0, -1.0], Some(0));
    let (_, mut reversed) = revolution_turning([0.0, 0.0, -1.0], Some(1));
    reversed.id = "lane-2".into();
    enrich_history_revolution_inputs_test(&mut histories, &[stored, reversed]);
    let revolution = &histories[0].features[1];
    assert_eq!(
        revolution
            .properties
            .get("AxisDirection")
            .map(String::as_str),
        Some("0,0,-1")
    );
    assert_eq!(revolution.properties.get("TurnSense"), None);
}

#[test]
fn inherited_revolution_axis_keeps_its_turn_sense() {
    use super::{RevolutionInput, TurnSense};
    let axis = AxisValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        direction: UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
    };
    for sense in [None, Some(TurnSense::Stored), Some(TurnSense::Reversed)] {
        let base = RevolutionInput {
            profile: Some(8),
            axis: Some(axis.clone()),
            sense,
            ..Default::default()
        };
        let mut own = RevolutionInput::default();
        own.inherit(&base);
        assert_eq!(own.profile, Some(8));
        assert_eq!(own.sense, sense);
        assert_eq!(own.turned_axis(), base.turned_axis());
        let mut explicit = RevolutionInput {
            profile: Some(9),
            axis: Some(axis.clone()),
            sense: Some(TurnSense::Stored),
            ..Default::default()
        };
        explicit.inherit(&base);
        assert_eq!(explicit.profile, Some(9));
        assert_eq!(explicit.sense, Some(TurnSense::Stored));
        assert_eq!(explicit.turned_axis(), Some(axis.clone()));
    }
}

#[test]
fn circular_axis_tail_accepts_only_boolean_flags_before_an_object() {
    for (flag, padding) in [0, 1, 2]
        .into_iter()
        .flat_map(|flag| [0, 8, 24].map(|padding| (flag, padding)))
    {
        let mut payload = Vec::new();
        for _ in 0..3 {
            payload.extend([0xc7, 0xcf, 0xff, 0xff]);
        }
        payload.extend([0; 8]);
        for value in [1.0_f64, 1.0, 2.0, 3.0, 0.0, 0.0, 1.0] {
            payload.extend(value.to_le_bytes());
        }
        payload.extend([0, flag]);
        payload.extend(std::iter::repeat_n(0, padding));
        payload.extend(0x8001_u16.to_le_bytes());
        let axes = super::circular_pattern_axes(&payload, 0, payload.len(), None);
        if flag <= 1 {
            assert_eq!(axes.len(), 1);
            assert_eq!(
                axes[0].origin,
                FinitePoint3::new(Point3::new(1000.0, 2000.0, 3000.0)).unwrap()
            );
            assert_eq!(axes[0].direction, UnitVector3::Z_AXIS);
        } else {
            assert!(axes.is_empty());
        }
        assert!(super::line_reference_tail_axes(&payload, 0, payload.len(), None).is_empty());
    }
}
