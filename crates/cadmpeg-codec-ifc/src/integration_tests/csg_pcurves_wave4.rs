// SPDX-License-Identifier: Apache-2.0
//! Wave 4 synthetic integration tests for `IFCCSGSOLID` / `IFCCSGPRIMITIVE3D`
//! exact analytic B-reps, `IFCBOOLEANRESULT` (`DIFFERENCE`, `INTERSECTION`,
//! `UNION`) trees, procedural & explicit `Pcurve` emission on `IFCADVANCEDBREP`,
//! and IFC4 `IFCEXTRUDEDAREASOLIDTAPERED` / `IFCREVOLVEDAREASOLIDTAPERED`.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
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

fn mm_unit_header() -> &'static str {
    "#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
     #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
     #3=IFCUNITASSIGNMENT((#1,#2));\n\
     #10=IFCPROJECT('p',$,'Wave4Proj',$,$,$,$,$,#3);\n"
}

fn m_deg_unit_header() -> &'static str {
    "#1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
     #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
     #3=IFCDIMENSIONALEXPONENTS(0,0,0,0,0,0,0);\n\
     #4=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.017453292519943295),#2);\n\
     #5=IFCCONVERSIONBASEDUNIT(#3,.PLANEANGLEUNIT.,'DEGREE',#4);\n\
     #6=IFCUNITASSIGNMENT((#1,#5));\n\
     #10=IFCPROJECT('p',$,'Wave4MetreDeg',$,$,$,$,$,#6);\n"
}

#[test]
fn decodes_all_five_csg_primitives_as_exact_analytic_breps_with_transforms_and_styles() {
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((100.,200.,300.));\n\
        #21=IFCDIRECTION((0.,0.,1.));\n\
        #22=IFCDIRECTION((1.,0.,0.));\n\
        #23=IFCAXIS2PLACEMENT3D(#20,#21,#22);\n\
        \
        #30=IFCBLOCK(#23,50.,60.,70.);\n\
        #31=IFCCSGSOLID(#30);\n\
        #32=IFCCOLOURRGB('Red',1.,0.,0.);\n\
        #33=IFCSURFACESTYLERENDERING(#32,0.,$,$,$,$,$,$,.NOTDEFINED.);\n\
        #34=IFCSURFACESTYLE('RedStyle',.BOTH.,(#33));\n\
        #35=IFCSTYLEDITEM(#31,(#34),'StyledBlock');\n\
        #36=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#31));\n\
        #37=IFCPRODUCTDEFINITIONSHAPE($,$,(#36));\n\
        #38=IFCBUILDINGELEMENTPROXY('b1',$,'CsgBlock',$,$,$,#37,$,$);\n\
        \
        #40=IFCRECTANGULARPYRAMID(#23,40.,40.,80.);\n\
        #41=IFCCSGSOLID(#40);\n\
        #42=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#41));\n\
        #43=IFCPRODUCTDEFINITIONSHAPE($,$,(#42));\n\
        #44=IFCBUILDINGELEMENTPROXY('p1',$,'CsgPyramid',$,$,$,#43,$,$);\n\
        \
        #50=IFCRIGHTCIRCULARCYLINDER(#23,90.,25.);\n\
        #51=IFCCSGSOLID(#50);\n\
        #52=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#51));\n\
        #53=IFCPRODUCTDEFINITIONSHAPE($,$,(#52));\n\
        #54=IFCBUILDINGELEMENTPROXY('c1',$,'CsgCylinder',$,$,$,#53,$,$);\n\
        \
        #60=IFCRIGHTCIRCULARCONE(#23,60.,20.);\n\
        #61=IFCCSGSOLID(#60);\n\
        #62=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#61));\n\
        #63=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));\n\
        #64=IFCBUILDINGELEMENTPROXY('n1',$,'CsgCone',$,$,$,#63,$,$);\n\
        \
        #70=IFCSPHERE(#23,30.);\n\
        #71=IFCCSGSOLID(#70);\n\
        #72=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#71));\n\
        #73=IFCPRODUCTDEFINITIONSHAPE($,$,(#72));\n\
        #74=IFCBUILDINGELEMENTPROXY('s1',$,'CsgSphere',$,$,$,#73,$,$);\n\
        \
        #80=IFCREPRESENTATIONMAP(#23,#36);\n\
        #81=IFCCARTESIANPOINT((500.,0.,0.));\n\
        #82=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#81,1.,$);\n\
        #83=IFCMAPPEDITEM(#80,#82);\n\
        #84=IFCSHAPEREPRESENTATION(#9,'Body','MappedRepresentation',(#83));\n\
        #85=IFCPRODUCTDEFINITIONSHAPE($,$,(#84));\n\
        #86=IFCBUILDINGELEMENTPROXY('m1',$,'MappedBlock',$,$,$,#85,$,$);\n",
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

    for name in [
        "CsgBlock",
        "CsgPyramid",
        "CsgCylinder",
        "CsgCone",
        "CsgSphere",
    ] {
        let def = def_named(&ir, name);
        assert_eq!(
            def.bodies.len(),
            1,
            "{name} should emit 1 exact B-rep body; all bodies: {:?}, def={def:?}, losses={losses:?}",
            ir.geometry.bodies.iter().map(|b| &b.id).collect::<Vec<_>>()
        );
        let b = ir
            .geometry
            .bodies
            .iter()
            .find(|b| b.id == def.bodies[0])
            .expect("body");
        assert_eq!(b.kind, BodyKind::Solid, "{name} must be Solid");
    }

    // Verify all 5 surface types appear and pcurves were generated.
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(_))
    )));
    assert!(ir.geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
    )));
    assert!(!ir.geometry.pcurves.is_empty());

    // Styled block has an AppearanceBinding targeting its B-rep body.
    let block_def = def_named(&ir, "CsgBlock");
    assert!(ir.model.appearance_bindings.iter().any(|ab| matches!(
        &ab.target.entity,
        cadmpeg_ir::appearance::AppearanceTarget::Body(bid) if bid == &block_def.bodies[0]
    )));

    // Mapped block places a reusable occurrence referencing the map definition.
    let mapped_def = def_named(&ir, "MappedBlock");
    assert!(!mapped_def.occurrences.is_empty());
}

