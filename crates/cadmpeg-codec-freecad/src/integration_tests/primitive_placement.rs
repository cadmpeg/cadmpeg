// SPDX-License-Identifier: Apache-2.0
//! Primitive frames from CC0 recipe placements and explicit container frames.

use crate::test_support::feature_of;
use crate::test_support::test_archive::{archive, assert_valid_document, decode_document};
use crate::FcstdCodec;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_PRIMITIVE_FRAME: f64 = 1.0e-12;
const EPS_PRIMITIVE_VOLUME: f64 = 1.0e-6;
const EPS_PRIMITIVE_AREA: f64 = 1.0e-6;
const EPS_PRIMITIVE_BOX: f64 = 1.0e-6;

#[test]
fn primitive_placement_cc0_recipe_frames_and_validator() {
    for version in ["0.21.2", "1.0.2", "1.1.4"] {
        for (variant, translation) in [
            ('a', [0.0, 0.0, 0.0]),
            ('b', [5.0, -7.0, 0.0]),
            ('c', [0.0, 0.0, 0.0]),
            ('d', [5.0, -7.0, 3.0]),
        ] {
            let path = format!(
                "{}/../../corpus/freecad_fcstd/fixtures/recipe-{version}-F14{variant}.FCStd",
                env!("CARGO_MANIFEST_DIR")
            );
            let bytes = std::fs::read(path).unwrap();
            let decoded = FcstdCodec
                .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
                .unwrap();
            let design = &decoded.ir().design;
            let expected_tip = if variant == 'd' {
                "AdditiveCylinder"
            } else {
                "AdditiveBox"
            };
            let feature = design
                .features
                .iter()
                .find(|f| crate::test_support::of_object(f, expected_tip))
                .unwrap();
            let primitive = world_placement(&decoded, expected_tip);
            let container = design
                .containers
                .iter()
                .find(|c| c.id().as_str() == "fcstd:design:container#Body")
                .unwrap();
            let cadmpeg_ir::design::container::Container::Ordered {
                members, rollback, ..
            } = container
            else {
                panic!("body order")
            };
            let expected_members = match variant {
                'b' if version == "0.21.2" => &["Sketch", "SketchDatumPoint", "AdditiveBox"][..],
                'b' => &["Sketch", "AdditiveBox"][..],
                'd' if version == "0.21.2" => &[
                    "DatumPlane",
                    "Sketch",
                    "SketchDatumPoint",
                    "AdditiveCylinder",
                ][..],
                'd' => &["DatumPlane", "Sketch", "AdditiveCylinder"][..],
                _ => &["AdditiveBox"][..],
            };
            let expected_group = match variant {
                'a' | 'c' => &["AdditiveBox"][..],
                'b' if version == "0.21.2" => &["AdditiveBox", "Sketch", "SketchDatumPoint"][..],
                'b' => &["AdditiveBox", "Sketch"][..],
                'd' if version == "0.21.2" => &[
                    "DatumPlane",
                    "Sketch",
                    "AdditiveCylinder",
                    "SketchDatumPoint",
                ][..],
                'd' => &["DatumPlane", "Sketch", "AdditiveCylinder"][..],
                _ => panic!("unexpected branch"),
            };
            let actual_members = members
                .iter()
                .map(|member| {
                    let member = cadmpeg_core::serde_erase::json::to_value(member).unwrap();
                    let id = member["value"].as_str().unwrap();
                    design
                        .features
                        .iter()
                        .find(|candidate| candidate.id.as_str() == id)
                        .and_then(|candidate| candidate.name.as_deref())
                        .unwrap()
                })
                .collect::<Vec<_>>();
            assert_eq!(
                actual_members, expected_members,
                "{version} F14{variant}: Body members"
            );
            assert_eq!(expected_members.last(), Some(&expected_tip));
            assert!(
                rollback.is_none()
                    || cadmpeg_core::serde_erase::json::to_value(rollback).unwrap()["kind"]
                        == "end"
            );
            let native_properties = decoded
                .ir()
                .native
                .namespace_any("fcstd")
                .unwrap()
                .arena_as::<crate::native::PropertyRecord>("properties")
                .unwrap();
            let body_id = crate::native::native_id("object", "Body");
            let group = native_properties
                .iter()
                .find(|property| property.owner == body_id && property.name == "Group")
                .unwrap_or_else(|| panic!("{version} F14{variant}: Body.Group record"));
            let actual_native_group = group
                .links()
                .iter()
                .map(|link| {
                    link.as_ref()
                        .and_then(crate::native::LinkTarget::object)
                        .unwrap_or_else(|| panic!("{version} F14{variant}: Body.Group link"))
                        .to_owned()
                })
                .collect::<Vec<_>>();
            let expected_native_group = expected_group
                .iter()
                .map(|name| crate::native::native_id("object", name))
                .collect::<Vec<_>>();
            assert_eq!(
                actual_native_group, expected_native_group,
                "{version} F14{variant}: source Body.Group"
            );
            let tip = native_properties
                .iter()
                .find(|property| property.owner == body_id && property.name == "Tip")
                .unwrap_or_else(|| panic!("{version} F14{variant}: Body.Tip record"));
            let [Some(tip)] = tip.links() else {
                panic!("{version} F14{variant}: Body.Tip link")
            };
            assert_eq!(
                tip.object(),
                Some(crate::native::native_id("object", expected_tip).as_str()),
                "{version} F14{variant}: source Body.Tip"
            );
            let operation =
                cadmpeg_core::serde_erase::json::to_value(&feature.definition.operation).unwrap();
            assert_eq!(operation["kind"], "primitive");
            assert_eq!(
                operation["value"]["shape"]["kind"],
                if variant == 'd' { "cylinder" } else { "box" }
            );
            for (name, expected) in if variant == 'd' {
                vec![("Radius", 4.0), ("Height", 12.0)]
            } else {
                vec![("Length", 20.0), ("Width", 30.0), ("Height", 10.0)]
            } {
                let parameter = design
                    .parameters
                    .iter()
                    .find(|p| {
                        p.name
                            .as_ref()
                            .is_some_and(|actual| actual.as_str() == name)
                            && p.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                                == Some(
                                    format!("fcstd:native:property#{expected_tip}:{name}").as_str(),
                                )
                    })
                    .unwrap();
                assert!(
                    matches!(parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PRIMITIVE_FRAME)
                );
            }
            let state = crate::test_support::state_of(decoded.ir(), expected_tip, false).unwrap();
            let bodies = state
                .geometry
                .bodies
                .iter()
                .map(|body| body.id.clone())
                .collect::<Vec<_>>();
            let report =
                cadmpeg_measure::test_support::round_trip::measured("F14", &state).unwrap();
            let [body_id] = bodies.as_slice() else {
                panic!("{version} F14{variant}: expected one result")
            };
            let body = report
                .bodies()
                .iter()
                .find(|body| body.body() == body_id.as_str())
                .unwrap();
            let volume = body
                .volume()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get();
            let area = body
                .area()
                .as_ref()
                .unwrap()
                .measured()
                .unwrap()
                .value()
                .value
                .get();
            let (expected_volume, expected_area, min, max) = match variant {
                'a' => (
                    20.0 * 30.0 * 10.0,
                    2.0 * (20.0 * 30.0 + 20.0 * 10.0 + 30.0 * 10.0),
                    [0.0, 0.0, 0.0],
                    [20.0, 30.0, 10.0],
                ),
                'b' => (
                    20.0 * 30.0 * 10.0,
                    2.0 * (20.0 * 30.0 + 20.0 * 10.0 + 30.0 * 10.0),
                    [5.0, -7.0, 0.0],
                    [25.0, 23.0, 10.0],
                ),
                'c' => (
                    20.0 * 30.0 * 10.0,
                    2.0 * (20.0 * 30.0 + 20.0 * 10.0 + 30.0 * 10.0),
                    [0.0, -10.0, 0.0],
                    [20.0, 0.0, 30.0],
                ),
                'd' => (
                    std::f64::consts::PI * 4.0 * 4.0 * 12.0,
                    2.0 * std::f64::consts::PI * 4.0 * (4.0 + 12.0),
                    [1.0, -11.0, 3.0],
                    [9.0, -3.0, 15.0],
                ),
                _ => panic!("unexpected branch"),
            };
            assert!(
                (volume - expected_volume).abs() < EPS_PRIMITIVE_VOLUME,
                "{version} F14{variant}: volume {volume}"
            );
            assert!(
                (area - expected_area).abs() < EPS_PRIMITIVE_AREA,
                "{version} F14{variant}: area {area}"
            );
            let bbox = body.bbox().measured().unwrap().value();
            for (actual, expected) in bbox
                .min
                .coordinates()
                .into_iter()
                .chain(bbox.max.coordinates())
                .zip(min.into_iter().chain(max))
            {
                assert!(
                    (actual.get() - expected).abs() < EPS_PRIMITIVE_BOX,
                    "{version} F14{variant}: bounding box"
                );
            }
            let rows = primitive.rows();
            for i in 0..3 {
                assert!(
                    (rows[i][3] - translation[i]).abs() < EPS_PRIMITIVE_FRAME,
                    "{version} F14{variant}"
                );
                for j in 0..3 {
                    let expected = if variant == 'c' {
                        [[1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]][i][j]
                    } else if i == j {
                        1.0
                    } else {
                        0.0
                    };
                    assert!((rows[i][j] - expected).abs() < EPS_PRIMITIVE_FRAME);
                }
            }
            if matches!(variant, 'b' | 'd') {
                use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve};
                let sketch = design
                    .sketches
                    .iter()
                    .find(|s| s.id.as_str() == "fcstd:design:sketch#Sketch")
                    .unwrap();
                let point = design
                    .sketch_entities
                    .iter()
                    .find(|entity| {
                        entity.sketch == sketch.id
                            && matches!(
                                entity.definition,
                                EntityDefinition::Free(PlanarCurve::Point(_))
                            )
                    })
                    .unwrap();
                let EntityDefinition::Free(PlanarCurve::Point(position)) = &point.definition else {
                    panic!("unexpected branch")
                };
                assert!((position.get().u - 5.0).abs() < EPS_PRIMITIVE_FRAME);
                assert!((position.get().v + 7.0).abs() < EPS_PRIMITIVE_FRAME);
                for (index, name, expected, direction) in [
                    (0, "point_x", 5.0, "horizontal"),
                    (1, "point_y", -7.0, "vertical"),
                ] {
                    let parameter = design
                        .parameters
                        .iter()
                        .find(|p| {
                            p.name
                                .as_ref()
                                .is_some_and(|actual| actual.as_str() == name)
                                && p.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                                    == Some("fcstd:native:property#Sketch:Constraints")
                        })
                        .unwrap();
                    assert!(
                        matches!(parameter.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PRIMITIVE_FRAME)
                    );
                    let constraint = cadmpeg_core::serde_erase::json::to_value(
                        &design.sketch_constraints[index],
                    )
                    .unwrap();
                    assert_eq!(constraint["relation"]["kind"], "distance");
                    assert_eq!(constraint["relation"]["value"]["along"]["kind"], direction);
                    assert_eq!(
                        constraint["relation"]["value"]["value"]["value"],
                        parameter.id.as_str()
                    );
                    assert_eq!(
                        constraint["source_settings"]["fcstd:label_distance"]["value"]["value"],
                        10.0
                    );
                    assert_eq!(
                        constraint["source_settings"]["fcstd:label_position"]["value"]["value"],
                        0.0
                    );
                }
                if version == "0.21.2" {
                    let datum_id = crate::native::native_id("object", "SketchDatumPoint");
                    let expressions = native_properties
                        .iter()
                        .find(|property| {
                            property.owner == datum_id && property.name == "ExpressionEngine"
                        })
                        .unwrap_or_else(|| {
                            panic!("{version} F14{variant}: SketchDatumPoint expressions")
                        })
                        .values()
                        .iter()
                        .filter(|value| value.tag == "Expression")
                        .map(|value| {
                            (
                                value.attributes.get("path").map_or_else(
                                    || panic!("{version} F14{variant}: expression path"),
                                    String::as_str,
                                ),
                                value.attributes.get("expression").map_or_else(
                                    || panic!("{version} F14{variant}: expression body"),
                                    String::as_str,
                                ),
                            )
                        })
                        .collect::<Vec<_>>();
                    assert_eq!(
                        expressions.as_slice(),
                        &[
                            (
                                ".Placement.Base.x",
                                "Sketch.Placement.Base.x + Sketch.Constraints.point_x"
                            ),
                            (
                                ".Placement.Base.y",
                                "Sketch.Placement.Base.y + Sketch.Constraints.point_y"
                            ),
                            (".Placement.Base.z", "Sketch.Placement.Base.z"),
                        ],
                        "{version} F14{variant}: native datum point expressions"
                    );

                    let datum_feature = design
                        .features
                        .iter()
                        .find(|feature| crate::test_support::of_object(feature, "SketchDatumPoint"))
                        .unwrap();
                    let datum = cadmpeg_core::serde_erase::json::to_value(
                        &datum_feature.definition.operation,
                    )
                    .unwrap();
                    let point = &datum["value"]["element"]["value"][0]["resolved"];
                    for (axis, expected) in [("x", 5.0), ("y", -7.0), ("z", translation[2])] {
                        assert!(
                            (point[axis].as_f64().unwrap() - expected).abs() < EPS_PRIMITIVE_FRAME
                        );
                        let name = format!("Placement.Base.{axis}");
                        let target = design
                            .parameters
                            .iter()
                            .find(|p| {
                                p.name
                                    .as_ref()
                                    .is_some_and(|actual| actual.as_str() == name)
                                    && p.native_ref.as_ref().map(cadmpeg_ir::ids::Identity::as_str)
                                        == Some("fcstd:native:property#SketchDatumPoint:Placement")
                            })
                            .unwrap();
                        assert!(
                            matches!(target.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if (value.get() - expected).abs() < EPS_PRIMITIVE_FRAME)
                        );
                        let expression =
                            cadmpeg_core::serde_erase::json::to_value(&target.definition).unwrap();
                        let refs = expression["value"]["value"]["refs"].as_array().unwrap();
                        assert_eq!(
                            refs[0]["target"]["value"],
                            format!("fcstd:design:parameter#Sketch:Placement.Base.{axis}")
                        );
                        if axis != "z" {
                            assert_eq!(
                                refs[1]["target"]["value"],
                                format!(
                                    "fcstd:design:parameter#Sketch:constraint:{}",
                                    if axis == "x" { 1 } else { 2 }
                                )
                            );
                        }
                    }
                }
            }
            let attachments = decoded
                .ir()
                .native
                .namespace_any("fcstd")
                .unwrap()
                .arena_as::<crate::native::AttachmentRecord>("attachments")
                .unwrap();
            let attachment = attachments
                .iter()
                .find(|a| {
                    a.object.ends_with(if variant == 'd' {
                        "#AdditiveCylinder"
                    } else {
                        "#AdditiveBox"
                    })
                })
                .unwrap();
            assert_eq!(
                attachment.map_mode.unwrap().to_string(),
                if variant == 'a' {
                    "0"
                } else if variant == 'c' {
                    "5"
                } else {
                    "1"
                }
            );
            assert_eq!(attachment.supports.len(), usize::from(variant != 'a'));
            if variant != 'a' {
                let support = attachment.supports[0].as_ref().unwrap();
                assert_eq!(
                    support.object(),
                    Some(if variant == 'c' {
                        "fcstd:native:object#XZ_Plane"
                    } else if version == "0.21.2" {
                        "fcstd:native:object#SketchDatumPoint"
                    } else {
                        "fcstd:native:object#Sketch"
                    })
                );
                assert_eq!(
                    support.subelements(),
                    if variant == 'c' {
                        vec![String::new()]
                    } else {
                        vec!["Vertex1".to_owned()]
                    }
                );
            }
            assert_eq!(
                attachment.offset().unwrap().rows(),
                cadmpeg_ir::transform::Transform::identity().rows()
            );
            assert_valid_document(decoded.ir());
            assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
            assert!(!decoded
                .report()
                .losses
                .iter()
                .any(|l| l.code.local_code() == "feature.primitive-placement-unresolved"));
        }
    }
}

