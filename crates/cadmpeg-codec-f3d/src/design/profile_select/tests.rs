// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use crate::test_support::stream_sketch_curve;

use super::{
    resolve_entity_selection_path, resolve_entity_selection_profile,
    resolved_sketch_profile_regions, resolved_spatial_extrude_profile_selection,
    resolved_spatial_sketch_profile_regions, spatial_profile_containing_entity,
    EntitySelectionPathResolution, ExtrudeProfileResolution, SketchProfileResolution,
};
use crate::design::geometry::{region_containing_points, ProfileGeometryWork};
use crate::design::profiles::PathCurves;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{
    Sketch, SketchEntity, SketchEntityUse, SketchGeometry, SpatialSketch, SpatialSketchEntity,
    SpatialSketchEntityUse, SpatialSketchGeometry, SpatialSketchProfile,
};
use crate::record_ids::{neutral_sketch_id, neutral_spatial_sketch_id};
use cadmpeg_f3d_native::ids::neutral_sketch_curve_id;
use cadmpeg_f3d_native::records::{
    sketch_geometry::SketchCurveIdentity,
    sketch_placement::DesignSketchPlacement,
    sketch_relations::SketchRelationOperand,
    topology::{
        construction::DesignConstructionOperandGroup,
        entity_selection::DesignEntitySelectionOperand,
        extrude_selection::{
            DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember, DesignOperandRole,
        },
        sketch_profile::{
            DesignSketchProfileOperand, DesignSketchProfileRegion, DesignSketchProfileRegionMember,
            DesignSketchProfileRegionSelection,
        },
    },
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use std::collections::HashSet;

use selection_fixtures::{bind_sketch_profiles, circle_region_scope, loop_selection};

mod absent_sketch_faces;
mod beside_splines;
mod coincident_losses;
mod counted_regions;
mod crossing_loops;
mod fast_index_and_lpt;
mod historical_selection_rules;
mod later_curve_boundary;
mod loft_section_faces;
mod loft_sketch_profile_binding;
mod native_profile_picks;
mod only_profile;
pub(super) mod resolution_rules;
mod revolve_rings;
mod section_bindings;
pub(super) mod selection_fixtures;
mod spatial_transition;
mod sweep_curve_selections;
mod sweep_spatial_sections;
mod turned_bodies;
mod typed_regions;
mod unnamed_split;
mod unprofiled_curves;

pub(super) fn group() -> DesignConstructionOperandGroup {
    DesignConstructionOperandGroup::try_from(
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroupDraft {
            paired_class_tag: "277".to_owned().try_into().unwrap(),
            ..crate::design::test_support::operand_group_draft(
                "stream:group".into(),
                7,
                9,
                crate::design::test_support::located_members(&[10, 11], 0),
                cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
                    DesignOperandRole::ROLE_0X5,
                ),
            )
        },
    )
    .unwrap()
}

/// A Loft scope whose section list names the groups `sections` of the scope.
/// An unclosed second entry fills the list to the two that a Loft needs.
pub(super) fn loft_of(
    record_index: u32,
    sections: &[u32],
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    use self::coincident_losses::STREAM;
    use cadmpeg_f3d_native::records::feature::{
        extrude::DesignExtrudeOperation,
        path_features::DesignLoftConstruction,
        scope::{DesignParameterScope, DesignScopePayload},
    };
    const UNCLOSED: u32 = 1_000_000;
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#{record_index}"),
        DesignScopePayload::Loft(Some(DesignLoftConstruction {
            operation: DesignExtrudeOperation::NewBody,
            operation_offset: 29,
            reference_target: None,
            section_records: sections
                .iter()
                .chain(&[UNCLOSED])
                .map(|group| group - 1)
                .collect(),
            rail_groups: Vec::new(),
            closed_flag: None,
            solid_flag: None,
            merge_flag: None,
            first_condition: None,
            last_condition: None,
        })),
        record_index,
    )
    .unwrap();
    scope.unclosed_construction_operand_groups = vec![UNCLOSED];
    scope
}

