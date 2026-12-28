// SPDX-License-Identifier: Apache-2.0

use crate::brep::AsmBrep;
use crate::nurbs::proc_surface::procedural_surface_resolving_refs;
use crate::nurbs::toks::SubtypeTable;
use crate::test_support::{variable_blend::tokens, with_service_context};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::SurfaceGeometry;

#[test]
fn an_embedded_extrusion_has_its_own_construction_and_directrix_ids() {
    let tokens = tokens(false, false, false);
    let table = SubtypeTable::from_definitions(Vec::new());
    with_service_context(&[], |ctx| {
        let decoded = procedural_surface_resolving_refs(ctx, &tokens, &table)
            .unwrap()
            .unwrap();
        let crate::nurbs::proc_surface::DecodedProceduralSurfaceDefinition::VariableBlend(blend) =
            decoded.into_parts().0
        else {
            panic!("variable blend");
        };
        let mut out = AsmBrep::default();
        let parent = super::super::emit_variable_blend_surface(
            &mut out,
            5,
            blend,
            crate::asm_format!("f3d"),
        )
        .unwrap();
        let ProceduralSurfaceDefinition::VariableBlend(parent) = parent else {
            panic!("typed parent");
        };
        let support = &parent.construction().sides[0]
            .surface
            .as_ref()
            .unwrap()
            .surface;
        let surface = out
            .surfaces
            .iter()
            .find(|surface| &surface.id == support)
            .unwrap();
        let SurfaceGeometry::Procedural {
            construction,
            cache: None,
        } = &surface.geometry
        else {
            panic!("cacheless support remains procedural");
        };
        let (surface_id, child) = out
            .procedural_surfaces
            .iter()
            .find(|(_, child)| &child.id == construction)
            .unwrap();
        assert_eq!(surface_id, support);
        let ProceduralSurfaceDefinition::Extrusion(child) = child.definition() else {
            panic!("extrusion child");
        };
        assert_eq!(
            child.directrix().as_str(),
            "f3d:brep:procedural_surface#5:variable_side0:directrix"
        );
        assert_eq!(
            out.curves
                .iter()
                .filter(|curve| &curve.id == child.directrix())
                .count(),
            1
        );
    })
    .unwrap();
}
