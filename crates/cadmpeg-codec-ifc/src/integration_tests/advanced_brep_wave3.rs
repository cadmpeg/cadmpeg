// SPDX-License-Identifier: Apache-2.0
//! Wave 3 synthetic integration tests for exact `IFCADVANCEDBREP` /
//! `IFCADVANCEDBREPWITHVOIDS`, `IFCPOLYGONALBOUNDEDHALFSPACE` clipping,
//! `IFCFIXEDREFERENCESWEPTAREASOLID`, `IFCSURFACECURVESWEPTAREASOLID`, and
//! `IFCMATERIALPROPERTIES` -> `PhysicalMaterial` projection.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::physics::material_data::{ElasticModel, MaterialValue};
use cadmpeg_ir::physics::{PhysicsTarget, KG_PER_M3_TO_KG_PER_MM3};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::{BodyKind, LoopBoundary};

use crate::loss::IfcLossCode;
use crate::test_support::synthetic_ifc;
use crate::IfcCodec;

fn decode_checked(bytes: &[u8]) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let codec = IfcCodec;
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode IFC");
    let ir = decoded.ir().clone();
    let losses = decoded.report().losses.clone();
    super::projection::assert_ir_structural_invariants(&ir);
    (ir, losses)
}

fn def_named<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a ProductDefinition {
    ir.model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("definition `{name}` not found"))
}

fn mesh_for_def(ir: &cadmpeg_ir::CadIr, def_name: &str) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let def = def_named(ir, def_name);
    let tess = ir
        .model
        .tessellations
        .iter()
        .find(|t| {
            matches!(
                &t.of,
                cadmpeg_ir::tessellation::Meshed::Definition { definition, .. } if definition == &def.id
            )
        })
        .unwrap_or_else(|| panic!("tessellation for `{def_name}` not found"));
    (
        tess.vertices()
            .into_iter()
            .map(|v| [v.x, v.y, v.z])
            .collect(),
        tess.triangles(),
    )
}

fn signed_volume(verts: &[[f64; 3]], tris: &[[u32; 3]]) -> f64 {
    let mut sum = 0.0;
    for &[i0, i1, i2] in tris {
        let a = verts[usize::try_from(i0).expect("vertex index")];
        let b = verts[usize::try_from(i1).expect("vertex index")];
        let c = verts[usize::try_from(i2).expect("vertex index")];
        let cx = b[1] * c[2] - b[2] * c[1];
        let cy = b[2] * c[0] - b[0] * c[2];
        let cz = b[0] * c[1] - b[1] * c[0];
        sum += a[0] * cx + a[1] * cy + a[2] * cz;
    }
    sum / 6.0
}

fn bbox(verts: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let mut mn = [f64::INFINITY; 3];
    let mut mx = [f64::NEG_INFINITY; 3];
    for p in verts {
        for k in 0..3 {
            mn[k] = mn[k].min(p[k]);
            mx[k] = mx[k].max(p[k]);
        }
    }
    (mn, mx)
}

fn mm_unit_header() -> &'static str {
    "#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
     #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
     #3=IFCUNITASSIGNMENT((#1,#2));\n\
     #10=IFCPROJECT('p',$,'Wave3Proj',$,$,$,$,$,#3);\n"
}

