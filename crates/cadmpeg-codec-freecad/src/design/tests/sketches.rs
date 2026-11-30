// SPDX-License-Identifier: Apache-2.0
//! Design sketches transfer unit tests.

use cadmpeg_test_support::wire;

use crate::test_support::test_archive::{archive, assert_valid_document};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_PARAMETER_VALUE: f64 = 1.0e-12;

#[test]
fn circular_arc_admits_finite_fields_and_keeps_invalid_native_fallback() {
    let mut attributes = std::collections::BTreeMap::from([
        ("CenterX".to_owned(), "1".to_owned()),
        ("CenterY".to_owned(), "2".to_owned()),
        ("Radius".to_owned(), "4".to_owned()),
        ("AngleXU".to_owned(), "0.6".to_owned()),
        ("StartAngle".to_owned(), "0.2".to_owned()),
        ("EndAngle".to_owned(), "1.2".to_owned()),
    ]);
    let arc = super::super::sketch_geometry("ArcOfCircle", &attributes)
        .expect("finite arc")
        .arena()
        .expect("admitted arc");
    assert!(
        matches!(arc.definition(), cadmpeg_ir::sketches::SketchGeometryDefinition::Arc {
        center,
        radius,
        start_angle,
        end_angle,
    } if center.get() == cadmpeg_ir::math::Point2::new(1.0, 2.0)
        && radius.get() == 4.0
        && (start_angle.get() - 0.8).abs() < EPS_PARAMETER_VALUE
        && (end_angle.get() - 1.8).abs() < EPS_PARAMETER_VALUE)
    );

    attributes.insert("CenterX".to_owned(), "NaN".to_owned());
    let native = super::super::sketch_geometry("ArcOfCircle", &attributes)
        .expect("native arc")
        .arena()
        .expect("native geometry");
    assert!(matches!(
        native.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Native { .. }
    ));
}

#[test]
fn transfers_application_saved_rotated_conics_and_profile_chain() {
    let bytes = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/freecad_fcstd/fixtures/sketch_conics.FCStd"
    ));
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("application-saved conic fixture");
    let entities = &result.ir().model.sketch_entities;
    assert_eq!(entities.len(), 7);
    let [sketch] = result.ir().model.sketches.as_slice() else {
        panic!("one authored conic sketch")
    };
    assert_eq!(sketch.name.as_deref(), Some("ConicWitness"));
    assert!(entities.iter().all(|entity| entity.sketch == sketch.id));
    let (origin, normal, u_axis) = sketch
        .resolved_placement()
        .expect("identity sketch placement");
    assert_eq!(origin, cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0));
    assert_eq!(normal, cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(u_axis, cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0));
    assert!(matches!(*entities[0].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle: start,
            end_angle: end,
        } if center.get().u.abs() < EPS_PARAMETER_VALUE
            && center.get().v.abs() < EPS_PARAMETER_VALUE
            && (radius.get() - 8.0).abs() < EPS_PARAMETER_VALUE
            && (start.get() - 0.65).abs() < 1.0e-12 && (end.get() - 1.83).abs() < 1.0e-12
    ));
    for (index, expected_start, expected_end) in [
        (
            1,
            [8.0 * 0.65_f64.cos(), 8.0 * 0.65_f64.sin()],
            [12.0, 10.0],
        ),
        (
            2,
            [12.0, 10.0],
            [8.0 * 1.83_f64.cos(), 8.0 * 1.83_f64.sin()],
        ),
    ] {
        let cadmpeg_ir::sketches::SketchGeometryDefinition::Line { start, end } =
            entities[index].geometry.definition()
        else {
            panic!("expected line {index}");
        };
        for (actual, expected) in [start.get().u, start.get().v, end.get().u, end.get().v]
            .into_iter()
            .zip(expected_start.into_iter().chain(expected_end))
        {
            assert!((actual - expected).abs() < EPS_PARAMETER_VALUE);
        }
    }
    assert!(matches!(*entities[3].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Ellipse {
            center,
            radii,
            major_angle: angle,
            bounds: Some([
                start,
                end,
            ]),
        } if (center.get().u - 30.0).abs() < EPS_PARAMETER_VALUE
            && center.get().v.abs() < EPS_PARAMETER_VALUE
            && (radii.major().get() - 11.0).abs() < EPS_PARAMETER_VALUE
            && (radii.minor().get() - 4.0).abs() < EPS_PARAMETER_VALUE
            && (angle.get() - 0.53).abs() < 1.0e-12
            && (start.get() - (std::f64::consts::TAU - 0.42)).abs() < 1.0e-12
            && (end.get() - (std::f64::consts::TAU + 1.37)).abs() < 1.0e-12
    ));
    assert!(matches!(*entities[4].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Ellipse {
            center,
            radii,
            major_angle: angle,
            bounds: None,
        } if center.get().u.abs() < EPS_PARAMETER_VALUE
            && (center.get().v - 30.0).abs() < EPS_PARAMETER_VALUE
            && (radii.major().get() - 9.0).abs() < EPS_PARAMETER_VALUE
            && (radii.minor().get() - 3.0).abs() < EPS_PARAMETER_VALUE
            && (angle.get() - 0.71).abs() < 1.0e-12
    ));
    assert!(matches!(*entities[5].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Hyperbola {
            center,
            major_radius,
            minor_radius,
            major_angle: angle,
            bounds: Some([start, end]),
        } if (center.get().u - 30.0).abs() < EPS_PARAMETER_VALUE
            && (center.get().v - 30.0).abs() < EPS_PARAMETER_VALUE
            && (major_radius.get() - 7.0).abs() < EPS_PARAMETER_VALUE
            && (minor_radius.get() - 3.0).abs() < EPS_PARAMETER_VALUE
            && (angle.get() - 0.47).abs() < 1.0e-12
            && (start.get() + 0.63).abs() < 1.0e-12
            && (end.get() - 0.88).abs() < 1.0e-12
    ));
    assert!(matches!(*entities[6].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Parabola {
            vertex,
            focal_length,
            axis_angle: angle,
            bounds: Some([start, end]),
        } if (vertex.get().u - 60.0).abs() < EPS_PARAMETER_VALUE
            && (vertex.get().v - 20.0).abs() < EPS_PARAMETER_VALUE
            && (focal_length.get() - 4.0).abs() < EPS_PARAMETER_VALUE
            && (angle.get() - 0.67).abs() < 1.0e-12
            && (start.get() + 2.1).abs() < 1.0e-12
            && (end.get() - 2.4).abs() < 1.0e-12
    ));
    assert!(result
        .ir()
        .geometry
        .shells
        .iter()
        .any(|shell| shell.wire_edges().count() == 3));
    assert_valid_document(result.ir());
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
}

