// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::attach::feature_projection::block_placement;
use crate::native::attach::feature_projection::sphere_body_projection;
use crate::native::attach::feature_projection::FeatureProjectionIndex;
use crate::native::attach::feature_projection::ProjectionArenas;
use crate::native::attach::feature_projection::{label_definition, LabelSources};
use crate::native::attach::projects_neutral_feature;
use crate::native::attach::BodyId;
use crate::native::attach::CadIr;
use crate::native::attach::{
    boolean_operation_definition, offset_store_trim_body_definition, sew_body_definition,
    trim_body_definition,
};
use crate::native::features::FeatureBooleanKind;
use crate::native::operation::{
    Block, BlockSize, BodyOperand, DatumKind, Definition, Hole, HoleChamfer, HoleExtent, HoleHead,
    Sphere,
};
use crate::native::segments::BooleanOffsetStoreResolution;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

fn resolved_body(object: u32, body: &str) -> (String, BodyId) {
    (
        format!("nx:om-body-object#{object}"),
        BodyId::mint(body).expect("identity grammar"),
    )
}

fn combine(kind: FeatureBooleanKind, target: BodyOperand, tools: BodyOperand) -> Definition {
    Definition::Combine {
        kind,
        target,
        tools,
    }
}

fn trim(target: BodyOperand, tools: BodyOperand) -> Definition {
    Definition::TrimBody { target, tools }
}

fn hole(label: &str, payload_strings: &[&str]) -> Hole {
    let sources = LabelSources {
        payload_strings,
        ..LabelSources::default()
    };
    match label_definition(label, sources) {
        Definition::Hole(hole) => hole,
        other => panic!("{label} is no hole: {other:?}"),
    }
}

fn unread_hole(head: HoleHead) -> Hole {
    Hole {
        head,
        near_chamfer: None,
        far_chamfer: None,
        diameter: None,
        extent: None,
        positions: Vec::new(),
        resolved: None,
    }
}

fn native() -> Definition {
    Definition::Native {
        parameters: BTreeMap::new(),
    }
}

#[test]
fn nx_boolean_keeps_body_namespace_proofs_atomic() {
    use cadmpeg_ir::ids::BodyId;

    let operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#mixed-namespaces".to_string(),
        operation_label: "operation#mixed-namespaces".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Subtract,
        target: crate::test_support::native_references::boolean_reference(94, 0),
        tools: vec![crate::test_support::native_references::boolean_reference(
            122, 1,
        )],
        source_offset: 0,
    };
    let body = BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar");
    let blocks = BTreeMap::from([(122, "nx:om-data-blocks-3:block#122".to_string())]);

    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::from([(94, 94)]),
            &BooleanOffsetStoreResolution::Complete(blocks.clone()),
            &BTreeMap::from([(94, vec![body])]),
        ),
        combine(
            FeatureBooleanKind::Subtract,
            BodyOperand::Native("nx:om-object-index#94".to_string()),
            BodyOperand::Native("nx:om-object-indices#122".to_string()),
        )
    );
    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::from([(94, 94), (122, 122)]),
            &BooleanOffsetStoreResolution::Unresolved,
            &BTreeMap::from([(
                94,
                vec![BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar")]
            )]),
        ),
        combine(
            FeatureBooleanKind::Subtract,
            BodyOperand::Native("nx:om-object-index#94".to_string()),
            BodyOperand::Native("nx:om-object-indices#122".to_string()),
        )
    );

    let colliding_blocks = BTreeMap::from([
        (94, "nx:om-data-blocks-3:block#94".to_string()),
        (122, "nx:om-data-blocks-3:block#122".to_string()),
    ]);
    assert_eq!(
        boolean_operation_definition(
            &operation,
            &BTreeMap::from([(94, 94)]),
            &BooleanOffsetStoreResolution::Complete(colliding_blocks.clone()),
            &BTreeMap::from([(
                94,
                vec![BodyId::mint("nx:s18:body#3".to_string()).expect("identity grammar")]
            )]),
        ),
        combine(
            FeatureBooleanKind::Subtract,
            BodyOperand::local(
                vec!["nx:om-data-blocks-3:block#94".to_string()],
                "nx:om-object-index#94".to_string(),
            ),
            BodyOperand::local(
                vec!["nx:om-data-blocks-3:block#122".to_string()],
                "nx:om-object-indices#122".to_string(),
            ),
        )
    );

    let mixed_store_blocks = BTreeMap::from([
        (401, "nx:om-data-blocks-3:block#401".to_string()),
        (402, "nx:om-data-blocks-4:block#402".to_string()),
        (403, "nx:om-data-blocks-4:block#403".to_string()),
    ]);
    let mixed_store_operation = crate::native::features::FeatureBooleanOperation {
        id: "boolean#mixed-stores".to_string(),
        operation_label: "operation#mixed-stores".to_string(),
        kind: crate::native::features::FeatureBooleanKind::Unite,
        target: crate::test_support::native_references::boolean_reference(401, 0),
        tools: vec![
            crate::test_support::native_references::boolean_reference(402, 1),
            crate::test_support::native_references::boolean_reference(403, 2),
        ],
        source_offset: 0,
    };
    assert_eq!(
        boolean_operation_definition(
            &mixed_store_operation,
            &BTreeMap::new(),
            &BooleanOffsetStoreResolution::Complete(mixed_store_blocks.clone()),
            &BTreeMap::new(),
        ),
        combine(
            FeatureBooleanKind::Unite,
            BodyOperand::Native("nx:om-object-index#401".to_string()),
            BodyOperand::Native("nx:om-object-indices#402,403".to_string()),
        )
    );
}

