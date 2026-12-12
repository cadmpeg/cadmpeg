// SPDX-License-Identifier: Apache-2.0
//! Models with surface-intersection edge curves.

use super::{FixtureError, Stated};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::{
    intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
    legacy_cache::LegacyCache, procedural_curves::ProceduralCurveDefinition, CurveGeometry,
    ProceduralCurve, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralCurveId, SurfaceId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// The example cube with the curve of its first edge replaced by the
/// intersection of the two faces that meet at the edge. The solved cache is
/// the degree-1 chart from the edge start to the edge end through the edge
/// midpoint, and its knots are the accumulated chord lengths in metres times
/// `scale`. The construction states `fit_tolerance` as its cache fit
/// tolerance.
pub fn intersection_cube(scale: f64, fit_tolerance: f64) -> Result<CadIr, FixtureError> {
    let mut ir = cadmpeg_ir::examples::unit_cube().stated("the example cube")?;
    let model = &ir.geometry;
    let edge = &model.edges[0];
    let curve = edge.carrier.curve().stated("an edge curve")?.clone();
    let position = |vertex: &cadmpeg_ir::ids::VertexId| -> Result<Point3, FixtureError> {
        let vertex = model
            .vertices
            .iter()
            .find(|v| &v.id == vertex)
            .stated("the fixture states the value")?;
        Ok(model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .stated("the fixture states the value")?
            .position()
            .get())
    };
    let start = position(edge.start().stated("the fixture states the value")?)?;
    let end = position(edge.end().stated("the fixture states the value")?)?;
    let middle = Point3::new(
        f64::midpoint(start.x, end.x),
        f64::midpoint(start.y, end.y),
        f64::midpoint(start.z, end.z),
    );
    let supports = model
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == edge.id)
        .map(|coedge| {
            let loop_ = model
                .loops
                .iter()
                .find(|l| l.id == coedge.owner_loop)
                .stated("the fixture states the value")?;
            let face = model
                .faces
                .iter()
                .find(|f| f.id == loop_.face)
                .stated("the fixture states the value")?;
            Ok(face.surface.clone())
        })
        .collect::<Result<Vec<SurfaceId>, FixtureError>>()?;
    let [first, second] = <[SurfaceId; 2]>::try_from(supports).stated("two support faces")?;
    let points = vec![start, middle, end];
    let mut parameters = vec![0.0];
    for pair in points.windows(2) {
        let last = *parameters.last().stated("the fixture states the value")?;
        parameters.push(last + Point3::distance(pair[0], pair[1]) / 1000.0 * scale);
    }
    let mut knots = vec![parameters[0]];
    knots.extend(&parameters);
    knots.push(parameters[2]);
    let cache =
        NurbsCurve::from_lanes(1, knots, points, None, false).stated("the fixture is admitted")?;
    let construction = ProceduralCurveId::mint("test:model:intersection#edge")
        .stated("the fixture is admitted")?;
    let definition = ProceduralCurveDefinition::Intersection {
        context: IntcurveSupportContext::try_new(
            [
                IntcurveSupportSide {
                    surface: Some(first),
                    pcurve: None,
                },
                IntcurveSupportSide {
                    surface: Some(second),
                    pcurve: None,
                },
            ],
            [parameters[0], parameters[2]],
            [Vec::new(), Vec::new(), Vec::new()],
        )
        .stated("the fixture is admitted")?,
        asm: None,
        cache: Some(LegacyCache::try_new(fit_tolerance).stated("the fixture is admitted")?),
    };
    let carrier = ir
        .geometry
        .curves
        .iter_mut()
        .find(|c| c.id == curve)
        .stated("the fixture states the value")?;
    carrier.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(cache));
    carrier.parameter_range = None;
    ir.geometry
        .add_procedural_curve(&curve, ProceduralCurve::new(construction, definition))
        .stated("the fixture is admitted")?;
    Ok(ir)
}

