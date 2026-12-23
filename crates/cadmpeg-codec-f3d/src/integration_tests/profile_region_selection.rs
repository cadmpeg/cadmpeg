// SPDX-License-Identifier: Apache-2.0
//! Counted partial-curve selections bind trimmed neutral Extrude regions.

use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use cadmpeg_core::json;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use crate::design::geometry::ProfileGeometryWork;
use crate::design::profile_select::{
    bind_extrude_profile_selections, ExtrudeProfileResolution, SketchCurveSelectionResolution,
};
use crate::design::sketches::{Sketch, SketchEntity, SketchEntityUse, SketchFrame, SketchGeometry};
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::scope::{
    DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::report::loss::LossNote;

const REGION_TOLERANCE: f64 = 1.0e-7;
const ANGULAR_TOLERANCE: f64 = 1.0e-9;

fn line(start: (f64, f64), end: (f64, f64)) -> SketchGeometry {
    SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1)).unwrap()
}

fn circle(center: (f64, f64), radius: f64) -> SketchGeometry {
    SketchGeometry::circle(
        Point2::new(center.0, center.1),
        cadmpeg_ir::scalar::Length::new(radius).unwrap(),
    )
    .unwrap()
}

fn square_and_circles() -> Vec<SketchGeometry> {
    vec![
        circle((0.0, 0.0), 2.0),
        circle((0.0, 0.0), 1.3),
        line((-1.0, -1.0), (1.0, -1.0)),
        line((1.0, -1.0), (1.0, 1.0)),
        line((1.0, 1.0), (-1.0, 1.0)),
        line((-1.0, 1.0), (-1.0, -1.0)),
    ]
}

fn fixture(
    members: &[u32],
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<SketchCurveIdentity>,
    DesignParameterScope,
) {
    fixture_with(square_and_circles(), &[&[0], &[1], &[2, 3, 4, 5]], members)
}

fn fixture_with(
    geometry: Vec<SketchGeometry>,
    profile_entities: &[&[usize]],
    members: &[u32],
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<SketchCurveIdentity>,
    DesignParameterScope,
) {
    let members = members
        .iter()
        .map(|primary| (*primary, false))
        .collect::<Vec<_>>();
    fixture_with_flags(geometry, profile_entities, &members)
}

/// The fixture whose counted members carry a primary curve identity and the
/// first incidence value.
fn fixture_with_flags(
    geometry: Vec<SketchGeometry>,
    profile_entities: &[&[usize]],
    members: &[(u32, bool)],
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<SketchCurveIdentity>,
    DesignParameterScope,
) {
    let members = members
        .iter()
        .map(|(primary, reversed)| (*primary, *reversed, [3, 8]))
        .collect::<Vec<_>>();
    fixture_with_pieces(geometry, profile_entities, &members)
}

/// The placement of the Sketch of the fixtures.
fn sketch_placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        id: "f3d:Design/BulkStream.dat:placement#20".into(),
        scope_record_index: Some(7),
        entity_id: crate::records::identity::DesignEntityId::from_parts("0", 42),
        display_name: None,
        visibility: None,
        class_tag: "277".to_owned().try_into().unwrap(),
        record_index: 20,
        paired_class_tag: "277".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    }
}

/// The fixture whose counted members carry a primary curve identity, traversal
/// direction flag, and `[ordinal, count]` piece words.
fn fixture_with_pieces(
    geometry: Vec<SketchGeometry>,
    profile_entities: &[&[usize]],
    members: &[(u32, bool, [u32; 2])],
) -> (
    Sketch,
    Vec<SketchEntity>,
    Vec<SketchCurveIdentity>,
    DesignParameterScope,
) {
    let sketch_id = crate::record_ids::neutral_sketch_id(&sketch_placement());
    let mut entities = Vec::new();
    let mut curves = Vec::new();
    for (index, geometry) in geometry.into_iter().enumerate() {
        let primary = u32::try_from(index + 1).unwrap();
        entities.push(SketchEntity::new(
            crate::ids::neutral_sketch_curve_id(&sketch_id, u64::from(primary), 0),
            sketch_id.clone(),
            geometry,
        ));
        curves.push(SketchCurveIdentity {
            id: format!("f3d:Design/BulkStream.dat:curve#{primary}"),
            record_index: primary,
            owner_reference: Some(42),
            geometry_group: None,
            class_tag: "300".to_owned().try_into().unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(primary)).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        });
    }
    let profiles = profile_entities
        .iter()
        .map(|indices| {
            indices
                .iter()
                .map(|index| SketchEntityUse {
                    entity: entities[*index].id().clone(),
                    reversed: false,
                })
                .collect()
        })
        .collect();
    let sketch = Sketch {
        id: sketch_id,
        name: None,
        visible: None,
        frame: SketchFrame::new(
            Point3::new(0.0, 0.0, 10.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        origin: None,
        profiles,
        native_ref: None,
    };
    let members = members
        .iter()
        .map(|(primary, reversed, [ordinal, count])| {
            json!({
                "kind": 3, "kind_offset": 0, "curve_primary_id": primary,
                "curve_primary_id_offset": 4,
                "incidence_words": [0, 0, 0, u32::from(*reversed), ordinal, count, 0, 0],
                "incidence_words_offset": 8,
            })
        })
        .collect::<Vec<_>>();
    let operand: DesignSketchProfileOperand = json::from_value(json!({
        "scope_reference_ordinal": 0, "record_index": 100, "byte_offset": 10,
        "class_tag": "301", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20, "entity_id": "0_42", "entity_suffix": 42,
        "entity_reference_offset": 100, "paired_class_tag": "259", "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 103, "byte_offset": 300, "class_tag": "302", "region_count_offset": 336,
            "regions": [{"member_count_offset": 340, "members": members}],
            "companion_class_tag": "260", "companion_byte_offset": 700,
        }
    }))
    .unwrap();
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#10",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..DesignExtrudeScope::default()
        })),
        10,
    );
    (sketch, entities, curves, scope)
}