#[test]
fn nx_sew_projects_ordered_body_operands_without_inventing_tolerance() {
    use cadmpeg_ir::ids::BodyId;

    let operand = |ordinal, object_index| crate::native::features::FeatureOperationBodyOperand {
        id: format!("operand#{ordinal}"),
        operation_label: "operation#0".to_string(),
        body_object_index: 10,
        body_reference_ordinal: 0,
        ordinal,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(
                object_index,
                &[u8::try_from(object_index).expect("fixture value fits u8")],
            )
            .unwrap(),
            offset: u64::from(ordinal),
        },
        operand_data_block: None,
        segment_body_bindings: vec![format!("binding#{ordinal}")],
    };
    let operands = [operand(0, 20), operand(1, 30)];
    let references = operands.iter().collect::<Vec<_>>();
    let roots = BTreeMap::from([(10, 10), (20, 20), (30, 30)]);

    assert_eq!(
        sew_body_definition(Some(10), &[], &references, &roots, &BTreeMap::new(),),
        Some(Definition::Sew {
            bodies: BodyOperand::local(
                vec![
                    "nx:om-body-object#10".to_string(),
                    "nx:om-body-object#20".to_string(),
                    "nx:om-body-object#30".to_string(),
                ],
                "nx:om-object-indices#10,20,30".to_string(),
            )
        })
    );
    assert!(matches!(
    sew_body_definition(
            Some(736),
            &[],
            &references,
            &roots,
            &BTreeMap::new(),
        ),
     Some(Definition::Sew { bodies: BodyOperand::Local { bodies, .. } }) if bodies == [
            "nx:om-body-object#736",
            "nx:om-body-object#20",
            "nx:om-body-object#30",
        ]));
    let resolved = BTreeMap::from([
        (
            10,
            vec![BodyId::mint("test:model:entity#target".to_string()).expect("identity grammar")],
        ),
        (
            20,
            vec![
                BodyId::mint("test:model:entity#first-tool".to_string()).expect("identity grammar")
            ],
        ),
        (
            30,
            vec![BodyId::mint("test:model:entity#second-tool".to_string())
                .expect("identity grammar")],
        ),
    ]);
    assert_eq!(
        sew_body_definition(Some(10), &[], &references, &roots, &resolved,),
        Some(Definition::Sew {
            bodies: BodyOperand::resolved(
                vec![
                    resolved_body(10, "test:model:entity#target"),
                    resolved_body(20, "test:model:entity#first-tool"),
                    resolved_body(30, "test:model:entity#second-tool")
                ],
                "nx:om-object-indices#10,20,30".to_string()
            )
        })
    );
    assert_eq!(
        sew_body_definition(Some(10), &[], &[], &roots, &BTreeMap::new(),),
        None
    );

    let alias_roots = BTreeMap::from([(10, 10), (20, 20), (30, 20)]);
    assert_eq!(
        sew_body_definition(Some(10), &[], &references, &alias_roots, &BTreeMap::new(),),
        Some(Definition::Sew {
            bodies: BodyOperand::local(
                vec![
                    "nx:om-body-object#10".to_string(),
                    "nx:om-body-object#20".to_string(),
                ],
                "nx:om-object-indices#10,20,30".to_string(),
            )
        })
    );

    let offset_operand = |ordinal: u32, object_index: u32, data_block: &str| {
        crate::native::features::FeatureOperationBodyOperand {
            id: format!("offset-operand#{ordinal}"),
            operation_label: "operation#0".to_string(),
            body_object_index: 72,
            body_reference_ordinal: 0,
            ordinal,
            operand: crate::om::compact::LocatedCompactIndex {
                atom: crate::om::compact::CompactIndexAtom::from_wire(
                    object_index,
                    &[u8::try_from(object_index).expect("fixture value fits u8")],
                )
                .unwrap(),
                offset: u64::from(ordinal),
            },
            operand_data_block: Some(data_block.to_string()),
            segment_body_bindings: Vec::new(),
        }
    };
    let offset_operands = [
        offset_operand(0, 71, "nx:om-data-blocks-4:block#71"),
        offset_operand(1, 70, "nx:om-data-blocks-4:block#70"),
    ];
    let offset_references = offset_operands.iter().collect::<Vec<_>>();
    assert_eq!(
        sew_body_definition(
            None,
            &[(72, "nx:om-data-blocks-4:block#72".to_string())],
            &offset_references,
            &BTreeMap::new(),
            &BTreeMap::new(),
        ),
        Some(Definition::Sew {
            bodies: BodyOperand::local(
                vec![
                    "nx:om-data-blocks-4:block#72".to_string(),
                    "nx:om-data-blocks-4:block#71".to_string(),
                    "nx:om-data-blocks-4:block#70".to_string(),
                ],
                "nx:om-object-indices#72,71,70".to_string(),
            )
        })
    );
    let mut mixed_operands = offset_operands.clone();
    mixed_operands[1].operand_data_block = None;
    mixed_operands[1].segment_body_bindings = vec!["segment-binding".to_string()];
    let mixed_references = mixed_operands.iter().collect::<Vec<_>>();
    assert_eq!(
        sew_body_definition(
            None,
            &[(72, "nx:om-data-blocks-4:block#72".to_string())],
            &mixed_references,
            &BTreeMap::new(),
            &BTreeMap::new(),
        ),
        Some(Definition::Sew {
            bodies: BodyOperand::Native("nx:om-object-indices#72,71,70".to_string())
        })
    );
}

