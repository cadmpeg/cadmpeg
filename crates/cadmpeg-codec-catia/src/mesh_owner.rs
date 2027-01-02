// SPDX-License-Identifier: Apache-2.0
//! Bodies that unresolved display meshes show.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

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
use crate::face_carrier::points_on_carrier;
use crate::face_carrier::{Carriers, FaceCarrier};
use crate::mesh_index::{mesh_points, MeshIndex, INCIDENCE_MM, INDEX_CELL_MM};
use crate::surface_distance::point_box;
use crate::surfacic_mesh::group_vertices;

const SEARCH_SAMPLES: [usize; 2] = [4, 16];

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
    corners: BTreeSet<usize>,
}

type ShownBody = (BodyId, Vec<FaceId>);

pub(crate) fn bind_and_orient(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    families: &crate::face_family::FaceFamilies,
) -> Result<(), CodecError> {
    bind(ctx, ir)?;
    let conflicted = crate::families::standard::shell_gauge::orient_shells(ctx, ir, families)?;
    if conflicted > 0 {
        losses.push(
            crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed.note_count(
                conflicted,
                format!(
                    "{conflicted} boundary component(s) have contradicting orientation votes; their stored loop directions were kept"
                ),
            ),
        );
    }
    let unresolved = crate::cavity_shells::nest(ir, annotations)?;
    if unresolved > 0 {
        losses.push(
            crate::loss::CatiaLossCode::TopologyShellSideUnresolved.note_count(
                unresolved,
                format!(
                "{unresolved} closed shell(s) in multi-region solid bodies lack display triangles, \
                 so their side was not determined"
            ),
            ),
        );
    }
    Ok(())
}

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
    let once_shown = cadmpeg_core::decode::unique_keys(
        shown
            .iter()
            .flat_map(|(_, bodies)| bodies)
            .map(|(body, _)| body.clone()),
    );
    for (mesh, bodies) in shown {
        let Ok([(body, faces)]) = <[ShownBody; 1]>::try_from(bodies) else {
            continue;
        };
        if !once_shown.contains(&body) {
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
                                let index = points.len();
                                points.push(point);
                                index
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
    let vertices = mesh_points(tessellation);
    let Some(bounds) = point_box(&vertices) else {
        return Ok(Vec::new());
    };
    let near = |outline: &&Outline<'a>| {
        (0_usize..3).zip(3_usize..6).all(|(lo, hi)| {
            outline.bounds[lo] + INDEX_CELL_MM >= bounds[lo]
                && outline.bounds[hi] <= bounds[hi] + INDEX_CELL_MM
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

fn sites(outline: &Outline<'_>, index: &MeshIndex<'_>) -> Option<Vec<Vec<usize>>> {
    outline
        .points
        .iter()
        .map(|&point| {
            let sites = index.corner_sites(point);
            (!sites.is_empty()).then_some(sites)
        })
        .collect()
}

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
    let Some(per_group) = SEARCH_MESH_SAMPLES.checked_div(groups.len()) else {
        return Ok(None);
    };
    let samples = per_group.clamp(least, greatest);
    let faces_at = faces_with_corners(outline, sites, groups);
    let mut names = Vec::new();
    let mut displayed = BTreeSet::new();
    for (group, faces) in groups.iter().zip(faces_at) {
        let mut named = Vec::new();
        let mut tested = BTreeMap::<&SurfaceId, bool>::new();
        for ordinal in faces {
            let face = &outline.faces[ordinal];
            let holds = if let Some(&holds) = tested.get(face.surface_id) {
                holds
            } else {
                let carrier = carriers.of(ctx, face.surface_id, face.surface)?;
                let holds = group_on_carrier(ctx, carrier, (vertices, group), samples, sag)?;
                tested.insert(face.surface_id, holds);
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

/// For each triangle group, the faces whose corners all lie in it, in face
/// order.
fn faces_with_corners(
    outline: &Outline<'_>,
    sites: &[Vec<usize>],
    groups: &[Vec<usize>],
) -> Vec<Vec<usize>> {
    let mut groups_at = BTreeMap::<usize, Vec<usize>>::new();
    for (index, group) in groups.iter().enumerate() {
        for &site in group {
            groups_at.entry(site).or_default().push(index);
        }
    }
    let mut faces_at = vec![Vec::new(); groups.len()];
    for (ordinal, face) in outline.faces.iter().enumerate() {
        let candidates = match face.corners.first() {
            Some(&corner) => sites[corner]
                .iter()
                .filter_map(|site| groups_at.get(site))
                .flatten()
                .copied()
                .collect::<BTreeSet<_>>(),
            None => (0..groups.len()).collect(),
        };
        for group in candidates {
            if face.corners.iter().all(|&corner| {
                sites[corner]
                    .iter()
                    .any(|site| groups[group].binary_search(site).is_ok())
            }) {
                faces_at[group].push(ordinal);
            }
        }
    }
    faces_at
}

fn group_on_carrier(
    ctx: &DecodeContext<'_>,
    carrier: &FaceCarrier<'_>,
    (vertices, group): (&[Point3], &[usize]),
    samples: usize,
    sag: f64,
) -> Result<bool, ResourceLimit> {
    let step = if carrier.is_searched() {
        let Some(last) = group.len().checked_sub(1) else {
            return Ok(true);
        };
        let Some(step) = last
            .checked_div(samples)
            .and_then(|quotient| quotient.checked_add(1))
        else {
            return Ok(false);
        };
        step
    } else {
        1_usize
    };
    let points = group.iter().step_by(step).map(|&vertex| vertices[vertex]);
    points_on_carrier(ctx, carrier, points, sag)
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
                super::bind_and_orient(
                    ctx,
                    &mut ir,
                    &mut Annotations::default(),
                    &mut Vec::new(),
                    &crate::face_family::FaceFamilies::default(),
                )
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
    fn a_selected_sheet_keeps_its_side_when_the_mesh_shows_the_back() {
        use cadmpeg_ir::topology::Sense;
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "selected", 0.0);
        add_mesh_turned(&mut ir, 0.0, 0.0, true);
        let mut families = crate::face_family::FaceFamilies::default();
        families
            .selected_sheets
            .insert(ir.geometry.faces[0].shell.clone());
        let mut losses = Vec::new();
        crate::test_support::with_service_context(|ctx| {
            super::bind_and_orient(
                ctx,
                &mut ir,
                &mut Annotations::default(),
                &mut losses,
                &families,
            )
        })
        .expect("bind and orient");
        assert_eq!(ir.geometry.faces[0].sense, Sense::Forward);
        assert!(ir
            .geometry
            .coedges
            .iter()
            .all(|side| side.sense == Sense::Forward));
        assert!(losses
            .iter()
            .any(|note| note.code
                == crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed.kind()));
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
        let group =
            crate::surfacic_mesh::group_vertices((2..count).map(|last| [last - 2, last - 1, last]));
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

    #[test]
    fn conflicting_orientation_votes_charge_loss() {
        let mut ir = cadmpeg_ir::examples::unit_cube().expect("cube");
        ir.geometry.faces[0].sense = cadmpeg_ir::topology::Sense::Reversed;
        let mut losses = Vec::new();
        crate::test_support::with_service_context(|ctx| {
            super::bind_and_orient(
                ctx,
                &mut ir,
                &mut Annotations::default(),
                &mut losses,
                &crate::face_family::FaceFamilies::default(),
            )
        })
        .expect("bind and orient");
        assert!(
            losses.iter().any(|loss| {
                loss.code == crate::loss::CatiaLossCode::TopologyBoundaryDirectionAssumed.kind()
            }),
            "expected TopologyBoundaryDirectionAssumed loss, got {losses:?}"
        );
    }
}
