// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::profiles::SketchProfileRegion;
use crate::design::sketches::{SketchFrame, SketchGeometry};
use crate::test_support::stream_sketch_curve;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint2, UnitVector2};

#[test]
fn an_unlisted_corner_arc_closes_the_selected_region() {
    let id = SketchId::mint("synthetic:test:sketch#rounded").unwrap();
    let ends = [
        ((0., 0.), (2., 0.)),
        ((2., 0.), (2., 1.)),
        ((1., 2.), (0., 2.)),
        ((0., 2.), (0., 0.)),
    ];
    let mut entities = ends
        .iter()
        .zip(1u64..)
        .map(|((a, b), primary)| {
            SketchEntity::new(
                crate::ids::neutral_sketch_curve_id(&id, primary, 0),
                id.clone(),
                SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let arc = crate::ids::neutral_sketch_curve_id(&id, 5, 0);
    entities.push(SketchEntity::new(
        arc.clone(),
        id.clone(),
        SketchGeometry::arc(
            Point2::new(1., 1.),
            cadmpeg_ir::scalar::Length::new(1.).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.).unwrap(),
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap(),
    ));
    let sketch = Sketch {
        id,
        name: None,
        visible: None,
        frame: xy_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let curves = (1u32..=5)
        .map(|primary| stream_sketch_curve(primary, u64::from(primary), 0))
        .collect::<Vec<_>>();
    let members = (1..=4).map(|primary| cadmpeg_core::json!({"kind_offset":0,"curve_primary_id":primary,"curve_primary_id_offset":0,"incidence_words_offset":0,"incidence_words":[0,0,0,0,1,1,0,0],"kind":3})).collect::<Vec<_>>();
    let profile: DesignSketchProfileOperand = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal":0,"record_index":1,"byte_offset":0,"class_tag":"411","asset_id":"00000000-0000-0000-0000-000000000001","asset_id_offset":1,"entity_id":"1_42","entity_suffix":42,"entity_reference_offset":2,"paired_class_tag":"262","paired_byte_offset":3,
        "region_selection":{"record_index":4,"byte_offset":0,"class_tag":"382","region_count_offset":0,"regions":[{"member_count_offset":0,"members":members}],"companion_class_tag":"291","companion_byte_offset":0}
    })).unwrap();
    crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let histories = std::collections::HashMap::new();
        let resolution = crate::design::profile_select::ExtrudeProfileResolution {
            entities: &entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &histories,
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        assert!(
            resolve("stream", &profile, &sketch, &curves, &entities, resolution, true)?.is_none()
        );
        let (selected, bridge) = resolve_assumed_boundary(
            "stream", &profile, &sketch, &curves, &entities, resolution, None,
        )?;
        let bridge = bridge.expect("the arc-bridge loss");
        assert_eq!(
            bridge.code.local_code(),
            "feature.profile-arc-bridge-assumed"
        );
        assert!(!work.assumed_flags()[12]);
        assert!(work
            .losses()
            .iter()
            .all(|loss| loss.code.local_code() != "feature.profile-later-curve-boundary-assumed"));
        let selected = selected.unwrap();
        let PlanarProfileRef::SketchRegions { regions, .. } = selected else {
            panic!("explicit region")
        };
        let [SketchProfileRegion::Trimmed {
            outer_boundary,
            hole_boundaries,
        }] = regions.as_slice()
        else {
            panic!("one trimmed region")
        };
        assert!(hole_boundaries.is_empty());
        assert!(outer_boundary.iter().any(|use_| use_.entity == arc));
        let mut ambiguous = entities.clone();
        ambiguous.push(SketchEntity::new(
            crate::ids::neutral_sketch_curve_id(&sketch.id, 6, 0),
            sketch.id.clone(),
            entities.last().unwrap().geometry.clone(),
        ));
        assert!(
            resolve_arc_bridges("stream", &profile, &sketch, &curves, &ambiguous, resolution,)?
                .is_none()
        );
        Ok::<_, CodecError>(())
    })
    .unwrap();
}

fn line(id: &SketchId, primary: u64, a: (f64, f64), b: (f64, f64)) -> SketchEntity {
    SketchEntity::new(
        crate::ids::neutral_sketch_curve_id(id, primary, 0),
        id.clone(),
        SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
    )
}

