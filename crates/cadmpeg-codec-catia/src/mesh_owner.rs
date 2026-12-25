// SPDX-License-Identifier: Apache-2.0
//! Bodies that unresolved display meshes show.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext, ResourceLimit};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::{BodyId, FaceId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonNegativeReal;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::Annotations;

use crate::display_mesh::TopologyIndex;
use crate::face_carrier::{Carriers, FaceCarrier};
use crate::surface_distance::{point_box, vertex_rounding};
use crate::surfacic_mesh::{MeshIndex, INCIDENCE_MM, INDEX_CELL_MM};

/// Least and greatest number of vertices of one triangle group that stand for
/// the group on a carrier that a search measures.
const SEARCH_SAMPLES: [usize; 2] = [4, 16];

/// Number of vertices of one mesh that the searches on such carriers share.
const SEARCH_MESH_SAMPLES: usize = 4096;

struct Outline<'a> {
    body: &'a BodyId,
    points: Vec<Point3>,
    bounds: [f64; 6],
    faces: Vec<FaceOutline<'a>>,
}

struct FaceOutline<'a> {
    id: &'a FaceId,
    surface_id: &'a SurfaceId,
    surface: &'a SurfaceGeometry,
    /// Indices into the points of the body.
    corners: BTreeSet<usize>,
}

/// The vertices of one triangle group, in increasing order.
pub(crate) fn group_vertices(triangles: impl Iterator<Item = [usize; 3]>) -> Vec<usize> {
    let mut vertices = triangles.flatten().collect::<Vec<_>>();
    vertices.sort_unstable();
    vertices.dedup();
    vertices
}

/// A body and the face of each triangle group that shows it. The faces are
/// absent when a group shows several faces or two groups show one face.
type ShownBody = (BodyId, Vec<FaceId>);

/// Bind each unresolved mesh, then direct the shells and nest the void shells.
/// A binding names the faces of the triangle groups, and those faces give the
/// shell its direction.
pub(crate) fn bind_and_orient(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
) -> Result<(), CodecError> {
    bind(ctx, ir)?;
    crate::families::standard::shell_gauge::orient_shells(ctx, ir)?;
    crate::cavity_shells::nest(ir, annotations);
    Ok(())
}

/// Bind each unresolved mesh to the one body that it shows.
///
/// A mesh shows a body when each stored vertex of the body is a mesh vertex
/// and each triangle group holds the loop vertices of a face and lies on its
/// surface. A mesh that shows several bodies and a body that several meshes
/// show stay unbound.
fn bind(ctx: &DecodeContext<'_>, ir: &mut CadIr) -> Result<(), CodecError> {
    if ir.geometry.faces.is_empty()
        || !ir
            .model
            .tessellations
            .iter()
            .any(|mesh| matches!(mesh.of, Meshed::Unresolved))
    {
        return Ok(());
    }
    let topology = TopologyIndex::new(ir);
    let outlines = outlines(ir, &topology);
    let mut carriers = Carriers::new(&topology);
    let mut shown = Vec::new();
    for (mesh, tessellation) in ir.model.tessellations.iter().enumerate() {
        if matches!(tessellation.of, Meshed::Unresolved) {
            shown.push((
                mesh,
                shown_bodies(ctx, &mut carriers, tessellation, &outlines)?,
            ));
        }
    }
    let mut uses = BTreeMap::<BodyId, usize>::new();
    for (body, _) in shown.iter().flat_map(|(_, bodies)| bodies) {
        *uses.entry(body.clone()).or_default() += 1;
    }
    for (mesh, bodies) in shown {
        let Ok([(body, faces)]) = <[ShownBody; 1]>::try_from(bodies) else {
            continue;
        };
        if uses.get(&body) != Some(&1) {
            continue;
        }
        let tessellation = &mut ir.model.tessellations[mesh];
        let mut bound = tessellation.clone();
        if !faces.is_empty() {
            let groups = bound
                .triangle_groups()
                .iter()
                .zip(&faces)
                .map(|(group, face)| group.clone().with_face(face.clone()))
                .collect::<Vec<_>>();
            bound = bound
                .with_triangle_groups(groups)
                .map_err(CodecError::malformed)?;
        }
        *tessellation = bound.with_of(Meshed::Body { body, faces });
    }
    Ok(())
}

