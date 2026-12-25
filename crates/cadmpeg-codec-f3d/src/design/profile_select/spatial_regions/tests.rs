// SPDX-License-Identifier: Apache-2.0

use crate::design::extrude_travel::{TravelEnd, TravelSides};
use crate::design::sketches::{
    SpatialSketch, SpatialSketchEntity, SpatialSketchEntityUse, SpatialSketchGeometry,
    SpatialSketchProfile,
};
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::SpatialSketchId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::Length;

use super::{
    certified_profiles, distinct_profiles, stored_region_profiles, SpatialFrame,
    SpatialFrameProfiles,
};
use crate::ids::neutral_spatial_sketch_curve_id;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_relations::SketchRelationOperand;
use crate::records::topology::extrude_selection::{
    DesignExtrudeSelectionGroup, DesignExtrudeSelectionMember,
};
use crate::records::topology::sketch_profile::DesignSketchProfileOperand;

mod curve_groups;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const TOLERANCE: f64 = 1.0e-6;
const OWNER: u32 = 42;

/// A curve as its persistent identity pair and geometry.
type Curve = ((u64, u64), SpatialSketchGeometry);

fn line(start: (f64, f64), end: (f64, f64)) -> SpatialSketchGeometry {
    SpatialSketchGeometry::line(
        Point3::new(start.0, start.1, 0.0),
        Point3::new(end.0, end.1, 0.0),
    )
    .unwrap()
}

fn circle(center: (f64, f64), radius: f64) -> SpatialSketchGeometry {
    SpatialSketchGeometry::circle(
        Point3::new(center.0, center.1, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        Length::new(radius).unwrap(),
    )
    .unwrap()
}

/// A square of curves 1 through 4, a circle 5 and a coincident circle 6
/// drawn again, and four projected lines with secondary identities that bound
/// no profile. Profiles: the square, circle 5, circle 6.
fn fixture() -> (
    SpatialSketch,
    Vec<SpatialSketchEntity>,
    Vec<SketchCurveIdentity>,
) {
    fixture_of(&SpatialSketchId::mint("f3d:model:spatial-sketch#fixture").unwrap())
}

/// [`fixture`] as the Sketch `id`.
fn fixture_of(
    id: &SpatialSketchId,
) -> (
    SpatialSketch,
    Vec<SpatialSketchEntity>,
    Vec<SketchCurveIdentity>,
) {
    let curves: Vec<Curve> = vec![
        ((1, 0), line((0.0, 0.0), (10.0, 0.0))),
        ((2, 0), line((10.0, 0.0), (10.0, 10.0))),
        ((3, 0), line((10.0, 10.0), (0.0, 10.0))),
        ((4, 0), line((0.0, 10.0), (0.0, 0.0))),
        ((5, 0), circle((20.0, 5.0), 2.0)),
        ((6, 0), circle((20.0, 5.0), 2.0)),
        ((7, 70), line((2.0, 2.0), (4.0, 2.0))),
        ((8, 80), line((4.0, 2.0), (4.0, 4.0))),
        ((9, 90), line((4.0, 4.0), (2.0, 4.0))),
        ((10, 100), line((2.0, 4.0), (2.0, 2.0))),
    ];
    let mut entities = Vec::new();
    let mut identities = Vec::new();
    for ((primary, secondary), geometry) in curves {
        entities.push(SpatialSketchEntity::new(
            neutral_spatial_sketch_curve_id(id, primary, secondary),
            id.clone(),
            geometry,
        ));
        identities.push(SketchCurveIdentity {
            id: format!("{STREAM}:curve#{primary}"),
            record_index: u32::try_from(primary).unwrap(),
            owner_reference: Some(OWNER),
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
            construction: None,
            fixed: None,
        });
    }
    let profile = |primaries: &[u64]| {
        SpatialSketchProfile::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            primaries
                .iter()
                .map(|primary| SpatialSketchEntityUse {
                    entity: neutral_spatial_sketch_curve_id(id, *primary, 0),
                    reversed: false,
                })
                .collect(),
        )
        .unwrap()
    };
    let sketch = SpatialSketch {
        id: id.clone(),
        name: None,
        visible: None,
        native_ref: None,
        profiles: vec![profile(&[1, 2, 3, 4]), profile(&[5]), profile(&[6])],
    };
    (sketch, entities, identities)
}

