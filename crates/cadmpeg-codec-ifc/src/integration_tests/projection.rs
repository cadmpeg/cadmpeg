// SPDX-License-Identifier: Apache-2.0
//! Synthetic projection tests covering IFC2X3, IFC4, IFC4X3, and IFCZIP.

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::units::{Quantity, UnitSymbol};
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::up_axis::UpAxis;

use crate::loss::IfcLossCode;
use crate::test_support::{make_zip, synthetic_ifc};
use crate::IfcCodec;

fn decode_ir(bytes: &[u8]) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let codec = IfcCodec;
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode IFC");
    let losses = decoded.report().losses.clone();
    let ir = decoded.ir().clone();
    assert_ir_structural_invariants(&ir);
    (ir, losses)
}

pub(super) fn assert_ir_structural_invariants(ir: &cadmpeg_ir::CadIr) {
    let roots: Vec<_> = ir
        .model
        .product_definitions
        .iter()
        .filter(|d| d.is_root())
        .collect();
    if !ir.model.product_definitions.is_empty() {
        assert_eq!(roots.len(), 1, "expected exactly one root definition");
    }
    let def_ids: std::collections::BTreeSet<_> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.as_str())
        .collect();
    let occ_ids: std::collections::BTreeSet<_> =
        ir.model.occurrences.iter().map(|o| o.id.as_str()).collect();
    let tess_ids: std::collections::BTreeSet<_> = ir
        .model
        .tessellations
        .iter()
        .map(|t| t.id.as_str())
        .collect();
    let app_ids: std::collections::BTreeSet<_> =
        ir.model.appearances.iter().map(|a| a.id.as_str()).collect();

    let mut owned_occs = std::collections::BTreeSet::new();
    for def in &ir.model.product_definitions {
        assert!(cadmpeg_ir::ids::is_valid_identity(def.id.as_str()));
        for occ in &def.occurrences {
            assert!(occ_ids.contains(occ.as_str()), "dangling occurrence {occ}");
            assert!(
                owned_occs.insert(occ.as_str()),
                "occurrence {occ} owned by multiple definitions"
            );
        }
    }
    for occ in &ir.model.occurrences {
        assert!(cadmpeg_ir::ids::is_valid_identity(occ.id.as_str()));
        assert!(
            owned_occs.contains(occ.id.as_str()),
            "unowned occurrence {}",
            occ.id
        );
        assert!(
            def_ids.contains(occ.prototype.as_str()),
            "dangling prototype {}",
            occ.prototype
        );
        if let Some(root) = roots.first() {
            assert_ne!(occ.prototype, root.id, "occurrence places root definition");
        }
    }
    for b in &ir.model.appearance_bindings {
        assert!(app_ids.contains(b.appearance.as_str()));
        match &b.target.entity {
            AppearanceTarget::Tessellation(tid) => {
                assert!(tess_ids.contains(tid.as_str()));
                assert!(b.precedence.is_none());
            }
            AppearanceTarget::Occurrence(oid) => {
                assert!(occ_ids.contains(oid.as_str()));
                assert!(b.precedence.is_some());
            }
            _ => {}
        }
    }
    // Check arenas are sorted strictly by ID.
    assert_sorted(ir.model.product_definitions.iter().map(|x| x.id.as_str()));
    assert_sorted(ir.model.occurrences.iter().map(|x| x.id.as_str()));
    assert_sorted(ir.model.tessellations.iter().map(|x| x.id.as_str()));
    assert_sorted(ir.model.appearances.iter().map(|x| x.id.as_str()));
    assert_sorted(ir.model.appearance_bindings.iter().map(|x| x.id.as_str()));
    assert_sorted(ir.model.attributes.iter().map(|x| x.id.as_str()));
}

fn assert_sorted<'a>(iter: impl Iterator<Item = &'a str>) {
    let mut prev: Option<&str> = None;
    for id in iter {
        if let Some(p) = prev {
            assert!(p < id, "arena not strictly sorted: {p} >= {id}");
        }
        prev = Some(id);
    }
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

fn def_named<'a>(ir: &'a cadmpeg_ir::CadIr, name: &str) -> &'a ProductDefinition {
    ir.model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("definition `{name}` not found"))
}

