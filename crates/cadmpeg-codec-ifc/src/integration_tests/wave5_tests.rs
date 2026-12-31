// SPDX-License-Identifier: Apache-2.0
//! Wave 5 synthetic integration tests covering:
//! - exact analytic B-rep emission for planar polygonal and circular/hollow
//!   `IFCEXTRUDEDAREASOLID` items (`IF-5399A`),
//! - `IFCRELVOIDSELEMENT` geometric opening subtraction (`IFCOPENINGELEMENT`),
//! - `IFCGEOMETRICCURVESET` / `IFCGEOMETRICSET` wireframes & point clouds,
//! - `IFCGRID` / `IFCGRIDAXIS` labeled wire bodies + `"IFCGRID"` layer,
//! - `IFCANNOTATION` (`IFCTEXTLITERAL` / `IFCTEXTLITERALWITHEXTENT`) -> `PmiAnnotation`,
//! - `IFCPRESENTATIONLAYERASSIGNMENT` / `IFCPRESENTATIONLAYERWITHSTYLE` -> `PresentationLayer`.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::topology::BodyKind;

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

fn mm_header() -> &'static str {
    "#1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
     #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
     #3=IFCUNITASSIGNMENT((#1,#2));\n\
     #10=IFCPROJECT('p',$,'Wave5Proj',$,$,$,$,$,#3);\n"
}

#[test]
fn emits_exact_analytic_breps_for_planar_and_circular_extrusions() {
    let body = format!(
        "{}\
        #11=IFCDIRECTION((0.,0.,1.));\n\
        #20=IFCRECTANGLEPROFILEDEF(.AREA.,'Rect',$,200.,100.);\n\
        #21=IFCEXTRUDEDAREASOLID(#20,$,#11,300.);\n\
        #22=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#21));\n\
        #23=IFCPRODUCTDEFINITIONSHAPE($,$,(#22));\n\
        #24=IFCBEAM('b1',$,'ExactRect',$,$,$,#23,$);\n\
        \
        #30=IFCRECTANGLEHOLLOWPROFILEDEF(.AREA.,'RH',$,200.,100.,20.,$,$);\n\
        #31=IFCEXTRUDEDAREASOLID(#30,$,#11,300.);\n\
        #32=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#31));\n\
        #33=IFCPRODUCTDEFINITIONSHAPE($,$,(#32));\n\
        #34=IFCCOLUMN('c1',$,'ExactHollowRect',$,$,$,#33,$);\n\
        \
        #40=IFCISHAPEPROFILEDEF(.AREA.,'I',$,100.,200.,10.,20.,$,$,$);\n\
        #41=IFCEXTRUDEDAREASOLID(#40,$,#11,400.);\n\
        #42=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#41));\n\
        #43=IFCPRODUCTDEFINITIONSHAPE($,$,(#42));\n\
        #44=IFCBEAM('b2',$,'ExactIShape',$,$,$,#43,$);\n\
        \
        #50=IFCCIRCLEPROFILEDEF(.AREA.,'Circ',$,50.);\n\
        #51=IFCEXTRUDEDAREASOLID(#50,$,#11,500.);\n\
        #52=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#51));\n\
        #53=IFCPRODUCTDEFINITIONSHAPE($,$,(#52));\n\
        #54=IFCCOLUMN('c2',$,'ExactCircle',$,$,$,#53,$);\n\
        \
        #60=IFCCIRCLEHOLLOWPROFILEDEF(.AREA.,'CH',$,60.,15.);\n\
        #61=IFCEXTRUDEDAREASOLID(#60,$,#11,500.);\n\
        #62=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#61));\n\
        #63=IFCPRODUCTDEFINITIONSHAPE($,$,(#62));\n\
        #64=IFCCOLUMN('c3',$,'ExactHollowCircle',$,$,$,#63,$);\n\
        \
        #70=IFCRELAGGREGATES('ra',$,$,$,#10,(#24,#34,#44,#54,#64));\n",
        mm_header()
    );
    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", &body));
    assert!(losses.is_empty(), "expected zero losses, got {losses:?}");
    assert!(
        ir.model.tessellations.is_empty(),
        "all 5 extrusions should lower to exact B-reps"
    );
    for name in [
        "ExactRect",
        "ExactHollowRect",
        "ExactIShape",
        "ExactCircle",
        "ExactHollowCircle",
    ] {
        let def = def_named(&ir, name);
        assert_eq!(def.bodies.len(), 1, "{name} should own 1 exact B-rep body");
        let b = ir
            .geometry
            .bodies
            .iter()
            .find(|b| b.id == def.bodies[0])
            .expect("body");
        assert_eq!(b.kind, BodyKind::Solid, "{name} must be Solid");
    }
    let plane_count = ir
        .geometry
        .surfaces
        .iter()
        .filter(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
            )
        })
        .count();
    let cyl_count = ir
        .geometry
        .surfaces
        .iter()
        .filter(|s| {
            matches!(
                s.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
            )
        })
        .count();
    // ExactRect: 6 planes, ExactHollowRect: 10 planes, ExactIShape: 14 planes,
    // ExactCircle: 2 planes + 1 cylinder, ExactHollowCircle: 2 planes + 2 cylinders.
    assert_eq!(plane_count, 34, "plane_count={plane_count}");
    assert_eq!(cyl_count, 3, "cyl_count={cyl_count}");
    assert!(!ir.geometry.pcurves.is_empty());
}