fn box_document(mode: &str, placement: &str) -> String {
    format!(
        r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2"><Object type="PartDesign::Body" name="Body"/><Object type="PartDesign::AdditiveBox" name="Box"/></Objects>
<ObjectData Count="2"><Object name="Body"><Properties Count="2">
<Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Box"/></LinkList></Property>
<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="20" Pz="30" Q0="0" Q1="0" Q2="1" Q3="0"/></Property>
</Properties></Object><Object name="Box"><Properties Count="5">
<Property name="Length" type="App::PropertyLength"><Float value="20"/></Property>
<Property name="Width" type="App::PropertyLength"><Float value="30"/></Property>
<Property name="Height" type="App::PropertyLength"><Float value="10"/></Property>
<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="{mode}"/></Property>
{placement}</Properties></Object></ObjectData></Document>"#
    )
}

const PLACEMENT: &str = r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="5" Py="-7" Pz="3" Q0="0" Q1="0" Q2="0" Q3="1"/></Property>"#;

fn design_primitive<'a>(
    decoded: &'a cadmpeg_ir::DecodeResult,
    name: &str,
) -> &'a cadmpeg_ir::design::ops::swept::Primitive {
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, name))
        .unwrap();
    let cadmpeg_ir::design::feature::FeatureOperation::Primitive(primitive) =
        &feature.definition.operation
    else {
        panic!("{name}")
    };
    primitive
}