#[test]
fn nx_trim_body_retains_exact_input_store_target_and_tools() {
    let body = (114, "nx:om-data-blocks-2:block#114".to_string());
    let operand = crate::native::features::FeatureOperationBodyOperand {
        id: "operand#0".to_string(),
        operation_label: "operation#0".to_string(),
        body_object_index: 114,
        body_reference_ordinal: 0,
        ordinal: 0,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(113, &[113]).unwrap(),
            offset: 0,
        },
        operand_data_block: Some("nx:om-data-blocks-2:block#113".to_string()),
        segment_body_bindings: Vec::new(),
    };
    assert_eq!(
        offset_store_trim_body_definition(std::slice::from_ref(&body), &[&operand],),
        Some(trim(
            BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#114".to_string()],
                "nx:om-object-index#114".to_string(),
            ),
            BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#113".to_string()],
                "nx:om-object-indices#113".to_string(),
            ),
        ))
    );
    assert!(offset_store_trim_body_definition(&[], &[&operand]).is_none());
    assert!(offset_store_trim_body_definition(&[body.clone(), body], &[&operand],).is_none());
    assert_eq!(
        offset_store_trim_body_definition(
            std::slice::from_ref(&(114, "nx:om-data-blocks-2:block#114".to_string())),
            &[],
        ),
        Some(trim(
            BodyOperand::local(
                vec!["nx:om-data-blocks-2:block#114".to_string()],
                "nx:om-object-index#114".to_string(),
            ),
            BodyOperand::Unread,
        ))
    );
}

