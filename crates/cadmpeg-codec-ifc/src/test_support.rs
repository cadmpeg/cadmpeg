// SPDX-License-Identifier: Apache-2.0
//! Synthetic clean-room IFC and IFCZIP fixtures for unit and integration tests.

use std::io::{Cursor, Write};

use zip::write::SimpleFileOptions;
use zip::ZipWriter;

/// Minimal synthetic IFC4 Part 21 exchange with project, spatial hierarchy,
/// SI units, application, product, geometry, and property entities.
pub(crate) fn synthetic_ifc(schema: &str, impl_level: &str, body: &str) -> Vec<u8> {
    format!(
        "ISO-10303-21;\n\
         HEADER;\n\
         FILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'{impl_level}');\n\
         FILE_NAME('sample.ifc','2026-01-01T00:00:00',('Author'),('Org'),'Preproc','OriginSys','None');\n\
         FILE_SCHEMA(('{schema}'));\n\
         ENDSEC;\n\
         DATA;\n\
         {body}\
         ENDSEC;\n\
         END-ISO-10303-21;\n"
    )
    .into_bytes()
}

/// Synthetic IFC exchange carrying a representative building hierarchy and entities.
pub(crate) fn rich_ifc(schema: &str) -> Vec<u8> {
    synthetic_ifc(
        schema,
        "2;1",
        "#1=IFCORGANIZATION($,'ExampleOrg',$,$,$);\n\
         #2=IFCAPPLICATION(#1,'1.0','ExampleApp','EXAPP');\n\
         #3=IFCSIUNIT(*,.LENGTHUNIT.,.MILLI.,.METRE.);\n\
         #4=IFCSIUNIT(*,.AREAUNIT.,$,.SQUARE_METRE.);\n\
         #5=IFCSIUNIT(*,.PLANEANGLEUNIT.,$,.RADIAN.);\n\
         #6=IFCCONVERSIONBASEDUNIT(#7,.PLANEANGLEUNIT.,'DEGREE',#8);\n\
         #9=IFCUNITASSIGNMENT((#3,#4,#5));\n\
         #10=IFCPROJECT('0123456789abcdef012345',$,'Sample Project','Demo building',$,$,$,(#11),#9);\n\
         #12=IFCSITE('site-guid-000000000001',$,'Main Site',$,$,$,$,$,.ELEMENT.,$,$,$,$,$);\n\
         #13=IFCBUILDING('bldg-guid-000000000001',$,'Main Building',$,$,$,$,$,.ELEMENT.,$,$,$);\n\
         #14=IFCBUILDINGSTOREY('stry-guid-000000000001',$,'Ground Floor',$,$,$,$,$,.ELEMENT.,0.);\n\
         #15=IFCSPACE('spce-guid-000000000001',$,'Room 101',$,$,$,$,$,.ELEMENT.,.INTERNAL.,$);\n\
         #16=IFCEXTRUDEDAREASOLID(#17,#18,#19,3000.);\n\
         #20=IFCSHAPEREPRESENTATION(#11,'Body','SweptSolid',(#16));\n\
         #21=IFCPRODUCTDEFINITIONSHAPE($,$,(#20));\n\
         #22=IFCWALL('wall-guid-000000000001',$,'Wall-1',$,$,$,#21,'tag-1');\n\
         #23=IFCPROPERTYSET('pset-guid-000000000001',$,'Pset_WallCommon',$,());\n\
         #24=IFCRELCONTAINEDINSPATIALSTRUCTURE('rel1-guid-000000000001',$,$,$,(#22),#14);\n\
         #25=IFCRELAGGREGATES('rel2-guid-000000000001',$,$,$,#10,(#12));\n",
    )
}

/// Synthetic `ifcXML` document carrying a standard schema namespace.
pub(crate) fn synthetic_ifcxml() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="utf-8"?>
<ifc:ifcXML xmlns:ifc="http://www.buildingsmart-tech.org/ifcXML/IFC4/Add2" id="uos_1">
  <header>
    <time_stamp>2026-01-01T00:00:00</time_stamp>
  </header>
</ifc:ifcXML>
"#
    .to_vec()
}

/// Synthetic STEP AP242 Part 21 exchange used to verify detection separation.
pub(crate) fn synthetic_step_ap242() -> Vec<u8> {
    b"ISO-10303-21;\n\
      HEADER;\n\
      FILE_DESCRIPTION(('STEP test'),'2;1');\n\
      FILE_NAME('part.stp','2026-01-01T00:00:00',(''),(''),'','','');\n\
      FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\n\
      ENDSEC;\n\
      DATA;\n\
      #1=CARTESIAN_POINT('',(0.,0.,0.));\n\
      ENDSEC;\n\
      END-ISO-10303-21;\n"
        .to_vec()
}

/// Builds an in-memory ZIP archive with the given `(name, bytes)` members.
pub(crate) fn make_zip(members: &[(&str, &[u8])]) -> Vec<u8> {
    let mut buf = Vec::new();
    {
        let mut writer = ZipWriter::new(Cursor::new(&mut buf));
        let options = SimpleFileOptions::default();
        for &(name, data) in members {
            writer.start_file(name, options).expect("start zip entry");
            writer.write_all(data).expect("write zip entry");
        }
        writer.finish().expect("finish zip");
    }
    buf
}
