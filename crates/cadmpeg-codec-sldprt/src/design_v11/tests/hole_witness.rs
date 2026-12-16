// SPDX-License-Identifier: Apache-2.0
//! The positions that the stored solid shows of a hole, and the planes that
//! hold a start face.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::dressup::{CenterSource, HolePositions};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::{objects, part_with_history, timeline_feature, typed_timeline_with_read};

/// The positions of a hole whose sketch holds the points (10, 0), (0, 0)
/// and (0, 20) on the plane z = 5, its first axis along model y, over a
/// solid with a concave cylinder through each model point of `drilled`, a
/// convex cylinder through the model origin and a cylinder across the
/// normal; with a later cut where `later_cut`. Also whether the hole is noted
/// as witnessed, and its unread operands.
fn witnessed_positions(drilled: &[[f64; 2]], later_cut: bool) -> (HolePositions, bool, String) {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
        SketchProfiles,
    };
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::{Point2, Point3, Vector3};

    let mut classes = vec![
        ("moProfileFeature_c", "Position", 7),
        ("moHoleWzd_c", "Hole1", 9),
    ];
    let mut keywords =
        String::from(r#"<Keywords><Sketch Name="Position" id="7"/><Feature Name="Hole1" id="9"/>"#);
    if later_cut {
        classes.push(("moICE_c", "Cut1", 11));
        keywords.push_str(r#"<Feature Name="Cut1" id="11"/>"#);
    }
    keywords.push_str("</Keywords>");
    let mut ir = part_with_history(keywords.as_bytes(), &classes);
    let cylinder = |key: usize, origin: [f64; 3], axis: [f64; 3]| Surface {
        id: SurfaceId::mint(format!("sldprt:test:surface#{key}")).unwrap(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                Point3::new(origin[0], origin[1], origin[2]),
                Vector3::new(axis[0], axis[1], axis[2]),
                Vector3::new(axis[2].abs(), axis[0].abs(), 0.0),
                2.0,
            )
            .unwrap(),
        )),
        source_object: None,
    };
    ir.geometry.surfaces = drilled
        .iter()
        .enumerate()
        .map(|(key, [x, y])| cylinder(key, [*x, *y, -3.0], [0.0, 0.0, -1.0]))
        .collect();
    ir.geometry
        .surfaces
        .push(cylinder(drilled.len(), [0.0, 0.0, 5.0], [1.0, 0.0, 0.0]));
    ir.geometry.surfaces.push(cylinder(
        drilled.len() + 1,
        [0.0, 0.0, -3.0],
        [0.0, 0.0, 1.0],
    ));
    let boss = ir.geometry.surfaces.len() - 1;
    ir.geometry.faces = ir
        .geometry
        .surfaces
        .iter()
        .enumerate()
        .map(|(key, surface)| cadmpeg_ir::topology::Face {
            id: cadmpeg_ir::ids::FaceId::mint(format!("sldprt:test:face#{key}")).unwrap(),
            shell: cadmpeg_ir::ids::ShellId::mint("sldprt:test:shell#0").unwrap(),
            surface: surface.id.clone(),
            sense: if key == boss {
                cadmpeg_ir::topology::Sense::Forward
            } else {
                cadmpeg_ir::topology::Sense::Reversed
            },
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        })
        .collect();
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let records = &native.feature_histories[0].features;
    let record = |name: &str| records.iter().find(|record| record.name == name).unwrap();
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
    let id = SketchId::mint("synthetic:test:sketch#position").unwrap();
    read.nodes
        .iter_mut()
        .find(|node| node.native_ref == record("Position").id)
        .unwrap()
        .role = Role::Sketch(Some(id.clone()));
    read.sketches.push(Sketch {
        id: id.clone(),
        name: Some("Position".into()),
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
        profiles: SketchProfiles::default(),
        native_ref: None,
    });
    for (key, [u, v]) in [[10.0, 0.0], [0.0, 0.0], [0.0, 20.0]]
        .into_iter()
        .enumerate()
    {
        read.sketch_entities.push(SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:sketch-entity#{key}")).unwrap(),
            id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: Point2::new(u, v),
            })
            .unwrap(),
        ));
    }
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects
        .hole_positions
        .insert(record("Hole1").id.clone(), record("Position"));
    let (timeline, _, typed) = typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Hole1");
    let FeatureOperation::Hole(hole) = &feature.definition.operation else {
        panic!("hole")
    };
    let code = crate::loss::SldprtLossCode::DesignHolePositionsWitnessed;
    let witnessed = super::noted(&typed.operations, code)
        .is_some_and(|note| note.message.contains(feature.id.as_str()));
    (
        hole.positions.clone(),
        witnessed,
        super::dressup::unread(feature, &typed),
    )
}

