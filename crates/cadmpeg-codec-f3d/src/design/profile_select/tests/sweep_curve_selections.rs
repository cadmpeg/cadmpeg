// SPDX-License-Identifier: Apache-2.0
//! Sweeps whose profile group holds curve selections or a counted operand.

use super::super::{
    bind_scope_sketch_profiles, EntitySelectionPathResolution, ProfileGeometryWork, ScopeProfile,
    SketchProfileResolution,
};
use super::coincident_losses::{line, profile_group, sketch_of, OWNER, STREAM};
use super::typed_regions::union_groups::grouped_selection;
use crate::design::decode::operands::sketch_profiles::parse_sketch_profile;
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketches::SketchGeometry;
use crate::history::swept_selections::{bind_operand_regions, OperandSources};
use crate::loss::F3dLossCode;
use crate::record_ids::neutral_feature_id;
use crate::test_support::multiple_profiles::fixture_with_member_ring;
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::swept_selection::DesignSelectedProfile;
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileRegionGroup,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use std::collections::{BTreeSet, HashMap};

const SCOPE: u32 = 8;
const GROUP: u32 = 9;
const MEMBER: u32 = 100;

type Entry = (u64, [u32; 3]);

fn exterior(entries: &[Entry]) -> Vec<DesignProfileCurveLoop> {
    let entry = |&(primary_id, entry_fields): &Entry| DesignProfileCurveEntry {
        primary_id,
        entry_fields,
        ..DesignProfileCurveEntry::default()
    };
    vec![DesignProfileCurveLoop {
        outer: true,
        entries: entries.iter().map(entry).collect(),
    }]
}

/// The curves that bound each region of the section, counted from one, and the
/// losses of the Sweep that picks `picked` in the Sketch of `shapes`.
fn sections(
    shapes: Vec<SketchGeometry>,
    picked: DesignProfileRegionGroup,
) -> (Vec<BTreeSet<usize>>, Vec<String>) {
    let (placements, sketches, entities, curves) = sketch_of(shapes);
    let mut selection = grouped_selection(MEMBER, 0, vec![picked]);
    selection.id = format!("{STREAM}:profile-{MEMBER}");
    selection.scope_record_index = SCOPE;
    selection.group_record_index = GROUP;
    selection.owner_text = OWNER.to_string();
    let groups = [profile_group(SCOPE, GROUP, MEMBER)];
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#{SCOPE}"),
        DesignScopePayload::Sweep(None),
        SCOPE,
    )
    .unwrap();
    let resolution = SketchProfileResolution {
        paths: EntitySelectionPathResolution {
            profile_curves: std::slice::from_ref(&selection),
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &entities)
    };
    let work = ProfileGeometryWork::new();
    let bound = bind_scope_sketch_profiles(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &work,
        (std::slice::from_ref(&scope), &groups),
        &resolution,
        ScopeProfile::Sweep,
    )
    .unwrap();
    let losses = bind_operand_regions(
        std::slice::from_mut(&mut scope),
        &OperandSources {
            groups: &groups,
            faces: &[],
            profiles: &HashMap::new(),
            loft_sections: &bound.loft_sections,
            placements: &placements,
            curves: &curves,
            sketches: &sketches,
            spatial_sketches: &[],
            entities: &entities,
            trimmed: &crate::design::trimmed_regions::TrimmedRegions::within(1.0e-7),
            linear_tolerance: 1.0e-7,
            work: &work,
        },
    );
    assert!(losses.is_empty(), "{losses:?}");
    let ordinal = |id: &SketchEntityId| {
        1 + entities
            .iter()
            .position(|entity| entity.id() == id)
            .unwrap()
    };
    let regions = match scope.group_profiles.as_slice() {
        [] => Vec::new(),
        [held] => {
            assert_eq!(held.group_record_index, GROUP);
            let DesignSelectedProfile::Regions(selected) = &held.selected else {
                panic!("regions of the Sketch: {held:?}");
            };
            assert_eq!(selected.sketch, sketches[0].id);
            assert!(selected.regions.iter().all(|held| held.holes.is_empty()));
            selected
                .regions
                .iter()
                .map(|held| {
                    held.outer
                        .iter()
                        .map(|used| ordinal(&used.entity))
                        .collect()
                })
                .collect()
        }
        held => panic!("one profile group: {held:?}"),
    };
    let codes = bound
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    (regions, codes)
}