#[test]
fn projects_spatial_hierarchy_and_composes_relative_placements() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
        #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
        #3=IFCUNITASSIGNMENT((#1,#2));\n\
        #10=IFCPROJECT('proj-gid',$,'Tower',$,$,$,$,(#11),#3);\n\
        #20=IFCCARTESIANPOINT((10.,20.,0.));\n\
        #21=IFCAXIS2PLACEMENT3D(#20,$,$);\n\
        #22=IFCLOCALPLACEMENT($,#21);\n\
        #23=IFCSITE('site-gid',$,'Site A',$,$,#22,$,$,.ELEMENT.,$,$,$,$,$);\n\
        #30=IFCCARTESIANPOINT((1.,2.,3.));\n\
        #31=IFCAXIS2PLACEMENT3D(#30,$,$);\n\
        #32=IFCLOCALPLACEMENT(#22,#31);\n\
        #33=IFCBUILDING('bldg-gid',$,'Building 1',$,$,#32,$,$,.ELEMENT.,$,$,$);\n\
        #40=IFCCARTESIANPOINT((0.,0.,4.));\n\
        #41=IFCDIRECTION((0.,0.,1.));\n\
        #42=IFCDIRECTION((0.,1.,0.));\n\
        #43=IFCAXIS2PLACEMENT3D(#40,#41,#42);\n\
        #44=IFCLOCALPLACEMENT(#32,#43);\n\
        #45=IFCBUILDINGSTOREY('stry-gid',$,'Level 2',$,$,#44,$,$,.ELEMENT.,4.);\n\
        #50=IFCCARTESIANPOINT((2.,0.,0.));\n\
        #51=IFCAXIS2PLACEMENT3D(#50,$,$);\n\
        #52=IFCLOCALPLACEMENT(#44,#51);\n\
        #53=IFCWALL('wall-gid',$,'Wall A',$,'StdWall',#52,$,'W-01');\n\
        #60=IFCRELAGGREGATES('r1',$,$,$,#10,(#23));\n\
        #61=IFCRELAGGREGATES('r2',$,$,$,#23,(#33));\n\
        #62=IFCRELAGGREGATES('r3',$,$,$,#33,(#45));\n\
        #63=IFCRELCONTAINEDINSPATIALSTRUCTURE('r4',$,$,$,(#53),#45);\n";

    for schema in ["IFC2X3", "IFC4", "IFC4X3_ADD2"] {
        let bytes = synthetic_ifc(schema, "2;1", body);
        let (ir, losses) = decode_ir(&bytes);
        assert_eq!(ir.up_axis, Some(UpAxis::Z), "{schema}");
        assert!(
            !losses
                .iter()
                .any(|l| IfcLossCode::PlacementCycle.matches(l)),
            "{schema}"
        );
        assert!(
            !losses
                .iter()
                .any(|l| IfcLossCode::UnitsUnrecognized.matches(l)),
            "{schema}"
        );

        let project = def_named(&ir, "Tower");
        assert!(project.is_root());
        assert_eq!(project.units.as_ref().unwrap().length, UnitSymbol::M);
        assert_eq!(project.occurrences.len(), 1);

        let wall = def_named(&ir, "Wall A");
        assert_eq!(
            attr_for(&ir, wall, "ifc.global_id"),
            Some(&AttributeValue::String("wall-gid".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, wall, "ifc.class"),
            Some(&AttributeValue::String("IFCWALL".to_owned()))
        );
        assert_eq!(
            attr_for(&ir, wall, "ifc.tag"),
            Some(&AttributeValue::String("W-01".to_owned()))
        );

        // Verify metre->mm conversion: wall local translation is (2000, 0, 0) inside Level 2.
        let wall_occ = ir
            .model
            .occurrences
            .iter()
            .find(|o| o.prototype == wall.id)
            .expect("wall occurrence");
        let rows = wall_occ.transform.expect("wall transform").rows();
        assert!((rows[0][3] - 2_000.0).abs() < 1e-6);
        assert!((rows[1][3] - 0.0).abs() < 1e-6);
        assert!((rows[2][3] - 0.0).abs() < 1e-6);

        // Verify rotated Level 2 local frame (X=(0,1,0), Y=(-1,0,0), Z=(0,0,1), t=(0,0,4000)).
        let storey = def_named(&ir, "Level 2");
        let storey_occ = ir
            .model
            .occurrences
            .iter()
            .find(|o| o.prototype == storey.id)
            .expect("storey occurrence");
        let srows = storey_occ.transform.expect("storey transform").rows();
        assert!((srows[0][0] - 0.0).abs() < 1e-6);
        assert!((srows[1][0] - 1.0).abs() < 1e-6);
        assert!((srows[2][3] - 4_000.0).abs() < 1e-6);
    }
}