fn operand(
    record_index: u32,
    ordinal: u32,
    secondary_identity: u64,
) -> DesignEntitySelectionOperand {
    DesignEntitySelectionOperand::try_new(
        cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperandDraft {
            id: format!("stream:operand-{record_index}"),
            scope_record_index: 7,
            group_record_index: 9,
            group_member_ordinal: ordinal,
            record_index,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("277".to_owned())
                .unwrap(),
            asset_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 0,
            context_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
            )
            .unwrap(),
            context_id_offset: 0,
            serialization_form:
                cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm::Zero,
            identity_record_index: record_index + 3,
            identity_record_offset: 0,
            primary_identity: 42,
            primary_identity_offset: 29,
            secondary: Some(cadmpeg_f3d_native::records::identity::DesignSecondaryIdentity {
                identity: cadmpeg_f3d_native::records::identity::Located {
                    value: secondary_identity,
                    offset: 37,
                },
                curve_identity: None,
            }),
            historical_edge_candidates: Vec::new(),
            historical_face_candidates: Vec::new(),
            resolved_edge_slot: None,
            next_record_index: record_index + 4,
            next_byte_offset: 45,
        },
    )
    .unwrap()
}

pub(super) fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: "stream:placement".into(),
        scope_record_index: Some(7),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "Sketch_42".to_owned(),
        )
        .expect("valid entity ID"),

        visibility: None,
        display_name: None,

        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
        record_index: 20,

        paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "277".to_owned(),
        )
        .unwrap(),
    }
}

/// The histories of a document that binds no scope to one of them.
fn no_scope_histories() -> &'static ScopeHistories {
    static NONE: std::sync::LazyLock<ScopeHistories> =
        std::sync::LazyLock::new(ScopeHistories::default);
    &NONE
}

fn planar_resolution<'a>(
    operands: &'a [DesignEntitySelectionOperand],
    placements: &'a [DesignSketchPlacement],
    curve_identities: &'a [SketchCurveIdentity],
    sketches: &'a [Sketch],
    sketch_entities: &'a [SketchEntity],
) -> SketchProfileResolution<'a> {
    SketchProfileResolution {
        entities: &[],
        histories: &[],
        scope_histories: no_scope_histories(),
        linear_tolerance: 1.0e-7,
        angular_tolerance: 1.0e-9,
        paths: EntitySelectionPathResolution {
            profile_curves: &[],
            operands: Operands::held(operands),
            placements,
            curve_identities,
            sketches,
            sketch_entities,
            spatial_sketches: &[],
            spatial_sketch_entities: &[],
        },
    }
}

fn profile_region_member(curve_primary_id: u32) -> DesignSketchProfileRegionMember {
    DesignSketchProfileRegionMember {
        kind: 3,
        kind_offset: 0,
        curve_primary_id: std::num::NonZeroU32::new(curve_primary_id).expect("curve identity"),
        curve_primary_id_offset: 0,
        curve_secondary_id: None,
        incidence_flag: false,
        incidence_values:
            [cadmpeg_f3d_native::records::topology::sketch_profile::DesignRegionIncidence::try_from(1).unwrap();
                2],
        incidence_words_offset: 0,
    }
}

fn spatial_line(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    primary_id: u64,
    start: Point3,
    end: Point3,
) -> SpatialSketchEntity {
    SpatialSketchEntity::new(
        neutral_sketch_curve_id(sketch, primary_id, 0),
        sketch.clone(),
        SpatialSketchGeometry::line(start, end).unwrap(),
    )
}

fn spatial_profile(
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    primary_ids: &[u64],
) -> SpatialSketchProfile {
    SpatialSketchProfile::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        primary_ids
            .iter()
            .map(|primary_id| SpatialSketchEntityUse {
                entity: neutral_sketch_curve_id(sketch, *primary_id, 0),
                reversed: false,
            })
            .collect(),
    )
    .expect("fixture collection admission")
}

