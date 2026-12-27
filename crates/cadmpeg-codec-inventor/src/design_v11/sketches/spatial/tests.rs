// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::math::{Point3, Vector3};

fn point(x: f64, y: f64, z: f64) -> CurveShape {
    CurveShape::Point(Point3::new(x, y, z))
}

#[test]
fn point_on_curve_agreement_tests_the_bounded_interval() {
    let tolerance = 1e-5;
    let arc = CurveShape::Arc {
        center: Point3::new(0.0, 0.0, 0.0),
        normal: Vector3::new(0.0, 0.0, 1.0),
        reference: Vector3::new(1.0, 0.0, 0.0),
        radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 10.0, 0.0),
    };
    assert!(!point_on_curve_agrees(
        &point(-10.0, 0.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 10.0, 0.0),
        &arc,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            0.0
        ),
        &arc,
        tolerance
    ));
    assert!(!point_on_curve_agrees(
        &point(11.0, 0.0, 0.0),
        &arc,
        tolerance
    ));

    let ellipse = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 10.0,
        minor_radius: 5.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 5.0, 0.0),
    };
    assert!(!point_on_curve_agrees(
        &point(-10.0, 0.0, 0.0),
        &ellipse,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(10.0, 0.0, 0.0),
        &ellipse,
        tolerance
    ));
    assert!(point_on_curve_agrees(
        &point(0.0, 5.0, 0.0),
        &ellipse,
        tolerance
    ));

    let flat = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 100.0,
        minor_radius: 10.0,
        start: 0.0,
        end: std::f64::consts::FRAC_PI_2,
        start_point: Point3::new(100.0, 0.0, 0.0),
        end_point: Point3::new(0.0, 10.0, 0.0),
    };
    let beyond = std::f64::consts::FRAC_PI_2 + 5e-7;
    assert!(!point_on_curve_agrees(
        &point(100.0 * beyond.cos(), 10.0 * beyond.sin(), 0.0),
        &flat,
        tolerance
    ));
    let before = -5e-7_f64;
    assert!(point_on_curve_agrees(
        &point(100.0 * before.cos(), 10.0 * before.sin(), 0.0),
        &flat,
        tolerance
    ));
    let earlier = -2e-6_f64;
    assert!(!point_on_curve_agrees(
        &point(100.0 * earlier.cos(), 10.0 * earlier.sin(), 0.0),
        &flat,
        tolerance
    ));
}

#[test]
fn a_point_near_the_minor_vertex_is_measured_by_its_distance_to_the_ellipse() {
    let flat = CurveShape::Ellipse {
        center: Point3::new(0.0, 0.0, 0.0),
        major_direction: Vector3::new(1.0, 0.0, 0.0),
        minor_direction: Vector3::new(0.0, 1.0, 0.0),
        major_radius: 10.0,
        minor_radius: 1.0,
        start: 0.0,
        end: std::f64::consts::PI,
        start_point: Point3::new(10.0, 0.0, 0.0),
        end_point: Point3::new(-10.0, 0.0, 0.0),
    };
    for (height, agrees) in [(1.000_05, true), (0.999_95, true), (1.000_2, false)] {
        assert_eq!(
            point_on_curve_agrees(&point(0.0, height, 0.0), &flat, 1e-4),
            agrees,
            "{height}"
        );
    }
}

