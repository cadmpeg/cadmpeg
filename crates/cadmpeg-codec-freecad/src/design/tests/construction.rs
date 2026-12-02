// SPDX-License-Identifier: Apache-2.0
//! Design construction transfer unit tests.

use crate::test_support::assert_native_feature_losses as assert_losses;
use crate::test_support::test_archive::{archive, archive_entries, assert_valid_document};
use crate::{test_support::non_placement_losses, FcstdCodec};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;
mod binders;
const RETAINED: &str = "feature.native-kind-retained";

fn scale_factors(result: &cadmpeg_ir::codec::DecodeResult, name: &str) -> Vec<f64> {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::body::{ScaleFactors, TransformStep};
    use cadmpeg_ir::design::ops::shared::Locus;
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let FeatureOperation::TransformBodies(transform) = &feature.definition.operation else {
        panic!("{name}")
    };
    let [TransformStep::Scale {
        center: Some(Locus::Point(center)),
        factors: Some(factors),
    }] = transform.transformation.steps.as_slice()
    else {
        panic!("scale")
    };
    assert_eq!(
        center.resolved.as_ref().unwrap().get(),
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0)
    );
    let value = |dimension: &Dimension<cadmpeg_ir::scalar::NonZeroReal>| match dimension {
        Dimension::Literal(value) => value.get(),
        Dimension::Parameter(id) | Dimension::Negated(id) => {
            let parameter = result
                .ir()
                .design
                .parameters
                .iter()
                .find(|parameter| &parameter.id == id)
                .unwrap();
            let Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) =
                &parameter.value
            else {
                panic!("factor")
            };
            if matches!(dimension, Dimension::Negated(_)) {
                -value.get()
            } else {
                value.get()
            }
        }
    };
    match factors {
        ScaleFactors::Uniform(factor) => vec![value(factor)],
        ScaleFactors::PerAxis { factors, .. } => factors
            .iter()
            .map(|factor| value(factor.as_ref().unwrap()))
            .collect(),
    }
}

#[test]
fn transfers_partdesign_refine_and_fuzzy_post_processing() {
    use cadmpeg_ir::design::feature::{FeatureOperation as Operation, FuzzyTolerance};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="PartDesign::AdditiveBox" name="Automatic" id="1"/>
 <Object type="PartDesign::AdditiveBox" name="Explicit" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Automatic"><Properties Count="5">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Refine" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloatConstraint"><Float value="-0.5"/></Property>
 </Properties></Object>
 <Object name="Explicit"><Properties Count="5">
  <Property name="Length" type="App::PropertyLength"><Float value="4"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="5"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="6"/></Property>
  <Property name="Refine" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloatConstraint"><Float value="0.01"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("PartDesign post-processing");
    let definition = |name: &str| {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .definition
    };
    let automatic = definition("Automatic");
    assert!(matches!(automatic.operation, Operation::Primitive(_)));
    assert_eq!(automatic.refine, Some(true));
    assert!(matches!(
        automatic.fuzzy_tolerance,
        Some(FuzzyTolerance::Automatic)
    ));
    let explicit = definition("Explicit");
    assert!(matches!(explicit.operation, Operation::Primitive(_)));
    assert_eq!(explicit.refine, Some(false));
    let Some(FuzzyTolerance::Explicit(value)) = &explicit.fuzzy_tolerance else {
        panic!("explicit tolerance")
    };
    match value {
        cadmpeg_ir::design::dimension::Dimension::Literal(value) => assert_eq!(value.get(), 0.01),
        cadmpeg_ir::design::dimension::Dimension::Parameter(id) => assert!(result.ir().design.parameters.iter().any(|p| &p.id == id && matches!(&p.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 0.01))),
        cadmpeg_ir::design::dimension::Dimension::Negated(_) => panic!("negative tolerance"),
    }
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn retains_native_for_malformed_post_process_controls() {
    use cadmpeg_ir::design::feature::{FeatureOperation as Operation, FuzzyTolerance};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
 <Object type="PartDesign::AdditiveBox" name="Absent" id="1"/>
 <Object type="PartDesign::AdditiveBox" name="FuzzyOnly" id="2"/>
 <Object type="PartDesign::AdditiveBox" name="RefineOnly" id="3"/>
 <Object type="PartDesign::AdditiveBox" name="WrongRefine" id="4"/>
 <Object type="PartDesign::AdditiveBox" name="WrongFuzzy" id="5"/>
 <Object type="PartDesign::AdditiveBox" name="NestedFuzzy" id="6"/>
 <Object type="PartDesign::AdditiveBox" name="DuplicateFuzzy" id="7"/>
 <Object type="PartDesign::AdditiveBox" name="NonFiniteFuzzy" id="8"/>
</Objects>
<ObjectData Count="8">
 <Object name="Absent"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
 </Properties></Object>
 <Object name="FuzzyOnly"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloatConstraint"><Float value="0.01"/></Property>
 </Properties></Object>
 <Object name="RefineOnly"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Refine" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="WrongRefine"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Refine" type="App::PropertyInteger"><Integer value="1"/></Property>
 </Properties></Object>
 <Object name="WrongFuzzy"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloat"><Float value="0.01"/></Property>
 </Properties></Object>
 <Object name="NestedFuzzy"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloatConstraint"><Wrapper><Float value="0.01"/></Wrapper></Property>
 </Properties></Object>
 <Object name="DuplicateFuzzy"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloatConstraint"><Float value="0.01"/><Float value="0.02"/></Property>
 </Properties></Object>
 <Object name="NonFiniteFuzzy"><Properties Count="4">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="2"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="FuzzyTolerance" type="App::PropertyFloatConstraint"><Float value="NaN"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("post-processing control admission");
    let definition = |name: &str| {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .definition
    };
    assert!(matches!(
        definition("Absent").operation,
        Operation::Primitive(_)
    ));
    assert_eq!(definition("Absent").refine, None);
    assert_eq!(definition("Absent").fuzzy_tolerance, None);
    assert!(matches!(
        definition("FuzzyOnly").operation,
        Operation::Primitive(_)
    ));
    assert!(matches!(
        definition("FuzzyOnly").fuzzy_tolerance,
        Some(FuzzyTolerance::Explicit(_))
    ));
    assert_eq!(definition("FuzzyOnly").refine, None);
    assert!(matches!(
        definition("RefineOnly").operation,
        Operation::Primitive(_)
    ));
    assert_eq!(definition("RefineOnly").refine, Some(true));
    assert_eq!(definition("RefineOnly").fuzzy_tolerance, None);
    for name in [
        "WrongRefine",
        "WrongFuzzy",
        "NestedFuzzy",
        "DuplicateFuzzy",
        "NonFiniteFuzzy",
    ] {
        assert!(
            matches!(&definition(name).operation, Operation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::AdditiveBox")
        );
    }
    assert_losses(
        &result,
        &[
            "WrongRefine",
            "WrongFuzzy",
            "NestedFuzzy",
            "DuplicateFuzzy",
            "NonFiniteFuzzy",
        ],
        RETAINED,
        true,
    );
}

#[test]
pub(crate) fn transfers_part_construction_geometry_features() {
    use cadmpeg_core::{json, serde_erase};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
 <Object type="Part::Vertex" name="Vertex" id="1"/>
 <Object type="Part::Line" name="Line" id="2"/>
 <Object type="Part::Circle" name="Circle" id="3"/>
 <Object type="Part::Ellipse" name="Ellipse" id="4"/>
 <Object type="Part::Polygon" name="Polyline" id="5"/>
 <Object type="Part::RegularPolygon" name="Regular" id="6"/>
 <Object type="Part::Plane" name="Plane" id="7"/>
 <Object type="Part::Face" name="Face" id="8"/>
</Objects>
<ObjectData Count="8">
 <Object name="Vertex"><Properties Count="3"><Property name="X" type="App::PropertyDistance"><Float value="1"/></Property><Property name="Y" type="App::PropertyDistance"><Float value="2"/></Property><Property name="Z" type="App::PropertyDistance"><Float value="3"/></Property></Properties></Object>
 <Object name="Line"><Properties Count="6"><Property name="X1" type="App::PropertyDistance"><Float value="0"/></Property><Property name="Y1" type="App::PropertyDistance"><Float value="1"/></Property><Property name="Z1" type="App::PropertyDistance"><Float value="2"/></Property><Property name="X2" type="App::PropertyDistance"><Float value="3"/></Property><Property name="Y2" type="App::PropertyDistance"><Float value="4"/></Property><Property name="Z2" type="App::PropertyDistance"><Float value="5"/></Property></Properties></Object>
 <Object name="Circle"><Properties Count="3"><Property name="Radius" type="App::PropertyLength"><Float value="4"/></Property><Property name="Angle0" type="App::PropertyAngle"><Float value="30"/></Property><Property name="Angle1" type="App::PropertyAngle"><Float value="300"/></Property></Properties></Object>
 <Object name="Ellipse"><Properties Count="4"><Property name="MajorRadius" type="App::PropertyLength"><Float value="6"/></Property><Property name="MinorRadius" type="App::PropertyLength"><Float value="2"/></Property><Property name="Angle1" type="App::PropertyAngle"><Float value="15"/></Property><Property name="Angle2" type="App::PropertyAngle"><Float value="270"/></Property></Properties></Object>
 <Object name="Polyline"><Properties Count="2"><Property name="Nodes" type="App::PropertyVectorList"><VectorList file="Nodes"/></Property><Property name="Close" type="App::PropertyBool"><Bool value="true"/></Property></Properties></Object>
 <Object name="Regular"><Properties Count="2"><Property name="Polygon" type="App::PropertyInteger"><Integer value="7"/></Property><Property name="Circumradius" type="App::PropertyLength"><Float value="8"/></Property></Properties></Object>
 <Object name="Plane"><Properties Count="2"><Property name="Length" type="App::PropertyLength"><Float value="9"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property></Properties></Object>
 <Object name="Face"><Properties Count="2"><Property name="Sources" type="App::PropertyLinkList"><LinkList count="2"><Link value="Line"/><Link value="Circle"/></LinkList></Property><Property name="FaceMakerClass" type="App::PropertyString"><String value="Part::FaceMakerUnified"/></Property></Properties></Object>
</ObjectData></Document>"#;
    let mut nodes = Vec::new();
    nodes.extend_from_slice(&3_u32.to_le_bytes());
    let points: &[(f64, f64, f64)] = &[(0.0, 0.0, 0.0), (2.0, 0.0, 0.0), (1.0, 1.0, 0.0)];
    for (x, y, z) in points {
        nodes.extend_from_slice(&x.to_le_bytes());
        nodes.extend_from_slice(&y.to_le_bytes());
        nodes.extend_from_slice(&z.to_le_bytes());
    }
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document.as_bytes()),
                ("Nodes", &nodes),
            ])),
            &DecodeOptions::default(),
        )
        .expect("Part construction geometry");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let operation =
        |name: &str| serde_erase::json::to_value(&feature(name).definition.operation).unwrap();
    assert_eq!(
        operation("Vertex")["value"]["definition"]["value"]["resolved"],
        json!({"x":1.0,"y":2.0,"z":3.0})
    );
    let line = operation("Line");
    assert_eq!(
        line["value"]["definition"]["value"]["resolved"]["start"],
        json!({"x":0.0,"y":1.0,"z":2.0})
    );
    assert_eq!(
        line["value"]["definition"]["value"]["resolved"]["end"],
        json!({"x":3.0,"y":4.0,"z":5.0})
    );
    let ellipse = operation("Ellipse");
    assert_eq!(ellipse["kind"], "unresolved");
    for name in ["MajorRadius", "MinorRadius", "Angle1", "Angle2"] {
        assert!(
            ellipse["value"]["native_options"]
                .get(format!("fcstd:{name}"))
                .is_some(),
            "{name}"
        );
    }
    let polyline = operation("Polyline");
    let nodes = &polyline["value"]["native_options"]["fcstd:Nodes"]["value"];
    assert_eq!(nodes.as_array().unwrap().len(), 3);
    assert_eq!(nodes[2]["value"], json!({"x":1.0,"y":1.0,"z":0.0}));
    assert_eq!(
        polyline["value"]["native_options"]["fcstd:Close"]["value"]["value"],
        true
    );
    assert_eq!(operation("Plane")["value"]["shape"]["kind"], "plane");
    assert_eq!(operation("Face")["kind"], "patch");
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (owner, name, text) in [
        ("Circle", "Radius", "4"),
        ("Circle", "Angle0", "30"),
        ("Circle", "Angle1", "300"),
        ("Regular", "Polygon", "7"),
        ("Regular", "Circumradius", "8"),
        ("Plane", "Length", "9"),
        ("Plane", "Width", "10"),
        ("Face", "FaceMakerClass", "Part::FaceMakerUnified"),
    ] {
        assert!(
            properties
                .iter()
                .any(|property| property.owner.ends_with(&format!("#{owner}"))
                    && property.name == name
                    && property.xml.text().contains(text)),
            "{owner}.{name}"
        );
    }
    let sources = properties
        .iter()
        .find(|property| property.owner.ends_with("#Face") && property.name == "Sources")
        .unwrap();
    assert_eq!(
        sources
            .links()
            .iter()
            .flatten()
            .filter_map(|link| link.object())
            .collect::<Vec<_>>(),
        ["fcstd:native:object#Line", "fcstd:native:object#Circle"]
    );
    assert!(result.report().losses.is_empty());
}