#[test]
fn spatial_extrude_profile_uses_persistent_curve_member_without_history() {
    crate::test_support::with_decode_context(|decode_ctx| {
        let sketch_id =
            cadmpeg_ir::design::ids::SpatialSketchId::mint("f3d:model:spatial-sketch#selection")
                .unwrap();
        let sketch = SpatialSketch {
            id: sketch_id.clone(),
            name: None,
            visible: None,
            profiles: vec![
                spatial_profile(&sketch_id, &[100, 101, 102]),
                spatial_profile(&sketch_id, &[200, 201, 202]),
            ],
            native_ref: None,
        };
        let group = DesignExtrudeSelectionGroup::try_from(
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire {
                id: "f3d:Design/BulkStream.dat:selection-group#9".into(),
                scope_record_index: 7,
                scope_reference_ordinal: 0,
                record_index: 9,
                byte_offset: 0,
                class_tag: "277".to_owned(),
                member_count_offset: 32,
                members: vec![10],
                member_offsets: vec![37],
                opaque_index: 1,
                opaque_index_offset: 47,
                opaque_scalar: 0.0,
                opaque_scalar_offset: 51,
                variant: Some(false),
                typed_references: false,
                paired_class_tag: "277".to_owned(),
                paired_byte_offset: 100,
            },
        )
        .unwrap();
        let mut member = DesignExtrudeSelectionMember::try_new(
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionMemberDraft {
                id: "f3d:Design/BulkStream.dat:selection-member#10".into(),
                group_record_index: group.record_index,
                group_member_ordinal: 0,
                record_index: 10,
                byte_offset: 0,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("278".to_owned())
                    .unwrap(),
                local_id: 200,
                local_id_offset: 21,
                asset_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
                )
                .unwrap(),
                asset_id_offset: 33,
                context_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                    "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
                )
                .unwrap(),
                context_id_offset: 109,
                tail_slot_present: false,
                tail_slot_offset: 0,
                scope_tail: None,
                resolved_geometry: Some(SketchRelationOperand::Curve {
                    record_index: 20,
                    primary_id: 200,
                    secondary_id: 0,
                }),
                operand_identity_ids: Vec::new(),
                historical: None,
                next_record_index: 11,
                next_byte_offset: 190,
            },
        )
        .unwrap();
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = ScopeHistories::default();
        let resolution = ExtrudeProfileResolution {
            entities: &[],
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &scope_histories,
            linear_tolerance: 1.0e-6,
            angular_tolerance: 1.0e-9,
            profile_work: &profile_work,
            ctx: decode_ctx,
        };
        let scoped_resolution = resolution.scoped(&[]);

        assert_eq!(
            resolved_spatial_extrude_profile_selection(
                &group,
                std::slice::from_ref(&member),
                &sketch,
                &[],
                scoped_resolution,
                None,
                None,
            )
            .unwrap(),
            Some(1)
        );

        let mut conflicting_group = group.clone();
        conflicting_group.try_set_members(vec![10, 11]).unwrap();
        let mut conflicting_member = member.clone();
        conflicting_member.id = "f3d:Design/BulkStream.dat:selection-member#11".into();
        conflicting_member.group_member_ordinal = 1;
        let mut draft = conflicting_member.into_draft();
        draft.record_index = 11;

        conflicting_member =
            cadmpeg_f3d_native::records::topology::extrude_selection::DesignExtrudeSelectionMember::try_new(
                draft,
            )
            .unwrap();
        conflicting_member.local_id = 100;
        conflicting_member.resolved_geometry = Some(SketchRelationOperand::Curve {
            record_index: 21,
            primary_id: 100,
            secondary_id: 0,
        });
        assert_eq!(
            resolved_spatial_extrude_profile_selection(
                &conflicting_group,
                &[member.clone(), conflicting_member],
                &sketch,
                &[],
                scoped_resolution,
                None,
                None,
            )
            .unwrap(),
            None
        );

        member.resolved_geometry = None;
        assert_eq!(
            resolved_spatial_extrude_profile_selection(
                &group,
                std::slice::from_ref(&member),
                &sketch,
                &[],
                scoped_resolution,
                None,
                None,
            )
            .unwrap(),
            None
        );
        let single_profile = SpatialSketch {
            profiles: vec![sketch.profiles[0].clone()],
            ..sketch
        };
        assert_eq!(
            resolved_spatial_extrude_profile_selection(
                &group,
                &[member],
                &single_profile,
                &[],
                scoped_resolution,
                None,
                None,
            )
            .unwrap(),
            Some(0)
        );
    });
}