#[test]
fn nx_trim_body_projects_distinct_target_and_ordered_tools() {
    use cadmpeg_ir::ids::BodyId;

    let operands = [crate::native::features::FeatureOperationBodyOperand {
        id: "operand#0".to_string(),
        operation_label: "operation#0".to_string(),
        body_object_index: 10,
        body_reference_ordinal: 0,
        ordinal: 0,
        operand: crate::om::compact::LocatedCompactIndex {
            atom: crate::om::compact::CompactIndexAtom::from_wire(20, &[20]).unwrap(),
            offset: 0,
        },
        operand_data_block: None,
        segment_body_bindings: vec!["binding#0".to_string()],
    }];
    let references = operands.iter().collect::<Vec<_>>();
    let roots = BTreeMap::from([(10, 10), (20, 20)]);

    assert_eq!(
        trim_body_definition(10, &references, &roots, &BTreeMap::new()),
        trim(
            BodyOperand::local(
                vec!["nx:om-body-object#10".to_string()],
                "nx:om-object-index#10".to_string(),
            ),
            BodyOperand::local(
                vec!["nx:om-body-object#20".to_string()],
                "nx:om-object-indices#20".to_string(),
            ),
        )
    );
    let resolved = BTreeMap::from([
        (
            10,
            vec![BodyId::mint("test:model:entity#target".to_string()).expect("identity grammar")],
        ),
        (
            20,
            vec![BodyId::mint("test:model:entity#tool".to_string()).expect("identity grammar")],
        ),
    ]);
    assert_eq!(
        trim_body_definition(10, &references, &roots, &resolved),
        trim(
            BodyOperand::resolved(
                vec![resolved_body(10, "test:model:entity#target")],
                "nx:om-object-index#10".to_string()
            ),
            BodyOperand::resolved(
                vec![resolved_body(20, "test:model:entity#tool")],
                "nx:om-object-indices#20".to_string()
            ),
        )
    );
    assert_eq!(
        trim_body_definition(10, &[], &roots, &BTreeMap::new()),
        trim(
            BodyOperand::local(
                vec!["nx:om-body-object#10".to_string()],
                "nx:om-object-index#10".to_string(),
            ),
            BodyOperand::Unread,
        )
    );

    let same_body = BTreeMap::from([(10, 10), (20, 10)]);
    assert_eq!(
        trim_body_definition(10, &references, &same_body, &BTreeMap::new(),),
        trim(
            BodyOperand::Native("nx:om-object-index#10".to_string()),
            BodyOperand::Native("nx:om-object-indices#20".to_string())
        )
    );

    let mut mixed_operand = operands[0].clone();
    mixed_operand.operand_data_block = Some("nx:om-data-blocks-2:block#20".to_string());
    mixed_operand.segment_body_bindings.clear();
    let mixed_references = vec![&mixed_operand];
    assert_eq!(
        trim_body_definition(10, &mixed_references, &roots, &BTreeMap::new(),),
        trim(
            BodyOperand::Native("nx:om-object-index#10".to_string()),
            BodyOperand::Native("nx:om-object-indices#20".to_string())
        )
    );
}

#[test]
fn nx_named_operation_families_preserve_unresolved_semantics() {
    let simple = |template| hole("SIMPLE HOLE", &[template]);
    assert_eq!(
        simple("Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer"),
        Hole {
            near_chamfer: Some(HoleChamfer::Unread),
            far_chamfer: Some(HoleChamfer::Unread),
            extent: Some(HoleExtent::Through),
            ..unread_hole(HoleHead::Plain)
        }
    );
    assert_eq!(simple("unrelated"), unread_hole(HoleHead::Plain));
    assert_eq!(
        hole("CBORE_HOLE", &["Hole_GeneralHole_Counterbored_Through"]),
        Hole {
            extent: Some(HoleExtent::Through),
            ..unread_hole(HoleHead::Counterbore(None))
        }
    );
    assert_eq!(
        simple("Hole_GeneralHole_Simple_Blind"),
        unread_hole(HoleHead::Plain)
    );
    assert_eq!(
        hole("CSUNK_HOLE", &["Hole_GeneralHole_Countersunk_Through"]),
        Hole {
            extent: Some(HoleExtent::Through),
            ..unread_hole(HoleHead::Countersink)
        }
    );
    for competing in [
        "Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer",
        "Hole_Unknown",
    ] {
        assert_eq!(
            hole(
                "SIMPLE HOLE",
                &[
                    "Hole_GeneralHole_Simple_Through_StartChamfer_EndChamfer",
                    competing,
                ],
            ),
            unread_hole(HoleHead::Plain)
        );
    }
    assert_eq!(
        labeled("DATUM_PLANE"),
        Definition::Datum(DatumKind::Plane(None))
    );
    assert_eq!(
        labeled("EXTRACT_DATUM_PLANE"),
        Definition::Datum(DatumKind::Plane(None))
    );
    assert_eq!(
        labeled("DATUM_CSYS"),
        Definition::Datum(DatumKind::CoordinateSystem(None))
    );
    assert_eq!(
        labeled("BLEND"),
        Definition::EdgeBlend(crate::native::operation::EdgeBlend::default())
    );
    assert_eq!(labeled("MASTER SNAPSHOT BODY"), Definition::Snapshot);
    assert_eq!(labeled("TEXT"), native());
    let block = Block {
        size: Some(BlockSize {
            values: [10.0, 20.0, 30.0]
                .map(|size| cadmpeg_ir::scalar::PositiveLength::new(size).unwrap()),
            expressions: ["length", "width", "height"].map(str::to_owned),
        }),
        ..Block::default()
    };
    let sources = LabelSources {
        block: block.clone(),
        ..LabelSources::default()
    };
    assert_eq!(label_definition("BLOCK", sources), Definition::Block(block));
    assert_eq!(labeled("BLOCK"), Definition::Block(Block::default()));
}

