// SPDX-License-Identifier: Apache-2.0
//! Revolves whose profile only the stored rings state.

use super::super::{
    bind_loft_and_revolve_sketch_selections, EntitySelectionPathResolution, ProfileGeometryWork,
    SketchProfileResolution,
};
use super::coincident_losses::{line, profile_group, sketch_of, OWNER, STREAM};
use super::loop_selection;
use crate::design::profiles::{PlanarProfileRef, SketchProfileRegion};
use crate::design::revolutions::Revolution;
use crate::design::sketches::SketchGeometry;
use crate::loss::F3dLossCode;
use crate::test_support::multiple_profiles::{fixture_with_flags, fixture_with_member_ring};
use crate::test_support::zip_fixture::with_scan;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

const SCOPE: u32 = 8;
const GROUP: u32 = 9;
const MEMBER: u32 = 100;

type Entry = (u64, [u32; 3]);

fn selection(entries: &[Entry]) -> DesignProfileCurveSelection {
    let primaries = entries.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let mut selection = loop_selection(MEMBER, 0, &primaries, true);
    selection.id = format!("{STREAM}:profile-{MEMBER}");
    selection.scope_record_index = SCOPE;
    selection.group_record_index = GROUP;
    selection.owner_text = OWNER.to_string();
    for (stored, (_, fields)) in selection.groups[0].region[0]
        .entries
        .iter_mut()
        .zip(entries)
    {
        stored.entry_fields = *fields;
    }
    selection
}

/// The number of boundary pieces of the one region of the Revolve, whether it
/// is inferred, and the codes of the losses. The rings are those of a curve
/// selection, or of a counted profile operand of `entries` in record 100.
fn bind(
    shapes: Vec<SketchGeometry>,
    entries: &[Entry],
    counted: bool,
) -> (Option<usize>, bool, Vec<String>) {
    let (placements, sketches, sketch_entities, curves) = sketch_of(shapes);
    let primaries = entries.iter().map(|(id, _)| *id).collect::<Vec<_>>();
    let (archive, _, headers, entities) = if counted {
        fixture_with_member_ring(&primaries, [0, 1, 1])
    } else {
        fixture_with_flags(1, Some(([0, 0], 93)))
    };
    let selections = [selection(entries)];
    let mut groups = [profile_group(SCOPE, GROUP, MEMBER)];
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#{SCOPE}"),
        DesignScopePayload::Revolve(None),
        SCOPE,
    )
    .unwrap();
    let stored = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "operation": "new_body", "operation_offset": 1,
        "angle": 1.2, "angle_record_index": 20, "angle_offset": 2
    }))
    .unwrap();
    let mut revolutions = [Revolution {
        scope: &scope,
        stored: &stored,
        group: groups[0].id.clone(),
        profile: None,
        inferred: false,
        axis_stored: false,
        axis: None,
        axis_sense: None,
        face_against: None,
        elsewhere: false,
    }];
    let resolution = SketchProfileResolution {
        entities: &entities,
        paths: EntitySelectionPathResolution {
            profile_curves: if counted { &[] } else { &selections },
            ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities).paths
        },
        ..super::planar_resolution(&[], &placements, &curves, &sketches, &sketch_entities)
    };
    let bound = with_scan(&archive, |scan| {
        bind_loft_and_revolve_sketch_selections(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &ProfileGeometryWork::new(),
            scan,
            &mut groups,
            &crate::design::decode::operands::face_sources::indexed_operand_headers(&headers),
            &resolution,
            (std::slice::from_ref(&scope), &mut revolutions),
        )
        .unwrap()
    });
    let pieces = match revolutions[0]
        .profile
        .as_ref()
        .and_then(|profile| profile.planar())
    {
        Some(PlanarProfileRef::SketchRegions { regions, .. }) => match regions.as_slice() {
            [SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            }] if hole_boundaries.is_empty() => Some(outer_boundary.len()),
            other => panic!("one trimmed region: {other:?}"),
        },
        _ => None,
    };
    let codes = bound
        .losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect();
    (pieces, revolutions[0].inferred, codes)
}

fn codes(codes: &[F3dLossCode]) -> Vec<String> {
    codes.iter().map(|code| code.kind().to_string()).collect()
}

