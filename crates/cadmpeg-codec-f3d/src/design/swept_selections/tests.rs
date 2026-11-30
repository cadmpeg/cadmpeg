// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::extents::ExtrudeDirection;
use cadmpeg_ir::features::extents::ExtrudeSide;
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::features::profiles::ProfileRef;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::FeatureContent;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::sketches::{
    SketchEntityId, SketchEntityUse, SketchGeometry, SketchPlacement, SketchProfiles,
};

use super::*;
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::construction::{
    DesignConstructionOperandGroupDraft, DesignConstructionOperandGroupFrame,
    DesignConstructionOperandGroupFrameDraft, DesignConstructionOperandRole,
};
use crate::records::topology::extrude_selection::DesignOperandRole;

const SCOPE: &str = "f3d:Design/BulkStream.dat:scope#80";
const GROUP: &str = "f3d:Design/BulkStream.dat:operand-group#90";

fn curve(name: usize) -> SketchEntityId {
    SketchEntityId::mint(format!("f3d:model:sketch-entity#{name}")).unwrap()
}

/// A sketch with one loop of one curve for each of `loops`.
fn sketch(loops: usize) -> Sketch {
    let profiles = (0..loops).map(|name| {
        vec![SketchEntityUse {
            entity: curve(name),
            reversed: false,
        }]
    });
    Sketch {
        id: SketchId::mint("f3d:model:sketch#1").unwrap(),
        name: None,
        configuration: None,
        visible: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::try_from(profiles.collect::<Vec<_>>()).unwrap(),
        native_ref: None,
    }
}

fn circle(name: usize) -> SketchEntity {
    let center = Point2::new(0.0, 0.0);
    let radius = cadmpeg_ir::scalar::Length::new(1.0).unwrap();
    let circle = SketchGeometryDefinition::Circle { center, radius };
    SketchEntity::new(
        curve(name),
        sketch(1).id,
        SketchGeometry::try_from(circle).unwrap(),
    )
}

fn boundary(names: &[usize]) -> Vec<BoundaryUse> {
    names
        .iter()
        .map(|name| BoundaryUse {
            entity: curve(*name),
            fragment: None,
        })
        .collect()
}

fn group() -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(DesignConstructionOperandGroupDraft {
        id: GROUP.into(),
        scope_record_index: 80,
        scope_reference_ordinal: 4,
        record_index: 90,
        byte_offset: 900,
        class_tag: "317".to_owned().try_into().unwrap(),
        members: vec![crate::records::identity::Located {
            value: 201,
            offset: 926,
        }],
        lost_edge_references: Vec::new(),
        frame: DesignConstructionOperandGroupFrame::try_from(
            DesignConstructionOperandGroupFrameDraft {
                member_count_offset: 921,
                opaque_index: 1,
                opaque_index_offset: 971,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 975,
                auxiliary_records: Vec::new(),
                auxiliary_paths: Vec::new(),
                trailing_records: Vec::new(),
                trailing_transforms: Vec::new(),
                trailing_dual_transforms: Vec::new(),
                trailing_flags: Vec::new(),
                variant: false,
                closing_flag: false,
            },
        )
        .unwrap(),
        operand_role: DesignConstructionOperandRole::Other(DesignOperandRole::ROLE_0X5),
        role_offset: 953,
        paired_class_tag: "318".to_owned().try_into().unwrap(),
        paired_byte_offset: 1000,
    })
    .unwrap()
}

