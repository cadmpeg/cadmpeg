// SPDX-License-Identifier: Apache-2.0
//! The records by which a feature consumes another, seen in the component that
//! the consumed feature takes.

use super::*;
use crate::design::sketches::{
    SketchEntity, SketchGeometry, SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::history_records::{AsmDeltaState, AsmEntityVersion, AsmHistoricalTopology};
use crate::layout::work_point_sketch_point_identity as layout;
use crate::records::feature::combine::{
    DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination, DesignCombineForm,
    DesignCombineOperation, DesignCombineTools,
};
use crate::records::feature::direction_frame::DesignDirectionFrame;
use crate::records::feature::hole::{DesignHoleConstruction, DesignHoleLocation};
use crate::records::feature::scope::DesignScopePayloadMut;
use crate::records::feature::sheet_metal::fold::DesignRefoldOperation;
use crate::records::feature::work_geometry::{
    DesignVertexResolution, DesignWorkPointConstruction, DesignWorkPointInput,
    DesignWorkPointInputCarrier, DesignWorkPointPlaneSelection, DesignWorkPointPlaneSelectionDraft,
    DesignWorkPointRule, DesignWorkPointRuleForm, DesignWorkPointSketchPointIdentityForm,
    DesignWorkPointSketchPointSelection, DesignWorkPointSketchPointSelectionDraft,
};
use crate::records::identity::RecordedValue;
use crate::records::recipes::{
    ConstructionRecipe, ConstructionRecipeDesign, ConstructionRecipeKind,
    ConstructionRecipeSelector,
};
use crate::records::topology::body_recipe::{
    DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
    DesignOperandOwner,
};
use crate::records::topology::entity_selection::SelectionSerializationForm;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::math::{Point2, Point3};

const STREAM: &str = "f3d:Design/BulkStream.dat";
const ASSET: &str = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
const CONTEXT: &str = "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e";
const HOLE_AT_SKETCH_POINTS: u32 = 13;
const HOLE_AT_FACE_POINT: u32 = 10;

/// An input of a point that names the point of a sketch.
fn sketch_point() -> DesignWorkPointInput {
    let selection = DesignWorkPointSketchPointSelection::try_new(
        42,
        DesignWorkPointSketchPointSelectionDraft {
            class_tag: "264".to_owned().try_into().unwrap(),
            asset_id: ASSET.to_owned().try_into().unwrap(),
            asset_id_offset: 10,
            context_id: CONTEXT.to_owned().try_into().unwrap(),
            context_id_offset: 50,
            serialization_form: SelectionSerializationForm::default(),
            identity_record_index: 45,
            identity_record_offset: 100,
            identity_form: DesignWorkPointSketchPointIdentityForm::default(),
            sketch_record_index: 11,
            sketch_record_index_offset: 100 + u64_from_index(layout::SKETCH_RECORD_INDEX),
            point_persistent_id: 7,
            point_persistent_id_offset: 100 + u64_from_index(layout::POINT_PERSISTENT_ID),
            point_native_id: format!("{STREAM}:sketch-point#7"),
            next_record_index: 46,
            next_byte_offset: 100 + u64_from_index(layout::LEN),
        },
    );
    let carrier = DesignWorkPointInputCarrier::SketchPoint {
        selection: selection.unwrap(),
    };
    DesignWorkPointInput::try_new(42, 0, Some(Box::new(carrier))).unwrap()
}

/// An input of a point that names the work plane `scope`.
fn work_plane(scope: u32) -> DesignWorkPointInput {
    let selection = DesignWorkPointPlaneSelection::try_new(
        42,
        DesignWorkPointPlaneSelectionDraft {
            class_tag: "267".to_owned().try_into().unwrap(),
            asset_id: ASSET.to_owned().try_into().unwrap(),
            asset_id_offset: 1,
            context_id: CONTEXT.to_owned().try_into().unwrap(),
            context_id_offset: 2,
            serialization_form: SelectionSerializationForm::default(),
            identity_record_index: 45,
            identity_record_offset: 3,
            primary_identity: u64::from(scope - 1),
            primary_identity_offset: 24,
            work_plane_scope_record_index: scope,
            next_record_index: 46,
            next_byte_offset: 32,
        },
    );
    let carrier = DesignWorkPointInputCarrier::WorkPlane {
        selection: selection.unwrap(),
    };
    DesignWorkPointInput::try_new(42, 0, Some(Box::new(carrier))).unwrap()
}

/// An input of a point that names a vertex of `state`.
fn vertex(state: i64) -> DesignWorkPointInput {
    let mut recipe: crate::records::feature::work_geometry::DesignVertexRecipe =
        json::from_value(cadmpeg_core::json!({
            "record_index": 42,
            "byte_offset": 10,
            "class_tag": "369",
            "paired_byte_offset": 20,
            "paired_class_tag": "261",
            "recipe_record_index": 45,
            "recipe_record_byte_offset": 30,
            "recipe_id": format!("{STREAM}:recipe#1"),
            "recipe_prefix_offset": 41,
            "recipe_prefix_bytes": "00ff",
            "recipe_references": [],
            "recipe_program_offset": 43,
            "recipe_program": [0],
            "next_record_index": 47,
            "next_byte_offset": 50
        }))
        .unwrap();
    recipe.resolution = Some(DesignVertexResolution::new(state, 43).unwrap());
    let carrier = DesignWorkPointInputCarrier::VertexRecipe { recipe };
    DesignWorkPointInput::try_new(42, 12, Some(Box::new(carrier))).unwrap()
}

impl Document {
    /// Draw a point in `sketch`.
    fn draw(&mut self, sketch: &SketchId) {
        let id = "f3d:test:point#7".try_into().unwrap();
        let geometry = SketchGeometry::point(Point2::new(1.0, 2.0)).unwrap();
        let mut point = SketchEntity::new(id, sketch.clone(), geometry);
        point.native_ref = Some(format!("{STREAM}:sketch-point#7"));
        self.sketches.entities.push(point);
    }

    /// Make the point `record` the one that `input` names.
    fn point(&mut self, record: u32, input: DesignWorkPointInput) {
        let rule = DesignWorkPointRuleForm::Native {
            reference_type: 99,
            inputs: vec![input],
        };
        if let DesignScopePayloadMut::WorkPoint(slot) = self.scope(record).payload_mut() {
            *slot = Some(DesignWorkPointConstruction {
                point_record_index: 41,
                point_record_byte_offset: 0,
                position: crate::test_support::reals([1.0, 2.0, 3.0]),
                position_offset: 0,
                rule: DesignWorkPointRule::try_from(rule).unwrap(),
                reference_type_offset: 0,
            });
        }
    }

    /// Make the Hole `record` one at the point of a sketch.
    fn drill(&mut self, record: u32, reference_type: u32) {
        let mut hole: DesignHoleConstruction = json::from_value(cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": [0.0, 0.0, 0.0], "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
            "reference_type": reference_type, "reference_type_offset": 7,
            "input_record_indices": [8], "input_record_offsets": [9]
        }))
        .unwrap();
        hole.locations = vec![DesignHoleLocation {
            record_index: 46,
            position: crate::test_support::reals([1.0, 2.0, 0.0]),
            position_offset: 0,
            frame: DesignDirectionFrame::Owner,
            reference_type: 10,
            vertex_input: Some(sketch_point()),
            plane: None,
            edge: None,
        }];
        if let DesignScopePayloadMut::Hole(slot) = self.scope(record).payload_mut() {
            slot.point = Some(hole);
        }
    }

    /// Give the feature `scope` an operand that names the body `slot`.
    fn take_body(&mut self, scope: u32, slot: i64) {
        let owner = DesignOperandOwner::Group {
            group_record_index: scope + 3999,
            group_member_ordinal: 0,
        };
        self.operand(scope, owner, Some(slot));
    }

    /// Give the feature `scope` an operand that resolves to the body `slot`,
    /// and whose recipe names the body 3 of the input state.
    fn operand(&mut self, scope: u32, owner: DesignOperandOwner, slot: Option<i64>) {
        let record_index = scope + 4000;
        let operand = DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
            id: format!("{STREAM}:body-recipe#{record_index}"),
            scope_record_index: scope,
            owner,
            record_index,
            byte_offset: 0,
            class_tag: "316".to_owned().try_into().unwrap(),
            asset_id: ASSET.to_owned().try_into().unwrap(),
            asset_id_offset: 56,
            context_id: CONTEXT.to_owned().try_into().unwrap(),
            context_id_offset: 132,
            selector_tail: None,
            references: vec![DesignBodyRecipeReference {
                design_reference: 301,
                design_reference_offset: 25,
                form: 33,
                form_offset: 33,
                candidate_faces: Vec::new(),
                preceding_candidate_faces: Vec::new(),
                preceding_body_slots: vec![3],
            }],
            nested_record_index: u64::from(record_index + 3),
            nested_record_index_offset: 38,
            recipe_id: format!("{STREAM}:recipe#{record_index}"),
            resolved_face_slot: None,
            resolved_body_state_id: slot.map(|_| 7),
            resolved_body_slot: slot,
            resolved_body_face_slots: Vec::new(),
            next_record_index: record_index + 4,
            next_byte_offset: 300,
        });
        self.native
            .design_body_recipe_operands
            .push(operand.unwrap());
    }

    /// Add a history of `states`, the newest first, each with the bodies that
    /// it holds and their versions.
    fn record(&mut self, name: &str, states: &[(i64, &[(i64, i64)])]) {
        let rows = states.iter().map(|&(state_id, bodies)| {
            let state = AsmDeltaState {
                id: format!("f3d:history:asm-delta-state#{state_id}"),
                parent: "history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            };
            let topology = AsmHistoricalTopology {
                bodies: bodies.iter().map(|&(body, _)| body).collect(),
                ..AsmHistoricalTopology::default()
            };
            let versions = bodies
                .iter()
                .map(|&(entity_ref, record_ref)| AsmEntityVersion {
                    entity_ref,
                    record_ref,
                })
                .collect();
            (state, Some(topology), versions)
        });
        let id = format!("f3d:Breps.BlobParts/BREP.{name}.smbh:asm-history#1");
        let history = crate::test_support::history::history(id, 0, None, false, rows.collect());
        self.native.asm_histories.push(history);
    }
}

