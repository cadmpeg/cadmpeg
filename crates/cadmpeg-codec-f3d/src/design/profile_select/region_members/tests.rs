// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design::geometry::profile_notes::ProfileNotes;
use crate::design::profiles::SketchProfileRegion;
use crate::design::scope_histories::ScopeHistories;
use crate::design::sketches::{SketchFrame, SketchGeometry};
use crate::test_support::stream_sketch_curve;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector2};

mod certified;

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
                cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&id, primary, 0),
                id.clone(),
                SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
            )
        })
        .collect::<Vec<_>>();
    let arc = cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&id, 5, 0);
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
        let histories = ScopeHistories::default();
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
        assert!(resolve(
            "stream",
            &profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            Reading::ASSUMED
        )?
        .is_none());
        let (selected, bridge) = resolve_assumed_boundary(
            "stream", &profile, &sketch, &curves, &entities, resolution, None,
        )?;
        let bridge = bridge.expect("the arc-bridge loss");
        assert_eq!(
            bridge.code.local_code(),
            "feature.profile-arc-bridge-assumed"
        );
        assert!(!work.assumed().holds(ProfileNotes::LATER_CURVE_BOUNDARY));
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
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&sketch.id, 6, 0),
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
        cadmpeg_f3d_native::ids::neutral_sketch_curve_id(id, primary, 0),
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
        cadmpeg_f3d_native::ids::neutral_sketch_curve_id(id, primary, 0),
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

fn operand(listed: u32) -> DesignSketchProfileOperand {
    let members = (1..=listed).map(|primary| cadmpeg_core::json!({"kind_offset":0,"curve_primary_id":primary,"curve_primary_id_offset":0,"incidence_words_offset":0,"incidence_words":[0,0,0,0,1,1,0,0],"kind":3})).collect::<Vec<_>>();
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "scope_reference_ordinal":0,"record_index":1,"byte_offset":0,"class_tag":"411","asset_id":"00000000-0000-0000-0000-000000000001","asset_id_offset":1,"entity_id":"1_42","entity_suffix":42,"entity_reference_offset":2,"paired_class_tag":"262","paired_byte_offset":3,
        "region_selection":{"record_index":4,"byte_offset":0,"class_tag":"382","region_count_offset":0,"regions":[{"member_count_offset":0,"members":members}],"companion_class_tag":"291","companion_byte_offset":0}
    })).unwrap()
}

fn outcomes(
    listed: u32,
    sketch: &Sketch,
    entities: &[SketchEntity],
    curves: &[SketchCurveIdentity],
) -> [bool; 3] {
    let profile = operand(listed);
    crate::test_support::with_decode_context(|ctx| {
        let work = crate::design::geometry::ProfileGeometryWork::new();
        let histories = ScopeHistories::default();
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
            "stream",
            &profile,
            sketch,
            curves,
            entities,
            resolution,
            Reading::STATED,
        )?;
        let lenient = resolve(
            "stream",
            &profile,
            sketch,
            curves,
            entities,
            resolution,
            Reading::ASSUMED,
        )?;
        let bridged =
            resolve_arc_bridges("stream", &profile, sketch, curves, entities, resolution)?;
        Ok::<_, CodecError>([strict.is_some(), lenient.is_some(), bridged.is_some()])
    })
    .unwrap()
}