#[test]
fn loft_spatial_profile_regions_collapse_coincident_curve_revisions() {
    let placement = placement();
    let sketch_id = neutral_spatial_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 0),
        stream_sketch_curve(31, 200, 0),
        stream_sketch_curve(32, 201, 0),
    ];
    let entity_id = |primary| neutral_sketch_curve_id(&sketch_id, primary, 0);
    let circle = |primary, radius, normal| {
        SpatialSketchEntity::new(
            entity_id(primary),
            sketch_id.clone(),
            SpatialSketchGeometry::circle(
                Point3::new(0.0, 0.0, 0.0),
                normal,
                Vector3::new(1.0, 0.0, 0.0),
                Length::new(radius).unwrap(),
            )
            .unwrap(),
        )
    };
    let spatial_entities = [
        circle(100, 2.0, Vector3::new(0.0, 0.0, 1.0)),
        circle(200, 1.0, Vector3::new(0.0, 0.0, 1.0)),
        circle(201, 1.0, Vector3::new(0.0, 0.0, -1.0)),
    ];
    let profile = |primary| {
        SpatialSketchProfile::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            vec![SpatialSketchEntityUse {
                entity: entity_id(primary),
                reversed: false,
            }],
        )
        .expect("fixture collection admission")
    };
    let spatial_sketches = [SpatialSketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        profiles: vec![profile(100), profile(200), profile(201)],
        native_ref: None,
    }];
    let profile_operand = DesignSketchProfileOperand::try_new(
        cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperandDraft {
            sketch_absent: false,
            text_record_index: None,
            selection_unread: false,
            scope_reference_ordinal: 0,
            record_index: 10,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "300".to_owned(),
            )
            .unwrap(),
            asset_id: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
            )
            .unwrap(),
            asset_id_offset: 32,
            entity_id: placement.entity_id.clone(),
            entity_reference_offset: 80,
            compact_tail_flags: None,
            region_selection: Some(DesignSketchProfileRegionSelection {
                atomic_regions: Vec::new(),
                record_index: 13,
                byte_offset: 0,
                class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                    "303".to_owned(),
                )
                .unwrap(),
                region_count_offset: 0,
                regions: vec![
                    DesignSketchProfileRegion {
                        member_count_offset: 0,
                        region_ordinal: 0,
                        hole: false,
                        members: vec![profile_region_member(100)],
                    },
                    DesignSketchProfileRegion {
                        member_count_offset: 0,
                        region_ordinal: 1,
                        hole: false,
                        members: vec![
                            profile_region_member(200),
                            profile_region_member(201),
                            profile_region_member(200),
                        ],
                    },
                ],
                companion_class_tag:
                    cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                        "304".to_owned(),
                    )
                    .unwrap(),
                companion_byte_offset: 0,
            }),
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "301".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 160,
        },
    )
    .unwrap();
    let placements = [placement];
    let resolution = SketchProfileResolution {
        entities: &[],
        histories: &[],
        scope_histories: &ScopeHistories::default(),
        linear_tolerance: 1.0e-7,
        angular_tolerance: 1.0e-9,
        paths: EntitySelectionPathResolution {
            profile_curves: &[],
            operands: Operands::held(&[]),
            placements: &placements,
            curve_identities: &curves,
            sketches: &[],
            sketch_entities: &[],
            spatial_sketches: &spatial_sketches,
            spatial_sketch_entities: &spatial_entities,
        },
    };

    assert_eq!(
        resolved_spatial_sketch_profile_regions(
            "stream",
            &profile_operand,
            &spatial_sketches[0],
            &resolution
        ),
        Some(vec![0, 1])
    );

    let mut annulus = profile_operand.clone();
    annulus.region_selection.as_mut().unwrap().regions[1].region_ordinal = 0;
    assert!(resolved_spatial_sketch_profile_regions(
        "stream",
        &annulus,
        &spatial_sketches[0],
        &resolution
    )
    .is_none());

    let mut partial = profile_operand.clone();
    partial.region_selection.as_mut().unwrap().regions[0].members[0].incidence_values = [
        cadmpeg_f3d_native::records::topology::sketch_profile::DesignRegionIncidence::try_from(3)
            .unwrap(),
        cadmpeg_f3d_native::records::topology::sketch_profile::DesignRegionIncidence::try_from(12)
            .unwrap(),
    ];
    assert!(resolved_spatial_sketch_profile_regions(
        "stream",
        &partial,
        &spatial_sketches[0],
        &resolution
    )
    .is_none());

    let whole_sketch_operand = DesignSketchProfileOperand::try_new(
        cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperandDraft {
            sketch_absent: false,
            text_record_index: None,
            selection_unread: false,
            compact_tail_flags: None,
            region_selection: None,
            ..profile_operand.clone().into_draft()
        },
    )
    .unwrap();
    assert_eq!(
        resolved_spatial_sketch_profile_regions(
            "stream",
            &whole_sketch_operand,
            &spatial_sketches[0],
            &resolution
        ),
        None
    );
    assert_eq!(
        spatial_profile_containing_entity(&spatial_sketches[0], &entity_id(100)),
        Some(0)
    );
    let repeated_profile = SpatialSketch {
        profiles: vec![profile(100), profile(100)],
        ..spatial_sketches[0].clone()
    };
    assert_eq!(
        spatial_profile_containing_entity(&repeated_profile, &entity_id(100)),
        None
    );

    let mut noncoincident_entities = spatial_entities.to_vec();
    let SpatialSketchGeometry::Circle { center, .. } = &mut noncoincident_entities[2].geometry
    else {
        panic!("unexpected branch")
    };
    *center = cadmpeg_ir::scalar::FinitePoint3::new(Point3 {
        x: 0.1,
        ..center.get()
    })
    .unwrap();
    let noncoincident_resolution = SketchProfileResolution {
        paths: EntitySelectionPathResolution {
            spatial_sketch_entities: &noncoincident_entities,
            ..resolution.paths
        },
        ..resolution
    };
    assert_eq!(
        resolved_spatial_sketch_profile_regions(
            "stream",
            &profile_operand,
            &spatial_sketches[0],
            &noncoincident_resolution
        ),
        None
    );
}