fn whole(curves: &[u64]) -> Vec<Entry> {
    curves.iter().map(|curve| (*curve, [0, 1, 1])).collect()
}

#[test]
fn a_sweep_takes_the_circle_that_its_curve_selection_names() {
    let circle = SketchGeometry::circle(
        cadmpeg_ir::math::Point2::new(3.0, 1.0),
        cadmpeg_ir::scalar::Length::new(0.5).unwrap(),
    )
    .unwrap();
    let picked = DesignProfileRegionGroup {
        region: exterior(&whole(&[1])),
        ..DesignProfileRegionGroup::default()
    };
    assert_eq!(
        sections(vec![circle], picked),
        (vec![BTreeSet::from([1])], Vec::new())
    );
}

/// Two coincident lines divide a rectangle. One of them runs past it on both
/// sides, so that the rectangle has the second of its three pieces. The first
/// region is the rectangle, and the further regions are its two parts, each
/// with both lines.
#[test]
fn a_sweep_takes_both_parts_of_a_divided_rectangle() {
    let shapes = vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (3.0, 0.0)),
        line((3.0, 0.0), (3.0, 1.0)),
        line((3.0, 1.0), (2.0, 1.0)),
        line((2.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
        line((2.0, -1.0), (2.0, 3.0)),
        line((2.0, 0.0), (2.0, 1.0)),
    ];
    let part = |curves: &[u64], reversed: u32| {
        let mut entries = whole(curves);
        entries.extend([(7, [reversed, 2, 3]), (8, [reversed, 1, 1])]);
        exterior(&entries)
    };
    let picked = DesignProfileRegionGroup {
        region: exterior(&whole(&[1, 2, 3, 4, 5, 6])),
        further: vec![part(&[1, 5, 6], 0), part(&[2, 3, 4], 1)],
        ..DesignProfileRegionGroup::default()
    };
    let (regions, codes) = sections(shapes, picked);
    let divider = BTreeSet::from([7, 8]);
    let own: BTreeSet<BTreeSet<usize>> = regions
        .iter()
        .map(|curves| curves.difference(&divider).copied().collect())
        .collect();
    assert_eq!(
        own,
        BTreeSet::from([BTreeSet::from([1, 5, 6]), BTreeSet::from([2, 3, 4])])
    );
    assert!(
        regions.len() == 2 && regions.iter().all(|curves| curves.len() == 4),
        "{regions:?}"
    );
    let unresolved = F3dLossCode::FeatureProfileRegionUnresolved
        .kind()
        .to_string();
    assert!(!codes.contains(&unresolved), "{codes:?}");
}

#[test]
fn a_sweep_whose_curve_selection_closes_no_ring_has_a_loss() {
    let shapes = vec![line((0.0, 0.0), (1.0, 0.0)), line((5.0, 0.0), (6.0, 0.0))];
    let picked = DesignProfileRegionGroup {
        region: exterior(&whole(&[1, 2])),
        ..DesignProfileRegionGroup::default()
    };
    let unresolved = F3dLossCode::FeatureProfileRegionUnresolved.kind();
    assert_eq!(
        sections(shapes, picked),
        (Vec::new(), vec![unresolved.to_string()])
    );
}

/// The fifth curve was moved away after the pick.
#[test]
fn a_sweep_with_a_changed_curve_is_read_with_its_loss() {
    let shapes = vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 1.0)),
        line((2.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
        line((0.0, -3.0), (2.0, -3.0)),
    ];
    let mut entries = whole(&[1, 2, 3, 4]);
    entries.push((5, [0, 2, 3]));
    let picked = DesignProfileRegionGroup {
        region: exterior(&entries),
        ..DesignProfileRegionGroup::default()
    };
    let changed = F3dLossCode::FeatureProfileChangedCurveAssumed.kind();
    assert_eq!(
        sections(shapes, picked),
        (
            vec![BTreeSet::from([1, 2, 3, 4])],
            vec![changed.to_string()]
        )
    );
}

