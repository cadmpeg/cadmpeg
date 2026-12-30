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

#[test]
fn a_cacheless_procedural_carrier_cannot_state_cache_fit_tolerance() {
    use cadmpeg_ir::geometry::legacy_cache::LegacyCache;
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, ProceduralCurve};
    use cadmpeg_ir::ids::ProceduralCurveId;

    let mut ir = cube_with_procedural(&[0]);
    let id = ir.geometry.procedural_surfaces[0].id.clone();
    let mut definition = ir.geometry.procedural_surfaces[0].definition().clone();
    definition
        .set_legacy_cache(Some(LegacyCache::try_new(0.01).unwrap()))
        .unwrap();
    ir.geometry.procedural_surfaces[0] = ProceduralSurface::new(id, definition, None);
    let surface_findings = owner_findings(&ir);
    assert!(
        !surface_findings.is_empty(),
        "expected finding for cacheless procedural surface with cache_fit_tolerance"
    );

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let construction = ProceduralCurveId::mint("test:model:procedural-curve#0").unwrap();
    let curve = ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Exact {
            cache: Some(LegacyCache::try_new(0.01).unwrap()),
        },
    );
    ir.geometry.curves[0].geometry = CurveGeometry::Procedural {
        construction,
        cache: None,
    };
    ir.geometry.procedural_curves.push(curve);
    let curve_findings = owner_findings(&ir);
    assert!(
        !curve_findings.is_empty(),
        "expected finding for cacheless procedural curve with cache_fit_tolerance"
    );
}
