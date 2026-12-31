// SPDX-License-Identifier: Apache-2.0
//! Wave 2 synthetic integration tests for revolved, swept, surface-model,
//! voided, clipped geometry, extended profiles/curves, properties, materials,
//! and void/fill relationships across IFC2X3, IFC4, and IFC4X3.

use std::f64::consts::PI;
use std::io::Cursor;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::products::ProductDefinition;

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

fn attr_for<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    def: &ProductDefinition,
    name: &str,
) -> Option<&'a AttributeValue> {
    ir.model
        .attributes
        .iter()
        .find(|a| {
            matches!(&a.target.entity, AttributeTarget::ProductDefinition(id) if id == &def.id)
                && a.name == name
        })
        .and_then(|a| a.values.first())
        .and_then(|v| v.as_ref())
}

fn mesh_for_def(ir: &cadmpeg_ir::CadIr, def_name: &str) -> (Vec<[f64; 3]>, Vec<[u32; 3]>) {
    let def = def_named(ir, def_name);
    let tess = ir
        .model
        .tessellations
        .iter()
        .find(|t| {
            matches!(&t.of, cadmpeg_ir::tessellation::Meshed::Definition { definition, .. } if definition == &def.id)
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

#[test]
fn decodes_revolved_area_solid_partial_full_and_hollow() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
        #3=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.017453292519943295),#2);\n\
        #4=IFCCONVERSIONBASEDUNIT(#5,.PLANEANGLEUNIT.,'DEGREE',#3);\n\
        #6=IFCUNITASSIGNMENT((#1,#4));\n\
        #10=IFCPROJECT('p',$,'RevProj',$,$,$,$,$,#6);\n\
        \
        #20=IFCCARTESIANPOINT((100.,0.));\n\
        #21=IFCAXIS2PLACEMENT2D(#20,$);\n\
        #22=IFCRECTANGLEPROFILEDEF(.AREA.,'Rect',#21,20.,40.);\n\
        #23=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #24=IFCDIRECTION((0.,1.,0.));\n\
        #25=IFCAXIS1PLACEMENT(#23,#24);\n\
        \
        #30=IFCREVOLVEDAREASOLID(#22,$,#25,90.);\n\
        #31=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#30));\n\
        #32=IFCPRODUCTDEFINITIONSHAPE($,$,(#31));\n\
        #33=IFCMEMBER('m1',$,'QuarterRev',$,$,$,#32,$);\n\
        \
        #40=IFCREVOLVEDAREASOLID(#22,$,#25,360.);\n\
        #41=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#40));\n\
        #42=IFCPRODUCTDEFINITIONSHAPE($,$,(#41));\n\
        #43=IFCMEMBER('m2',$,'FullRev',$,$,$,#42,$);\n\
        \
        #50=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'RectH',#21,20.,40.,4.,$,$);\n\
        #51=IFCREVOLVEDAREASOLID(#50,$,#25,360.);\n\
        #52=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#51));\n\
        #53=IFCPRODUCTDEFINITIONSHAPE($,$,(#52));\n\
        #54=IFCMEMBER('m3',$,'HollowRev',$,$,$,#53,$);\n\
        \
        #60=IFCREVOLVEDAREASOLID(#22,$,#25,0.);\n\
        #61=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#60));\n\
        #62=IFCPRODUCTDEFINITIONSHAPE($,$,(#61));\n\
        #63=IFCMEMBER('m4',$,'ZeroAngle',$,$,$,#62,$);\n\
        \
        #70=IFCRELAGGREGATES('ra',$,$,$,#10,(#33,#43,#54,#63));\n";

    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4X3_ADD2", "2;1", body));

    // Quarter revolution: Pappus volume = (pi/2) * R_c * area = (pi/2) * 100 * 800
    let (qv, qt) = mesh_for_def(&ir, "QuarterRev");
    let q_vol = signed_volume(&qv, &qt);
    let q_expected = 0.5 * PI * 100.0 * 800.0;
    assert!(
        (q_vol - q_expected).abs() / q_expected < 0.02,
        "quarter vol={q_vol} expected={q_expected}"
    );

    // Full revolution: 2*pi * R_c * area = 2*pi * 100 * 800
    let (fv, ft) = mesh_for_def(&ir, "FullRev");
    let f_vol = signed_volume(&fv, &ft);
    let f_expected = 2.0 * PI * 100.0 * 800.0;
    assert!(
        (f_vol - f_expected).abs() / f_expected < 0.02,
        "full vol={f_vol} expected={f_expected}"
    );

    // Hollow revolution: 2*pi * R_c * (20*40 - 12*32)
    let (hv, ht) = mesh_for_def(&ir, "HollowRev");
    let h_vol = signed_volume(&hv, &ht);
    let h_expected = 2.0 * PI * 100.0 * (800.0 - 384.0);
    assert!(
        (h_vol - h_expected).abs() / h_expected < 0.02,
        "hollow vol={h_vol} expected={h_expected}"
    );

    assert!(losses
        .iter()
        .any(|l| IfcLossCode::GeometryInvalid.matches(l)
            && l.message.contains("IFCREVOLVEDAREASOLID")));
}

#[test]
fn decodes_swept_disk_solid_and_curves() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
        #3=IFCUNITASSIGNMENT((#1,#2));\n\
        #10=IFCPROJECT('p',$,'SweepProj',$,$,$,$,$,#3);\n\
        \
        #20=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #21=IFCCARTESIANPOINT((100.,0.,0.));\n\
        #22=IFCCARTESIANPOINT((200.,0.,0.));\n\
        #23=IFCPOLYLINE((#20,#21,#22));\n\
        #24=IFCSWEPTDISKSOLID(#23,10.,$,$,$);\n\
        #25=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#24));\n\
        #26=IFCPRODUCTDEFINITIONSHAPE($,$,(#25));\n\
        #27=IFCPIPESEGMENT('ps1',$,'SolidPipe',$,$,$,#26,$);\n\
        \
        #30=IFCSWEPTDISKSOLID(#23,10.,6.,0.5,1.5);\n\
        #31=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#30));\n\
        #32=IFCPRODUCTDEFINITIONSHAPE($,$,(#31));\n\
        #33=IFCPIPESEGMENT('ps2',$,'HollowTrimPipe',$,$,$,#32,$);\n\
        \
        #40=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(50.,0.,0.),(100.,50.,0.),(50.,100.,0.)));\n\
        #41=IFCINDEXEDPOLYCURVE(#40,(IFCLINEINDEX((1,2)),IFCARCINDEX((2,3,4))),$);\n\
        #42=IFCSWEPTDISKSOLID(#41,5.,$,$,$);\n\
        #43=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#42));\n\
        #44=IFCPRODUCTDEFINITIONSHAPE($,$,(#43));\n\
        #45=IFCREINFORCINGBAR('rb1',$,'ArcRebar',$,$,$,#44,$);\n\
        \
        #50=IFCDIRECTION((1.,0.,0.));\n\
        #51=IFCVECTOR(#50,1.);\n\
        #52=IFCLINE(#20,#51);\n\
        #53=IFCTRIMMEDCURVE(#52,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(80.)),.T.,.PARAMETER.);\n\
        #54=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.T.,#53);\n\
        #55=IFCCARTESIANPOINT((80.,50.,0.));\n\
        #56=IFCAXIS2PLACEMENT3D(#55,$,$);\n\
        #57=IFCCIRCLE(#56,50.);\n\
        #58=IFCTRIMMEDCURVE(#57,(IFCPARAMETERVALUE(0.)),(IFCPARAMETERVALUE(4.71238898038469)),.F.,.PARAMETER.);\n\
        #59=IFCCOMPOSITECURVESEGMENT(.CONTINUOUS.,.F.,#58);\n\
        #60=IFCCOMPOSITECURVE((#54,#59),.F.);\n\
        #61=IFCSWEPTDISKSOLID(#60,4.,$,$,$);\n\
        #62=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#61));\n\
        #63=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));\n\
        #64=IFCPIPESEGMENT('ps3',$,'CompPipe',$,$,$,#63,$);\n\
        \
        #70=IFCRELAGGREGATES('ra',$,$,$,#10,(#27,#33,#45,#64));\n";

    let (ir, _losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", body));

    let (sv, st) = mesh_for_def(&ir, "SolidPipe");
    let s_vol = signed_volume(&sv, &st);
    let s_expected = PI * 100.0 * 200.0;
    assert!(
        (s_vol - s_expected).abs() / s_expected < 0.02,
        "solid pipe vol={s_vol} expected={s_expected}"
    );

    let (hv, ht) = mesh_for_def(&ir, "HollowTrimPipe");
    let (hmin, hmax) = bbox(&hv);
    assert!((hmin[0] - 50.0).abs() < 1e-3, "trim start X={}", hmin[0]);
    assert!((hmax[0] - 150.0).abs() < 1e-3, "trim end X={}", hmax[0]);
    let h_vol = signed_volume(&hv, &ht);
    let h_expected = PI * (100.0 - 36.0) * 100.0;
    assert!(
        (h_vol - h_expected).abs() / h_expected < 0.03,
        "hollow trim pipe vol={h_vol} expected={h_expected}"
    );

    let (rv, rt) = mesh_for_def(&ir, "ArcRebar");
    assert!(signed_volume(&rv, &rt) > 1_000.0);

    let (cv, ct) = mesh_for_def(&ir, "CompPipe");
    assert!(signed_volume(&cv, &ct) > 1_000.0);
}

#[test]
fn decodes_surface_models_and_faceted_brep_with_voids() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'ShellProj',$,$,$,$,$,#2);\n\
        \
        #100=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #101=IFCCARTESIANPOINT((100.,0.,0.));\n\
        #102=IFCCARTESIANPOINT((100.,100.,0.));\n\
        #103=IFCCARTESIANPOINT((0.,100.,0.));\n\
        #104=IFCCARTESIANPOINT((0.,0.,100.));\n\
        #105=IFCCARTESIANPOINT((100.,0.,100.));\n\
        #106=IFCCARTESIANPOINT((100.,100.,100.));\n\
        #107=IFCCARTESIANPOINT((0.,100.,100.));\n\
        #110=IFCFACE((#120)); #120=IFCFACEOUTERBOUND(#130,.T.); #130=IFCPOLYLOOP((#100,#103,#102,#101));\n\
        #111=IFCFACE((#121)); #121=IFCFACEOUTERBOUND(#131,.T.); #131=IFCPOLYLOOP((#104,#105,#106,#107));\n\
        #112=IFCFACE((#122)); #122=IFCFACEOUTERBOUND(#132,.T.); #132=IFCPOLYLOOP((#100,#101,#105,#104));\n\
        #113=IFCFACE((#123)); #123=IFCFACEOUTERBOUND(#133,.T.); #133=IFCPOLYLOOP((#101,#102,#106,#105));\n\
        #114=IFCFACE((#124)); #124=IFCFACEOUTERBOUND(#134,.T.); #134=IFCPOLYLOOP((#102,#103,#107,#106));\n\
        #115=IFCFACE((#125)); #125=IFCFACEOUTERBOUND(#135,.T.); #135=IFCPOLYLOOP((#103,#100,#104,#107));\n\
        #140=IFCCLOSEDSHELL((#110,#111,#112,#113,#114,#115));\n\
        \
        #200=IFCCARTESIANPOINT((30.,30.,30.));\n\
        #201=IFCCARTESIANPOINT((70.,30.,30.));\n\
        #202=IFCCARTESIANPOINT((70.,70.,30.));\n\
        #203=IFCCARTESIANPOINT((30.,70.,30.));\n\
        #204=IFCCARTESIANPOINT((30.,30.,70.));\n\
        #205=IFCCARTESIANPOINT((70.,30.,70.));\n\
        #206=IFCCARTESIANPOINT((70.,70.,70.));\n\
        #207=IFCCARTESIANPOINT((30.,70.,70.));\n\
        #210=IFCFACE((#220)); #220=IFCFACEOUTERBOUND(#230,.T.); #230=IFCPOLYLOOP((#200,#203,#202,#201));\n\
        #211=IFCFACE((#221)); #221=IFCFACEOUTERBOUND(#231,.T.); #231=IFCPOLYLOOP((#204,#205,#206,#207));\n\
        #212=IFCFACE((#222)); #222=IFCFACEOUTERBOUND(#232,.T.); #232=IFCPOLYLOOP((#200,#201,#205,#204));\n\
        #213=IFCFACE((#223)); #223=IFCFACEOUTERBOUND(#233,.T.); #233=IFCPOLYLOOP((#201,#202,#206,#205));\n\
        #214=IFCFACE((#224)); #224=IFCFACEOUTERBOUND(#234,.T.); #234=IFCPOLYLOOP((#202,#203,#207,#206));\n\
        #215=IFCFACE((#225)); #225=IFCFACEOUTERBOUND(#235,.T.); #235=IFCPOLYLOOP((#203,#200,#204,#207));\n\
        #240=IFCCLOSEDSHELL((#210,#211,#212,#213,#214,#215));\n\
        \
        #300=IFCFACETEDBREPWITHVOIDS(#140,(#240));\n\
        #301=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#300));\n\
        #302=IFCPRODUCTDEFINITIONSHAPE($,$,(#301));\n\
        #303=IFCWALL('w1',$,'VoidedBrep',$,$,$,#302,$);\n\
        \
        #310=IFCOPENSHELL((#110,#111));\n\
        #311=IFCSHELLBASEDSURFACEMODEL((#310));\n\
        #312=IFCSHAPEREPRESENTATION(#9,'Body','SurfaceModel',(#311));\n\
        #313=IFCPRODUCTDEFINITIONSHAPE($,$,(#312));\n\
        #314=IFCSLAB('s1',$,'ShellModel',$,$,$,#313,$);\n\
        \
        #320=IFCCONNECTEDFACESET((#110));\n\
        #321=IFCFACEBASEDSURFACEMODEL((#320));\n\
        #322=IFCSHAPEREPRESENTATION(#9,'Body','SurfaceModel',(#321));\n\
        #323=IFCPRODUCTDEFINITIONSHAPE($,$,(#322));\n\
        #324=IFCPLATE('pl1',$,'FaceModel',$,$,$,#323,$);\n\
        \
        #400=IFCRELAGGREGATES('ra',$,$,$,#10,(#303,#314,#324));\n";

    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", body));
    assert!(
        !losses
            .iter()
            .any(|l| IfcLossCode::GeometryUnsupported.matches(l)),
        "unexpected unsupported loss: {losses:?}"
    );
    let (vv, vt) = mesh_for_def(&ir, "VoidedBrep");
    let vol = signed_volume(&vv, &vt);
    assert!(
        (vol - 936_000.0).abs() < 1.0,
        "expected outer-void = 936000, got {vol}"
    );
    let (_, st) = mesh_for_def(&ir, "ShellModel");
    assert_eq!(st.len(), 4);
    let (_, ft) = mesh_for_def(&ir, "FaceModel");
    assert_eq!(ft.len(), 2);
}

#[test]
fn decodes_all_new_parametric_and_voided_profiles() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'ProfProj',$,$,$,$,$,#2);\n\
        #11=IFCDIRECTION((0.,0.,1.));\n\
        \
        #20=IFCCARTESIANPOINTLIST2D(((0.,0.),(100.,0.),(100.,100.),(0.,100.)));\n\
        #21=IFCINDEXEDPOLYCURVE(#20,(IFCLINEINDEX((1,2,3,4,1))),$);\n\
        #22=IFCCARTESIANPOINTLIST2D(((30.,30.),(70.,30.),(70.,70.),(30.,70.)));\n\
        #23=IFCINDEXEDPOLYCURVE(#22,(IFCLINEINDEX((1,2,3,4,1))),$);\n\
        #24=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,'ArbVoid',#21,(#23));\n\
        #25=IFCEXTRUDEDAREASOLID(#24,$,#11,50.);\n\
        #26=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#25));\n\
        #27=IFCPRODUCTDEFINITIONSHAPE($,$,(#26));\n\
        #28=IFCSLAB('s1',$,'ArbVoidSlab',$,$,$,#27,$);\n\
        \
        #30=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'RH',$,100.,80.,10.,5.,8.);\n\
        #31=IFCEXTRUDEDAREASOLID(#30,$,#11,50.);\n\
        #32=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#31));\n\
        #33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));\n\
        #34=IFCCOLUMN('c1',$,'RectHollowCol',$,$,$,#33,$);\n\
        \
        #40=IFCCIRCLEHOLLOWPROFILEDEF(.AREA.,'CH',$,50.,20.);\n\
        #41=IFCEXTRUDEDAREASOLID(#40,$,#11,100.);\n\
        #42=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#41));\n\
        #43=IFCPRODUCTDEFINITIONSHAPE($,$,(#42));\n\
        #44=IFCCOLUMN('c2',$,'CircHollowCol',$,$,$,#43,$);\n\
        \
        #50=IFCELLIPSEPROFILEDEF(.AREA.,'EL',$,60.,30.);\n\
        #51=IFCEXTRUDEDAREASOLID(#50,$,#11,100.);\n\
        #52=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#51));\n\
        #53=IFCPRODUCTDEFINITIONSHAPE($,$,(#52));\n\
        #54=IFCCOLUMN('c3',$,'EllipseCol',$,$,$,#53,$);\n\
        \
        #60=IFCISHAPEPROFILEDEF(.AREA.,'I',$,100.,200.,10.,20.,$,$,$);\n\
        #61=IFCEXTRUDEDAREASOLID(#60,$,#11,100.);\n\
        #62=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#61));\n\
        #63=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));\n\
        #64=IFCBEAM('b1',$,'IBeam',$,$,$,#63,$);\n\
        \
        #70=IFCLSHAPEPROFILEDEF(.AREA.,'L',$,100.,80.,10.,$,$,$);\n\
        #71=IFCEXTRUDEDAREASOLID(#70,$,#11,100.);\n\
        #72=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#71));\n\
        #73=IFCPRODUCTDEFINITIONSHAPE($,$,(#72));\n\
        #74=IFCMEMBER('m1',$,'LMember',$,$,$,#73,$);\n\
        \
        #80=IFCTSHAPEPROFILEDEF(.AREA.,'T',$,100.,120.,10.,20.,$,$,$,$);\n\
        #81=IFCEXTRUDEDAREASOLID(#80,$,#11,100.);\n\
        #82=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#81));\n\
        #83=IFCPRODUCTDEFINITIONSHAPE($,$,(#82));\n\
        #84=IFCMEMBER('m2',$,'TMember',$,$,$,#83,$);\n\
        \
        #90=IFCUSHAPEPROFILEDEF(.AREA.,'U',$,100.,60.,10.,15.,$,$,$);\n\
        #91=IFCEXTRUDEDAREASOLID(#90,$,#11,100.);\n\
        #92=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#91));\n\
        #93=IFCPRODUCTDEFINITIONSHAPE($,$,(#92));\n\
        #94=IFCMEMBER('m3',$,'UMember',$,$,$,#93,$);\n\
        \
        #100=IFCCSHAPEPROFILEDEF(.AREA.,'C',$,100.,60.,5.,20.,$);\n\
        #101=IFCEXTRUDEDAREASOLID(#100,$,#11,100.);\n\
        #102=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#101));\n\
        #103=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
        #104=IFCMEMBER('m4',$,'CMember',$,$,$,#103,$);\n\
        \
        #110=IFCCARTESIANPOINTLIST2D(((0.,0.),(100.,0.),(50.,50.),(0.,0.)));\n\
        #111=IFCINDEXEDPOLYCURVE(#110,(IFCLINEINDEX((1,2)),IFCARCINDEX((2,3,4))),$);\n\
        #112=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,'Semi',#111);\n\
        #113=IFCEXTRUDEDAREASOLID(#112,$,#11,20.);\n\
        #114=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#113));\n\
        #115=IFCPRODUCTDEFINITIONSHAPE($,$,(#114));\n\
        #116=IFCPLATE('pl1',$,'SemiPlate',$,$,$,#115,$);\n\
        \
        #200=IFCRELAGGREGATES('ra',$,$,$,#10,(#28,#34,#44,#54,#64,#74,#84,#94,#104,#116));\n";

    let (ir, _losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", body));

    // Straight-edged planar and perpendicular circular extrusions now lower to exact B-rep solids.
    for (name, min_faces) in [
        ("ArbVoidSlab", 10usize),
        ("CircHollowCol", 4),
        ("IBeam", 14),
        ("LMember", 8),
        ("TMember", 10),
        ("UMember", 10),
        ("CMember", 14),
    ] {
        let def = def_named(&ir, name);
        assert_eq!(def.bodies.len(), 1, "{name} should emit exact B-rep");
        let b = ir
            .geometry
            .bodies
            .iter()
            .find(|b| b.id == def.bodies[0])
            .expect("body");
        assert_eq!(b.kind, cadmpeg_ir::topology::BodyKind::Solid, "{name}");
        let body_regions: Vec<_> = ir
            .geometry
            .regions
            .iter()
            .filter(|r| r.body == b.id)
            .flat_map(cadmpeg_ir::topology::Region::stated_shells)
            .collect();
        let face_count = ir
            .geometry
            .faces
            .iter()
            .filter(|f| body_regions.contains(&&f.shell))
            .count();
        assert_eq!(face_count, min_faces, "{name} face count");
    }

    // Filleted, elliptical, and arc-segmented profiles remain on tessellation fallback.
    let (v, t) = mesh_for_def(&ir, "RectHollowCol");
    let rh_vol = signed_volume(&v, &t);
    assert!(rh_vol > 100_000.0 && rh_vol < 400_000.0, "rh_vol={rh_vol}");

    let (v, t) = mesh_for_def(&ir, "EllipseCol");
    let el_exp = PI * 60.0 * 30.0 * 100.0;
    assert!((signed_volume(&v, &t) - el_exp).abs() / el_exp < 0.02);

    // Semicircle R=50 extruded 20: 0.5 * pi * 2500 * 20
    let (v, t) = mesh_for_def(&ir, "SemiPlate");
    let semi_exp = 0.5 * PI * 2500.0 * 20.0;
    assert!((signed_volume(&v, &t) - semi_exp).abs() / semi_exp < 0.03);
}

#[test]
fn decodes_boolean_clipping_single_and_chained_half_spaces() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'ClipProj',$,$,$,$,$,#2);\n\
        #11=IFCDIRECTION((0.,0.,1.));\n\
        \
        #20=IFCRECTANGLEPROFILEDEF(.AREA.,'Box',$,100.,100.);\n\
        #21=IFCEXTRUDEDAREASOLID(#20,$,#11,200.);\n\
        \
        #30=IFCCARTESIANPOINT((0.,0.,120.));\n\
        #31=IFCAXIS2PLACEMENT3D(#30,#11,$);\n\
        #32=IFCPLANE(#31);\n\
        #33=IFCHALFSPACESOLID(#32,.F.);\n\
        #34=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#21,#33);\n\
        #35=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#34));\n\
        #36=IFCPRODUCTDEFINITIONSHAPE($,$,(#35));\n\
        #37=IFCWALL('w1',$,'ClipTop',$,$,$,#36,$);\n\
        \
        #40=IFCCARTESIANPOINT((0.,0.,80.));\n\
        #41=IFCAXIS2PLACEMENT3D(#40,#11,$);\n\
        #42=IFCPLANE(#41);\n\
        #43=IFCHALFSPACESOLID(#42,.T.);\n\
        #44=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#34,#43);\n\
        #45=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#44));\n\
        #46=IFCPRODUCTDEFINITIONSHAPE($,$,(#45));\n\
        #47=IFCWALL('w2',$,'ClipBand',$,$,$,#46,$);\n\
        \
        #50=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'Tube',$,100.,100.,20.,$,$);\n\
        #51=IFCEXTRUDEDAREASOLID(#50,$,#11,200.);\n\
        #52=IFCDIRECTION((0.,0.7071067811865475,0.7071067811865475));\n\
        #53=IFCCARTESIANPOINT((0.,0.,100.));\n\
        #54=IFCAXIS2PLACEMENT3D(#53,#52,$);\n\
        #55=IFCPLANE(#54);\n\
        #56=IFCHALFSPACESOLID(#55,.F.);\n\
        #57=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#51,#56);\n\
        #58=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#57));\n\
        #59=IFCPRODUCTDEFINITIONSHAPE($,$,(#58));\n\
        #60=IFCWALL('w3',$,'ClipHollowSlope',$,$,$,#59,$);\n\
        \
        #70=IFCBOOLEANCLIPPINGRESULT(.UNION.,#21,#33);\n\
        #71=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#70));\n\
        #72=IFCPRODUCTDEFINITIONSHAPE($,$,(#71));\n\
        #73=IFCWALL('w4',$,'UnsupportedUnion',$,$,$,#72,$);\n\
        \
        #80=IFCRELAGGREGATES('ra',$,$,$,#10,(#37,#47,#60,#73));\n";

    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", body));

    // ClipTop: z in [0, 120], volume = 100 * 100 * 120 = 1,200,000
    let (v1, t1) = mesh_for_def(&ir, "ClipTop");
    let (mn1, mx1) = bbox(&v1);
    assert!((mn1[2] - 0.0).abs() < 1e-4);
    assert!((mx1[2] - 120.0).abs() < 1e-4);
    let vol1 = signed_volume(&v1, &t1);
    assert!((vol1 - 1_200_000.0).abs() < 10.0, "ClipTop vol={vol1}");

    // ClipBand: z in [80, 120], volume = 100 * 100 * 40 = 400,000
    let (v2, t2) = mesh_for_def(&ir, "ClipBand");
    let (mn2, mx2) = bbox(&v2);
    assert!((mn2[2] - 80.0).abs() < 1e-4);
    assert!((mx2[2] - 120.0).abs() < 1e-4);
    let vol2 = signed_volume(&v2, &t2);
    assert!((vol2 - 400_000.0).abs() < 10.0, "ClipBand vol={vol2}");

    // ClipHollowSlope: diagonal clip of symmetric hollow tube through its center z=100
    // => exact half volume = 0.5 * (100^2 - 60^2) * 200 = 640,000
    let (v3, t3) = mesh_for_def(&ir, "ClipHollowSlope");
    let vol3 = signed_volume(&v3, &t3);
    assert!(
        (vol3 - 640_000.0).abs() / 640_000.0 < 0.01,
        "ClipHollowSlope vol={vol3}"
    );

    assert!(losses.iter().any(|l| {
        IfcLossCode::GeometryUnsupported.matches(l)
            && l.message.contains("IFCBOOLEANCLIPPINGRESULT")
    }));
}