#[test]
fn rejects_nested_polygon_vector_list_root() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Polygon" name="Polygon" id="1"/></Objects>
<ObjectData Count="1"><Object name="Polygon"><Properties Count="2">
<Property name="Nodes" type="App::PropertyVectorList"><Wrapper><VectorList file="Nodes"/></Wrapper></Property>
<Property name="Close" type="App::PropertyBool"><Bool value="false"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let mut nodes = Vec::new();
    nodes.extend_from_slice(&2_u32.to_le_bytes());
    let points: &[(f64, f64, f64)] = &[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)];
    for (x, y, z) in points {
        nodes.extend_from_slice(&x.to_le_bytes());
        nodes.extend_from_slice(&y.to_le_bytes());
        nodes.extend_from_slice(&z.to_le_bytes());
    }
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document.as_bytes()),
                ("Nodes", &nodes),
            ])),
            &DecodeOptions::default(),
        )
        .expect("native fallback for nested vector list");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Polygon"))
        .expect("polygon feature");
    assert!(matches!(
        feature.definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Native { .. }
    ));
}

#[test]
fn rejects_malformed_polygon_vector_list_side_streams() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Polygon" name="Polygon" id="1"/></Objects>
<ObjectData Count="1"><Object name="Polygon"><Properties Count="2">
<Property name="Nodes" type="App::PropertyVectorList"><VectorList file="Nodes"/></Property>
<Property name="Close" type="App::PropertyBool"><Bool value="false"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let encode = |points: &[(f64, f64, f64)]| {
        let mut bytes = Vec::with_capacity(4 + points.len() * 24);
        bytes.extend_from_slice(
            &(u32::try_from(points.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        for (x, y, z) in points {
            bytes.extend_from_slice(&x.to_le_bytes());
            bytes.extend_from_slice(&y.to_le_bytes());
            bytes.extend_from_slice(&z.to_le_bytes());
        }
        bytes
    };
    let mut trailing = encode(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]);
    trailing.push(0xaa);
    let mut non_finite = encode(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]);
    non_finite[4 + 24..4 + 32].copy_from_slice(&f64::NAN.to_le_bytes());

    for nodes in [trailing, non_finite] {
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive_entries(&[
                    ("Document.xml", document.as_bytes()),
                    ("Nodes", &nodes),
                ])),
                &DecodeOptions::default(),
            )
            .expect("native fallback for malformed vector side stream");
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Polygon"))
            .expect("polygon feature");
        assert!(matches!(
            feature.definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Native { .. }
        ));
    }

    let document_with_unowned_entry = document.replace(
        "<VectorList file=\"Nodes\"/>",
        "<VectorList file=\"Nodes\"/><Extra file=\"Other\"/>",
    );
    let nodes = encode(&[(0.0, 0.0, 0.0), (1.0, 0.0, 0.0)]);
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document_with_unowned_entry.as_bytes()),
                ("Nodes", &nodes),
                ("Other", &[]),
            ])),
            &DecodeOptions::default(),
        )
        .expect("native fallback for unowned vector side stream");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Polygon"))
        .expect("polygon feature");
    assert!(matches!(
        feature.definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Native { .. }
    ));
}

#[test]
fn transfers_uniform_and_anisotropic_part_scale() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="Source" id="1"/>
 <Object type="Part::Scale" name="Uniform" id="2"/>
 <Object type="Part::Scale" name="Anisotropic" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Source"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="1"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
 <Object name="Uniform"><Properties Count="3">
  <Property name="Base" type="App::PropertyLink"><Link value="Source"/></Property>
  <Property name="Uniform" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UniformScale" type="App::PropertyFloat"><Float value="-2"/></Property>
 </Properties></Object>
 <Object name="Anisotropic"><Properties Count="5">
  <Property name="Base" type="App::PropertyLink"><Link value="Source"/></Property>
  <Property name="Uniform" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="XScale" type="App::PropertyFloat"><Float value="2"/></Property>
  <Property name="YScale" type="App::PropertyFloat"><Float value="3"/></Property>
  <Property name="ZScale" type="App::PropertyFloat"><Float value="4"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("Part scale");
    assert_eq!(scale_factors(&result, "Uniform"), [-2.0]);
    assert_eq!(scale_factors(&result, "Anisotropic"), [2.0, 3.0, 4.0]);
}