fn box_brep_entities(
    id_base: u64,
    x0: f64,
    y0: f64,
    z0: f64,
    x1: f64,
    y1: f64,
    z1: f64,
) -> (String, u64) {
    let pt_id = |i: u64| id_base + i;
    let vt_id = |i: u64| id_base + 10 + i;
    let dir_id = |i: u64| id_base + 20 + i;
    let vec_id = |i: u64| id_base + 30 + i;
    let ln_id = |i: u64| id_base + 40 + i;
    let ec_id = |i: u64| id_base + 60 + i;
    let oe_id = |i: u64| id_base + 80 + i;
    let lp_id = |i: u64| id_base + 110 + i;
    let bd_id = |i: u64| id_base + 120 + i;
    let ax_id = |i: u64| id_base + 130 + i;
    let pl_id = |i: u64| id_base + 140 + i;
    let fc_id = |i: u64| id_base + 150 + i;
    let shell_id = id_base + 160;

    let mut out = String::new();
    let pts = [
        (x0, y0, z0), // 0
        (x1, y0, z0), // 1
        (x1, y1, z0), // 2
        (x0, y1, z0), // 3
        (x0, y0, z1), // 4
        (x1, y0, z1), // 5
        (x1, y1, z1), // 6
        (x0, y1, z1), // 7
    ];
    for (i, (px, py, pz)) in pts.iter().enumerate() {
        let idx = u64::try_from(i).expect("idx");
        writeln!(
            out,
            "#{}=IFCCARTESIANPOINT(({px:.1},{py:.1},{pz:.1}));",
            pt_id(idx)
        )
        .expect("fmt");
        writeln!(out, "#{}=IFCVERTEXPOINT(#{});", vt_id(idx), pt_id(idx)).expect("fmt");
    }
    let dirs = [
        (1.0, 0.0, 0.0),  // 0: +X
        (-1.0, 0.0, 0.0), // 1: -X
        (0.0, 1.0, 0.0),  // 2: +Y
        (0.0, -1.0, 0.0), // 3: -Y
        (0.0, 0.0, 1.0),  // 4: +Z
        (0.0, 0.0, -1.0), // 5: -Z
    ];
    for (i, (dx, dy, dz)) in dirs.iter().enumerate() {
        let idx = u64::try_from(i).expect("idx");
        writeln!(
            out,
            "#{}=IFCDIRECTION(({dx:.1},{dy:.1},{dz:.1}));",
            dir_id(idx)
        )
        .expect("fmt");
        writeln!(out, "#{}=IFCVECTOR(#{},1.0);", vec_id(idx), dir_id(idx)).expect("fmt");
    }
    // 12 edges: (start_v, end_v, dir_idx)
    let edges = [
        (0, 1, 0), // 0
        (1, 2, 2), // 1
        (2, 3, 1), // 2
        (3, 0, 3), // 3
        (4, 5, 0), // 4
        (5, 6, 2), // 5
        (6, 7, 1), // 6
        (7, 4, 3), // 7
        (0, 4, 4), // 8
        (1, 5, 4), // 9
        (2, 6, 4), // 10
        (3, 7, 4), // 11
    ];
    for (i, &(vs, ve, di)) in edges.iter().enumerate() {
        let idx = u64::try_from(i).expect("idx");
        writeln!(
            out,
            "#{}=IFCLINE(#{},#{});",
            ln_id(idx),
            pt_id(vs),
            vec_id(di)
        )
        .expect("fmt");
        writeln!(
            out,
            "#{}=IFCEDGECURVE(#{},#{},#{},.T.);",
            ec_id(idx),
            vt_id(vs),
            vt_id(ve),
            ln_id(idx)
        )
        .expect("fmt");
    }
    // 6 faces: (origin_pt_idx, normal_dir_idx, ref_dir_idx, [(edge_idx, forward); 4])
    let faces = [
        (0, 5, 0, [(3, false), (2, false), (1, false), (0, false)]), // bottom -Z
        (4, 4, 0, [(4, true), (5, true), (6, true), (7, true)]),     // top +Z
        (0, 3, 0, [(0, true), (9, true), (4, false), (8, false)]),   // front -Y
        (2, 2, 1, [(2, true), (11, true), (6, false), (10, false)]), // back +Y
        (0, 1, 3, [(3, true), (8, true), (7, false), (11, false)]),  // left -X
        (1, 0, 2, [(1, true), (10, true), (5, false), (9, false)]),  // right +X
    ];
    let mut oe_seq = 0u64;
    for (fi, &(opt, ndi, rdi, loop_edges)) in faces.iter().enumerate() {
        let fidx = u64::try_from(fi).expect("fidx");
        let mut oe_list = Vec::new();
        for (ei, fwd) in loop_edges {
            let oid = oe_id(oe_seq);
            oe_seq += 1;
            let flag = if fwd { ".T." } else { ".F." };
            writeln!(out, "#{oid}=IFCORIENTEDEDGE(*,*,#{},{flag});", ec_id(ei)).expect("fmt");
            oe_list.push(format!("#{oid}"));
        }
        writeln!(
            out,
            "#{}=IFCEDGELOOP(({}));",
            lp_id(fidx),
            oe_list.join(",")
        )
        .expect("fmt");
        writeln!(
            out,
            "#{}=IFCFACEOUTERBOUND(#{},.T.);",
            bd_id(fidx),
            lp_id(fidx)
        )
        .expect("fmt");
        writeln!(
            out,
            "#{}=IFCAXIS2PLACEMENT3D(#{},#{},#{});",
            ax_id(fidx),
            pt_id(opt),
            dir_id(ndi),
            dir_id(rdi)
        )
        .expect("fmt");
        writeln!(out, "#{}=IFCPLANE(#{});", pl_id(fidx), ax_id(fidx)).expect("fmt");
        writeln!(
            out,
            "#{}=IFCADVANCEDFACE((#{}),#{},.T.);",
            fc_id(fidx),
            bd_id(fidx),
            pl_id(fidx)
        )
        .expect("fmt");
    }
    let face_list: Vec<String> = (0u64..6).map(|i| format!("#{}", fc_id(i))).collect();
    writeln!(
        out,
        "#{shell_id}=IFCCLOSEDSHELL(({}));",
        face_list.join(",")
    )
    .expect("fmt");
    (out, shell_id)
}

