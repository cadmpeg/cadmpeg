// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::mesh::DesignRelaxedGuidText;
use crate::records::recipes::DesignComponentNamingSpace;
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::ids::{BodyId, FaceId, ProductDefinitionId};

const COMP_A: &str = "aaaaaaaa-bbbb-4ccc-8ddd-000000000001";
const COMP_B: &str = "aaaaaaaa-bbbb-4ccc-8ddd-000000000002";

fn multi_component_split(owner: DesignScopeOwner, plane_identity: u64) -> Stated {
    let mut scope = split_scope(false);
    scope.product_owner = Some(owner);
    let mut document = Document::new([scope])
        .groups([
            group(0, 100, &[101], DesignOperandRole::ROLE_0X21),
            group(2, 102, &[103], DesignOperandRole::BODIES_A),
        ])
        .entities([entity(101, plane_identity, None)]);
    let mut types = origin_design_types("f3d:Design/MetaStream.dat", 40);
    types.extend(origin_design_types("f3d:Design/MetaStream.dat", 1921));
    types.push(component_row("f3d:Design/MetaStream.dat", [4, 1887]));
    document.records.design_types = types;
    document.records.design_component_naming_spaces = vec![
        DesignComponentNamingSpace {
            id: format!("{STREAM}:design-component-naming-space#4"),
            byte_offset: 0,
            component_record_index: 4,
            context_uuid: DesignRelaxedGuidText::try_from(COMP_A.to_owned()).unwrap(),
            context_uuid_offset: 0,
            name: None,
            name_offset: None,
            body_context: None,
        },
        DesignComponentNamingSpace {
            id: format!("{STREAM}:design-component-naming-space#1887"),
            byte_offset: 0,
            component_record_index: 1887,
            context_uuid: DesignRelaxedGuidText::try_from(COMP_B.to_owned()).unwrap(),
            context_uuid_offset: 0,
            name: None,
            name_offset: None,
            body_context: None,
        },
    ];
    document.stated()
}

#[test]
fn multi_component_split_resolves_its_own_components_origin_plane() {
    for (owner_id, identity, expected) in [
        (
            format!("f3d:model:component#{COMP_B}"),
            1924,
            PrincipalEntity::XyPlane,
        ),
        (
            format!("f3d:model:component#{COMP_A}/stored-frame"),
            43,
            PrincipalEntity::XyPlane,
        ),
        (
            format!("f3d:member.f3d@model:component#{COMP_B}"),
            1926,
            PrincipalEntity::YzPlane,
        ),
    ] {
        let owner = DesignScopeOwner::Component(ProductDefinitionId::mint(owner_id).unwrap());
        let stated = multi_component_split(owner, identity);
        assert!(
            !stated.noted(F3dLossCode::FeatureSplitToolFaceUnresolved),
            "{:?}",
            stated.losses
        );
        let FeatureOperation::Split(split) = stated.operation else {
            panic!("expected split");
        };
        let SplitMode::ByTools {
            tools: SplitTool::Plane(tool),
            ..
        } = &split.mode
        else {
            panic!("expected plane tool");
        };
        assert_eq!(
            picks(reference(&tool.inputs[0]))[0].target,
            PickTarget::Principal {
                entity: expected,
                container: None,
            }
        );
    }
}