#[test]
fn distinguishes_absent_and_malformed_part_scale_uniform_flag() {
    fn document(uniform_property: Option<&str>) -> String {
        let uniform = uniform_property.unwrap_or_default();
        let count = 5 + usize::from(!uniform.is_empty());
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Box" name="Source"/><Object type="Part::Scale" name="Scale"/></Objects>
<ObjectData Count="2"><Object name="Source"><Properties Count="3">
<Property name="Length" type="App::PropertyLength"><Float value="1"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="1"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="1"/></Property>
</Properties></Object>
<Object name="Scale"><Properties Count="{count}">
<Property name="Base" type="App::PropertyLink"><Link value="Source"/></Property>
{uniform}
<Property name="UniformScale" type="App::PropertyFloat"><Float value="2"/></Property>
<Property name="XScale" type="App::PropertyFloat"><Float value="3"/></Property>
<Property name="YScale" type="App::PropertyFloat"><Float value="4"/></Property>
<Property name="ZScale" type="App::PropertyFloat"><Float value="5"/></Property>
</Properties></Object></ObjectData></Document>"#
        )
    }

    let absent = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document(None))),
            &DecodeOptions::default(),
        )
        .expect("absent Part scale flag");
    assert_eq!(scale_factors(&absent, "Scale"), [2.0]);
    assert_valid_document(absent.ir());

    let valid =
        r#"<Property name="Uniform" type="App::PropertyBool"><Bool value="false"/></Property>"#;
    let valid = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document(Some(valid)))),
            &DecodeOptions::default(),
        )
        .expect("valid Part scale flag");
    assert_eq!(scale_factors(&valid, "Scale"), [3.0, 4.0, 5.0]);
    assert_valid_document(valid.ir());

    let malformed_values = [
        r#"<Property name="TARGET" type="App::PropertyString"><String value="false"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyInteger"><Integer value="0"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Bool value="1"/></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Wrapper><Bool value="false"/></Wrapper></Property>"#,
        r#"<Property name="TARGET" type="App::PropertyBool"><Bool value="false"/><Bool value="true"/></Property>"#,
    ];
    for malformed in malformed_values {
        let replacement = malformed.replace("TARGET", "Uniform");
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document(Some(&replacement)))),
                &DecodeOptions::default(),
            )
            .expect("malformed Part scale flag");
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Scale"))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, cadmpeg_ir::design::feature::FeatureOperation::Native { kind, .. } if kind.as_str() == "fcstd:Part::Scale")
        );
        assert_eq!(non_placement_losses(result.report()).len(), 1);
        assert_valid_document(result.ir());
    }
}

#[test]
fn transfers_part_compound_refine_and_reverse_operations() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::options::BooleanOp;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="7">
 <Object type="Part::Box" name="A" id="1"/>
 <Object type="Part::Box" name="B" id="2"/>
 <Object type="Part::Compound" name="Compound" id="3"/>
 <Object type="Part::Compound2" name="Compound2" id="4"/>
 <Object type="Part::Refine" name="Refine" id="5"/>
 <Object type="Part::Reverse" name="Reverse" id="6"/>
 <Object type="Part::Compound" name="CachedCompound" id="7"/>
</Objects>
<ObjectData Count="7">
 <Object name="A"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="B"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
 <Object name="Compound"><Properties Count="1"><Property name="Links" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property></Properties></Object>
 <Object name="Compound2"><Properties Count="1"><Property name="Links" type="App::PropertyLinkList"><LinkList count="2"><Link value="B"/><Link value="A"/></LinkList></Property></Properties></Object>
 <Object name="Refine"><Properties Count="1"><Property name="Source" type="App::PropertyLink"><Link value="Compound"/></Property></Properties></Object>
 <Object name="Reverse"><Properties Count="1"><Property name="Source" type="App::PropertyLink"><Link value="Refine"/></Property></Properties></Object>
 <Object name="CachedCompound"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"/></Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("derived Part shapes");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    for (name, expected) in [("Compound", ["A", "B"]), ("Compound2", ["B", "A"])] {
        let Operation::Combine(combine) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert_eq!(combine.op, Some(BooleanOp::Compound));
        let Picks::Named(picks) = &combine.tools.picks else {
            panic!("members")
        };
        for (pick, expected) in picks.as_slice().iter().zip(expected) {
            assert!(
                matches!(&pick.target, PickTarget::FeatureResult(id) if id == &feature(expected).id)
            );
        }
        assert_eq!(picks.as_slice().len(), 2);
    }
    for (name, source, reversed) in [
        ("Refine", "Compound", None),
        ("Reverse", "Refine", Some(true)),
    ] {
        let Operation::Extract(extract) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert_eq!(extract.reversed, reversed);
        let Picks::Named(picks) = &extract.source.picks else {
            panic!("source")
        };
        assert!(
            matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::FeatureResult(id) if id == &feature(source).id))
        );
    }
    assert_eq!(feature("Refine").definition.refine, Some(true));
    assert!(matches!(
        feature("CachedCompound").definition.operation,
        Operation::Stored { .. }
    ));
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn transfers_part_ruled_surface_and_section_intersection() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="First" id="1"/>
 <Object type="Part::Box" name="Second" id="2"/>
 <Object type="Part::RuledSurface" name="Ruled" id="3"/>
 <Object type="Part::Section" name="Section" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="First"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Second"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
 <Object name="Ruled"><Properties Count="3">
  <Property name="Curve1" type="App::PropertyLinkSub"><LinkSub value="First" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Curve2" type="App::PropertyLinkSub"><LinkSub value="Second" count="1"><Sub value="Wire1"/></LinkSub></Property>
  <Property name="Orientation" type="App::PropertyEnumeration"><Integer value="2"/></Property>
 </Properties></Object>
 <Object name="Section"><Properties Count="3">
  <Property name="Base" type="App::PropertyLink"><Link value="First"/></Property>
  <Property name="Tool" type="App::PropertyLink"><Link value="Second"/></Property>
  <Property name="Approximation" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("Part surface constructions");
    let operation = |name: &str| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        cadmpeg_core::serde_erase::json::to_value(&feature.definition.operation).unwrap()
    };
    let ruled = operation("Ruled");
    assert_eq!(ruled["kind"], "loft");
    assert_eq!(ruled["value"]["sections"].as_array().unwrap().len(), 2);
    assert_eq!(ruled["value"]["sections"][1]["flip"]["value"], true);
    let section = operation("Section");
    assert_eq!(section["value"]["definition"]["kind"], "intersection");
    for (side, target) in [("first", "First"), ("second", "Second")] {
        assert_eq!(
            section["value"]["definition"]["value"][side]["picks"]["value"][0]["target"]["value"],
            format!("fcstd:design:feature#{target}")
        );
    }
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (name, target, sub) in [("Curve1", "First", "Edge1"), ("Curve2", "Second", "Wire1")] {
        let link = properties
            .iter()
            .find(|property| property.owner.ends_with("#Ruled") && property.name == name)
            .unwrap()
            .links()[0]
            .as_ref()
            .unwrap();
        assert!(link.object().unwrap().ends_with(&format!("#{target}")));
        assert_eq!(link.subelements(), [sub]);
    }
    assert!(properties
        .iter()
        .any(|property| property.owner.ends_with("#Section")
            && property.name == "Approximation"
            && property.xml.text().contains("true")));
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn transfers_standalone_part_mirror_plane_semantics() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::shared::PatternLayout;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3">
 <Object type="Part::Box" name="Source" id="1"/>
 <Object type="Part::Box" name="PlaneCarrier" id="2"/>
 <Object type="Part::Mirroring" name="Mirror" id="3"/>