#[test]
fn decodes_extended_properties_unit_overrides_material_profiles_and_void_fill() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
        #2=IFCSIUNIT(*,.TIMEUNIT.,$,.SECOND.);\n\
        #3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #4=IFCMEASUREWITHUNIT(IFCTIMEMEASURE(3600.),#2);\n\
        #5=IFCCONVERSIONBASEDUNIT(#6,.TIMEUNIT.,'HOUR',#4);\n\
        #7=IFCUNITASSIGNMENT((#1,#2));\n\
        #10=IFCPROJECT('p',$,'Wave2Props',$,$,$,$,$,#7);\n\
        \
        #20=IFCPROPERTYSINGLEVALUE('Clearance',$,IFCLENGTHMEASURE(250.),#3);\n\
        #21=IFCPROPERTYENUMERATEDVALUE('Finish',$,(IFCLABEL('Matte'),IFCLABEL('Brushed')),$);\n\
        #22=IFCPROPERTYLISTVALUE('Steps',$,(IFCLENGTHMEASURE(100.),IFCLENGTHMEASURE(200.)),#3);\n\
        #23=IFCPROPERTYBOUNDEDVALUE('TempRange',$,IFCREAL(40.),IFCREAL(10.),$,IFCREAL(22.));\n\
        #24=IFCPROPERTYTABLEVALUE('Curve',$,(IFCLENGTHMEASURE(1000.),IFCLENGTHMEASURE(2000.)),(IFCREAL(5.),IFCREAL(9.)),$,#3,$);\n\
        #25=IFCPROPERTYSINGLEVALUE('Inner',$,IFCTIMEMEASURE(2.),#5);\n\
        #26=IFCCOMPLEXPROPERTY('Sub',$,'Usage',(#25));\n\
        #27=IFCCOMPLEXPROPERTY('Self',$,'Cycle',(#27));\n\
        #28=IFCPROPERTYSET('ps1',$,'Pset_Extended',$,(#20,#21,#22,#23,#24,#26,#27));\n\
        \
        #29=IFCQUANTITYTIME('InstallTime',$,#5,1.5,$);\n\
        #30=IFCELEMENTQUANTITY('q1',$,'Qto_Time',$,$,(#29));\n\
        \
        #40=IFCMATERIAL('Steel',$,'Metal');\n\
        #41=IFCISHAPEPROFILEDEF(.AREA.,'IPE200',$,100.,200.,5.6,8.5,$,$,$);\n\
        #42=IFCMATERIALPROFILE('Main',$,#40,#41,$,'Structural');\n\
        #43=IFCMATERIALPROFILESET('BeamSet',$,(#42),$);\n\
        #44=IFCMATERIALPROFILESETUSAGE(#43,5,$);\n\
        \
        #50=IFCWALL('w1',$,'HostWall',$,$,$,$,$);\n\
        #51=IFCOPENINGELEMENT('o1',$,'DoorOpening',$,$,$,$,$);\n\
        #52=IFCDOOR('d1',$,'EntryDoor',$,$,$,$,$);\n\
        \
        #60=IFCRELDEFINESBYPROPERTIES('rp1',$,$,$,(#50),#28);\n\
        #61=IFCRELDEFINESBYPROPERTIES('rp2',$,$,$,(#50),#30);\n\
        #62=IFCRELASSOCIATESMATERIAL('rm1',$,$,$,(#50),#44);\n\
        #63=IFCRELVOIDSELEMENT('rv1',$,$,$,#50,#51);\n\
        #64=IFCRELFILLSELEMENT('rf1',$,$,$,#51,#52);\n\
        #65=IFCRELAGGREGATES('ra',$,$,$,#10,(#50,#51,#52));\n";

    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let (ir, _losses) = decode_checked(&synthetic_ifc(schema, "2;1", body));
        let wall = def_named(&ir, "HostWall");
        let opening = def_named(&ir, "DoorOpening");
        let door = def_named(&ir, "EntryDoor");

        // Per-property MILLIMETRE unit override keeps 250 mm (not 250,000 mm).
        match attr_for(&ir, wall, "Pset_Extended.Clearance") {
            Some(AttributeValue::Quantity { value, quantity }) => {
                assert_eq!(*quantity, Quantity::LENGTH, "{schema}");
                assert!((value.get() - 250.0).abs() < 1e-6, "{schema}");
            }
            other => panic!("{schema}: unexpected Clearance: {other:?}"),
        }
        assert_eq!(
            attr_for(&ir, wall, "Pset_Extended.Finish"),
            Some(&AttributeValue::String("Matte, Brushed".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, wall, "Pset_Extended.Steps"),
            Some(&AttributeValue::String("100, 200".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, wall, "Pset_Extended.TempRange.LowerBound"),
            AttributeValue::float(10.0).as_ref()
        );
        assert_eq!(
            attr_for(&ir, wall, "Pset_Extended.TempRange.UpperBound"),
            AttributeValue::float(40.0).as_ref()
        );
        assert_eq!(
            attr_for(&ir, wall, "Pset_Extended.TempRange.SetPoint"),
            AttributeValue::float(22.0).as_ref()
        );
        assert_eq!(
            attr_for(&ir, wall, "Pset_Extended.Curve"),
            Some(&AttributeValue::String("1000=5; 2000=9".to_owned()))
        );
        // Complex property flattened with HOUR -> 7200 s.
        match attr_for(&ir, wall, "Pset_Extended.Sub.Inner") {
            Some(AttributeValue::Quantity { value, quantity }) => {
                assert_eq!(*quantity, Quantity::of(0, 0, 0, 1));
                assert!((value.get() - 7_200.0).abs() < 1e-6);
            }
            other => panic!("{schema}: unexpected Sub.Inner: {other:?}"),
        }
        // IFCQUANTITYTIME with HOUR -> 5400 s.
        match attr_for(&ir, wall, "Qto_Time.InstallTime") {
            Some(AttributeValue::Quantity { value, quantity }) => {
                assert_eq!(*quantity, Quantity::of(0, 0, 0, 1));
                assert!((value.get() - 5_400.0).abs() < 1e-6);
            }
            other => panic!("{schema}: unexpected InstallTime: {other:?}"),
        }
        assert_eq!(
            attr_for(&ir, wall, "ifc.material"),
            Some(&AttributeValue::String("BeamSet".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, wall, "ifc.material.profiles"),
            Some(&AttributeValue::String("Main=Steel (IPE200)".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, wall, "ifc.voided_by"),
            Some(&AttributeValue::String("#51".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, opening, "ifc.voids_element"),
            Some(&AttributeValue::String("#50".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, opening, "ifc.filled_by"),
            Some(&AttributeValue::String("#52".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, door, "ifc.fills_opening"),
            Some(&AttributeValue::String("#51".to_owned()))
        );
    }
}

#[test]
fn a_self_crossing_polygonal_face_keeps_its_triangles_and_is_reported() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'BowProj',$,$,$,$,$,#2);\n\
        #20=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(4.,4.,0.),(4.,0.,0.),(0.,2.,0.)));\n\
        #21=IFCINDEXEDPOLYGONALFACE((1,2,3,4));\n\
        #22=IFCPOLYGONALFACESET(#20,.F.,(#21),$);\n\
        #23=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#22));\n\
        #24=IFCPRODUCTDEFINITIONSHAPE($,$,(#23));\n\
        #25=IFCWALL('w1',$,'Bow',$,$,$,#24,$);\n\
    ";
    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", body));
    assert_eq!(ir.model.tessellations.len(), 1);
    assert!(losses
        .iter()
        .any(|loss| loss.message == "1 polygon(s) have triangles outside their outline"));
}

/// A square of side 20 with two holes, clipped from below at `z = 1`. From
/// the first hole, the nearest corner of the square lies behind the second.
fn decode_hidden_corner_slab() -> cadmpeg_ir::CadIr {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'HoledProj',$,$,$,$,$,#2);\n\
        #11=IFCDIRECTION((0.,0.,1.));\n\
        #20=IFCCARTESIANPOINTLIST2D(((0.,0.),(20.,0.),(20.,20.),(0.,20.)));\n\
        #21=IFCINDEXEDPOLYCURVE(#20,(IFCLINEINDEX((1,2,3,4,1))),$);\n\
        #22=IFCCARTESIANPOINTLIST2D(((6.,6.),(8.,6.),(8.,8.),(6.,8.)));\n\
        #23=IFCINDEXEDPOLYCURVE(#22,(IFCLINEINDEX((1,2,3,4,1))),$);\n\
        #24=IFCCARTESIANPOINTLIST2D(((2.,1.),(5.,1.),(5.,4.),(2.,4.)));\n\
        #25=IFCINDEXEDPOLYCURVE(#24,(IFCLINEINDEX((1,2,3,4,1))),$);\n\
        #26=IFCARBITRARYPROFILEDEFWITHVOIDS(.AREA.,'Holed',#21,(#23,#25));\n\
        #27=IFCEXTRUDEDAREASOLID(#26,$,#11,100.);\n\
        #31=IFCEXTRUDEDAREASOLIDTAPERED(#26,$,#11,100.,#26);\n\
        #28=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#31));\n\
        #29=IFCPRODUCTDEFINITIONSHAPE($,$,(#28));\n\
        #30=IFCSLAB('s1',$,'Swept',$,$,$,#29,$);\n\
        #40=IFCCARTESIANPOINT((0.,0.,1.));\n\
        #41=IFCAXIS2PLACEMENT3D(#40,#11,$);\n\
        #42=IFCPLANE(#41);\n\
        #43=IFCHALFSPACESOLID(#42,.T.);\n\
        #44=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#27,#43);\n\
        #45=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#44));\n\
        #46=IFCPRODUCTDEFINITIONSHAPE($,$,(#45));\n\
        #47=IFCSLAB('s2',$,'Clipped',$,$,$,#46,$);\n\
        #80=IFCRELAGGREGATES('ra',$,$,$,#10,(#30,#47));\n";
    decode_checked(&synthetic_ifc("IFC4", "2;1", body)).0
}

/// The summed area of the triangles of `def_name` that lie in the plane
/// `z = height`, each counted whole whichever way it turns.
fn area_at_height(ir: &cadmpeg_ir::CadIr, def_name: &str, height: f64) -> f64 {
    let (vertices, triangles) = mesh_for_def(ir, def_name);
    triangles
        .iter()
        .map(|corners| corners.map(|at| vertices[usize::try_from(at).expect("vertex index")]))
        .filter(|corners| corners.iter().all(|p| (p[2] - height).abs() < 1e-6))
        .map(|[a, b, c]| {
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])).abs() / 2.0
        })
        .sum()
}

#[test]
fn a_swept_cap_with_a_corner_hidden_behind_a_hole_covers_only_the_material() {
    let area = area_at_height(&decode_hidden_corner_slab(), "Swept", 0.0);
    assert!((area - 387.0).abs() < 1e-6, "area={area}");
}

#[test]
fn a_clipped_face_with_a_corner_hidden_behind_a_hole_covers_only_the_material() {
    let area = area_at_height(&decode_hidden_corner_slab(), "Clipped", 1.0);
    assert!((area - 387.0).abs() < 1e-6, "area={area}");
}
