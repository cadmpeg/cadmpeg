// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;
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
