// SPDX-License-Identifier: Apache-2.0
//! The section of a Sweep whose sketch-profile operand names a spatial Sketch.

use super::super::{bind_scope_sketch_profiles, ScopeProfile};
use super::*;
use crate::design::profiles::ProfileRef;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignSweepScope,
};
use cadmpeg_f3d_native::records::identity::Located;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperandDraft;

const OPERAND: u32 = 10;
const CIRCLES: [(u32, f64); 2] = [(100, 0.0), (200, 5.0)];

/// A sketch-profile operand that selects one region for each of `outlines`.
fn sketch_operand(
    placement: &DesignSketchPlacement,
    outlines: &[u32],
) -> DesignSketchProfileOperand {
    let class = |tag: &str| DesignClassTag::try_from(tag.to_owned()).unwrap();
    let regions =
        outlines
            .iter()
            .zip(0..)
            .map(|(primary, region_ordinal)| DesignSketchProfileRegion {
                member_count_offset: 0,
                region_ordinal,
                hole: false,
                members: vec![profile_region_member(*primary)],
            });
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: 0,
        record_index: OPERAND,
        byte_offset: 0,
        class_tag: class("300"),
        asset_id: DesignRelaxedGuidText::try_from(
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
            class_tag: class("303"),
            region_count_offset: 0,
            regions: regions.collect(),
            companion_class_tag: class("304"),
            companion_byte_offset: 0,
        }),
        paired_class_tag: class("301"),
        paired_byte_offset: 160,
    })
    .unwrap()
}

fn profile_group(record: u32, role: DesignOperandRole) -> DesignConstructionOperandGroup {
    let mut group = group();
    group.id = format!("stream:group-{record}");
    group.record_index = record;
    group.operand_role = DesignConstructionOperandRole::Other(role);
    group
        .try_set_members(vec![Located {
            value: OPERAND,
            offset: 0,
        }])
        .unwrap();
    group
}

/// The section of a Sweep whose profile group has one member that selects
/// `outlines` in a spatial Sketch of two separate circles, and the codes of
/// its losses.
fn section(outlines: &[u32], guide: bool) -> (Option<ProfileRef>, Vec<String>) {
    let placement = placement();
    let id = neutral_spatial_sketch_id(&placement);
    let operand = sketch_operand(&placement, outlines);
    let curves = [
        stream_sketch_curve(30, 100, 0),
        stream_sketch_curve(31, 200, 0),
    ];
    let entities = CIRCLES.map(|(primary, x)| {
        let circle = SpatialSketchGeometry::circle(
            Point3::new(x, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(1.0).unwrap(),
        );
        SpatialSketchEntity::new(
            neutral_sketch_curve_id(&id, u64::from(primary), 0),
            id.clone(),
            circle.unwrap(),
        )
    });
    let sketches = [SpatialSketch {
        id: id.clone(),
        name: None,
        visible: None,
        profiles: CIRCLES
            .iter()
            .map(|(primary, _)| spatial_profile(&id, &[u64::from(*primary)]))
            .collect(),
        native_ref: None,
    }];
    let placements = [placement];
    let resolution = SketchProfileResolution {
        paths: EntitySelectionPathResolution {
            spatial_sketches: &sketches,
            spatial_sketch_entities: &entities,
            ..planar_resolution(&[], &placements, &curves, &[], &[]).paths
        },
        ..planar_resolution(&[], &placements, &curves, &[], &[])
    };
    let sweep = DesignParameterScope::try_empty(
        "stream:scope",
        DesignScopePayload::Sweep(Some(DesignSweepScope {
            sweep_profile: Some(operand),
            ..DesignSweepScope::default()
        })),
        7,
    )
    .unwrap();
    let mut groups = vec![profile_group(9, DesignOperandRole::PROFILE)];
    if guide {
        groups.push(profile_group(12, DesignOperandRole::FACES));
    }
    let mut bound = bind_scope_sketch_profiles(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ProfileGeometryWork::new(),
        (std::slice::from_ref(&sweep), &groups),
        &resolution,
        ScopeProfile::Sweep,
    )
    .unwrap();
    assert!(bound.profiles.is_empty());
    let codes = bound
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    let key = ("stream".to_owned(), 7, 9);
    (bound.loft_sections.remove(&key), codes)
}

#[test]
fn a_sweep_section_in_a_spatial_sketch_is_the_loop_that_it_selects() {
    let sketch = neutral_spatial_sketch_id(&placement());
    let expected = ProfileRef::spatial_sketch_profiles(sketch, vec![1]).unwrap();
    assert_eq!(section(&[200], false), (Some(expected), Vec::new()));
}

#[test]
fn a_sweep_section_of_two_spatial_loops_stays_native_in_its_sketch() {
    let sketch = neutral_spatial_sketch_id(&placement());
    let group = vec!["stream:group-9".to_owned()];
    let expected = ProfileRef::spatial_sketch_selection(sketch, group).unwrap();
    let unresolved = F3dLossCode::FeatureProfileRegionUnresolved.kind();
    assert_eq!(
        section(&[100, 200], false),
        (Some(expected), vec![unresolved.to_string()])
    );
}

#[test]
fn a_sweep_with_a_guide_surface_takes_no_section_from_its_carrier() {
    assert_eq!(section(&[200], true), (None, Vec::new()));
}