fn arc(
    id: &SketchId,
    primary: u64,
    center: (f64, f64),
    radius: f64,
    angles: (f64, f64),
) -> SketchEntity {
    SketchEntity::new(
        crate::ids::neutral_sketch_curve_id(id, primary, 0),
        id.clone(),
        SketchGeometry::arc(
            Point2::new(center.0, center.1),
            cadmpeg_ir::scalar::Length::new(radius).unwrap(),
            cadmpeg_ir::scalar::Angle::new(angles.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(angles.1).unwrap(),
        )
        .unwrap(),
    )
}

fn xy_frame() -> SketchFrame {
    SketchFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap()
}

fn sketch_of(id: SketchId) -> Sketch {
    Sketch {
        id,
        name: None,
        visible: None,
        frame: xy_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    }
}

fn curve_identity(primary: u32, tail_marker: Option<u8>) -> SketchCurveIdentity {
    SketchCurveIdentity {
        tail_marker,
        ..stream_sketch_curve(primary, u64::from(primary), 0)
    }
}

/// A selection that lists curves `1..=listed` as one counted ring.
fn operand(listed: u32) -> DesignSketchProfileOperand {
    let members = (1..=listed).map(|primary| cadmpeg_core::json!({"kind_offset":0,"curve_primary_id":primary,"curve_primary_id_offset":0,"incidence_words_offset":0,"incidence_words":[0,0,0,0,1,1,0,0],"kind":3})).collect::<Vec<_>>();
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal":0,"record_index":1,"byte_offset":0,"class_tag":"411","asset_id":"00000000-0000-0000-0000-000000000001","asset_id_offset":1,"entity_id":"1_42","entity_suffix":42,"entity_reference_offset":2,"paired_class_tag":"262","paired_byte_offset":3,
        "region_selection":{"record_index":4,"byte_offset":0,"class_tag":"382","region_count_offset":0,"regions":[{"member_count_offset":0,"members":members}],"companion_class_tag":"291","companion_byte_offset":0}
    })).unwrap()
}

/// The outcomes of the normal path (assumptions refused, then allowed) and of
/// the bridge path.
fn outcomes(
    listed: u32,
    sketch: &Sketch,
    entities: &[SketchEntity],
    curves: &[SketchCurveIdentity],
) -> [bool; 3] {
    let profile = operand(listed);
    crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let histories = std::collections::HashMap::new();
        let resolution = crate::design::profile_select::ExtrudeProfileResolution {
            entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &histories,
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        let strict = resolve(
            "stream", &profile, sketch, curves, entities, resolution, false,
        )?;
        let lenient = resolve(
            "stream", &profile, sketch, curves, entities, resolution, true,
        )?;
        let bridged =
            resolve_arc_bridges("stream", &profile, sketch, curves, entities, resolution)?;
        Ok::<_, CodecError>([strict.is_some(), lenient.is_some(), bridged.is_some()])
    })
    .unwrap()
}

/// The straight sides of a rectangle with one rounded corner, without the arc.
fn rounded_sides(id: &SketchId) -> Vec<SketchEntity> {
    vec![
        line(id, 1, (0., 0.), (2., 0.)),
        line(id, 2, (2., 0.), (2., 1.)),
        line(id, 3, (1., 2.), (0., 2.)),
        line(id, 4, (0., 2.), (0., 0.)),
    ]
}

/// Three lines of a rounded rectangle; curve 4 is the unlisted corner arc and
/// `extra` entities follow it.
fn rounded_with(extra: Vec<SketchEntity>, marker: Option<u8>) -> [bool; 3] {
    let id = rounded_id();
    let mut entities = rounded_sides(&id);
    entities.push(arc(&id, 5, (1., 1.), 1., (0., std::f64::consts::FRAC_PI_2)));
    entities.extend(extra);
    if marker.is_some() {
        entities[4].native_ref = Some("stream:curve-5".to_owned());
    }
    let curves = (1u32..=u32::try_from(entities.len()).unwrap())
        .map(|primary| curve_identity(primary, (primary == 5).then_some(marker).flatten()))
        .collect::<Vec<_>>();
    outcomes(4, &sketch_of(id), &entities, &curves)
}

fn rounded_id() -> SketchId {
    SketchId::mint("synthetic:test:sketch#rounded").unwrap()
}

#[test]
fn an_unlisted_arc_that_a_counted_ring_never_names_is_not_a_bridge() {
    assert_eq!(rounded_with(Vec::new(), None), [false, false, true]);
    assert_eq!(rounded_with(Vec::new(), Some(1)), [false, false, false]);
}