fn bound_profile(members: &[u32]) -> ProfileRef {
    bound_fixture(fixture(members))
}

fn bound_fixture(
    fixture: (
        Sketch,
        Vec<SketchEntity>,
        Vec<SketchCurveIdentity>,
        DesignParameterScope,
    ),
) -> ProfileRef {
    bound_fixture_with_losses(fixture).0
}

/// `bound_fixture` with the losses of its profile geometry work and of the
/// binding.
fn bound_fixture_with_losses(
    fixture: (
        Sketch,
        Vec<SketchEntity>,
        Vec<SketchCurveIdentity>,
        DesignParameterScope,
    ),
) -> (ProfileRef, Vec<LossNote>) {
    bound_placed_fixture(fixture, &[])
}

/// `bound_fixture_with_losses` with the Sketch placements of the design.
fn bound_placed_fixture(
    (sketch, entities, curves, scope): (
        Sketch,
        Vec<SketchEntity>,
        Vec<SketchCurveIdentity>,
        DesignParameterScope,
    ),
    placements: &[DesignSketchPlacement],
) -> (ProfileRef, Vec<LossNote>) {
    let work = ProfileGeometryWork::new();
    let mut bound = bound_scopes((sketch, &entities, &curves, &[scope]), placements, &work);
    let (profile, inferred) = bound.0.remove(0);
    assert_eq!(inferred, work.assumptions() != 0);
    let mut losses = work.losses();
    losses.extend(bound.1);
    (profile, losses)
}

/// Bind the Extrudes of `scopes` in one design with the budget of `work`. The
/// profile of each comes with whether it is inferred.
fn bound_scopes(
    (sketch, entities, curves, scopes): (
        Sketch,
        &[SketchEntity],
        &[SketchCurveIdentity],
        &[DesignParameterScope],
    ),
    placements: &[DesignSketchPlacement],
    work: &ProfileGeometryWork,
) -> (Vec<(ProfileRef, bool)>, Vec<LossNote>) {
    let mut extrusions = scopes
        .iter()
        .map(|scope| {
            let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
            let mut extrusion = crate::test_support::extrusion::new_body(scope, profile);
            extrusion.travel.operation = DesignExtrudeOperation::Cut;
            extrusion
        })
        .collect::<Vec<_>>();
    let losses = crate::test_support::with_decode_context(|ctx| {
        let sketches = [sketch];
        bind_extrude_profile_selections(
            &mut extrusions,
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements,
                    curve_identities: curves,
                    sketches: &sketches,
                    sketch_entities: entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &[],
                    scope_histories: &HashMap::new(),
                    linear_tolerance: REGION_TOLERANCE,
                    angular_tolerance: ANGULAR_TOLERANCE,
                    profile_work: work,
                    ctx,
                },
            },
        )
    })
    .unwrap();
    let profiles = extrusions
        .into_iter()
        .map(|extrusion| (extrusion.profile, extrusion.inferred))
        .collect();
    (profiles, losses)
}

