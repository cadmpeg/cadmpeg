// SPDX-License-Identifier: Apache-2.0
//! Bake IR body placements into SLDPRT model-space geometry.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::geometry::carrier_use::{drop_unused_carriers, Carrier};
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::{
    sampled::GeometryLayoutError, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::tessellation::{MeshPlacementError, Meshed, Tessellation};
use cadmpeg_ir::topology::body_placement::{placed_records, BodyCopies};
use cadmpeg_ir::topology::Body;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

/// The placement of `body`, where it is not the identity.
fn placement(body: &Body) -> Option<Transform> {
    body.transform
        .filter(|value| *value != Transform::identity())
}

/// Whether a body of `ir` states a placement other than the identity.
pub(crate) fn places_bodies(ir: &CadIr) -> bool {
    ir.geometry
        .bodies
        .iter()
        .any(|body| placement(body).is_some())
}

/// The transform of each record, by position in its arena.
struct Moves {
    points: Vec<Option<Transform>>,
    surfaces: Vec<Option<Transform>>,
    curves: Vec<Option<Transform>>,
}

/// What [`bake`] states otherwise than the document that it places.
#[derive(Debug, Default)]
pub(crate) struct Restated {
    /// The fit tolerance of each carrier that had a construction and is the
    /// solved form of it now, where the construction states one.
    pub(crate) fit_tolerances: HashMap<String, FitTolerance>,
    /// The coedges whose own curve has no solved form to move and is left out.
    pub(crate) coedges: Vec<String>,
}

impl Moves {
    /// Moves the records of `geometry`. A constructed carrier becomes its
    /// solved form, because its construction names carriers that stay in
    /// place. Also returns the identities of the constructions and the curves
    /// that a carrier or a coedge gave up. The error comes with the identity
    /// of the record that has no placed form.
    fn apply(
        self,
        geometry: &mut Topology,
    ) -> Result<(Restated, HashSet<String>), (String, CodecError)> {
        let mut restated = Restated::default();
        let mut released = HashSet::new();
        for (point, transform) in geometry.points.iter_mut().zip(self.points) {
            if let Some(transform) = transform {
                let placed = transform
                    .apply_point(point.position().get())
                    .ok_or_else(|| (point.id.as_str().to_owned(), non_finite_point()))?;
                point.set_position(placed);
            }
        }
        let fits = (geometry.procedural_surfaces.iter())
            .map(|surface| (surface.id.as_str(), surface.cache_fit_tolerance()))
            .chain(
                (geometry.procedural_curves.iter())
                    .map(|curve| (curve.id.as_str(), curve.cache_fit_tolerance())),
            )
            .collect::<HashMap<_, _>>();
        let mut release = |carrier: &str, construction: String| {
            if let Some(fit) = fits.get(construction.as_str()).copied().flatten() {
                restated.fit_tolerances.insert(carrier.to_owned(), fit);
            }
            released.insert(construction);
        };
        let of_faces: HashSet<_> = geometry.faces.iter().map(|face| &face.surface).collect();
        for (surface, transform) in geometry.surfaces.iter_mut().zip(self.surfaces) {
            let Some(transform) = transform else {
                continue;
            };
            let construction = (surface.geometry.procedural_construction())
                .map(|construction| construction.as_str().to_owned());
            match transform_surface(&mut surface.geometry, transform) {
                Ok(()) => {
                    if let Some(construction) = construction {
                        release(surface.id.as_str(), construction);
                    }
                }
                // The support that a parameter curve states is not written.
                Err(_) if !of_faces.contains(&surface.id) => {}
                Err(error) => return Err((surface.id.as_str().to_owned(), error)),
            }
        }
        let of_edges: HashSet<_> = (geometry.edges.iter())
            .filter_map(|edge| edge.curve())
            .collect();
        let of_coedges: HashSet<_> = (geometry.coedges.iter())
            .filter_map(|coedge| Some(&coedge.use_curve.as_ref()?.curve))
            .collect();
        let mut unplaced = HashSet::new();
        for (curve, transform) in geometry.curves.iter_mut().zip(self.curves) {
            let Some(transform) = transform else {
                continue;
            };
            let construction = (curve.geometry.procedural_construction())
                .map(|construction| construction.as_str().to_owned());
            match transform_curve(&mut curve.geometry, transform) {
                Ok(()) => {
                    if let Some(construction) = construction {
                        release(curve.id.as_str(), construction);
                    }
                }
                Err(_) if of_coedges.contains(&curve.id) && !of_edges.contains(&curve.id) => {
                    unplaced.insert(curve.id.clone());
                }
                Err(error) => return Err((curve.id.as_str().to_owned(), error)),
            }
        }
        if !unplaced.is_empty() {
            for coedge in &mut geometry.coedges {
                if (coedge.use_curve.as_ref()).is_some_and(|use_| unplaced.contains(&use_.curve)) {
                    coedge.use_curve = None;
                    restated.coedges.push(coedge.id.as_str().to_owned());
                }
            }
        }
        released.extend(unplaced.iter().map(|curve| curve.as_str().to_owned()));
        Ok((restated, released))
    }
}

/// Moves the points, surfaces and curves that each placed body uses under the
/// placement of the body, and leaves no body placed. Where bodies under
/// different placements share a record, each gets its own copy
/// ([`BodyCopies`]).
pub(crate) fn bake(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<Restated, CodecError> {
    if !places_bodies(ir) {
        return Ok(Restated::default());
    }
    for body in &ir.geometry.bodies {
        if placement(body).is_some_and(|transform| !transform.is_proper_rigid()) {
            return Err(naming(
                body.id.as_str(),
                CodecError::NotImplemented(
                    "SLDPRT body transform must be a right-handed rigid transform".into(),
                ),
            ));
        }
    }
    let copies = BodyCopies::plan(&ir.geometry, "sldprt:writer", placement).map_err(|shared| {
        CodecError::NotImplemented(format!(
            "entity {} is shared by bodies with different transforms",
            shared.id
        ))
    })?;
    if let Some(copies) = copies {
        copies.make(ctx, &mut ir.geometry)?;
    }

    let transforms = {
        let moved = placed_records(&ir.geometry, placement);
        let transform = |id: &str| moved.get(id).map(|(transform, _)| *transform);
        let geometry = &ir.geometry;
        Moves {
            points: (geometry.points.iter())
                .map(|point| transform(point.id.as_str()))
                .collect(),
            surfaces: (geometry.surfaces.iter())
                .map(|surface| transform(surface.id.as_str()))
                .collect(),
            curves: (geometry.curves.iter())
                .map(|curve| transform(curve.id.as_str()))
                .collect(),
        }
    };
    let (restated, released) = transforms
        .apply(&mut ir.geometry)
        .map_err(|(record, error)| {
            // A copy of a record that bodies share is for one of them alone.
            let error = naming(&record, error);
            match placed_records(&ir.geometry, placement).get(record.as_str()) {
                Some((_, body)) => naming(body.as_str(), error),
                None => error,
            }
        })?;
    if !released.is_empty() {
        drop_unused_carriers(ctx, ir, &[], |carrier| {
            released.contains(match carrier {
                Carrier::Surface(_) => return false,
                Carrier::Curve(curve) => curve.id.as_str(),
                Carrier::ProceduralSurface(surface) => surface.id.as_str(),
                Carrier::ProceduralCurve(curve) => curve.id.as_str(),
            })
        })?;
    }
    if !ir.model.tessellations.is_empty() {
        let transforms = ir
            .geometry
            .bodies
            .iter()
            .map(|body| (body.id.clone(), body.transform.unwrap_or_default()))
            .collect::<HashMap<_, _>>();
        let mut values = transforms.values();
        let sole_transform = match (values.next(), values.next()) {
            (Some(transform), None) => Some(*transform),
            _ => None,
        };
        let placed = |mesh: Tessellation| {
            if matches!(mesh.of, Meshed::Presentation { .. }) {
                return Ok(mesh);
            }
            let owner = mesh.of.body().cloned();
            let transform = match mesh.of.body() {
                Some(body) => transforms.get(body).copied().ok_or_else(|| {
                    CodecError::Malformed("tessellation references missing body".into())
                })?,
                None => sole_transform.ok_or_else(|| {
                    CodecError::NotImplemented(
                        "SLDPRT cannot assign an unowned tessellation to transformed bodies".into(),
                    )
                })?,
            };
            mesh.placed(transform)
                .map_err(|error| match error {
                    MeshPlacementError::Vertex => non_finite_point(),
                    MeshPlacementError::Normal => non_finite_vector(),
                    MeshPlacementError::Deflection => CodecError::malformed(error),
                })
                .map_err(|error| naming_owner(owner.as_ref(), error))
        };
        ir.model.tessellations = std::mem::take(&mut ir.model.tessellations)
            .into_iter()
            .map(placed)
            .collect::<Result<_, _>>()?;
    }
    ir.geometry
        .bodies
        .iter_mut()
        .for_each(|body| body.transform = None);
    Ok(restated)
}

/// `error` with its message opened by `id`, the record whose bake it
/// refuses, so that the body-drop pass leaves out the body that owns it.
fn naming(id: &str, error: CodecError) -> CodecError {
    match error {
        CodecError::NotImplemented(message) => {
            CodecError::NotImplemented(format!("{id}: {message}"))
        }
        CodecError::Malformed(message) => CodecError::malformed(format_args!("{id}: {message}")),
        error => error,
    }
}

/// `error` naming the body `owner` of the tessellation whose bake it
/// refuses.
fn naming_owner(owner: Option<&cadmpeg_ir::ids::BodyId>, error: CodecError) -> CodecError {
    match owner {
        Some(body) => naming(body.as_str(), error),
        None => error,
    }
}

const NON_FINITE_POINT: &str = "baked body placement produced a non-finite point";
const NON_FINITE_DIRECTION: &str = "baked body placement produced a non-finite direction";

fn non_finite_point() -> CodecError {
    CodecError::NotImplemented(NON_FINITE_POINT.into())
}

fn non_finite_vector() -> CodecError {
    CodecError::NotImplemented(NON_FINITE_DIRECTION.into())
}

fn sampled_edit_error(error: GeometryLayoutError) -> CodecError {
    if let GeometryLayoutError::EditRefused(message) = error {
        CodecError::NotImplemented(message)
    } else {
        CodecError::Malformed(error.to_string())
    }
}

/// `transform` after `placed`, the transform of a placed carrier.
fn composed(transform: Transform, placed: &Transform) -> Result<Transform, CodecError> {
    transform.compose(*placed).map_err(|error| {
        CodecError::NotImplemented(format!("invalid transformed carrier: {error}"))
    })
}

/// Moves `geometry`. A constructed surface becomes its solved form.
fn transform_surface(
    geometry: &mut SurfaceGeometry,
    transform: Transform,
) -> Result<(), CodecError> {
    if let SurfaceGeometry::Procedural { cache, .. } = geometry {
        if let Some(solved) = cache.take() {
            *geometry = SurfaceGeometry::Solved(solved);
        }
    }
    match geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(surface)) => {
            surface
                .edit_vertices(|points| {
                    for point in points {
                        *point = transform
                            .apply_point(*point)
                            .ok_or_else(|| {
                                GeometryLayoutError::EditRefused(NON_FINITE_POINT.to_string())
                            })?
                            .get();
                    }
                    Ok(())
                })
                .map_err(sampled_edit_error)?;
        }
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Transformed(placed)) => {
            placed.set_transform(composed(transform, placed.transform())?);
        }
        SurfaceGeometry::Procedural { .. }
        | SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. }) => {
            return Err(CodecError::NotImplemented(
                "SLDPRT cannot transform a non-explicit surface".into(),
            ))
        }
        SurfaceGeometry::Solved(solved) => {
            *solved = placed_surface(transform, solved).ok_or_else(non_finite_point)?;
        }
    }
    Ok(())
}