fn rounded_sides(id: &SketchId) -> Vec<SketchEntity> {
    vec![
        line(id, 1, (0., 0.), (2., 0.)),
        line(id, 2, (2., 0.), (2., 1.)),
        line(id, 3, (1., 2.), (0., 2.)),
        line(id, 4, (0., 2.), (0., 0.)),
    ]
}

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
fn a_region_refused_only_by_an_assumption_gate_is_not_bridged() {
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
        cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&id, 6, 0),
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
        let histories = ScopeHistories::default();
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
            assert!(resolve(
                "stream",
                &profile,
                &sketch,
                &curves,
                &entities,
                resolution,
                Reading {
                    allow_assumptions: allow,
                    ..Reading::STATED
                }
            )?
            .is_none());
        }
        let (selected, bridge) = resolve_assumed_boundary(
            "stream", &profile, &sketch, &curves, &entities, resolution, None,
        )?;
        assert!(selected.is_some());
        assert_eq!(
            bridge.expect("the arc-bridge loss").code.local_code(),
            "feature.profile-arc-bridge-assumed"
        );
        assert!(!work.assumed().holds(ProfileNotes::LATER_CURVE_BOUNDARY));
        assert!(!later_loss_charged(work));
        Ok(())
    });
}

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
        cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&id, 6, 0),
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
        let flags = work.assumed();
        let refused = resolve(
            "stream",
            &profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            Reading {
                later_curves: true,
                ..Reading::STATED
            },
        )?;
        assert!(refused.is_none());
        assert_eq!(work.assumed(), flags);
        work.finish_selection();
        assert!(!later_loss_charged(work));
        Ok(())
    });
    with_resolution(&entities, |work, resolution| {
        let allowed = resolve(
            "stream",
            &profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            Reading {
                later_curves: true,
                ..Reading::ASSUMED
            },
        )?;
        assert!(allowed.is_some());
        assert!(work.assumed().holds(ProfileNotes::LATER_CURVE_BOUNDARY));
        Ok(())
    });
}

type StoredMember = (u32, u32, [u32; 2]);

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