</Objects>
<ObjectData Count="3">
 <Object name="Source"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="3"/></Property></Properties></Object>
 <Object name="PlaneCarrier"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="4"/></Property><Property name="Width" type="App::PropertyLength"><Float value="5"/></Property><Property name="Height" type="App::PropertyLength"><Float value="6"/></Property></Properties></Object>
 <Object name="Mirror"><Properties Count="4">
  <Property name="Source" type="App::PropertyLink"><Link value="Source"/></Property>
 <Property name="Base" type="App::PropertyVector"><PropertyVector valueX="1" valueY="2" valueZ="3"/></Property>
 <Property name="Normal" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="4"/></Property>
  <Property name="MirrorPlane" type="App::PropertyLinkSub"><LinkSub value="PlaneCarrier" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("standalone Part mirror");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Mirror"))
        .unwrap();
    let Operation::Pattern(pattern) = &feature.definition.operation else {
        panic!("mirror")
    };
    let PatternLayout::Mirror(layout) = &pattern.layout else {
        panic!("mirror plane")
    };
    let plane = layout.plane.resolved.as_ref().unwrap();
    assert_eq!(
        plane.origin.get(),
        cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0)
    );
    assert_eq!(
        *plane.normal.as_raw(),
        cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)
    );
    assert!(!layout.plane.inputs.is_empty());
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (name, target) in [("Source", "Source"), ("MirrorPlane", "PlaneCarrier")] {
        assert!(properties
            .iter()
            .any(|property| property.owner.ends_with("#Mirror")
                && property.name == name
                && property.links().iter().flatten().any(|link| link
                    .object()
                    .is_some_and(|object| object.ends_with(&format!("#{target}"))))));
    }
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn transfers_part_projection_on_surface_construction() {
    use cadmpeg_core::json;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="First" id="1"/>
 <Object type="Part::Box" name="Second" id="2"/>
 <Object type="Part::Box" name="Support" id="3"/>
 <Object type="Part::ProjectOnSurface" name="Projection" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="First"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Second"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
 <Object name="Support"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="3"/></Property><Property name="Width" type="App::PropertyLength"><Float value="3"/></Property><Property name="Height" type="App::PropertyLength"><Float value="3"/></Property></Properties></Object>
 <Object name="Projection"><Properties Count="6">
  <Property name="Projection" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="First" sub="Wire1"/><Link obj="Second" sub="Face2"/></LinkSubList></Property>
  <Property name="SupportFace" type="App::PropertyLinkSub"><LinkSub value="Support" count="1"><Sub value="Face1"/></LinkSub></Property>
 <Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="5"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="8"/></Property>
  <Property name="Offset" type="App::PropertyDistance"><Float value="-1.5"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("projection on surface");
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Projection"))
        .unwrap();
    let operation =
        cadmpeg_core::serde_erase::json::to_value(&feature.definition.operation).unwrap();
    let projection = &operation["value"]["definition"];
    assert_eq!(projection["kind"], "projection");
    assert_eq!(
        projection["value"]["direction"]["value"]["resolved"],
        json!({"x":0.0,"y":0.0,"z":1.0})
    );
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    for (name, value) in [("Mode", "1"), ("Height", "8"), ("Offset", "-1.5")] {
        assert!(properties
            .iter()
            .any(|property| property.owner.ends_with("#Projection")
                && property.name == name
                && property.xml.text().contains(value)));
    }
    let sources = properties
        .iter()
        .find(|property| property.owner.ends_with("#Projection") && property.name == "Projection")
        .unwrap();
    assert_eq!(sources.links().len(), 2);
    assert_eq!(
        sources.links()[0].as_ref().unwrap().subelements(),
        ["Wire1"]
    );
    assert_eq!(
        sources.links()[1].as_ref().unwrap().subelements(),
        ["Face2"]
    );
    let support = properties
        .iter()
        .find(|property| property.owner.ends_with("#Projection") && property.name == "SupportFace")
        .unwrap();
    assert!(support.links()[0]
        .as_ref()
        .unwrap()
        .object()
        .unwrap()
        .ends_with("#Support"));
    assert_eq!(
        support.links()[0].as_ref().unwrap().subelements(),
        ["Face1"]
    );
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn transfers_ordered_loft_sections_and_subtractive_pipe_path() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::{SectionForm, Spine, SweepOrientation};
    use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, NativeOption};
    use cadmpeg_ir::design::selection::{PickTarget, Picks};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="7">
 <Object type="Sketcher::SketchObject" name="Section1" id="1"/>
 <Object type="Sketcher::SketchObject" name="Section2" id="2"/>
 <Object type="Sketcher::SketchObject" name="Path" id="3"/>
 <Object type="PartDesign::AdditiveLoft" name="Loft" id="4"/>
 <Object type="PartDesign::SubtractivePipe" name="Pipe" id="5"/>
 <Object type="Part::Loft" name="SurfaceLoft" id="6"/>
 <Object type="Part::Sweep" name="SurfaceSweep" id="7"/>
</Objects>
<ObjectData Count="7">
 <Object name="Section1"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="Section2"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="Path"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="Loft"><Properties Count="5">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section1"/></Property>
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="Section2"/></LinkList></Property>
  <Property name="Closed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Ruled" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
 <Object name="Pipe"><Properties Count="11">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section1"/></Property>
  <Property name="Sections" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Section1" sub=""/><Link obj="Section2" sub=""/></LinkSubList></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="SpineTangent" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AuxiliarySpine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="AuxiliarySpineTangent" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AuxiliaryCurvilinear" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="SurfaceLoft"><Properties Count="4">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="Section1"/><Link value="Section2"/></LinkList></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="MaxDegree" type="App::PropertyInteger"><Integer value="7"/></Property>
  <Property name="CheckCompatibility" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
 <Object name="SurfaceSweep"><Properties Count="6">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="Section1"/><Link value="Section2"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Frenet" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Linearize" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("loft and pipe");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let loft = |name: &str| {
        let Operation::Loft(loft) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        loft
    };
    let shape = loft("Loft");
    assert_eq!(shape.sections.len(), 2);
    for (section, name) in shape.sections.iter().zip(["Section1", "Section2"]) {
        let SectionForm::Profile(profile) = &section.form else {
            panic!("profile")
        };
        let Picks::Named(picks) = &profile.picks else {
            panic!("profile picks")
        };
        assert!(
            matches!(picks.as_slice(), [pick] if matches!(&pick.target, PickTarget::Sketch(id) if id.as_str().ends_with(&format!("#{name}"))))
        );
    }
    assert!(matches!(shape.shape.closed, Some(Dimension::Literal(true))));
    assert!(matches!(shape.shape.ruled, Some(Dimension::Literal(true))));
    assert_eq!(shape.output.body, Some(BodyForm::Solid));
    assert!(matches!(
        shape.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            ..
        })
    ));
    assert!(matches!(
        shape.native_options.get("fcstd:AllowMultiFace"),
        Some(NativeOption::Bool(Dimension::Literal(false)))
    ));
    let surface = loft("SurfaceLoft");
    assert_eq!(surface.output.body, Some(BodyForm::Sheet));
    assert!(matches!(surface.output.boolean, Some(Boolean::NewBody)));
    assert!(surface.shape.max_degree.is_some());
    let pipe = loft("Pipe");
    assert_eq!(pipe.sections.len(), 2);
    assert!(matches!(
        pipe.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Cut,
            ..
        })
    ));
    assert!(
        matches!(&pipe.spine, Some(Spine::Path { controls, .. }) if matches!(&controls.orientation, Some(SweepOrientation::Curve { .. })))
    );
    assert!(matches!(
        pipe.native_options.get("fcstd:Transition"),
        Some(NativeOption::Integer(Dimension::Literal(2)))
    ));
    assert!(matches!(
        pipe.native_options.get("fcstd:SpineTangent"),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    ));
    assert!(matches!(
        pipe.native_options.get("fcstd:AllowMultiFace"),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    ));
    let surface_sweep = loft("SurfaceSweep");
    assert_eq!(surface_sweep.sections.len(), 2);
    assert_eq!(surface_sweep.output.body, Some(BodyForm::Sheet));
    assert!(
        matches!(&surface_sweep.spine, Some(Spine::Path { controls, .. }) if matches!(controls.orientation, Some(SweepOrientation::MinimumTwist)))
    );
    assert!(matches!(
        surface_sweep.source_settings.get("fcstd:Linearize"),
        Some(NativeOption::Bool(Dimension::Literal(true)))
    ));
    assert!(matches!(
        surface_sweep.native_options.get("fcstd:Transition"),
        Some(NativeOption::Integer(Dimension::Literal(2)))
    ));
    let properties = result
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let compatibility = properties
        .iter()
        .find(|property| property.name == "CheckCompatibility")
        .unwrap();
    assert_eq!(compatibility.type_name, "App::PropertyBool");
    assert!(compatibility.xml.text().contains("<Bool value=\"false\"/>"));
    for (owner, property, subelement) in [
        ("Pipe", "Spine", "Edge1"),
        ("Pipe", "AuxiliarySpine", "Edge2"),
        ("SurfaceSweep", "Spine", "Edge1"),
    ] {
        let source = properties
            .iter()
            .find(|p| p.owner.ends_with(&format!("#{owner}")) && p.name == property)
            .unwrap();
        let link = source.links()[0].as_ref().unwrap();
        assert!(link.object().unwrap().ends_with("#Path"));
        assert_eq!(link.subelements(), [subelement]);
    }
    assert!(result.report().losses.is_empty());
}