#[test]
fn counted_partial_curves_select_the_clipped_polygon_region() {
    let members = [2, 2, 4, 2, 6, 3, 5, 2];
    let profile = bound_profile(&members);
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("trimmed region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 8);
    let (sketch, entities, _, _) = fixture(&members);
    assert_eq!(
        outer_boundary
            .iter()
            .filter(|use_| use_.entity == *entities[1].id())
            .count(),
        4
    );
    for use_ in outer_boundary {
        let entity = entities
            .iter()
            .find(|entity| entity.id() == &use_.entity)
            .unwrap();
        for parameter in use_.parameter_range.endpoints() {
            let point = match &entity.geometry {
                SketchGeometry::Curve(PlanarCurve::Circle { .. }) => {
                    Point2::new(1.3 * parameter.cos(), 1.3 * parameter.sin())
                }
                SketchGeometry::Curve(PlanarCurve::Line { start, end }) => Point2::new(
                    start.u + parameter * (end.u - start.u),
                    start.v + parameter * (end.v - start.v),
                ),
                _ => panic!("analytic boundary"),
            };
            assert!((point.u.abs().max(point.v.abs()) - 1.0).abs() <= REGION_TOLERANCE);
            assert!((point.u.hypot(point.v) - 1.3).abs() <= REGION_TOLERANCE);
        }
    }
    assert_eq!(sketch.profiles.len(), 3);
    let mut reordered = members;
    reordered.reverse();
    assert_eq!(bound_profile(&reordered), profile);
}

#[test]
fn incomplete_partial_curve_members_keep_the_native_selection() {
    assert!(matches!(
        bound_profile(&[2, 2, 3, 4, 5, 6]),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
    assert!(matches!(
        bound_profile(&[2, 2, 2, 2, 3, 4, 5, 99]),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn counted_members_name_each_fragment_of_a_curve_split_on_the_region_boundary() {
    let geometry = vec![
        line((-1.0, -1.0), (1.0, -1.0)),
        line((1.0, -1.0), (1.0, 1.0)),
        line((1.0, 1.0), (-1.0, 1.0)),
        line((-1.0, 1.0), (-1.0, -1.0)),
        line((0.0, -2.0), (0.0, -1.0)),
    ];
    let profile = bound_fixture(fixture_with(
        geometry.clone(),
        &[&[0, 1, 2, 3]],
        &[1, 1, 2, 3, 4],
    ));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("square region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 5);
    let (_, entities, _, _) = fixture_with(geometry.clone(), &[&[0, 1, 2, 3]], &[]);
    assert_eq!(
        outer_boundary
            .iter()
            .filter(|use_| use_.entity == *entities[0].id())
            .count(),
        2
    );
    assert!(matches!(
        bound_fixture(fixture_with(geometry, &[&[0, 1, 2, 3]], &[1, 2, 3, 4])),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn counted_members_name_both_curves_of_a_coincident_boundary_stretch() {
    let geometry = vec![
        line((-1.0, -1.0), (1.0, -1.0)),
        line((1.0, -1.0), (1.0, 1.0)),
        line((1.0, 1.0), (-1.0, 1.0)),
        line((-1.0, 1.0), (-1.0, -1.0)),
        line((0.0, 1.0), (2.0, 1.0)),
        line((2.0, 1.0), (2.0, 2.0)),
        line((2.0, 2.0), (0.0, 2.0)),
        line((0.0, 2.0), (0.0, 1.0)),
    ];
    let loops: &[&[usize]] = &[&[0, 1, 2, 3], &[4, 5, 6, 7]];
    let full_members = [
        (1, false, [1, 1]),
        (2, false, [1, 1]),
        (3, false, [1, 2]),
        (3, false, [2, 2]),
        (5, false, [1, 2]),
        (4, false, [1, 1]),
    ];
    let profile = bound_fixture(fixture_with_pieces(geometry.clone(), loops, &full_members));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("square region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 5);
    assert!(matches!(
        bound_fixture(fixture_with_pieces(
            geometry,
            loops,
            &[
                (1, false, [1, 1]),
                (2, false, [1, 1]),
                (3, false, [1, 2]),
                (5, false, [1, 2]),
                (4, false, [1, 1]),
            ]
        )),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn a_selection_through_a_coincident_edge_reports_the_direction_assumption() {
    let geometry = vec![
        line((-1.0, -1.0), (1.0, -1.0)),
        line((1.0, -1.0), (1.0, 1.0)),
        line((1.0, 1.0), (-1.0, 1.0)),
        line((-1.0, 1.0), (-1.0, -1.0)),
        line((0.0, 1.0), (2.0, 1.0)),
        line((2.0, 1.0), (2.0, 2.0)),
        line((2.0, 2.0), (0.0, 2.0)),
        line((0.0, 2.0), (0.0, 1.0)),
    ];
    let loops: &[&[usize]] = &[&[0, 1, 2, 3], &[4, 5, 6, 7]];
    let (profile, losses) = bound_fixture_with_losses(fixture_with_pieces(
        geometry,
        loops,
        &[
            (1, false, [1, 1]),
            (2, false, [1, 1]),
            (3, false, [1, 2]),
            (3, false, [2, 2]),
            (5, false, [1, 2]),
            (4, false, [1, 1]),
        ],
    ));
    assert!(matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
    ));
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileCoincidentDirectionAssumed.kind()
    );
    assert_eq!(
        loss.message,
        "1 extrude profile selection(s) depended on the member flags of an edge of coincident curves: a selected ring has such an edge, or a ring with such an edge has the curves of a member list. The reading accepts such an edge when one distinct member that names one of its curves has that curve's traversal direction, and it checks no flag of the edge's other members; which curve's direction sets the flag is open (DR-124)."
    );

    let (profile, losses) = bound_fixture_with_losses(fixture(&[2, 2, 4, 2, 6, 3, 5, 2]));
    assert!(matches!(
        profile,
        ProfileRef::Planar(PlanarProfileRef::SketchRegions { .. })
    ));
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn a_selection_beside_an_outside_curve_reports_the_island_absence_assumption() {
    // A periodic NURBS across the corner (1, 1): the box of its poles spans u
    // and v from 0.915, so the square's sides cross the box.
    let corner = |u: f64, v: f64| Point2::new(1.2 + 0.285 * u, 1.2 + 0.285 * v);
    let outside = SketchGeometry::Curve(PlanarCurve::Nurbs(
        cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            2,
            vec![-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0],
            vec![
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
            ],
            None,
            true,
        )
        .unwrap(),
    ));
    let geometry = vec![
        line((-1.0, -1.0), (1.0, -1.0)),
        line((1.0, -1.0), (1.0, 1.0)),
        line((1.0, 1.0), (-1.0, 1.0)),
        line((-1.0, 1.0), (-1.0, -1.0)),
        line((0.0, -2.0), (0.0, -1.0)),
        outside,
    ];
    let (profile, losses) =
        bound_fixture_with_losses(fixture_with(geometry, &[&[0, 1, 2, 3]], &[1, 1, 2, 3, 4]));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("square region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        hole_boundaries, ..
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("expected one loss, got {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureProfileIslandAbsenceAssumed.kind()
    );
}

#[test]
fn counted_members_match_a_region_whose_edge_two_profiles_share() {
    let geometry = vec![
        line((-1.0, -1.0), (0.0, -1.0)),
        line((0.0, -1.0), (0.0, 1.0)),
        line((0.0, 1.0), (-1.0, 1.0)),
        line((-1.0, 1.0), (-1.0, -1.0)),
        line((0.0, -1.0), (1.0, -1.0)),
        line((1.0, -1.0), (1.0, 1.0)),
        line((1.0, 1.0), (0.0, 1.0)),
    ];
    let profile = bound_fixture(fixture_with(
        geometry,
        &[&[0, 1, 2, 3], &[1, 4, 5, 6]],
        &[1, 2, 3, 4],
    ));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("left square region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed { outer_boundary, .. }] = regions.as_slice() else {
        panic!("one atomic region");
    };
    assert_eq!(outer_boundary.len(), 4);
}

#[test]
fn counted_members_name_an_uncut_circle_once() {
    let geometry = vec![
        circle((0.0, 0.0), 1.0),
        line((-2.0, -2.0), (2.0, -2.0)),
        line((2.0, -2.0), (2.0, 2.0)),
        line((2.0, 2.0), (-2.0, 2.0)),
        line((-2.0, 2.0), (-2.0, -2.0)),
    ];
    let loops: &[&[usize]] = &[&[0], &[1, 2, 3, 4]];
    let profile = bound_fixture(fixture_with(geometry.clone(), loops, &[1]));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("disk region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        hole_boundaries, ..
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    assert!(matches!(
        bound_fixture(fixture_with(geometry, loops, &[1, 1])),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn counted_members_name_each_coincident_uncut_circle_once() {
    let geometry = vec![
        circle((0.0, 0.0), 1.0),
        circle((0.0, 0.0), 1.0),
        line((-2.0, -2.0), (2.0, -2.0)),
        line((2.0, -2.0), (2.0, 2.0)),
        line((2.0, 2.0), (-2.0, 2.0)),
        line((-2.0, 2.0), (-2.0, -2.0)),
    ];
    let loops: &[&[usize]] = &[&[0], &[1], &[2, 3, 4, 5]];
    let profile = bound_fixture(fixture_with_pieces(
        geometry.clone(),
        loops,
        &[(1, false, [1, 1]), (2, false, [1, 1])],
    ));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("disk region: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        hole_boundaries, ..
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    assert!(matches!(
        bound_fixture(fixture_with_pieces(
            geometry,
            loops,
            &[(1, false, [1, 1]), (2, false, [1, 1]), (2, false, [1, 1])],
        )),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn a_counted_member_flag_states_a_traversal_against_the_curve_direction() {
    // A 4 x 3 rectangle with one profile loop, and a diagonal from its
    // lower-left corner that ends on the top side at (2, 3).
    let geometry = vec![
        line((0.0, 0.0), (4.0, 0.0)),
        line((4.0, 0.0), (4.0, 3.0)),
        line((4.0, 3.0), (0.0, 3.0)),
        line((0.0, 3.0), (0.0, 0.0)),
        line((0.0, 0.0), (2.0, 3.0)),
    ];
    let loops: &[&[usize]] = &[&[0, 1, 2, 3]];
    let members = |diagonal_reversed| [(1, false), (2, false), (3, false), (5, diagonal_reversed)];
    let profile = bound_fixture(fixture_with_flags(geometry.clone(), loops, &members(true)));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("the region right of the diagonal: {profile:?}");
    };
    let [SketchProfileRegion::Trimmed {
        outer_boundary,
        hole_boundaries,
    }] = regions.as_slice()
    else {
        panic!("one atomic region");
    };
    assert!(hole_boundaries.is_empty());
    assert_eq!(outer_boundary.len(), 4);
    assert!(matches!(
        bound_fixture(fixture_with_flags(geometry, loops, &members(false))),
        ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
    ));
}

#[test]
fn same_sketch_profile_group_composes_merged_regions_and_charges_union_assumption() {
    let geometry = vec![
        line((0.0, 0.0), (4.0, 0.0)),
        line((4.0, 0.0), (4.0, 3.0)),
        line((4.0, 3.0), (0.0, 3.0)),
        line((0.0, 3.0), (0.0, 0.0)),
        line((0.0, 0.0), (2.0, 3.0)),
    ];
    let loops: &[&[usize]] = &[&[0, 1, 2, 3]];
    let right_members = [(1, false), (2, false), (3, false), (5, true)];
    let left_members = [(3, false), (4, false), (5, false)];
    let (sketch, entities, curves, right_scope) =
        fixture_with_flags(geometry.clone(), loops, &right_members);
    let (_, _, _, left_scope) = fixture_with_flags(geometry, loops, &left_members);
    let first = right_scope.extrude_profile().unwrap().clone();
    let mut second = left_scope.extrude_profile().unwrap().clone();
    second.scope_reference_ordinal = 1;
    second.record_index = 110;
    assert!(
        crate::design::decode::operands::sketch_profiles::composable_sketch_profiles(&[
            first.clone(),
            second.clone(),
        ])
    );

    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#10",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_native_profiles: Some(vec![first.clone(), second.clone()]),
            ..DesignExtrudeScope::default()
        })),
        10,
    );
    let (profile, losses) =
        bound_fixture_with_losses((sketch.clone(), entities.clone(), curves.clone(), scope));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profile else {
        panic!("expected merged SketchRegions, got {profile:?}");
    };
    assert_eq!(regions.len(), 2);
    assert!(losses
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed.kind()));
    assert!(!losses
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureExtrudeProfileGroupNative.kind()));

    // A mixed group (missing region selection or different sketch) is not composable.
    let mut no_region = second.clone();
    no_region.region_selection = None;
    assert!(
        !crate::design::decode::operands::sketch_profiles::composable_sketch_profiles(&[
            first.clone(),
            no_region,
        ])
    );
    let mut other_sketch = second;
    other_sketch.entity_id = crate::records::identity::DesignEntityId::from_parts("0", 99);
    assert!(
        !crate::design::decode::operands::sketch_profiles::composable_sketch_profiles(&[
            first.clone(),
            other_sketch,
        ])
    );

    // A same-sketch group where one operand fails to resolve stays Native and charges group-native.
    let (_, _, _, bad_scope) = fixture_with_flags(square_and_circles(), &[&[0]], &[(99, false)]);
    let mut bad_operand = bad_scope.extrude_profile().unwrap().clone();
    bad_operand.scope_reference_ordinal = 1;
    bad_operand.record_index = 120;
    let failing_scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#11",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_native_profiles: Some(vec![first, bad_operand]),
            ..DesignExtrudeScope::default()
        })),
        11,
    );
    let failing_id = failing_scope.id.clone();
    let (failed_profile, failed_losses) =
        bound_fixture_with_losses((sketch, entities, curves, failing_scope));
    assert!(matches!(
        failed_profile,
        ProfileRef::Planar(PlanarProfileRef::Native(ref id)) if id == &failing_id
    ));
    assert!(failed_losses
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureExtrudeProfileGroupNative.kind()));
    assert!(!failed_losses
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureExtrudeProfileGroupUnionAssumed.kind()));
}

#[test]
fn bound_whole_loop_region_that_holds_an_unlisted_loop_divides_with_a_loss() {
    // Loop 0 holds loop 2, and loop 2 holds loop 1.
    let (sketch, entities, curves, _) = fixture_with(
        vec![
            circle((0.0, 0.0), 9.0),
            circle((0.0, 0.0), 1.0),
            circle((0.0, 0.0), 4.0),
        ],
        &[&[0], &[1], &[2]],
        &[1],
    );
    let regions = |regions: Vec<SketchProfileRegion>| {
        ProfileRef::Planar(PlanarProfileRef::sketch_regions(sketch.id.clone(), regions).unwrap())
    };
    let scopes = [DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:scope#10",
        DesignScopePayload::Extrude(Some(DesignExtrudeScope::default())),
        10,
    )];
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scopes[0],
        regions(vec![SketchProfileRegion::loops(0, vec![1]).unwrap()]),
    );
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        let sketches = [sketch.clone()];
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &crate::design::profile_select::ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements: &[],
                    curve_identities: &curves,
                    sketches: &sketches,
                    sketch_entities: &entities,
                    spatial_sketches: &[],
                    spatial_sketch_entities: &[],
                },
                resolution: ExtrudeProfileResolution {
                    entities: &entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: &[],
                    scope_histories: &HashMap::new(),
                    linear_tolerance: REGION_TOLERANCE,
                    angular_tolerance: ANGULAR_TOLERANCE,
                    profile_work: &work,
                    ctx,
                },
            },
        )
    })
    .unwrap();
    assert_eq!(
        extrusion.profile,
        regions(vec![
            SketchProfileRegion::loops(0, vec![2]).unwrap(),
            SketchProfileRegion::loops(2, vec![1]).unwrap(),
        ])
    );
    assert!(losses
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureProfileRegionDivisionAssumed.kind()));
}

