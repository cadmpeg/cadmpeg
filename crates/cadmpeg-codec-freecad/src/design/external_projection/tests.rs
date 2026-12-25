// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, PlanarCurve, SketchRelation};

use crate::test_support::test_archive::{assert_valid_document, decode_entries};

/// Minimal `OpenCASCADE` text B-rep holding a single straight edge along
/// `(0, 0, 5) -> (10, 0, 5)` (Edge1, Vertex1, Vertex2).
const LINE_BREP: &str = "\
DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 5 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0

TShapes 3
Ve
1e-07
0 0 5
0 0

0101101
*
Ve
1e-07
10 0 5
0 0

0101101
*
Ed
 1e-07 1 1 0
1  1 0 0 10
0

0101000
+3 0 -2 0 *

+1 0
";

/// Minimal `OpenCASCADE` text B-rep holding a closed circle edge of radius 3
/// centered at `(4, 6, 2)` in a plane parallel to XY (normal `+Z`).
const CIRCLE_BREP: &str = "\
DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
2 4 6 2 0 0 1 1 0 0 0 1 0 3
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0

TShapes 2
Ve
1e-07
7 6 2
0 0

0101101
*
Ed
 1e-07 1 1 0
1  1 0 0 6.283185307179586
0

0101000
+2 0 -2 0 *

+1 0
";

/// Minimal `OpenCASCADE` text B-rep holding a straight edge along `+Z`
/// (`(2, 3, 0) -> (2, 3, 10)`), perpendicular to the XY sketch plane.
const VERTICAL_LINE_BREP: &str = "\
DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 2 3 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0

TShapes 3
Ve
1e-07
2 3 0
0 0

0101101
*
Ve
1e-07
2 3 10
0 0

0101101
*
Ed
 1e-07 1 1 0
1  1 0 0 10
0

0101000
+3 0 -2 0 *

+1 0
";

/// Minimal `OpenCASCADE` text B-rep holding a closed circle tilted 90 degrees
/// (normal `+X`), which does not project to a circle onto the XY plane.
const TILTED_CIRCLE_BREP: &str = "\
DBRep_DrawableShape

CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
2 4 6 2 1 0 0 0 1 0 0 0 1 3
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0

TShapes 2
Ve
1e-07
4 9 2
0 0

0101101
*
Ed
 1e-07 1 1 0
1  1 0 0 6.283185307179586
0

0101000
+2 0 -2 0 *

+1 0
";

fn doc_with_external(sub: &str, constraint: &str) -> String {
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Feature" name="Source" id="1"/>
 <Object type="Sketcher::SketchObject" name="Sketch" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Source"><Properties Count="1">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Source.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Sketch"><Properties Count="4">
  <Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>
  <Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
   <Geometry type="Part::GeomCircle"><Construction value="0"/><Circle CenterX="4" CenterY="6" CenterZ="0" NormalX="0" NormalY="0" NormalZ="1" Radius="1"/></Geometry>
  </GeometryList></Property>
  <Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="{sub}"/></LinkSubList></Property>
  <Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
   {constraint}
  </ConstraintList></Property>
 </Properties></Object>
</ObjectData></Document>"#
    )
}

