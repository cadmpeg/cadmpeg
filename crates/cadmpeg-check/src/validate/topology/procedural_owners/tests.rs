// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload;
use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};
use cadmpeg_ir::ids::ProceduralSurfaceId;

fn cube_with_procedural(users: &[usize]) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let construction = ProceduralSurfaceId::mint("test:model:procedural-surface#0").unwrap();
    for &user in users {
        ir.geometry.surfaces[user].geometry = SurfaceGeometry::Procedural {
            construction: construction.clone(),
            cache: None,
        };
    }
    let definition = ProceduralSurfaceDefinition::Exact(
        ExactSurfacePayload::try_new(Some([[0.0, 1.0], [0.0, 1.0]]), None).unwrap(),
    );
    ir.geometry
        .procedural_surfaces
        .push(ProceduralSurface::new(construction, definition, None));
    ir
}

fn owner_findings(ir: &cadmpeg_ir::CadIr) -> Vec<String> {
    let mut findings = Vec::new();
    super::check_procedural_owners(ir, &mut findings);
    findings
        .into_iter()
        .map(|finding| finding.message)
        .collect()
}

#[test]
fn a_procedural_surface_is_the_construction_of_exactly_one_surface() {
    assert_eq!(
        owner_findings(&cube_with_procedural(&[0, 1])),
        ["procedural surface is the construction of 2 surfaces; it is the construction of exactly one"]
    );
    assert_eq!(
        owner_findings(&cube_with_procedural(&[])),
        ["procedural surface is the construction of 0 surfaces; it is the construction of exactly one"]
    );
}