#[test]
fn nx_text_operation_is_a_text_curve_of_its_two_strings() {
    let text = |payload_strings: &[&str]| {
        label_definition(
            "TEXT",
            LabelSources {
                payload_strings,
                ..LabelSources::default()
            },
        )
    };
    assert_eq!(
        text(&["plate label", "Arial"]),
        Definition::TextCurve {
            content: cadmpeg_core::nonblank_literal!("plate label"),
            font: Some(cadmpeg_core::nonblank_literal!("Arial")),
        }
    );
    assert_eq!(
        text(&["plate label", " "]),
        Definition::TextCurve {
            content: cadmpeg_core::nonblank_literal!("plate label"),
            font: None,
        }
    );
    for payload_strings in [
        &[][..],
        &["plate label"],
        &[" ", "Arial"],
        &["ambiguous", "Arial", "extra"],
    ] {
        assert_eq!(text(payload_strings), native());
    }
    assert!(projects_neutral_feature("TEXT"));
}

#[test]
fn nx_block_placement_requires_native_dimensions_and_unique_axes() {
    ({
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let dimensions = [10.0, 20.0, 30.0];
        for axis in 0..3 {
            let mut surfaces = ir
                .geometry
                .surfaces
                .iter_mut()
                .filter_map(|surface| {
                    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
                        &mut surface.geometry
                    else {
                        return None;
                    };
                    let normal = plane_surface.frame().axis().as_raw();
                    let components = [normal.x.abs(), normal.y.abs(), normal.z.abs()];
                    (components[axis] > 0.5).then_some(plane_surface)
                })
                .collect::<Vec<_>>();
            assert_eq!(surfaces.len(), 2);
            surfaces.sort_by(|first, second| {
                let first = first.origin();
                let second = second.origin();
                [first.x, first.y, first.z][axis].total_cmp(&[second.x, second.y, second.z][axis])
            });
            for (index, surface) in surfaces.into_iter().enumerate() {
                let origin = surface.origin();
                let normal = surface.frame().axis().as_raw();
                let u_axis = surface.frame().reference().as_raw();
                let mut origin = *origin;
                let coordinate = if index == 0 { 0.0 } else { dimensions[axis] };
                match axis {
                    0 => origin.x = coordinate,
                    1 => origin.y = coordinate,
                    2 => origin.z = coordinate,
                    _ => panic!("unexpected branch"),
                }
                *surface =
                    cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                        .unwrap();
            }
        }
        let output = ir.geometry.bodies[0].id.clone();
        let block = |ir: &CadIr, dimensions, outputs: &[BodyId]| {
            let index = FeatureProjectionIndex::new(ProjectionArenas::of(ir));
            block_placement(&index, &ir.tolerances, dimensions, outputs)
        };
        let placement = |ir: &CadIr, dimensions, outputs: &[BodyId]| {
            block(ir, dimensions, outputs).map(|(_, transform)| transform)
        };

        assert_eq!(
            placement(&ir, dimensions, std::slice::from_ref(&output)),
            Some(cadmpeg_ir::transform::Transform::identity())
        );

        // Two opposite faces whose normals straddle canonical_normal's threshold
        // receive opposite signs (+n and -n). Offsets must both use the band normal.
        // Rotate the X/Y frame together so X and Y bands stay strictly orthogonal.
        let mut straddling = ir.clone();
        straddling.tolerances.angular = cadmpeg_ir::scalar::PositiveAngle::new(1.0e-10).unwrap();
        let e1 = Vector3::new(1.0, 1.0001e-10, 0.0);
        let e2 = Vector3::new(-1.0001e-10, 1.0, 0.0);
        let e2_opp = Vector3::new(-0.9999e-10, 1.0, 0.0);
        let mut y_seen = 0;
        for surface in &mut straddling.geometry.surfaces {
            let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
                &mut surface.geometry
            else {
                continue;
            };
            let axis = plane.frame().axis().as_raw();
            if axis.x.abs() > 0.5 {
                let x_coord = plane.origin().x;
                *plane = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    cadmpeg_ir::math::Point3::new(x_coord, 0.0, 0.0),
                    e1,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap();
            } else if axis.y.abs() > 0.5 {
                let (y_coord, normal) = if y_seen == 0 {
                    (10.0, e2)
                } else {
                    (30.0, e2_opp)
                };
                y_seen += 1;
                let len = (normal.x * normal.x + normal.y * normal.y).sqrt();
                let origin =
                    cadmpeg_ir::math::Point3::new(e2.x / len * y_coord, e2.y / len * y_coord, 0.0);
                *plane = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    origin,
                    normal,
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap();
            }
        }
        assert_eq!(y_seen, 2);
        assert!(
            placement(&straddling, dimensions, std::slice::from_ref(&output)).is_some(),
            "opposite faces straddling canonical_normal threshold must produce valid band extent"
        );
        assert_eq!(
            block(&ir, dimensions, &[]),
            Some((output.clone(), cadmpeg_ir::transform::Transform::identity()))
        );
        assert_eq!(
            placement(&ir, dimensions, &[]),
            Some(cadmpeg_ir::transform::Transform::identity())
        );
        assert_eq!(
            placement(&ir, dimensions, &[output.clone(), output.clone()],),
            None
        );
        assert_eq!(
            placement(&ir, [10.0, 10.0, 30.0], std::slice::from_ref(&output),),
            None
        );

        let mut repeated = ir.clone();
        let high_y = repeated
            .geometry
            .surfaces
            .iter_mut()
            .find_map(|surface| {
                let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
                    &mut surface.geometry
                else {
                    return None;
                };
                let origin = plane_surface.origin();
                let normal = plane_surface.frame().axis().as_raw();
                (normal.y.abs() > 0.5 && origin.y > 0.0).then_some(plane_surface)
            })
            .expect("positive y plane");
        let origin = high_y.origin();
        let normal = high_y.frame().axis().as_raw();
        let u_axis = high_y.frame().reference().as_raw();
        let mut origin = *origin;
        origin.y = 10.0;
        *high_y = cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
            .unwrap();
        assert_eq!(
            placement(&repeated, [10.0, 10.0, 30.0], std::slice::from_ref(&output),),
            None
        );

        let mut stepped = ir.clone();
        let mut intermediate_surface = stepped
        .geometry
        .surfaces
        .iter()
        .find(|surface| {
            matches!(&surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
            if {
                let normal = plane_surface.frame().axis().as_raw();
                normal.x.abs() > 0.5
            })
        })
        .expect("x-normal plane")
        .clone();
        intermediate_surface.id =
            mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#intermediate-plane");
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
            &mut intermediate_surface.geometry
        else {
            panic!("unexpected branch")
        };
        let origin = plane_surface.origin();
        let normal = plane_surface.frame().axis().as_raw();
        let u_axis = plane_surface.frame().reference().as_raw();
        let mut origin = *origin;
        origin.x = 5.0;
        *plane_surface =
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, *normal, *u_axis)
                .unwrap();
        stepped.geometry.surfaces.push(intermediate_surface);
        let mut intermediate_face = stepped.geometry.faces.first().expect("cube face").clone();
        intermediate_face.id =
            mint::<cadmpeg_ir::ids::FaceId>("test:model:entity#intermediate-face");
        intermediate_face.surface =
            mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#intermediate-plane");
        intermediate_face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
        stepped.geometry.faces.push(intermediate_face);
        assert_eq!(
            placement(&stepped, dimensions, std::slice::from_ref(&output)),
            None
        );

        let mut nonplanar = ir.clone();
        nonplanar.geometry.surfaces[0].geometry =
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .unwrap(),
            ));
        assert_eq!(
            placement(&nonplanar, dimensions, std::slice::from_ref(&output)),
            None
        );

        let mut missing_surface = ir.clone();
        let removed = missing_surface
            .geometry
            .surfaces
            .pop()
            .expect("cube surface");
        assert!(missing_surface
            .geometry
            .faces
            .iter()
            .any(|face| face.surface == removed.id));
        assert_eq!(placement(&missing_surface, dimensions, &[]), None);

        let mut curved_feature = ir.clone();
        let mut curved_surface = curved_feature.geometry.surfaces[0].clone();
        curved_surface.id =
            mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#later-curved-surface");
        curved_surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                cadmpeg_ir::math::Point3::new(5.0, 10.0, 15.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                1.0,
            )
            .unwrap(),
        ));
        curved_feature.geometry.surfaces.push(curved_surface);
        let mut curved_face = curved_feature.geometry.faces[0].clone();
        curved_face.id = mint::<cadmpeg_ir::ids::FaceId>("test:model:entity#later-curved-face");
        curved_face.surface =
            mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#later-curved-surface");
        curved_face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new());
        curved_feature.geometry.faces.push(curved_face);
        assert_eq!(
            placement(&curved_feature, dimensions, &[]),
            Some(cadmpeg_ir::transform::Transform::identity())
        );

        let mut sheet = ir.clone();
        sheet.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
        assert_eq!(
            placement(&sheet, dimensions, std::slice::from_ref(&output)),
            None
        );

        let mut disconnected = ir.clone();
        let mut second_region = disconnected.geometry.regions[0].clone();
        second_region.id = mint::<cadmpeg_ir::ids::RegionId>("test:model:entity#second-region");
        second_region.set_shells(Vec::new());
        disconnected.geometry.regions.push(second_region);
        assert_eq!(
            placement(&disconnected, dimensions, std::slice::from_ref(&output),),
            None
        );
    });
}