/// The number of boundary curves or pieces of the one region that a Sweep takes
/// from a counted operand with the ring `curves`, and its losses, which all name
/// the Sweep.
fn operand_section(shapes: Vec<SketchGeometry>, curves: &[u64]) -> (Option<usize>, Vec<String>) {
    let (placements, sketches, sketch_entities, identities) = sketch_of(shapes);
    let (archive, _, headers, entities) = fixture_with_member_ring(curves, [0, 1, 1]);
    let mut groups = [profile_group(SCOPE, GROUP, MEMBER)];
    groups[0].sketch_profile = with_scan(&archive, |scan| {
        let entry = scan
            .design_stream_entry_for_scope(ContainerRole::Bulkstream, STREAM)
            .unwrap();
        let bytes = scan.entry_bytes(&entry.name).unwrap();
        let header = headers
            .iter()
            .find(|header| header.record_index == MEMBER)
            .unwrap();
        parse_sketch_profile(bytes, STREAM, 1, header, &entities)
    });
    assert!(groups[0].sketch_profile.is_some());
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#{SCOPE}"),
        DesignScopePayload::Sweep(None),
        SCOPE,
    )
    .unwrap();
    let resolution = SketchProfileResolution {
        entities: &entities,
        ..super::planar_resolution(&[], &placements, &identities, &sketches, &sketch_entities)
    };
    let bound = bind_scope_sketch_profiles(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ProfileGeometryWork::new(),
        (std::slice::from_ref(&scope), &groups),
        &resolution,
        ScopeProfile::Sweep,
    )
    .unwrap();
    let pieces = bound.profiles.values().next().map(|profile| {
        let PlanarProfileRef::SketchRegions { regions, .. } = profile else {
            panic!("regions of the Sketch: {profile:?}");
        };
        let [region] = regions.as_slice() else {
            panic!("one region: {regions:?}");
        };
        let rings = region.rings(&sketches[0]).unwrap();
        let [ring] = rings.as_slice() else {
            panic!("a region without a hole: {region:?}");
        };
        ring.curves().count()
    });
    let feature = neutral_feature_id(&scope);
    let codes = bound
        .losses
        .iter()
        .map(|loss| {
            assert_eq!(loss.entity.as_deref(), Some(feature.as_str()));
            loss.code.to_string()
        })
        .collect();
    (pieces, codes)
}

/// A line at the top of a notch was lengthened across it to the opposite wall
/// and divides that wall. The ring takes one piece of the line and both pieces
/// of the wall.
#[test]
fn a_counted_sweep_profile_with_changed_curves_is_read_with_a_loss() {
    let shapes = vec![
        line((0.0, 0.0), (4.0, 0.0)),
        line((4.0, 0.0), (4.0, 5.0)),
        line((4.0, 5.0), (2.0, 5.0)),
        line((2.0, 5.0), (2.0, 1.0)),
        line((2.0, 1.0), (1.0, 1.0)),
        line((1.0, 1.0), (1.0, 3.0)),
        line((2.0, 3.0), (0.0, 3.0)),
        line((0.0, 3.0), (0.0, 0.0)),
    ];
    let changed = F3dLossCode::FeatureProfileChangedCurveAssumed.kind();
    assert_eq!(
        operand_section(shapes, &[1, 2, 3, 4, 5, 6, 7, 8]),
        (Some(9), vec![changed.to_string()])
    );
}

#[test]
fn a_counted_sweep_profile_that_closes_no_ring_has_a_loss_that_names_the_sweep() {
    let shapes = vec![line((0.0, 0.0), (1.0, 0.0)), line((5.0, 0.0), (6.0, 0.0))];
    let unresolved = F3dLossCode::FeatureProfileRegionUnresolved.kind();
    assert_eq!(
        operand_section(shapes, &[1, 2]),
        (None, vec![unresolved.to_string()])
    );
}

/// The ring names the curve 99, which the Sketch does not hold. The other four
/// curves close it.
#[test]
fn a_counted_sweep_profile_that_closes_without_a_lost_curve_is_read_with_a_loss() {
    let shapes = vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 1.0)),
        line((2.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
    ];
    let stale = F3dLossCode::FeatureProfileRegionIdentitiesStale.kind();
    assert_eq!(
        operand_section(shapes, &[1, 2, 3, 4, 99]),
        (Some(4), vec![stale.to_string()])
    );
}