/// The bodies that no mesh displays and whose faces, loops, and vertices resolve.
fn outlines<'a>(ir: &'a CadIr, topology: &TopologyIndex<'a>) -> Vec<Outline<'a>> {
    let displayed = ir
        .model
        .tessellations
        .iter()
        .filter_map(|mesh| mesh.of.body())
        .collect::<BTreeSet<_>>();
    let mut faces = BTreeMap::<&BodyId, Vec<_>>::new();
    for face in &ir.geometry.faces {
        if let Some(body) = topology.body(face) {
            faces.entry(body).or_default().push(face);
        }
    }
    ir.geometry
        .bodies
        .iter()
        .filter(|body| body.transform.is_none() && !displayed.contains(&body.id))
        .filter_map(|body| {
            let mut points = Vec::new();
            let mut index_of = BTreeMap::new();
            let faces = faces
                .get(&body.id)?
                .iter()
                .map(|face| {
                    let corners = topology
                        .loop_vertices(face)?
                        .into_iter()
                        .map(|point| {
                            let key = [point.x, point.y, point.z].map(f64::to_bits);
                            *index_of.entry(key).or_insert_with(|| {
                                points.push(point);
                                points.len() - 1
                            })
                        })
                        .collect();
                    Some(FaceOutline {
                        id: &face.id,
                        surface_id: &face.surface,
                        surface: topology.surface(face)?,
                        corners,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(Outline {
                body: &body.id,
                bounds: point_box(&points)?,
                points,
                faces,
            })
        })
        .collect()
}

fn shown_bodies<'a>(
    ctx: &DecodeContext<'_>,
    carriers: &mut Carriers<'_, 'a>,
    tessellation: &Tessellation,
    outlines: &[Outline<'a>],
) -> Result<Vec<ShownBody>, ResourceLimit> {
    let vertices = tessellation
        .vertices()
        .into_iter()
        .map(cadmpeg_ir::units::FinitePoint3::get)
        .collect::<Vec<_>>();
    let Some(bounds) = point_box(&vertices) else {
        return Ok(Vec::new());
    };
    let near = |outline: &&Outline<'a>| {
        (0..3).all(|axis| {
            outline.bounds[axis] + INDEX_CELL_MM >= bounds[axis]
                && outline.bounds[axis + 3] <= bounds[axis + 3] + INDEX_CELL_MM
        })
    };
    let mut near = outlines.iter().filter(near).peekable();
    if near.peek().is_none() {
        return Ok(Vec::new());
    }
    let index = MeshIndex::new(&vertices);
    let candidates = near
        .filter_map(|outline| Some((outline, sites(outline, &index)?)))
        .collect::<Vec<_>>();
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let sag = tessellation
        .chordal_deflection()
        .map_or(0.0, NonNegativeReal::get)
        .max(INCIDENCE_MM);
    let triangles = tessellation.triangles();
    let groups = tessellation
        .triangle_groups()
        .iter()
        .map(|group| {
            group_vertices(
                group
                    .triangles
                    .iter()
                    .map(|&ordinal| triangles[index_from_u32(ordinal)].map(index_from_u32)),
            )
        })
        .collect::<Vec<_>>();
    let mut shown = Vec::new();
    for (outline, sites) in candidates {
        if let Some(faces) = shown_faces(ctx, carriers, outline, &sites, (&vertices, &groups), sag)?
        {
            shown.push((outline.body.clone(), faces));
        }
    }
    Ok(shown)
}

/// The mesh vertices at each point of the body, when each point has one.
fn sites(outline: &Outline<'_>, index: &MeshIndex<'_>) -> Option<Vec<Vec<usize>>> {
    outline
        .points
        .iter()
        .map(|&point| {
            let sites = index.within(
                point,
                (INCIDENCE_MM + vertex_rounding(point)).min(INDEX_CELL_MM),
            );
            (!sites.is_empty()).then_some(sites)
        })
        .collect()
}

/// The face of each triangle group when `groups` show the body, or no face
/// when a group shows several faces or a face has several groups.
fn shown_faces<'a>(
    ctx: &DecodeContext<'_>,
    carriers: &mut Carriers<'_, 'a>,
    outline: &Outline<'a>,
    sites: &[Vec<usize>],
    (vertices, groups): (&[Point3], &[Vec<usize>]),
    sag: f64,
) -> Result<Option<Vec<FaceId>>, ResourceLimit> {
    if groups.is_empty() {
        return Ok(None);
    }
    let [least, greatest] = SEARCH_SAMPLES;
    let samples = (SEARCH_MESH_SAMPLES / groups.len()).clamp(least, greatest);
    let mut names = Vec::new();
    let mut displayed = BTreeSet::new();
    for group in groups {
        let mut named = Vec::new();
        let mut tested = Vec::<(&SurfaceGeometry, bool)>::new();
        for (ordinal, face) in outline.faces.iter().enumerate() {
            if !face.corners.iter().all(|&corner| {
                sites[corner]
                    .iter()
                    .any(|site| group.binary_search(site).is_ok())
            }) {
                continue;
            }
            let known = tested.iter().find(|(surface, _)| *surface == face.surface);
            let holds = if let Some(&(_, holds)) = known {
                holds
            } else {
                let carrier = carriers.of(ctx, face.surface_id, face.surface)?;
                let holds = group_on_carrier(ctx, carrier, (vertices, group), samples, sag)?;
                tested.push((face.surface, holds));
                holds
            };
            if holds {
                named.push(ordinal);
            }
        }
        if named.is_empty() {
            return Ok(None);
        }
        displayed.extend(named.iter().copied());
        names.push(named);
    }
    let one_to_one = displayed.len() == names.len() && names.iter().all(|named| named.len() == 1);
    Ok(Some(if one_to_one {
        names
            .iter()
            .flatten()
            .map(|&ordinal| outline.faces[ordinal].id.clone())
            .collect()
    } else {
        Vec::new()
    }))
}

/// Whether the vertices of the group lie on `carrier`. When a search measures
/// the carrier, at most `samples` vertices at equal steps stand for the group.
fn group_on_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &FaceCarrier<'_>,
    (vertices, group): (&[Point3], &[usize]),
    samples: usize,
    sag: f64,
) -> Result<bool, ResourceLimit> {
    let step = if carrier.is_searched() {
        group.len().div_ceil(samples).max(1)
    } else {
        1
    };
    let points = group.iter().step_by(step).map(|&vertex| vertices[vertex]);
    points_on_carrier(ctx, carrier, points, sag)
}

/// Whether each of `points` lies on `carrier` within `sag`.
pub(crate) fn points_on_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &FaceCarrier<'_>,
    points: impl IntoIterator<Item = Point3>,
    sag: f64,
) -> Result<bool, ResourceLimit> {
    let mut parameters = None;
    for point in points {
        let allowance = sag + vertex_rounding(point);
        if !carrier.holds(ctx, point, allowance, &mut parameters)? {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::bind;
    use crate::display_mesh::TopologyIndex;
    use crate::face_carrier::FaceCarrier;
    use crate::test_support::test_sheet::{add_mesh, add_mesh_turned, add_sheet};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::Annotations;

    /// The body and the group face that each mesh names after the pass.
    fn owners(ir: &mut CadIr) -> Vec<Option<(String, Option<String>)>> {
        crate::test_support::with_service_context(|ctx| bind(ctx, ir)).expect("bind");
        ir.model
            .tessellations
            .iter()
            .map(|mesh| {
                let body = mesh.of.body()?;
                let face = mesh.triangle_groups()[0].face.as_ref();
                assert_eq!(mesh.of.faces(), face.cloned().as_slice());
                Some((
                    body.as_str().to_owned(),
                    face.map(|face| face.as_str().to_owned()),
                ))
            })
            .collect()
    }

    fn named(name: &str) -> (String, Option<String>) {
        (
            format!("catia:test:body#{name}"),
            Some(format!("catia:test:face#{name}")),
        )
    }

    #[test]
    fn each_mesh_names_the_body_and_the_face_that_it_shows() {
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "low", 0.0);
        add_sheet(&mut ir, "high", 50.0);
        add_mesh(&mut ir, 50.0, 50.1);
        add_mesh(&mut ir, 0.0, 0.0);
        assert_eq!(owners(&mut ir), [Some(named("high")), Some(named("low"))]);
    }

    #[test]
    fn a_mesh_on_a_swept_face_names_that_face() {
        use crate::test_support::test_swept::{swept_segment, Sweep};

        for (profile, sweep) in [
            (
                [Point3::new(0.0, 0.0, 5.0), Point3::new(10.0, 0.0, 5.0)],
                Sweep::Along(Vector3::new(0.0, 1.0, 0.0)),
            ),
            (
                [Point3::new(5.0, 5.0, 5.0), Point3::new(13.0, 5.0, 5.0)],
                Sweep::About(Point3::new(5.0, 5.0, 0.0)),
            ),
        ] {
            let mut ir = CadIr::empty();
            add_sheet(&mut ir, "swept", 5.0);
            ir.geometry.surfaces[0].geometry = swept_segment(&mut ir, profile, sweep);
            add_mesh(&mut ir, 5.0, 5.1);
            add_mesh(&mut ir, 5.0, 8.0);
            assert_eq!(owners(&mut ir), [Some(named("swept")), None]);
        }
    }

    #[test]
    fn a_bound_mesh_reverses_the_shell_that_it_shows_from_behind() {
        use cadmpeg_ir::topology::Sense;

        for (reversed, expected) in [(false, Sense::Forward), (true, Sense::Reversed)] {
            let mut ir = CadIr::empty();
            add_sheet(&mut ir, "low", 0.0);
            add_mesh_turned(&mut ir, 0.0, 0.0, reversed);
            crate::test_support::with_service_context(|ctx| {
                super::bind_and_orient(ctx, &mut ir, &mut Annotations::default())
            })
            .expect("bind and orient");
            assert_eq!(ir.geometry.faces[0].sense, expected);
            assert!(ir
                .geometry
                .coedges
                .iter()
                .all(|coedge| coedge.sense == expected));
        }
    }

    #[test]
    fn equal_steps_test_a_large_group_on_a_nurbs_surface() {
        use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |x| vec![Point3::new(x, 0.0, 0.0), Point3::new(x, 10.0, 0.0)];
        let surface = cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::from_lanes(
                    axis(),
                    axis(),
                    NurbsSurfaceLanes::new(vec![row(0.0), row(10.0)], None),
                    false,
                )
                .expect("bilinear surface"),
            ),
        );
        let ir = CadIr::empty();
        let topology = TopologyIndex::new(&ir);
        let samples = super::SEARCH_SAMPLES[0];
        let count = 3 * samples;
        let group = super::group_vertices((2..count).map(|last| [last - 2, last - 1, last]));
        let strip = (0_u32..)
            .take(count)
            .map(|index| {
                Point3::new(
                    f64::from(index / 2) * 0.1,
                    f64::from(index % 2) * 5.0 + 1.0,
                    0.0,
                )
            })
            .collect::<Vec<_>>();
        let holds = |vertices: &[Point3]| {
            crate::test_support::with_service_context(|ctx| {
                let carrier = FaceCarrier::new(ctx, &topology, &surface)?;
                super::group_on_carrier(ctx, &carrier, (vertices, &group), samples, 1.0e-3)
            })
            .expect("within the service limits")
        };
        assert!(holds(&strip));
        let lifted = strip
            .iter()
            .enumerate()
            .map(|(index, point)| {
                Point3::new(point.x, point.y, if index > count / 2 { 1.0 } else { 0.0 })
            })
            .collect::<Vec<_>>();
        assert!(!holds(&lifted));
    }

    #[test]
    fn a_mesh_that_leaves_the_surface_or_misses_a_vertex_stays_unbound() {
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "low", 0.0);
        add_mesh(&mut ir, 0.0, 3.0);
        add_mesh(&mut ir, 0.1, 0.1);
        assert_eq!(owners(&mut ir), [None, None]);
    }

    #[test]
    fn coincident_bodies_and_coincident_meshes_stay_unbound() {
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "first", 0.0);
        add_sheet(&mut ir, "second", 0.0);
        add_mesh(&mut ir, 0.0, 0.0);
        assert_eq!(owners(&mut ir), [None]);

        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "low", 0.0);
        add_mesh(&mut ir, 0.0, 0.0);
        add_mesh(&mut ir, 0.0, 0.0);
        assert_eq!(owners(&mut ir), [None, None]);
    }
}