#[test]
fn loft_multi_member_planar_entity_path_preserves_order_and_requires_complete_proof() {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 101),
        stream_sketch_curve(31, 200, 201),
    ];
    let sketch_entities = [
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch, 100, 101),
            sketch.clone(),
            SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        SketchEntity::new(
            neutral_sketch_curve_id(&sketch, 200, 201),
            sketch.clone(),
            SketchGeometry::line(Point2::new(1.0, 0.0), Point2::new(1.0, 1.0)).unwrap(),
        ),
    ];
    let sketches = [Sketch {
        id: sketch.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }];
    let group = group();
    let operands = [operand(10, 0, 100), operand(11, 1, 200)];
    let placement_list = [placement];
    let resolution = planar_resolution(
        &operands,
        &placement_list,
        &curves,
        &sketches,
        &sketch_entities,
    );
    assert_eq!(
        resolve_entity_selection_path(&group, &resolution.paths),
        Some(
            PathCurves::sketch(
                sketch.clone(),
                vec![
                    neutral_sketch_curve_id(&sketch, 100, 101),
                    neutral_sketch_curve_id(&sketch, 200, 201),
                ],
            )
            .unwrap()
        )
    );

    let mut mixed_operands = operands.to_vec();
    mixed_operands[1].primary_identity = 43;
    let mixed_resolution = planar_resolution(
        &mixed_operands,
        &placement_list,
        &curves,
        &sketches,
        &sketch_entities,
    );
    assert!(resolve_entity_selection_path(&group, &mixed_resolution.paths).is_none());

    let incomplete_resolution = planar_resolution(
        &operands,
        &placement_list,
        &curves[..1],
        &sketches,
        &sketch_entities,
    );
    assert!(resolve_entity_selection_path(&group, &incomplete_resolution.paths).is_none());
}

