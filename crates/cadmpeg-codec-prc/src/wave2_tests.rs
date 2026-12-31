// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 305 (`PRC-02` ISO 14739-1 Exact B-rep
//! Geometry & Topology `FileStructureGeometry` `306`).

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::topology::{BodyKind, Sense};

use crate::brep_test_support::{
    build_non_empty_extra_geom, write_box_solid_body, write_compressed_brep_body,
    write_cone_sheet_body, write_cylinder_solid_body, write_geom_header, write_line_edge_coedge,
    write_nurbs_sheet_body, write_plane_surface, write_single_face_sheet_header,
    write_single_wire_body, write_sphere_sheet_body, write_topo_context_header,
    write_torus_sheet_body,
};
use crate::geometry::{
    parse_geometry_section, PRC_TYPE_TOPO_BREP_DATA, PRC_TYPE_TOPO_CONNEX, PRC_TYPE_TOPO_FACE,
    PRC_TYPE_TOPO_LOOP, PRC_TYPE_TOPO_SHELL,
};
use crate::globals::{
    PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS, PRC_TYPE_GRAPH_STYLE,
    PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D,
};
use crate::loss::PrcLossCode;
use crate::prc::PRC_TYPE_ASM_MODEL_FILE;
use crate::tessellation::PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION;
use crate::test_support::{
    build_3d_pdf_annotation, build_prc_with_sections, BitWriter, PrcSections,
};
use crate::tree::{
    PRC_TYPE_ASM_FILE_STRUCTURE_TREE, PRC_TYPE_ASM_PART_DEFINITION,
    PRC_TYPE_ASM_PRODUCT_OCCURRENCE, PRC_TYPE_RI_BREP_MODEL,
};
use crate::PrcCodec;

fn empty_globals() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_u32(0);
    w.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    w.finish()
}

fn empty_tree() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    w.finish()
}

fn empty_tess() -> Vec<u8> {
    let mut w = BitWriter::new();
    w.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    w.finish()
}

fn model_file(name: &str, unit_mm: Option<f64>) -> Vec<u8> {
    let mut mf = BitWriter::new();
    mf.write_u32(0);
    mf.write_u32(PRC_TYPE_ASM_MODEL_FILE);
    mf.write_u32(0);
    mf.write_bit(false);
    mf.write_string(name);
    if let Some(u) = unit_mm {
        mf.write_bit(true);
        mf.write_double(u);
    }
    mf.finish()
}

#[test]
fn decodes_exact_box_solid_in_standalone_prc_and_3d_pdf_with_zero_losses() {
    let mut gw = BitWriter::new();
    write_geom_header(&mut gw, &[(306, &[1, 2])]); // exercise schema skipping too
    gw.write_u32(1); // 1 context
    write_topo_context_header(&mut gw, 1.0e-5, 1.0, 1);
    write_box_solid_body(&mut gw, 20.0, 10.0, 5.0);

    let g = empty_globals();
    let tr = empty_tree();
    let ts = empty_tess();
    let geom = gw.finish();
    let mf = model_file("ExactBox", Some(1.0));

    let prc = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &g,
            tree: &tr,
            tess: &ts,
            geom: &geom,
            extra: &[],
            model_file: &mf,
        },
    );
    let pdf = build_3d_pdf_annotation(&prc, true);

    for bytes in [prc.as_slice(), pdf.as_slice()] {
        let outcome = PrcCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("box decode succeeds");
        assert!(
            outcome.report().losses.is_empty(),
            "unexpected losses: {:?}",
            outcome.report().losses
        );
        let ir = outcome.ir();
        assert_eq!(ir.geometry.bodies.len(), 1);
        assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
        assert_eq!(ir.geometry.faces.len(), 6);
        assert_eq!(ir.geometry.loops.len(), 6);
        assert_eq!(ir.geometry.coedges.len(), 24);
        assert_eq!(ir.geometry.edges.len(), 12);
        assert_eq!(ir.geometry.vertices.len(), 8);
        assert_eq!(ir.geometry.pcurves.len(), 24);
        assert_eq!(ir.model.product_definitions.len(), 1);
        assert_eq!(ir.model.product_definitions[0].bodies.len(), 1);

        let source = ir.source.as_ref().expect("source metadata present");
        assert_eq!(
            source
                .attributes
                .get("prc.geometry_schema_entries")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.brep_body_count")
                .map(String::as_str),
            Some("1")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.brep_face_count")
                .map(String::as_str),
            Some("6")
        );
        assert_eq!(
            source
                .attributes
                .get("prc.brep_edge_count")
                .map(String::as_str),
            Some("12")
        );

        // Every coedge on the closed box participates in an involutive 2-cycle radial ring.
        for ce in &ir.geometry.coedges {
            assert_ne!(ce.radial_next, ce.id, "box has no laminar edges");
            let twin = ir
                .geometry
                .coedges
                .iter()
                .find(|other| other.id == ce.radial_next)
                .expect("twin exists");
            assert_eq!(twin.radial_next, ce.id, "radial_next must be involutive");
            assert_eq!(twin.edge, ce.edge);
            assert_ne!(twin.sense, ce.sense, "manifold solid twins oppose sense");
        }
    }
}