#[test]
fn the_sketch_of_a_moved_hole_moves() {
    for (placed, owner) in [(HOLE_AT_SKETCH_POINTS, 1), (HOLE_AT_FACE_POINT, 0)] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Sketch),
            (20, DesignFeatureKind::Hole),
        ]);
        let sketch = document.place(15, 7);
        document.draw(&sketch);
        document.drill(20, placed);
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(owner));
    }
}

#[test]
fn a_hole_holds_the_sketch_that_places_it() {
    for (placed, owner) in [(HOLE_AT_SKETCH_POINTS, 0), (HOLE_AT_FACE_POINT, 1)] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Sketch),
            (20, DesignFeatureKind::Extrude),
            (25, DesignFeatureKind::Hole),
        ]);
        let sketch = document.place(15, 7);
        document.draw(&sketch);
        document.extrude(20, &sketch);
        document.result(20, 1);
        document.drill(25, placed);
        assert_eq!(document.owner(15), Some(owner));
    }
}

#[test]
fn a_work_point_holds_the_sketch_whose_point_it_takes() {
    for spatial in [false, true] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Sketch),
            (20, DesignFeatureKind::Extrude),
            (25, DesignFeatureKind::WorkPoint),
        ]);
        let sketch = document.place(15, 7);
        document.extrude(20, &sketch);
        document.result(20, 1);
        document.point(25, sketch_point());
        assert_eq!(document.owner(15), Some(1));
        if spatial {
            let placement = &document.native.design_sketch_placements[0];
            let mut point = SpatialSketchEntity::new(
                "f3d:test:point#7".try_into().unwrap(),
                crate::record_ids::neutral_spatial_sketch_id(placement),
                SpatialSketchGeometry::point(Point3::new(1.0, 2.0, 3.0)).unwrap(),
            );
            point.native_ref = Some(format!("{STREAM}:sketch-point#7"));
            document.sketches.spatial_entities.push(point);
        } else {
            document.draw(&sketch);
        }
        assert_eq!(document.owner(15), Some(0));
    }
}