#[test]
fn nx_sphere_projection_requires_one_complete_spherical_body() {
    ({
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
        let body = ir.geometry.bodies[0].id.clone();
        let face = ir.geometry.faces[0].id.clone();
        let surface = ir.geometry.faces[0].surface.clone();
        ir.geometry.faces.retain(|candidate| candidate.id == face);
        ir.geometry
            .surfaces
            .retain(|candidate| candidate.id == surface);
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                Point3::new(1.0, 2.0, 3.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                f64::EPSILON,
            )
            .unwrap(),
        ));
        let sphere = |ir: &CadIr, outputs: &[BodyId]| {
            sphere_body_projection(
                &FeatureProjectionIndex::new(ProjectionArenas::of(ir)),
                outputs,
            )
        };

        assert_eq!(
            sphere(&ir, &[]),
            Some((
                body.clone(),
                Sphere {
                    center: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1., 2., 3.))
                        .expect("literal sphere center is finite"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(f64::EPSILON)
                        .expect("the sphere radius is positive")
                }
            ))
        );
        assert_eq!(
            sphere(&ir, std::slice::from_ref(&body)),
            Some((
                body.clone(),
                Sphere {
                    center: cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1., 2., 3.))
                        .expect("literal sphere center is finite"),
                    radius: cadmpeg_ir::scalar::PositiveLength::new(f64::EPSILON)
                        .expect("the sphere radius is positive")
                }
            ))
        );
        let mut shadowed = ir.clone();
        let mut shadow = shadowed.geometry.surfaces[0].clone();
        shadow.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        shadowed.geometry.surfaces.push(shadow);
        assert!(sphere(&shadowed, std::slice::from_ref(&body)).is_none());
        shadowed.geometry.surfaces.swap(0, 1);
        assert_eq!(
            sphere(&shadowed, std::slice::from_ref(&body)),
            sphere(&ir, std::slice::from_ref(&body))
        );

        let mut second_body = ir.geometry.bodies[0].clone();
        second_body.id = mint::<BodyId>("test:model:entity#second-body");
        let mut second_region = ir.geometry.regions[0].clone();
        second_region.id = mint::<cadmpeg_ir::ids::RegionId>("test:model:entity#second-region");
        second_region.body = second_body.id.clone();
        second_region.set_shells(vec![mint::<cadmpeg_ir::ids::ShellId>(
            "test:model:entity#second-shell",
        )]);
        let mut second_shell = ir.geometry.shells[0].clone();
        second_shell.id = mint::<cadmpeg_ir::ids::ShellId>("test:model:entity#second-shell");
        second_shell.region = second_region.id.clone();
        let mut second_face = ir.geometry.faces[0].clone();
        second_face.id = mint::<cadmpeg_ir::ids::FaceId>("test:model:entity#second-face");
        second_face.shell = second_shell.id.clone();
        second_face.surface =
            mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#second-surface");
        let mut second_surface = ir.geometry.surfaces[0].clone();
        second_surface.id = second_face.surface.clone();
        ir.geometry.bodies.push(second_body);
        ir.geometry.regions.push(second_region);
        ir.geometry.shells.push(second_shell);
        ir.geometry.faces.push(second_face);
        ir.geometry.surfaces.push(second_surface);

        assert!(sphere(&ir, &[]).is_none());
        assert!(sphere(
            &ir,
            &[body, mint::<BodyId>("test:model:entity#second-body")]
        )
        .is_none());
    });
}

