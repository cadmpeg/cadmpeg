// SPDX-License-Identifier: Apache-2.0
//! The closed loops of curves that share end records.

use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::UnitVector2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use super::super::build_profiles;
use super::{finite_point, test_entity, test_line};

#[test]
fn lines_sharing_one_endpoint_form_one_component_and_no_profile() {
    const LINES: u32 = 1 << 14;
    let lines = (0..LINES)
        .map(|ordinal| {
            let mut line = test_entity(
                ordinal,
                PlanarCurve::Line {
                    start: finite_point(0.0, 0.0),
                    end: finite_point(1.0, f64::from(ordinal)),
                },
            );
            line.endpoint_refs = vec!["hub".to_owned(), format!("tip-{ordinal}")];
            line
        })
        .collect::<Vec<_>>();
    let entities = lines.iter().collect::<Vec<_>>();
    assert!(build_profiles(&entities).is_empty());
}

fn loops_of(curves: &[(PlanarCurve, [&str; 2])]) -> Vec<Vec<(usize, bool)>> {
    let entities = (0_u32..)
        .zip(curves)
        .map(|(ordinal, (curve, ends))| {
            let mut entity = test_entity(ordinal, curve.clone());
            entity.endpoint_refs = ends.map(str::to_owned).to_vec();
            entity
        })
        .collect::<Vec<_>>();
    build_profiles(&entities.iter().collect::<Vec<_>>())
        .iter()
        .map(|profile| {
            profile
                .iter()
                .map(|usage| {
                    let at = entities.iter().position(|entity| entity.id == usage.entity);
                    (at.expect("a curve of the sketch"), usage.reversed)
                })
                .collect()
        })
        .collect()
}

fn test_ellipse_arc() -> PlanarCurve {
    PlanarCurve::Ellipse {
        center: finite_point(0.0, 0.0),
        major: UnitVector2::new([1.0, 0.0]).expect("axis"),
        radii: [2.0, 1.0].map(|radius| PositiveLength::new(radius).expect("radius")),
        range: Some([0.0, std::f64::consts::PI].map(|angle| Angle::new(angle).expect("angle"))),
    }
}

fn test_open_spline() -> PlanarCurve {
    let poles = [(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)];
    PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            poles.map(|(u, v)| Point2::new(u, v)).to_vec(),
            None,
            false,
        )
        .expect("spline"),
    )
}

#[test]
fn an_ellipse_piece_or_a_spline_and_its_chord_form_a_profile_loop() {
    for bent in [test_ellipse_arc(), test_open_spline()] {
        assert_eq!(
            loops_of(&[(test_line(), ["a", "b"]), (bent, ["a", "b"])]),
            [[(0, false), (1, true)]]
        );
    }
    assert!(loops_of(&[(test_line(), ["a", "b"]), (test_line(), ["b", "a"])]).is_empty());
}

#[test]
fn a_curve_with_a_free_end_leaves_the_loop_that_it_hangs_on() {
    let square = [["a", "b"], ["c", "b"], ["c", "d"], ["d", "a"], ["a", "x"]];
    assert_eq!(
        loops_of(&square.map(|ends| (test_line(), ends))),
        [[(0, false), (1, true), (2, false), (3, false)]]
    );
    let seg = |a: (f64, f64), b: (f64, f64)| PlanarCurve::Line {
        start: finite_point(a.0, a.1),
        end: finite_point(b.0, b.1),
    };
    let divided = [
        (seg((0.0, 0.0), (1.0, 0.0)), ["a", "b"]),
        (seg((1.0, 0.0), (1.0, 1.0)), ["b", "c"]),
        (seg((1.0, 1.0), (0.0, 1.0)), ["c", "d"]),
        (seg((0.0, 1.0), (0.0, 0.0)), ["d", "a"]),
        (seg((0.0, 0.0), (1.0, 1.0)), ["a", "c"]),
    ];
    assert!(loops_of(&divided).is_empty());
}