/// A frame whose nested selection has, per selected region, the rings of
/// `(primary, secondary)` members.
fn operand(regions: &[Vec<Vec<(u32, u32)>>]) -> DesignSketchProfileOperand {
    let mut loops = Vec::new();
    for (ordinal, rings) in regions.iter().enumerate() {
        for ring in rings {
            let members: Vec<_> = ring
                .iter()
                .map(|(primary, secondary)| {
                    json!({
                        "kind": 3,
                        "kind_offset": 0,
                        "curve_primary_id": primary,
                        "curve_primary_id_offset": 4,
                        "incidence_words": [0, secondary, 0, 0, 1, 1, 0, 0],
                        "incidence_words_offset": 8
                    })
                })
                .collect();
            loops.push(json!({
                "member_count_offset": 340,
                "members": members,
                "region_ordinal": ordinal
            }));
        }
    }
    json::from_value(json!({
        "scope_reference_ordinal": 0,
        "record_index": 100,
        "byte_offset": 10,
        "class_tag": "317",
        "asset_id": "01234567-89ab-cdef-0123-456789abcdef",
        "asset_id_offset": 20,
        "entity_id": format!("Sketch_{OWNER}"),
        "entity_suffix": OWNER,
        "entity_reference_offset": 100,
        "paired_class_tag": "268",
        "paired_byte_offset": 200,
        "region_selection": {
            "record_index": 103,
            "byte_offset": 300,
            "class_tag": "310",
            "region_count_offset": 336,
            "regions": loops,
            "companion_class_tag": "257",
            "companion_byte_offset": 700
        }
    }))
    .unwrap()
}

fn frame<'a>(
    operand: &'a DesignSketchProfileOperand,
    sketch: &'a SpatialSketch,
    entities: &'a [SpatialSketchEntity],
    identities: &'a [SketchCurveIdentity],
) -> SpatialFrame<'a> {
    SpatialFrame {
        stream: STREAM,
        operand: Some(operand),
        sketch,
        curve_identities: identities,
        entities,
        histories: &[],
        state_ids: None,
        linear_tolerance: TOLERANCE,
        angular_tolerance: 1.0e-9,
    }
}

/// The profiles that the stored rings of `regions` name in the fixture sketch.
fn stored_profiles(regions: &[Vec<Vec<(u32, u32)>>]) -> Option<Vec<u32>> {
    let (sketch, entities, identities) = fixture();
    let operand = operand(regions);
    stored_region_profiles(&frame(&operand, &sketch, &entities, &identities))
}

#[test]
fn a_ring_that_names_one_profile_boundary_selects_that_profile() {
    assert_eq!(
        stored_profiles(&[
            vec![vec![(3, 0), (1, 0), (4, 0), (2, 0)]],
            vec![vec![(6, 0)]],
        ]),
        Some(vec![0, 2])
    );
}

#[test]
fn a_selected_region_with_a_hole_ring_stays_unresolved() {
    // The square with the projected inner square as its hole.
    assert_eq!(
        stored_profiles(&[vec![
            vec![(1, 0), (2, 0), (3, 0), (4, 0)],
            vec![(7, 70), (8, 80), (9, 90), (10, 100)],
        ]]),
        None
    );
}

#[test]
fn a_ring_of_curves_in_no_profile_stays_unresolved() {
    assert_eq!(
        stored_profiles(&[vec![vec![(7, 70), (8, 80), (9, 90), (10, 100)]]]),
        None
    );
}