#[test]
fn projects_uncached_external_line_and_circle_edges_for_endpoint_and_center_constraints() {
    // Coincident between Sketch circle center (0, pos 3) and external circle center (-3, pos 3).
    let circle_doc = doc_with_external(
        "Edge1",
        r#"<Constrain Name="" Type="1" Value="0" First="0" FirstPos="3" Second="-3" SecondPos="3" Third="-2000" ThirdPos="0"/>"#,
    );
    let decoded = decode_entries(&[
        ("Document.xml", circle_doc.as_bytes()),
        ("Source.Shape.brp", CIRCLE_BREP.as_bytes()),
    ])
    .unwrap();
    let ir = decoded.ir();
    assert_valid_document(ir);
    assert!(
        decoded.report().losses.iter().all(|loss| !matches!(
            loss.code.local_code(),
            "design.sketch-locus-unplaced" | "design.sketch-relation-native"
        )),
        "{:?}",
        decoded.report().losses
    );
    let ext = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":external:0"))
        .unwrap();
    let EntityDefinition::Defined { form, solved } = &ext.definition else {
        panic!("{ext:?}");
    };
    assert!(matches!(form.as_ref(), EntityForm::Derived(_)));
    let Some(PlanarCurve::Circle { center, radius }) = solved else {
        panic!("{solved:?}");
    };
    assert!((center.get().u - 4.0).abs() < 1e-9);
    assert!((center.get().v - 6.0).abs() < 1e-9);
    assert!((radius.get() - 3.0).abs() < 1e-9);
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Coincident { .. })));

    // DistanceX between Sketch circle center (0, pos 3) and external line end (-3, pos 2).
    let line_doc = doc_with_external(
        "Edge1",
        r#"<Constrain Name="" Type="7" Value="6" First="0" FirstPos="3" Second="-3" SecondPos="2" Third="-2000" ThirdPos="0"/>"#,
    );
    let decoded = decode_entries(&[
        ("Document.xml", line_doc.as_bytes()),
        ("Source.Shape.brp", LINE_BREP.as_bytes()),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    assert!(
        decoded.report().losses.iter().all(|loss| !matches!(
            loss.code.local_code(),
            "design.sketch-locus-unplaced" | "design.sketch-relation-native"
        )),
        "{:?}",
        decoded.report().losses
    );
    let ext = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":external:0"))
        .unwrap();
    let EntityDefinition::Defined {
        solved: Some(PlanarCurve::Line { start, end }),
        ..
    } = &ext.definition
    else {
        panic!("{ext:?}");
    };
    assert!((start.get().u - 0.0).abs() < 1e-9);
    assert!((end.get().u - 10.0).abs() < 1e-9);
    assert!(decoded
        .ir()
        .design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Distance { .. })));
}

#[test]
fn projects_vertex_and_perpendicular_edge_to_point_and_refuses_tilted_circle() {
    // Vertex1 of LINE_BREP is (0, 0, 5) -> projects to (0, 0).
    let vertex_doc = doc_with_external(
        "Vertex1",
        r#"<Constrain Name="" Type="1" Value="0" First="0" FirstPos="3" Second="-3" SecondPos="1" Third="-2000" ThirdPos="0"/>"#,
    );
    let decoded = decode_entries(&[
        ("Document.xml", vertex_doc.as_bytes()),
        ("Source.Shape.brp", LINE_BREP.as_bytes()),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    let ext = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":external:0"))
        .unwrap();
    assert!(matches!(
        &ext.definition,
        EntityDefinition::Defined {
            solved: Some(PlanarCurve::Point(_)),
            ..
        }
    ));

    // Edge perpendicular to sketch plane projects to a point at (2, 3).
    let vert_edge_doc = doc_with_external(
        "Edge1",
        r#"<Constrain Name="" Type="1" Value="0" First="0" FirstPos="3" Second="-3" SecondPos="1" Third="-2000" ThirdPos="0"/>"#,
    );
    let decoded = decode_entries(&[
        ("Document.xml", vert_edge_doc.as_bytes()),
        ("Source.Shape.brp", VERTICAL_LINE_BREP.as_bytes()),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    assert!(
        decoded.report().losses.iter().all(|loss| !matches!(
            loss.code.local_code(),
            "design.sketch-locus-unplaced" | "design.sketch-relation-native"
        )),
        "{:?}",
        decoded.report().losses
    );
    let ext = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":external:0"))
        .unwrap();
    let EntityDefinition::Defined {
        solved: Some(PlanarCurve::Point(pt)),
        ..
    } = &ext.definition
    else {
        panic!("{ext:?}");
    };
    assert!((pt.get().u - 2.0).abs() < 1e-9);
    assert!((pt.get().v - 3.0).abs() < 1e-9);

    // Tilted circle is refused (solved stays None, emitting unplaced locus loss).
    let tilted_doc = doc_with_external(
        "Edge1",
        r#"<Constrain Name="" Type="1" Value="0" First="0" FirstPos="3" Second="-3" SecondPos="3" Third="-2000" ThirdPos="0"/>"#,
    );
    let decoded = decode_entries(&[
        ("Document.xml", tilted_doc.as_bytes()),
        ("Source.Shape.brp", TILTED_CIRCLE_BREP.as_bytes()),
    ])
    .unwrap();
    assert_valid_document(decoded.ir());
    let ext = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id.as_str().ends_with(":external:0"))
        .unwrap();
    assert!(matches!(
        &ext.definition,
        EntityDefinition::Defined { solved: None, .. }
    ));
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "design.sketch-locus-unplaced"));
}
