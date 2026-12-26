// SPDX-License-Identifier: Apache-2.0
//! What the stored solid shows of the positions and the start face of a
//! hole.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::dressup::{CenterSource, Hole, HolePositions};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_test_support::ids::mint;

use super::{objects, part_with_history, timeline_feature, typed_timeline_with_ids};
use crate::brep::attrib::NativeIdentity;
use crate::carchive::reader::WalkedEntity;
use crate::records::{FeatureInputSurfaceSelection, FeatureInputSurfaceSelectionKind};
use crate::test_support::hops::Class::Declared;
use crate::test_support::hops::EdgeLane;

const UNSURE: &str = "which points of the position sketch are holes";

#[derive(Clone, Copy)]
enum Selected {
    Plane,
    Cylinder,
}

#[derive(Default)]
struct Case<'a> {
    drilled: &'a [[f64; 2]],
    own: bool,
    later: Option<&'a str>,
    built: Option<usize>,
    configuration: Option<&'a str>,
    selected: Option<Selected>,
    helper: Option<crate::design_read::sketches::Helper>,
    line: bool,
    /// The identifiers of the points whose hole faces references name.
    named: &'a [u32],
    /// Whether these references stand in the lane of another configuration.
    named_elsewhere: bool,
    /// The slot of the active configuration.
    active: Option<usize>,
}

struct Seen {
    hole: Hole,
    witnessed: bool,
    point_type: bool,
    unread: String,
}