#[test]
fn a_member_names_a_curve_by_its_primary_and_secondary_identity() {
    let (sketch, entities, identities) = fixture();
    // Curve 7 has secondary identity 70; a member that stores 71 names no curve,
    // and a member that stores zero names the curve by its primary identity.
    let operand = operand(&[vec![vec![(7, 71), (8, 80), (9, 0)]]]);
    let members = &operand.region_selection.as_ref().unwrap().regions[0].members;
    let named = |index: usize| {
        super::super::spatial_profile_member_entity(
            STREAM,
            OWNER,
            &members[index],
            &sketch,
            &identities,
            &entities,
        )
        .map(|entity| entity.id().clone())
    };
    assert_eq!(named(0), None);
    assert_eq!(
        named(1),
        Some(neutral_spatial_sketch_curve_id(&sketch.id, 8, 80))
    );
    assert_eq!(
        named(2),
        Some(neutral_spatial_sketch_curve_id(&sketch.id, 9, 90))
    );
}

#[test]
fn a_ring_of_coincident_circles_names_the_profile_of_its_first_member() {
    let (sketch, entities, identities) = fixture();
    let operand = operand(&[vec![vec![(6, 0), (5, 0)]], vec![vec![(5, 0), (6, 0)]]]);
    let frame = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(stored_region_profiles(&frame), Some(vec![2, 1]));
    assert_eq!(distinct_profiles(&frame, &[2, 1]), Some(vec![2]));
}

#[test]
fn a_ring_that_names_part_of_a_profile_boundary_stays_unresolved() {
    assert_eq!(stored_profiles(&[vec![vec![(1, 0), (2, 0), (3, 0)]]]), None);
}

#[test]
fn a_profile_drawn_twice_is_named_once() {
    let (sketch, entities, identities) = fixture();
    let operand = operand(&[vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]]]);
    let frame = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(distinct_profiles(&frame, &[0, 1, 2]), Some(vec![0, 1]));
    assert_eq!(distinct_profiles(&frame, &[2, 1, 0]), Some(vec![2, 0]));
}

#[test]
fn a_stored_ring_without_a_transition_is_stated_as_assumed() {
    let (sketch, entities, identities) = fixture();
    let operand = operand(&[vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]]]);
    let frame = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(
        certified_profiles(&frame, None),
        Some(SpatialFrameProfiles::Assumed(vec![0]))
    );
}

#[test]
fn stored_groups_without_a_transition_are_stated_as_assumed() {
    let (sketch, entities, identities) = fixture();
    let mut operand = operand(&[]);
    operand.region_selection = None;
    let frame = frame(&operand, &sketch, &entities, &identities);
    // Profile 2 traces the same circle as profile 1 and is named once.
    assert_eq!(
        certified_profiles(&frame, Some(vec![1, 2])),
        Some(SpatialFrameProfiles::Assumed(vec![1]))
    );
}

#[test]
fn an_unresolved_ring_without_a_transition_stays_native() {
    let (sketch, entities, identities) = fixture();
    let operand = operand(&[vec![vec![(1, 0), (2, 0), (3, 0)]]]);
    let frame = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(certified_profiles(&frame, None), None);
}

#[test]
fn the_one_profile_of_a_sketch_without_a_transition_is_stated_as_assumed() {
    let (mut sketch, entities, identities) = fixture();
    sketch.profiles.truncate(1);
    let mut operand = operand(&[]);
    operand.region_selection = None;
    let frame = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(
        certified_profiles(&frame, None),
        Some(SpatialFrameProfiles::Assumed(vec![0]))
    );
}

#[test]
fn every_profile_of_a_sketch_without_a_transition_stays_native() {
    let (sketch, entities, identities) = fixture();
    let mut operand = operand(&[]);
    operand.region_selection = None;
    let frame = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(certified_profiles(&frame, None), None);
}