#[test]
fn decodes_advanced_brep_analytic_box_and_with_voids() {
    let (outer_txt, outer_sh) = box_brep_entities(100, 0.0, 0.0, 0.0, 100.0, 80.0, 60.0);
    let (void_raw, void_sh) = box_brep_entities(500, 20.0, 20.0, 20.0, 80.0, 60.0, 40.0);
    // Per ISO 16739-1, void shells in IFCADVANCEDBREPWITHVOIDS face inward (into the cavity).
    let void_txt: String = void_raw
        .lines()
        .map(|line| {
            if line.contains("=IFCFACEOUTERBOUND(") || line.contains("=IFCADVANCEDFACE(") {
                line.replace(",.T.);", ",.F.);")
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let body = format!(
        "{}\
        {outer_txt}\
        {void_txt}\
        #300=IFCADVANCEDBREP(#{outer_sh});\n\
        #301=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#300));\n\
        #302=IFCPRODUCTDEFINITIONSHAPE($,$,(#301));\n\
        #303=IFCBUILDINGELEMENTPROXY('g1',$,'ExactBox',$,$,$,#302,$,$);\n\
        #700=IFCADVANCEDBREPWITHVOIDS(#{outer_sh},(#{void_sh}));\n\
        #701=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#700));\n\
        #702=IFCPRODUCTDEFINITIONSHAPE($,$,(#701));\n\
        #703=IFCBUILDINGELEMENTPROXY('g2',$,'VoidedBox',$,$,$,#702,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);
    assert!(
        losses
            .iter()
            .all(|l| !IfcLossCode::GeometryInvalid.matches(l)
                && !IfcLossCode::GeometryUnsupported.matches(l)),
        "unexpected losses: {losses:?}"
    );

    let box_def = def_named(&ir, "ExactBox");
    assert_eq!(box_def.bodies.len(), 1);
    let box_body = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.id == box_def.bodies[0])
        .expect("box body");
    assert_eq!(box_body.kind, BodyKind::Solid);
    let box_region = ir
        .geometry
        .regions
        .iter()
        .find(|r| r.body == box_body.id)
        .expect("box region");
    assert_eq!(box_region.stated_shells().count(), 1);

    let void_def = def_named(&ir, "VoidedBox");
    assert_eq!(void_def.bodies.len(), 1);
    let void_region = ir
        .geometry
        .regions
        .iter()
        .find(|r| r.body == void_def.bodies[0])
        .expect("voided region");
    assert_eq!(void_region.stated_shells().count(), 2);

    // Every edge of ExactBox should be shared by 2 coedges in a radial_next cycle.
    let box_shell_id = box_region.stated_shells().next().expect("outer shell");
    let box_face_ids: BTreeSet<_> = ir
        .geometry
        .faces
        .iter()
        .filter(|f| &f.shell == box_shell_id)
        .map(|f| f.id.as_str())
        .collect();
    assert_eq!(box_face_ids.len(), 6);
    let box_loop_ids: BTreeSet<_> = ir
        .geometry
        .loops
        .iter()
        .filter(|l| box_face_ids.contains(l.face.as_str()))
        .map(|l| l.id.as_str())
        .collect();
    let box_coedges: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|c| box_loop_ids.contains(c.owner_loop.as_str()))
        .collect();
    assert_eq!(box_coedges.len(), 24);
    assert!(box_coedges.iter().all(|c| c.radial_next != c.id));
}

#[test]
fn decodes_advanced_brep_cylinder_cone_sphere_torus_and_nurbs() {
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #21=IFCCARTESIANPOINT((0.,0.,100.));\n\
        #22=IFCCARTESIANPOINT((50.,0.,0.));\n\
        #23=IFCCARTESIANPOINT((50.,0.,100.));\n\
        #24=IFCDIRECTION((0.,0.,1.));\n\
        #25=IFCDIRECTION((1.,0.,0.));\n\
        #26=IFCAXIS2PLACEMENT3D(#20,#24,#25);\n\
        #27=IFCAXIS2PLACEMENT3D(#21,#24,#25);\n\
        #28=IFCVERTEXPOINT(#22);\n\
        #29=IFCVERTEXPOINT(#23);\n\
        #30=IFCCIRCLE(#26,50.);\n\
        #31=IFCCIRCLE(#27,50.);\n\
        #32=IFCVECTOR(#24,100.);\n\
        #33=IFCLINE(#22,#32);\n\
        #34=IFCEDGECURVE(#28,#28,#30,.T.);\n\
        #35=IFCEDGECURVE(#29,#29,#31,.T.);\n\
        #36=IFCEDGECURVE(#28,#29,#33,.T.);\n\
        #37=IFCCYLINDRICALSURFACE(#26,50.);\n\
        #38=IFCPLANE(#26);\n\
        #39=IFCPLANE(#27);\n\
        #40=IFCORIENTEDEDGE(*,*,#34,.T.);\n\
        #41=IFCORIENTEDEDGE(*,*,#36,.T.);\n\
        #42=IFCORIENTEDEDGE(*,*,#35,.F.);\n\
        #43=IFCORIENTEDEDGE(*,*,#36,.F.);\n\
        #44=IFCEDGELOOP((#40,#41,#42,#43));\n\
        #45=IFCFACEOUTERBOUND(#44,.T.);\n\
        #46=IFCADVANCEDFACE((#45),#37,.T.);\n\
        #47=IFCORIENTEDEDGE(*,*,#34,.F.);\n\
        #48=IFCEDGELOOP((#47));\n\
        #49=IFCFACEOUTERBOUND(#48,.T.);\n\
        #50=IFCADVANCEDFACE((#49),#38,.F.);\n\
        #51=IFCORIENTEDEDGE(*,*,#35,.T.);\n\
        #52=IFCEDGELOOP((#51));\n\
        #53=IFCFACEOUTERBOUND(#52,.T.);\n\
        #54=IFCADVANCEDFACE((#53),#39,.T.);\n\
        #55=IFCCLOSEDSHELL((#46,#50,#54));\n\
        #56=IFCADVANCEDBREP(#55);\n\
        #57=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#56));\n\
        #58=IFCPRODUCTDEFINITIONSHAPE($,$,(#57));\n\
        #59=IFCCOLUMN('cyl1',$,'ExactCylinder',$,$,$,#58,$,$);\n\
        \
        #100=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #101=IFCCARTESIANPOINT((50.,0.,0.));\n\
        #102=IFCCARTESIANPOINT((50.,50.,20.));\n\
        #103=IFCCARTESIANPOINT((0.,50.,0.));\n\
        #104=IFCBSPLINESURFACEWITHKNOTS(1,1,((#100,#101),(#103,#102)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);\n\
        #105=IFCRATIONALBSPLINESURFACEWITHKNOTS(1,1,((#100,#101),(#103,#102)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.,((1.,1.),(1.,2.)));\n\
        #106=IFCCONICALSURFACE(#26,20.,0.3);\n\
        #107=IFCSPHERICALSURFACE(#26,30.);\n\
        #108=IFCTOROIDALSURFACE(#26,40.,10.);\n\
        #109=IFCVERTEXPOINT(#100);\n\
        #110=IFCVERTEXPOINT(#101);\n\
        #111=IFCBSPLINECURVEWITHKNOTS(1,(#100,#101),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n\
        #112=IFCRATIONALBSPLINECURVEWITHKNOTS(1,(#100,#101),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.,(1.,1.5));\n\
        #113=IFCEDGECURVE(#109,#110,#111,.T.);\n\
        #114=IFCEDGECURVE(#110,#109,#112,.F.);\n\
        #115=IFCORIENTEDEDGE(*,*,#113,.T.);\n\
        #116=IFCORIENTEDEDGE(*,*,#114,.T.);\n\
        #117=IFCEDGELOOP((#115,#116));\n\
        #118=IFCFACEOUTERBOUND(#117,.T.);\n\
        #119=IFCVERTEXLOOP(#109);\n\
        #120=IFCFACEBOUND(#119,.T.);\n\
        #121=IFCADVANCEDFACE((#118),#104,.T.);\n\
        #122=IFCADVANCEDFACE((#118),#105,.T.);\n\
        #123=IFCADVANCEDFACE((#120),#106,.T.);\n\
        #124=IFCADVANCEDFACE((#120),#107,.T.);\n\
        #125=IFCADVANCEDFACE((#120),#108,.T.);\n\
        #126=IFCCLOSEDSHELL((#121,#122,#123,#124,#125));\n\
        #127=IFCADVANCEDBREP(#126);\n\
        #128=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#127));\n\
        #129=IFCPRODUCTDEFINITIONSHAPE($,$,(#128));\n\
        #130=IFCBUILDINGELEMENTPROXY('nr1',$,'AnalyticAndNurbs',$,$,$,#129,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);
    assert!(
        losses
            .iter()
            .all(|l| !IfcLossCode::GeometryInvalid.matches(l)
                && !IfcLossCode::GeometryUnsupported.matches(l)),
        "unexpected losses: {losses:?}"
    );

    let has_cyl = ir.geometry.surfaces.iter().any(|s| {
        matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
        )
    });
    let has_cone = ir.geometry.surfaces.iter().any(|s| {
        matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
        )
    });
    let has_sphere = ir.geometry.surfaces.iter().any(|s| {
        matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
        )
    });
    let has_torus = ir.geometry.surfaces.iter().any(|s| {
        matches!(
            s.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(_))
        )
    });
    let nurbs_surfs = ir
        .geometry
        .surfaces
        .iter()
        .filter(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
            )
        })
        .count();
    let nurbs_curves = ir
        .geometry
        .curves
        .iter()
        .filter(|c| {
            matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(_))
            )
        })
        .count();
    let has_vertex_loop = ir
        .geometry
        .loops
        .iter()
        .any(|l| matches!(l.boundary, LoopBoundary::Vertex { .. }));
    assert!(has_cyl && has_cone && has_sphere && has_torus);
    assert_eq!(nurbs_surfs, 2);
    assert_eq!(nurbs_curves, 2);
    assert!(has_vertex_loop);
}

