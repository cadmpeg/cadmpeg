// SPDX-License-Identifier: Apache-2.0

#[test]
fn only_used_vertices_are_numbered_in_first_use_order_per_face() {
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_tessellate::{FaceMesh, Options, Tessellator};

    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let faces = [&ir.geometry.faces[0].id, &ir.geometry.faces[1].id];
    let mesh = FaceMesh {
        positions: vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.5, 0.5, 0.0),
        ],
        normals: vec![Vector3::new(0.0, 0.0, 1.0); 5],
        triangles: vec![[2, 3, 0], [2, 0, 1]],
        coedges: Vec::new(),
        deviation: 0.0,
        refinement_exhausted: false,
        fallback_normals: false,
        sense_reversed: false,
    };
    let coarse = FaceMesh {
        refinement_exhausted: true,
        fallback_normals: true,
        sense_reversed: true,
        ..mesh.clone()
    };
    let prepared = [
        (faces[0].clone(), Ok(mesh.clone())),
        (faces[1].clone(), Ok(coarse)),
    ]
    .into();
    let (body, faults) = super::mesh(
        &ir.geometry.bodies[0],
        &faces,
        &mut tessellator.batch(),
        prepared,
    );
    assert!(faults.unmeshed.is_empty());
    assert_eq!(faults.coarse, [faces[1].to_string()]);
    assert_eq!(faults.fallback_normals, [faces[1].to_string()]);
    assert_eq!(faults.sense_reversed, [faces[1].to_string()]);
    let (body, ranges) = body.unwrap();
    assert_eq!(ranges, [(faces[0].clone(), 0..2), (faces[1].clone(), 2..4)]);
    assert_eq!(
        body.triangles(),
        [[0, 1, 2], [0, 2, 3], [4, 5, 6], [4, 6, 7]]
    );
    let points: Vec<_> = body
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::scalar::FinitePoint3::get)
        .collect();
    assert_eq!(
        points,
        [2, 3, 0, 1, 2, 3, 0, 1].map(|index| mesh.positions[index])
    );
}

#[test]
fn cylinder_mesh_options_include_cylinder_radius() {
    assert_radius_reaches_the_chord(wide_cylinder());
}

#[test]
fn placed_cylinder_mesh_options_include_cylinder_radius() {
    use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry};

    let placed = PlacedSurface::try_new(
        Box::new(wide_cylinder()),
        cadmpeg_ir::transform::Transform::identity(),
    )
    .unwrap();
    assert_radius_reaches_the_chord(SolvedSurfaceGeometry::Transformed(placed));
}

#[test]
fn placed_cone_mesh_options_include_the_radius_at_the_face() {
    use cadmpeg_ir::geometry::analytic::ConeSurface;
    use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};

    // The apex lies 1000 below the face after the placement, so only the
    // heights of the face give the cone its width.
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, -500.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        0.0,
        1.0,
        std::f64::consts::FRAC_PI_4,
    )
    .unwrap();
    let placement = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, -500.0],
    ])
    .unwrap();
    let placed =
        PlacedSurface::try_new(Box::new(SolvedSurfaceGeometry::Cone(cone)), placement).unwrap();
    // The apex and the face points alone give a chord of less than 3.
    assert_chord_exceeds(SolvedSurfaceGeometry::Transformed(placed), 5.0);
}

/// A cylinder of radius 1000.
fn wide_cylinder() -> cadmpeg_ir::geometry::SolvedSurfaceGeometry {
    use cadmpeg_ir::geometry::analytic::CylinderSurface;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3, PositiveLength};

    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(CylinderSurface::new(
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        PositiveLength::new(1000.0).unwrap(),
    ))
}

fn assert_radius_reaches_the_chord(surface: cadmpeg_ir::geometry::SolvedSurfaceGeometry) {
    assert_chord_exceeds(surface, 1.0);
}