#[test]
fn a_selected_region_with_more_than_one_loop_has_holes() {
    let one_loop = operand(&[
        vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]],
        vec![vec![(5, 0)]],
    ]);
    assert!(super::regions_without_holes(
        one_loop.region_selection.as_ref().unwrap()
    ));
    let holed = operand(&[vec![
        vec![(1, 0), (2, 0), (3, 0), (4, 0)],
        vec![(7, 70), (8, 80), (9, 90), (10, 100)],
    ]]);
    assert!(!super::regions_without_holes(
        holed.region_selection.as_ref().unwrap()
    ));
}

#[test]
fn only_one_distinct_profile_leaves_a_single_candidate() {
    let (mut sketch, entities, identities) = fixture();
    let operand = operand(&[vec![vec![(5, 0)]]]);
    // The square and the circle drawn twice are two distinct regions.
    let both = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(distinct_profiles(&both, &[0, 1, 2]), Some(vec![0, 1]));
    // The circle drawn twice alone is one region.
    sketch.profiles.remove(0);
    let circles = frame(&operand, &sketch, &entities, &identities);
    assert_eq!(distinct_profiles(&circles, &[0, 1]), Some(vec![0]));
}

/// The profile that an Extrude with the region selection `regions` binds in
/// the fixture sketch, whose profiles have the normal `normal`, whether it is
/// inferred, and the losses, which all name the Extrude.
fn bound(
    regions: &[Vec<Vec<(u32, u32)>>],
    normal: Vector3,
) -> (
    crate::design::profiles::ProfileRef,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let end = crate::test_support::extrusion::distance(1.0);
    bound_at(regions, normal, 0.0, TravelSides::One(end))
}

/// `geometry`, a line or a circle, moved by `height` along z.
fn lifted(geometry: &SpatialSketchGeometry, height: f64) -> SpatialSketchGeometry {
    let up = |point: Point3| Point3::new(point.x, point.y, point.z + height);
    match geometry {
        SpatialSketchGeometry::Line { start, end } => {
            SpatialSketchGeometry::line(up(start.get()), up(end.get())).unwrap()
        }
        SpatialSketchGeometry::Circle { center, radius, .. } => SpatialSketchGeometry::circle(
            up(center.get()),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            Length::new(radius.get()).unwrap(),
        )
        .unwrap(),
        _ => panic!("a line or a circle"),
    }
}

/// [`bound`] with the curves at `height` over the Sketch plane and an Extrude
/// that travels to `sides`.
fn bound_at(
    regions: &[Vec<Vec<(u32, u32)>>],
    normal: Vector3,
    height: f64,
    sides: TravelSides,
) -> (
    crate::design::profiles::ProfileRef,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let (mut sketch, mut entities, identities) = fixture();
    for profile in &mut sketch.profiles {
        profile.normal = cadmpeg_ir::units::UnitVector3::normalized(normal).unwrap();
        profile.origin =
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(0.0, 0.0, height)).unwrap();
    }
    for entity in &mut entities {
        entity.geometry = lifted(&entity.geometry, height);
    }
    bound_in((sketch, entities, identities), regions, sides, (&[], &[]))
}