fn seen(case: &Case<'_>) -> Seen {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Point3, Vector3};
    use cadmpeg_ir::topology::{Face, FaceLoops, Sense};

    let mut classes = vec![
        ("moProfileFeature_c", "Position", 7),
        ("moHoleWzd_c", "Hole1", 9),
    ];
    let mut keywords =
        String::from(r#"<Keywords><Sketch Name="Position" id="7"/><Feature Name="Hole1" id="9"/>"#);
    if let Some(class) = case.later {
        classes.push((class, "Later1", 11));
        keywords.push_str(r#"<Feature Name="Later1" id="11"/>"#);
    }
    keywords.push_str("</Keywords>");
    let mut ir = part_with_history(keywords.as_bytes(), &classes);
    let cylinder = |origin: [f64; 3], axis: [f64; 3]| {
        SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(axis[0], axis[1], axis[2]),
                Vector3::new(axis[2].abs(), axis[0].abs(), 0.0),
                2.0,
            )
            .unwrap(),
        )
    };
    let mut faces = case
        .drilled
        .iter()
        .zip(0u32..)
        .map(|([x, y], key)| {
            let list = case.own.then(|| vec![49, 9, 100, 0, key, 0]);
            (
                cylinder([*x, *y, -3.0], [0.0, 0.0, -1.0]),
                Sense::Reversed,
                list,
            )
        })
        .collect::<Vec<_>>();
    faces.push((
        cylinder([0.0, 0.0, -3.0], [0.0, 0.0, 1.0]),
        Sense::Forward,
        None,
    ));
    let selected = [74, 5, 100, 0, 1];
    match case.selected {
        Some(Selected::Plane) => faces.push((
            SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(3.0, 4.0, 1.0),
                    Vector3::new(0.0, 0.0, -1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            ),
            Sense::Forward,
            Some(selected.to_vec()),
        )),
        Some(Selected::Cylinder) => faces.push((
            cylinder([0.0, 0.0, 5.0], [1.0, 0.0, 0.0]),
            Sense::Forward,
            Some(selected.to_vec()),
        )),
        None => {}
    }
    let mut identities = Vec::new();
    for (key, (geometry, sense, list)) in faces.into_iter().enumerate() {
        let surface = SurfaceId::mint(format!("sldprt:test:surface#{key}")).unwrap();
        let face = FaceId::mint(format!("sldprt:test:face#{key}")).unwrap();
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            id: face.clone(),
            shell: mint::<ShellId>("sldprt:test:shell#0"),
            surface,
            sense,
            loops: FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
        if let Some(values) = list {
            identities.push(NativeIdentity {
                target: face,
                values,
            });
        }
    }
    let mut native = crate::test_support::native::sldprt_native(&ir);
    let records = native.feature_histories[0].features.clone();
    let record = |name: &str| records.iter().find(|record| record.name == name).unwrap();
    if case.selected.is_some() {
        let mut lane = EdgeLane::new();
        lane.vector(
            &record("Position").id,
            None,
            &[1],
            &[Some((
                Declared("moFromSktEntSurfIdRep_c"),
                [selected[1], selected[2]],
                &selected[4..],
            ))],
        );
        let mut lane = lane.lane();
        let vector = lane.edge_selections.pop().unwrap();
        lane.surface_selections.push(FeatureInputSurfaceSelection {
            id: vector.id,
            parent: vector.parent,
            ordinal: 0,
            offset: vector.offset,
            selector: 0,
            kind: FeatureInputSurfaceSelectionKind::Component,
            object_name_ref: vector.object_name_ref,
            feature_ref: vector.feature_ref,
            producer_feature_refs: Vec::new(),
            terminal_feature_ref: None,
            components: Vec::new(),
        });
        native.feature_input_lanes = vec![lane];
    }
    let datums = crate::resolved_features::datums::Datums::default();
    let mut read = crate::design_read::DesignRead {
        nodes: crate::design_read::nodes::read(
            &native.feature_histories,
            &datums,
            &native.feature_input_lanes,
        )
        .unwrap(),
        ..Default::default()
    };
    let id = mint::<SketchId>("synthetic:test:sketch#position");
    read.nodes
        .iter_mut()
        .find(|node| node.native_ref == record("Position").id)
        .unwrap()
        .role = Role::Sketch(Some(id.clone()));
    read.sketches.push(Sketch {
        id: id.clone(),
        name: Some("Position".into()),
        configuration: case.configuration.map(str::to_owned),
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    });
    let points = [[10.0, 0.0], [0.0, 0.0], [0.0, 20.0], [30.0, 0.0]];
    let points = &points[..if case.line { 4 } else { 3 }];
    let native_point = |key: usize| format!("sldprt:native:marker#{key}");
    if case.line {
        let mut line = SketchEntity::new(
            mint::<SketchEntityId>("synthetic:test:sketch-entity#line"),
            id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(30.0, 0.0),
            })
            .unwrap(),
        );
        line.endpoint_refs = vec![native_point(1), native_point(3)];
        read.sketch_entities.push(line);
    }
    for (key, &[u, v]) in points.iter().enumerate() {
        let mut entity = SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:sketch-entity#{key}")).unwrap(),
            id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: Point2::new(u, v),
            })
            .unwrap(),
        );
        entity.native_ref = Some(native_point(key));
        if [u, v] == [0.0, 0.0] {
            entity.helper = case.helper;
        }
        read.sketch_entities.push(entity);
    }
    let own = native.feature_input_lanes[0].id.clone();
    let mut other = native.feature_input_lanes[0].clone();
    other.id = "other-lane".into();
    other.configuration = Some("7".into());
    native.feature_input_lanes[0].configuration = Some("0".into());
    native.feature_input_lanes.insert(0, other);
    let named_in = if case.named_elsewhere {
        "other-lane"
    } else {
        &own
    };
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    let mut exact = crate::resolved_features::profiles::ExactProfiles::default();
    let hole_face = |point: &u32| vec![49, 9, 100, 0, 2, *point];
    let named = case.named.iter().map(hole_face);
    let named = named.map(|list| WalkedEntity::Edge(vec![list, vec![74, 5, 100, 0, 1]]));
    walk_of(&mut exact, named_in).entities = named.map(|entity| (1, Some(entity))).collect();
    objects.witnessed.exact_profiles = &exact;
    objects
        .hole_positions
        .insert(record("Hole1").id.clone(), record("Position"));
    let persistent = super::super::Persistent {
        faces: Box::leak(identities.into_boxed_slice()),
        wrapped: &[],
        bodies: &[],
    };
    let built = case.built.unwrap_or(classes.len());
    let (timeline, _, typed) = typed_timeline_with_ids(
        &ir,
        &native,
        case.active,
        objects,
        &read,
        Some(built),
        persistent,
    );
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let code = crate::loss::SldprtLossCode::DesignHolePositionsWitnessed;
    let witnessed = super::noted(&typed.operations, code)
        .is_some_and(|note| note.message.contains(feature.id.as_str()));
    let code = crate::loss::SldprtLossCode::DesignHolePointTypeAssumed;
    let point_type = super::noted(&typed.operations, code)
        .is_some_and(|note| note.message.contains(feature.id.as_str()));
    Seen {
        hole: (**hole).clone(),
        witnessed,
        point_type,
        unread: super::dressup::unread(feature, &typed),
    }
}

fn whole_sketch(positions: &HolePositions) -> bool {
    let HolePositions::Points { points, centers } = positions else {
        panic!("points")
    };
    centers == &Some(std::collections::BTreeSet::from([CenterSource::Points]))
        && matches!(&points.picks, Picks::Named(picks)
            if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(_)))
}

const TWO_OF_THREE: &[[f64; 2]] = &[[0.0, 10.0], [-20.0, 0.0]];

#[track_caller]
fn assert_whole_sketch(case: &Case<'_>, witnessed: bool, unsure: bool) {
    let seen = seen(case);
    assert!(whole_sketch(&seen.hole.positions));
    assert_eq!(seen.witnessed, witnessed);
    assert_eq!(seen.unread.contains(UNSURE), unsure);
}

#[test]
fn points_with_no_face_of_the_last_hole_stay_positions_and_are_noted() {
    assert_whole_sketch(
        &Case {
            drilled: TWO_OF_THREE,
            own: true,
            ..Case::default()
        },
        true,
        false,
    );
}