/// Moves `geometry`. A constructed curve becomes its solved form.
fn transform_curve(geometry: &mut CurveGeometry, transform: Transform) -> Result<(), CodecError> {
    if let CurveGeometry::Procedural { cache, .. } = geometry {
        if let Some(solved) = cache.take() {
            *geometry = CurveGeometry::Solved(solved);
        }
    }
    match geometry {
        // The segments are curves of the body, which move themselves.
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. }) => {}
        CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed))
            if !matches!(
                placed.basis().unplaced(),
                SolvedCurveGeometry::Composite { .. }
            ) =>
        {
            placed.set_transform(composed(transform, placed.transform())?);
        }
        CurveGeometry::Procedural { .. }
        | CurveGeometry::Solved(
            SolvedCurveGeometry::Unknown { .. } | SolvedCurveGeometry::Transformed(_),
        ) => {
            return Err(CodecError::NotImplemented(
                "cannot bake a transform into a non-explicit curve".into(),
            ));
        }
        CurveGeometry::Solved(solved) => {
            *solved = placed_curve(transform, solved).ok_or_else(non_finite_point)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{bake, transform_curve, transform_surface};
    use cadmpeg_core::decode::test_support::service_decode_context;
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::curve_point;
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::sampled::{PolygonalSurface, PolylineCurve, PolylineSamples};
    use cadmpeg_ir::geometry::{
        CurveGeometry, PlacedCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, LoopId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::topology::{
        BodyKind, CoedgeUseCurve, EdgeCarrier, FaceLoops, Loop, LoopBoundary, ParameterInterval,
        Region, Shell, ShellMember,
    };
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::CadIr;
    use cadmpeg_test_support::model::{id, push_vertex};

    fn maximum_translation() -> Transform {
        Transform::affine([
            [1.0, 0.0, 0.0, f64::MAX],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("a finite translation is admitted")
    }

    #[test]
    fn admitted_point_overflow_is_not_implemented() {
        let mut curve = CurveGeometry::Solved(SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(f64::MAX, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("a finite line is admitted"),
        ));
        let error = transform_curve(&mut curve, maximum_translation())
            .expect_err("the admitted operands overflow");
        assert!(matches!(error, CodecError::NotImplemented(_)));
    }

    #[test]
    fn admitted_sampled_geometry_overflow_is_not_implemented() {
        let mut surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(
            PolygonalSurface::new(
                vec![
                    Point3::new(f64::MAX, 0.0, 0.0),
                    Point3::new(0.0, 1.0, 0.0),
                    Point3::new(0.0, 0.0, 1.0),
                ],
                vec![[0, 1, 2]],
                0.0,
            )
            .expect("finite polygonal geometry is admitted"),
        ));
        let error = transform_surface(&mut surface, maximum_translation())
            .expect_err("the admitted placement overflows a vertex");
        assert!(matches!(error, CodecError::NotImplemented(_)));

        let mut curve = CurveGeometry::Solved(SolvedCurveGeometry::Polyline(
            PolylineCurve::new(
                PolylineSamples::Unparameterized {
                    points: vec![Point3::new(f64::MAX, 0.0, 0.0), Point3::new(0.0, 0.0, 0.0)]
                        .try_into()
                        .expect("the polyline has samples"),
                },
                0.0,
            )
            .expect("finite polyline geometry is admitted"),
        ));
        let error = transform_curve(&mut curve, maximum_translation())
            .expect_err("the admitted placement overflows a sample");
        assert!(matches!(error, CodecError::NotImplemented(_)));
    }

    #[test]
    fn admitted_transform_composition_overflow_is_not_implemented() {
        let basis = SolvedCurveGeometry::Line(
            LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0))
                .expect("a finite line is admitted"),
        );
        let placed = PlacedCurve::try_new(Box::new(basis), maximum_translation())
            .expect("a finite placement is admitted");
        let mut curve = CurveGeometry::Solved(SolvedCurveGeometry::Transformed(placed));
        let error = transform_curve(&mut curve, maximum_translation())
            .expect_err("the admitted transform composition overflows");
        assert!(matches!(error, CodecError::NotImplemented(_)));
    }

    #[test]
    fn a_placed_torus_keeps_its_reversed_parameter_frame() {
        use cadmpeg_ir::eval::decode::surface_point;
        use cadmpeg_ir::geometry::analytic::TorusSurface;

        let standard = TorusSurface::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            6.0,
            2.0,
        )
        .unwrap();
        let source = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
            TorusSurface::with_parameter_frame_reversed(
                standard.center(),
                *standard.frame(),
                standard.major_radius(),
                standard.minor_radius(),
                true,
            ),
        ));
        let rotation = Transform::affine([
            [0.0, 0.0, 1.0, 4.0],
            [0.0, 1.0, 0.0, -1.0],
            [-1.0, 0.0, 0.0, 2.0],
        ])
        .unwrap();
        let mut placed = source.clone();
        transform_surface(&mut placed, rotation).unwrap();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) = &placed else {
            panic!("the placed carrier is a torus");
        };
        assert!(torus.parameter_frame_reversed());
        for (u, v) in [(0.0, 0.0), (0.7, 1.9), (-2.5, 4.0)] {
            let expected = rotation
                .apply_point(
                    surface_point(EvaluationAdmission::Standard, &source, u, v)
                        .unwrap()
                        .get(),
                )
                .unwrap()
                .get();
            let actual = surface_point(EvaluationAdmission::Standard, &placed, u, v)
                .unwrap()
                .get();
            assert!(actual.distance(expected) <= 1e-12, "({u}, {v})");
        }
    }

    #[test]
    fn transform_curve_rejects_non_explicit_geometry() {
        let mut geometry = CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
        assert!(matches!(
            transform_curve(&mut geometry, Transform::identity()),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn circle_body_rotation_transforms_the_zero_angle_direction() {
        use cadmpeg_ir::geometry::analytic::CircleCurve;

        let mut geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                2.0,
            )
            .unwrap(),
        ));
        let rotation = Transform::affine([
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0, 0.0],
        ])
        .unwrap();
        transform_curve(&mut geometry, rotation).unwrap();
        assert_eq!(
            curve_point(EvaluationAdmission::Standard, &geometry, 0.0)
                .map(cadmpeg_ir::units::FinitePoint3::get),
            Ok(Point3::new(0.0, 0.0, -2.0))
        );
    }

    fn shifted() -> Transform {
        Transform::affine([
            [1.0, 0.0, 0.0, 25.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .unwrap()
    }

    /// The position of each point, and the start of each curve, of `ir`.
    fn positions(ir: &CadIr) -> (Vec<Point3>, Vec<Point3>) {
        let starts = ir.geometry.curves.iter().map(|curve| {
            curve_point(EvaluationAdmission::Standard, &curve.geometry, 0.0)
                .unwrap()
                .get()
        });
        let points = ir.geometry.points.iter();
        (
            points.map(|point| point.position().get()).collect(),
            starts.collect(),
        )
    }

    fn baked(mut ir: CadIr) -> CadIr {
        bake(&service_decode_context(), &mut ir).unwrap();
        ir
    }

    #[test]
    fn a_placed_body_moves_each_point_and_curve_that_it_uses() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let geometry = &mut ir.geometry;
        let mut curve = |key: &str| {
            let mut curve = geometry.curves[0].clone();
            curve.id = id(CurveId::mint, "curve", key);
            geometry.curves.push(curve);
            id(CurveId::mint, "curve", key)
        };
        let [beside, wire] = [curve("beside"), curve("wire")];
        geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
            curve: beside,
            parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
        });
        let mut edge = geometry.edges[0].clone();
        edge.id = id(EdgeId::mint, "edge", "wire");
        edge.carrier = EdgeCarrier::unbounded(Some(wire));
        geometry.edges.push(edge);
        geometry.shells[0].members = vec![
            ShellMember::WireEdge {
                id: id(EdgeId::mint, "edge", "wire"),
            },
            ShellMember::FreeVertex {
                id: id(VertexId::mint, "vertex", "free"),
            },
        ];
        let mut loops: Vec<_> = geometry.faces[0].loops.stated().cloned().collect();
        loops.push(id(LoopId::mint, "loop", "tip"));
        geometry.faces[0].loops = FaceLoops::unspecified(loops);
        geometry.loops.push(Loop {
            id: id(LoopId::mint, "loop", "tip"),
            face: geometry.faces[0].id.clone(),
            boundary: LoopBoundary::Vertex {
                vertex: id(VertexId::mint, "vertex", "tip"),
                pcurves: Vec::new(),
            },
        });
        for key in ["free", "tip"] {
            push_vertex(&mut ir, key, Point3::new(1.0, 2.0, 0.0));
        }

        let (points, curves) = positions(&ir);
        ir.geometry.bodies[0].transform = Some(shifted());
        let shift = |position: Point3| shifted().apply_point(position).unwrap().get();
        assert_eq!(
            positions(&baked(ir)),
            (
                points.into_iter().map(shift).collect(),
                curves.into_iter().map(shift).collect()
            )
        );
    }

    #[test]
    fn a_body_under_another_placement_moves_its_own_copy_of_a_shared_edge() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body = id(BodyId::mint, "body", "wire");
        let region = id(RegionId::mint, "region", "wire");
        let shell = id(ShellId::mint, "shell", "wire");
        let mut members = Shell::new(shell.clone(), region.clone());
        members.members = vec![ShellMember::WireEdge {
            id: ir.geometry.edges[0].id.clone(),
        }];
        ir.geometry.shells.push(members);
        ir.geometry
            .regions
            .push(Region::new(region, body.clone(), vec![shell]));
        let mut wire = ir.geometry.bodies[0].clone();
        wire.id = body;
        wire.kind = BodyKind::Wire;
        wire.transform = Some(shifted());
        ir.geometry.bodies.push(wire);

        let (points, curves) = positions(&ir);
        let ends = ir.geometry.edges[0].vertices().cloned().collect::<Vec<_>>();
        let moved = [0, 1].map(|end| {
            let vertex = &ir.geometry.vertices;
            let vertex = vertex.iter().position(|vertex| vertex.id == ends[end]);
            shifted()
                .apply_point(points[vertex.unwrap()])
                .unwrap()
                .get()
        });
        let baked = baked(ir);
        let (placed_points, placed_curves) = positions(&baked);
        assert_eq!(placed_points[..points.len()], points);
        assert_eq!(placed_points[points.len()..], moved);
        assert_eq!(placed_curves[..curves.len()], curves);
        let start = shifted().apply_point(curves[0]).unwrap().get();
        assert_eq!(placed_curves[curves.len()..], [start]);
        let [ShellMember::WireEdge { id }] = &baked.geometry.shells[1].members[..] else {
            panic!("the wire body holds one edge");
        };
        assert_eq!(*id, baked.geometry.edges.last().unwrap().id);
    }
}