#[test]
fn subtracts_through_opening_and_floor_door_via_rel_voids_element() {
    let body = format!(
        "{}\
        #11=IFCDIRECTION((0.,0.,1.));\n\
        #20=IFCLOCALPLACEMENT($,$);\n\
        #21=IFCRECTANGLEPROFILEDEF(.AREA.,'WallProf',$,4000.,200.);\n\
        #22=IFCEXTRUDEDAREASOLID(#21,$,#11,3000.);\n\
        #23=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#22));\n\
        #24=IFCPRODUCTDEFINITIONSHAPE($,$,(#23));\n\
        #25=IFCWALL('w1',$,'WindowWall',$,$,#20,#24,$);\n\
        \
        #30=IFCCARTESIANPOINT((0.,0.,1000.));\n\
        #31=IFCAXIS2PLACEMENT3D(#30,$,$);\n\
        #32=IFCLOCALPLACEMENT(#20,#31);\n\
        #33=IFCRECTANGLEPROFILEDEF(.AREA.,'WinProf',$,1000.,400.);\n\
        #34=IFCEXTRUDEDAREASOLID(#33,$,#11,1200.);\n\
        #35=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#34));\n\
        #36=IFCPRODUCTDEFINITIONSHAPE($,$,(#35));\n\
        #37=IFCOPENINGELEMENT('o1',$,'WindowOpening',$,$,#32,#36,$);\n\
        #38=IFCRELVOIDSELEMENT('rv1',$,$,$,#25,#37);\n\
        \
        #40=IFCSLAB('s1',$,'PiercedSlab',$,$,#20,#44,$);\n\
        #41=IFCRECTANGLEPROFILEDEF(.AREA.,'SlabProf',$,4000.,3000.);\n\
        #42=IFCEXTRUDEDAREASOLID(#41,$,#11,200.);\n\
        #43=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#42));\n\
        #44=IFCPRODUCTDEFINITIONSHAPE($,$,(#43));\n\
        #45=IFCRECTANGLEPROFILEDEF(.AREA.,'ShaftProf',$,800.,600.);\n\
        #46=IFCEXTRUDEDAREASOLID(#45,$,#11,400.);\n\
        #47=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#46));\n\
        #48=IFCPRODUCTDEFINITIONSHAPE($,$,(#47));\n\
        #49=IFCCARTESIANPOINT((0.,0.,-100.));\n\
        #50=IFCAXIS2PLACEMENT3D(#49,$,$);\n\
        #51=IFCLOCALPLACEMENT(#20,#50);\n\
        #52=IFCOPENINGELEMENT('o2',$,'ShaftOpening',$,$,#51,#48,$);\n\
        #53=IFCRELVOIDSELEMENT('rv2',$,$,$,#40,#52);\n\
        \
        #60=IFCRELAGGREGATES('ra',$,$,$,#10,(#25,#40));\n",
        mm_header()
    );
    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", &body));
    assert!(
        losses.is_empty(),
        "expected zero losses for opening subtraction, got {losses:?}"
    );

    // Hosted openings must not emit opaque solid geometry.
    let win_open = def_named(&ir, "WindowOpening");
    assert!(win_open.bodies.is_empty());
    let shaft_open = def_named(&ir, "ShaftOpening");
    assert!(shaft_open.bodies.is_empty());

    // Slab with through-opening aligned along Z emits an exact B-rep with void loop!
    let slab = def_named(&ir, "PiercedSlab");
    assert_eq!(slab.bodies.len(), 1);
    let slab_body = ir
        .geometry
        .bodies
        .iter()
        .find(|b| b.id == slab.bodies[0])
        .expect("slab body");
    assert_eq!(slab_body.kind, BodyKind::Solid);
    // Outer (4 walls) + void (4 walls) + top cap + bottom cap = 10 faces on the slab.
    let slab_faces = ir.geometry.faces.len();
    assert_eq!(slab_faces, 10, "expected 10 faces on pierced slab");

    // Wall with perpendicular window cutout emits subtracted CSG mesh with reduced volume.
    let wall = def_named(&ir, "WindowWall");
    let tess = ir
        .model
        .tessellations
        .iter()
        .find(|t| {
            matches!(
                &t.of,
                cadmpeg_ir::tessellation::Meshed::Definition { definition, .. }
                    if definition == &wall.id
            )
        })
        .expect("window wall tessellation");
    let verts: Vec<[f64; 3]> = tess
        .vertices()
        .into_iter()
        .map(|p| [p.x, p.y, p.z])
        .collect();
    let tris = tess.triangles();
    let mut vol = 0.0;
    for &[i0, i1, i2] in &tris {
        let a = verts[usize::try_from(i0).expect("i0")];
        let b = verts[usize::try_from(i1).expect("i1")];
        let c = verts[usize::try_from(i2).expect("i2")];
        let cx = b[1] * c[2] - b[2] * c[1];
        let cy = b[2] * c[0] - b[0] * c[2];
        let cz = b[0] * c[1] - b[1] * c[0];
        vol += a[0] * cx + a[1] * cy + a[2] * cz;
    }
    vol /= 6.0;
    // Full wall: 4000*200*3000 = 2.4e9 mm^3; cutout: 1000*200*1200 = 2.4e8 mm^3; net = 2.16e9 mm^3.
    let expected = 2_160_000_000.0;
    assert!(
        (vol - expected).abs() / expected < 1e-4,
        "window wall vol={vol} expected={expected}"
    );
}