#[test]
fn a_work_point_holds_the_plane_and_the_feature_of_the_vertex_it_takes() {
    for (kind, input) in [
        (DesignFeatureKind::WorkPlane, work_plane(15)),
        (DesignFeatureKind::Chamfer, vertex(8)),
    ] {
        let mut document = Document::new([
            (15, kind),
            (20, DesignFeatureKind::Extrude),
            (25, DesignFeatureKind::WorkPoint),
        ]);
        history(&mut document, 15, 8, 7);
        history(&mut document, 20, 9, 8);
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(1));
        document.point(25, input);
        assert_eq!(document.owner(15), Some(0));
    }
}

#[test]
fn a_sketch_moves_with_the_feature_whose_expression_names_its_dimension() {
    let mut document = Document::new([
        (15, DesignFeatureKind::Sketch),
        (20, DesignFeatureKind::Extrude),
    ]);
    document.place(15, 7);
    document.expression(15, "width", "2");
    document.result(20, 1);
    assert_eq!(document.owner(15), Some(0));
    document.expression(20, "distance", "width * 2");
    assert_eq!(document.owner(15), Some(1));
}

#[test]
fn an_expression_holds_the_sketch_whose_dimension_it_names() {
    let (mut document, _) = consumed_sketch();
    document.expression(15, "width", "2");
    assert_eq!(document.owner(15), Some(1));
    document.expression(25, "distance", "width * 2");
    assert_eq!(document.owner(15), Some(0));
}

