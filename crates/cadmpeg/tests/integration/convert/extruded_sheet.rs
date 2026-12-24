// SPDX-License-Identifier: Apache-2.0
//! Convert: a sheet body on an extrusion that states no solved surface.

use std::fs;

use tempfile::tempdir;

use crate::binary_support::{cadmpeg, read_json};

/// A sheet of one face, 10 mm by 10 mm, on the extrusion of a spline that no
/// edge uses.
const EXTRUDED_SHEET: &str = "\
ISO-10303-21;
HEADER;
FILE_DESCRIPTION((''),'2;1');
FILE_NAME('','',(''),(''),'','','');
FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));
ENDSEC;
DATA;
#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(3.,4.,0.));
#3=CARTESIAN_POINT('',(6.,-4.,0.));
#4=CARTESIAN_POINT('',(10.,0.,0.));
#5=CARTESIAN_POINT('',(0.,0.,10.));
#6=CARTESIAN_POINT('',(3.,4.,10.));
#7=CARTESIAN_POINT('',(6.,-4.,10.));
#8=CARTESIAN_POINT('',(10.,0.,10.));
#9=CARTESIAN_POINT('',(0.,0.,-5.));
#10=CARTESIAN_POINT('',(3.,4.,-5.));
#11=CARTESIAN_POINT('',(6.,-4.,-5.));
#12=CARTESIAN_POINT('',(10.,0.,-5.));
#13=B_SPLINE_CURVE_WITH_KNOTS('',3,(#1,#2,#3,#4),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#14=B_SPLINE_CURVE_WITH_KNOTS('',3,(#5,#6,#7,#8),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#15=B_SPLINE_CURVE_WITH_KNOTS('',3,(#9,#10,#11,#12),.UNSPECIFIED.,.F.,.F.,(4,4),(0.,1.),.UNSPECIFIED.);
#16=DIRECTION('',(0.,0.,1.));
#17=VECTOR('',#16,1.);
#18=SURFACE_OF_LINEAR_EXTRUSION('',#15,#17);
#19=LINE('',#1,#17);
#20=LINE('',#4,#17);
#21=VERTEX_POINT('',#1);
#22=VERTEX_POINT('',#4);
#23=VERTEX_POINT('',#5);
#24=VERTEX_POINT('',#8);
#25=EDGE_CURVE('',#21,#22,#13,.T.);
#26=EDGE_CURVE('',#22,#24,#20,.T.);
#27=EDGE_CURVE('',#23,#24,#14,.T.);
#28=EDGE_CURVE('',#21,#23,#19,.T.);
#29=ORIENTED_EDGE('',*,*,#25,.T.);
#30=ORIENTED_EDGE('',*,*,#26,.T.);
#31=ORIENTED_EDGE('',*,*,#27,.F.);
#32=ORIENTED_EDGE('',*,*,#28,.F.);
#33=EDGE_LOOP('',(#29,#30,#31,#32));
#34=FACE_OUTER_BOUND('',#33,.T.);
#35=ADVANCED_FACE('',(#34),#18,.T.);
#36=OPEN_SHELL('',(#35));
#37=SHELL_BASED_SURFACE_MODEL('sheet',(#36));
#38=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#39=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#40=(NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT());
#41=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#38,'distance_accuracy_value','');
#42=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#41)) \
GLOBAL_UNIT_ASSIGNED_CONTEXT((#38,#39,#40)) REPRESENTATION_CONTEXT('',''));
#43=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#37),#42);
#44=APPLICATION_CONTEXT('mechanical design');
#45=PRODUCT_CONTEXT('',#44,'mechanical');
#46=PRODUCT('part','part','',(#45));
#47=PRODUCT_DEFINITION_FORMATION('','',#46);
#48=PRODUCT_DEFINITION_CONTEXT('part definition',#44,'design');
#49=PRODUCT_DEFINITION('design','',#47,#48);
#50=PRODUCT_DEFINITION_SHAPE('','',#49);
#51=SHAPE_DEFINITION_REPRESENTATION(#50,#43);
ENDSEC;
END-ISO-10303-21;
";

#[test]
fn a_step_sheet_on_an_extruded_surface_keeps_its_body_in_sldprt() {
    let dir = tempdir().unwrap();
    let [input, output, report, decoded] = [
        "sheet.step",
        "sheet.sldprt",
        "report.json",
        "sheet.cadir.json",
    ]
    .map(|name| dir.path().join(name));
    fs::write(&input, EXTRUDED_SHEET).unwrap();
    cadmpeg()
        .args([
            "convert",
            input.to_str().unwrap(),
            "-o",
            output.to_str().unwrap(),
            "--report",
            report.to_str().unwrap(),
        ])
        .assert()
        .success();
    cadmpeg()
        .args([
            "dump",
            output.to_str().unwrap(),
            "-o",
            decoded.to_str().unwrap(),
        ])
        .assert()
        .success();
    let report: serde_json::Value = read_json(report);
    let decoded: serde_json::Value = read_json(decoded);
    for arena in ["bodies", "faces", "procedural_surfaces"] {
        assert_eq!(
            decoded["geometry"][arena].as_array().map(Vec::len),
            Some(1),
            "{arena}: {:#}",
            report["export"]["losses"]
        );
    }
}