fn rectangle() -> Vec<SketchGeometry> {
    vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 1.0)),
        line((2.0, 1.0), (0.0, 1.0)),
        line((0.0, 1.0), (0.0, 0.0)),
    ]
}

/// The axis of the ball runs past the circle, and another line starts at its
/// end.
#[test]
fn a_half_disc_beside_a_line_is_read_from_its_ring() {
    let circle = SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(0.75).unwrap()).unwrap();
    let shapes = vec![
        circle,
        line((0.0, -3.0), (0.0, 9.0)),
        line((0.0, -3.0), (-40.0, -3.0)),
    ];
    assert_eq!(
        bind(shapes, &[(1, [0, 2, 2]), (2, [0, 2, 3])], false),
        (Some(2), false, Vec::new())
    );
}

/// The fifth curve was moved away after the pick.
#[test]
fn a_revolve_with_a_changed_curve_is_read_with_its_losses() {
    let changed = F3dLossCode::FeatureProfileChangedCurveAssumed;
    let direction = F3dLossCode::FeatureProfileLineDirectionAssumed;
    for (reversed, expected) in [(0, vec![changed]), (1, vec![direction, changed])] {
        let mut shapes = rectangle();
        shapes.push(line((0.0, -3.0), (2.0, -3.0)));
        let entries = [
            (1, [0, 1, 1]),
            (2, [reversed, 1, 1]),
            (3, [0, 1, 1]),
            (4, [0, 1, 1]),
            (5, [0, 2, 3]),
        ];
        assert_eq!(
            bind(shapes, &entries, false),
            (Some(4), true, codes(&expected)),
            "flag {reversed}"
        );
    }
}

/// A line at the top of a notch was lengthened across it to the opposite wall
/// and divides that wall. The ring takes one piece of the line and both pieces
/// of the wall.
#[test]
fn a_counted_revolve_profile_with_changed_curves_is_read_with_a_loss() {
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
    let entries = [1, 2, 3, 4, 5, 6, 7, 8].map(|id| (id, [0, 1, 1]));
    assert_eq!(
        bind(shapes, &entries, true),
        (
            Some(9),
            true,
            codes(&[F3dLossCode::FeatureProfileChangedCurveAssumed])
        )
    );
}

/// The Sketch does not hold the curve 99. The other four curves close the ring
/// with their stored pieces.
#[test]
fn a_revolve_ring_that_closes_without_a_lost_curve_is_read_with_a_loss() {
    let entries = [1, 2, 3, 4, 99].map(|id| (id, [0, 1, 1]));
    for counted in [false, true] {
        assert_eq!(
            bind(rectangle(), &entries, counted),
            (
                Some(4),
                true,
                codes(&[F3dLossCode::FeatureProfileRegionIdentitiesStale])
            ),
            "counted {counted}"
        );
    }
}

/// Three sides of the rectangle do not close, and a ring of lost curves alone
/// states nothing.
/// The Sketch lost the curve 99, which ran along the lower side and ended
/// beside the left part. The line 2 still cuts this side.
#[test]
fn a_revolve_ring_joins_the_pieces_that_a_lost_curve_cut() {
    let shapes = vec![
        line((0.0, 0.0), (4.0, 0.0)),
        line((2.0, 0.0), (2.0, 5.0)),
        line((2.0, 5.0), (0.0, 5.0)),
        line((0.0, 5.0), (0.0, 0.0)),
    ];
    let whole = [0, 1, 1];
    let entries = [
        (1, [0, 1, 3]),
        (1, [0, 2, 3]),
        (2, whole),
        (3, whole),
        (4, whole),
        (99, whole),
    ];
    for counted in [false, true] {
        assert_eq!(
            bind(shapes.clone(), &entries, counted),
            (
                Some(4),
                true,
                codes(&[F3dLossCode::FeatureProfileRegionIdentitiesStale])
            )
        );
    }
}

#[test]
fn a_revolve_ring_that_needs_a_lost_curve_stays_native() {
    let open = rectangle()[..3].to_vec();
    for ids in [&[1, 2, 3, 99][..], &[98, 99][..]] {
        let entries = ids.iter().map(|id| (*id, [0, 1, 1])).collect::<Vec<_>>();
        let (pieces, inferred, _) = bind(open.clone(), &entries, false);
        assert_eq!((pieces, inferred), (None, false), "{ids:?}");
    }
}