#[test]
fn rejects_malformed_sketch_record_counts() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("count mismatch");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn omits_external_cache_without_its_reserved_axis_prefix() {
    for external_geo in [
        r#"<GeometryList count="1"><Geometry type="Part::GeomCircle" ref="Source.Edge1"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry></GeometryList>"#,
        r#"<GeometryList count="2"><Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry><Geometry type="Part::GeomLineSegment" id="0"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry></GeometryList>"#,
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList">{external_geo}</Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("live references do not depend on cache prefix");
        assert!(decoded.report().losses.iter().any(|loss| loss.code
            == crate::loss::FreecadLossCode::SketchExternalCacheUnresolved
                .note("")
                .code));
        assert_eq!(decoded.ir().model.sketch_entities.len(), 1);
        assert!(matches!(
            decoded.ir().model.sketch_entities[0].geometry.definition(),
            cadmpeg_ir::sketches::SketchGeometryDefinition::ExternalReference { .. }
        ));
        assert!(cadmpeg_ir::validate_neutral(decoded.ir(), Vec::new())
            .unwrap()
            .is_ok());
    }
}

#[test]
fn associates_external_carriers_by_ref_and_retains_link_groups() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="5">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" id="1" ref="Source.Edge2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge2" Flags="0"/></GeoExtensions><Circle CenterX="2" CenterY="3" Radius="1"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="2" ref="Source.Edge2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge2" Flags="0"/></GeoExtensions><LineSegment StartX="2" StartY="3" EndX="4" EndY="3"/></Geometry>
<Geometry type="Part::GeomPoint" id="3" ref="Source.Edge1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Source.Edge1" Flags="0"/></GeoExtensions><GeomPoint X="5" Y="6" Z="0"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("external carrier groups");
    let entities = &result.ir().model.sketch_entities;
    assert_eq!(entities.len(), 3);
    let entity = |suffix: &str| {
        entities
            .iter()
            .find(|entity| entity.id().as_str().ends_with(suffix))
            .unwrap_or_else(|| panic!("missing entity {suffix}"))
    };
    let first_edge2 = entity(":external:0");
    assert_eq!(first_edge2.endpoint_refs, ["Edge2"]);
    assert!(matches!(
        *first_edge2.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Circle { .. }
    ));
    let second_edge2 = entity(":external:1");
    assert_eq!(second_edge2.endpoint_refs, ["Edge2"]);
    assert!(matches!(
        *second_edge2.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Line { .. }
    ));
    let edge1 = entity(":external:2");
    assert_eq!(edge1.endpoint_refs, ["Edge1"]);
    assert!(matches!(
        *edge1.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Point { .. }
    ));
}

#[test]
fn retains_missing_external_carrier_without_a_link() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="" Flags="0"/></GeoExtensions><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Missing.Edge1" flags="8"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Missing.Edge1" Flags="8"/></GeoExtensions><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("missing external carrier");
    let entity = &result.ir().model.sketch_entities[0];
    assert!(entity.endpoint_refs.is_empty());
    assert!(matches!(
        *entity.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Point { .. }
    ));
}

#[test]
fn unmatched_external_cache_retains_geometry_without_inventing_a_live_dependency() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" id="1" ref="Source.Edge2"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("unmatched optional cache");
    let cached = decoded
        .ir()
        .model
        .sketch_entities
        .iter()
        .find(|entity| {
            matches!(
                *entity.geometry.definition(),
                cadmpeg_ir::sketches::SketchGeometryDefinition::Circle { .. }
            )
        })
        .expect("cached circle");
    assert!(cached.geometry_ref.is_none());
    assert!(cached.endpoint_refs.is_empty());
    assert!(matches!(
        *cached.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Circle { .. }
    ));
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::FreecadLossCode::SketchExternalReferenceUnresolved
            .note("")
            .code));
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

#[test]
fn rejects_nested_and_duplicate_sketch_value_roots() {
    for (property_name, type_name, root) in [
        ("Geometry", "Part::PropertyGeometryList", "GeometryList"),
        (
            "Constraints",
            "Sketcher::PropertyConstraintList",
            "ConstraintList",
        ),
    ] {
        for value in [
            format!("<Wrapper><{root} count=\"0\"/></Wrapper>"),
            format!("<{root} count=\"0\"/><{root} count=\"0\"/>"),
        ] {
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="{property_name}" type="{type_name}">{value}</Property>
</Properties></Object></ObjectData></Document>"#
            );
            let error = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document)),
                    &DecodeOptions::default(),
                )
                .expect_err("misframed sketch value root");
            assert!(matches!(
                error,
                cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
            ));
        }
    }
}

#[test]
fn rejects_declared_geometry_with_the_wrong_carrier_tag() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomLineSegment"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("carrier mismatch");
    assert!(error.to_string().contains("declares Part::GeomLineSegment"));
    assert!(error.to_string().contains("expected <LineSegment>"));
}

#[test]
fn sketch_keeps_no_profiles_when_endpoint_matching_spends_the_work_limit() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="1" EndX="0" EndY="0"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="3">
<Constrain Type="1" First="0" FirstPos="2" Second="1" SecondPos="1"/>
<Constrain Type="1" First="1" FirstPos="2" Second="2" SecondPos="1"/>
<Constrain Type="1" First="2" FirstPos="2" Second="0" SecondPos="1"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let xml = crate::container::admit_document(&ctx, document.as_bytes()).expect("document XML");
    let graph = crate::persistence::parse_document(&xml, crate::persistence::Vocabulary::Objects)
        .expect("persistence graph");
    let sketch = &graph.objects[0];
    let owned = graph
        .properties
        .iter()
        .filter(|property| property.owner == sketch.id().as_str())
        .collect::<Vec<_>>();
    let decode = |limit| {
        let mut losses = Vec::new();
        let decoded = super::super::parse_sketch(
            &ctx,
            sketch,
            &owned,
            &cadmpeg_core::decode::WorkBudget::new(limit),
            &mut losses,
            &mut super::super::SketchLosses::default(),
        )
        .expect("sketch");
        (decoded, losses)
    };

    let (chained, losses) = decode(super::super::MAX_PROFILE_ENDPOINT_CANDIDATES);
    assert_eq!(chained.sketch.profiles.as_slice().len(), 1);
    assert!(losses.is_empty());

    let (bounded, losses) = decode(4);
    assert!(bounded.sketch.profiles.is_empty());
    assert_eq!(bounded.entities.len(), 3);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "sketch.profile-matching-bounded"
    );
    assert!(losses[0]
        .message
        .contains("MAX_PROFILE_ENDPOINT_CANDIDATES"));
}