#[test]
fn entity_selection_profile_requires_unique_profile_membership() {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = [
        stream_sketch_curve(30, 100, 101),
        stream_sketch_curve(31, 200, 201),
    ];
    let curve_ids = curves
        .iter()
        .map(|curve| neutral_sketch_curve_id(&sketch, curve.primary_id.get(), curve.secondary_id))
        .collect::<Vec<_>>();
    let unselected = SketchEntityId::mint("synthetic:test:sketch-entity#unselected").unwrap();
    let sketch_entities = [
        SketchEntity::new(
            curve_ids[0].clone(),
            sketch.clone(),
            SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).unwrap(),
        ),
        SketchEntity::new(
            curve_ids[1].clone(),
            sketch.clone(),
            SketchGeometry::line(Point2::new(1.0, 0.0), Point2::new(0.0, 0.0)).unwrap(),
        ),
        SketchEntity::new(
            unselected.clone(),
            sketch.clone(),
            SketchGeometry::point(Point2::new(2.0, 0.0)).unwrap(),
        ),
    ];
    let mut sketches = [Sketch {
        id: sketch.clone(),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: vec![
            vec![SketchEntityUse {
                entity: unselected,
                reversed: false,
            }],
            curve_ids
                .iter()
                .cloned()
                .map(|entity| SketchEntityUse {
                    entity,
                    reversed: false,
                })
                .collect(),
        ],
        native_ref: None,
    }];
    let mut group = group();
    group.operand_role =
        cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole::Other(
            DesignOperandRole::PROFILE,
        );
    let operands = [operand(10, 0, 100), operand(11, 1, 200)];
    let resolution = EntitySelectionPathResolution {
        profile_curves: &[],
        operands: Operands::held(&operands),
        placements: std::slice::from_ref(&placement),
        curve_identities: &curves,
        sketches: &sketches,
        sketch_entities: &sketch_entities,
        spatial_sketches: &[],
        spatial_sketch_entities: &[],
    };
    assert_eq!(
        resolve_entity_selection_profile(&group, &resolution),
        Some(crate::design::profiles::ProfileRef::Planar(
            crate::design::profiles::PlanarProfileRef::sketch_profiles(sketch.clone(), vec![1],)
                .unwrap()
        ))
    );

    sketches[0].profiles[0].push(SketchEntityUse {
        entity: curve_ids[0].clone(),
        reversed: false,
    });
    let ambiguous_resolution = EntitySelectionPathResolution {
        profile_curves: &[],
        operands: Operands::held(&operands),
        placements: std::slice::from_ref(&placement),
        curve_identities: &curves,
        sketches: &sketches,
        sketch_entities: &sketch_entities,
        spatial_sketches: &[],
        spatial_sketch_entities: &[],
    };
    assert!(resolve_entity_selection_profile(&group, &ambiguous_resolution).is_none());
}