/// The profile that an Extrude with the region selection `regions` and the
/// selection groups `selected` binds in a Sketch, as in [`bound`].
fn bound_in(
    (sketch, entities, identities): (
        SpatialSketch,
        Vec<SpatialSketchEntity>,
        Vec<SketchCurveIdentity>,
    ),
    regions: &[Vec<Vec<(u32, u32)>>],
    sides: TravelSides,
    selected: (
        &[DesignExtrudeSelectionGroup],
        &[DesignExtrudeSelectionMember],
    ),
) -> (
    crate::design::profiles::ProfileRef,
    bool,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::design::profile_select::{
        bind_extrude_profile_selections, ExtrudeBindInputs, ExtrudeProfileResolution,
        ProfileGeometryWork, SketchCurveSelectionResolution,
    };
    use crate::design::profiles::{PlanarProfileRef, ProfileRef};
    use crate::records::feature::scope::{
        DesignExtrudeScope, DesignParameterScope, DesignScopePayload,
    };

    let operand = operand(regions);
    let mut placement = crate::test_support::region_selection::sketch_placement();
    placement.entity_id = operand.entity_id.clone();
    let placements = [placement];
    let scope = DesignParameterScope::empty(
        &format!("{STREAM}:scope#7"),
        DesignScopePayload::Extrude(Some(DesignExtrudeScope {
            extrude_profile: Some(operand),
            ..DesignExtrudeScope::default()
        })),
        7,
    );
    let planar = cadmpeg_ir::design::ids::SketchId::mint("f3d:model:sketch#fixture").unwrap();
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Sketch(planar)),
    );
    extrusion.travel.sides = sides;
    let spatial_sketches = [sketch];
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: selected.0,
                members: selected.1,
                sketches: &[],
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &[],
                    operands: &[],
                    profile_curves: &[],
                    placements: &placements,
                    curve_identities: &identities,
                    sketches: &[],
                    sketch_entities: &[],
                    spatial_sketches: &spatial_sketches,
                    spatial_sketch_entities: &entities,
                },
                resolution: ExtrudeProfileResolution {
                    entities: &[],
                    spatial_sketches: &spatial_sketches,
                    spatial_entities: &entities,
                    histories: &[],
                    scope_histories: &std::collections::HashMap::new(),
                    linear_tolerance: TOLERANCE,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
        )
        .unwrap()
    });
    let named = format!("Feature {} ", extrusion.feature);
    assert!(losses.iter().all(|loss| loss.message.starts_with(&named)));
    assert!(work.losses().is_empty());
    (extrusion.profile, extrusion.inferred, losses)
}

const UP: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

#[test]
fn an_extrude_binds_the_profile_of_the_spatial_sketch_that_its_operand_names() {
    use crate::design::profiles::ProfileRef;
    use crate::loss::F3dLossCode;
    let square = || vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]];
    let sketch = fixture().0.id;
    let profiles = |indices| ProfileRef::spatial_sketch_profiles(sketch.clone(), indices).unwrap();

    let (profile, inferred, losses) = bound(&[square()], UP);
    assert_eq!(profile, profiles(vec![0]));
    assert!(inferred, "no transition certifies the profile");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureSpatialProfileTransitionAssumed.kind()
    );

    let (profile, inferred, losses) = bound(&[square(), vec![vec![(5, 0)]]], UP);
    assert_eq!(profile, profiles(vec![0, 1]));
    assert!(inferred, "no transition certifies the profiles");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        F3dLossCode::FeatureSpatialProfileTransitionAssumed.kind()
    );
    assert!(loss.message.contains("selects several profiles"));
}

#[test]
fn a_profile_inside_another_selected_profile_leaves_the_pick_native() {
    use crate::design::profiles::ProfileRef;
    let (mut sketch, entities, identities) = fixture();
    let mut inner = sketch.profiles[0].clone();
    inner.boundary = [(7, 70), (8, 80), (9, 90), (10, 100)]
        .map(|(primary, secondary)| SpatialSketchEntityUse {
            entity: neutral_spatial_sketch_curve_id(&sketch.id, primary, secondary),
            reversed: false,
        })
        .to_vec();
    sketch.profiles.push(inner);
    let (profile, inferred, losses) = bound_in(
        (sketch, entities, identities),
        &[
            vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]],
            vec![vec![(7, 70), (8, 80), (9, 90), (10, 100)]],
        ],
        TravelSides::One(crate::test_support::extrusion::distance(1.0)),
        (&[], &[]),
    );
    assert!(matches!(profile, ProfileRef::SpatialSketchSelection { .. }));
    assert!(!inferred, "the pick stays native");
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::FeatureProfileRegionUnresolved.kind()
    );
    assert!(loss.message.contains("selects the profiles [0, 3]"));
}