#[test]
fn multi_component_split_rejects_other_component_or_document_owner() {
    let cross = multi_component_split(
        DesignScopeOwner::Component(
            ProductDefinitionId::mint(format!("f3d:model:component#{COMP_B}")).unwrap(),
        ),
        44,
    );
    assert!(cross.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
    assert!(matches!(
        cross.operation,
        FeatureOperation::Split(split)
            if matches!(
                split.mode,
                SplitMode::ByTools {
                    tools: SplitTool::Geometry { .. },
                    ..
                }
            )
    ));

    let doc_owned = multi_component_split(DesignScopeOwner::Document, 43);
    assert!(doc_owned.noted(F3dLossCode::FeatureSplitToolFaceUnresolved));
}

fn geometry_split_feature(id: &str, picks: Vec<Picked>) -> Feature {
    Feature {
        id: FeatureId::mint(id.to_owned()).unwrap(),
        name: None,
        suppressed: Some(Dimension::Literal(false)),
        definition: FeatureDefinition {
            operation: FeatureOperation::Split(Box::new(Split {
                mode: SplitMode::ByTools {
                    targets: None,
                    tools: SplitTool::Geometry {
                        tools: selections::selection(picks).unwrap(),
                        extend: Some(ToolExtension::Extended { method: None }),
                    },
                    method: None,
                    kept: Some(Kept::All {
                        form: Some(PieceForm::Bodies),
                    }),
                },
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: None,
    }
}

#[test]
fn restate_split_tool_faces_withdraws_only_fully_resolved_non_sketch_tools() {
    let f1 = "synthetic:test:feature#1";
    let f10 = "synthetic:test:feature#10";
    let f2 = "synthetic:test:feature#2";
    let f3 = "synthetic:test:feature#3";
    let f4 = "synthetic:test:feature#4";
    let body = EntityRef::Body(BodyId::mint("synthetic:test:body#1").unwrap());
    let face = EntityRef::Face(FaceId::mint("synthetic:test:face#1").unwrap());
    let sketch_curve =
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:sketch-entity#1").unwrap();

    let resolved_pick = |record, entity| Picked {
        resolved: Some(vec![entity]),
        ..super::super::read::named(PickTarget::Native { within: None }, record)
    };
    let empty_resolved_pick = |record| Picked {
        resolved: Some(Vec::new()),
        ..super::super::read::named(PickTarget::Native { within: None }, record)
    };
    let unresolved_pick =
        |record| super::super::read::named(PickTarget::Native { within: None }, record);
    let sketch_pick =
        |record| super::super::read::named(PickTarget::SketchEntity(sketch_curve.clone()), record);

    let design = cadmpeg_ir::document::Design {
        features: vec![
            geometry_split_feature(f1, vec![resolved_pick(101, body)]),
            geometry_split_feature(f10, vec![unresolved_pick(102)]),
            geometry_split_feature(f2, vec![resolved_pick(103, face), unresolved_pick(104)]),
            geometry_split_feature(f3, vec![empty_resolved_pick(105)]),
            geometry_split_feature(f4, vec![sketch_pick(106)]),
        ],
        ..Default::default()
    };

    let note = |fid: &str, group: u32| {
        F3dLossCode::FeatureSplitToolFaceUnresolved.note(format!(
            "feature {fid}: tool group {group}: 1 member(s) unresolved."
        ))
    };
    let mut losses = vec![
        note(f1, 10),
        note(f10, 20),
        note(f2, 30),
        note(f3, 40),
        note(f4, 50),
    ];

    super::restate_split_tool_faces(&design, &mut losses);

    let remaining: Vec<&str> = losses.iter().map(|loss| loss.message.as_str()).collect();
    assert_eq!(remaining.len(), 4, "{remaining:?}");
    assert!(remaining.iter().any(|msg| msg.contains(f10)));
    assert!(remaining.iter().any(|msg| msg.contains(f2)));
    assert!(remaining.iter().any(|msg| msg.contains(f3)));
    assert!(remaining.iter().any(|msg| msg.contains(f4)));
}

/// A split of a planar face at `z = 10` mm by a line of a Sketch on the plane
/// `z = sketch_z` whose normal is `normal`, with the split `method`.
fn face_split_by_a_line(
    method: SplitMethod,
    sketch_z: f64,
    normal: UnitVector3,
) -> cadmpeg_ir::document::Design {
    use cadmpeg_ir::design::construction::FrameValue;
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
    };
    use cadmpeg_ir::design::selection::Witness;
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::units::{FinitePoint2, FinitePoint3};

    let curve = SketchEntityId::mint("synthetic:test:sketch-entity#1").unwrap();
    let sketch = SketchId::mint("synthetic:test:sketch#1").unwrap();
    let plane = PlaneSurface::try_new(
        Point3::new(20.0, 15.0, 10.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let face = Picked {
        witness: Some(Witness {
            surface: Some(InlineSurface::Plane(plane)),
            ..Witness::default()
        }),
        ..super::super::read::named(PickTarget::Native { within: None }, 103)
    };
    let tool = super::super::read::named(PickTarget::SketchEntity(curve.clone()), 101);
    let mut feature = geometry_split_feature("synthetic:test:feature#1", vec![tool]);
    let FeatureOperation::Split(split) = &mut feature.definition.operation else {
        panic!("split")
    };
    let SplitMode::ByTools {
        targets,
        method: stated,
        ..
    } = &mut split.mode
    else {
        panic!("split by tools")
    };
    *targets = Some(selections::selection(vec![face]).unwrap());
    *stated = Some(method);
    let [x_axis, y_axis] = if normal == UnitVector3::Z_AXIS {
        [UnitVector3::X_AXIS, UnitVector3::Y_AXIS]
    } else {
        [UnitVector3::Y_AXIS, UnitVector3::Z_AXIS]
    };
    cadmpeg_ir::document::Design {
        sketches: vec![Sketch {
            id: sketch.clone(),
            owner: feature.id.clone(),
            name: None,
            plane: SketchPlane::Placed(Box::new(Construction::new(
                Vec::new(),
                Some(FrameValue {
                    origin: FinitePoint3::new(Point3::new(0.0, 0.0, sketch_z)).unwrap(),
                    x_axis,
                    y_axis,
                    z_axis: normal,
                }),
            ))),
            origin: None,
            solve: SketchSolve {
                state: None,
                status: EvaluationStatus::Current,
            },
            loops: Vec::new(),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }],
        sketch_entities: vec![SketchEntity {
            id: curve,
            sketch,
            definition: EntityDefinition::Free(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(15.0, 0.0)).unwrap(),
                end: FinitePoint2::new(Point2::new(15.0, 30.0)).unwrap(),
            }),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: None,
        }],
        features: vec![feature],
        ..Default::default()
    }
}

#[test]
fn a_sketch_curve_on_the_split_face_states_its_cut() {
    let kept = |method, sketch_z, normal| {
        let design = face_split_by_a_line(method, sketch_z, normal);
        let mut losses = vec![F3dLossCode::FeatureSplitToolFaceUnresolved.note(
            "feature synthetic:test:feature#1: tool group 100: 1 member(s) unresolved.".to_owned(),
        )];
        super::restate_split_tool_faces(&design, &mut losses);
        !losses.is_empty()
    };
    assert!(!kept(SplitMethod::Intersect, 10.0, UnitVector3::Z_AXIS));
    assert!(kept(SplitMethod::Intersect, 20.0, UnitVector3::Z_AXIS));
    assert!(kept(SplitMethod::Intersect, 10.0, UnitVector3::X_AXIS));
    let normal = SplitMethod::Project(Box::new(ProjectionDirection::SketchNormal));
    assert!(kept(normal, 10.0, UnitVector3::Z_AXIS));
}