#[test]
fn lowers_grid_axes_geometric_curve_sets_text_annotations_and_layers() {
    let body = format!(
        "{}\
        #20=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #21=IFCCARTESIANPOINT((5000.,0.,0.));\n\
        #22=IFCCARTESIANPOINT((0.,4000.,0.));\n\
        #23=IFCCARTESIANPOINT((5000.,4000.,0.));\n\
        #24=IFCPOLYLINE((#20,#21));\n\
        #25=IFCPOLYLINE((#20,#22));\n\
        #26=IFCGRIDAXIS('A',#24,.T.);\n\
        #27=IFCGRIDAXIS('1',#25,.T.);\n\
        #28=IFCGRID('g1',$,'MainGrid',$,$,$,$,(#26),(#27),$,.RECTANGULAR.);\n\
        \
        #30=IFCAXIS2PLACEMENT3D(#20,$,$);\n\
        #31=IFCCIRCLE(#30,250.);\n\
        #32=IFCGEOMETRICCURVESET((#24,#31));\n\
        #33=IFCSHAPEREPRESENTATION(#9,'Annotation','GeometricCurveSet',(#32));\n\
        #34=IFCPRODUCTDEFINITIONSHAPE($,$,(#33));\n\
        #35=IFCANNOTATION('a1',$,'PlanLines',$,$,$,#34);\n\
        \
        #40=IFCTEXTLITERAL('LEVEL 01',#30,.LEFT.);\n\
        #41=IFCSHAPEREPRESENTATION(#9,'Annotation','Annotation2D',(#40));\n\
        #42=IFCPRODUCTDEFINITIONSHAPE($,$,(#41));\n\
        #43=IFCANNOTATION('a2',$,'FloorNote',$,$,$,#42);\n\
        \
        #50=IFCPRESENTATIONLAYERASSIGNMENT('A-ANNO','Annotations',(#33,#41),'ANNO');\n\
        #51=IFCPRESENTATIONLAYERWITHSTYLE('A-HIDDEN','HiddenLayer',(#32),'HID',.T.,.T.,.F.,());\n\
        \
        #60=IFCRELAGGREGATES('ra',$,$,$,#10,(#28,#35,#43));\n",
        mm_header()
    );
    let (ir, losses) = decode_checked(&synthetic_ifc("IFC4", "2;1", &body));
    assert!(
        losses
            .iter()
            .all(|l| !IfcLossCode::GeometryUnsupported.matches(l)
                && !IfcLossCode::GeometryInvalid.matches(l)),
        "unexpected losses: {losses:?}"
    );

    // 2 grid axis wire bodies + 1 geometric curve set wire body = 3 Wire bodies.
    let wire_bodies: Vec<_> = ir
        .geometry
        .bodies
        .iter()
        .filter(|b| b.kind == BodyKind::Wire)
        .collect();
    assert_eq!(wire_bodies.len(), 3, "wire_bodies={wire_bodies:?}");
    assert!(wire_bodies.iter().any(|b| b.name.as_deref() == Some("A")));
    assert!(wire_bodies.iter().any(|b| b.name.as_deref() == Some("1")));
    assert!(ir.geometry.curves.iter().any(|c| matches!(
        c.geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Circle(_))
    )));

    // PMI notes: grid axis tags "A", "1", plus text literal "LEVEL 01".
    let note_texts: Vec<&str> = ir
        .model
        .pmi
        .iter()
        .filter_map(|p| match &p.definition {
            PmiDefinition::Note { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert!(note_texts.contains(&"A"), "notes={note_texts:?}");
    assert!(note_texts.contains(&"1"), "notes={note_texts:?}");
    assert!(note_texts.contains(&"LEVEL 01"), "notes={note_texts:?}");

    // Presentation layers: IFCGRID, A-ANNO, and A-HIDDEN (frozen -> visible=Some(false)).
    let grid_layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "IFCGRID")
        .expect("IFCGRID layer");
    assert!(!grid_layer.items.is_empty());

    let anno_layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "A-ANNO")
        .expect("A-ANNO layer");
    assert!(anno_layer
        .items
        .iter()
        .any(|it| matches!(it.entity, PresentationItem::Pmi { .. })));
    assert!(anno_layer
        .items
        .iter()
        .any(|it| matches!(it.entity, PresentationItem::Body { .. })));

    let hidden_layer = ir
        .model
        .presentation_layers
        .iter()
        .find(|l| l.name == "A-HIDDEN")
        .expect("A-HIDDEN layer");
    assert_eq!(hidden_layer.visible, Some(false));
}