#[test]
fn a_divided_whole_loop_charges_unless_its_list_names_the_loop_with_its_pieces() {
    for (members, charged) in [
        (vec![[1, 1], [1, 1], [1, 1], [1, 1]], false),
        (vec![[1, 2], [1, 1], [1, 1], [1, 1]], true),
        (vec![[1, 1], [1, 1], [1, 1]], true),
    ] {
        let members = (1..)
            .zip(members)
            .map(|(primary, pieces)| (primary, false, pieces))
            .collect::<Vec<_>>();
        let fixture = fixture_with_pieces(
            vec![
                line((0.0, 0.0), (20.0, 0.0)),
                line((20.0, 0.0), (20.0, 10.0)),
                line((20.0, 10.0), (0.0, 10.0)),
                line((0.0, 10.0), (0.0, 0.0)),
                circle((10.0, 5.0), 2.0),
            ],
            &[&[0, 1, 2, 3], &[4]],
            &members,
        );
        let sketch = fixture.0.id.clone();
        let (profile, losses) = bound_placed_fixture(fixture, &[sketch_placement()]);
        assert_eq!(
            profile,
            ProfileRef::Planar(
                PlanarProfileRef::sketch_regions(
                    sketch,
                    vec![
                        SketchProfileRegion::loops(0, vec![1]).unwrap(),
                        SketchProfileRegion::loops(1, vec![]).unwrap(),
                    ]
                )
                .unwrap()
            ),
            "{members:?}"
        );
        assert_eq!(
            losses
                .iter()
                .any(|note| note.code == F3dLossCode::FeatureProfileRegionDivisionAssumed.kind()),
            charged,
            "{members:?}: {losses:?}"
        );
    }
}