#[test]
fn detects_placement_cycle_and_missing_units() {
    let body = "\
        #10=IFCPROJECT('p',$,'NoUnits',$,$,$,$,$,$);\n\
        #20=IFCLOCALPLACEMENT(#21,$);\n\
        #21=IFCLOCALPLACEMENT(#20,$);\n\
        #30=IFCWALL('w',$,'CycleWall',$,$,#20,$,$);\n\
        #40=IFCRELAGGREGATES('r',$,$,$,#10,(#30));\n";
    let (ir, losses) = decode_ir(&synthetic_ifc("IFC4", "2;1", body));
    assert!(losses
        .iter()
        .any(|l| IfcLossCode::UnitsUnrecognized.matches(l)));
    assert!(losses
        .iter()
        .any(|l| IfcLossCode::PlacementCycle.matches(l)));
    let wall = def_named(&ir, "CycleWall");
    let occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.prototype == wall.id)
        .expect("wall occ");
    assert!(occ.transform.is_none());
}

#[test]
fn normalizes_imperial_and_degree_units() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
        #3=IFCMEASUREWITHUNIT(IFCLENGTHMEASURE(25.4),#1);\n\
        #4=IFCCONVERSIONBASEDUNIT(#5,.LENGTHUNIT.,'INCH',#3);\n\
        #6=IFCMEASUREWITHUNIT(IFCPLANEANGLEMEASURE(0.017453292519943295),#2);\n\
        #7=IFCCONVERSIONBASEDUNIT(#8,.PLANEANGLEUNIT.,'DEGREE',#6);\n\
        #9=IFCUNITASSIGNMENT((#4,#7));\n\
        #10=IFCPROJECT('p',$,'InchProject',$,$,$,$,$,#9);\n\
        #20=IFCCARTESIANPOINT((10.,0.,0.));\n\
        #21=IFCAXIS2PLACEMENT3D(#20,$,$);\n\
        #22=IFCLOCALPLACEMENT($,#21);\n\
        #30=IFCCOLUMN('c',$,'Col',$,$,#22,$,$);\n\
        #40=IFCRELAGGREGATES('r',$,$,$,#10,(#30));\n";
    let (ir, losses) = decode_ir(&synthetic_ifc("IFC4", "2;1", body));
    assert!(!losses
        .iter()
        .any(|l| IfcLossCode::UnitsUnrecognized.matches(l)));
    let proj = def_named(&ir, "InchProject");
    let units = proj.units.as_ref().expect("units");
    assert_eq!(units.length, UnitSymbol::In);
    assert_eq!(units.angle, Some(UnitSymbol::Deg));
    let col = def_named(&ir, "Col");
    let occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| o.prototype == col.id)
        .expect("col occ");
    assert!((occ.transform.unwrap().rows()[0][3] - 254.0).abs() < 1e-6);
}