#[test]
fn reports_unsupported_and_invalid_advanced_brep_honestly() {
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #21=IFCDIRECTION((0.,0.,1.));\n\
        #22=IFCDIRECTION((1.,0.,0.));\n\
        #23=IFCAXIS2PLACEMENT3D(#20,#21,#22);\n\
        #24=IFCSURFACEOFREVOLUTION(#20,#23,#21);\n\
        #25=IFCVERTEXPOINT(#20);\n\
        #26=IFCVERTEXLOOP(#25);\n\
        #27=IFCFACEOUTERBOUND(#26,.T.);\n\
        #28=IFCADVANCEDFACE((#27),#24,.T.);\n\
        #29=IFCCLOSEDSHELL((#28));\n\
        #30=IFCADVANCEDBREP(#29);\n\
        #31=IFCADVANCEDBREP(#999);\n\
        #32=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#30,#31));\n\
        #33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));\n\
        #34=IFCBUILDINGELEMENTPROXY('u1',$,'BadBreps',$,$,$,#33,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (_ir, losses) = decode_checked(&bytes);
    assert!(losses
        .iter()
        .any(|l| IfcLossCode::GeometryUnsupported.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IfcLossCode::GeometryInvalid.matches(l)));
}

#[test]
fn clips_polygonal_bounded_half_space_full_interior_corner_and_invalid() {
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((50.,50.));\n\
        #21=IFCAXIS2PLACEMENT2D(#20,$);\n\
        #22=IFCRECTANGLEPROFILEDEF(.AREA.,'Box100',#21,100.,100.);\n\
        #23=IFCDIRECTION((0.,0.,1.));\n\
        #24=IFCEXTRUDEDAREASOLID(#22,$,#23,100.);\n\
        #25=IFCCARTESIANPOINT((0.,0.,60.));\n\
        #26=IFCAXIS2PLACEMENT3D(#25,#23,$);\n\
        #27=IFCPLANE(#26);\n\
        #28=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #29=IFCAXIS2PLACEMENT3D(#28,#23,$);\n\
        \
        #30=IFCCARTESIANPOINT((-10.,-10.));\n\
        #31=IFCCARTESIANPOINT((110.,-10.));\n\
        #32=IFCCARTESIANPOINT((110.,110.));\n\
        #33=IFCCARTESIANPOINT((-10.,110.));\n\
        #34=IFCPOLYLINE((#30,#31,#32,#33,#30));\n\
        #35=IFCPOLYGONALBOUNDEDHALFSPACE(#27,.F.,#29,#34);\n\
        #36=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#24,#35);\n\
        #37=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#36));\n\
        #38=IFCPRODUCTDEFINITIONSHAPE($,$,(#37));\n\
        #39=IFCSLAB('c1',$,'FullBoundedClip',$,$,$,#38,$,$);\n\
        \
        #40=IFCCARTESIANPOINT((20.,20.));\n\
        #41=IFCCARTESIANPOINT((80.,20.));\n\
        #42=IFCCARTESIANPOINT((80.,80.));\n\
        #43=IFCCARTESIANPOINT((20.,80.));\n\
        #44=IFCPOLYLINE((#40,#41,#42,#43,#40));\n\
        #45=IFCPOLYGONALBOUNDEDHALFSPACE(#27,.F.,#29,#44);\n\
        #46=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#24,#45);\n\
        #47=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#46));\n\
        #48=IFCPRODUCTDEFINITIONSHAPE($,$,(#47));\n\
        #49=IFCSLAB('c2',$,'InteriorNotch',$,$,$,#48,$,$);\n\
        \
        #50=IFCCARTESIANPOINT((0.,0.));\n\
        #51=IFCCARTESIANPOINT((40.,0.));\n\
        #52=IFCCARTESIANPOINT((40.,40.));\n\
        #53=IFCCARTESIANPOINT((0.,40.));\n\
        #54=IFCPOLYLINE((#50,#51,#52,#53,#50));\n\
        #55=IFCPOLYGONALBOUNDEDHALFSPACE(#27,.F.,#29,#54);\n\
        #56=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#24,#55);\n\
        #57=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#56));\n\
        #58=IFCPRODUCTDEFINITIONSHAPE($,$,(#57));\n\
        #59=IFCBEAM('c3',$,'CornerNotch',$,$,$,#58,$,$);\n\
        \
        #66=IFCCARTESIANPOINT((0.,20.));\n\
        #60=IFCPOLYLINE((#50,#52,#51,#66,#50));\n\
        #61=IFCPOLYGONALBOUNDEDHALFSPACE(#27,.F.,#29,#60);\n\
        #62=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#24,#61);\n\
        #63=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#62));\n\
        #64=IFCPRODUCTDEFINITIONSHAPE($,$,(#63));\n\
        #65=IFCBEAM('c4',$,'SelfIntersecting',$,$,$,#64,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);

    let (fv, ft) = mesh_for_def(&ir, "FullBoundedClip");
    let full_vol = signed_volume(&fv, &ft).abs();
    assert!((full_vol - 600_000.0).abs() < 1e-1, "full_vol={full_vol}");

    let (iv, it) = mesh_for_def(&ir, "InteriorNotch");
    let notch_vol = signed_volume(&iv, &it).abs();
    let expected_interior = 1_000_000.0 - 60.0 * 60.0 * 40.0;
    assert!(
        (notch_vol - expected_interior).abs() < 1.0,
        "notch_vol={notch_vol}, expected={expected_interior}"
    );

    let (cv, ct) = mesh_for_def(&ir, "CornerNotch");
    let corner_vol = signed_volume(&cv, &ct).abs();
    let expected_corner = 1_000_000.0 - 40.0 * 40.0 * 40.0;
    assert!(
        (corner_vol - expected_corner).abs() < 1.0,
        "corner_vol={corner_vol}, expected={expected_corner}"
    );

    assert!(losses.iter().any(
        |l| IfcLossCode::GeometryInvalid.matches(l) && l.message.contains("self-intersecting")
    ));
}