/// The rings name the loop with its pieces. When their own budget ends before
/// they are read, the division stays an assumption and the cap is reported.
#[test]
fn own_rings_that_reach_their_cap_charge_the_division_and_the_cap() {
    let (sketch, entities, curves, scope) = fixture_with_pieces(
        vec![
            line((0.0, 0.0), (20.0, 0.0)),
            line((20.0, 0.0), (20.0, 10.0)),
            line((20.0, 10.0), (0.0, 10.0)),
            line((0.0, 10.0), (0.0, 0.0)),
            circle((10.0, 5.0), 2.0),
        ],
        &[&[0, 1, 2, 3], &[4]],
        &[1, 2, 3, 4].map(|primary| (primary, false, [1, 1])),
    );
    let mut work = ProfileGeometryWork::new();
    work.isolated_limit = 0;
    let (profiles, losses) = bound_scopes(
        (sketch, &entities, &curves, &[scope]),
        &[sketch_placement()],
        &work,
    );
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = &profiles[0].0 else {
        panic!("no regions: {losses:?}");
    };
    assert_eq!(regions.len(), 2);
    assert!(losses
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureProfileRegionDivisionAssumed.kind()));
    assert!(work
        .losses()
        .iter()
        .any(|note| note.code == F3dLossCode::FeatureProfileArrangementCapped.kind()));
}