fn world_placement(
    decoded: &cadmpeg_ir::DecodeResult,
    name: &str,
) -> cadmpeg_ir::transform::Transform {
    let native = decoded.ir().native.namespace_any("fcstd").unwrap();
    let objects = native
        .arena_as::<crate::native::ObjectRecord>("objects")
        .unwrap();
    let properties = native
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let nodes = native
        .arena_as::<crate::native::ProductNodeRecord>("product_nodes")
        .unwrap();
    let by_owner = crate::native::properties_by_owner(&properties);
    let parents = crate::product::ParentMap::new(&nodes, &objects, &by_owner);
    let id = crate::native::native_id("object", name);
    let object = objects
        .iter()
        .find(|object| object.id().as_str() == id)
        .unwrap();
    crate::design::primitive_placement::resolve(object, &parents, &by_owner).unwrap()
}

#[test]
fn primitive_placement_composes_the_body_frame() {
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&box_document("0", PLACEMENT))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let local = design_primitive(&decoded, "Box")
        .placement
        .as_ref()
        .unwrap()
        .resolved
        .as_ref()
        .unwrap();
    assert_eq!(
        local.origin.get(),
        cadmpeg_ir::math::Point3::new(5.0, -7.0, 3.0)
    );
    let primitive = world_placement(&decoded, "Box");
    assert_eq!(
        primitive.rows(),
        [
            [-1.0, 0.0, 0.0, 5.0],
            [0.0, -1.0, 0.0, 27.0],
            [0.0, 0.0, 1.0, 33.0],
            [0.0, 0.0, 0.0, 1.0]
        ]
    );
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

