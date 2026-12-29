// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::math::{Point3, Vector3};

fn point(x: f64, y: f64, z: f64) -> CurveShape {
    CurveShape::Point(Point3::new(x, y, z))
}

#[test]
fn point_on_curve_agreement_tests_the_bounded_interval() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("ctx");
    let agrees = |p: CurveShape, c: &CurveShape, tol: f64| {
        point_on_curve_agrees(&ctx, &p, c, tol).expect("check")
    };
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
    assert!(!agrees(point(-10.0, 0.0, 0.0), &arc, tolerance));
    assert!(agrees(point(10.0, 0.0, 0.0), &arc, tolerance));
    assert!(agrees(point(0.0, 10.0, 0.0), &arc, tolerance));
    assert!(agrees(
        point(
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            10.0 * std::f64::consts::FRAC_1_SQRT_2,
            0.0
        ),
        &arc,
        tolerance
    ));
    assert!(!agrees(point(11.0, 0.0, 0.0), &arc, tolerance));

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
    assert!(!agrees(point(-10.0, 0.0, 0.0), &ellipse, tolerance));
    assert!(agrees(point(10.0, 0.0, 0.0), &ellipse, tolerance));
    assert!(agrees(point(0.0, 5.0, 0.0), &ellipse, tolerance));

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
    assert!(!agrees(
        point(100.0 * beyond.cos(), 10.0 * beyond.sin(), 0.0),
        &flat,
        tolerance
    ));
    let before = -5e-7_f64;
    assert!(agrees(
        point(100.0 * before.cos(), 10.0 * before.sin(), 0.0),
        &flat,
        tolerance
    ));
    let earlier = -2e-6_f64;
    assert!(!agrees(
        point(100.0 * earlier.cos(), 10.0 * earlier.sin(), 0.0),
        &flat,
        tolerance
    ));
}

#[test]
fn a_point_near_the_minor_vertex_is_measured_by_its_distance_to_the_ellipse() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("ctx");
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
            point_on_curve_agrees(&ctx, &point(0.0, height, 0.0), &flat, 1e-4).expect("check"),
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

fn spatial_header(ordinal: u32) -> crate::pmdc::PmDcContentHeader {
    crate::pmdc::PmDcContentHeader {
        header_value: 0,
        header_id: 1,
        next: crate::pmdc::PmDcReference::from_packed(0),
        flags: 0,
        flags_extension: None,
        context: crate::pmdc::PmDcReference::from_packed(0),
        source_index: ordinal,
        stamps: Vec::new(),
    }
}

#[test]
fn duplicate_member_keys_are_refused_as_ambiguous() {
    use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
    use crate::record_identity::{Located, RecordTypeId};
    use crate::sketch::spatial::{ArcPayload, Inventory, Payload, ARC_TYPE, TYPE};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::ids::IdentityKey;
    use cadmpeg_ir::scalar::FiniteReal;

    let token = IdentityKey::encode_segment("seg");
    let finite = |v: f64| FiniteReal::new(v).expect("finite");
    let make_arc = |token: &IdentityKey, radius: f64| {
        Located::new(
            ArcPayload {
                save_version_major: 20,
                header: spatial_header(10),
                entity_flags: 0,
                values: Vec::new(),
                points: PmDcReferenceList::new(2, Some(PmDcListMetadata::U32([0, 0])), Vec::new())
                    .expect("points"),
                center: [finite(0.0), finite(0.0), finite(0.0)],
                normal: [finite(0.0), finite(0.0), finite(1.0)],
                direction: [finite(1.0), finite(0.0), finite(0.0)],
                radius: finite(radius),
                start: finite(0.0),
                end: finite(std::f64::consts::FRAC_PI_2),
                center_point: PmDcReference::from_packed(0),
            },
            RecordTypeId::from_bytes(ARC_TYPE),
            token.clone(),
            10,
        )
    };
    let record = Located::new(
        Payload {
            save_version_major: 20,
            header: spatial_header(1),
            state: 0,
            count_value: 1,
            entities: PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([1, 0])),
                vec![PmDcReference::from_packed(0x8000_0000 | 11)],
            )
            .expect("entities"),
            values: [0; 2],
            lower: [finite(0.0); 3],
            upper: [finite(10.0); 3],
        },
        RecordTypeId::from_bytes(TYPE),
        token.clone(),
        1,
    );
    let spatial = Inventory {
        records: vec![record.clone()],
        arcs: vec![make_arc(&token, 1.0), make_arc(&token, 2.0)],
        ..Inventory::default()
    };
    let owner = crate::record_identity::history_feature_id(&record.identity).expect("owner");
    let mut ir = crate::test_support::root_part_ir();
    ir.design
        .features
        .push(cadmpeg_ir::design::feature::Feature::new(
            owner.clone(),
            cadmpeg_ir::design::feature::FeatureDefinition::new(
                cadmpeg_ir::design::feature::FeatureOperation::unresolved(
                    cadmpeg_ir::design::feature::OperationFamily::Sketch,
                ),
            ),
        ));
    let node = crate::feature::node::Node {
        id: owner,
        record: record.id(),
        ordinal: 0,
        name: Some("S3D".into()),
        suppressed: None,
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: crate::feature::node::NodeKind::Sketch,
    };
    let ops = crate::feature::operation::Operations::new();
    let nodes = crate::feature::node::Nodes {
        nodes: std::slice::from_ref(&node),
        operations: &ops,
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("ctx");
    let mut losses = Vec::new();
    project(
        &ctx,
        &mut ir,
        &spatial,
        &crate::feature::FeatureInventory::default(),
        nodes,
        &mut losses,
    )
    .expect("project");
    assert!(
        ir.design.spatial_sketch_entities.is_empty(),
        "duplicate arc ordinal must not be emitted: {:?}",
        ir.design.spatial_sketch_entities
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code.local_code() == InventorLossCode::SketchSpatialMemberNative.code()));
}