/// A whole loop that holds an unlisted loop comes first, and its own rings are
/// read. The part of a divided rectangle comes next, and its reading needs work
/// of the budget that the profiles of the design share.
#[test]
fn the_own_rings_of_a_profile_leave_the_shared_budget_to_the_next_one() {
    let whole = [1, 2, 3, 4].map(|primary| (primary, false, [1, 1]));
    let part = [
        (6, false, [1, 2]),
        (10, false, [1, 1]),
        (8, false, [2, 2]),
        (9, false, [1, 1]),
    ];
    let read = |limit: usize, placements: &[DesignSketchPlacement]| {
        let fixture = |members: &[(u32, bool, [u32; 2])]| {
            fixture_with_pieces(
                vec![
                    line((0.0, 0.0), (20.0, 0.0)),
                    line((20.0, 0.0), (20.0, 10.0)),
                    line((20.0, 10.0), (0.0, 10.0)),
                    line((0.0, 10.0), (0.0, 0.0)),
                    circle((10.0, 5.0), 2.0),
                    line((40.0, 0.0), (60.0, 0.0)),
                    line((60.0, 0.0), (60.0, 10.0)),
                    line((60.0, 10.0), (40.0, 10.0)),
                    line((40.0, 10.0), (40.0, 0.0)),
                    line((50.0, 0.0), (50.0, 10.0)),
                ],
                &[&[0, 1, 2, 3], &[4], &[5, 6, 7, 8]],
                members,
            )
        };
        let (sketch, entities, curves, first) = fixture(&whole);
        let mut second = fixture(&part).3;
        second.id = "f3d:Design/BulkStream.dat:scope#11".into();
        second.record_index = 11;
        let work = ProfileGeometryWork::with_arrangement_work(limit);
        let (profiles, _) = bound_scopes(
            (sketch, &entities, &curves, &[first, second]),
            placements,
            &work,
        );
        profiles
            .into_iter()
            .map(|(profile, _)| match profile {
                ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) => {
                    regions.len()
                }
                _ => 0,
            })
            .collect::<Vec<_>>()
    };
    // Without a placement no Sketch belongs to the rings, and they are not
    // read. The least budget that reads both profiles is then the need of the
    // other readings.
    let (mut short, mut enough) = (0, 1_000_000);
    assert_ne!(read(short, &[]), [2, 1]);
    assert_eq!(read(enough, &[]), [2, 1]);
    while enough - short > 1 {
        let limit = usize::midpoint(short, enough);
        if read(limit, &[]) == [2, 1] {
            enough = limit;
        } else {
            short = limit;
        }
    }
    assert_eq!(read(enough, &[sketch_placement()]), [2, 1]);
}