#[test]
fn dense_unconstrained_geometry_does_not_exhaust_profile_matching() {
    use std::fmt::Write;

    let dense_count = 4096;
    let mut dense = String::new();
    for _ in 0..dense_count {
        dense.push_str(
            r#"<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="1" EndX="2" EndY="1"/></Geometry>"#,
        );
    }
    let mut document = String::from(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Dense" id="1"/><Object type="Sketcher::SketchObject" name="Triangle" id="2"/></Objects>
<ObjectData Count="2">"#,
    );
    write!(
        document,
        r#"<Object name="Dense"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="{dense_count}">{dense}</GeometryList></Property>
</Properties></Object>
<Object name="Triangle"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="1" EndX="0" EndY="0"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#
    )
    .unwrap();
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .expect("two sketches");
    let sketch = |name: &str| {
        result
            .ir()
            .model
            .sketches
            .iter()
            .find(|sketch| sketch.name.as_deref() == Some(name))
            .expect("decoded sketch")
    };

    assert_eq!(sketch("Dense").profiles.len(), dense_count);
    assert_eq!(sketch("Triangle").profiles.as_slice().len(), 3);
    let bounded = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "sketch.profile-matching-bounded")
        .collect::<Vec<_>>();
    assert!(bounded.is_empty(), "{bounded:#?}");
}

#[test]
fn transfers_geom_point_carrier() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomPoint"><GeomPoint X="1.25" Y="-2.5" Z="3.75"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("point carrier");
    assert!(
        matches!(*result.ir().model.sketch_entities[0].geometry.definition(),
            cadmpeg_ir::sketches::SketchGeometryDefinition::Point { position }
                if position == cadmpeg_ir::math::Point2::new(1.25, -2.5)
        )
    );
}

#[test]
fn rejects_point_alias_for_geom_point() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomPoint"><Point X="1.25" Y="-2.5"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let error = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect_err("unregistered point carrier");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
    ));
}

#[test]
fn an_unreadable_sketch_placement_leaves_the_frame_unresolved_and_keeps_the_curves() {
    for placement in [
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="NaN"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="0" Py="0" Pz="0" Q0="0" Q1="0" Q2="0" Q3="0"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1"/><PropertyPlacement Px="2"/></Property>"#,
        r#"<Property name="Placement" type="App::PropertyString"><String value="0"/></Property>"#,
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
<Geometry type="Part::GeomPoint"><GeomPoint X="1.25" Y="-2.5" Z="3.75"/></Geometry>
</GeometryList></Property>
{placement}
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("a sketch with an unreadable placement");
        let ir = result.ir();
        assert_eq!(
            ir.model.sketches[0].placement,
            cadmpeg_ir::sketches::SketchPlacement::Unresolved {},
            "{placement}"
        );
        assert_eq!(ir.model.sketch_entities.len(), 1, "{placement}");
        let given_up = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.message
                    .starts_with("record fcstd:native:property#Sketch:Placement given up")
            })
            .count();
        assert_eq!(given_up, 1, "{placement}: {:?}", result.report().losses);
        assert_valid_document(ir);
    }
}

#[test]
fn follows_freecad_null_axis_fallback_for_sketch_placements() {
    for (angle, axis, expected_normal, expected_x_axis) in [
        (
            0.0,
            "Ox=\"0\" Oy=\"0\" Oz=\"0\"",
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        ),
        (
            std::f64::consts::FRAC_PI_2,
            "Ox=\"0\" Oy=\"0\" Oz=\"0\"",
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
        ),
        (
            std::f64::consts::FRAC_PI_2,
            "Ox=\"1e-20\" Oy=\"0\" Oz=\"0\"",
            cadmpeg_ir::math::Vector3::new(0.0, -1.0, 0.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0" Q1="1" Q2="0" Q3="0" A="{angle}" {axis}/></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("null-axis sketch placement");
        let (origin, normal, x_axis) = result.ir().model.sketches[0]
            .resolved_placement()
            .expect("resolved sketch placement");
        assert_eq!(origin, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
        assert!((normal.x - expected_normal.x).abs() < f64::EPSILON * 16.0);
        assert!((normal.y - expected_normal.y).abs() < f64::EPSILON * 16.0);
        assert!((normal.z - expected_normal.z).abs() < f64::EPSILON * 16.0);
        assert!((x_axis.x - expected_x_axis.x).abs() < f64::EPSILON * 16.0);
        assert!((x_axis.y - expected_x_axis.y).abs() < f64::EPSILON * 16.0);
        assert!((x_axis.z - expected_x_axis.z).abs() < f64::EPSILON * 16.0);
        assert!(crate::test_support::validate_native(result.ir()).is_empty());
        assert_valid_document(result.ir());
    }
}

#[test]
fn accepts_nonzero_sketch_quaternion_below_machine_epsilon() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="1" Py="2" Pz="3" Q0="0" Q1="1e-20" Q2="0" Q3="1e-20"/></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("nonzero sketch quaternion");
    let (origin, normal, x_axis) = result.ir().model.sketches[0]
        .resolved_placement()
        .expect("resolved sketch placement");
    assert_eq!(origin, cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0));
    assert!(normal.x > 1.0 - f64::EPSILON * 16.0);
    assert!(normal.y.abs() < f64::EPSILON * 16.0);
    assert!(normal.z.abs() < f64::EPSILON * 16.0);
    assert!(x_axis.x.abs() < f64::EPSILON * 16.0);
    assert!(x_axis.y.abs() < f64::EPSILON * 16.0);
    assert!(x_axis.z < -1.0 + f64::EPSILON * 16.0);
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());
}