#[test]
fn primitive_placement_object_plane_modes_resolve_and_unknown_modes_emit_loss() {
    for mode in ["2", "3", "4"] {
        let decoded = decode_document(&box_document(mode, PLACEMENT)).unwrap();
        assert!(matches!(
            feature_of(decoded.ir(), "Box").definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Primitive(_)
        ));
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|l| l.code.local_code() == "feature.primitive-placement-unresolved"),
            "mode {mode} should resolve"
        );
        assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
    }
    for (mode, placement) in [("0", ""), ("54", PLACEMENT)] {
        let decoded = decode_document(&box_document(mode, placement)).unwrap();
        assert!(matches!(
            feature_of(decoded.ir(), "Box").definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Primitive(_)
        ));
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code.local_code() == "feature.primitive-placement-unresolved"));
        assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
    }
}

#[test]
fn primitive_placement_all_eight_additive_and_subtractive_families() {
    let dimensions = [
        ("Box", "Length=20 Width=30 Height=10"),
        ("Cylinder", "Radius=4 Height=12 Angle=360"),
        ("Cone", "Radius1=4 Radius2=2 Height=12 Angle=360"),
        ("Sphere", "Radius=4 Angle1=-90 Angle2=90 Angle3=360"),
        (
            "Ellipsoid",
            "Radius1=3 Radius2=5 Radius3=4 Angle1=-90 Angle2=90 Angle3=360",
        ),
        (
            "Torus",
            "Radius1=5 Radius2=2 Angle1=-180 Angle2=180 Angle3=360",
        ),
        ("Prism", "Polygon=6 Circumradius=4 Height=12"),
        (
            "Wedge",
            "Xmin=0 Ymin=0 Zmin=0 X2min=1 Z2min=1 Xmax=10 Ymax=10 Zmax=10 X2max=9 Z2max=9",
        ),
    ];
    for (family, dimensions) in dimensions {
        for prefix in ["Additive", "Subtractive"] {
            use cadmpeg_ir::design::options::{Boolean, BooleanOp};
            let properties = dimensions.split_whitespace().fold(String::new(), |mut out, pair| {
                use std::fmt::Write as _;
                let (name, value) = pair.split_once('=').unwrap();
                let (runtime, tag) = if name == "Polygon" { ("IntegerConstraint", "Integer") }
                    else if name.starts_with("Angle") { ("Angle", "Float") }
                    else if family == "Wedge" { ("Distance", "Float") }
                    else { ("Length", "Float") };
                write!(out, r#"<Property name="{name}" type="App::Property{runtime}"><{tag} value="{value}"/></Property>"#).unwrap();
                out
            });
            let count = dimensions.split_whitespace().count() + 1;
            let document = format!(
                r#"<Document SchemaVersion="4" FileVersion="1"><Objects Count="1"><Object type="PartDesign::{prefix}{family}" name="Primitive"/></Objects><ObjectData Count="1"><Object name="Primitive"><Properties Count="{count}">{properties}{PLACEMENT}</Properties></Object></ObjectData></Document>"#
            );
            let decoded = FcstdCodec
                .decode(
                    &mut Cursor::new(archive(&document)),
                    &DecodeOptions::default(),
                )
                .unwrap();
            let primitive = design_primitive(&decoded, "Primitive");
            let frame = primitive
                .placement
                .as_ref()
                .unwrap()
                .resolved
                .as_ref()
                .unwrap();
            assert_eq!(
                frame.origin.get(),
                cadmpeg_ir::math::Point3::new(5.0, -7.0, 3.0)
            );
            let expected = if prefix == "Additive" {
                BooleanOp::Join
            } else {
                BooleanOp::Cut
            };
            assert!(
                matches!(&primitive.output.boolean, Some(Boolean::Apply { op, .. }) if *op == expected)
            );
            assert_valid_document(decoded.ir());
            assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
        }
    }
}

#[test]
fn primitive_placement_resolved_attachment_does_not_apply_offset_twice() {
    let document = box_document("1", PLACEMENT)
        .replace("<Properties Count=\"5\">", "<Properties Count=\"6\">")
        .replace(
            PLACEMENT,
            &format!(
                "{PLACEMENT}{}",
                PLACEMENT.replace("name=\"Placement\"", "name=\"AttachmentOffset\"")
            ),
        );
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let placement = world_placement(&decoded, "Box");
    assert_eq!(placement.rows()[0][3], 5.0);
    assert_eq!(placement.rows()[1][3], 27.0);
    assert_eq!(placement.rows()[2][3], 33.0);
    let local = design_primitive(&decoded, "Box")
        .placement
        .as_ref()
        .unwrap()
        .resolved
        .as_ref()
        .unwrap();
    assert_eq!(
        local.origin.get(),
        cadmpeg_ir::math::Point3::new(5.0, -7.0, 3.0)
    );
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

#[test]
fn primitive_placement_nested_part_uses_n12_container_frames() {
    for part_x in [100.0, 120.0] {
        let document = box_document("0", PLACEMENT)
            .replace("<Objects Count=\"2\">", "<Objects Count=\"3\"><Object type=\"App::Part\" name=\"Part\"/>")
            .replace("<ObjectData Count=\"2\">", "<ObjectData Count=\"3\">")
            .replace("Px=\"10\" Py=\"20\" Pz=\"30\" Q0=\"0\" Q1=\"0\" Q2=\"1\" Q3=\"0\"", "Px=\"2\" Py=\"3\" Pz=\"0\" Q0=\"0\" Q1=\"0\" Q2=\"0\" Q3=\"1\"")
            .replace("</ObjectData>", &format!(r#"<Object name="Part"><Properties Count="2"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Body"/></LinkList></Property><Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="{part_x}" Py="20" Pz="5" Q0="0" Q1="0" Q2="0.7071067811865475" Q3="0.7071067811865476"/></Property></Properties></Object></ObjectData>"#));
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(&document)),
                &DecodeOptions::default(),
            )
            .unwrap();
        let placement = world_placement(&decoded, "Box");
        for (row, expected) in [part_x + 4.0, 27.0, 8.0].into_iter().enumerate() {
            assert!((placement.rows()[row][3] - expected).abs() < EPS_PRIMITIVE_FRAME);
        }
        assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
    }
}

#[test]
fn primitive_placement_missing_container_frame_and_cycle_emit_loss() {
    let document = box_document("0", PLACEMENT);
    let body_placement = r#"<Property name="Placement" type="App::PropertyPlacement"><PropertyPlacement Px="10" Py="20" Pz="30" Q0="0" Q1="0" Q2="1" Q3="0"/></Property>"#;
    for document in [
        document
            .replace(body_placement, "")
            .replace("<Properties Count=\"2\">", "<Properties Count=\"1\">"),
        document.replace(
            "<LinkList count=\"1\"><Link value=\"Box\"/>",
            "<LinkList count=\"2\"><Link value=\"Body\"/><Link value=\"Box\"/>",
        ),
    ] {
        let decoded = decode_document(&document).unwrap();
        assert!(matches!(
            feature_of(decoded.ir(), "Box").definition.operation,
            cadmpeg_ir::design::feature::FeatureOperation::Primitive(_)
        ));
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code.local_code() == "feature.primitive-placement-unresolved"));
    }
}