#[test]
fn model_profile_names_both_atomic_regions_of_a_split_exterior() {
    let geometry = vec![
        line((0.0, 0.0), (4.0, 0.0)),
        line((4.0, 0.0), (4.0, 3.0)),
        line((4.0, 3.0), (0.0, 3.0)),
        line((0.0, 3.0), (0.0, 0.0)),
        line((2.0, 0.0), (2.0, 3.0)),
    ];
    let (sketch, entities, curves, scope) = fixture_with(geometry, &[], &[1, 2, 3, 4]);
    let mut operand = scope.extrude_profile().unwrap().clone();
    for region in &mut operand.region_selection.as_mut().unwrap().regions {
        for member in &mut region.members {
            member.incidence_values = [1u32.try_into().unwrap(), 1u32.try_into().unwrap()];
        }
    }
    let scope = DesignParameterScope::empty(
        &scope.id,
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..DesignExtrudeScope::default()
        })),
        10,
    );
    let divider = entities[4].id().clone();
    let profile = bound_fixture((sketch, entities, curves, scope));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
        panic!("selected atomic regions");
    };
    assert_eq!(regions.len(), 2);
    for region in &regions {
        let SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        } = region
        else {
            panic!("trimmed boundary");
        };
        assert!(hole_boundaries.is_empty());
        assert_eq!(outer_boundary.len(), 4);
        assert!(outer_boundary.iter().any(|use_| use_.entity == divider));
    }
}

#[test]
fn disjoint_loops_select_only_witnessed_loop_independent_of_curve_order() {
    let square = |dx: f64| {
        vec![
            line((dx, 0.0), (dx + 2.0, 0.0)),
            line((dx + 2.0, 0.0), (dx + 2.0, 2.0)),
            line((dx + 2.0, 2.0), (dx, 2.0)),
            line((dx, 2.0), (dx, 0.0)),
        ]
    };
    let mut first_geom = square(0.0);
    first_geom.extend(square(10.0));
    let mut second_geom = square(10.0);
    second_geom.extend(square(0.0));

    let extract_outer = |geom: Vec<SketchGeometry>, members: &[u32]| {
        let (sketch, entities, curves, scope) =
            fixture_with(geom, &[&[0, 1, 2, 3], &[4, 5, 6, 7]], members);
        let profile = bound_fixture((sketch, entities.clone(), curves, scope));
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = profile else {
            panic!("expected SketchRegions, got {profile:?}");
        };
        assert_eq!(regions.len(), 1);
        let mut names = match &regions[0] {
            SketchProfileRegion::Trimmed { outer_boundary, .. } => outer_boundary
                .iter()
                .map(|u| {
                    let e = entities.iter().find(|e| e.id() == &u.entity).unwrap();
                    match &e.geometry {
                        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => (
                            cadmpeg_core::convert::truncate_f64_to_i64(start.get().u.round())
                                .unwrap(),
                            cadmpeg_core::convert::truncate_f64_to_i64(start.get().v.round())
                                .unwrap(),
                            cadmpeg_core::convert::truncate_f64_to_i64(end.get().u.round())
                                .unwrap(),
                            cadmpeg_core::convert::truncate_f64_to_i64(end.get().v.round())
                                .unwrap(),
                        ),
                        _ => panic!("unexpected branch"),
                    }
                })
                .collect::<Vec<_>>(),
            SketchProfileRegion::Loops { .. } => panic!("expected trimmed"),
        };
        names.sort_unstable();
        names
    };

    assert_eq!(
        extract_outer(first_geom, &[1, 2, 3, 4]),
        extract_outer(second_geom, &[8, 5, 7, 6])
    );
}

#[test]
fn open_curves_and_other_sketch_entities_stay_unresolved() {
    // Open L-shape does not bound any closed region.
    let open = vec![line((0.0, 0.0), (2.0, 0.0)), line((2.0, 0.0), (2.0, 2.0))];
    let (sketch, entities, curves, scope) = fixture_with(open, &[], &[1, 2]);
    let profile = bound_fixture((sketch, entities, curves, scope));
    assert!(
        matches!(
            profile,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ),
        "open curves must stay unresolved, got {profile:?}"
    );

    // Closed square whose entity belongs to another sketch stays unresolved.
    let closed = vec![
        line((0.0, 0.0), (2.0, 0.0)),
        line((2.0, 0.0), (2.0, 2.0)),
        line((2.0, 2.0), (0.0, 2.0)),
        line((0.0, 2.0), (0.0, 0.0)),
    ];
    let (sketch, mut entities, curves, scope) =
        fixture_with(closed, &[&[0, 1, 2, 3]], &[1, 2, 3, 4]);
    let later = cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#999").unwrap();
    let moved = SketchEntity::new(
        entities[0].id().clone(),
        later,
        entities[0].geometry.clone(),
    );
    entities[0] = moved;
    let profile = bound_fixture((sketch, entities, curves, scope));
    assert!(
        matches!(
            profile,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ),
        "curve owned by a different sketch must stay unresolved, got {profile:?}"
    );
}