#[test]
fn rejects_malformed_constraint_operand_lists() {
    for document in [
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Type="20" ElementIds="0 bad" ElementPositions="0 0"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#,
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Type="20" First="0" FirstPos="invalid"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#,
    ] {
        let error = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect_err("malformed constraint operand list");
        assert!(matches!(
            error,
            cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(_))
        ));
    }
}

#[test]
fn distinguishes_missing_malformed_and_explicit_constraint_types() {
    for (type_attribute, expected_kind) in [
        (None, "missing_type"),
        (Some("bad"), "malformed_type"),
        (Some("99"), "unknown_future_constraint"),
    ] {
        let type_attribute =
            type_attribute.map_or_else(String::new, |value| format!(" Type=\"{value}\""));
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain{type_attribute} First="0" FirstPos="0"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect("constraint type admission");
        let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native { native_kind, .. } =
            result.ir().model.sketch_constraints[0].definition.kind()
        else {
            panic!("invalid or future family selected a neutral constraint");
        };
        assert_eq!(native_kind, expected_kind);
        assert_valid_document(result.ir());
    }

    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry></GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1"><Constrain Type="0" First="0" FirstPos="0"/></ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("explicit disabled constraint");
    assert!(matches!(
        result.ir().model.sketch_constraints[0].definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Disabled {}
    ));
    assert_valid_document(result.ir());
}

#[test]
fn retains_unknown_and_ambiguous_sketch_carriers_as_native() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Vendor::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="1" StartY="0" EndX="2" EndY="0"/><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("unknown and ambiguous carriers");
    let entities = &result.ir().model.sketch_entities;
    assert_eq!(entities.len(), 2);
    assert!(matches!(entities[0].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Native { native_kind }
            if native_kind == "Vendor::GeomLineSegment"
    ));
    assert!(matches!(entities[1].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Native { native_kind }
            if native_kind == "Part::GeomLineSegment"
    ));
    assert_valid_document(result.ir());
}

#[test]
pub(crate) fn transfers_point_and_elliptical_sketch_geometry_without_fabricated_defaults() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">
 <Geometry type="Part::GeomPoint"><GeomPoint X="1" Y="2" Z="0"/></Geometry>
 <Geometry type="Part::GeomEllipse"><Ellipse CenterX="3" CenterY="4" MajorRadius="6" MinorRadius="2" MajorAxisX="0" MajorAxisY="1"/></Geometry>
 <Geometry type="Part::GeomArcOfEllipse"><ArcOfEllipse CenterX="0" CenterY="0" MajorRadius="5" MinorRadius="3" MajorAngle="0.25" FirstParameter="0.5" LastParameter="1.5"/></Geometry>
 <Geometry type="Part::GeomCircle"><Circle CenterX="9" CenterY="9"/></Geometry>
 <Geometry type="Part::GeomCircle"><UID value="41"/><Circle CenterX="7" CenterY="8" Radius="0"/></Geometry>
 <Geometry type="Part::GeomLineSegment"><UID value="42"/><LineSegment StartX="1" StartY="3" EndX="2" EndY="4"/></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch geometry");
    let entities = &result.ir().model.sketch_entities;
    assert!(matches!(*entities[0].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Point { position }
            if position == cadmpeg_ir::math::Point2::new(1.0, 2.0)
    ));
    assert!(matches!(*entities[1].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Ellipse {
            major_angle: angle,
            bounds: None,
            ..
        } if (angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12
    ));
    assert!(matches!(
        *entities[2].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Ellipse {
            bounds: Some([
                actual_bounds,
                actual_bounds_2,
            ]),
            ..
        } if actual_bounds.get() == 0.5 && actual_bounds_2.get() == 1.5
    ));
    assert!(matches!(
        *entities[3].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Native { .. }
    ));
    assert!(matches!(*entities[4].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Point { position }
            if position == cadmpeg_ir::math::Point2::new(7.0, 8.0)
    ));
    assert!(matches!(*entities[5].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Line { start, end }
            if start == cadmpeg_ir::math::Point2::new(1.0, 3.0)
                && end == cadmpeg_ir::math::Point2::new(2.0, 4.0)
    ));
}

#[test]
pub(crate) fn transfers_full_and_bounded_sketch_conics() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Conics" id="1"/></Objects>
<ObjectData Count="1"><Object name="Conics"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">
 <Geometry type="Part::GeomHyperbola"><Hyperbola CenterX="1" CenterY="2" AngleXU="0.25" MajorRadius="5" MinorRadius="3"/></Geometry>
 <Geometry type="Part::GeomArcOfHyperbola"><ArcOfHyperbola CenterX="2" CenterY="3" AngleXU="0.5" MajorRadius="7" MinorRadius="4" StartAngle="-1" EndAngle="1.5"/></Geometry>
 <Geometry type="Part::GeomParabola"><Parabola CenterX="3" CenterY="4" AngleXU="0.75" Focal="2"/></Geometry>
 <Geometry type="Part::GeomArcOfParabola"><ArcOfParabola CenterX="4" CenterY="5" AngleXU="1" Focal="2.5" StartAngle="-2" EndAngle="3"/></Geometry>
 <Geometry type="Part::GeomArcOfCircle"><ArcOfCircle CenterX="0" CenterY="0" Radius="4" AngleXU="0.6" StartAngle="0.2" EndAngle="1.2"/></Geometry>
 <Geometry type="Part::GeomArcOfEllipse"><ArcOfEllipse CenterX="0" CenterY="1" AngleXU="0.3" MajorRadius="6" MinorRadius="2" StartAngle="0.4" EndAngle="1.4"/></Geometry>