#[test]
fn the_unfold_of_a_moved_refold_moves() {
    for (unfolds, owner) in [(vec![15], 1), (vec![15, 17], 0)] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Unfold),
            (17, DesignFeatureKind::Unfold),
            (20, DesignFeatureKind::Refold),
        ]);
        if let DesignScopePayloadMut::Refold(slot) = document.scope(20).payload_mut() {
            *slot = Some(DesignRefoldOperation {
                group_record_index: 90,
                group_byte_offset: 0,
                group_paired_byte_offset: 125,
                members: Vec::new(),
                preceding_unfolds: unfolds,
            });
        }
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(owner));
    }
}

#[test]
fn a_feature_moves_those_that_produce_its_body() {
    for (kind, inserted, updated) in [
        (DesignFeatureKind::Mirror, 1, 1),
        (DesignFeatureKind::RemoveBody, 1, 1),
        (DesignFeatureKind::Combine, 0, 1),
        (DesignFeatureKind::Fillet, 0, 0),
    ] {
        let mut document = Document::new([
            (15, DesignFeatureKind::Chamfer),
            (17, DesignFeatureKind::Chamfer),
            (20, kind.clone()),
        ]);
        history(&mut document, 15, 8, 2);
        history(&mut document, 17, 9, 2);
        history(&mut document, 20, 11, 10);
        document.record(
            "a",
            &[
                (11, &[]),
                (10, &[(3, 5)]),
                (9, &[(3, 5)]),
                (8, &[(3, 4)]),
                (2, &[]),
            ],
        );
        document.take_body(20, 3);
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(inserted), "{kind:?}");
        assert_eq!(document.owner(17), Some(updated), "{kind:?}");
    }
}

#[test]
fn a_body_of_another_history_belongs_to_the_one_state_that_inserts_it() {
    for (kind, owner) in [
        (DesignFeatureKind::RemoveBody, 1),
        (DesignFeatureKind::Move, 0),
    ] {
        let mut document = Document::new([(15, DesignFeatureKind::Chamfer), (20, kind)]);
        history(&mut document, 15, 8, 2);
        history(&mut document, 20, 11, 10);
        document.record("a", &[(8, &[(3, 4)]), (2, &[])]);
        document.record("b", &[(11, &[]), (10, &[])]);
        document.take_body(20, 3);
        document.result(20, 1);
        assert_eq!(document.owner(15), Some(owner));
    }
}

/// Make `scope` a Combine of one tool.
fn combine(document: &mut Document, scope: u32, form: DesignCombineForm, creator: Option<u32>) {
    let node = |creating_scope_record_index| DesignCombineBodyNode {
        record_index: 901,
        body_entity_suffix: 900,
        creating_scope_record_index,
    };
    if let DesignScopePayloadMut::Combine(slot) = document.scope(scope).payload_mut() {
        slot.operation = Some(DesignCombineOperation {
            form,
            operation: crate::records::feature::combine::BooleanKind::Join,
            operation_offset: 0,
            keep_tools: false,
            keep_tools_offset: 0,
            destination: DesignCombineDestination::default(),
            target_record_index: 11,
            target_body_node: None,
            tools: DesignCombineTools {
                first: DesignCombineBodySelection {
                    record_index: scope + 4000,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: creator.map(node),
                },
                additional: Vec::new(),
            },
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        });
    }
}

