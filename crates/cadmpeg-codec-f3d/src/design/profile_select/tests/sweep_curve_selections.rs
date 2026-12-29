// SPDX-License-Identifier: Apache-2.0
//! Sweeps whose profile group holds curve selections.

use super::super::{
    bind_scope_sketch_profiles, EntitySelectionPathResolution, ProfileGeometryWork, ScopeProfile,
    SketchProfileResolution,
};
use super::coincident_losses::{line, profile_group, sketch_of, OWNER, STREAM};
use super::typed_regions::union_groups::grouped_selection;
use crate::design::sketches::SketchGeometry;
use crate::history::swept_selections::{bind_operand_regions, OperandSources};
use crate::loss::F3dLossCode;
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
        further: Vec::new(),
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
        further: Vec::new(),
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
        further: Vec::new(),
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