#[test]
fn decodes_triangulated_polygonal_faceted_extruded_and_mapped_geometry() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'GeomProject',$,$,$,$,$,#2);\n\
        \
        #100=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(100.,0.,0.),(0.,100.,0.),(0.,0.,100.)));\n\
        #101=IFCTRIANGULATEDFACESET(#100,$,.T.,((1,2,3),(1,2,4),(2,3,4),(3,1,4)),$);\n\
        #102=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#101));\n\
        #103=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
        #104=IFCWALL('w1',$,'TriWall',$,$,$,#103,$);\n\
        \
        #200=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(100.,0.,0.),(100.,100.,0.),(0.,100.,0.),(20.,20.,0.),(80.,20.,0.),(80.,80.,0.),(20.,80.,0.)));\n\
        #201=IFCINDEXEDPOLYGONALFACEWITHVOIDS((1,2,3,4),((5,6,7,8)));\n\
        #202=IFCPOLYGONALFACESET(#200,.F.,(#201),$);\n\
        #203=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#202));\n\
        #204=IFCPRODUCTDEFINITIONSHAPE($,$,(#203));\n\
        #205=IFCSLAB('s1',$,'PolySlab',$,$,$,#204,$);\n\
        \
        #300=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #301=IFCCARTESIANPOINT((10.,0.,0.));\n\
        #302=IFCCARTESIANPOINT((10.,10.,0.));\n\
        #303=IFCCARTESIANPOINT((0.,10.,0.));\n\
        #304=IFCPOLYLOOP((#300,#301,#302,#303));\n\
        #305=IFCFACEOUTERBOUND(#304,.T.);\n\
        #306=IFCFACE((#305));\n\
        #307=IFCCLOSEDSHELL((#306));\n\
        #308=IFCFACETEDBREP(#307);\n\
        #309=IFCSHAPEREPRESENTATION(#9,'Body','Brep',(#308));\n\
        #310=IFCPRODUCTDEFINITIONSHAPE($,$,(#309));\n\
        #311=IFCMEMBER('m1',$,'BrepMember',$,$,$,#310,$);\n\
        \
        #400=IFCRECTANGLEPROFILEDEF(.AREA.,'Rect',$,200.,100.);\n\
        #401=IFCDIRECTION((0.,0.,1.));\n\
        #402=IFCEXTRUDEDAREASOLID(#400,$,#401,300.);\n\
        #403=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#402));\n\
        #404=IFCPRODUCTDEFINITIONSHAPE($,$,(#403));\n\
        #405=IFCBEAM('b1',$,'RectBeam',$,$,$,#404,$);\n\
        \
        #410=IFCCIRCLEPROFILEDEF(.AREA.,'Circ',$,50.);\n\
        #411=IFCEXTRUDEDAREASOLID(#410,$,#401,500.);\n\
        #412=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#411));\n\
        #413=IFCPRODUCTDEFINITIONSHAPE($,$,(#412));\n\
        #414=IFCCOLUMN('c1',$,'CircCol',$,$,$,#413,$);\n\
        \
        #420=IFCCARTESIANPOINTLIST2D(((0.,0.),(100.,0.),(100.,50.),(40.,50.),(40.,100.),(0.,100.)));\n\
        #421=IFCINDEXEDPOLYCURVE(#420,(IFCLINEINDEX((1,2,3,4,5,6,1))),$);\n\
        #422=IFCARBITRARYCLOSEDPROFILEDEF(.AREA.,'LShape',#421);\n\
        #423=IFCEXTRUDEDAREASOLID(#422,$,#401,150.);\n\
        #424=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#423));\n\
        #425=IFCPRODUCTDEFINITIONSHAPE($,$,(#424));\n\
        #426=IFCPLATE('pl1',$,'LPlate',$,$,$,#425,$);\n\
        \
        #500=IFCREPRESENTATIONMAP($,#403);\n\
        #501=IFCCARTESIANPOINT((1000.,0.,0.));\n\
        #502=IFCCARTESIANTRANSFORMATIONOPERATOR3D($,$,#501,2.,$);\n\
        #503=IFCMAPPEDITEM(#500,#502);\n\
        #504=IFCSHAPEREPRESENTATION(#9,'Body','MappedRepresentation',(#503));\n\
        #505=IFCPRODUCTDEFINITIONSHAPE($,$,(#504));\n\
        #506=IFCBEAM('b2',$,'MappedBeam1',$,$,$,#505,$);\n\
        #507=IFCBEAM('b3',$,'MappedBeam2',$,$,$,#505,$);\n\
        \
        #600=IFCBOOLEANCLIPPINGRESULT(.DIFFERENCE.,#402,#411);\n\
        #601=IFCSHAPEREPRESENTATION(#9,'Body','Clipping',(#600));\n\
        #602=IFCPRODUCTDEFINITIONSHAPE($,$,(#601));\n\
        #603=IFCWALL('w2',$,'ClippedWall',$,$,$,#602,$);\n\
        \
        #700=IFCRELAGGREGATES('r',$,$,$,#10,(#104,#205,#311,#405,#414,#426,#506,#507,#603));\n";

    let (ir, losses) = decode_ir(&synthetic_ifc("IFC4X3_ADD2", "2;1", body));
    // Tessellations: TriWall, PolySlab, BrepMember (3).
    // Exact analytic B-rep solids: RectBeam, CircCol, LPlate + shared RepresentationMap #500 (4).
    assert_eq!(ir.model.tessellations.len(), 3);
    assert_eq!(ir.geometry.bodies.len(), 4);
    let map_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.id.as_str().ends_with("#map-500"))
        .expect("reusable representation map definition");
    let map_users = ir
        .model
        .occurrences
        .iter()
        .filter(|o| o.prototype == map_def.id)
        .count();
    assert_eq!(map_users, 2, "both MappedBeams must reuse map-500");

    // Unsupported clipping item must be reported honestly without failing other products.
    assert!(losses.iter().any(|l| {
        IfcLossCode::GeometryUnsupported.matches(l)
            && l.message.contains("IFCBOOLEANCLIPPINGRESULT")
    }));
}