#[test]
fn coincident_curves_with_distinct_point_records_close_into_a_profile() {
    let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 5.0), (0.0, 5.0)];
    let entities = corners
        .iter()
        .enumerate()
        .map(|(i, &a)| {
            let b = corners[(i + 1) % 4];
            let mut line = test_entity(
                u32::try_from(i).expect("corner index"),
                PlanarCurve::Line {
                    start: finite_point(a.0, a.1),
                    end: finite_point(b.0, b.1),
                },
            );
            line.endpoint_refs = vec![format!("s{i}"), format!("e{i}")];
            line
        })
        .collect::<Vec<_>>();
    let profiles = build_profiles(&entities.iter().collect::<Vec<_>>());
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].len(), 4);
}

#[test]
fn mixed_ref_joined_and_coincident_loops_are_both_returned() {
    let square = |base_ordinal: u32, offset_x: f64, distinct_refs: bool| {
        let corners = [
            (offset_x, 0.0),
            (offset_x + 10.0, 0.0),
            (offset_x + 10.0, 5.0),
            (offset_x, 5.0),
        ];
        corners
            .iter()
            .enumerate()
            .map(|(i, &a)| {
                let b = corners[(i + 1) % 4];
                let mut line = test_entity(
                    base_ordinal + u32::try_from(i).expect("corner index"),
                    PlanarCurve::Line {
                        start: finite_point(a.0, a.1),
                        end: finite_point(b.0, b.1),
                    },
                );
                line.endpoint_refs = if distinct_refs {
                    vec![format!("ds{i}"), format!("de{i}")]
                } else {
                    vec![format!("r{i}"), format!("r{}", (i + 1) % 4)]
                };
                line
            })
            .collect::<Vec<_>>()
    };
    let mut entities = square(0, 0.0, false);
    entities.extend(square(10, 20.0, true));
    let profiles = build_profiles(&entities.iter().collect::<Vec<_>>());
    assert_eq!(profiles.len(), 2);
    assert!(profiles.iter().all(|profile| profile.len() == 4));
}