</GeometryList></Property></Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch conics");
    let entities = &result.ir().model.sketch_entities;
    assert_eq!(entities.len(), 6);
    assert!(matches!(
        *entities[0].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Hyperbola { bounds: None, .. }
    ));
    assert!(matches!(
        *entities[1].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Hyperbola {
            bounds: Some(bounds),
            ..
        } if cadmpeg_ir::scalar::FiniteReal::raw_array(bounds) == [-1.0, 1.5]
    ));
    assert!(matches!(
        *entities[2].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Parabola {
            focal_length: actual_focal_length,
            bounds: None,
            ..
        } if actual_focal_length.get() == 2.0
    ));
    assert!(matches!(
        *entities[3].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Parabola {
            focal_length: actual_focal_length,
            bounds: Some(bounds),
            ..
        } if actual_focal_length.get() == 2.5
            && cadmpeg_ir::scalar::FiniteReal::raw_array(bounds) == [-2.0, 3.0]
    ));
    assert!(matches!(*entities[4].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Arc {
            start_angle: start,
            end_angle: end,
            ..
        } if (start.get() - 0.8).abs() < 1.0e-12 && (end.get() - 1.8).abs() < 1.0e-12
    ));
    assert!(matches!(
        *entities[5].geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Ellipse {
            bounds: Some(_),
            ..
        }
    ));
    assert!(entities.iter().all(|entity| !matches!(
        *entity.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Native { .. }
    )));
    assert!(result.report().losses.is_empty());
    assert_valid_document(result.ir());
}

#[test]
pub(crate) fn transfers_bounded_rational_sketch_nurbs() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="1">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1">
 <Geometry type="Part::GeomBSplineCurve"><BSplineCurve PolesCount="3" KnotsCount="2" Degree="2" IsPeriodic="0">
  <Pole X="0" Y="0" Z="0" Weight="1"/>
  <Pole X="1" Y="2" Z="0" Weight="0.5"/>
  <Pole X="3" Y="0" Z="0" Weight="1"/>
  <Knot Value="0" Mult="3"/>
  <Knot Value="1" Mult="3"/>
 </BSplineCurve></Geometry>
</GeometryList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch NURBS");
    assert!(
        matches!(result.ir().model.sketch_entities[0].geometry.definition(),
            cadmpeg_ir::sketches::SketchGeometryDefinition::Nurbs { curve }
                if curve.degree() == 2 && !curve.periodic()
                && curve.knots().as_slice() == [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
                && curve.control_points().len() == 3
                && curve.pole_rows().weights() == Some(vec![1.0, 0.5, 1.0])
        )
    );
}

#[test]
fn symmetry_uses_the_third_operand_kind_and_position() {
    use cadmpeg_ir::sketches::{SketchConstraintDefinitionInput as Constraint, SketchLocus};

    for (name, operands, expected) in [
        (
            "root point",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="-1" ThirdPos="1""#,
            "root",
        ),
        (
            "circle center",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="5" ThirdPos="3""#,
            "center",
        ),
        (
            "line midpoint",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="1" ThirdPos="3""#,
            "native",
        ),
        (
            "point entity",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="4" ThirdPos="0""#,
            "point",
        ),
        (
            "whole line",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="1" ThirdPos="0""#,
            "line",
        ),
        (
            "vertical axis",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="-2" ThirdPos="0""#,
            "vertical",
        ),
        (
            "whole circle",
            r#"First="0" FirstPos="1" Second="2" SecondPos="1" Third="5" ThirdPos="0""#,
            "native",
        ),
        (
            "root point element lists",
            r#"ElementIds="0 2 -1" ElementPositions="1 1 1""#,
            "root",
        ),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="6">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="-2" StartY="-1" EndX="2" EndY="-1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="2" StartY="-1" EndX="2" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="2" StartY="1" EndX="-2" EndY="1"/></Geometry>
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="-2" StartY="1" EndX="-2" EndY="-1"/></Geometry>
<Geometry type="Part::GeomPoint"><GeomPoint X="0" Y="0" Z="0"/></Geometry>
<Geometry type="Part::GeomCircle"><Circle CenterX="0" CenterY="0" Radius="5"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="14" {operands}/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#
        );
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .expect(name);
        let model = &decoded.ir().model;
        assert_eq!(model.sketch_constraints.len(), 1, "{name}");
        let definition = model.sketch_constraints[0].definition.kind();
        match expected {
            "root" | "center" | "point" => {
                let Constraint::PointSymmetric {
                    first,
                    second,
                    center,
                } = definition
                else {
                    panic!("{name}: expected point symmetry");
                };
                assert_eq!(
                    *first,
                    SketchLocus::Start(model.sketch_entities[0].id().clone())
                );
                assert_eq!(
                    *second,
                    SketchLocus::Start(model.sketch_entities[2].id().clone())
                );
                let expected_center = match expected {
                    "root" => SketchLocus::Entity(
                        model
                            .sketch_entities
                            .iter()
                            .find(|entity| entity.id().as_str().ends_with(":reference-root-point"))
                            .expect("root point")
                            .id()
                            .clone(),
                    ),
                    "center" => SketchLocus::Center(model.sketch_entities[5].id().clone()),
                    _ => SketchLocus::Entity(model.sketch_entities[4].id().clone()),
                };
                assert_eq!(*center, expected_center, "{name}");
            }
            "line" | "vertical" => {
                let Constraint::Symmetric {
                    first,
                    second,
                    axis,
                } = definition
                else {
                    panic!("{name}: expected mirror symmetry");
                };
                assert_eq!(
                    *first,
                    SketchLocus::Start(model.sketch_entities[0].id().clone())
                );
                assert_eq!(
                    *second,
                    SketchLocus::Start(model.sketch_entities[2].id().clone())
                );
                let expected_axis = if expected == "line" {
                    model.sketch_entities[1].id()
                } else {
                    model
                        .sketch_entities
                        .iter()
                        .find(|entity| entity.id().as_str().ends_with(":reference-vertical-axis"))
                        .expect("vertical axis")
                        .id()
                };
                assert_eq!(axis, expected_axis, "{name}");
            }
            _ => assert!(matches!(definition, Constraint::Native { .. }), "{name}"),
        }
        let native_losses = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code
                    == crate::loss::FreecadLossCode::SketchNativeConstraint
                        .note("")
                        .code
            })
            .collect::<Vec<_>>();
        if expected == "native" {
            assert_eq!(native_losses.len(), 1);
            assert_eq!(
                native_losses[0].severity,
                cadmpeg_ir::report::Severity::Blocking
            );
        } else {
            assert!(native_losses.is_empty(), "{name}");
            assert_valid_document(decoded.ir());
        }
    }
}