/// An extrusion of `profile` to faces of the state 4 that the group selects.
fn extrusion(profile: PlanarProfileRef, slots: &[i64]) -> Feature {
    let id = FeatureId::mint("f3d:model:feature#extrude").unwrap();
    let prefix = crate::ids::feature_input_prefix(&id, 4);
    let faces = slots
        .iter()
        .map(|slot| crate::ids::history_input_face_id(&prefix, *slot))
        .collect();
    let state = crate::ids::feature_input_topology_id(&id, 4);
    let termination = LinearTermination::ToFace {
        face: FaceSelection::historical(state, faces, GROUP.into()).unwrap(),
        offset: None,
    };
    let operation = FeatureOperation::Extrude {
        profile: ProfileRef::Planar(profile),
        direction: ExtrudeDirection::default(),
        start: ExtrudeStart::ProfilePlane {},
        extent: ExtrudeExtent::OneSided {
            side: ExtrudeSide {
                termination,
                draft: None,
            },
        },
        op: BooleanOp::NewBody,
        solid: None,
        face_maker: None,
        inner_wire_taper: None,
        length_along_profile_normal: None,
        allow_multi_profile_faces: None,
    };
    Feature {
        product_definition: None,
        id,
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        native_ref: Some(SCOPE.into()),
        evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(operation)),
    }
}

struct Bound {
    profile: Option<DesignSelectedProfile>,
    group: Option<DesignGroupSelection>,
}

fn bound(profile: PlanarProfileRef, sketch: Sketch, entities: &[SketchEntity]) -> Bound {
    let mut scope = DesignParameterScope::empty(SCOPE, DesignFeatureKind::Extrude, 80);
    scope
        .try_edit(|draft| {
            draft.previous_history_state_id = Some(4);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut scopes = [scope];
    let mut groups = [group()];
    let sources = Sources {
        features: &[extrusion(profile, &[7, 9])],
        sketches: &[sketch],
        entities,
        operands: &[],
        histories: &[],
    };
    bind(&mut scopes, &mut groups, &sources);
    let [scope] = scopes;
    let [group] = groups;
    Bound {
        profile: scope.swept_selection.and_then(|swept| swept.profile),
        group: group.selected,
    }
}

#[test]
fn a_group_holds_the_faces_that_its_operand_selects_in_the_input_state() {
    let sketch = sketch(1);
    let id = sketch.id.clone();
    let bound = bound(PlanarProfileRef::Sketch(id.clone()), sketch, &[]);
    assert_eq!(
        bound.group,
        Some(DesignGroupSelection {
            entity: DesignGroupEntity::Face,
            state_id: 4,
            member_slots: vec![None],
            slots: vec![7, 9],
            inferred: false,
        })
    );
    assert_eq!(bound.profile, Some(DesignSelectedProfile::Sketch(id)));
}

#[test]
fn the_selected_loops_are_the_rings_of_a_region() {
    let region = SketchProfileRegion::loops(1, vec![0]).unwrap();
    let profile = PlanarProfileRef::SketchRegions {
        sketch: sketch(1).id,
        regions: vec![region].try_into().unwrap(),
    };
    let bound = bound(profile, sketch(2), &[]);
    let expected = DesignSelectedProfile::Regions(DesignSelectedRegions {
        sketch: sketch(1).id,
        regions: vec![SketchRegion {
            outer: boundary(&[1]),
            holes: vec![boundary(&[0])],
        }],
    });
    assert_eq!(bound.profile, Some(expected));
}

/// The loops of a sketch do not state which of them are holes of a selected
/// one, so a selected loop states a region only where no curve can be a hole.
#[test]
fn a_selected_loop_is_a_region_where_the_sketch_has_no_further_curve() {
    let selected = |sketch: Sketch, entities: &[SketchEntity]| {
        let profile = PlanarProfileRef::SketchProfiles {
            sketch: sketch.id.clone(),
            profiles: vec![0].try_into().unwrap(),
        };
        bound(profile, sketch, entities).profile
    };
    let mut construction = circle(1);
    construction.construction = true;
    let expected = DesignSelectedProfile::Regions(DesignSelectedRegions {
        sketch: sketch(1).id,
        regions: vec![SketchRegion {
            outer: boundary(&[0]),
            holes: Vec::new(),
        }],
    });
    let sole = selected(sketch(1), &[circle(0), construction]);
    assert_eq!(sole, Some(expected));
    assert_eq!(selected(sketch(1), &[circle(0), circle(1)]), None);
    assert_eq!(selected(sketch(2), &[circle(0), circle(1)]), None);
}