#[test]
fn a_body_with_a_closed_shell_and_an_open_one_is_general() {
    let mut gw = BitWriter::new();
    write_geom_header(&mut gw, &[]);
    gw.write_u32(1);
    write_topo_context_header(&mut gw, 1.0e-5, 1.0, 1);
    gw.write_u32(PRC_TYPE_TOPO_BREP_DATA);
    gw.write_u32(1); // 1 connex
    gw.write_u32(PRC_TYPE_TOPO_CONNEX);
    gw.write_u32(2); // 2 shells
    for (z, closed) in [(0.0, true), (5.0, false)] {
        gw.write_u32(PRC_TYPE_TOPO_SHELL);
        gw.write_bit(closed);
        gw.write_u32(1); // 1 face
        gw.write_u32(PRC_TYPE_TOPO_FACE);
        write_plane_surface(
            &mut gw,
            [0.0, 0.0, z],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [-10.0, 10.0, -10.0, 10.0],
        );
        gw.write_bit(false); // have_surface_trim_domain
        gw.write_bit(true); // orientation_surface_with_shell
        gw.write_optional_u32(Some(0)); // outer_loop_index
        gw.write_u32(1); // 1 loop
        gw.write_u32(PRC_TYPE_TOPO_LOOP);
        gw.write_bit(true); // orientation_with_surface
        gw.write_u32(4); // 4 coedges
        let c = [[0.0, 0.0, z], [1.0, 0.0, z], [1.0, 1.0, z], [0.0, 1.0, z]];
        for i in 0..4 {
            write_line_edge_coedge(&mut gw, c[i], c[(i + 1) % 4], true);
        }
    }

    let prc = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &gw.finish(),
            extra: &[],
            model_file: &model_file("MixedShells", Some(1.0)),
        },
    );
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("two-shell decode succeeds");
    let bodies = &outcome.ir().geometry.bodies;
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].kind, BodyKind::General);
}

#[test]
fn decodes_exact_analytic_cylinder_solid_with_seam_and_pcurves() {
    let mut gw = BitWriter::new();
    write_geom_header(&mut gw, &[]);
    gw.write_u32(1);
    write_topo_context_header(&mut gw, 1.0e-5, 1.0, 1);
    write_cylinder_solid_body(&mut gw, 5.0, 12.0);

    let prc = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &gw.finish(),
            extra: &[],
            model_file: &model_file("ExactCylinder", Some(1.0)),
        },
    );
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("cylinder decode succeeds");
    assert!(
        outcome.report().losses.is_empty(),
        "unexpected losses: {:?}",
        outcome.report().losses
    );
    let ir = outcome.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(ir.geometry.faces.len(), 3);
    assert_eq!(ir.geometry.edges.len(), 3);
    assert_eq!(ir.geometry.vertices.len(), 2);
    assert_eq!(ir.geometry.coedges.len(), 6);
    assert_eq!(ir.geometry.pcurves.len(), 6);
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    )));
    for ce in &ir.geometry.coedges {
        let twin = ir
            .geometry
            .coedges
            .iter()
            .find(|other| other.id == ce.radial_next)
            .expect("twin exists");
        assert_eq!(twin.radial_next, ce.id);
        assert_ne!(ce.sense, twin.sense);
        assert_eq!(ce.pcurves.len(), 1);
    }
}

