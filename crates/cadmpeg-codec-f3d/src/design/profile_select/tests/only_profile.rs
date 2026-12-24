// SPDX-License-Identifier: Apache-2.0
//! The only profile of a spatial sketch and the curves that a selection names.

use std::collections::HashMap;

use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    resolved_spatial_extrude_profile_selection, ExtrudeProfileResolution,
    ScopedExtrudeProfileResolution,
};
use crate::design::sketches::{
    SpatialSketch, SpatialSketchEntity, SpatialSketchEntityUse, SpatialSketchGeometry,
    SpatialSketchProfile,
};
use crate::ids::neutral_spatial_sketch_curve_id;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_relations::SketchRelationOperand;
use crate::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember,
};
use cadmpeg_ir::math::{Point3, Vector3};

/// A Sketch whose only profile is a full ellipse or circle, beside an arc and
/// a line that close a region but form no profile. A member that matches the
/// arc or the line does not select that only profile, whether or not it
/// resolves to one record. A member has no resolved record when several curves
/// carry its identity, and when its scope has no sketch-profile frame.
#[test]
fn spatial_extrude_member_outside_the_only_profile_selects_nothing() {
    use cadmpeg_ir::scalar::{Angle, Length, PositiveLength};

    crate::test_support::with_decode_context(|decode_ctx| {
        let sketch_id =
            cadmpeg_ir::design::ids::SpatialSketchId::mint("f3d:model:spatial-sketch#d-shape")
                .unwrap();
        let center = Point3::new(10.0, 0.0, 0.0);
        let normal = Vector3::new(0.0, 0.0, 1.0);
        let reference = Vector3::new(1.0, 0.0, 0.0);
        let full_curves = [
            SpatialSketchGeometry::ellipse(
                center,
                [reference, Vector3::new(0.0, 1.0, 0.0)],
                [
                    PositiveLength::new(2.0).unwrap(),
                    PositiveLength::new(1.0).unwrap(),
                ],
                None,
            ),
            SpatialSketchGeometry::circle(center, normal, reference, Length::new(2.0).unwrap()),
        ];
        let group = DesignExtrudeSelectionGroup::try_from(
            crate::records::topology::extrude_selection::DesignExtrudeSelectionGroupWire {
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
            crate::records::topology::extrude_selection::DesignExtrudeSelectionMemberDraft {
                id: "f3d:Design/BulkStream.dat:selection-member#10".into(),
                group_record_index: group.record_index,
                group_member_ordinal: 0,
                record_index: 10,
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("278".to_owned())
                    .unwrap(),
                local_id: 100,
                local_id_offset: 21,
                asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
                )
                .unwrap(),
                asset_id_offset: 33,
                context_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
                )
                .unwrap(),
                context_id_offset: 109,
                tail_slot_present: false,
                tail_slot_offset: 0,
                scope_tail: None,
                resolved_geometry: None,
                operand_identity_ids: Vec::new(),
                historical: None,
                next_record_index: 11,
                next_byte_offset: 190,
            },
        )
        .unwrap();
        let profile_work = ProfileGeometryWork::new();
        let scope_histories = HashMap::new();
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

        for full_curve in full_curves {
            let curve = |record_index: u32, primary_id, secondary_id| SketchCurveIdentity {
                id: format!("f3d:Design/BulkStream.dat:curve#{record_index}"),
                record_index,
                owner_reference: Some(42),
                geometry_group: None,
                class_tag: crate::records::references::DesignClassTag::try_from("301".to_owned())
                    .unwrap(),
                byte_offset: u64::from(record_index),
                geometry_offset: 100,
                entity_genesis: None,
                primary_id: std::num::NonZeroU64::new(primary_id).unwrap(),
                secondary_id,
                geometry: None,
                planar_z_noise: None,
                tail_marker: None,
                construction: None,
                fixed: None,
            };
            // The full curve carries the identity of the arc as its secondary
            // identity.
            let curves = [curve(20, 100, 0), curve(21, 101, 0), curve(22, 200, 100)];
            let entity = |ordinal: usize, geometry: Option<SpatialSketchGeometry>| {
                SpatialSketchEntity::new(
                    neutral_spatial_sketch_curve_id(
                        &sketch_id,
                        curves[ordinal].primary_id.get(),
                        curves[ordinal].secondary_id,
                    ),
                    sketch_id.clone(),
                    geometry.unwrap(),
                )
                .with_native_ref(Some(curves[ordinal].id.clone()))
            };
            let entities = [
                entity(
                    0,
                    SpatialSketchGeometry::arc(
                        Point3::new(0.0, 0.0, 0.0),
                        normal,
                        reference,
                        Length::new(1.0).unwrap(),
                        [
                            Angle::new(0.0).unwrap(),
                            Angle::new(std::f64::consts::PI).unwrap(),
                        ],
                    ),
                ),
                entity(
                    1,
                    SpatialSketchGeometry::line(
                        Point3::new(-1.0, 0.0, 0.0),
                        Point3::new(1.0, 0.0, 0.0),
                    ),
                ),
                entity(2, full_curve),
            ];
            let full_curve_id = entities[2].id().clone();
            let sketch = SpatialSketch {
                id: sketch_id.clone(),
                name: None,
                visible: None,
                profiles: vec![SpatialSketchProfile::new(
                    center,
                    normal,
                    reference,
                    vec![SpatialSketchEntityUse {
                        entity: full_curve_id,
                        reversed: false,
                    }],
                )
                .expect("fixture collection admission")],
                native_ref: None,
            };
            let mut selection = |local_id, resolved: Option<usize>| {
                member.local_id = local_id;
                member.resolved_geometry = resolved.map(|ordinal| SketchRelationOperand::Curve {
                    record_index: curves[ordinal].record_index,
                    primary_id: curves[ordinal].primary_id.get(),
                    secondary_id: curves[ordinal].secondary_id,
                });
                resolved_spatial_extrude_profile_selection(
                    &group,
                    std::slice::from_ref(&member),
                    &sketch,
                    &curves,
                    ScopedExtrudeProfileResolution {
                        spatial_entities: &entities,
                        ..scoped_resolution
                    },
                    None,
                    None,
                )
                .unwrap()
            };
            assert_eq!(selection(101, Some(1)), None);
            assert_eq!(selection(200, Some(2)), Some(0));
            // Without a resolved record.
            assert_eq!(selection(101, None), None);
            assert_eq!(selection(200, None), Some(0));
            // The arc and the full curve both carry this identity.
            assert_eq!(selection(100, None), None);
            // A member that matches no curve of the Sketch leaves the only
            // profile as the selection.
            assert_eq!(selection(900, None), Some(0));
        }
    });
}