#[test]
fn transfers_remaining_pipe_orientation_and_transformation_modes() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::{CornerTransition, SweepOrientation};
    use cadmpeg_ir::design::options::NativeOption;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
 <Object type="Sketcher::SketchObject" name="Section" id="1"/>
 <Object type="Sketcher::SketchObject" name="Path" id="2"/>
 <Object type="PartDesign::AdditivePipe" name="Fixed" id="3"/>
 <Object type="PartDesign::AdditivePipe" name="Frenet" id="4"/>
 <Object type="PartDesign::AdditivePipe" name="Binormal" id="5"/>
 <Object type="PartDesign::AdditivePipe" name="Linear" id="6"/>
 <Object type="PartDesign::AdditivePipe" name="SShape" id="7"/>
 <Object type="PartDesign::AdditivePipe" name="Interpolation" id="8"/>
</Objects>
<ObjectData Count="8">
 <Object name="Section"><Properties Count="0"/></Object>
 <Object name="Path"><Properties Count="0"/></Object>
 <Object name="Fixed"><Properties Count="5">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
 <Object name="Frenet"><Properties Count="5">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
 <Object name="Binormal"><Properties Count="6">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="4"/></Property>
 <Property name="Binormal" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="4"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
 <Object name="Linear"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="2"/></Property>
 </Properties></Object>
 <Object name="SShape"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="3"/></Property>
 </Properties></Object>
 <Object name="Interpolation"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Section"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Transformation" type="App::PropertyEnumeration"><Integer value="4"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("pipe modes");
    let sweep = |name: &str| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        let Operation::Sweep(sweep) = &feature.definition.operation else {
            panic!("{name}")
        };
        sweep
    };
    assert!(matches!(
        sweep("Fixed").controls.orientation,
        Some(SweepOrientation::Fixed)
    ));
    assert_eq!(sweep("Fixed").transition, Some(CornerTransition::Carried));
    assert!(matches!(
        sweep("Frenet").controls.orientation,
        Some(SweepOrientation::Frenet)
    ));
    assert_eq!(sweep("Frenet").transition, Some(CornerTransition::Mitre));
    assert!(
        matches!(&sweep("Binormal").controls.orientation, Some(SweepOrientation::Direction(direction)) if direction.resolved.as_ref().unwrap().as_raw().z == 1.0)
    );
    assert_eq!(sweep("Binormal").transition, Some(CornerTransition::Round));
    for (name, expected) in [("Linear", 2), ("SShape", 3), ("Interpolation", 4)] {
        assert!(
            matches!(sweep(name).source_settings.get("fcstd:Transformation"), Some(NativeOption::Integer(Dimension::Literal(actual))) if *actual == expected)
        );
    }
}

#[test]
fn distinguishes_absent_and_malformed_loft_sweep_boolean_flags() {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::swept::SweepOrientation;
    use cadmpeg_ir::design::options::{BodyForm, NativeOption};
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="17">
 <Object type="Sketcher::SketchObject" name="Profile" id="1"/>
 <Object type="Sketcher::SketchObject" name="Section" id="2"/>
 <Object type="Sketcher::SketchObject" name="Path" id="3"/>
 <Object type="Part::Loft" name="LoftAbsent" id="4"/>
 <Object type="PartDesign::AdditiveLoft" name="LoftValid" id="5"/>
 <Object type="Part::Sweep" name="SweepAbsent" id="6"/>
 <Object type="Part::Sweep" name="SweepValid" id="7"/>
 <Object type="PartDesign::AdditivePipe" name="PipeAbsent" id="8"/>
 <Object type="PartDesign::AdditivePipe" name="PipeValid" id="9"/>
 <Object type="Part::Loft" name="LoftBadSolid" id="10"/>
 <Object type="PartDesign::AdditiveLoft" name="LoftBadAllow" id="11"/>
 <Object type="PartDesign::AdditivePipe" name="PipeBadSpine" id="12"/>
 <Object type="PartDesign::AdditivePipe" name="PipeBadAux" id="13"/>
 <Object type="Part::Sweep" name="SweepBadSolid" id="14"/>
 <Object type="Part::Sweep" name="SweepBadFrenet" id="15"/>
 <Object type="Part::Loft" name="LoftLinearized" id="16"/>
 <Object type="Part::Loft" name="LoftBadLinearize" id="17"/>
</Objects>
<ObjectData Count="17">
 <Object name="Profile"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="Section"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="Path"><Properties Count="1"><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property></Properties></Object>
 <Object name="LoftAbsent"><Properties Count="1">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="Profile"/><Link value="Section"/></LinkList></Property>
 </Properties></Object>
 <Object name="LoftValid"><Properties Count="6">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Sections" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Section" sub=""/></LinkSubList></Property>
  <Property name="Ruled" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Closed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Linearize" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="SweepAbsent"><Properties Count="2">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="Profile"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="SweepValid"><Properties Count="6">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="Profile"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Frenet" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Linearize" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="2"/></Property>
 </Properties></Object>
 <Object name="PipeAbsent"><Properties Count="2">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
 </Properties></Object>
 <Object name="PipeValid"><Properties Count="9">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="SpineTangent" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AuxiliarySpine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="AuxiliarySpineTangent" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="AuxiliaryCurvilinear" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Transition" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
 <Object name="LoftBadSolid"><Properties Count="2">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="Profile"/><Link value="Section"/></LinkList></Property>
  <Property name="Solid" type="App::PropertyInteger"><Integer value="1"/></Property>
 </Properties></Object>
 <Object name="LoftBadAllow"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Sections" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Section" sub=""/></LinkSubList></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Wrapper><Bool value="true"/></Wrapper></Property>
 </Properties></Object>
 <Object name="PipeBadSpine"><Properties Count="3">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="SpineTangent" type="App::PropertyBool"><Bool value="1"/></Property>
 </Properties></Object>
 <Object name="PipeBadAux"><Properties Count="6">
  <Property name="Profile" type="App::PropertyLink"><Link value="Profile"/></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="AuxiliarySpine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge2"/></LinkSub></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="3"/></Property>
  <Property name="AuxiliaryCurvilinear" type="App::PropertyInteger"><Integer value="1"/></Property>
  <Property name="AllowMultiFace" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
 <Object name="SweepBadSolid"><Properties Count="3">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="Profile"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Solid" type="App::PropertyString"><String value="true"/></Property>
 </Properties></Object>
 <Object name="SweepBadFrenet"><Properties Count="3">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="Profile"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkSub"><LinkSub value="Path" count="1"><Sub value="Edge1"/></LinkSub></Property>
  <Property name="Frenet" type="App::PropertyBool"><Bool value="false"/><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="LoftLinearized"><Properties Count="2">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="Profile"/><Link value="Section"/></LinkList></Property>
  <Property name="Linearize" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="LoftBadLinearize"><Properties Count="2">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="2"><Link value="Profile"/><Link value="Section"/></LinkList></Property>
  <Property name="Linearize" type="App::PropertyInteger"><Integer value="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("loft and sweep flags");

    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    for (name, closed, ruled, linearize, allow) in [
        ("LoftAbsent", false, false, None, None),
        ("LoftValid", true, true, None, Some(false)),
        ("LoftLinearized", false, false, Some(true), None),
    ] {
        let Operation::Loft(loft) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert_eq!(loft.shape.closed, Some(Dimension::Literal(closed)));
        assert_eq!(loft.shape.ruled, Some(Dimension::Literal(ruled)));
        assert_eq!(loft.output.body, Some(BodyForm::Solid));
        assert_eq!(
            loft.source_settings.get("fcstd:Linearize"),
            linearize
                .map(|value| NativeOption::Bool(Dimension::Literal(value)))
                .as_ref()
        );
        assert_eq!(
            loft.native_options.get("fcstd:AllowMultiFace"),
            allow
                .map(|value| NativeOption::Bool(Dimension::Literal(value)))
                .as_ref()
        );
    }
    for (name, body, orientation) in [
        ("SweepAbsent", BodyForm::Solid, "absent"),
        ("SweepValid", BodyForm::Sheet, "minimum"),
        ("PipeAbsent", BodyForm::Solid, "absent"),
        ("PipeValid", BodyForm::Solid, "curve"),
    ] {
        let Operation::Sweep(sweep) = &feature(name).definition.operation else {
            panic!("{name}")
        };
        assert_eq!(sweep.output.body, Some(body));
        match (orientation, &sweep.controls.orientation) {
            ("absent", None) | ("minimum", Some(SweepOrientation::MinimumTwist)) => (),
            (
                "curve",
                Some(SweepOrientation::Curve {
                    tangent: Some(Dimension::Literal(true)),
                    curvilinear: Some(Dimension::Literal(false)),
                    ..
                }),
            ) => (),
            _ => panic!("{name}: {:?}", sweep.controls.orientation),
        }
        if name == "SweepValid" {
            assert!(matches!(
                sweep.source_settings.get("fcstd:Linearize"),
                Some(NativeOption::Bool(Dimension::Literal(true)))
            ));
        }
        if name == "PipeValid" {
            assert!(matches!(
                sweep.native_options.get("fcstd:SpineTangent"),
                Some(NativeOption::Bool(Dimension::Literal(true)))
            ));
            assert!(matches!(
                sweep.native_options.get("fcstd:AllowMultiFace"),
                Some(NativeOption::Bool(Dimension::Literal(false)))
            ));
        }
    }
    for (name, kind) in [
        ("LoftBadSolid", "Part::Loft"),
        ("LoftBadAllow", "PartDesign::AdditiveLoft"),
        ("PipeBadSpine", "PartDesign::AdditivePipe"),
        ("PipeBadAux", "PartDesign::AdditivePipe"),
        ("SweepBadSolid", "Part::Sweep"),
        ("SweepBadFrenet", "Part::Sweep"),
        ("LoftBadLinearize", "Part::Loft"),
    ] {
        assert!(
            matches!(&feature(name).definition.operation, Operation::Native { kind: actual, .. } if actual.as_str() == format!("fcstd:{kind}"))
        );
    }
    assert_eq!(result.report().losses.len(), 7);
    assert!(result.report().losses.iter().all(|loss| {
        loss.code.namespace() == "fcstd"
            && loss.code.local_code() == "feature.native-kind-retained"
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
    }));
}