#[test]
pub(crate) fn neutralizes_symmetric_locus_distance_and_point_on_object_constraints() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch" id="1"/><Object type="Part::Feature" name="Source" id="2"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="4">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="4">
 <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
 <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="1" EndX="1" EndY="1"/></Geometry>
 <Geometry type="Part::GeomLineSegment"><LineSegment StartX="0.5" StartY="-1" EndX="0.5" EndY="2"/></Geometry>
<Geometry type="Part::GeomPoint"><GeomPoint X="2" Y="6" Z="0"/></Geometry>
</GeometryList></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
 <Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
 <Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
 <Geometry type="Part::GeomCircle" ref="Source.Edge1"><Circle CenterX="4" CenterY="5" Radius="2"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="17">
 <Constrain Type="14" First="0" FirstPos="1" Second="1" SecondPos="1" Third="2" ThirdPos="0"/>
 <Constrain Type="6" First="0" FirstPos="1" Second="1" SecondPos="2" Value="4" IsDriving="1"/>
 <Constrain Name="OnAxis" MetaData="reviewed" Type="13" Orientation="4" Value="0" LabelDistance="2.5" LabelPosition="0.25" IsDriving="0" IsInVirtualSpace="1" IsVisible="0" IsActive="1" First="0" FirstPos="1" Second="2" SecondPos="0"/>
 <Constrain Type="16" First="0" FirstPos="2" Second="1" SecondPos="1" Third="2" ThirdPos="0" Value="1.33" IsDriving="1"/>
 <Constrain Type="19" First="0" FirstPos="0" Value="0.75" IsDriving="1"/>
 <Constrain Type="15" InternalAlignmentType="9" InternalAlignmentIndex="2" First="0" FirstPos="0" Second="1" SecondPos="0"/>
 <Constrain Type="20" ElementIds="2 0 1" ElementPositions="0 0 0"/>
 <Constrain Type="21" MetaData="{&quot;text&quot;:&quot;R42&quot;,&quot;font&quot;:&quot;Mono&quot;,&quot;isTextHeight&quot;:false}" ElementIds="2 0" ElementPositions="0 0"/>
 <Constrain Type="0" IsActive="0"/>
 <Constrain Type="13" First="0" FirstPos="1" Second="-1" SecondPos="0"/>
 <Constrain Type="6" First="-1" FirstPos="1" Second="0" SecondPos="1" Value="2" IsDriving="1"/>
 <Constrain Type="13" First="0" FirstPos="2" Second="-3" SecondPos="0"/>
 <Constrain Type="7" First="-4" FirstPos="1" Second="0" SecondPos="1" Value="3" IsDriving="1"/>
 <Constrain Name="Repeated" Type="9" First="0" FirstPos="0" Value="0.5" IsDriving="1"/>
 <Constrain Name="Repeated" Type="8" First="3" FirstPos="1" Value="6" IsDriving="1"/>
 <Constrain Type="9" First="0" FirstPos="0" Second="-2" SecondPos="2" Value="1.5" IsDriving="1"/>
 <Constrain Type="7" First="-2" FirstPos="1" Second="3" SecondPos="1" Value="3.175" IsDriving="1"/>