#[test]
fn inert_common_frame_distinguishes_zeroed_state_fields() {
    use crate::native::attach::is_inert_common_frame;
    use crate::om::common_frame::{CommonFrame, CommonFramePrefix, CommonFrameSuffix};

    let make = |state: [u8; 8]| {
        let prefix =
            CommonFramePrefix::from_wire([0, 1, 2], &[&[0x00], &[0x01], &[0x02]], [1, 1, 1])
                .expect("prefix");
        let suffix = CommonFrameSuffix::from_wire(1, &[0x01], None, &[0xff]).expect("suffix");
        CommonFrame::<u64, _>::new(prefix, state, suffix, 0u64).expect("frame")
    };

    assert!(is_inert_common_frame(&make([1, 1, 1, 0, 0, 0, 0, 0])));
    assert!(!is_inert_common_frame(&make([1, 1, 1, 1, 0, 0, 0, 0])));
    assert!(!is_inert_common_frame(&make([1, 1, 1, 0, 1, 0, 0, 0])));
    assert!(!is_inert_common_frame(&make([1, 1, 1, 0, 0, 1, 0, 0])));
    assert!(!is_inert_common_frame(&make([1, 1, 1, 0, 0, 0, 1, 0])));
    assert!(!is_inert_common_frame(&make([1, 1, 1, 0, 0, 0, 0, 1])));
    assert!(!is_inert_common_frame(&make([1, 1, 1, 0, 2, 0, 0, 0])));
}