#[test]
fn applies_properties_quantities_materials_and_style_precedence() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
        #2=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
        #3=IFCSIUNIT(*,.VOLUMEUNIT.,$,.CUBIC_METRE.);\n\
        #4=IFCSIUNIT(*,.MASSUNIT.,.KILO.,.GRAM.);\n\
        #5=IFCUNITASSIGNMENT((#1,#2,#3,#4));\n\
        #10=IFCPROJECT('p',$,'PropProj',$,$,$,$,$,#5);\n\
        \
        #20=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('REI60'),$);\n\
        #21=IFCPROPERTYSINGLEVALUE('IsExternal',$,IFCBOOLEAN(.T.),$);\n\
        #22=IFCPROPERTYSET('ps1',$,'Pset_WallCommon',$,(#20,#21));\n\
        #23=IFCWALLTYPE('wt1',$,'WallTypeA',$,$,(#22),$,$,$,.STANDARD.);\n\
        \
        #24=IFCPROPERTYSINGLEVALUE('FireRating',$,IFCLABEL('REI120'),$);\n\
        #25=IFCPROPERTYSINGLEVALUE('Width',$,IFCLENGTHMEASURE(0.25),$);\n\
        #26=IFCPROPERTYSET('ps2',$,'Pset_WallCommon',$,(#24,#25));\n\
        \
        #27=IFCQUANTITYLENGTH('Length',$,$,5.,$);\n\
        #28=IFCQUANTITYAREA('NetArea',$,$,15.,$);\n\
        #29=IFCQUANTITYVOLUME('NetVolume',$,$,3.,$);\n\
        #30=IFCQUANTITYWEIGHT('GrossWeight',$,$,2400.,$);\n\
        #31=IFCQUANTITYCOUNT('StudCount',$,$,12,$);\n\
        #32=IFCELEMENTQUANTITY('q1',$,'Qto_WallBaseQuantities',$,'Method',(#27,#28,#29,#30,#31));\n\
        \
        #40=IFCMATERIAL('Concrete',$,'Structural');\n\
        #41=IFCMATERIALLAYER(#40,0.25,.F.,'Core',$,$,$);\n\
        #42=IFCMATERIALLAYERSET((#41),'ConcreteWallSet',$);\n\
        #43=IFCMATERIALLAYERSETUSAGE(#42,.AXIS2.,.POSITIVE.,0.,$);\n\
        \
        #50=IFCCOLOURRGB('Red',1.,0.,0.);\n\
        #51=IFCSURFACESTYLERENDERING(#50,0.25,$,$,$,$,$,$,.NOTDEFINED.);\n\
        #52=IFCSURFACESTYLE('RedStyle',.BOTH.,(#51));\n\
        #53=IFCPRESENTATIONSTYLEASSIGNMENT((#52));\n\
        \
        #55=IFCRECTANGLEPROFILEDEF(.AREA.,'R',$,1.,1.);\n\
        #56=IFCDIRECTION((0.,0.,1.));\n\
        #57=IFCEXTRUDEDAREASOLID(#55,$,#56,2.);\n\
        #58=IFCSTYLEDITEM(#57,(#53),'InstStyle');\n\
        #59=IFCSHAPEREPRESENTATION(#9,'Body','SweptSolid',(#57));\n\
        #60=IFCPRODUCTDEFINITIONSHAPE($,$,(#59));\n\
        #61=IFCWALL('w1',$,'StyledWall',$,$,$,#60,$);\n\
        \
        #70=IFCRELDEFINESBYTYPE('rt1',$,$,$,(#61),#23);\n\
        #71=IFCRELDEFINESBYPROPERTIES('rp1',$,$,$,(#61),#26);\n\
        #72=IFCRELDEFINESBYPROPERTIES('rp2',$,$,$,(#61),#32);\n\
        #73=IFCRELASSOCIATESMATERIAL('rm1',$,$,$,(#61),#43);\n\
        #74=IFCRELAGGREGATES('ra1',$,$,$,#10,(#61));\n";

    let zip = make_zip(&[("model.ifc", &synthetic_ifc("IFC2X3", "2;1", body))]);
    let (ir, _losses) = decode_ir(&zip);
    let wall = def_named(&ir, "StyledWall");

    // Instance overrides type on FireRating; inherits IsExternal from type.
    assert_eq!(
        attr_for(&ir, wall, "Pset_WallCommon.FireRating"),
        Some(&AttributeValue::String("REI120".to_owned()))
    );
    assert_eq!(
        attr_for(&ir, wall, "Pset_WallCommon.IsExternal"),
        Some(&AttributeValue::Boolean(true))
    );
    // Length converted from metres to millimetres.
    match attr_for(&ir, wall, "Pset_WallCommon.Width") {
        Some(AttributeValue::Quantity { value, quantity }) => {
            assert_eq!(*quantity, Quantity::LENGTH);
            assert!((value.get() - 250.0).abs() < 1e-6);
        }
        other => panic!("unexpected Width attribute: {other:?}"),
    }
    match attr_for(&ir, wall, "Qto_WallBaseQuantities.Length") {
        Some(AttributeValue::Quantity { value, quantity }) => {
            assert_eq!(*quantity, Quantity::LENGTH);
            assert!((value.get() - 5_000.0).abs() < 1e-6);
        }
        other => panic!("unexpected Length quantity: {other:?}"),
    }
    assert_eq!(
        attr_for(&ir, wall, "Qto_WallBaseQuantities.StudCount"),
        Some(&AttributeValue::Integer(12))
    );
    assert_eq!(
        attr_for(&ir, wall, "ifc.material"),
        Some(&AttributeValue::String("ConcreteWallSet".to_owned()))
    );

    // Instance style bound with alpha = 1 - 0.25 = 0.75.
    assert_eq!(ir.model.appearances.len(), 1);
    let col = ir.model.appearances[0].base_color.expect("base color");
    assert!((col.r() - 1.0).abs() < 1e-6);
    assert!((col.a() - 0.75).abs() < 1e-6);
    assert_eq!(ir.model.appearance_bindings.len(), 1);
}