#[test]
fn preserves_cached_loft_and_chamfer_without_construction_inputs() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Loft" name="Loft" id="1"/>
 <Object type="Part::Chamfer" name="Chamfer" id="2"/>
 <Object type="Part::MultiFuse" name="Fusion" id="3"/>
 <Object type="Part::Fillet" name="Fillet" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Loft"><Properties Count="2">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Loft.Shape.brp"/></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Chamfer"><Properties Count="2">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Chamfer.Shape.brp"/></Property>
  <Property name="Base" type="App::PropertyLink"><Link value="Loft"/></Property>
 </Properties></Object>
 <Object name="Fusion"><Properties Count="1">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fusion.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="2">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Fillet.Shape.brp"/></Property>
  <Property name="Base" type="App::PropertyLink"><Link value="Fusion"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 0
*";
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Loft.Shape.brp", brep),
        ("Chamfer.Shape.brp", brep),
        ("Fusion.Shape.brp", brep),
        ("Fillet.Shape.brp", brep),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("cached operations");
    for name in ["Loft", "Chamfer", "Fusion", "Fillet"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        assert!(
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Stored { .. }
            ),
            "{name}"
        );
    }
    assert!(result.report().losses.is_empty());
}

#[test]
fn rejects_noncanonical_subshape_binder_context_carrier() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="Source" id="1"/>
 <Object type="PartDesign::CoordinateSystem" name="Context" id="2"/>
 <Object type="PartDesign::SubShapeBinder" name="SubBind" id="3"/>
 <Object type="PartDesign::SubShapeBinder" name="SubBindSelector" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Source"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Context"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="SubBind"><Properties Count="2">
  <Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink name="Source" sub="Face1"/></XLinkSubList></Property>
  <Property name="Context" type="App::PropertyXLinkList"><XLinkSubList count="2"><XLink name="Context"/><XLink name="OtherContext"/></XLinkSubList></Property>
 </Properties></Object>
 <Object name="SubBindSelector"><Properties Count="2">
  <Property name="Support" type="App::PropertyXLinkSubList"><XLinkSubList count="1"><XLink name="Source" sub="Face1"/></XLinkSubList></Property>
  <Property name="Context" type="App::PropertyXLink"><XLink name="Context" sub="Face1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("noncanonical binder context");
    for name in ["SubBind", "SubBindSelector"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, cadmpeg_ir::design::feature::FeatureOperation::Native { kind, .. } if kind.as_str() == "fcstd:PartDesign::SubShapeBinder")
        );
    }
    assert_losses(&result, &["SubBind", "SubBindSelector"], RETAINED, true);
}

#[test]
fn transfers_complete_thickness_construction_controls() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Base" id="1"/>
 <Object type="PartDesign::Thickness" name="Wall" id="2"/>
</Objects>
<ObjectData Count="2">
 <Object name="Base"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Wall"><Properties Count="7">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face2 Face4"/></LinkSub></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="2.5"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Join" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Intersection" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="SelfIntersection" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("thickness");
    let wall = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Wall"))
        .unwrap();
    let operation = cadmpeg_core::serde_erase::json::to_value(&wall.definition.operation).unwrap();
    assert_eq!(operation["kind"], "shell");
    let shell = &operation["value"];
    let picks = shell["removed"]["picks"]["value"].as_array().unwrap();
    assert_eq!(
        picks
            .iter()
            .map(|pick| pick["native"]["value"]["value"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["Face2 Face4"]
    );
    assert_eq!(shell["thickness"]["value"]["side"]["kind"], "inside");
    assert_eq!(shell["join"]["kind"], "sharp");
    assert_eq!(shell["face_meeting"], "all");
    assert_eq!(shell["source_settings"]["fcstd:Mode"]["value"]["value"], 2);
    assert_eq!(
        shell["source_settings"]["fcstd:SelfIntersection"]["value"]["value"],
        true
    );
    let parameter = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner
                == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    wall.id.clone(),
                ))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "Value")
        })
        .unwrap();
    assert!(
        matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 2.5)
    );
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn transfers_part_thickness_and_shape_offset_construction() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Box" name="Base" id="1"/>
 <Object type="Part::Thickness" name="Thickness" id="2"/>
 <Object type="Part::Offset" name="Offset" id="3"/>
 <Object type="Part::Offset2D" name="Offset2D" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Base"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
 </Properties></Object>
 <Object name="Thickness"><Properties Count="6">
  <Property name="Faces" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1 Face3"/></LinkSub></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="-2"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Join" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Intersection" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="SelfIntersection" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Offset"><Properties Count="7">
  <Property name="Source" type="App::PropertyLink"><Link value="Base"/></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="-1.5"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="2"/></Property>
  <Property name="Join" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Intersection" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="SelfIntersection" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="Fill" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="Offset2D"><Properties Count="6">
  <Property name="Source" type="App::PropertyLink"><Link value="Base"/></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="3"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>
  <Property name="Join" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="Intersection" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Fill" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("Part offsets");
    let operation = |name: &str| {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        cadmpeg_core::serde_erase::json::to_value(&feature.definition.operation).unwrap()
    };
    let shell = operation("Thickness");
    assert_eq!(shell["kind"], "shell");
    assert_eq!(
        shell["value"]["thickness"]["value"]["side"]["kind"],
        "inside"
    );
    assert_eq!(shell["value"]["thickness"]["value"]["value"]["value"], 2.0);
    assert_eq!(shell["value"]["join"]["kind"], "sharp");
    assert_eq!(shell["value"]["face_meeting"], "all");
    assert_eq!(
        shell["value"]["source_settings"]["fcstd:Mode"]["value"]["value"],
        1
    );
    assert_eq!(
        shell["value"]["source_settings"]["fcstd:SelfIntersection"]["value"]["value"],
        true
    );
    let offset = operation("Offset");
    assert_eq!(offset["kind"], "offset");
    assert_eq!(
        offset["value"]["native_options"]["fcstd:Fill"]["value"]["value"],
        true
    );
    assert_eq!(
        offset["value"]["source_settings"]["fcstd:Mode"]["value"]["value"],
        2
    );
    let planar = operation("Offset2D");
    assert_eq!(planar["kind"], "unresolved");
    for (name, value) in [("Thickness", "-2"), ("Offset", "-1.5"), ("Offset2D", "3")] {
        let properties = result
            .ir()
            .native
            .namespace("fcstd")
            .unwrap()
            .arena_as::<crate::native::PropertyRecord>("properties")
            .unwrap();
        assert!(properties
            .iter()
            .any(|property| property.owner.ends_with(&format!("#{name}"))
                && property.name == "Value"
                && property.xml.text().contains(value)));
    }
}