#[test]
fn simple_hole_operations_skips_only_competing_operation() {
    use crate::native::attach::feature_projection::simple_hole_operations;
    use crate::native::features::holes::{
        FeatureSimpleHoleTemplate, SimpleHoleEndTreatment, SimpleHoleExtent, SimpleHoleFamily,
        SimpleHoleForm,
    };

    let template = |id: &str, op: &str| FeatureSimpleHoleTemplate {
        id: id.into(),
        operation_label: op.into(),
        payload_string: format!("s-{id}"),
        family: SimpleHoleFamily::GeneralHole,
        form: SimpleHoleForm::Simple,
        extent: SimpleHoleExtent::Through,
        start_treatment: SimpleHoleEndTreatment::None,
        end_treatment: SimpleHoleEndTreatment::None,
    };
    let templates = [
        template("t-a1", "op-a"),
        template("t-a2", "op-a"),
        template("t-b", "op-b"),
    ];
    let positions = BTreeMap::from([("op-a", 0), ("op-b", 1)]);
    assert_eq!(
        simple_hole_operations(&templates, &[], &positions),
        Some(vec!["op-b".to_string()])
    );
}

#[test]
fn nx_block_placement_groups_opposite_normals_across_sign_flip() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    let dimensions = [10.0, 20.0, 30.0];
    let y_normals = [
        Vector3::new(-0.9e-12, 1.0, 0.0),
        Vector3::new(-1.1e-12, 1.0, 0.0),
    ];
    let mut y_idx = 0usize;
    for surface in &mut ir.geometry.surfaces {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) =
            &mut surface.geometry
        else {
            continue;
        };
        let n = *plane_surface.frame().axis().as_raw();
        let u = *plane_surface.frame().reference().as_raw();
        let mut origin = *plane_surface.origin();
        let axis = [n.x.abs(), n.y.abs(), n.z.abs()]
            .into_iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap()
            .0;
        let scaled = if [origin.x, origin.y, origin.z][axis] > 0.0 {
            dimensions[axis]
        } else {
            0.0
        };
        match axis {
            0 => origin.x = scaled,
            1 => origin.y = scaled,
            _ => origin.z = scaled,
        }
        let normal = if axis == 1 {
            let candidate = y_normals[y_idx];
            y_idx += 1;
            candidate
        } else {
            n
        };
        *surface = cadmpeg_ir::geometry::Surface::new(
            surface.id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(origin, normal, u).unwrap(),
            )),
        );
    }
    assert_eq!(y_idx, 2);
    let output = ir.geometry.bodies[0].id.clone();
    let index = FeatureProjectionIndex::new(ProjectionArenas::of(&ir));
    let tolerances = cadmpeg_ir::units::Tolerances {
        linear: cadmpeg_ir::scalar::PositiveLength::new(1.0e-9).unwrap(),
        angular: cadmpeg_ir::scalar::PositiveAngle::new(1.0e-12).unwrap(),
    };
    assert!(
        block_placement(&index, &tolerances, dimensions, &[output]).is_some(),
        "opposite normals straddling the canonical sign flip must merge into 3 bands"
    );
}

mod hole_geometry;