#[test]
fn projects_ifc4x3_facility_and_breaks_hierarchy_cycles() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,$,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'BridgeProject',$,$,$,$,$,#2);\n\
        #11=IFCSITE('s',$,'Valley',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);\n\
        #12=IFCBRIDGE('b',$,'NorthBridge',$,$,$,$,$,.ELEMENT.,$);\n\
        #13=IFCROAD('r',$,'ApproachRoad',$,$,$,$,$,.ELEMENT.,$);\n\
        #14=IFCRELAGGREGATES('ra1',$,$,$,#10,(#11));\n\
        #15=IFCRELAGGREGATES('ra2',$,$,$,#11,(#12,#13));\n\
        #16=IFCRELAGGREGATES('ra3',$,$,$,#12,(#11));\n";
    let (ir, losses) = decode_ir(&synthetic_ifc("IFC4X3_ADD2", "2;1", body));
    let _bridge = def_named(&ir, "NorthBridge");
    let _road = def_named(&ir, "ApproachRoad");
    assert!(
        losses
            .iter()
            .any(|l| IfcLossCode::HierarchyCycle.matches(l)),
        "expected hierarchy cycle loss"
    );
}

#[test]
fn decodes_shaded_triangulated_nonuniform_map_and_material_style_precedence() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'ShadedProj',$,$,$,$,$,#2);\n\
        \
        #20=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(10.,0.,0.),(0.,10.,0.)));\n\
        #21=IFCTRIANGULATEDFACESET(#20,((0.,0.,1.),(0.,0.,1.),(0.,0.,1.)),.F.,((1,2,3)),$);\n\
        #22=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#21));\n\
        #23=IFCPRODUCTDEFINITIONSHAPE($,$,(#22));\n\
        #24=IFCMATERIAL('Steel',$,'Metal');\n\
        #25=IFCMATERIALCONSTITUENT('Frame',$,#24,$,$);\n\
        #26=IFCMATERIALCONSTITUENTSET('SteelFrame',$,(#25));\n\
        #27=IFCCOLOURRGB('MatBlue',0.,0.,1.);\n\
        #28=IFCSURFACESTYLERENDERING(#27,0.,$,$,$,$,$,$,.NOTDEFINED.);\n\
        #29=IFCSURFACESTYLE('BlueMatStyle',.BOTH.,(#28));\n\
        #30=IFCSTYLEDITEM($,(#29),'MatStyleItem');\n\
        #31=IFCSTYLEDREPRESENTATION(#9,'Style','Material',(#30));\n\
        #32=IFCMATERIALDEFINITIONREPRESENTATION($,$,(#31),#24);\n\
        \
        #33=IFCCOLOURRGB('InstGreen',0.,1.,0.);\n\
        #34=IFCSURFACESTYLESHADING(#33,0.1);\n\
        #35=IFCSURFACESTYLE('GreenInstStyle',.BOTH.,(#34));\n\
        #36=IFCSTYLEDITEM(#21,(#35),'InstOverride');\n\
        \
        #40=IFCWALL('w1',$,'MatWall',$,$,$,#23,$);\n\
        #41=IFCRELASSOCIATESMATERIAL('rm1',$,$,$,(#40),#26);\n\
        \
        #50=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(5.,0.,0.),(0.,5.,0.)));\n\
        #51=IFCTRIANGULATEDFACESET(#50,$,.F.,((1,2,3)),$);\n\
        #52=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#51));\n\
        #53=IFCREPRESENTATIONMAP($,#52);\n\
        #54=IFCCARTESIANTRANSFORMATIONOPERATOR3DNONUNIFORM($,$,$,2.,$,3.,1.);\n\
        #55=IFCMAPPEDITEM(#53,#54);\n\
        #56=IFCSHAPEREPRESENTATION(#9,'Body','MappedRepresentation',(#55));\n\
        #57=IFCPRODUCTDEFINITIONSHAPE($,$,(#56));\n\
        #58=IFCFURNISHINGELEMENT('f1',$,'MatOnlyElem',$,$,$,#57,$);\n\
        #59=IFCRELASSOCIATESMATERIAL('rm2',$,$,$,(#58),#26);\n\
        #60=IFCRELAGGREGATES('ra',$,$,$,#10,(#40,#58));\n";

    let (ir, _losses) = decode_ir(&synthetic_ifc("IFC4", "2;1", body));
    let wall = def_named(&ir, "MatWall");
    assert_eq!(
        attr_for(&ir, wall, "ifc.material.constituents"),
        Some(&AttributeValue::String("Frame=Steel".to_owned()))
    );

    // Wall tessellation keeps per-vertex shading normals and instance green style (not material blue).
    let wall_tess = ir
        .model
        .tessellations
        .iter()
        .find(|t| t.id.as_str().ends_with("#mesh-40-21"))
        .expect("wall tess");
    assert_eq!(wall_tess.vertex_normals().len(), 3);
    let wall_bind = ir
        .model
        .appearance_bindings
        .iter()
        .find(|b| matches!(&b.target.entity, AppearanceTarget::Tessellation(id) if id == &wall_tess.id))
        .expect("wall style binding");
    let wall_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == wall_bind.appearance)
        .expect("wall appearance");
    assert_eq!(wall_app.name.as_deref(), Some("GreenInstStyle"));

    // MatOnlyElem has no instance style on its IFCMAPPEDITEM, so material blue style applies.
    let elem = def_named(&ir, "MatOnlyElem");
    let elem_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| elem.occurrences.contains(&o.id))
        .expect("mapped occ");
    let rows = elem_occ.transform.expect("nonuniform tf").rows();
    assert!((rows[0][0] - 2.0).abs() < 1e-6);
    assert!((rows[1][1] - 3.0).abs() < 1e-6);
    assert!((rows[2][2] - 1.0).abs() < 1e-6);
    let elem_bind = ir
        .model
        .appearance_bindings
        .iter()
        .find(
            |b| matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if id == &elem_occ.id),
        )
        .expect("material fallback binding");
    let elem_app = ir
        .model
        .appearances
        .iter()
        .find(|a| a.id == elem_bind.appearance)
        .expect("elem appearance");
    assert_eq!(elem_app.name.as_deref(), Some("BlueMatStyle"));
}