</ConstraintList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("sketch constraints");
    let constraint = |index: usize| {
        result
            .ir()
            .model
            .sketch_constraints
            .iter()
            .find(|constraint| constraint.id.as_str().ends_with(&format!(":{index}")))
            .expect("constraint index")
    };
    assert!(matches!(
        constraint(1).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Symmetric { .. }
    ));
    let point_on_object = constraint(3);
    assert_eq!(point_on_object.name.as_deref(), Some("OnAxis"));
    assert_eq!(point_on_object.metadata.as_deref(), Some("reviewed"));
    assert_eq!(point_on_object.orientation, Some(4));
    assert_eq!(
        point_on_object
            .label_distance
            .map(|value| wire::value::<f64>(&value)),
        Some(2.5)
    );
    assert_eq!(
        point_on_object
            .label_position
            .map(|value| wire::value::<f64>(&value)),
        Some(0.25)
    );
    assert_eq!(point_on_object.driving, Some(false));
    assert_eq!(point_on_object.virtual_space, Some(true));
    assert_eq!(point_on_object.visible, Some(false));
    assert_eq!(point_on_object.active, Some(true));
    assert!(matches!(
        constraint(4).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::SnellsLaw { .. }
    ));
    assert!(matches!(
        constraint(5).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Weight { .. }
    ));
    assert!(matches!(
        result
            .ir()
            .model
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str().ends_with(":constraint:4"))
            .expect("Snell parameter")
            .value,
        Some(cadmpeg_ir::features::parameters::ParameterValue::Real(value)) if (value.get() - 1.33).abs() < EPS_PARAMETER_VALUE
    ));
    assert!(matches!(
        result
            .ir()
            .model
            .parameters
            .iter()
            .find(|parameter| parameter.id.as_str().ends_with(":constraint:5"))
            .expect("weight parameter")
            .value,
        Some(cadmpeg_ir::features::parameters::ParameterValue::Real(value)) if (value.get() - 0.75).abs() < EPS_PARAMETER_VALUE
    ));
    assert!(matches!(
        constraint(6).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::InternalAlignment {
            alignment: cadmpeg_ir::sketches::SketchInternalAlignment::BsplineControlPoint(2),
            ..
        }
    ));
    assert!(matches!(
        constraint(7).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Group { ref elements }
            if elements.len() == 3
    ));
    assert!(matches!(
        constraint(8).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Text {
            ref text,
            font: Some(ref font),
            is_text_height: false,
            ..
        } if text == "R42" && font == "Mono"
    ));
    assert!(matches!(
        constraint(9).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Disabled {}
    ));
    assert!(matches!(
        constraint(10).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::PointOnObject { .. }
    ));
    assert!(matches!(
        constraint(11).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::DistanceLoci { .. }
    ));
    assert!(matches!(
        constraint(12).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::PointOnObject { .. }
    ));
    assert!(matches!(
        constraint(13).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::HorizontalDistance { .. }
    ));
    assert!(matches!(
        constraint(14).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::AngleToAxis {
            axis: cadmpeg_ir::sketches::SketchAxis::Horizontal,
            ..
        }
    ));
    assert!(matches!(
        constraint(15).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::VerticalDistance {
            ref first,
            ref second,
            ..
        } if matches!(first, cadmpeg_ir::sketches::SketchLocus::Entity(id) if id.as_str().ends_with(":reference-root-point"))
            && matches!(second, cadmpeg_ir::sketches::SketchLocus::Entity(id) if id.as_str().ends_with(":4"))
    ));
    let repeated = |key: &str| {
        result
            .ir()
            .model
            .parameters
            .iter()
            .filter(|parameter| {
                parameter
                    .properties
                    .get(key)
                    .is_some_and(|name| name == "Repeated")
            })
            .map(|parameter| parameter.name.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(repeated("source_name"), ["Constraint14"]);
    assert_eq!(repeated("shadowed_name"), ["Constraint15"]);
    assert!(matches!(
        constraint(16).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::AngleToAxis {
            axis: cadmpeg_ir::sketches::SketchAxis::Vertical,
            ..
        }
    ));
    assert!(matches!(
        constraint(17).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::HorizontalDistance {
            ref first,
            ref second,
            ..
        } if matches!(first, cadmpeg_ir::sketches::SketchLocus::Entity(id) if id.as_str().ends_with(":reference-root-point"))
            && matches!(second, cadmpeg_ir::sketches::SketchLocus::Entity(id) if id.as_str().ends_with(":4"))
    ));
    assert!(result.ir().model.sketch_entities.iter().any(|entity| {
        entity.id().as_str().ends_with(":reference-horizontal-axis")
            && matches!(
                *entity.geometry.definition(),
                cadmpeg_ir::sketches::SketchGeometryDefinition::ReferenceLine { .. }
            )
    }));
    assert!(result
        .ir()
        .model
        .sketch_entities
        .iter()
        .any(|entity| entity.id().as_str().ends_with(":reference-root-point")));
    let external = result
        .ir()
        .model
        .sketch_entities
        .iter()
        .find(|entity| entity.id().as_str().ends_with(":external:0"))
        .expect("external geometry");
    assert!(matches!(
        *external.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Circle { .. }
    ));
    assert!(external
        .geometry_ref
        .as_deref()
        .is_some_and(|reference| reference.ends_with(":ExternalGeometry")));
    assert_eq!(external.endpoint_refs, ["Edge1"]);
    let unresolved_external = result
        .ir()
        .model
        .sketch_entities
        .iter()
        .find(|entity| entity.id().as_str().ends_with(":external:1"))
        .expect("link-only external geometry");
    assert!(matches!(unresolved_external.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::ExternalReference {
            document: None,
            object,
            subelements,
        } if object.as_str().ends_with("Source") && subelements == &["Edge2"]
    ));
    assert!(matches!(
        constraint(2).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::DistanceLoci { .. }
    ));
    assert!(matches!(
        constraint(3).definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::PointOnObject {
            point: cadmpeg_ir::sketches::SketchLocus::Start(_),
            ..
        }
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .all(|note| !note.code.to_string().starts_with("fcstd/sketch.")));
}

#[test]
fn neutralizes_line_midpoint_coincidence() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="2">
<Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="2" EndY="0"/></Geometry>
<Geometry type="Part::GeomPoint"><GeomPoint X="1" Y="0" Z="0"/></Geometry>
</GeometryList></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="2">
<Constrain Type="1" First="0" FirstPos="3" Second="1" SecondPos="1"/>
<Constrain Type="1" First="0" FirstPos="2" Second="1" SecondPos="3"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("midpoint constraint");

    assert!(matches!(
        result.ir().model.sketch_constraints[0].definition.kind(),
        cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Midpoint { .. }
    ));
    assert_valid_document(result.ir());
}

#[test]
fn native_constraint_unresolved_operands_keep_an_object_index_only_for_objects() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="99" First="-3" FirstPos="1" Second="7" SecondPos="2"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("native relation with unresolved operands");
    let constraints = &result.ir().model.sketch_constraints;
    assert_eq!(constraints.len(), 1);
    let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native { operands, .. } =
        constraints[0].definition.kind()
    else {
        panic!("unknown relation remains native");
    };
    assert_eq!(
        operands
            .iter()
            .map(|operand| (operand.native_kind.as_str(), operand.object_index))
            .collect::<Vec<_>>(),
        vec![("position:1", None), ("position:2", Some(7))]
    );
}

#[test]
fn native_constraint_negative_operands_resolve_to_distinct_builtin_axes() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Sketcher::SketchObject" name="Sketch"/></Objects>
<ObjectData Count="1"><Object name="Sketch"><Properties Count="2">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="Constraints" type="Sketcher::PropertyConstraintList"><ConstraintList count="1">
<Constrain Type="99" First="-1" FirstPos="0" Second="-2" SecondPos="0"/>
</ConstraintList></Property>
</Properties></Object></ObjectData></Document>"#;
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("native relation with builtin axes");
    let constraints = &result.ir().model.sketch_constraints;
    assert_eq!(constraints.len(), 1);
    let cadmpeg_ir::sketches::SketchConstraintDefinitionInput::Native { entities, .. } =
        constraints[0].definition.kind()
    else {
        panic!("unknown relation remains native");
    };
    assert_eq!(entities.len(), 2);
    for (entity, suffix, direction) in [
        (
            &entities[0],
            ":reference-horizontal-axis",
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        ),
        (
            &entities[1],
            ":reference-vertical-axis",
            cadmpeg_ir::math::Point2::new(0.0, 1.0),
        ),
    ] {
        assert!(entity.as_str().ends_with(suffix));
        let resolved = result
            .ir()
            .model
            .sketch_entities
            .iter()
            .find(|candidate| candidate.id() == entity)
            .expect("resolved builtin axis");
        assert!(matches!(resolved.geometry.definition(),
            cadmpeg_ir::sketches::SketchGeometryDefinition::ReferenceLine { origin, direction: actual }
            if *origin == cadmpeg_ir::math::Point2::new(0.0, 0.0) && actual.get() == direction));
    }
}