#[test]
fn historical_points_on_profile_boundaries_are_ambiguous() {
    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entity_id = SketchEntityId::mint("synthetic:test:id#line").unwrap();
    let mut sketch = Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(10.0, 20.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: vec![vec![SketchEntityUse {
            entity: entity_id.clone(),
            reversed: false,
        }]],
        native_ref: None,
    };
    let entity = SketchEntity::new(
        entity_id,
        sketch_id,
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(2.0, 0.0)).unwrap(),
    );
    let point = Point3::new(11.0, 20.0, 9.0);
    let profile_work = ProfileGeometryWork::new();
    assert_eq!(
        region_containing_points(
            &sketch,
            std::slice::from_ref(&entity),
            &[point],
            1.0e-6,
            &profile_work
        ),
        None
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| {
            crate::design::profile_select::selection_containing_points(
                &sketch,
                std::slice::from_ref(&entity),
                &[point],
                1.0e-6,
                &profile_work,
                decode_ctx,
            )
        })
        .unwrap(),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0]))
    );

    let mut branched_sketch = sketch.clone();
    let start_branch_id = SketchEntityId::mint("synthetic:test:id#start-branch").unwrap();
    let end_branch_id = SketchEntityId::mint("synthetic:test:id#end-branch").unwrap();
    branched_sketch.profiles.extend([
        vec![SketchEntityUse {
            entity: start_branch_id.clone(),
            reversed: false,
        }],
        vec![SketchEntityUse {
            entity: end_branch_id.clone(),
            reversed: false,
        }],
    ]);
    let branch_entity = |id, start, end| {
        SketchEntity::new(
            id,
            branched_sketch.id.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
    };
    let branched_entities = [
        entity.clone(),
        branch_entity(
            start_branch_id,
            Point2::new(0.0, 0.0),
            Point2::new(0.0, 1.0),
        ),
        branch_entity(end_branch_id, Point2::new(2.0, 0.0), Point2::new(2.0, 1.0)),
    ];
    let endpoints = [Point3::new(10.0, 20.0, 5.0), Point3::new(12.0, 20.0, 5.0)];
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| {
            crate::design::profile_select::selection_containing_points(
                &branched_sketch,
                &branched_entities,
                &endpoints,
                1.0e-6,
                &profile_work,
                decode_ctx,
            )
        })
        .unwrap(),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0]))
    );

    sketch.profiles.push(sketch.profiles[0].clone());
    assert_eq!(
        region_containing_points(
            &sketch,
            std::slice::from_ref(&entity),
            &[point],
            1.0e-6,
            &profile_work
        ),
        None
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| {
            crate::design::profile_select::selection_containing_points(
                &sketch,
                std::slice::from_ref(&entity),
                &[point],
                1.0e-6,
                &profile_work,
                decode_ctx,
            )
        })
        .unwrap(),
        None
    );
}