#[test]
fn a_surface_style_value_outside_the_unit_range_is_reported() {
    let body = "\
        #50=IFCCOLOURRGB('Red',1.,0.,0.);\n\
        #51=IFCSURFACESTYLERENDERING(#50,1.5,$,$,$,$,$,$,.NOTDEFINED.);\n\
        #52=IFCSURFACESTYLE('RedStyle',.BOTH.,(#51));\n\
        #53=IFCCARTESIANPOINT((0.,0.,0.));\n\
        #54=IFCSTYLEDITEM(#53,(#52),$);\n";
    let zip = make_zip(&[("model.ifc", &synthetic_ifc("IFC2X3", "2;1", body))]);
    let (_, losses) = decode_ir(&zip);
    assert!(losses
        .iter()
        .any(|loss| IfcLossCode::MaterialValueClamped.matches(loss)));
}

#[test]
fn face_sets_keep_only_the_points_that_their_faces_name() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'P',$,$,$,$,$,#2);\n\
        #20=IFCCARTESIANPOINTLIST3D(((9.,9.,9.),(0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));\n\
        #21=IFCTRIANGULATEDFACESET(#20,((1.,0.,0.),(0.,0.,1.),(0.,0.,1.),(0.,0.,1.)),.F.,((2,3,4)),$);\n\
        #30=IFCCARTESIANPOINTLIST3D(((9.,9.,9.),(0.,0.,0.),(2.,0.,0.),(0.,2.,0.)));\n\
        #31=IFCINDEXEDPOLYGONALFACE((1,2,3));\n\
        #32=IFCPOLYGONALFACESET(#30,.F.,(#31),(2,3,4));\n\
        #40=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#21,#32));\n\
        #41=IFCPRODUCTDEFINITIONSHAPE($,$,(#40));\n\
        #42=IFCWALL('w',$,'W',$,$,$,#41,$);\n\
        #43=IFCRELAGGREGATES('ra',$,$,$,#10,(#42));\n";

    let (ir, _losses) = decode_ir(&synthetic_ifc("IFC4", "2;1", body));
    let meshes = &ir.model.tessellations;
    assert_eq!(meshes.len(), 2);
    for mesh in meshes {
        assert_eq!(mesh.vertex_count(), 3);
        assert_eq!(mesh.triangles(), [[0, 1, 2]]);
    }
    let shaded = meshes
        .iter()
        .find(|mesh| !mesh.vertex_normals().is_empty())
        .expect("the set that states normals");
    assert!(shaded
        .vertex_normals()
        .iter()
        .all(|normal| normal.get().z == 1.0));
}