#[test]
fn decodes_cone_sphere_torus_nurbs_and_single_wire_body() {
    let mut gw = BitWriter::new();
    write_geom_header(&mut gw, &[]);
    gw.write_u32(1);
    write_topo_context_header(&mut gw, 1.0e-5, 2.0, 6); // context scale = 2.0
    write_cone_sheet_body(&mut gw, 4.0, 0.25, 6.0);
    write_sphere_sheet_body(&mut gw, 5.0);
    write_torus_sheet_body(&mut gw, 10.0, 2.0);
    write_nurbs_sheet_body(&mut gw, false);
    write_nurbs_sheet_body(&mut gw, true);
    write_single_wire_body(&mut gw);

    let prc = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &gw.finish(),
            extra: &[],
            model_file: &model_file("AnalyticAndNurbs", Some(1.0)),
        },
    );
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("mixed geometry decodes");
    assert!(
        outcome.report().losses.is_empty(),
        "unexpected losses: {:?}",
        outcome.report().losses
    );
    let ir = outcome.ir();
    assert_eq!(ir.geometry.bodies.len(), 6);
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Sheet)
            .count(),
        5
    );
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .filter(|b| b.kind == BodyKind::Wire)
            .count(),
        1
    );
    // Verify context scale = 2.0 scaled sphere radius 5.0 -> 10.0 and torus 10/2 -> 20/4
    let sphere = ir
        .geometry
        .surfaces
        .iter()
        .find_map(|s| match &s.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(sp)) => Some(sp),
            _ => None,
        })
        .expect("sphere present");
    assert!((sphere.radius().get() - 10.0).abs() < 1.0e-9);

    let torus = ir
        .geometry
        .surfaces
        .iter()
        .find_map(|s| match &s.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(t)) => Some(t),
            _ => None,
        })
        .expect("torus present");
    assert!((torus.major_radius().get() - 20.0).abs() < 1.0e-9);
    assert!((torus.minor_radius().get() - 4.0).abs() < 1.0e-9);

    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
    )));
    assert_eq!(
        ir.geometry
            .surfaces
            .iter()
            .filter(|s| matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            ))
            .count(),
        2
    );
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(_))
    )));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
    )));
    assert_eq!(
        ir.geometry
            .curves
            .iter()
            .filter(|c| matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            ))
            .count(),
        2
    );
    assert!(ir
        .geometry
        .coedges
        .iter()
        .any(|c| c.sense == Sense::Reversed));
}

#[test]
fn binds_exact_brep_bodies_to_parts_via_ri_brep_model_with_transforms_and_styles() {
    // Globals with 1 red color & 1 style
    let mut g = BitWriter::new();
    g.write_u32(0);
    g.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    g.write_u32(0); // refs
    g.write_bit(false); // tess params
    g.write_bit(true); // unit
    g.write_bit(true); // from CAD
    g.write_double(10.0); // cm -> mm
    g.write_u32(1); // color 0
    g.write_vec3([0.9, 0.2, 0.1]);
    g.write_u32(0); // materials
    g.write_u32(1); // style 0
    g.write_u32(PRC_TYPE_GRAPH_STYLE);
    g.write_bit(false);
    g.write_u32(0);
    g.write_bit(false);
    g.write_bit(false);
    g.write_u32(0); // transforms

    // Tree: RI 0 = BrepModel(style=0, name="BoxSolid"), Part 0, Occ 0 (root), Occ 1 (trans [5, 0, 0] cm)
    let mut tr = BitWriter::new();
    tr.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    tr.write_u32(4);
    tr.write_u32(PRC_TYPE_RI_BREP_MODEL);
    tr.write_optional_string(Some("BoxSolid"));
    tr.write_optional_u32(Some(0));
    tr.write_optional_bool(Some(true));
    tr.write_optional_u32(None);

    tr.write_u32(PRC_TYPE_ASM_PART_DEFINITION);
    tr.write_optional_string(Some("SolidPart"));
    tr.write_optional_string(Some("PART-BREP-1"));
    tr.write_u32(1);
    tr.write_u32(0);

    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("RootAsm"));
    tr.write_optional_string(None);
    tr.write_optional_u32(None);
    tr.write_optional_u32(None);
    tr.write_u32(0);
    tr.write_u32(1);
    tr.write_u32(1);
    tr.write_optional_bool(Some(true));

    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("PlacedBox"));
    tr.write_optional_string(None);
    tr.write_optional_u32(Some(0));
    tr.write_optional_u32(None);
    tr.write_u32(1);
    tr.write_u32(PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D);
    tr.write_u32(0);
    tr.write_vec3([5.0, 0.0, 0.0]);
    tr.write_vec3([1.0, 0.0, 0.0]);
    tr.write_vec3([0.0, 1.0, 0.0]);
    tr.write_vec3([1.0, 1.0, 1.0]);
    tr.write_u32(0);
    tr.write_optional_bool(Some(true));

    let mut gw = BitWriter::new();
    write_geom_header(&mut gw, &[]);
    gw.write_u32(1);
    write_topo_context_header(&mut gw, 1.0e-5, 1.0, 1);
    write_box_solid_body(&mut gw, 2.0, 2.0, 2.0); // 2x2x2 cm -> 20x20x20 mm

    let prc = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &g.finish(),
            tree: &tr.finish(),
            tess: &empty_tess(),
            geom: &gw.finish(),
            extra: &[],
            model_file: &model_file("StyledAssembly", Some(10.0)),
        },
    );
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("styled B-rep assembly decodes");
    assert!(outcome.report().losses.is_empty());
    let ir = outcome.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    let body = &ir.geometry.bodies[0];
    assert_eq!(body.kind, BodyKind::Solid);
    assert_eq!(body.name.as_deref(), Some("BoxSolid"));
    assert!(body.color.is_some());
    assert!(ir
        .model
        .appearance_bindings
        .iter()
        .any(|b| matches!(&b.target.entity, AppearanceTarget::Body(id) if id == &body.id)));
    let occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("PlacedBox"))
        .expect("occurrence present");
    assert!((occ.transform.unwrap().translation().get().x - 50.0).abs() < 1.0e-9);
    // Vertices scaled from 2 cm to 20 mm.
    assert!(ir
        .geometry
        .points
        .iter()
        .any(|p| (p.position().get().x - 20.0).abs() < 1.0e-9));
}