#[test]
fn a_construction_arc_or_a_full_circle_is_not_a_bridge() {
    let id = rounded_id();
    let mut construction = arc(&id, 5, (1., 1.), 1., (0., std::f64::consts::FRAC_PI_2));
    construction.construction = true;
    let circle = arc(&id, 5, (1., 1.), 1., (0., std::f64::consts::TAU));
    for replacement in [construction, circle] {
        let mut entities = rounded_sides(&id);
        entities.push(replacement);
        let curves = (1u32..=5)
            .map(|primary| curve_identity(primary, None))
            .collect::<Vec<_>>();
        assert_eq!(
            outcomes(4, &sketch_of(id.clone()), &entities, &curves),
            [false, false, false]
        );
    }
}

#[test]
fn an_arc_and_a_line_that_both_fit_give_no_bridge() {
    let id = rounded_id();
    let chord = line(&id, 6, (2., 1.), (1., 2.));
    assert_eq!(rounded_with(vec![chord], None), [false, false, false]);
}

#[test]
fn a_unique_joining_line_is_not_a_bridge() {
    let id = rounded_id();
    let mut entities = rounded_sides(&id);
    entities.push(line(&id, 5, (2., 1.), (1., 2.)));
    let curves = (1u32..=5)
        .map(|primary| curve_identity(primary, None))
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes(4, &sketch_of(id), &entities, &curves),
        [false, false, false]
    );
}

#[test]
fn a_region_refused_only_by_an_assumption_gate_is_not_bridged() {
    // The listed rectangle closes a region only when the island absence of an
    // ellipse that crosses its side is assumed. An arc outside the rectangle
    // joins two of its corners and leaves it closed.
    let id = rounded_id();
    let mut entities = vec![
        line(&id, 1, (0., 0.), (2., 0.)),
        line(&id, 2, (2., 0.), (2., 2.)),
        line(&id, 3, (2., 2.), (0., 2.)),
        line(&id, 4, (0., 2.), (0., 0.)),
    ];
    entities.push(arc(
        &id,
        5,
        (2., 2.),
        2.,
        (-std::f64::consts::FRAC_PI_2, std::f64::consts::PI),
    ));
    entities.push(SketchEntity::new(
        crate::ids::neutral_sketch_curve_id(&id, 6, 0),
        id.clone(),
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: FinitePoint2::new(Point2::new(2.5, 1.)).unwrap(),
            major: UnitVector2::new([1., 0.]).unwrap(),
            radii: [1., 0.5].map(|size| PositiveLength::new(size).unwrap()),
            range: None,
        }),
    ));
    let curves = (1u32..=6)
        .map(|primary| curve_identity(primary, None))
        .collect::<Vec<_>>();
    assert_eq!(
        outcomes(4, &sketch_of(id), &entities, &curves),
        [false, true, false]
    );
}

fn with_resolution<T>(
    entities: &[SketchEntity],
    check: impl FnOnce(
        &crate::design::geometry::ProfileGeometryWork,
        crate::design::profile_select::ScopedExtrudeProfileResolution<'_>,
    ) -> Result<T, CodecError>,
) -> T {
    crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let histories = std::collections::HashMap::new();
        let resolution = crate::design::profile_select::ExtrudeProfileResolution {
            entities,
            spatial_sketches: &[],
            spatial_entities: &[],
            histories: &[],
            scope_histories: &histories,
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        }
        .scoped(&[]);
        check(&work, resolution)
    })
    .unwrap()
}

fn later_loss_charged(work: &crate::design::geometry::ProfileGeometryWork) -> bool {
    work.losses()
        .iter()
        .any(|loss| loss.code.local_code() == "feature.profile-later-curve-boundary-assumed")
}

#[test]
fn an_arc_bridge_precedes_the_later_curve_reading() {
    let id = rounded_id();
    let mut entities = rounded_sides(&id);
    entities.push(arc(&id, 5, (1., 1.), 1., (0., std::f64::consts::FRAC_PI_2)));
    entities[4].native_ref = Some("stream:curve-5".to_owned());
    let curves = (1u32..=5)
        .map(|primary| curve_identity(primary, None))
        .collect::<Vec<_>>();
    let sketch = sketch_of(id);
    let profile = operand(4);
    with_resolution(&entities, |work, resolution| {
        for allow in [false, true] {
            assert!(
                resolve("stream", &profile, &sketch, &curves, &entities, resolution, allow)?
                    .is_none()
            );
        }
        let (selected, bridge) = resolve_assumed_boundary(
            "stream", &profile, &sketch, &curves, &entities, resolution, None,
        )?;
        assert!(selected.is_some());
        assert_eq!(
            bridge.expect("the arc-bridge loss").code.local_code(),
            "feature.profile-arc-bridge-assumed"
        );
        assert!(!work.assumed_flags()[12]);
        assert!(!later_loss_charged(work));
        Ok(())
    });
}