#[test]
fn a_helper_point_with_no_face_of_the_hole_is_no_position() {
    use crate::design_read::sketches::Helper;
    for (helper, position) in [
        (Helper::Stated, false),
        (Helper::PointType(8), false),
        (Helper::PointType(6), true),
    ] {
        let seen = seen(&Case {
            drilled: TWO_OF_THREE,
            own: true,
            helper: Some(helper),
            ..Case::default()
        });
        assert!(whole_sketch(&seen.hole.positions), "{helper:?}");
        assert_eq!(seen.witnessed, position, "{helper:?}");
        assert!(!seen.point_type, "{helper:?}");
        assert!(!seen.unread.contains(UNSURE), "{helper:?}");
    }
}

#[test]
fn a_later_body_feature_leaves_a_partly_drilled_sketch_unsure() {
    assert_whole_sketch(
        &Case {
            drilled: TWO_OF_THREE,
            own: true,
            later: Some("moICE_c"),
            ..Case::default()
        },
        false,
        true,
    );
}

#[test]
fn references_to_the_hole_at_every_point_make_each_point_a_hole() {
    for (named, named_elsewhere, active, unsure) in [
        (&[0, 3, 6][..], false, Some(0), false),
        (&[0, 3, 6][..], true, Some(0), true),
        (&[0, 3, 3][..], false, Some(0), true),
        (&[0, 3, 6, 9][..], false, Some(0), true),
        // No lane is that of the active configuration, or none is known to be active.
        (&[0, 3, 6][..], true, Some(3), true),
        (&[0, 3, 6][..], false, None, true),
    ] {
        let slot = active.unwrap_or_default().to_string();
        assert_whole_sketch(
            &Case {
                drilled: TWO_OF_THREE,
                own: true,
                later: Some("moICE_c"),
                named,
                named_elsewhere,
                active,
                configuration: active.map(|_| slot.as_str()),
                ..Case::default()
            },
            !unsure,
            unsure,
        );
    }
}

#[test]
fn a_later_feature_that_changes_no_body_or_is_rolled_back_keeps_the_hole_last() {
    for (later, built) in [("moCosmeticThread_c", None), ("moICE_c", Some(2))] {
        let seen = seen(&Case {
            drilled: TWO_OF_THREE,
            own: true,
            later: Some(later),
            built,
            ..Case::default()
        });
        assert!(seen.witnessed, "{later}");
        assert!(!seen.unread.contains(UNSURE), "{later}");
    }
}

#[test]
fn concave_cylinders_without_the_identity_of_the_hole_leave_it_unsure() {
    assert_whole_sketch(
        &Case {
            drilled: TWO_OF_THREE,
            ..Case::default()
        },
        false,
        true,
    );
}

#[test]
fn a_sketch_of_another_configuration_is_not_tested_against_the_solid() {
    assert_whole_sketch(
        &Case {
            drilled: TWO_OF_THREE,
            own: true,
            configuration: Some("1"),
            ..Case::default()
        },
        false,
        false,
    );
}

#[test]
fn a_sketch_with_no_or_every_point_drilled_is_not_noted() {
    for drilled in [&[][..], &[[0.0, 10.0], [0.0, 0.0], [-20.0, 0.0]][..]] {
        for own in [false, true] {
            let seen = seen(&Case {
                drilled,
                own,
                ..Case::default()
            });
            assert!(whole_sketch(&seen.hole.positions));
            assert!(!seen.witnessed);
            assert!(!seen.unread.contains(UNSURE));
        }
    }
}

#[test]
fn a_selected_face_starts_the_hole_only_where_it_is_a_parallel_plane() {
    let plane = seen(&Case {
        selected: Some(Selected::Plane),
        ..Case::default()
    });
    assert!(plane.hole.start.is_some());
    let cylinder = seen(&Case {
        selected: Some(Selected::Cylinder),
        ..Case::default()
    });
    assert!(cylinder.hole.start.is_none());
    assert!(cylinder.unread.contains("the start face of a hole"));
}

#[test]
fn the_free_points_that_the_hole_drills_are_its_positions() {
    for (drilled, free) in [(TWO_OF_THREE, true), (&TWO_OF_THREE[..1], false)] {
        let seen = seen(&Case {
            drilled,
            own: true,
            later: Some("moICE_c"),
            line: true,
            ..Case::default()
        });
        assert_eq!(whole_sketch(&seen.hole.positions), !free);
        assert_eq!(seen.witnessed, free);
        assert_eq!(seen.unread.contains(UNSURE), !free);
        let HolePositions::Points { points, centers } = &seen.hole.positions else {
            panic!("points")
        };
        assert_eq!(centers.is_none(), free);
        let Picks::Named(picks) = &points.picks else {
            panic!("named points")
        };
        assert_eq!(picks.as_slice().len(), if free { 2 } else { 1 });
    }
}