#[test]
fn distinguishes_absent_and_malformed_shell_and_surface_selectors() {
    fn assert_native(result: &cadmpeg_ir::codec::DecodeResult, kind: &str) {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Target"))
            .unwrap();
        assert!(
            matches!(&feature.definition.operation, cadmpeg_ir::design::feature::FeatureOperation::Native { kind: actual, .. } if actual.as_str() == format!("fcstd:{kind}"))
        );
        assert_losses(result, &["Target"], RETAINED, true);
    }
    fn operation(result: &cadmpeg_ir::codec::DecodeResult) -> serde_json::Value {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Target"))
            .unwrap();
        cadmpeg_core::serde_erase::json::to_value(&feature.definition.operation).unwrap()
    }

    let shell_document = |kind: &str, mode: &str, join: &str| {
        let (base_properties, base_count) = match kind {
            "PartDesign::Thickness" => (
                r#"<Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property><Property name="Value" type="App::PropertyLength"><Float value="2"/></Property><Property name="Reversed" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Intersection" type="App::PropertyBool"><Bool value="false"/></Property>"#,
                4,
            ),
            "Part::Thickness" => (
                r#"<Property name="Faces" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property><Property name="Value" type="App::PropertyLength"><Float value="2"/></Property><Property name="Intersection" type="App::PropertyBool"><Bool value="false"/></Property><Property name="SelfIntersection" type="App::PropertyBool"><Bool value="false"/></Property>"#,
                4,
            ),
            "Part::Offset" => (
                r#"<Property name="Source" type="App::PropertyLink"><Link value="Base"/></Property><Property name="Value" type="App::PropertyLength"><Float value="2"/></Property><Property name="Intersection" type="App::PropertyBool"><Bool value="false"/></Property><Property name="SelfIntersection" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Fill" type="App::PropertyBool"><Bool value="false"/></Property>"#,
                5,
            ),
            "Part::Offset2D" => (
                r#"<Property name="Source" type="App::PropertyLink"><Link value="Base"/></Property><Property name="Value" type="App::PropertyLength"><Float value="2"/></Property><Property name="Intersection" type="App::PropertyBool"><Bool value="false"/></Property><Property name="Fill" type="App::PropertyBool"><Bool value="false"/></Property>"#,
                4,
            ),
            _ => panic!("unexpected shell kind {kind}"),
        };
        let count = base_count + usize::from(!mode.is_empty()) + usize::from(!join.is_empty());
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Part::Box" name="Base" id="1"/><Object type="{kind}" name="Target" id="2"/></Objects>
<ObjectData Count="2">
 <Object name="Base"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property></Properties></Object>
 <Object name="Target"><Properties Count="{count}">{base_properties}{mode}{join}</Properties></Object>
</ObjectData></Document>"#
        )
    };
    let decode_shell = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("shell selector document")
    };

    for kind in [
        "PartDesign::Thickness",
        "Part::Thickness",
        "Part::Offset",
        "Part::Offset2D",
    ] {
        let result = decode_shell(&shell_document(kind, "", ""));
        let stated = operation(&result);
        match kind {
            "PartDesign::Thickness" | "Part::Thickness" => {
                assert_eq!(stated["kind"], "shell");
                assert_eq!(stated["value"]["join"]["kind"], "round");
                assert!(stated["value"]["source_settings"]
                    .get("fcstd:Mode")
                    .is_none());
            }
            "Part::Offset" => {
                assert_eq!(stated["kind"], "offset");
                assert_eq!(stated["value"]["join"]["kind"], "round");
                assert!(stated["value"]["source_settings"]
                    .get("fcstd:Mode")
                    .is_none());
            }
            "Part::Offset2D" => {
                assert_eq!(stated["kind"], "unresolved");
                assert_eq!(
                    stated["value"]["native_options"]["fcstd:Join"]["value"]["value"],
                    0
                );
            }
            _ => unreachable!(),
        }
        assert!(non_placement_losses(result.report()).is_empty());

        let malformed_values = [
            "<Integer value=\"bad\"/>",
            "<String value=\"0\"/>",
            "<Wrapper><Integer value=\"0\"/></Wrapper>",
            "<Integer value=\"0\"/><Integer value=\"1\"/>",
            "<Integer value=\"-1\"/>",
            "<Integer value=\"99\"/>",
        ];
        for selector in ["Mode", "Join"] {
            for value in malformed_values {
                let property = if value.starts_with("<String") {
                    format!(
                        r#"<Property name="{selector}" type="App::PropertyString">{value}</Property>"#
                    )
                } else {
                    format!(
                        r#"<Property name="{selector}" type="App::PropertyEnumeration">{value}</Property>"#
                    )
                };
                let mode = if selector == "Mode" {
                    property.as_str()
                } else {
                    r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#
                };
                let join = if selector == "Join" {
                    property.as_str()
                } else {
                    r#"<Property name="Join" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#
                };
                let result = decode_shell(&shell_document(kind, mode, join));
                assert_native(&result, kind);
            }
        }
    }

    let offset_2d_unsupported = decode_shell(&shell_document(
        "Part::Offset2D",
        r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="2"/></Property>"#,
        r#"<Property name="Join" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#,
    ));
    assert_native(&offset_2d_unsupported, "Part::Offset2D");

    let surface_document = |mode: &str| {
        let count = 5 + usize::from(!mode.is_empty());
        format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="3"><Object type="Part::Box" name="Source" id="1"/><Object type="Part::Box" name="Support" id="2"/><Object type="Part::ProjectOnSurface" name="Target" id="3"/></Objects>
<ObjectData Count="3">
 <Object name="Source"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="Support"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
 <Object name="Target"><Properties Count="{count}"><Property name="Projection" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property><Property name="SupportFace" type="App::PropertyLinkSub"><LinkSub value="Support" count="1"><Sub value="Face1"/></LinkSub></Property><Property name="Direction" type="App::PropertyVector"><PropertyVector valueX="0" valueY="0" valueZ="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="4"/></Property><Property name="Offset" type="App::PropertyDistance"><Float value="-0.5"/></Property>{mode}</Properties></Object>
</ObjectData></Document>"#
        )
    };
    let decode_surface = |document: &str| {
        FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("surface selector document")
    };
    for (mode, expected) in [
        ("", None),
        (
            r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="1"/></Property>"#,
            Some(1),
        ),
        (
            r#"<Property name="Mode" type="App::PropertyEnumeration"><Integer value="2"/></Property>"#,
            Some(2),
        ),
    ] {
        let result = decode_surface(&surface_document(mode));
        let stated = operation(&result);
        assert_eq!(stated["value"]["definition"]["kind"], "projection");
        let option = stated["value"]["native_options"].get("fcstd:Mode");
        match expected {
            Some(value) => assert_eq!(option.unwrap()["value"]["value"], value),
            None => assert!(option.is_none()),
        }
        assert!(non_placement_losses(result.report()).is_empty());
    }
    for value in [
        "<Integer value=\"bad\"/>",
        "<String value=\"0\"/>",
        "<Wrapper><Integer value=\"0\"/></Wrapper>",
        "<Integer value=\"0\"/><Integer value=\"1\"/>",
        "<Integer value=\"-1\"/>",
        "<Integer value=\"99\"/>",
    ] {
        let mode = if value.starts_with("<String") {
            format!(r#"<Property name="Mode" type="App::PropertyString">{value}</Property>"#)
        } else {
            format!(r#"<Property name="Mode" type="App::PropertyEnumeration">{value}</Property>"#)
        };
        let result = decode_surface(&surface_document(&mode));
        assert_native(&result, "Part::ProjectOnSurface");
    }
}

#[test]
fn transfers_draft_with_resolved_neutral_plane_and_pull_direction() {
    use cadmpeg_ir::design::construction::{InputReference, PostStep};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::DraftAngle;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="5">
 <Object type="Part::Box" name="Base" id="1"/>
 <Object type="PartDesign::Plane" name="Neutral" id="2"/>
 <Object type="PartDesign::Line" name="Pull" id="3"/>
 <Object type="PartDesign::Draft" name="Draft" id="4"/>
 <Object type="PartDesign::Draft" name="FaceDraft" id="5"/>
</Objects>
<ObjectData Count="5">
 <Object name="Base"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="10"/></Property><Property name="Width" type="App::PropertyLength"><Float value="10"/></Property><Property name="Height" type="App::PropertyLength"><Float value="10"/></Property></Properties></Object>
 <Object name="Neutral"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="2" Q0="0" Q1="0" Q2="0" Q3="1"/></Property></Properties></Object>
 <Object name="Pull"><Properties Count="1"><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0.7071067811865476" Q1="0" Q2="0" Q3="0.7071067811865476"/></Property></Properties></Object>
 <Object name="Draft"><Properties Count="5">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1 Face3"/></LinkSub></Property>
  <Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="Neutral" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="PullDirection" type="App::PropertyLinkSub"><LinkSub value="Pull" count="1"><Sub value=""/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="5"/></Property>
  <Property name="Reversed" type="App::PropertyBool"><Bool value="true"/></Property>
 </Properties></Object>
 <Object name="FaceDraft"><Properties Count="4">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face2"/></LinkSub></Property>
  <Property name="NeutralPlane" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="PullDirection" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face2"/></LinkSub></Property>
  <Property name="Angle" type="App::PropertyAngle"><Float value="3"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("draft");
    let feature = |name: &str| {
        result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
    };
    let Operation::Draft(draft) = &feature("Draft").definition.operation else {
        panic!("draft")
    };
    assert_eq!(draft.sets.len(), 1);
    let faces = draft.sets[0].faces.as_ref().unwrap();
    assert!(faces
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|native| native.ends_with(":Base")));
    let Some(DraftAngle::One(Dimension::Parameter(id))) = &draft.sets[0].angle else {
        panic!("angle")
    };
    let parameter = result
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| &parameter.id == id)
        .unwrap();
    assert!(
        matches!(&parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(angle)) if (angle.get() - 5_f64.to_radians()).abs() < 1e-12)
    );
    let neutral = draft.neutral.as_ref().unwrap();
    assert!(
        matches!(&neutral.inputs[0].reference, Some(InputReference::Picks(selection)) if selection.native.as_ref().unwrap().iter().any(|native| native.ends_with(":NeutralPlane")))
    );
    let pull = draft.pull.as_ref().unwrap();
    assert!((pull.resolved.as_ref().unwrap().as_raw().y - 1.0).abs() < 1e-12);
    assert!(matches!(pull.after.as_slice(), [PostStep::Flip(_)]));
    let Operation::Draft(face) = &feature("FaceDraft").definition.operation else {
        panic!("face draft")
    };
    assert!(face.pull.as_ref().unwrap().resolved.is_none());
    assert!(!face.pull.as_ref().unwrap().inputs.is_empty());
    assert!(non_placement_losses(result.report()).is_empty());
}

