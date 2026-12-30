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

#[test]
fn a_procedural_curve_support_slot_emits_a_cacheless_revision_extrusion() {
    use crate::nurbs::proc_curve::{EmbeddedExtrusionSupport, SupportSlot};
    use cadmpeg_ir::geometry::nurbs::NurbsCurve;
    use cadmpeg_ir::geometry::revision_forms::{
        RevisionCacheForm, RevisionSurfaceForm, RevisionSurfaceParameterization,
    };
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::PositiveI64;

    let mut out = AsmBrep::default();
    let directrix = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(10.0, 0.0, 0.0)],
        None,
        false,
    )
    .unwrap();
    let form = RevisionSurfaceForm {
        revision: PositiveI64::new(22_800).unwrap(),
        support_bounds: [None; 4],
        reference_endpoints: [None; 2],
        second_endpoints: [None; 2],
        flags: vec![true],
        cache: RevisionCacheForm::Parameterization(RevisionSurfaceParameterization {
            u_interval: [Some(0.0), Some(1.0)],
            v_interval: [Some(0.0), Some(2.0)],
            u_closure: 0,
            v_closure: 0,
            u_singularity: 0,
            v_singularity: 0,
        }),
        discontinuities: std::array::from_fn(|_| Vec::new()),
        tail_flag: false,
        trailing_flags: Vec::new(),
    };
    let surface_id = super::super::emit_support_slot(
        &mut out,
        crate::asm_format!("inventor"),
        cadmpeg_ir::identity_key!("42:support1"),
        SupportSlot::Extrusion(Box::new(EmbeddedExtrusionSupport {
            directrix,
            parameter_interval: [0.0, 1.0],
            direction: Vector3::new(0.0, 0.0, 10.0),
            native_position: Point3::new(5.0, 0.0, 0.0),
            revision_form: form,
        })),
    )
    .expect("cacheless extrusion emits a support surface");
    let surface = out
        .surfaces
        .iter()
        .find(|surface| surface.id == surface_id)
        .expect("emitted surface present");
    let SurfaceGeometry::Procedural {
        construction,
        cache: None,
    } = &surface.geometry
    else {
        panic!("cacheless extrusion support remains procedural");
    };
    let (owner_id, proc_surface) = out
        .procedural_surfaces
        .iter()
        .find(|(_, ps)| &ps.id == construction)
        .expect("emitted procedural surface present");
    assert_eq!(owner_id, &surface_id);
    let ProceduralSurfaceDefinition::Extrusion(ext) = proc_surface.definition() else {
        panic!("expected extrusion procedural surface");
    };
    assert_eq!(
        ext.revision_form().map(|f| f.flags.as_slice()),
        Some([true].as_slice())
    );
    assert_eq!(
        out.curves
            .iter()
            .filter(|curve| &curve.id == ext.directrix())
            .count(),
        1
    );
}
