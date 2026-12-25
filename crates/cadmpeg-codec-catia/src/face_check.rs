// SPDX-License-Identifier: Apache-2.0
//! Check of each face surface against the stored points of the face.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext};
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{FaceId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{NonNegativeReal, PositiveLength};

use crate::display_mesh::TopologyIndex;
use crate::face_carrier::Carriers;
use crate::face_family::FaceFamilies;
use crate::loss::CatiaLossCode;
use crate::mesh_owner::{group_vertices, points_on_carrier};
use crate::surface_distance::vertex_rounding;

/// Distance within which a stored loop vertex that states no wider tolerance
/// lies on the surface of its face.
const LOOP_VERTEX_TOLERANCE_MM: f64 = 2.0e-3;

/// The losses of the faces whose stored loop vertices leave their surface, and
/// of the faces that use a copied surface, with the result of their checks.
pub(crate) fn losses(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    families: &FaceFamilies,
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = Vec::new();
    let topology = TopologyIndex::new(ir);
    let mut carriers = Carriers::new(&topology);
    let mut off = Vec::new();
    let mut unmeasured = Vec::new();
    let mut largest = 0.0_f64;
    let mut copied = BTreeMap::new();
    for face in &ir.geometry.faces {
        let Some(surface) = topology.surface(face) else {
            continue;
        };
        if families.has_copied_surface(&face.id) {
            copied.insert(&face.id, (&face.surface, surface));
        }
        let carrier = carriers.of(ctx, &face.surface, surface)?;
        if !carrier.is_known() {
            continue;
        }
        let Some(mut vertices) = topology.toleranced_loop_vertices(face) else {
            continue;
        };
        let mut parameters = None;
        let mut seen = BTreeSet::new();
        vertices.retain(|(point, tolerance)| {
            let position = [point.x, point.y, point.z].map(f64::to_bits);
            seen.insert((
                position,
                tolerance.map(|tolerance| tolerance.get().to_bits()),
            ))
        });
        let fitted = match surface.solved() {
            Some(SolvedSurfaceGeometry::Nurbs(cache)) => cache.cache_fit_tolerance(),
            _ => None,
        };
        let mut unknown = false;
        let mut leaves = false;
        for (point, tolerance) in vertices {
            let stated = tolerance.map_or(0.0, PositiveLength::get);
            let allowance = LOOP_VERTEX_TOLERANCE_MM.max(stated)
                + vertex_rounding(point)
                + fitted.map_or(0.0, FitTolerance::get);
            if carrier.holds(ctx, point, allowance, &mut parameters)? {
                continue;
            }
            // The search behind `holds` can stop before it decides.
            match carrier.distance(ctx, point, parameters)? {
                Some(distance) if distance <= allowance => {}
                Some(distance) => {
                    largest = largest.max(distance);
                    leaves = true;
                    break;
                }
                None => unknown = true,
            }
        }
        if leaves {
            off.push(&face.id);
        } else if unknown {
            unmeasured.push(&face.id);
        }
    }
    if !off.is_empty() {
        losses.push(CatiaLossCode::GeometryFaceLoopOffSurface.note(format!(
            "{} face(s) store a loop vertex more than {LOOP_VERTEX_TOLERANCE_MM} mm and more than \
             its stated tolerance off their surface, and the first such vertex of a face is up to {largest:.4} mm away: {}.",
            off.len(),
            NamedCount::of(&off)
        )));
    }
    if !unmeasured.is_empty() {
        losses.push(CatiaLossCode::GeometryFaceLoopOffSurface.note(format!(
            "{} face(s) store a loop vertex whose distance from their surface is not known: {}.",
            unmeasured.len(),
            NamedCount::of(&unmeasured)
        )));
    }
    if !copied.is_empty() {
        let shown = shown_faces(ctx, ir, &mut carriers, &copied)?;
        let agree = shown.values().filter(|agrees| **agrees).count();
        let faces = copied.keys().copied().collect::<Vec<_>>();
        losses.push(CatiaLossCode::GeometrySurfaceCopyAssumed.note(format!(
            "{} face(s) use the copy of a base surface under a rotation, a uniform scale, and a \
             translation; the stored loop vertices of {} and the display mesh of {} leave the \
             copy, the distance of the loop vertices of {} is not known, and {} have no display \
             mesh: {}.",
            faces.len(),
            faces.iter().filter(|id| off.contains(id)).count(),
            shown.len() - agree,
            faces.iter().filter(|id| unmeasured.contains(id)).count(),
            faces.len() - shown.len(),
            NamedCount::of(&faces)
        )));
    }
    Ok(losses)
}

/// Whether the triangle groups of each face in `faces` lie on its surface. A
/// face without a triangle group is absent.
fn shown_faces<'a>(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    carriers: &mut Carriers<'_, 'a>,
    faces: &BTreeMap<&'a FaceId, (&'a SurfaceId, &'a SurfaceGeometry)>,
) -> Result<BTreeMap<&'a FaceId, bool>, CodecError> {
    let mut shown = BTreeMap::new();
    for tessellation in &ir.model.tessellations {
        let mut vertices = Vec::<Point3>::new();
        for group in tessellation.triangle_groups() {
            let Some((&id, &(surface_id, surface))) =
                group.face.as_ref().and_then(|id| faces.get_key_value(id))
            else {
                continue;
            };
            if vertices.is_empty() {
                vertices.extend(
                    tessellation
                        .vertices()
                        .into_iter()
                        .map(cadmpeg_ir::units::FinitePoint3::get),
                );
            }
            let sag = tessellation
                .chordal_deflection()
                .map_or(0.0, NonNegativeReal::get)
                .max(LOOP_VERTEX_TOLERANCE_MM);
            let triangles = tessellation.triangles();
            let group = group_vertices(
                group
                    .triangles
                    .iter()
                    .map(|&ordinal| triangles[index_from_u32(ordinal)].map(index_from_u32)),
            );
            let carrier = carriers.of(ctx, surface_id, surface)?;
            let points = group.iter().map(|&vertex| vertices[vertex]);
            let holds = points_on_carrier(ctx, carrier, points, sag)?;
            *shown.entry(id).or_insert(true) &= holds;
        }
    }
    Ok(shown)
}