#[test]
fn placement_axes_keeps_main_angle_limit_with_shared_parallel_helper() {
    use crate::compact_matrix::CompactMatrix;
    use crate::feature::tests::{reference, test_header};
    use crate::pmdc::PmDcReferenceList;
    use crate::record_identity::{Located, RecordTypeId};
    use crate::sketch::{
        placement_axes, PmDcDirectionPayload, PmDcSketchPayload, PmDcTransformPayload,
    };
    use cadmpeg_ir::native::bytes::NativeBytes;
    use cadmpeg_ir::scalar::FiniteReal;
    use std::collections::HashMap;
    let sketch = Located::new(
        PmDcSketchPayload {
            save_version_major: 22,
            header: test_header(),
            state: 0,
            count_value: 0,
            entities: PmDcReferenceList::new(8, None, Vec::new()).expect("empty entity list"),
            transform: reference(1),
            direction: reference(2),
            values: [0; 2],
            auxiliary: None,
        },
        RecordTypeId::from_bytes(crate::sketch::SKETCH_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        0,
    );
    let identity = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let transform = Located::new(
        PmDcTransformPayload {
            save_version_major: 22,
            header: test_header(),
            prefix_present: false,
            matrix: CompactMatrix::try_from_rows(0, 0, identity).expect("identity matrix"),
        },
        RecordTypeId::from_bytes(NativeBytes::new([0; 16]).into_inner()),
        cadmpeg_ir::identity_key!("segment"),
        0,
    );
    let mut transforms = HashMap::new();
    transforms.insert(("segment", 0), Some(&transform));
    for (angle, admitted) in [(1.0e-5_f64, true), (2.0e-5_f64, false)] {
        let direction = Located::new(
            PmDcDirectionPayload {
                save_version_major: 22,
                header: test_header(),
                entity_flags: 0,
                parameter: FiniteReal::ZERO,
                extension: None,
                direction: [
                    FiniteReal::new(angle.sin()).expect("sin"),
                    FiniteReal::ZERO,
                    FiniteReal::new(angle.cos()).expect("cos"),
                ],
            },
            RecordTypeId::from_bytes(NativeBytes::new([0; 16]).into_inner()),
            cadmpeg_ir::identity_key!("segment"),
            1,
        );
        let mut directions = HashMap::new();
        directions.insert(("segment", 1), Some(&direction));
        assert_eq!(
            placement_axes(&sketch, &transforms, &directions).is_some(),
            admitted,
            "angle {angle}"
        );
    }
}

#[test]
fn placement_axes_rejects_scaled_transform() {
    use crate::compact_matrix::CompactMatrix;
    use crate::feature::tests::{reference, test_header};
    use crate::pmdc::PmDcReferenceList;
    use crate::record_identity::{Located, RecordTypeId};
    use crate::sketch::{
        placement_axes, PmDcDirectionPayload, PmDcSketchPayload, PmDcTransformPayload,
    };
    use cadmpeg_ir::native::bytes::NativeBytes;
    use cadmpeg_ir::scalar::FiniteReal;
    use std::collections::HashMap;
    let sketch = Located::new(
        PmDcSketchPayload {
            save_version_major: 22,
            header: test_header(),
            state: 0,
            count_value: 0,
            entities: PmDcReferenceList::new(8, None, Vec::new()).expect("empty entity list"),
            transform: reference(1),
            direction: reference(2),
            values: [0; 2],
            auxiliary: None,
        },
        RecordTypeId::from_bytes(crate::sketch::SKETCH_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        0,
    );
    let scaled = [
        [2.0, 0.0, 0.0, 0.0],
        [0.0, 2.0, 0.0, 0.0],
        [0.0, 0.0, 2.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let transform = Located::new(
        PmDcTransformPayload {
            save_version_major: 22,
            header: test_header(),
            prefix_present: false,
            matrix: CompactMatrix::try_from_rows(0, 0, scaled).expect("scaled matrix"),
        },
        RecordTypeId::from_bytes(NativeBytes::new([0; 16]).into_inner()),
        cadmpeg_ir::identity_key!("segment"),
        0,
    );
    let direction = Located::new(
        PmDcDirectionPayload {
            save_version_major: 22,
            header: test_header(),
            entity_flags: 0,
            parameter: FiniteReal::ZERO,
            extension: None,
            direction: [FiniteReal::ZERO, FiniteReal::ZERO, FiniteReal::ONE],
        },
        RecordTypeId::from_bytes(NativeBytes::new([0; 16]).into_inner()),
        cadmpeg_ir::identity_key!("segment"),
        1,
    );
    let mut transforms = HashMap::new();
    transforms.insert(("segment", 0), Some(&transform));
    let mut directions = HashMap::new();
    directions.insert(("segment", 1), Some(&direction));
    assert!(placement_axes(&sketch, &transforms, &directions).is_none());
}

#[test]
fn build_profiles_joins_host_and_placed_block_curves_by_coordinates() {
    let mut arc = test_entity(
        0,
        PlanarCurve::Circle {
            center: finite_point(5.0, 0.0),
            radius: PositiveLength::new(5.0).expect("radius"),
            range: Some([
                Angle::new(0.0).expect("start"),
                Angle::new(std::f64::consts::PI).expect("end"),
            ]),
        },
    );
    arc.endpoint_refs = vec!["block:0".to_owned(), "block:1".to_owned()];
    let mut line = test_entity(
        1,
        PlanarCurve::Line {
            start: finite_point(0.0, 0.0),
            end: finite_point(10.0, 0.0),
        },
    );
    line.endpoint_refs = vec!["host:0".to_owned(), "host:1".to_owned()];
    let profiles = build_profiles(&[&arc, &line]);
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].len(), 2);
}