#[test]
fn primitive_placement_prefers_attachment_support_over_legacy_support() {
    let aliases = ["Support", "AttachmentSupport"].map(|name| format!(r#"<Property name="{name}" type="App::PropertyLinkSubList"><LinkSubList count="0"/></Property>"#)).join("");
    let document = box_document("1", PLACEMENT)
        .replace("<Properties Count=\"5\">", "<Properties Count=\"7\">")
        .replace(PLACEMENT, &format!("{PLACEMENT}{aliases}"));
    let decoded = decode_document(&document).unwrap();
    assert!(matches!(
        feature_of(decoded.ir(), "Box").definition.operation,
        cadmpeg_ir::design::feature::FeatureOperation::Primitive(_)
    ));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "feature.primitive-placement-unresolved"));
    assert!(design_primitive(&decoded, "Box").placement.is_some());
    assert!(crate::test_support::validate_native(decoded.ir()).is_empty());
}

#[test]
fn primitive_placement_ignores_a_support_that_names_no_object() {
    let unattached = box_document("0", PLACEMENT)
        .replace(
            r#"<Property name="MapMode" type="App::PropertyEnumeration"><Integer value="0"/></Property>"#,
            "",
        );
    for support in [
        r#"<Property name="AttachmentSupport" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="" sub="Face1"/></LinkSubList></Property>"#,
        r#"<Property name="Support" type="App::PropertyLinkSubList"><LinkSubList count="1"><Link obj="Body" sub="Face1"/></LinkSubList></Property>"#,
    ] {
        let document = unattached.replace(PLACEMENT, &format!("{PLACEMENT}{support}"));
        let decoded = decode_document(&document).unwrap();
        assert!(decoded.report().losses.iter().all(|loss| {
            loss.code.to_string() != "fcstd/feature.primitive-placement-unresolved"
        }));
    }
}