#[test]
fn center_point_relation_binds_center_role_and_refuses_mismatch() {
    use crate::pmdc::{PmDcContentHeader, PmDcListMetadata, PmDcReference, PmDcReferenceList};
    use crate::record_identity::{Located, RecordTypeId};
    use crate::sketch::spatial::{ConstraintKind, ConstraintPayload, CENTER_POINT_TYPE};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::design::ids::SpatialSketchId;
    use cadmpeg_ir::ids::IdentityKey;

    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("ctx");
    let sketch_id =
        SpatialSketchId::mint("inventor:design:spatial-sketch#seg-1".to_owned()).expect("sketch");
    let token_key = IdentityKey::encode_segment("seg");
    let make_constraint = |ordinal: u32, pt_ord: u32, arc_ord: u32| {
        Located::new(
            ConstraintPayload {
                save_version_major: 20,
                header: PmDcContentHeader {
                    header_value: 0,
                    header_id: 1,
                    next: PmDcReference::from_packed(0),
                    flags: 0,
                    flags_extension: None,
                    context: PmDcReference::from_packed(0),
                    source_index: ordinal,
                    stamps: Vec::new(),
                },
                state: -1,
                middle: PmDcReference::from_packed(0),
                entities: PmDcReferenceList::new(
                    2,
                    Some(PmDcListMetadata::U32([2, 0])),
                    vec![
                        PmDcReference::from_packed(0x8000_0000 | (pt_ord + 1)),
                        PmDcReference::from_packed(0x8000_0000 | (arc_ord + 1)),
                    ],
                )
                .expect("entities"),
                tag: 0,
                sketch: PmDcReference::from_packed(0x8000_0002),
                lists: [
                    PmDcReferenceList::new(6, None, Vec::new()).expect("empty list"),
                    PmDcReferenceList::new(6, None, Vec::new()).expect("empty list"),
                ],
                tail: None,
                kind: ConstraintKind::CenterPoint,
            },
            RecordTypeId::from_bytes(CENTER_POINT_TYPE),
            token_key.clone(),
            ordinal,
        )
    };

    let mut transferred = TransferredSketch {
        token: "seg",
        sketch: sketch_id,
        entities: Vec::new(),
        entity_ids: HashMap::new(),
        curves: HashMap::new(),
        pending_roles: Vec::new(),
        pending_constraints: Vec::new(),
    };
    let pt_id = mint_entity_id("seg", 10).expect("pt");
    let bad_pt_id = mint_entity_id("seg", 11).expect("bad pt");
    let arc_id = mint_entity_id("seg", 12).expect("arc");
    transferred.push_member(
        &("seg".to_owned(), 10),
        pt_id.clone(),
        point(1.0, 2.0, 3.0),
        SpatialCurve::Point(FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("pt")),
        None,
    );
    transferred.push_member(
        &("seg".to_owned(), 11),
        bad_pt_id.clone(),
        point(9.0, 2.0, 3.0),
        SpatialCurve::Point(FinitePoint3::new(Point3::new(9.0, 2.0, 3.0)).expect("bad pt")),
        None,
    );
    transferred.push_member(
        &("seg".to_owned(), 12),
        arc_id.clone(),
        CurveShape::Arc {
            center: Point3::new(1.0, 2.0, 3.0),
            normal: Vector3::new(0.0, 0.0, 1.0),
            reference: Vector3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            start: 0.0,
            end: std::f64::consts::FRAC_PI_2,
            start_point: Point3::new(6.0, 2.0, 3.0),
            end_point: Point3::new(1.0, 7.0, 3.0),
        },
        SpatialCurve::Point(FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).expect("dummy")),
        None,
    );

    let good = make_constraint(20, 10, 12);
    let bad = make_constraint(21, 11, 12);
    transferred.pending_constraints.push(&good);
    transferred.pending_constraints.push(&bad);

    let mut constraints = Vec::new();
    let mut counts = NativeCounts::default();
    emit_relations(&ctx, &mut constraints, &mut transferred, 1e-5, &mut counts).expect("emit");
    assert!(constraints.is_empty());
    assert_eq!(counts.relations, 1);
    let pt_entity = transferred
        .entities
        .iter()
        .find(|e| e.id == pt_id)
        .expect("pt entity");
    assert_eq!(
        pt_entity.roles,
        vec![EntityRole {
            of: arc_id,
            role: DefiningRole::Center,
        }]
    );
    let bad_entity = transferred
        .entities
        .iter()
        .find(|e| e.id == bad_pt_id)
        .expect("bad pt entity");
    assert!(bad_entity.roles.is_empty());
}