#[test]
fn unreadable_external_cache_does_not_abort_live_sketch_geometry() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects>
<ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="1"><Geometry type="Part::GeomLineSegment"><LineSegment StartX="0" StartY="0" EndX="2" EndY="0"/></Geometry></GeometryList></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1"><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2"><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomCircle" ref="Source.Edge1" flags="invalid"><Circle CenterX="0" CenterY="0" Radius="1"/></Geometry>
</GeometryList></Property>
</Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#;
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(document)),
            &DecodeOptions::default(),
        )
        .expect("optional cache isolated");
    assert_eq!(decoded.ir().model.sketch_entities.len(), 2);
    assert!(decoded.ir().model.sketch_entities.iter().any(|e| matches!(
        *e.geometry.definition(),
        cadmpeg_ir::sketches::SketchGeometryDefinition::Line { .. }
    )));
    assert!(decoded.report().losses.iter().any(|loss| loss.code
        == crate::loss::FreecadLossCode::SketchExternalCacheUnresolved
            .note("")
            .code));
    assert_valid_document(decoded.ir());
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

#[test]
fn external_cache_keys_use_mapped_shadow_without_changing_selector_identity() {
    for (shadow, selector) in [("shadow", "Edge2"), ("shadowed", ";mapped.Edge2")] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects><ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Source" sub="Edge2" {shadow}=";mapped.Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1" ref=""><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2" ref=""><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Source.;mapped"><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property></Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().model.sketch_entities.len(), 1);
        assert_eq!(
            result.ir().model.sketch_entities[0].endpoint_refs,
            [selector]
        );
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "sketch.external-reference-unresolved"));
    }
}

#[test]
fn current_external_keys_survive_ambiguous_legacy_aliases_and_export_indices() {
    for (reference, index_carriers, expected_selector, unresolved) in [
        ("Source.;A", "", Some(";A.Edge1"), false),
        ("Source.;B", "", Some(";B.Edge1"), false),
        ("Source.Edge1", "", None, true),
        ("Former.Edge9", r#"refIndex="1""#, Some(";B.Edge1"), false),
        ("Source.;A", r#"refIndex="9""#, None, true),
        ("Source.;A", r#"refIndex="-1""#, Some(";A.Edge1"), false),
    ] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects><ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1" shadowed=";A.Edge1"/><Link obj="Source" sub="Edge1" shadowed=";B.Edge1"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1" ref=""><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2" ref=""><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="{reference}" {index_carriers}><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property></Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let point = result
            .ir()
            .model
            .sketch_entities
            .iter()
            .find(|entity| {
                matches!(
                    entity.geometry.definition(),
                    cadmpeg_ir::sketches::SketchGeometryDefinition::Point { .. }
                )
            })
            .expect("cached point retained");
        assert_eq!(
            point.endpoint_refs,
            expected_selector.into_iter().collect::<Vec<_>>(),
            "{reference} {index_carriers}"
        );
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "sketch.external-reference-unresolved"),
            unresolved
        );
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "sketch.external-cache-unresolved"));
    }
}

#[test]
fn external_geometry_extension_refindex_is_authoritative_and_mirrors_must_agree() {
    for (geometry_index, extension_index, valid) in [("1", "1", true), ("0", "1", false)] {
        let document = format!(
            r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="2"><Object type="Sketcher::SketchObject" name="Sketch"/><Object type="Part::Feature" name="Source"/></Objects><ObjectData Count="2"><Object name="Sketch"><Properties Count="3">
<Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>
<Property name="ExternalGeometry" type="App::PropertyLinkSubList"><LinkSubList count="2"><Link obj="Source" sub="Edge1"/><Link obj="Source" sub="Edge2"/></LinkSubList></Property>
<Property name="ExternalGeo" type="Part::PropertyGeometryList"><GeometryList count="3">
<Geometry type="Part::GeomLineSegment" id="-1" ref=""><LineSegment StartX="0" StartY="0" EndX="1" EndY="0"/></Geometry>
<Geometry type="Part::GeomLineSegment" id="-2" ref=""><LineSegment StartX="0" StartY="0" EndX="0" EndY="1"/></Geometry>
<Geometry type="Part::GeomPoint" id="1" ref="Previous.Edge1" refIndex="{geometry_index}"><GeoExtensions count="1"><GeoExtension type="Sketcher::ExternalGeometryExtension" Ref="Previous.Edge1" RefIndex="{extension_index}" Flags="0"/></GeoExtensions><GeomPoint X="2" Y="3" Z="0"/></Geometry>
</GeometryList></Property></Properties></Object><Object name="Source"><Properties Count="0"/></Object></ObjectData></Document>"#
        );
        let result = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let point = result.ir().model.sketch_entities.iter().find(|entity| {
            matches!(
                entity.geometry.definition(),
                cadmpeg_ir::sketches::SketchGeometryDefinition::Point { .. }
            )
        });
        assert_eq!(point.is_some(), valid);
        if let Some(point) = point {
            assert_eq!(point.endpoint_refs, ["Edge2"]);
        }
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "sketch.external-cache-unresolved"),
            !valid
        );
    }
}

#[test]
fn sketches_attached_to_each_other_keep_their_native_definitions() {
    // The decoder keeps each object of a dependency cycle as its native
    // definition, so neither is a sketch record whose picks could close the
    // cycle; the validator's Warning for a cycle of picks is the design
    // layer's own (§5.3).
    let sketch_on = |support: &str| {
        format!(
            r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="{support}" sub=""/></LinkSubList></Property><Property name="MapMode" type="App::PropertyEnumeration"><Integer value="5"/></Property><Property name="Geometry" type="Part::PropertyGeometryList"><GeometryList count="0"/></Property>"#
        )
    };
    let document = format!(
        "<Document SchemaVersion=\"4\" FileVersion=\"1\">\n<Objects Count=\"2\">\n <Object type=\"Sketcher::SketchObject\" name=\"First\" id=\"1\"/>\n <Object type=\"Sketcher::SketchObject\" name=\"Second\" id=\"2\"/>\n</Objects>\n<ObjectData Count=\"2\">\n <Object name=\"First\"><Properties Count=\"3\">{}</Properties></Object>\n <Object name=\"Second\"><Properties Count=\"3\">{}</Properties></Object>\n</ObjectData></Document>",
        sketch_on("Second"),
        sketch_on("First"),
    );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert_valid_document(decoded.ir());
    let ir = decoded.ir();
    assert!(ir.design.sketches.is_empty(), "{:?}", ir.design.sketches);
}