#[test]
fn scales_csg_primitives_in_metre_units() {
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((1.,2.,3.));\n\
        #21=IFCAXIS2PLACEMENT3D(#20,$,$);\n\
        #22=IFCBLOCK(#21,0.5,0.4,0.3);\n\
        #23=IFCCSGSOLID(#22);\n\
        #24=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#23));\n\
        #25=IFCPRODUCTDEFINITIONSHAPE($,$,(#24));\n\
        #26=IFCBUILDINGELEMENTPROXY('bm1',$,'MetreBlock',$,$,$,#25,$,$);\n",
        m_deg_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);
    assert!(losses
        .iter()
        .all(|l| !IfcLossCode::GeometryInvalid.matches(l)));
    let max_x = ir
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().x)
        .fold(f64::NEG_INFINITY, f64::max);
    let min_x = ir
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().x)
        .fold(f64::INFINITY, f64::min);
    assert!((min_x - 1000.0).abs() < 1e-3, "min_x={min_x}");
    assert!((max_x - 1500.0).abs() < 1e-3, "max_x={max_x}");
}

#[test]
fn evaluates_boolean_result_difference_intersection_union_and_unsupported() {
    let body = format!(
        "{}\
        #20=IFCAXIS2PLACEMENT3D($,$,$);\n\
        #21=IFCBLOCK(#20,100.,100.,100.);\n\
        #22=IFCCARTESIANPOINT((50.,0.,0.));\n\
        #23=IFCAXIS2PLACEMENT3D(#22,$,$);\n\
        #24=IFCBLOCK(#23,100.,100.,100.);\n\
        #25=IFCCARTESIANPOINT((300.,0.,0.));\n\
        #26=IFCAXIS2PLACEMENT3D(#25,$,$);\n\
        #27=IFCBLOCK(#26,50.,50.,50.);\n\
        \
        #30=IFCBOOLEANRESULT(.INTERSECTION.,#21,#24);\n\
        #31=IFCCSGSOLID(#30);\n\
        #32=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#31));\n\
        #33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));\n\
        #34=IFCBUILDINGELEMENTPROXY('i1',$,'BoolIntersect',$,$,$,#33,$,$);\n\
        \
        #40=IFCBOOLEANRESULT(.DIFFERENCE.,#21,#24);\n\
        #41=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#40));\n\
        #42=IFCPRODUCTDEFINITIONSHAPE($,$,(#41));\n\
        #43=IFCBUILDINGELEMENTPROXY('d1',$,'BoolDiff',$,$,$,#42,$,$);\n\
        \
        #50=IFCBOOLEANRESULT(.UNION.,#21,#24);\n\
        #51=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#50));\n\
        #52=IFCPRODUCTDEFINITIONSHAPE($,$,(#51));\n\
        #53=IFCBUILDINGELEMENTPROXY('u1',$,'BoolUnionOverlap',$,$,$,#52,$,$);\n\
        \
        #60=IFCBOOLEANRESULT(.UNION.,#21,#27);\n\
        #61=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#60));\n\
        #62=IFCPRODUCTDEFINITIONSHAPE($,$,(#61));\n\
        #63=IFCBUILDINGELEMENTPROXY('u2',$,'BoolUnionDisjoint',$,$,$,#62,$,$);\n\
        \
        #70=IFCDIRECTION((0.,0.,1.));\n\
        #71=IFCCARTESIANPOINT((0.,0.,40.));\n\
        #72=IFCAXIS2PLACEMENT3D(#71,#70,$);\n\
        #73=IFCPLANE(#72);\n\
        #74=IFCHALFSPACESOLID(#73,.F.);\n\
        #75=IFCBOOLEANRESULT(.INTERSECTION.,#21,#74);\n\
        #76=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#75));\n\
        #77=IFCPRODUCTDEFINITIONSHAPE($,$,(#76));\n\
        #78=IFCBUILDINGELEMENTPROXY('h1',$,'BoolHalfSpaceIntersect',$,$,$,#77,$,$);\n\
        \
        #80=IFCCYLINDRICALSURFACE(#20,50.);\n\
        #81=IFCHALFSPACESOLID(#80,.F.);\n\
        #82=IFCBOOLEANRESULT(.INTERSECTION.,#21,#81);\n\
        #83=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#82));\n\
        #84=IFCPRODUCTDEFINITIONSHAPE($,$,(#83));\n\
        #85=IFCBUILDINGELEMENTPROXY('bad1',$,'CurvedHalfSpace',$,$,$,#84,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);

    let (iv, it) = mesh_for_def(&ir, "BoolIntersect");
    assert!((signed_volume(&iv, &it).abs() - 500_000.0).abs() < 1.0);

    let (dv, dt) = mesh_for_def(&ir, "BoolDiff");
    assert!((signed_volume(&dv, &dt).abs() - 500_000.0).abs() < 1.0);

    let (uv, ut) = mesh_for_def(&ir, "BoolUnionOverlap");
    assert!((signed_volume(&uv, &ut).abs() - 1_500_000.0).abs() < 1.0);

    let (ujv, ujt) = mesh_for_def(&ir, "BoolUnionDisjoint");
    assert!((signed_volume(&ujv, &ujt).abs() - 1_125_000.0).abs() < 1.0);

    // AgreementFlag .F. means normal +Z points INTO material (z >= 40), so height is 60.
    let (hv, ht) = mesh_for_def(&ir, "BoolHalfSpaceIntersect");
    assert!((signed_volume(&hv, &ht).abs() - 600_000.0).abs() < 1.0);

    assert!(losses
        .iter()
        .any(|l| IfcLossCode::GeometryUnsupported.matches(l)));
}

#[test]
fn emits_verified_pcurves_on_curved_and_nurbs_advanced_brep_faces() {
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
        #59=IFCCOLUMN('cylp',$,'CylWithPcurves',$,$,$,#58,$,$);\n\
        \
        #100=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #101=IFCCARTESIANPOINT((50.,0.,0.));\n\
        #102=IFCCARTESIANPOINT((50.,50.,20.));\n\
        #103=IFCCARTESIANPOINT((0.,50.,0.));\n\
        #104=IFCBSPLINESURFACEWITHKNOTS(1,1,((#100,#101),(#103,#102)),.UNSPECIFIED.,.F.,.F.,.F.,(2,2),(2,2),(0.,1.),(0.,1.),.UNSPECIFIED.);\n\
        #105=IFCVERTEXPOINT(#100);\n\
        #106=IFCVERTEXPOINT(#101);\n\
        #107=IFCBSPLINECURVEWITHKNOTS(1,(#100,#101),.POLYLINE_FORM.,.F.,.F.,(2,2),(0.,1.),.UNSPECIFIED.);\n\
        #108=IFCEDGECURVE(#105,#106,#107,.T.);\n\
        #109=IFCORIENTEDEDGE(*,*,#108,.T.);\n\
        #110=IFCEDGELOOP((#109));\n\
        #111=IFCFACEOUTERBOUND(#110,.T.);\n\
        #112=IFCADVANCEDFACE((#111),#104,.T.);\n\
        #113=IFCCLOSEDSHELL((#112));\n\
        #114=IFCADVANCEDBREP(#113);\n\
        #115=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#114));\n\
        #116=IFCPRODUCTDEFINITIONSHAPE($,$,(#115));\n\
        #117=IFCBUILDINGELEMENTPROXY('nrp',$,'NurbsWithPcurve',$,$,$,#116,$,$);\n",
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
    // Cylinder has 4 coedges on side + 1 on bottom + 1 on top = 6 pcurves; NURBS edge adds 1 = 7.
    assert!(
        ir.geometry.pcurves.len() >= 7,
        "expected >= 7 pcurves, got {}",
        ir.geometry.pcurves.len()
    );
    let ring_coedges_with_pcurves = ir
        .geometry
        .coedges
        .iter()
        .filter(|c| !c.pcurves.is_empty())
        .count();
    assert!(ring_coedges_with_pcurves >= 7);
    assert!(ir
        .geometry
        .loops
        .iter()
        .all(|l| matches!(l.boundary, LoopBoundary::Ring(_))));
}

#[test]
fn decodes_tapered_extruded_and_revolved_area_solids_and_reports_mismatch() {
    let body = format!(
        "{}\
        #20=IFCRECTANGLEPROFILEDEF(.AREA.,'BaseRect',$,100.,100.);\n\
        #21=IFCRECTANGLEPROFILEDEF(.AREA.,'TopRect',$,50.,50.);\n\
        #22=IFCDIRECTION((0.,0.,1.));\n\
        #23=IFCEXTRUDEDAREASOLIDTAPERED(#20,$,#22,120.,#21);\n\
        #24=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#23));\n\
        #25=IFCPRODUCTDEFINITIONSHAPE($,$,(#24));\n\
        #26=IFCCOLUMN('te1',$,'TaperedRect',$,$,$,#25,$,$);\n\
        \
        #30=IFCCARTESIANPOINT((60.,0.));\n\
        #31=IFCAXIS2PLACEMENT2D(#30,$);\n\
        #32=IFCCIRCLEPROFILEDEF(.AREA.,'StartDisk',#31,15.);\n\
        #33=IFCCARTESIANPOINT((90.,0.));\n\
        #34=IFCAXIS2PLACEMENT2D(#33,$);\n\
        #35=IFCCIRCLEPROFILEDEF(.AREA.,'EndDisk',#34,8.);\n\
        #36=IFCDIRECTION((0.,1.,0.));\n\
        #37=IFCAXIS1PLACEMENT($,#36);\n\
        #38=IFCREVOLVEDAREASOLIDTAPERED(#32,$,#37,1.5707963267948966,#35);\n\
        #39=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#38));\n\
        #40=IFCPRODUCTDEFINITIONSHAPE($,$,(#39));\n\
        #41=IFCMEMBER('tr1',$,'TaperedRevolve',$,$,$,#40,$,$);\n\
        \
        #50=IFCCIRCLEPROFILEDEF(.AREA.,'Circle32',$,25.);\n\
        #51=IFCEXTRUDEDAREASOLIDTAPERED(#20,$,#22,100.,#50);\n\
        #52=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#51));\n\
        #53=IFCPRODUCTDEFINITIONSHAPE($,$,(#52));\n\
        #54=IFCBUILDINGELEMENTPROXY('tm1',$,'MismatchTaper',$,$,$,#53,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);

    // Frustum volume = h/3 * (A1 + A2 + sqrt(A1*A2)) = 40 * (10000 + 2500 + 5000) = 700_000.
    let (ev, et) = mesh_for_def(&ir, "TaperedRect");
    let frustum_vol = signed_volume(&ev, &et).abs();
    assert!(
        (frustum_vol - 700_000.0).abs() < 1.0,
        "frustum_vol={frustum_vol}"
    );

    let (rv, rt) = mesh_for_def(&ir, "TaperedRevolve");
    assert!(signed_volume(&rv, &rt).abs() > 10_000.0);

    assert!(losses
        .iter()
        .any(|l| IfcLossCode::GeometryUnsupported.matches(l)));
}

#[test]
fn emits_pcurves_for_cone_sphere_torus_and_explicit_ifcpcurve() {
    // Explicit IFCSURFACECURVE with IFCPCURVE on a cylindrical ruling, plus
    // parallel circular edges on cone, sphere, and torus surfaces.
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #21=IFCDIRECTION((0.,0.,1.));\n\
        #22=IFCDIRECTION((1.,0.,0.));\n\
        #23=IFCAXIS2PLACEMENT3D(#20,#21,#22);\n\
        #24=IFCCYLINDRICALSURFACE(#23,50.);\n\
        #25=IFCCARTESIANPOINT((50.,0.,0.));\n\
        #26=IFCCARTESIANPOINT((50.,0.,100.));\n\
        #27=IFCVERTEXPOINT(#25);\n\
        #28=IFCVERTEXPOINT(#26);\n\
        #29=IFCVECTOR(#21,100.);\n\
        #30=IFCLINE(#25,#29);\n\
        #31=IFCCARTESIANPOINT((0.,0.));\n\
        #32=IFCDIRECTION((0.,1.));\n\
        #33=IFCVECTOR(#32,1.);\n\
        #34=IFCLINE(#31,#33);\n\
        #35=IFCPCURVE(#24,#34);\n\
        #36=IFCSURFACECURVE(#30,(#35),.CURVE_3D.);\n\
        #37=IFCEDGECURVE(#27,#28,#36,.T.);\n\
        #38=IFCORIENTEDEDGE(*,*,#37,.T.);\n\
        #39=IFCEDGELOOP((#38));\n\
        #40=IFCFACEOUTERBOUND(#39,.T.);\n\
        #41=IFCADVANCEDFACE((#40),#24,.T.);\n\
        \
        #50=IFCCONICALSURFACE(#23,40.,-0.3);\n\
        #51=IFCCIRCLE(#23,40.);\n\
        #52=IFCCARTESIANPOINT((40.,0.,0.));\n\
        #53=IFCVERTEXPOINT(#52);\n\
        #54=IFCEDGECURVE(#53,#53,#51,.T.);\n\
        #55=IFCORIENTEDEDGE(*,*,#54,.T.);\n\
        #56=IFCEDGELOOP((#55));\n\
        #57=IFCFACEOUTERBOUND(#56,.T.);\n\
        #58=IFCADVANCEDFACE((#57),#50,.T.);\n\
        \
        #60=IFCSPHERICALSURFACE(#23,40.);\n\
        #61=IFCADVANCEDFACE((#57),#60,.T.);\n\
        \
        #70=IFCTOROIDALSURFACE(#23,30.,10.);\n\
        #71=IFCADVANCEDFACE((#57),#70,.T.);\n\
        \
        #80=IFCCLOSEDSHELL((#41,#58,#61,#71));\n\
        #81=IFCADVANCEDBREP(#80);\n\
        #82=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#81));\n\
        #83=IFCPRODUCTDEFINITIONSHAPE($,$,(#82));\n\
        #84=IFCBUILDINGELEMENTPROXY('ap1',$,'AnalyticPcurves',$,$,$,#83,$,$);\n",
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
    assert_eq!(ir.geometry.pcurves.len(), 4);
    assert!(ir.geometry.coedges.iter().all(|c| c.pcurves.len() == 1));
}

#[test]
fn decodes_nested_boolean_and_hollow_tapered_extrusion() {
    let body = format!(
        "{}\
        #20=IFCAXIS2PLACEMENT3D($,$,$);\n\
        #21=IFCBLOCK(#20,100.,100.,100.);\n\
        #22=IFCCARTESIANPOINT((20.,20.,0.));\n\
        #23=IFCAXIS2PLACEMENT3D(#22,$,$);\n\
        #24=IFCBLOCK(#23,60.,60.,100.);\n\
        #25=IFCDIRECTION((0.,0.,1.));\n\
        #26=IFCCARTESIANPOINT((0.,0.,50.));\n\
        #27=IFCAXIS2PLACEMENT3D(#26,#25,$);\n\
        #28=IFCPLANE(#27);\n\
        #29=IFCHALFSPACESOLID(#28,.F.);\n\
        #30=IFCBOOLEANRESULT(.DIFFERENCE.,#21,#24);\n\
        #31=IFCBOOLEANRESULT(.DIFFERENCE.,#30,#29);\n\
        #32=IFCCSGSOLID(#31);\n\
        #33=IFCSHAPEREPRESENTATION(#9,'Body','CSG',(#32));\n\
        #34=IFCPRODUCTDEFINITIONSHAPE($,$,(#33));\n\
        #35=IFCBUILDINGELEMENTPROXY('nb1',$,'NestedBool',$,$,$,#34,$,$);\n\
        \
        #40=IFCCARTESIANPOINT((0.,0.));\n\
        #41=IFCAXIS2PLACEMENT2D(#40,$);\n\
        #42=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'HollowStart',#41,100.,100.,10.,$,$);\n\
        #43=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'HollowEnd',#41,60.,60.,6.,$,$);\n\
        #44=IFCEXTRUDEDAREASOLIDTAPERED(#42,$,#25,100.,#43);\n\
        #45=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#44));\n\
        #46=IFCPRODUCTDEFINITIONSHAPE($,$,(#45));\n\
        #47=IFCCOLUMN('ht1',$,'HollowTaper',$,$,$,#46,$,$);\n",
        mm_unit_header()
    );
    let bytes = synthetic_ifc("IFC4", "2;1", &body);
    let (ir, losses) = decode_checked(&bytes);
    assert!(
        losses
            .iter()
            .all(|l| !IfcLossCode::GeometryInvalid.matches(l)),
        "unexpected invalid losses: {losses:?}"
    );
    // (100*100 - 60*60) * 50 = 6400 * 50 = 320_000 (wait: DIFFERENCE of #30 by #29(.F.) keeps z >= 50 -> 320_000).
    let (nv, nt) = mesh_for_def(&ir, "NestedBool");
    let nvol = signed_volume(&nv, &nt).abs();
    assert!((nvol - 320_000.0).abs() < 1.0, "nvol={nvol}");

    let (hv, ht) = mesh_for_def(&ir, "HollowTaper");
    let hvol = signed_volume(&hv, &ht).abs();
    assert!(hvol > 100_000.0, "hvol={hvol}");
}