/// The model parameters of `point` on the plane `surface` of `ir`.
fn plane_parameters(
    ir: &CadIr,
    surface: &SurfaceId,
    point: Point3,
) -> Result<Point2, FixtureError> {
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|s| &s.id == surface)
        .stated("the fixture states the value")?;
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
        return Err(FixtureError::new("a cube plane"));
    };
    let origin = plane.origin().get();
    let offset = Vector3::new(point.x - origin.x, point.y - origin.y, point.z - origin.z);
    Ok(Point2::new(
        offset.dot(*plane.frame().reference().as_raw()),
        offset.dot(*plane.frame().binormal().as_raw()),
    ))
}

/// Give each selected support side of the [`intersection_cube`] construction
/// the complete degree-1 lane of the chart points on its plane, and return the
/// lane of each side.
///
/// # Errors
///
/// Returns a [`FixtureError`] when `ir` is not an [`intersection_cube`] model.
pub fn with_plane_lanes(
    ir: &mut CadIr,
    sides: [bool; 2],
) -> Result<[Vec<Point2>; 2], FixtureError> {
    let curve = ir.geometry.edges[0]
        .carrier
        .curve()
        .stated("an edge curve")?;
    let carrier = ir
        .geometry
        .curves
        .iter()
        .find(|c| &c.id == curve)
        .stated("the fixture states the value")?;
    let Some(SolvedCurveGeometry::Nurbs(cache)) = carrier.geometry.solved_cache() else {
        return Err(FixtureError::new("a NURBS chart cache"));
    };
    let knots = cache.knots().as_slice().to_vec();
    let points = cache.pole_rows().raw_points();
    let [first, second] = ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .stated("an intersection")?
        .sides()
        .clone();
    let supports = [
        first.surface.stated("a support")?,
        second.surface.stated("a support")?,
    ];
    let lane = |surface: &SurfaceId| {
        points
            .iter()
            .map(|point| plane_parameters(ir, surface, *point))
            .collect::<Result<Vec<_>, _>>()
    };
    let lanes = [lane(&supports[0])?, lane(&supports[1])?];
    let context = ir.geometry.procedural_curves[0]
        .intersection_context_mut()
        .stated("an intersection")?;
    for (side, lane) in lanes.iter().enumerate().filter(|(side, _)| sides[*side]) {
        let nurbs = PcurveNurbs::from_lanes(1, knots.clone(), lane.clone(), None, false)
            .stated("a degree-1 lane")?;
        context.set_unmapped_pcurve(side, Some(PcurveGeometry::Nurbs { nurbs }));
    }
    Ok(lanes)
}

/// [`intersection_cube`] with its second support replaced by a cacheless
/// rolling-ball blend of constant `radius` on the two intersection planes,
/// whose spine is the cube curve `spine` and whose cross-section is
/// `cross_section`.
pub fn intersection_on_blend(
    radius: f64,
    spine: Option<usize>,
    cross_section: cadmpeg_ir::geometry::blends::BlendCrossSection,
) -> Result<cadmpeg_ir::document::CadIr, FixtureError> {
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{
        blends::BlendRadiusLaw, blends::BlendSupport, legacy_cache::CacheContract,
        procedural_surfaces::ProceduralSurfaceDefinition, ProceduralSurface, Surface,
    };
    let mut ir = intersection_cube(1.0, 0.5)?;
    let ProceduralCurveDefinition::Intersection { context, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        return Err(FixtureError::new("an intersection construction"));
    };
    let [first, second] = context.sides().clone();
    let [first, second] = [
        first.surface.stated("a support surface")?,
        second.surface.stated("a support surface")?,
    ];
    let spine = spine.map(|index| ir.geometry.curves[index].id.clone());
    let construction = cadmpeg_ir::ids::ProceduralSurfaceId::mint("test:model:blend#0")
        .stated("identity grammar")?;
    let surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:blend-surf#0").stated("identity grammar")?;
    let blend = BlendSurfacePayload::try_new(
        [
            Some(BlendSupport {
                surface: first,
                reversed: false,
            }),
            Some(BlendSupport {
                surface: second,
                reversed: true,
            }),
        ],
        spine,
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(radius).stated("a finite radius")?,
        },
        cross_section,
        CacheContract::from_form(None),
    )
    .stated("a constant-radius blend")?;
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_curves[0].edit_definition(|definition| {
        if let ProceduralCurveDefinition::Intersection { context, .. } = definition {
            context.set_surface(1, Some(surface));
        }
    });
    Ok(ir)
}