#[test]
fn split_curve_carrier_pieces_resolve_when_secondary_ids_change_and_reject_parallel_curves() {
    let sketch_id = cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#42").unwrap();
    let frame = SketchFrame::new(
        Point3::new(0.0, 0.0, 10.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    let curve_ident = |record_index: u32, primary: u64, secondary: u64| SketchCurveIdentity {
        id: format!("f3d:Design/BulkStream.dat:curve#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: "300".to_owned().try_into().unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(primary).unwrap(),
        secondary_id: secondary,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: Some(false),
        fixed: None,
    };
    let entity = |primary: u64, secondary: u64, geom: SketchGeometry| {
        SketchEntity::new(
            crate::ids::neutral_sketch_curve_id(&sketch_id, primary, secondary),
            sketch_id.clone(),
            geom,
        )
    };
    let make_scope = |members: Vec<serde_json::Value>| -> DesignParameterScope {
        let operand: DesignSketchProfileOperand = json::from_value(json!({
            "scope_reference_ordinal": 0, "record_index": 100, "byte_offset": 10,
            "class_tag": "301", "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
            "asset_id_offset": 20, "entity_id": "0_42", "entity_suffix": 42,
            "entity_reference_offset": 100, "paired_class_tag": "259", "paired_byte_offset": 200,
            "region_selection": {
                "record_index": 103, "byte_offset": 300, "class_tag": "302",
                "region_count_offset": 336,
                "regions": [{"member_count_offset": 340, "members": members}],
                "companion_class_tag": "260", "companion_byte_offset": 700,
            }
        }))
        .unwrap();
        DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:scope#10",
            DesignScopePayload::Extrude(Some(DesignExtrudeScope {
                extrude_profile: Some(operand),
                ..DesignExtrudeScope::default()
            })),
            10,
        )
    };
    let sketch = Sketch {
        id: sketch_id.clone(),
        name: None,
        visible: None,
        frame,
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };

    // Positive: top horizontal carrier primary_id=10 was split into two collinear segments
    // (10, 101) and (10, 102) on two adjacent squares, while the member still names stale
    // (10, 99). The unique right-hand square matching concrete curves [13, 14, 15] resolves.
    let entities = vec![
        entity(10, 101, line((0.0, 2.0), (2.0, 2.0))),
        entity(10, 102, line((2.0, 2.0), (4.0, 2.0))),
        entity(11, 0, line((0.0, 0.0), (2.0, 0.0))),
        entity(12, 0, line((0.0, 2.0), (0.0, 0.0))),
        entity(13, 0, line((2.0, 0.0), (2.0, 2.0))),
        entity(14, 0, line((2.0, 0.0), (4.0, 0.0))),
        entity(15, 0, line((4.0, 0.0), (4.0, 2.0))),
    ];
    let curves = vec![
        curve_ident(1, 10, 101),
        curve_ident(2, 10, 102),
        curve_ident(3, 11, 0),
        curve_ident(4, 12, 0),
        curve_ident(5, 13, 0),
        curve_ident(6, 14, 0),
        curve_ident(7, 15, 0),
    ];
    let right_scope = make_scope(vec![
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 10, "curve_secondary_id": 99, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 2, 2, 0, 0], "incidence_words_offset": 8}),
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 13, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 14, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 15, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
    ]);
    let resolved = bound_fixture((sketch.clone(), entities, curves, right_scope));
    let ProfileRef::Planar(PlanarProfileRef::SketchRegions { regions, .. }) = resolved else {
        panic!("expected resolved split-carrier region, got {resolved:?}");
    };
    assert_eq!(regions.len(), 1);
    let SketchProfileRegion::Trimmed { outer_boundary, .. } = &regions[0] else {
        panic!("expected trimmed region");
    };
    let expected_split = crate::ids::neutral_sketch_curve_id(&sketch_id, 10, 102);
    let left_split = crate::ids::neutral_sketch_curve_id(&sketch_id, 10, 101);
    assert!(outer_boundary.iter().any(|u| u.entity == expected_split));
    assert!(!outer_boundary.iter().any(|u| u.entity == left_split));

    // Negative: two parallel non-collinear segments sharing primary_id=20 MUST stay unresolved.
    let parallel_entities = vec![
        entity(20, 101, line((0.0, 2.0), (2.0, 2.0))),
        entity(20, 102, line((0.0, 2.5), (2.0, 2.5))),
        entity(21, 0, line((0.0, 0.0), (2.0, 0.0))),
        entity(22, 0, line((0.0, 0.0), (0.0, 2.0))),
        entity(23, 0, line((2.0, 0.0), (2.0, 2.0))),
    ];
    let parallel_curves = vec![
        curve_ident(1, 20, 101),
        curve_ident(2, 20, 102),
        curve_ident(3, 21, 0),
        curve_ident(4, 22, 0),
        curve_ident(5, 23, 0),
    ];
    let parallel_scope = make_scope(vec![
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 20, "curve_secondary_id": 99, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 21, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 22, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
        json!({"kind": 3, "kind_offset": 0, "curve_primary_id": 23, "curve_primary_id_offset": 4, "incidence_words": [0, 0, 0, 0, 1, 1, 0, 0], "incidence_words_offset": 8}),
    ]);
    let unresolved = bound_fixture((sketch, parallel_entities, parallel_curves, parallel_scope));
    assert!(
        matches!(
            unresolved,
            ProfileRef::Planar(PlanarProfileRef::SketchSelection { .. })
        ),
        "non-collinear entities sharing a primary id must stay unresolved, got {unresolved:?}"
    );
}