#[test]
fn inserted_cylinder_selects_its_exact_circular_sketch_profile() {
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCoedge, AsmHistoricalCylinder, AsmHistoricalEdge,
        AsmHistoricalPoint, AsmHistoricalRelation, AsmHistoricalTopology,
    };

    let sketch_id = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let circle_id = SketchEntityId::mint("synthetic:test:id#circle").unwrap();
    let circle = SketchEntity::new(
        circle_id.clone(),
        sketch_id.clone(),
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(2.0).unwrap()).unwrap(),
    );
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: crate::design::sketches::SketchFrame::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles: vec![vec![SketchEntityUse {
            entity: circle_id,
            reversed: false,
        }]],
        native_ref: None,
    };
    let topology = AsmHistoricalTopology {
        faces: vec![10].into(),
        loops: vec![11].into(),
        coedges: vec![12, 13, 14].into(),
        edges: vec![20, 21, 22].into(),
        vertices: vec![30, 31, 32].into(),
        points: vec![40, 41, 42].into(),
        surfaces: vec![50].into(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: 10,
            member_refs: vec![11],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 11,
            member_refs: vec![12, 13, 14],
        }]
        .into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 12,
                owner_loop: 11,
                edge: 20,
                next: 13,
                previous: 14,
                radial_next: 12,
            },
            AsmHistoricalCoedge {
                coedge: 13,
                owner_loop: 11,
                edge: 21,
                next: 14,
                previous: 12,
                radial_next: 13,
            },
            AsmHistoricalCoedge {
                coedge: 14,
                owner_loop: 11,
                edge: 22,
                next: 12,
                previous: 13,
                radial_next: 14,
            },
        ]
        .into(),
        edge_vertices: vec![
            AsmHistoricalEdge {
                edge: 20,
                start_vertex: 30,
                end_vertex: 31,
            },
            AsmHistoricalEdge {
                edge: 21,
                start_vertex: 31,
                end_vertex: 32,
            },
            AsmHistoricalEdge {
                edge: 22,
                start_vertex: 32,
                end_vertex: 30,
            },
        ]
        .into(),
        face_surfaces: vec![AsmHistoricalCarrierBinding {
            entity: 10,
            carrier: 50,
        }]
        .into(),
        vertex_points: vec![
            AsmHistoricalCarrierBinding {
                entity: 30,
                carrier: 40,
            },
            AsmHistoricalCarrierBinding {
                entity: 31,
                carrier: 41,
            },
            AsmHistoricalCarrierBinding {
                entity: 32,
                carrier: 42,
            },
        ]
        .into(),
        point_positions: vec![
            AsmHistoricalPoint {
                point: 40,
                position: Point3::new(2.0, 0.0, 0.0),
            },
            AsmHistoricalPoint {
                point: 41,
                position: Point3::new(0.0, 2.0, 1.0),
            },
            AsmHistoricalPoint {
                point: 42,
                position: Point3::new(-2.0, 0.0, 0.0),
            },
        ]
        .into(),
        surface_cylinders: vec![AsmHistoricalCylinder {
            surface: 50,
            origin: Point3::new(0.0, 0.0, 3.0),
            axis: Vector3::new(0.0, 0.0, 1.0),
            radius: 2.0,
        }]
        .into(),
        ..AsmHistoricalTopology::default()
    };

    assert_eq!(
        crate::design::profile_select::inserted_cylindrical_profile_selection(
            &sketch,
            std::slice::from_ref(&circle),
            &topology,
            &cadmpeg_f3d_native::history_records::face_points::FacePoints::new(&topology),
            10,
            1.0e-6,
            1.0e-9,
        ),
        Some(crate::design::profile_select::ResolvedProfileSelection::Loops(vec![0]))
    );
    let mut tilted = topology;
    tilted.surface_cylinders[0].axis = Vector3::new(0.0, 1.0, 0.0);
    assert_eq!(
        crate::design::profile_select::inserted_cylindrical_profile_selection(
            &sketch,
            std::slice::from_ref(&circle),
            &tilted,
            &cadmpeg_f3d_native::history_records::face_points::FacePoints::new(&tilted),
            10,
            1.0e-6,
            1.0e-9,
        ),
        None
    );
}

mod after_state_picks;
mod body_circle_rings;
mod carrier_boundaries;

fn linked_state(
    state_id: i64,
    previous_state_id: Option<i64>,
    topology: cadmpeg_f3d_native::history_records::AsmHistoricalTopologyDelta,
) -> cadmpeg_f3d_native::history_records::AsmDeltaState {
    cadmpeg_f3d_native::history_records::AsmDeltaState {
        id: format!("f3d:history:state#{state_id}"),
        parent: "f3d:history".into(),
        byte_offset: 0,
        state_id,
        version_flag: 1,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: 0,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition: previous_state_id.map(|previous_state_id| {
            cadmpeg_f3d_native::history_records::AsmHistoricalTransition {
                geometry_unchanged: false,
                previous_state_id: Some(previous_state_id),
                records: cadmpeg_f3d_native::history_records::AsmHistoricalEntityDelta::default(),
                topology,
                record_revisions: Vec::new(),
                rows: cadmpeg_f3d_native::history_records::AsmHistoricalRowsDelta::default(),
            }
        }),
    }
}