#[test]
fn primitive_placement_with_multiple_part_parents_keeps_the_first_container() {
    let document = box_document("0", PLACEMENT).replace("PartDesign::Body", "App::Part")
        .replace("<Objects Count=\"2\">", "<Objects Count=\"3\"><Object type=\"App::Part\" name=\"OtherBody\"/>")
        .replace("<ObjectData Count=\"2\">", "<ObjectData Count=\"3\">")
        .replace("</ObjectData>", &format!(r#"<Object name="OtherBody"><Properties Count="2"><Property name="Group" type="App::PropertyLinkList"><LinkList count="1"><Link value="Box"/></LinkList></Property>{PLACEMENT}</Properties></Object></ObjectData>"#));
    let decoded = FcstdCodec
        .decode(
            &mut Cursor::new(archive(&document)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let given_up = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), 1, "{given_up:?}");
    assert!(given_up[0].starts_with("record fcstd:native:property#Body:Group given up"));
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|l| l.code.local_code() == "feature.primitive-placement-unresolved"));
    let local = design_primitive(&decoded, "Box")
        .placement
        .as_ref()
        .unwrap()
        .resolved
        .as_ref()
        .unwrap();
    assert_eq!(
        local.origin.get(),
        cadmpeg_ir::math::Point3::new(5.0, -7.0, 3.0)
    );
    let world = world_placement(&decoded, "Box");
    assert_eq!(world.rows()[0][3], 10.0);
    assert_eq!(world.rows()[1][3], -14.0);
    assert_eq!(world.rows()[2][3], 6.0);
    let findings = crate::test_support::validate_native(decoded.ir());
    assert!(findings.is_empty(), "{findings:?}");
}