#[test]
fn the_stored_rings_select_the_profiles_before_a_selection_group() {
    use crate::design::profile_select::tests::resolution_rules::{extrude_group, make_member};
    use crate::design::profiles::ProfileRef;
    let square = || vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]];
    let circle = || vec![vec![(5, 0)]];
    let curve = |primary_id| SketchRelationOperand::Curve {
        record_index: 5,
        primary_id,
        secondary_id: 0,
    };
    for (name, geometry, regions, expected) in [
        (
            "identities of no curve",
            None,
            vec![square(), circle()],
            vec![0, 1],
        ),
        (
            "identities of a curve that no ring names",
            Some(curve(5)),
            vec![square()],
            vec![0],
        ),
        (
            "rings of no profile",
            Some(curve(5)),
            vec![vec![vec![(1, 0), (2, 0)]]],
            vec![1],
        ),
    ] {
        let (sketch, entities, identities) = fixture();
        let id = sketch.id.clone();
        let members = [(0, 201), (1, 202)]
            .map(|(ordinal, record)| make_member(9, ordinal, record, geometry.clone()));
        let (profile, _, _) = bound_in(
            (sketch, entities, identities),
            &regions,
            TravelSides::One(crate::test_support::extrusion::distance(1.0)),
            (&[extrude_group(vec![201, 202])], &members),
        );
        assert_eq!(
            profile,
            ProfileRef::spatial_sketch_profiles(id, expected).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn a_profile_off_the_sketch_plane_reports_the_assumed_start() {
    let code = crate::loss::F3dLossCode::FeatureExtrudeSpatialProfileStartAssumed.kind();
    let distance = || crate::test_support::extrusion::distance(1.0);
    let through = || TravelEnd::ThroughAll;
    for (height, sides, assumed) in [
        (0.0, TravelSides::One(distance()), false),
        (0.5 * TOLERANCE, TravelSides::One(distance()), false),
        (12.0, TravelSides::One(distance()), true),
        (-12.0, TravelSides::One(through()), true),
        (12.0, TravelSides::Two(distance(), through()), true),
        (12.0, TravelSides::Symmetric(distance()), true),
        (12.0, TravelSides::Two(through(), through()), false),
        (12.0, TravelSides::Symmetric(through()), false),
    ] {
        let square = vec![vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]]];
        let (_, _, losses) = bound_at(&square, UP, height, sides.clone());
        assert_eq!(
            losses.iter().filter(|loss| loss.code == code).count(),
            usize::from(assumed),
            "{height} {sides:?}"
        );
        let mut several = square;
        several.push(vec![vec![(5, 0)]]);
        let (_, _, losses) = bound_at(&several, UP, height, sides.clone());
        assert_eq!(
            losses.iter().filter(|loss| loss.code == code).count(),
            usize::from(assumed),
            "several profiles, {height} {sides:?}"
        );
    }
}

#[test]
fn an_extrude_of_a_spatial_sketch_that_stays_native_names_its_reason() {
    use crate::design::profiles::ProfileRef;
    use crate::loss::F3dLossCode;
    let square = || vec![vec![(1, 0), (2, 0), (3, 0), (4, 0)]];
    let across = Vector3::new(1.0, 0.0, 0.0);
    for (regions, normal, text) in [
        (
            vec![vec![vec![(7, 70), (8, 80), (9, 90), (10, 100)]]],
            UP,
            "names no profile",
        ),
        (vec![square()], across, "is not parallel to the plane"),
    ] {
        let (profile, inferred, losses) = bound(&regions, normal);
        assert!(matches!(profile, ProfileRef::SpatialSketchSelection { .. }));
        assert!(!inferred);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}")
        };
        assert_eq!(
            loss.code,
            F3dLossCode::FeatureProfileRegionUnresolved.kind()
        );
        assert!(loss.message.contains(text), "{}", loss.message);
    }
}