/// A rectangle whose top-left corner is cut by curve 5, which no member of
/// the list names. Curve 6 is an ellipse that crosses the right side; the
/// face closes only when the island absence of the ellipse is assumed.
fn chamfered_rectangle() -> (Sketch, Vec<SketchEntity>, Vec<SketchCurveIdentity>) {
    let id = rounded_id();
    let mut entities = vec![
        line(&id, 1, (0., 0.), (2., 0.)),
        line(&id, 2, (2., 0.), (2., 2.)),
        line(&id, 3, (2., 2.), (0.5, 2.)),
        line(&id, 4, (0., 1.5), (0., 0.)),
        line(&id, 5, (0.5, 2.), (0., 1.5)),
    ];
    entities[4].native_ref = Some("stream:curve-5".to_owned());
    entities.push(SketchEntity::new(
        crate::ids::neutral_sketch_curve_id(&id, 6, 0),
        id.clone(),
        SketchGeometry::Curve(PlanarCurve::Ellipse {
            center: FinitePoint2::new(Point2::new(2.5, 1.)).unwrap(),
            major: UnitVector2::new([1., 0.]).unwrap(),
            radii: [1., 0.5].map(|size| PositiveLength::new(size).unwrap()),
            range: None,
        }),
    ));
    let curves = (1u32..=6)
        .map(|primary| curve_identity(primary, None))
        .collect::<Vec<_>>();
    (sketch_of(id), entities, curves)
}

#[test]
fn a_later_match_refused_by_the_assumption_gate_charges_no_later_curve_loss() {
    let (sketch, entities, curves) = chamfered_rectangle();
    let profile = operand(4);
    with_resolution(&entities, |work, resolution| {
        let flags = work.assumed_flags();
        let refused =
            resolve_counted_later("stream", &profile, &sketch, &curves, &entities, resolution)?;
        assert!(refused.is_none());
        assert_eq!(work.assumed_flags(), flags);
        work.finish_selection();
        assert!(!later_loss_charged(work));
        Ok(())
    });
    with_resolution(&entities, |work, resolution| {
        let allowed = resolve_with_bridge(
            "stream",
            &profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            (true, None, true),
        )?;
        assert!(allowed.is_some());
        assert!(work.assumed_flags()[12]);
        Ok(())
    });
}

type StoredMember = (u32, u32, [u32; 2]);

/// A selection of one selected region with the loops `own`, each with whether
/// it is a hole, made up of `atomics`. Each atomic region is an exterior loop
/// and an optional hole loop.
fn atomic_operand_of_loops(
    own: &[(&[StoredMember], bool)],
    atomics: &[(&[StoredMember], Option<&[StoredMember]>)],
) -> DesignSketchProfileOperand {
    let ring = |members: &[StoredMember], hole: bool| {
        let members = members
            .iter()
            .map(|(primary, flag, [piece, count])| cadmpeg_core::json!({"kind_offset":0,"curve_primary_id":primary,"curve_primary_id_offset":0,"incidence_words_offset":0,"incidence_words":[0,0,0,flag,piece,count,0,0],"kind":3}))
            .collect::<Vec<_>>();
        cadmpeg_core::json!({"member_count_offset":0,"members":members,"hole":hole})
    };
    let own = own
        .iter()
        .map(|(members, hole)| ring(members, *hole))
        .collect::<Vec<_>>();
    let atomics = atomics
        .iter()
        .map(|(outer, hole)| {
            let loops = std::iter::once(ring(outer, false))
                .chain(hole.iter().map(|hole| ring(hole, true)))
                .collect::<Vec<_>>();
            cadmpeg_core::json!({"region_ordinal":0,"loop_count_offset":0,"loops":loops})
        })
        .collect::<Vec<_>>();
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal":0,"record_index":1,"byte_offset":0,"class_tag":"411","asset_id":"00000000-0000-0000-0000-000000000001","asset_id_offset":1,"entity_id":"1_42","entity_suffix":42,"entity_reference_offset":2,"paired_class_tag":"262","paired_byte_offset":3,
        "region_selection":{"record_index":4,"byte_offset":0,"class_tag":"382","region_count_offset":0,"regions":own,"atomic_regions":atomics,"companion_class_tag":"291","companion_byte_offset":0}
    })).unwrap()
}

/// A plate of curves 1 to 4 with a square island of curves 5 to 8.
fn plate_with_island() -> Vec<SketchEntity> {
    let id = rounded_id();
    vec![
        line(&id, 1, (0., 0.), (10., 0.)),
        line(&id, 2, (10., 0.), (10., 8.)),
        line(&id, 3, (10., 8.), (0., 8.)),
        line(&id, 4, (0., 8.), (0., 0.)),
        line(&id, 5, (3., 3.), (5., 3.)),
        line(&id, 6, (5., 3.), (5., 5.)),
        line(&id, 7, (5., 5.), (3., 5.)),
        line(&id, 8, (3., 5.), (3., 3.)),
    ]
}