#[test]
fn rejects_ambiguous_single_source_design_operands() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="8">
 <Object type="Part::Box" name="A" id="1"/>
 <Object type="Part::Box" name="B" id="2"/>
 <Object type="Part::Box" name="C" id="3"/>
 <Object type="Part::Scale" name="Scale" id="4"/>
 <Object type="Part::Offset" name="Offset" id="5"/>
 <Object type="Part::Cut" name="Cut" id="6"/>
 <Object type="Part::Compound" name="Compound" id="7"/>
 <Object type="Part::Sweep" name="Sweep" id="8"/>
</Objects>
<ObjectData Count="8">
 <Object name="A"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="1"/></Property><Property name="Width" type="App::PropertyLength"><Float value="1"/></Property><Property name="Height" type="App::PropertyLength"><Float value="1"/></Property></Properties></Object>
 <Object name="B"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="2"/></Property><Property name="Width" type="App::PropertyLength"><Float value="2"/></Property><Property name="Height" type="App::PropertyLength"><Float value="2"/></Property></Properties></Object>
 <Object name="C"><Properties Count="3"><Property name="Length" type="App::PropertyLength"><Float value="3"/></Property><Property name="Width" type="App::PropertyLength"><Float value="3"/></Property><Property name="Height" type="App::PropertyLength"><Float value="3"/></Property></Properties></Object>
 <Object name="Scale"><Properties Count="3">
  <Property name="Base" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>
  <Property name="Uniform" type="App::PropertyBool"><Bool value="true"/></Property>
  <Property name="UniformScale" type="App::PropertyFloat"><Float value="2"/></Property>
 </Properties></Object>
 <Object name="Offset"><Properties Count="3">
  <Property name="Source" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>
  <Property name="Value" type="App::PropertyDistance"><Float value="1"/></Property>
  <Property name="Mode" type="App::PropertyEnumeration"><Integer value="0"/></Property>
 </Properties></Object>
 <Object name="Cut"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkList"><LinkList count="2"><Link value="A"/><Link value="B"/></LinkList></Property>
  <Property name="Tool" type="App::PropertyLink"><Link value="C"/></Property>
 </Properties></Object>
 <Object name="Compound"><Properties Count="1">
  <Property name="Links" type="App::PropertyLinkList"><LinkList count="0"/></Property>
 </Properties></Object>
 <Object name="Sweep"><Properties Count="4">
  <Property name="Sections" type="App::PropertyLinkList"><LinkList count="1"><Link value="A"/></LinkList></Property>
  <Property name="Spine" type="App::PropertyLinkList"><LinkList count="2"><Link value="B"/><Link value="C"/></LinkList></Property>
  <Property name="Solid" type="App::PropertyBool"><Bool value="false"/></Property>
  <Property name="Frenet" type="App::PropertyBool"><Bool value="false"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("ambiguous single-source operands");
    for name in ["Scale", "Offset", "Cut", "Compound", "Sweep"] {
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap();
        assert!(matches!(
            feature.definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Native { .. }
        ));
    }
    assert_eq!(non_placement_losses(result.report()).len(), 5);
    assert!(non_placement_losses(result.report()).iter().all(|loss| {
        loss.code.namespace() == "fcstd"
            && loss.code.local_code() == "feature.native-kind-retained"
            && loss.severity == cadmpeg_ir::report::Severity::Blocking
    }));
}

#[test]
fn indexed_subelement_selections_resolve_to_the_linked_shape() {
    use cadmpeg_ir::design::feature::FeatureOperation as Operation;
    use cadmpeg_ir::design::ops::dressup::FilletSet;
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::design::selection::Picks;
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4">
 <Object type="Part::Feature" name="Base" id="1"/>
 <Object type="PartDesign::Thickness" name="Thickness" id="2"/>
 <Object type="PartDesign::Fillet" name="Fillet" id="3"/>
 <Object type="PartDesign::Chamfer" name="Chamfer" id="4"/>
</Objects>
<ObjectData Count="4">
 <Object name="Base"><Properties Count="1">
  <Property name="Shape" type="Part::PropertyPartShape"><Part file="Base.Shape.brp"/></Property>
 </Properties></Object>
 <Object name="Thickness"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value="Face1"/></LinkSub></Property>
  <Property name="Value" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
 <Object name="Fillet"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="1"><Sub value=";#1:2;:G.Edge2"/></LinkSub></Property>
  <Property name="Radius" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
 <Object name="Chamfer"><Properties Count="2">
  <Property name="Base" type="App::PropertyLinkSub"><LinkSub value="Base" count="2"><Sub value="Edge1"/><Sub value="Edge3"/></LinkSub></Property>
  <Property name="Size" type="App::PropertyLength"><Float value="1"/></Property>
 </Properties></Object>
</ObjectData></Document>"#;
    // One face bounded by two edges.
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 8
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +8 0 -7 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +7 0 -8 0 *
Wi 1001000 +6 0 +5 0 *
Fa 0 0.001 1 0 1001000 +4 0 *
Sh 1001000 +3 0 *
So 1001000 +2 0 *
+1 0 *";
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Base.Shape.brp", brep),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("subelement selections");
    let geometry = &result.ir().geometry;
    let operation = |name: &str| {
        &result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap()
            .definition
            .operation
    };
    let Operation::Shell(shell) = operation("Thickness") else {
        panic!("shell")
    };
    let Picks::Named(faces) = &shell.removed.picks else {
        panic!("faces")
    };
    assert!(
        matches!(faces.as_slice(), [pick] if matches!(pick.resolved.as_deref(), Some([EntityRef::Face(id)]) if geometry.faces.iter().any(|face| &face.id == id)))
    );
    assert!(shell
        .removed
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|id| id == "fcstd:native:property#Thickness:Base"));
    let Operation::Fillet(fillet) = operation("Fillet") else {
        panic!("fillet")
    };
    let [FilletSet::Edges { edges, .. }] = fillet.sets.as_slice() else {
        panic!("fillet set")
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("edges")
    };
    assert!(
        matches!(picks.as_slice(), [pick] if matches!(pick.resolved.as_deref(), Some([EntityRef::Edge(id)]) if geometry.edges.iter().any(|edge| &edge.id == id)))
    );
    let Operation::Chamfer(chamfer) = operation("Chamfer") else {
        panic!("chamfer")
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("chamfer set")
    };
    let Picks::Named(picks) = &set.edges.picks else {
        panic!("chamfer picks")
    };
    assert_eq!(picks.as_slice().len(), 2);
    assert!(picks.as_slice().iter().all(|pick| pick.resolved.is_none()));
    assert!(set
        .edges
        .native
        .as_ref()
        .unwrap()
        .iter()
        .any(|id| id == "fcstd:native:property#Chamfer:Base"));
    assert_valid_document(result.ir());
}