fn labeled_exteriors(
    labeled: &[(u32, SketchEntity, SketchCurveIdentity)],
    profile: &DesignSketchProfileOperand,
) -> Option<Vec<Vec<u32>>> {
    let entities: Vec<_> = labeled
        .iter()
        .map(|(_, entity, _)| entity.clone())
        .collect();
    let curves: Vec<_> = labeled.iter().map(|(_, _, curve)| curve.clone()).collect();
    let sketch = sketch_of(rounded_id());
    let selected = with_resolution(&entities, |_, resolution| {
        resolve(
            "stream",
            profile,
            &sketch,
            &curves,
            &entities,
            resolution,
            Reading::STATED,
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
            labeled
                .iter()
                .find(|(_, listed, _)| listed.id() == entity)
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
            "stream",
            profile,
            &sketch,
            &curves,
            entities,
            resolution,
            Reading::STATED,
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

    let held = atomic_operand_of_loops(&loops(false), &[plate, (inner.as_slice(), None)]);
    assert_eq!(selected_exteriors(&entities, &held).unwrap(), filled);
}

fn piece(
    id: &SketchId,
    primary: u64,
    secondary: u64,
    record: u32,
    a: (f64, f64),
    b: (f64, f64),
) -> (u32, SketchEntity, SketchCurveIdentity) {
    (
        u32::try_from(primary).unwrap(),
        SketchEntity::new(
            cadmpeg_f3d_native::ids::neutral_sketch_curve_id(id, primary, secondary),
            id.clone(),
            SketchGeometry::line(Point2::new(a.0, a.1), Point2::new(b.0, b.1)).unwrap(),
        ),
        stream_sketch_curve(record, primary, secondary),
    )
}

#[test]
fn a_clockwise_exterior_beside_a_split_plate_line_is_selected() {
    let id = rounded_id();
    let mut labeled: Vec<(u32, SketchEntity, SketchCurveIdentity)> = vec![
        piece(&id, 1, 1, 11, (0., 0.), (5., 0.)),
        piece(&id, 1, 2, 12, (5., 0.), (10., 0.)),
    ];
    for (primary, a, b) in [
        (2u64, (10., 0.), (10., 8.)),
        (3, (10., 8.), (0., 8.)),
        (4, (0., 8.), (0., 0.)),
        (5, (3., 3.), (5., 3.)),
        (6, (5., 3.), (5., 5.)),
        (7, (5., 5.), (3., 5.)),
        (8, (3., 5.), (3., 3.)),
    ] {
        labeled.push(piece(
            &id,
            primary,
            0,
            u32::try_from(primary).unwrap(),
            a,
            b,
        ));
    }
    let (clockwise, plate_loop) = (island(1, 5..=8), island(0, 1..=4));
    let profile = atomic_operand_of_loops(
        &[
            (plate_loop.as_slice(), false),
            (clockwise.as_slice(), false),
        ],
        &[(plate_loop.as_slice(), Some(clockwise.as_slice()))],
    );
    let mut exteriors = labeled_exteriors(&labeled, &profile);
    if let Some(exteriors) = exteriors.as_mut() {
        exteriors.sort();
    }
    assert_eq!(
        exteriors,
        Some(vec![
            (1..=4).collect::<Vec<_>>(),
            (5..=8).collect::<Vec<_>>(),
        ]),
        "a clockwise exterior beside a split plate line is part of the selection"
    );
}

#[test]
fn resolve_atomic_regions_checks_the_selected_regions_own_loops() {
    let id = rounded_id();
    let entities = vec![
        line(&id, 1, (0., 0.), (2., 0.)),
        line(&id, 2, (2., 0.), (4., 0.)),
        line(&id, 3, (4., 0.), (4., 4.)),
        line(&id, 4, (4., 4.), (2., 4.)),
        line(&id, 5, (2., 4.), (0., 4.)),
        line(&id, 6, (0., 4.), (0., 0.)),
        line(&id, 7, (2., 0.), (2., 4.)),
    ];
    let curves = (1u32..=7)
        .map(|primary| stream_sketch_curve(primary, u64::from(primary), 0))
        .collect::<Vec<_>>();
    let own: Vec<StoredMember> = (1..=6).map(|primary| (primary, 0, [1, 1])).collect();
    let left: Vec<StoredMember> = vec![
        (1, 0, [1, 1]),
        (7, 0, [1, 1]),
        (5, 0, [1, 1]),
        (6, 0, [1, 1]),
    ];
    let right: Vec<StoredMember> = vec![
        (2, 0, [1, 1]),
        (3, 0, [1, 1]),
        (4, 0, [1, 1]),
        (7, 1, [1, 1]),
    ];
    let profile = atomic_operand_of_loops(
        &[(own.as_slice(), false)],
        &[(left.as_slice(), None), (right.as_slice(), None)],
    );
    let sketch = sketch_of(id);
    with_resolution(&entities, |_, resolution| {
        let members = Members::of("stream", &profile, &sketch, &curves, &entities).unwrap();
        let selected = resolve_atomic_regions(&members, resolution, false)?;
        let Some(PlanarProfileRef::SketchRegions { regions, .. }) = selected else {
            panic!("resolve_atomic_regions must compare the atomics with the own loop");
        };
        assert_eq!(regions.len(), 2);
        Ok(())
    });
}

#[test]
fn a_loop_that_is_an_exterior_and_a_hole_adds_no_face() {
    let entities = plate_with_island();
    let (clockwise, inner) = (island(1, 5..=8), island(0, 5..=8));
    let plate_loop = island(0, 1..=4);
    let plate = (plate_loop.as_slice(), Some(clockwise.as_slice()));
    let own = [
        (clockwise.as_slice(), false),
        (clockwise.as_slice(), true),
        (plate_loop.as_slice(), false),
    ];
    let mut profile = atomic_operand_of_loops(&own, &[plate]);
    let selection = profile.region_selection.as_mut().unwrap();
    let members = selection
        .regions
        .iter_mut()
        .flat_map(|ring| &mut ring.members);
    for (offset, member) in (100u64..).zip(members) {
        member.curve_primary_id_offset = offset;
    }
    let plate_only = selected_exteriors(&entities, &profile).unwrap();
    assert_eq!(plate_only, [vec![1, 2, 3, 4]]);

    // An atomic region that holds the face still selects it.
    let held = atomic_operand_of_loops(&own, &[plate, (inner.as_slice(), None)]);
    assert_eq!(
        selected_exteriors(&entities, &held).unwrap(),
        [vec![1, 2, 3, 4], vec![5, 6, 7, 8]]
    );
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

mod coincident_rings;