#[test]
fn the_feature_that_creates_the_tool_of_a_moved_combine_moves() {
    let mut document = Document::new([
        (15, DesignFeatureKind::Chamfer),
        (20, DesignFeatureKind::Combine),
    ]);
    combine(&mut document, 20, DesignCombineForm::OperandLists, Some(15));
    document.result(20, 1);
    assert_eq!(document.owner(15), Some(1));
}

/// A Chamfer 15 that makes the body 3, a Chamfer 17 that changes it, and a
/// feature 20 of `kind` after a state that does not change it.
fn changed_body(kind: DesignFeatureKind, result: &[(i64, i64)], input: &[(i64, i64)]) -> Document {
    let mut document = Document::new([
        (15, DesignFeatureKind::Chamfer),
        (17, DesignFeatureKind::Chamfer),
        (20, kind),
    ]);
    history(&mut document, 15, 8, 2);
    history(&mut document, 17, 9, 2);
    history(&mut document, 20, 11, 10);
    document.record(
        "a",
        &[
            (11, result),
            (10, input),
            (9, input),
            (8, &[(3, 4), (4, 6)]),
            (2, &[(4, 6)]),
        ],
    );
    document.result(20, 1);
    document
}

#[test]
fn the_body_of_a_browser_node_moves_the_feature_that_last_changes_it() {
    for (form, owner) in [
        (DesignCombineForm::OperandLists, 1),
        (DesignCombineForm::Standard, 0),
    ] {
        let state: &[(i64, i64)] = &[(3, 5), (4, 6)];
        let mut document = changed_body(DesignFeatureKind::Combine, state, state);
        combine(&mut document, 20, form, Some(15));
        assert_eq!(document.owner(17), Some(owner));
    }
}

#[test]
fn the_one_body_that_a_feature_changes_moves_the_feature_before_it() {
    for (kind, owner) in [
        (DesignFeatureKind::Move, 1),
        (DesignFeatureKind::Combine, 1),
        (DesignFeatureKind::Fillet, 0),
    ] {
        let mut document = changed_body(kind.clone(), &[(3, 7), (4, 6)], &[(3, 5), (4, 6)]);
        combine(&mut document, 20, DesignCombineForm::Standard, None);
        assert_eq!(document.owner(17), Some(owner), "{kind:?}");
    }
}

#[test]
fn the_recipe_family_of_a_combine_moves_the_feature_of_its_tool() {
    for (selector, owner) in [(1, 1), (2, 0)] {
        let mut document = changed_body(
            DesignFeatureKind::Combine,
            &[(3, 5), (4, 8)],
            &[(3, 5), (4, 6)],
        );
        combine(&mut document, 20, DesignCombineForm::Standard, None);
        let at = DesignOperandOwner::ScopeReference {
            scope_reference_ordinal: 1,
        };
        document.operand(20, at, None);
        document
            .native
            .construction_recipes
            .push(ConstructionRecipe {
                id: format!("{STREAM}:recipe#4020"),
                byte_offset: 0,
                kind: ConstructionRecipeKind::Body,
                design: Some(ConstructionRecipeDesign {
                    id: RecordedValue {
                        value: "family".into(),
                        offset: 0,
                    },
                    selector: Some(ConstructionRecipeSelector {
                        value: selector,
                        byte_offset: 0,
                    }),
                }),
                recipe_index: 0,
                record_index: None,
            });
        assert_eq!(document.owner(17), Some(owner));
    }
}

/// A sketch 15 that the extrusion 20 consumes, and the extrusion 25. The
/// stored-frame group holds the bodies of both extrusions.
fn sketch_of_an_unbound_component() -> (Document, SketchId, ProductDefinitionId) {
    let mut document = Document::new([
        (15, DesignFeatureKind::Sketch),
        (20, DesignFeatureKind::Extrude),
        (25, DesignFeatureKind::Extrude),
    ]);
    document.native.design_component_naming_spaces.truncate(1);
    let group = ProductDefinitionId::mint(
        "f3d:Design/BulkStream.dat:product-definition#stored-frame".to_owned(),
    )
    .unwrap();
    document.definitions[1].id = group.clone();
    let sketch = document.place(15, 7);
    document.extrude(20, &sketch);
    document.result(20, 1);
    document.result(25, 1);
    (document, sketch, group)
}