#[test]
fn decodes_fixed_reference_and_surface_curve_swept_area_solids() {
    let body = format!(
        "{}\
        #20=IFCISHAPEPROFILEDEF(.AREA.,'IBeam',$,20.,40.,4.,5.);\n\
        #21=IFCRECTANGLEPROFILEDEF(.AREA.,'Rect',$,20.,10.);\n\
        #22=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #23=IFCCARTESIANPOINT((100.,0.,0.));\n\
        #24=IFCCARTESIANPOINT((200.,50.,0.));\n\
        #25=IFCPOLYLINE((#22,#23,#24));\n\
        #26=IFCDIRECTION((0.,1.,0.));\n\
        #27=IFCFIXEDREFERENCESWEPTAREASOLID(#20,$,#25,0.,2.,#26);\n\
        #28=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#27));\n\
        #29=IFCPRODUCTDEFINITIONSHAPE($,$,(#28));\n\
        #30=IFCBEAM('sw1',$,'FixedRefBeam',$,$,$,#29,$,$);\n\
        \
        #40=IFCDIRECTION((0.,0.,1.));\n\
        #41=IFCAXIS2PLACEMENT3D(#22,#40,$);\n\
        #42=IFCPLANE(#41);\n\
        #43=IFCSURFACECURVESWEPTAREASOLID(#21,$,#25,0.,2.,#42);\n\
        #44=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#43));\n\
        #45=IFCPRODUCTDEFINITIONSHAPE($,$,(#44));\n\
        #46=IFCMEMBER('sw2',$,'PlaneSurfSweep',$,$,$,#45,$,$);\n\
        \
        #50=IFCCYLINDRICALSURFACE(#41,100.);\n\
        #51=IFCCARTESIANPOINT((100.,0.,0.));\n\
        #52=IFCCARTESIANPOINT((100.,0.,50.));\n\
        #53=IFCCARTESIANPOINT((100.,0.,100.));\n\
        #54=IFCBSPLINECURVEWITHKNOTS(2,(#51,#52,#53),.UNSPECIFIED.,.F.,.F.,(3,3),(0.,1.),.UNSPECIFIED.);\n\
        #55=IFCSURFACECURVESWEPTAREASOLID(#21,$,#54,$,$,#50);\n\
        #56=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#55));\n\
        #57=IFCPRODUCTDEFINITIONSHAPE($,$,(#56));\n\
        #58=IFCMEMBER('sw3',$,'CylSurfSweep',$,$,$,#57,$,$);\n\
        \
        #60=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #61=IFCCARTESIANPOINT((200.,0.,0.));\n\
        #62=IFCCARTESIANPOINT((0.,200.,20.));\n\
        #63=IFCCARTESIANPOINT((200.,200.,20.));\n\
        #64=IFCBSPLINESURFACEWITHKNOTS(1,1,((#60,#61),(#62,#63)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);\n\
        #65=IFCSURFACECURVESWEPTAREASOLID(#21,$,#25,$,$,#64);\n\
        #66=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#65));\n\
        #67=IFCPRODUCTDEFINITIONSHAPE($,$,(#66));\n\
        #68=IFCMEMBER('sw4',$,'NurbsSurfSweep',$,$,$,#67,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);
    assert!(
        losses
            .iter()
            .all(|l| !IfcLossCode::GeometryInvalid.matches(l)
                && !IfcLossCode::GeometryUnsupported.matches(l)),
        "unexpected losses: {losses:?}"
    );

    let (v1, t1) = mesh_for_def(&ir, "FixedRefBeam");
    assert!(signed_volume(&v1, &t1).abs() > 10_000.0);
    let (mn1, mx1) = bbox(&v1);
    assert!(mn1[0] <= 0.1 && mx1[0] >= 199.9);
    assert!(mx1[2] - mn1[2] >= 35.0);

    for name in ["PlaneSurfSweep", "CylSurfSweep", "NurbsSurfSweep"] {
        let (v, t) = mesh_for_def(&ir, name);
        assert!(signed_volume(&v, &t).abs() > 1_000.0, "{name} empty volume");
    }
}

#[test]
fn projects_material_properties_to_physical_material_with_unit_conversion() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
        #3=IFCSIUNIT(*,.MASSUNIT.,$,.GRAM.);\n\
        #4=IFCSIUNIT(*,.LENGTHUNIT.,.CENTI.,.METRE.);\n\
        #5=IFCDERIVEDUNITELEMENT(#3,1);\n\
        #6=IFCDERIVEDUNITELEMENT(#4,-3);\n\
        #7=IFCDERIVEDUNIT((#5,#6),.MASSDENSITYUNIT.,$);\n\
        #8=IFCSIUNIT(*,.PRESSUREUNIT.,.MEGA.,.PASCAL.);\n\
        #9=IFCUNITASSIGNMENT((#1,#2,#7,#8));\n\
        #10=IFCPROJECT('p',$,'MatProj',$,$,$,$,$,#9);\n\
        #20=IFCMATERIAL('Concrete C30',$,'Concrete');\n\
        #21=IFCPROPERTYSINGLEVALUE('MassDensity',$,IFCMASSDENSITYMEASURE(2.4),$);\n\
        #22=IFCPROPERTYSINGLEVALUE('YoungModulus',$,IFCMODULUSOFELASTICITYMEASURE(30000.),$);\n\
        #23=IFCPROPERTYSINGLEVALUE('PoissonRatio',$,IFCPOSITIVERATIOMEASURE(0.2),$);\n\
        #24=IFCPROPERTYSINGLEVALUE('ShearModulus',$,IFCMODULUSOFELASTICITYMEASURE(12500.),$);\n\
        #25=IFCPROPERTYSINGLEVALUE('ThermalConductivity',$,IFCTHERMALCONDUCTIVITYMEASURE(1.4),$);\n\
        #26=IFCPROPERTYSINGLEVALUE('SpecificHeatCapacity',$,IFCSPECIFICHEATCAPACITYMEASURE(880.),$);\n\
        #27=IFCMATERIALPROPERTIES('Pset_MaterialMechanical',$,(#21,#22,#23,#24,#25,#26),#20);\n\
        #30=IFCWALL('w1',$,'ConcreteWall',$,$,$,$,$,$);\n\
        #31=IFCRELASSOCIATESMATERIAL('rm1',$,$,$,(#30),#20);\n";
    let bytes = synthetic_ifc("IFC4", "2;1", body);
    let (ir, _losses) = decode_checked(&bytes);

    assert_eq!(ir.model.physical_materials.len(), 1);
    let mat = &ir.model.physical_materials[0];
    assert_eq!(mat.name.as_deref(), Some("Concrete C30"));

    // 2.4 g/cm^3 = 2400 kg/m^3 -> 2.4e-6 kg/mm^3.
    let expected_density = 2400.0 * KG_PER_M3_TO_KG_PER_MM3;
    let d = mat.density.expect("density").get();
    assert!(
        (d - expected_density).abs() / expected_density < 1e-6,
        "density={d}, expected={expected_density}"
    );

    let data = mat.data.as_ref().expect("material data");
    let has_elastic = data.properties.iter().any(|p| match p.value {
        MaterialValue::Elasticity {
            model:
                ElasticModel::Isotropic {
                    young_modulus,
                    poisson_ratio,
                },
        } => {
            (young_modulus.get() - 3.0e10).abs() / 3.0e10 < 1e-6
                && (poisson_ratio.get() - 0.2).abs() < 1e-9
        }
        _ => false,
    });
    let has_shear = data.properties.iter().any(|p| match p.value {
        MaterialValue::ShearModulus { pressure } => {
            (pressure.get() - 1.25e10).abs() / 1.25e10 < 1e-6
        }
        _ => false,
    });
    let has_cond = data.properties.iter().any(|p| match p.value {
        MaterialValue::ThermalConductivity { conductivity, .. } => {
            (conductivity[0].get() - 1.4).abs() < 1e-9
        }
        _ => false,
    });
    let has_cp = data.properties.iter().any(|p| match p.value {
        MaterialValue::SpecificHeat { heat } => (heat.get() - 880.0).abs() < 1e-9,
        _ => false,
    });
    assert!(
        has_elastic,
        "missing isotropic elasticity: {:?}",
        data.properties
    );
    assert!(has_shear, "missing shear modulus: {:?}", data.properties);
    assert!(
        has_cond,
        "missing thermal conductivity: {:?}",
        data.properties
    );
    assert!(has_cp, "missing specific heat: {:?}", data.properties);

    let wall_def = def_named(&ir, "ConcreteWall");
    let mp = ir
        .model
        .mass_properties
        .iter()
        .find(|m| matches!(&m.target.entity, PhysicsTarget::Definition { definition } if definition == &wall_def.id))
        .expect("mass properties binding on ConcreteWall");
    assert_eq!(mp.material.as_ref(), Some(&mat.id));
}

#[test]
fn a_negative_material_density_adds_a_loss() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #9=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'MatProj',$,$,$,$,$,#9);\n\
        #20=IFCMATERIAL('Concrete',$,'Concrete');\n\
        #21=IFCPROPERTYSINGLEVALUE('MassDensity',$,IFCMASSDENSITYMEASURE(-2400.),$);\n\
        #27=IFCMATERIALPROPERTIES('Pset_MaterialCommon',$,(#21),#20);\n\
        #30=IFCWALL('w1',$,'ConcreteWall',$,$,$,$,$,$);\n\
        #31=IFCRELASSOCIATESMATERIAL('rm1',$,$,$,(#30),#20);\n";
    let (_, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", body));
    let charged = losses
        .iter()
        .filter(|loss| IfcLossCode::MaterialUnsupported.matches(loss))
        .filter(|loss| loss.message.contains("MassDensity"));
    assert_eq!(charged.count(), 1, "{losses:?}");
}