#[test]
fn point_on_curve_constraint_matches_nurbs_interior() {
    use crate::feature::{PmDcFeaturePropertyKind, PmDcFeaturePropertyPayload};
    use crate::pmdc::{PmDcListMetadata, PmDcReference, PmDcReferenceList};
    use crate::record_identity::{Located, RecordTypeId};
    use crate::sketch::spatial::{
        ConstraintKind, ConstraintPayload, Inventory, Payload, SplinePayload, POINT_ON_CURVE_TYPE,
        POINT_TYPE, SPLINE_TYPE, TYPE,
    };
    use crate::sketch::stored_curve::StoredCurve;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::ids::IdentityKey;
    use cadmpeg_ir::scalar::FiniteReal;

    let token = IdentityKey::encode_segment("seg");
    let finite = |v: f64| FiniteReal::new(v).expect("finite");
    let work_point = |token: &IdentityKey, ordinal: u32, xyz: [f64; 3]| {
        Located::new(
            PmDcFeaturePropertyPayload {
                save_version_major: 20,
                header: spatial_header(ordinal),
                kind: PmDcFeaturePropertyKind::WorkPoint {
                    entity_flags: 0,
                    values: Vec::new(),
                    origin: xyz.map(finite),
                    references: [
                        PmDcReferenceList::new(2, Some(PmDcListMetadata::U32([0, 0])), Vec::new())
                            .expect("r0"),
                        PmDcReferenceList::new(2, Some(PmDcListMetadata::U32([0, 0])), Vec::new())
                            .expect("r1"),
                    ],
                },
            },
            RecordTypeId::from_bytes(POINT_TYPE),
            token.clone(),
            ordinal,
        )
    };
    let spline = Located::new(
        SplinePayload {
            save_version_major: 20,
            header: spatial_header(20),
            entity_flags: 0,
            values: Vec::new(),
            points: PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([2, 0])),
                vec![
                    PmDcReference::from_packed(0x8000_0000 | 11),
                    PmDcReference::from_packed(0x8000_0000 | 12),
                ],
            )
            .expect("pts"),
            state: 0,
            curve: StoredCurve {
                form: 0,
                degree: 2,
                tolerance: finite(1e-6),
                knot_value: 6,
                knots: [0.0, 0.0, 0.0, 1.0, 1.0, 1.0].map(finite).to_vec(),
                weight_value: 0,
                weights: Vec::new(),
                pole_value: 3,
                poles: [[0.0, 0.0, 0.0], [1.0, 2.0, 0.0], [2.0, 0.0, 0.0]]
                    .map(|p| p.map(finite))
                    .to_vec(),
                pole_tolerance: finite(1e-6),
                values: [1, 1],
                interval: [finite(0.0), finite(1.0)],
                terminal_value: finite(0.0),
            },
            tail_len: 0,
            tail_sha256: cadmpeg_ir::hash::sha256_hex(&[]),
        },
        RecordTypeId::from_bytes(SPLINE_TYPE),
        token.clone(),
        20,
    );
    let constraint = Located::new(
        ConstraintPayload {
            save_version_major: 20,
            header: spatial_header(30),
            state: -1,
            middle: PmDcReference::from_packed(0),
            entities: PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([2, 0])),
                vec![
                    PmDcReference::from_packed(0x8000_0000 | 13),
                    PmDcReference::from_packed(0x8000_0000 | 21),
                ],
            )
            .expect("entities"),
            tag: 0,
            sketch: PmDcReference::from_packed(0x8000_0002),
            lists: [
                PmDcReferenceList::new(6, None, Vec::new()).expect("l0"),
                PmDcReferenceList::new(6, None, Vec::new()).expect("l1"),
            ],
            tail: None,
            kind: ConstraintKind::PointOnCurve,
        },
        RecordTypeId::from_bytes(POINT_ON_CURVE_TYPE),
        token.clone(),
        30,
    );
    let record = Located::new(
        Payload {
            save_version_major: 20,
            header: spatial_header(1),
            state: 0,
            count_value: 5,
            entities: PmDcReferenceList::new(
                2,
                Some(PmDcListMetadata::U32([5, 0])),
                [11, 12, 13, 21, 31]
                    .map(|v| PmDcReference::from_packed(0x8000_0000 | v))
                    .to_vec(),
            )
            .expect("entities"),
            values: [0; 2],
            lower: [finite(0.0); 3],
            upper: [finite(2.0); 3],
        },
        RecordTypeId::from_bytes(TYPE),
        token.clone(),
        1,
    );
    let features = crate::feature::FeatureInventory {
        properties: vec![
            work_point(&token, 10, [0.0, 0.0, 0.0]),
            work_point(&token, 11, [2.0, 0.0, 0.0]),
            // Midpoint at t = 0.5 for quadratic Bezier (0,0,0), (1,2,0), (2,0,0) is (1,1,0).
            work_point(&token, 12, [1.0, 1.0, 0.0]),
        ],
        ..crate::feature::FeatureInventory::default()
    };
    let spatial = Inventory {
        records: vec![record.clone()],
        splines: vec![spline],
        constraints: vec![constraint],
        ..Inventory::default()
    };
    let owner = crate::record_identity::history_feature_id(&record.identity).expect("owner");
    let mut ir = crate::test_support::root_part_ir();
    ir.design
        .features
        .push(cadmpeg_ir::design::feature::Feature::new(
            owner.clone(),
            cadmpeg_ir::design::feature::FeatureDefinition::new(
                cadmpeg_ir::design::feature::FeatureOperation::unresolved(
                    cadmpeg_ir::design::feature::OperationFamily::Sketch,
                ),
            ),
        ));
    let node = crate::feature::node::Node {
        id: owner,
        record: record.id(),
        ordinal: 0,
        name: Some("S3D".into()),
        suppressed: None,
        placed: true,
        below_end: false,
        flat_pattern: false,
        holder: crate::feature::history::WorkGeometryHolder::User,
        inputs: Vec::new(),
        shown: None,
        kind: crate::feature::node::NodeKind::Sketch,
    };
    let ops = crate::feature::operation::Operations::new();
    let nodes = crate::feature::node::Nodes {
        nodes: std::slice::from_ref(&node),
        operations: &ops,
    };
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("ctx");
    let mut losses = Vec::new();
    project(&ctx, &mut ir, &spatial, &features, nodes, &mut losses).expect("project");
    assert_eq!(ir.design.spatial_sketch_constraints.len(), 1);
    assert!(matches!(
        ir.design.spatial_sketch_constraints[0].relation,
        SketchRelation::Coincident { .. }
    ));
    assert!(
        !losses.iter().any(|loss| loss.code.local_code()
            == InventorLossCode::SketchSpatialConstraintCurveUnevaluated.code()),
        "unexpected unevaluated spline loss: {losses:?}"
    );
}