/// The sketch of an extrusion that takes the stored-frame group of its bodies
/// takes the group too, where both name one component definition record.
#[test]
fn a_sketch_takes_the_stored_frame_group_of_its_extrusion() {
    let unbound = StoredOwner::Unbound(31);
    for (sketch_owner, other, follows) in [
        (unbound, None, true),
        (unbound, Some(unbound), true),
        (unbound, Some(StoredOwner::Component(10)), true),
        (StoredOwner::Unbound(32), None, false),
    ] {
        let (mut document, sketch, group) = sketch_of_an_unbound_component();
        if other.is_some() {
            document.extrude(25, &sketch);
        }
        for (record, stored) in [
            (15, sketch_owner),
            (20, unbound),
            (25, other.unwrap_or(unbound)),
        ] {
            let id = document.scope(record).id.clone();
            document.components.insert(id, stored);
        }
        let (owned, _) = document.read();
        let case = format!("{sketch_owner:?} {other:?}");
        assert_eq!(
            document.feature(&owned, 20).owner.as_ref(),
            Some(&group),
            "{case}"
        );
        assert_eq!(
            document.feature(&owned, 15).owner.as_ref(),
            follows.then_some(&group),
            "{case}"
        );
    }
}

/// A feature that names the component definition record of a stored-frame group
/// takes the group without an output body, and not with one outside the group.
/// The sketch that it shares with a feature of the group takes the group in both
/// cases, and keeps the owner of a collection that lists it.
#[test]
fn the_features_of_one_unbound_component_share_its_stored_frame_group() {
    for (foreign, listed) in [(false, false), (true, false), (false, true)] {
        let (mut document, sketch, group) = sketch_of_an_unbound_component();
        document.extrude(25, &sketch);
        document.scope(25).output_bodies.clear();
        if foreign {
            let body = body("foreign");
            document.definitions[0].bodies.push(body.clone());
            document.scope(25).output_bodies.push(body);
        }
        let part = document.definitions[0].id.clone();
        if listed {
            document.listed.insert(sketch, part.clone());
        }
        for record in [15, 20, 25] {
            let id = document.scope(record).id.clone();
            document.components.insert(id, StoredOwner::Unbound(31));
        }
        let (owned, losses) = document.read();
        let case = format!("{foreign} {listed}");
        let owner = |record: u32| document.feature(&owned, record).owner.as_ref();
        assert_eq!(owner(20), Some(&group), "{case}");
        assert_eq!(owner(25), (!foreign).then_some(&group), "{case}");
        assert_eq!(
            owner(15),
            Some(if listed { &part } else { &group }),
            "{case}"
        );
        let unresolved = F3dLossCode::ScopeOwnerUnresolved.kind();
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [unresolved.clone(), unresolved.clone(), unresolved],
            "{case}"
        );
    }
}

/// A sketch without a readable owner takes the component that the scope of its
/// only consumer names, also where no body of the consumer moves it. A joint
/// does not take its inputs along.
#[test]
fn a_sketch_without_a_readable_owner_follows_the_stated_owner_of_its_extrusion() {
    for (kind, owner) in [
        (DesignFeatureKind::Extrude, 1),
        (DesignFeatureKind::Assemble, 0),
    ] {
        let mut document = Document::new([(15, DesignFeatureKind::Sketch), (20, kind.clone())]);
        let sketch = document.place(15, 7);
        document.extrude(20, &sketch);
        for (record, stored) in [(15, StoredOwner::Unnamed), (20, StoredOwner::Component(30))] {
            let id = document.scope(record).id.clone();
            document.components.insert(id, stored);
        }
        assert_eq!(document.owner(20), Some(1), "{kind:?}");
        assert_eq!(document.owner(15), Some(owner), "{kind:?}");
        let losses = document.read().1;
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            [F3dLossCode::ScopeOwnerPositionAssumed.kind()]
        );
    }
}