/// The radius of the blend along the offset spine of [`blend_on_offset_spine`].
#[cfg(test)]
pub const OFFSET_SPINE_RADIUS: f64 = 0.25;

/// The cache fit tolerance of the offset spine of [`blend_on_offset_spine`].
#[cfg(test)]
pub const OFFSET_SPINE_FIT_TOLERANCE: f64 = 0.5;

/// The `intersection_on_blend` cube with a second constant-radius blend on
/// the two planes of the first edge. Its spine is a cached intersection with
/// a blend side, whose chart is the first edge offset into the cube by the
/// blend radius from both planes. The first face that meets the first edge
/// lies on the second blend when `with_face`, and its coedge on the first
/// edge then uses the rail `s = 0` over the whole spine.
///
/// # Panics
///
/// Panics when the example cube changes its edge or face layout.
#[cfg(test)]
#[must_use]
pub fn blend_on_offset_spine(with_face: bool) -> (CadIr, cadmpeg_ir::ids::CurveId) {
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
    use cadmpeg_ir::geometry::surface_payloads::BlendSurfacePayload;
    use cadmpeg_ir::geometry::{
        blends::BlendCrossSection, blends::BlendRadiusLaw, blends::BlendSupport,
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        legacy_cache::CacheContract, legacy_cache::LegacyCache,
        procedural_curves::ProceduralCurveDefinition,
        procedural_surfaces::ProceduralSurfaceDefinition, Curve, ProceduralCurve,
        ProceduralSurface, Surface,
    };
    use cadmpeg_ir::ids::{CurveId, PcurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::topology::PcurveUse;

    let mut ir = intersection_on_blend(OFFSET_SPINE_RADIUS, Some(1), BlendCrossSection::Circular)
        .expect("the blend fixture");
    let model = &ir.geometry;
    let position = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = model
            .vertices
            .iter()
            .find(|v| &v.id == vertex)
            .unwrap_or_else(|| panic!("the fixture states the value"));
        model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap_or_else(|| panic!("the fixture states the value"))
            .position()
            .get()
    };
    let edge = &model.edges[0];
    let [start, end] = [
        position(
            edge.start()
                .unwrap_or_else(|| panic!("the fixture states the value")),
        ),
        position(
            edge.end()
                .unwrap_or_else(|| panic!("the fixture states the value")),
        ),
    ];
    let along = Vector3::new(end.x - start.x, end.y - start.y, end.z - start.z);
    let coedges: Vec<_> = model
        .coedges
        .iter()
        .filter(|coedge| coedge.edge == edge.id)
        .collect();
    let face_of = |coedge: &cadmpeg_ir::topology::Coedge| {
        let loop_ = model
            .loops
            .iter()
            .find(|l| l.id == coedge.owner_loop)
            .unwrap_or_else(|| panic!("the fixture states the value"));
        model
            .faces
            .iter()
            .find(|f| f.id == loop_.face)
            .unwrap_or_else(|| panic!("the fixture states the value"))
    };
    let inward = |face: &cadmpeg_ir::topology::Face| {
        let loops: Vec<_> = model
            .loops
            .iter()
            .filter(|l| l.face == face.id)
            .map(|l| &l.id)
            .collect();
        let offset = model
            .coedges
            .iter()
            .filter(|coedge| loops.contains(&&coedge.owner_loop))
            .map(|coedge| {
                let edge = model
                    .edges
                    .iter()
                    .find(|e| e.id == coedge.edge)
                    .unwrap_or_else(|| panic!("the fixture states the value"));
                position(
                    edge.start()
                        .unwrap_or_else(|| panic!("the fixture states the value")),
                )
            })
            .fold(Vector3::new(0.0, 0.0, 0.0), |sum, corner| {
                Vector3::new(
                    sum.x + corner.x - start.x,
                    sum.y + corner.y - start.y,
                    sum.z + corner.z - start.z,
                )
            });
        let axial = offset.dot(along) / along.dot(along);
        let normal = Vector3::new(
            offset.x - axial * along.x,
            offset.y - axial * along.y,
            offset.z - axial * along.z,
        );
        let length = normal.dot(normal).sqrt();
        Vector3::new(normal.x / length, normal.y / length, normal.z / length)
    };
    let [first_face, second_face] = [face_of(coedges[0]), face_of(coedges[1])];
    let [first_in, second_in] = [inward(first_face), inward(second_face)];
    let shift = |point: Point3| {
        Point3::new(
            point.x + OFFSET_SPINE_RADIUS * (first_in.x + second_in.x),
            point.y + OFFSET_SPINE_RADIUS * (first_in.y + second_in.y),
            point.z + OFFSET_SPINE_RADIUS * (first_in.z + second_in.z),
        )
    };
    let edge_curve = edge
        .carrier
        .curve()
        .unwrap_or_else(|| panic!("an edge curve"));
    let Some(SolvedCurveGeometry::Nurbs(edge_cache)) = model
        .curves
        .iter()
        .find(|c| &c.id == edge_curve)
        .unwrap_or_else(|| panic!("the fixture states the value"))
        .geometry
        .solved_cache()
    else {
        panic!("a NURBS chart cache")
    };
    let knots = edge_cache.knots().as_slice().to_vec();
    let points: Vec<Point3> = edge_cache
        .pole_rows()
        .raw_points()
        .into_iter()
        .map(shift)
        .collect();
    let span = [knots[0], knots[knots.len() - 1]];
    let supports = [first_face.surface.clone(), second_face.surface.clone()];
    let first_blend = SurfaceId::mint("test:model:blend-surf#0")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    let coedge = coedges[0].id.clone();
    let face = first_face.id.clone();

    let spine = CurveId::mint("test:model:spine#1")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    let spine_construction = ProceduralCurveId::mint("test:model:intersection#spine")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: spine.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
            NurbsCurve::from_lanes(1, knots, points, None, false)
                .unwrap_or_else(|error| panic!("a chart: {error:?}")),
        )),
        source_object: None,
    });
    ir.geometry
        .add_procedural_curve(
            &spine,
            ProceduralCurve::new(
                spine_construction,
                ProceduralCurveDefinition::Intersection {
                    context: IntcurveSupportContext::try_new(
                        [
                            IntcurveSupportSide {
                                surface: Some(supports[0].clone()),
                                pcurve: None,
                            },
                            IntcurveSupportSide {
                                surface: Some(first_blend),
                                pcurve: None,
                            },
                        ],
                        span,
                        [Vec::new(), Vec::new(), Vec::new()],
                    )
                    .unwrap_or_else(|error| panic!("a support context: {error:?}")),
                    asm: None,
                    cache: Some(
                        LegacyCache::try_new(OFFSET_SPINE_FIT_TOLERANCE)
                            .unwrap_or_else(|error| panic!("a fit tolerance: {error:?}")),
                    ),
                },
            ),
        )
        .unwrap_or_else(|error| panic!("a spine construction: {error:?}"));
    let blend = BlendSurfacePayload::try_new(
        supports.map(|surface| {
            Some(BlendSupport {
                surface,
                reversed: false,
            })
        }),
        Some(spine.clone()),
        BlendRadiusLaw::Constant {
            signed_radius: cadmpeg_ir::scalar::Length::new(OFFSET_SPINE_RADIUS)
                .unwrap_or_else(|| panic!("a finite radius")),
        },
        BlendCrossSection::Circular,
        CacheContract::from_form(None),
    )
    .unwrap_or_else(|error| panic!("a constant-radius blend: {error:?}"));
    let construction = ProceduralSurfaceId::mint("test:model:blend#1")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    let surface = SurfaceId::mint("test:model:blend-surf#1")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        ProceduralSurfaceDefinition::Blend(blend),
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    if with_face {
        let rail = PcurveId::mint("test:model:rail#1")
            .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
        ir.geometry.pcurves.push(Pcurve {
            id: rail.clone(),
            geometry: PcurveGeometry::Nurbs {
                nurbs: PcurveNurbs::from_lanes(
                    1,
                    vec![span[0], span[0], span[1], span[1]],
                    vec![Point2::new(span[0], 0.0), Point2::new(span[1], 0.0)],
                    None,
                    false,
                )
                .unwrap_or_else(|error| panic!("a degree-1 rail: {error:?}")),
            },
            metadata: PcurveMetadata::default(),
        });
        ir.geometry
            .faces
            .iter_mut()
            .find(|f| f.id == face)
            .unwrap_or_else(|| panic!("the fixture states the value"))
            .surface = surface;
        ir.geometry
            .coedges
            .iter_mut()
            .find(|c| c.id == coedge)
            .unwrap_or_else(|| panic!("the fixture states the value"))
            .pcurves = vec![PcurveUse {
            pcurve: rail,
            isoparametric: None,
            parameter_range: None,
        }];
    }
    (ir, spine)
}