/// Whether `positions` keep the whole sketch.
fn whole_sketch(positions: &HolePositions) -> bool {
    let HolePositions::Points { points, centers } = positions else {
        panic!("points")
    };
    centers == &Some(std::collections::BTreeSet::from([CenterSource::Points]))
        && matches!(&points.picks, Picks::Named(picks)
            if matches!(&picks.as_slice()[0].target, PickTarget::Sketch(_)))
}

#[test]
fn hole_positions_are_the_sketch_points_that_a_stored_cylinder_drills() {
    // Sketch (10, 0) lies at model (0, 10); sketch (0, 20) at model (-20, 0).
    // The convex cylinder through sketch (0, 0) drills nothing.
    let (positions, witnessed, unread) = witnessed_positions(&[[0.0, 10.0], [-20.0, 0.0]], false);
    assert!(!unread.contains("which points of the position sketch are holes"));
    let HolePositions::Points { points, centers } = positions else {
        panic!("points")
    };
    assert_eq!(centers, None);
    let Picks::Named(picks) = &points.picks else {
        panic!("named picks")
    };
    let picked = picks
        .as_slice()
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::SketchEntity(entity) => entity.as_str().to_owned(),
            other => panic!("{other:?}"),
        })
        .collect::<Vec<_>>();
    assert_eq!(
        picked,
        [
            "synthetic:test:sketch-entity#0",
            "synthetic:test:sketch-entity#2"
        ]
    );
    assert!(witnessed);
}

#[test]
fn a_sketch_with_no_or_every_point_drilled_keeps_every_point() {
    for drilled in [&[][..], &[[0.0, 10.0], [0.0, 0.0], [-20.0, 0.0]][..]] {
        let (positions, witnessed, _) = witnessed_positions(drilled, false);
        assert!(whole_sketch(&positions));
        assert!(!witnessed);
    }
}

#[test]
fn a_later_feature_keeps_every_point_of_a_partly_drilled_sketch() {
    let (positions, witnessed, unread) = witnessed_positions(&[[0.0, 10.0], [-20.0, 0.0]], true);
    assert!(whole_sketch(&positions));
    assert!(!witnessed);
    assert!(unread.contains("which points of the position sketch are holes"));
}

#[test]
fn a_start_face_lies_along_the_sketch_only_where_it_is_a_parallel_plane() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::math::{Point3, Vector3};
    let surface = |geometry| Surface {
        id: SurfaceId::mint("sldprt:test:surface#0").unwrap(),
        geometry: SurfaceGeometry::Solved(geometry),
        source_object: None,
    };
    let plane = |z: f64| {
        surface(SolvedSurfaceGeometry::Plane(
            cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                Point3::new(3.0, 4.0, z),
                Vector3::new(0.0, 0.0, -1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ))
    };
    let frame = crate::design_read::sketches::SketchPlacement::try_resolved(
        Point3::new(0.0, 0.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(0.0, 1.0, 0.0),
    )
    .unwrap()
    .resolved()
    .unwrap();
    let along = crate::design_v11::sketch::plane_along;
    assert_eq!(along(&plane(5.0), frame), Some(true));
    assert_eq!(along(&plane(6.0), frame), Some(true));
    let across = surface(SolvedSurfaceGeometry::Plane(
        cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
        )
        .unwrap(),
    ));
    assert_eq!(along(&across, frame), Some(false));
    let cylinder = surface(SolvedSurfaceGeometry::Cylinder(
        cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
            Point3::new(0.0, 0.0, 5.0),
            Vector3::new(1.0, 0.0, 0.0),
            Vector3::new(0.0, 1.0, 0.0),
            2.0,
        )
        .unwrap(),
    ));
    assert_eq!(along(&cylinder, frame), Some(false));
}