fn island(flag: u32, primaries: std::ops::RangeInclusive<u32>) -> Vec<StoredMember> {
    primaries.map(|primary| (primary, flag, [1, 1])).collect()
}

/// The exterior curves of each region that `profile` selects on `entities`.
/// `None` when the selection stays unread.
fn selected_exteriors(
    entities: &[SketchEntity],
    profile: &DesignSketchProfileOperand,
) -> Option<Vec<Vec<u32>>> {
    let curves = (1u32..)
        .zip(entities)
        .map(|(primary, _)| curve_identity(primary, None))
        .collect::<Vec<_>>();
    let sketch = sketch_of(rounded_id());
    let selected = with_resolution(entities, |_, resolution| {
        resolve(
            "stream", profile, &sketch, &curves, entities, resolution, false,
        )
    });
    let PlanarProfileRef::SketchRegions { regions, .. } = selected? else {
        panic!("sketch regions");
    };
    let exteriors = regions.iter().map(|region| {
        let SketchProfileRegion::Trimmed { outer_boundary, .. } = region else {
            panic!("a trimmed region");
        };
        let named = |entity: &SketchEntityId| {
            (1u32..)
                .zip(entities)
                .find(|(_, listed)| listed.id() == entity)
                .unwrap()
                .0
        };
        outer_boundary
            .iter()
            .map(|use_| named(&use_.entity))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect()
    });
    Some(exteriors.collect())
}

#[test]
fn a_clockwise_exterior_loop_selects_the_face_that_the_atomic_regions_leave_open() {
    let entities = plate_with_island();
    let (clockwise, inner) = (island(1, 5..=8), island(0, 5..=8));
    let plate_loop = island(0, 1..=4);
    let plate = (plate_loop.as_slice(), Some(clockwise.as_slice()));
    let loops = |island_is_hole: bool| {
        [
            (plate_loop.as_slice(), false),
            (clockwise.as_slice(), island_is_hole),
        ]
    };
    let hole = atomic_operand_of_loops(&loops(true), &[plate]);
    let plate_only = selected_exteriors(&entities, &hole).unwrap();
    assert_eq!(plate_only.len(), 1);

    let exterior = atomic_operand_of_loops(&loops(false), &[plate]);
    let filled = selected_exteriors(&entities, &exterior).unwrap();
    assert_eq!(filled, [plate_only[0].clone(), (5..=8).collect()]);

    // The atomic regions hold the face already.
    let held = atomic_operand_of_loops(&loops(false), &[plate, (inner.as_slice(), None)]);
    assert_eq!(selected_exteriors(&entities, &held).unwrap(), filled);
}

#[test]
fn an_exterior_loop_that_no_atomic_region_names_leaves_the_selection_unread() {
    let entities = plate_with_island();
    let (counterclockwise, clockwise) = (island(0, 5..=8), island(1, 5..=8));
    let plate_loop = island(0, 1..=4);
    for loop_ in [&counterclockwise, &clockwise] {
        let profile = atomic_operand_of_loops(
            &[(plate_loop.as_slice(), false), (loop_.as_slice(), false)],
            &[(plate_loop.as_slice(), None)],
        );
        assert!(selected_exteriors(&entities, &profile).is_none());
    }
}

#[test]
fn a_clockwise_exterior_loop_around_two_faces_leaves_the_selection_unread() {
    let mut entities = plate_with_island();
    entities.push(line(&rounded_id(), 9, (3., 4.), (5., 4.)));
    let clockwise: Vec<StoredMember> = vec![
        (5, 1, [1, 1]),
        (6, 1, [1, 2]),
        (6, 1, [2, 2]),
        (7, 1, [1, 1]),
        (8, 1, [1, 2]),
        (8, 1, [2, 2]),
    ];
    let plate_loop = island(0, 1..=4);
    let plate = (plate_loop.as_slice(), Some(clockwise.as_slice()));
    for (island_is_hole, selected) in [(true, Some(1)), (false, None)] {
        let profile = atomic_operand_of_loops(
            &[
                (plate_loop.as_slice(), false),
                (clockwise.as_slice(), island_is_hole),
            ],
            &[plate],
        );
        let exteriors = selected_exteriors(&entities, &profile);
        assert_eq!(exteriors.map(|exteriors| exteriors.len()), selected);
    }
}