fn assert_chord_exceeds(surface: cadmpeg_ir::geometry::SolvedSurfaceGeometry, chord: f64) {
    use cadmpeg_ir::geometry::SurfaceGeometry;
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds, LoopBoundary, LoopRing};

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].clone();
    let face = ir.geometry.faces[0].clone();
    let loop_id = face.loops.stated().next().unwrap().clone();
    let surface_id = face.surface.clone();
    ir.geometry.surfaces.retain(|s| s.id == surface_id);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(surface);
    let v0 = ir.geometry.vertices[0].clone();
    let v1 = ir.geometry.vertices[1].clone();
    let p0 = v0.point.clone();
    let p1 = v1.point.clone();
    ir.geometry.points.retain(|p| p.id == p0 || p.id == p1);
    for (p, z) in ir.geometry.points.iter_mut().zip([0.0, 1.0]) {
        p.set_position(FinitePoint3::new(Point3::new(1000.0, 0.0, z)).unwrap());
    }
    ir.geometry
        .vertices
        .retain(|v| v.id == v0.id || v.id == v1.id);
    let e0 = ir.geometry.edges[0].clone();
    let e1 = ir.geometry.edges[1].clone();
    ir.geometry.edges.retain(|e| e.id == e0.id || e.id == e1.id);
    for (edge, vertex) in ir.geometry.edges.iter_mut().zip([&v0.id, &v1.id]) {
        edge.carrier = EdgeCarrier::Free;
        edge.ends = Some(EdgeEnds::new(vertex.clone(), vertex.clone()));
    }
    let c0 = ir.geometry.coedges[0].clone();
    let c1 = ir.geometry.coedges[1].clone();
    ir.geometry
        .coedges
        .retain(|c| c.id == c0.id || c.id == c1.id);
    ir.geometry.coedges[0].edge = e0.id.clone();
    ir.geometry.coedges[1].edge = e1.id.clone();
    ir.geometry.loops.retain(|l| l.id == loop_id);
    ir.geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(vec![c0.id, c1.id], Vec::new()).expect("ring"));
    ir.geometry.faces.retain(|f| f.id == face.id);
    let shell_id = ir.geometry.shells[0].id.clone();
    ir.geometry.shells.retain(|s| s.id == shell_id);
    let region_id = ir.geometry.regions[0].id.clone();
    ir.geometry.regions.retain(|r| r.id == region_id);
    let index = ModelIndex::build(&ir);
    let options = cadmpeg_tessellate::display_options(&index, &body.id);
    assert!(
        options.chord > chord,
        "expected chord reflecting radius 1000, got {}",
        options.chord
    );
}

#[test]
fn uncached_axis_revolution_mesh_options_include_profile_radius() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;

    assert_profile_radius_reaches_the_chord(|profile| {
        ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::try_new(
                profile,
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        )
    });
}

#[test]
fn uncached_revolution_mesh_options_include_profile_radius() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction;
    use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

    assert_profile_radius_reaches_the_chord(|profile| {
        let origin = FinitePoint3::new(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)).unwrap();
        let axis = UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)).unwrap();
        ProceduralSurfaceDefinition::Revolution(
            RevolutionSurfaceConstruction::try_new(
                profile,
                (origin, axis),
                [0.0, std::f64::consts::TAU],
                None,
                None,
                false,
                None,
            )
            .unwrap(),
        )
    });
}

fn assert_profile_radius_reaches_the_chord(
    definition: impl FnOnce(
        cadmpeg_ir::ids::CurveId,
    )
        -> cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition,
) {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
    use cadmpeg_ir::index::ModelIndex;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_ir::scalar::{FinitePoint3, OrthonormalFrame3};
    use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds, LoopBoundary, LoopRing};

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = ir.geometry.bodies[0].clone();
    let face = ir.geometry.faces[0].clone();
    let loop_id = face.loops.stated().next().unwrap().clone();
    let surface_id = face.surface.clone();
    let profile_id = CurveId::mint("test:geom:curve#rev_profile").unwrap();
    let proc_id = ProceduralSurfaceId::mint("test:geom:psurf#rev").unwrap();
    let circle = CircleCurve::new(
        FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        OrthonormalFrame3::new(Vector3::new(0.0, 0.0, 1.0), Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        PositiveLength::new(1000.0).unwrap(),
    );
    ir.geometry.curves.push(Curve::new(
        profile_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
    ));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        proc_id.clone(),
        definition(profile_id),
        None,
    ));
    ir.geometry.surfaces.retain(|s| s.id == surface_id);
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
        construction: proc_id,
        cache: None,
    };
    let v0 = ir.geometry.vertices[0].clone();
    let p0 = v0.point.clone();
    ir.geometry.points.retain(|p| p.id == p0);
    ir.geometry.points[0].set_position(FinitePoint3::new(Point3::new(1000.0, 0.0, 0.0)).unwrap());
    ir.geometry.vertices.retain(|v| v.id == v0.id);
    let e0 = ir.geometry.edges[0].clone();
    ir.geometry.edges.retain(|e| e.id == e0.id);
    ir.geometry.edges[0].carrier = EdgeCarrier::Free;
    ir.geometry.edges[0].ends = Some(EdgeEnds::new(v0.id.clone(), v0.id.clone()));
    let c0 = ir.geometry.coedges[0].clone();
    ir.geometry.coedges.retain(|c| c.id == c0.id);
    ir.geometry.coedges[0].edge = e0.id.clone();
    ir.geometry.loops.retain(|l| l.id == loop_id);
    ir.geometry.loops[0].boundary =
        LoopBoundary::Ring(LoopRing::new(vec![c0.id], Vec::new()).unwrap());
    ir.geometry.faces.retain(|f| f.id == face.id);
    let shell_id = ir.geometry.shells[0].id.clone();
    ir.geometry.shells.retain(|s| s.id == shell_id);
    let region_id = ir.geometry.regions[0].id.clone();
    ir.geometry.regions.retain(|r| r.id == region_id);
    let index = ModelIndex::build(&ir);
    let options = cadmpeg_tessellate::display_options(&index, &body.id);
    assert!(
        options.chord > 1.0,
        "expected chord reflecting revolution radius 1000, got {}",
        options.chord
    );
}
