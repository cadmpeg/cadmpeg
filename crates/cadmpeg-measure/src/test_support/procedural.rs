// SPDX-License-Identifier: Apache-2.0
//! Synthetic curve-bounded carriers and their sampled charts.

use std::collections::BTreeMap;

use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::CadIr;

use crate::checked_fit::CheckedFit;

pub(crate) fn curve_bounded_sample(implicit_outer: bool) -> (CadIr, BTreeMap<String, CheckedFit>) {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let support = SurfaceId::mint("test:model:surface#support").unwrap();
    let ruled = ProceduralSurfaceId::mint("test:model:construction#ruled").unwrap();
    let bounded = ProceduralSurfaceId::mint("test:model:construction#bounded").unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        ruled.clone(),
        ProceduralSurfaceDefinition::Ruled {
            first: ir.geometry.curves[0].id.clone(),
            second: ir.geometry.curves[1].id.clone(),
            cache: None,
        },
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        geometry: SurfaceGeometry::Procedural {
            construction: ruled,
            cache: None,
        },
        source_object: None,
    });
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        bounded.clone(),
        ProceduralSurfaceDefinition::CurveBounded {
            support,
            boundaries: Vec::new(),
            boundary_pcurves: Vec::new(),
            implicit_outer,
        },
        None,
    ));
    let surface = ir.geometry.faces[0].surface.clone();
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction: bounded,
        cache: None,
    };
    let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let sample = NurbsSurface::new(
        axis(),
        axis(),
        NurbsPoleGrid::Polynomial {
            rows: vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
        },
        false,
    )
    .unwrap();
    ir.finalize();
    (
        ir,
        BTreeMap::from([(
            surface.as_str().to_owned(),
            CheckedFit::stated(SolvedSurfaceGeometry::Nurbs(sample), 0.0),
        )]),
    )
}