#[test]
fn emits_geometry_pending_for_compressed_brep_unsupported_surface_and_non_empty_extra() {
    // 1. Compressed B-rep (142)
    let mut comp = BitWriter::new();
    write_geom_header(&mut comp, &[]);
    comp.write_u32(1);
    write_topo_context_header(&mut comp, 1.0e-5, 1.0, 1);
    write_compressed_brep_body(&mut comp);
    let comp_bytes = comp.finish();
    let parsed_comp = parse_geometry_section(&comp_bytes).expect("parses cleanly as pending");
    assert_eq!(parsed_comp.compressed_brep_count, 1);
    assert!(!parsed_comp.is_fully_supported());

    let prc_comp = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &comp_bytes,
            extra: &[],
            model_file: &model_file("CompressedBrep", Some(1.0)),
        },
    );
    let out_comp = PrcCodec
        .decode(&mut Cursor::new(&prc_comp), &DecodeOptions::default())
        .expect("compressed brep reports loss");
    assert!(out_comp
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));

    // 2. Unsupported procedural surface tag (114)
    let mut unsup = BitWriter::new();
    write_geom_header(&mut unsup, &[]);
    unsup.write_u32(1);
    write_topo_context_header(&mut unsup, 1.0e-5, 1.0, 1);
    write_single_face_sheet_header(&mut unsup, |w| w.write_u32(114), |_| {}, 0);
    let unsup_bytes = unsup.finish();
    let parsed_unsup = parse_geometry_section(&unsup_bytes).expect("parses cleanly as pending");
    assert_eq!(parsed_unsup.unsupported_count, 1);
    assert!(!parsed_unsup.is_fully_supported());

    let prc_unsup = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &unsup_bytes,
            extra: &[],
            model_file: &model_file("UnsupportedSurf", Some(1.0)),
        },
    );
    let out_unsup = PrcCodec
        .decode(&mut Cursor::new(&prc_unsup), &DecodeOptions::default())
        .expect("unsupported surface reports loss");
    assert!(out_unsup
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));

    // 3. Unsupported curve tag (99) inside a SingleWireBody
    let mut unsup_crv = BitWriter::new();
    write_geom_header(&mut unsup_crv, &[]);
    unsup_crv.write_u32(1);
    write_topo_context_header(&mut unsup_crv, 1.0e-5, 1.0, 1);
    unsup_crv.write_u32(crate::geometry::PRC_TYPE_TOPO_SINGLE_WIRE_BODY);
    unsup_crv.write_u32(1);
    unsup_crv.write_u32(crate::geometry::PRC_TYPE_TOPO_WIRE_EDGE);
    unsup_crv.write_u32(99);
    let unsup_crv_bytes = unsup_crv.finish();
    let parsed_unsup_crv =
        parse_geometry_section(&unsup_crv_bytes).expect("unsupported curve parses as pending");
    assert_eq!(parsed_unsup_crv.unsupported_count, 1);
    assert!(!parsed_unsup_crv.is_fully_supported());

    let prc_unsup_crv = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &unsup_crv_bytes,
            extra: &[],
            model_file: &model_file("UnsupportedCurve", Some(1.0)),
        },
    );
    let out_unsup_crv = PrcCodec
        .decode(&mut Cursor::new(&prc_unsup_crv), &DecodeOptions::default())
        .expect("unsupported curve reports loss");
    assert!(out_unsup_crv
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));

    // 4. Non-empty FileStructureExtraGeometry (307)
    let prc_extra = build_prc_with_sections(
        8137,
        10001,
        &[],
        &PrcSections {
            globals: &empty_globals(),
            tree: &empty_tree(),
            tess: &empty_tess(),
            geom: &[],
            extra: &build_non_empty_extra_geom(),
            model_file: &model_file("ExtraGeom", Some(1.0)),
        },
    );
    let out_extra = PrcCodec
        .decode(&mut Cursor::new(&prc_extra), &DecodeOptions::default())
        .expect("non-empty extra geometry reports loss");
    assert!(out_extra
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));

    // 4. Keep shell constant referenced in assertions for sanity.
    assert_eq!(PRC_TYPE_TOPO_SHELL, 145);
}
