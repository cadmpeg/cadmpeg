// SPDX-License-Identifier: Apache-2.0
//! Models built around procedural surfaces.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    LinearSweepSurfaceConstruction, OffsetSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    LegacyExtensionFlags, OffsetAsm, ProceduralSurface, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::Vector3;

/// `ir` with one more cacheless procedural surface over `definition`.
pub(crate) fn derived_model(
    mut ir: CadIr,
    definition: impl FnOnce(&CadIr) -> ProceduralSurfaceDefinition,
) -> CadIr {
    let ordinal = ir.geometry.procedural_surfaces.len();
    let construction = ProceduralSurfaceId::mint(format!("test:model:derived#{ordinal}"))
        .expect("identity grammar");
    let surface =
        SurfaceId::mint(format!("test:model:derived-surf#{ordinal}")).expect("identity grammar");
    let definition = definition(&ir);
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    ir.geometry.surfaces.push(Surface {
        id: surface,
        geometry: SurfaceGeometry::Procedural {
            construction,
            cache: None,
        },
        source_object: None,
    });
    ir
}

/// The sweep of the first curve of `ir` along `direction`.
pub(crate) fn linear_sweep(ir: &CadIr, direction: [f64; 3]) -> ProceduralSurfaceDefinition {
    ProceduralSurfaceDefinition::LinearSweep(
        LinearSweepSurfaceConstruction::try_new(
            ir.geometry.curves[0].id.clone(),
            Vector3::new(direction[0], direction[1], direction[2]),
        )
        .expect("a sweep direction"),
    )
}

/// Two offset surfaces of `distance`, each on the other as its support, and
/// their identities.
pub(crate) fn cyclic_offset_model(distance: f64) -> (CadIr, [SurfaceId; 2]) {
    let surfaces = ["a", "b"].map(|side| {
        SurfaceId::mint(format!("test:model:entity#cycle-{side}")).expect("identity grammar")
    });
    let mut ir = CadIr::empty();
    for (index, surface) in surfaces.iter().enumerate() {
        let construction =
            ProceduralSurfaceId::mint(format!("test:model:entity#cycle-construction-{index}"))
                .expect("identity grammar");
        ir.geometry.surfaces.push(Surface {
            id: surface.clone(),
            geometry: SurfaceGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            source_object: None,
        });
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction,
            ProceduralSurfaceDefinition::Offset(
                OffsetSurfaceConstruction::try_new(
                    surfaces[1 - index].clone(),
                    distance,
                    OffsetAsm::Legacy {
                        u_sense: 0,
                        v_sense: 0,
                        flags: LegacyExtensionFlags::Absent {},
                        cache: None,
                    },
                )
                .expect("offset construction"),
            ),
            None,
        ));
    }
    (ir, surfaces)
}