#[cfg(test)]
mod tests {
    use crate::face_family::FaceFamilies;
    use crate::loss::CatiaLossCode;
    use crate::test_support::test_sheet::{add_mesh, add_sheet};
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{FaceId, ProceduralSurfaceId, SurfaceId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::report::loss::LossNote;
    use cadmpeg_ir::scalar::FiniteReal;

    fn losses(ir: &CadIr, families: &FaceFamilies) -> Vec<LossNote> {
        crate::test_support::with_service_context(|ctx| super::losses(ctx, ir, families))
            .expect("check the faces")
    }

    #[test]
    fn a_face_that_leaves_its_loop_vertices_charges_a_loss() {
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "low", 0.0);
        add_sheet(&mut ir, "high", 50.0);
        assert!(losses(&ir, &FaceFamilies::default()).is_empty());

        let point = &mut ir.geometry.points[5];
        let mut position = point.position().get();
        position.z += 0.25;
        *point = cadmpeg_ir::topology::Point::new(
            point.id.clone(),
            cadmpeg_ir::units::FinitePoint3::new(position).expect("finite"),
            None,
        );
        let charged = losses(&ir, &FaceFamilies::default());
        assert_eq!(charged.len(), 1);
        assert_eq!(
            charged[0].code,
            CatiaLossCode::GeometryFaceLoopOffSurface.kind()
        );
        for part in ["1 face(s)", "0.2500 mm", "catia:test:face#high"] {
            assert!(charged[0].message.contains(part), "{}", charged[0].message);
        }

        for (tolerance, off) in [(0.3, 0), (0.2, 1)] {
            for vertex in &mut ir.geometry.vertices {
                vertex.tolerance = cadmpeg_ir::scalar::PositiveLength::new(tolerance);
            }
            assert_eq!(losses(&ir, &FaceFamilies::default()).len(), off);
        }

        for vertex in &mut ir.geometry.vertices {
            vertex.tolerance = None;
        }
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |x: f64| vec![Point3::new(x, -10.0, 50.0), Point3::new(x, 10.0, 50.0)];
        let mut cache = NurbsSurface::new(
            axis(),
            axis(),
            NurbsPoleGrid::Polynomial {
                rows: vec![row(-10.0), row(10.0)],
            },
            false,
        )
        .expect("cache");
        for (fit, off) in [(0.3, 0), (0.2, 1)] {
            cache.set_cache_fit_tolerance(
                cadmpeg_ir::geometry::legacy_cache::FitTolerance::try_new(fit).ok(),
            );
            ir.geometry.surfaces[1].geometry =
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(cache.clone()));
            assert_eq!(losses(&ir, &FaceFamilies::default()).len(), off);
        }
    }

    /// The support of the offset has collinear poles, and so no normal.
    #[test]
    fn a_face_without_a_measured_distance_states_no_distance() {
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "low", 0.0);
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let row = |x: f64| vec![Point3::new(x, 0.0, 0.0), Point3::new(x + 1.0, 0.0, 0.0)];
        let poles = NurbsPoleGrid::Polynomial {
            rows: vec![row(0.0), row(10.0)],
        };
        let support = SurfaceId::mint("catia:test:surface#support").expect("surface");
        ir.geometry.surfaces.push(Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(
                NurbsSurface::new(axis(), axis(), poles, false).expect("support"),
            )),
            source_object: None,
        });
        let owner = ir.geometry.surfaces[0].id.clone();
        ir.geometry.surfaces[0].geometry =
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        let offset = OffsetSurfaceConstruction::neutral(support, FiniteReal::ONE);
        ir.geometry
            .add_procedural_surface(
                &owner,
                ProceduralSurface::new(
                    ProceduralSurfaceId::mint("catia:test:construction#0").expect("construction"),
                    ProceduralSurfaceDefinition::Offset(offset),
                    None,
                ),
            )
            .expect("offset");
        let charged = losses(&ir, &FaceFamilies::default());
        assert_eq!(charged.len(), 1);
        assert_eq!(
            charged[0].code,
            CatiaLossCode::GeometryFaceLoopOffSurface.kind()
        );
        assert!(charged[0].message.contains("1 face(s)"));
        assert!(charged[0].message.contains("not known"));
        assert!(!charged[0].message.contains(" mm "));
    }

    #[test]
    fn a_copied_surface_states_the_checks_of_its_faces() {
        let mut ir = CadIr::empty();
        add_sheet(&mut ir, "low", 0.0);
        add_sheet(&mut ir, "high", 50.0);
        add_mesh(&mut ir, 50.0, 53.0);
        let face = |name: &str| FaceId::mint(format!("catia:test:face#{name}")).expect("face");
        let named = ir.model.tessellations[0].triangle_groups()[0]
            .clone()
            .with_face(face("high"));
        ir.model.tessellations[0] = ir.model.tessellations[0]
            .clone()
            .with_triangle_groups(vec![named])
            .expect("groups");
        let mut families = FaceFamilies::default();
        families.record_copied(face("low"));
        families.record_copied(face("high"));
        let charged = losses(&ir, &families);
        assert_eq!(charged.len(), 1);
        assert_eq!(
            charged[0].code,
            CatiaLossCode::GeometrySurfaceCopyAssumed.kind()
        );
        for part in [
            "2 face(s)",
            "loop vertices of 0",
            "display mesh of 1",
            "1 have no display mesh",
        ] {
            assert!(charged[0].message.contains(part), "{}", charged[0].message);
        }
    }
}