/// [`blend_on_offset_spine`] with its face, whose first spine side is the
/// first plane offset by the blend radius. That side states the complete
/// degree-1 lane of the first edge chart points, so the blend takes its
/// `s = 0` rail contacts on the first plane at the edge, and the rail of the
/// face reaches the edge vertices. A B-curve spine has no lane, and the
/// contacts of its blend are the projections of the offset spine, one blend
/// radius from the edge.
///
/// # Panics
///
/// Panics when the example cube changes its edge or face layout.
#[cfg(test)]
#[must_use]
pub fn blend_on_laned_offset_spine() -> (CadIr, cadmpeg_ir::ids::CurveId) {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::Surface;
    use cadmpeg_ir::units::FinitePoint3;

    let (mut ir, spine) = blend_on_offset_spine(true);
    let curve = ir.geometry.edges[0]
        .carrier
        .curve()
        .unwrap_or_else(|| panic!("an edge curve"));
    let carrier = ir
        .geometry
        .curves
        .iter()
        .find(|c| &c.id == curve)
        .unwrap_or_else(|| panic!("the fixture states the value"));
    let Some(SolvedCurveGeometry::Nurbs(cache)) = carrier.geometry.solved_cache() else {
        panic!("a NURBS chart cache")
    };
    let knots = cache.knots().as_slice().to_vec();
    let points = cache.pole_rows().raw_points();
    let construction = ProceduralCurveId::mint("test:model:intersection#spine")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    let plane = ir
        .geometry
        .procedural_curves
        .iter()
        .find(|procedural| procedural.id == construction)
        .and_then(|procedural| match procedural.definition() {
            ProceduralCurveDefinition::Intersection { context, .. } => {
                context.sides()[0].surface.clone()
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("a plane side"));
    let lane: Vec<Point2> = points
        .iter()
        .map(|point| plane_parameters(&ir, &plane, *point).expect("a plane lane"))
        .collect();
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(base)) = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == plane)
        .unwrap_or_else(|| panic!("the fixture states the value"))
        .geometry
    else {
        panic!("a cube plane")
    };
    let origin = base.origin().get();
    let normal = base.frame().axis().as_raw();
    let shifted = FinitePoint3::new(Point3::new(
        origin.x + OFFSET_SPINE_RADIUS * normal.x,
        origin.y + OFFSET_SPINE_RADIUS * normal.y,
        origin.z + OFFSET_SPINE_RADIUS * normal.z,
    ))
    .unwrap_or_else(|| panic!("a finite origin"));
    let side = SurfaceId::mint("test:model:offset-plane#0")
        .unwrap_or_else(|error| panic!("identity grammar: {error:?}"));
    ir.geometry.surfaces.push(Surface {
        id: side.clone(),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(PlaneSurface::new(
            shifted,
            *base.frame(),
        ))),
        source_object: None,
    });
    let nurbs = PcurveNurbs::from_lanes(1, knots, lane, None, false)
        .unwrap_or_else(|error| panic!("a degree-1 lane: {error:?}"));
    let context = ir
        .geometry
        .procedural_curves
        .iter_mut()
        .find(|procedural| procedural.id == construction)
        .and_then(cadmpeg_ir::geometry::ProceduralCurve::intersection_context_mut)
        .unwrap_or_else(|| panic!("an intersection"));
    context.set_surface(0, Some(side));
    context.set_unmapped_pcurve(0, Some(PcurveGeometry::Nurbs { nurbs }));
    (ir, spine)
}