#[test]
fn a_triangulated_face_set_selects_its_points_through_pn_index() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'P',$,$,$,$,$,#2);\n\
        #20=IFCCARTESIANPOINTLIST3D(((9.,9.,9.),(9.,8.,9.),(8.,9.,9.),(9.,9.,8.),(0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(0.,0.,1.)));\n\
        #21=IFCTRIANGULATEDFACESET(#20,$,.F.,((1,2,3),(1,3,4)),(5,6,7,8));\n\
        #40=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#21));\n\
        #41=IFCPRODUCTDEFINITIONSHAPE($,$,(#40));\n\
        #42=IFCWALL('w',$,'W',$,$,$,#41,$);\n\
        #43=IFCRELAGGREGATES('ra',$,$,$,#10,(#42));\n";

    let (ir, _losses) = decode_ir(&synthetic_ifc("IFC4", "2;1", body));
    let [mesh] = ir.model.tessellations.as_slice() else {
        panic!("one mesh: {}", ir.model.tessellations.len());
    };
    let points: Vec<[f64; 3]> = mesh
        .vertices()
        .into_iter()
        .map(|point| [point.get().x, point.get().y, point.get().z])
        .collect();
    assert_eq!(
        points,
        [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]]
    );
    assert_eq!(mesh.triangles(), [[0, 1, 2], [0, 2, 3]]);
}

#[test]
fn normals_as_many_as_the_pn_index_entries_are_reported_unread() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'P',$,$,$,$,$,#2);\n\
        #20=IFCCARTESIANPOINTLIST3D(((9.,9.,9.),(0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));\n\
        #21=IFCTRIANGULATEDFACESET(#20,((0.,0.,1.),(0.,0.,1.),(0.,0.,1.)),.F.,((1,2,3)),(2,3,4));\n\
        #40=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#21));\n\
        #41=IFCPRODUCTDEFINITIONSHAPE($,$,(#40));\n\
        #42=IFCWALL('w',$,'W',$,$,$,#41,$);\n\
        #43=IFCRELAGGREGATES('ra',$,$,$,#10,(#42));\n";

    let (ir, losses) = decode_ir(&synthetic_ifc("IFC4", "2;1", body));
    let [mesh] = ir.model.tessellations.as_slice() else {
        panic!("one mesh: {}", ir.model.tessellations.len());
    };
    assert!(mesh.vertex_normals().is_empty());
    let unread: Vec<&str> = losses
        .iter()
        .map(|loss| loss.message.as_str())
        .filter(|message| message.contains("Normals"))
        .collect();
    assert_eq!(unread.len(), 1, "{unread:?}");
}

#[test]
fn a_file_with_meshes_states_transferred_geometry() {
    let body = "\
        #1=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
        #2=IFCUNITASSIGNMENT((#1));\n\
        #10=IFCPROJECT('p',$,'MeshProject',$,$,$,$,$,#2);\n\
        #100=IFCCARTESIANPOINTLIST3D(((0.,0.,0.),(100.,0.,0.),(0.,100.,0.)));\n\
        #101=IFCTRIANGULATEDFACESET(#100,$,.F.,((1,2,3)),$);\n\
        #102=IFCSHAPEREPRESENTATION(#9,'Body','Tessellation',(#101));\n\
        #103=IFCPRODUCTDEFINITIONSHAPE($,$,(#102));\n\
        #104=IFCWALL('w1',$,'TriWall',$,$,$,#103,$);\n\
        #700=IFCRELAGGREGATES('r',$,$,$,#10,(#104));\n";
    let decoded = IfcCodec
        .decode(
            &mut Cursor::new(synthetic_ifc("IFC4X3_ADD2", "2;1", body)),
            &DecodeOptions::default(),
        )
        .expect("decode IFC");
    assert!(!decoded.ir().model.tessellations.is_empty());
    assert!(decoded.report().geometry_transferred());
}
