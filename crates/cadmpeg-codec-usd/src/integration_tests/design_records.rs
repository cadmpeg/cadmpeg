// SPDX-License-Identifier: Apache-2.0
//! The design records of a stage: decode, encode, and the round trip.

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::unknown::part::gives_up;
use cadmpeg_ir::CadIr;

use super::physics::{decode_at, depth_losses};
use crate::loss::UsdLossCode;
use crate::test_support::{decode, decode_bytes, encode};

const PLATE: &str = r#"#usda 1.0
(
    defaultPrim = "Plate"
    metersPerUnit = 0.01
    upAxis = "Z"
)
def Xform "Plate"
{
    def Cube "Blank"
    {
        double size = 2
    }
    def CadmpegDesign "Design"
    {
        rel cadmpeg:design:histories = </Plate/Design/Timeline>
        def Scope "Parameters"
        {
            def CadmpegParameter "Depth" (
                prepend apiSchemas = ["CadmpegExpressionAPI:value"]
            )
            {
                double cadmpeg:parameter:value = 2.5
                uniform int4 cadmpeg:parameter:dimension = (1, 0, 0, 0)
                uniform token cadmpeg:parameter:kind = "quantity"
                uniform token cadmpeg:parameter:definition = "expression"
                uniform string cadmpeg:expression:value:text = "25[mm]"
                uniform token cadmpeg:expression:value:language = "cadmpeg"
            }
            def CadmpegParameter "Turn"
            {
                double cadmpeg:parameter:value = 90
                uniform int4 cadmpeg:parameter:dimension = (0, 0, 1, 0)
                uniform token cadmpeg:parameter:kind = "quantity"
                uniform token cadmpeg:parameter:definition = "driven"
            }
        }
        def CadmpegHistory "Timeline"
        {
            uniform token cadmpeg:history:order = "ordered"
            uniform token cadmpeg:history:role = "timeline"
            rel cadmpeg:history:members = [</Plate/Design/Profile>, </Plate/Design/Extrude>]
            custom uniform int64 cadmpeg:op:value:folders:_count = 0
            custom uniform string cadmpeg:op:value:rollback:kind = "end"
        }
        def CadmpegSketch "Sketch"
        {
            matrix4d xformOp:transform = ((1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 4, 1))
            uniform token[] xformOpOrder = ["xformOp:transform"]
            uniform token cadmpeg:sketch:space = "planar"
            uniform int[] cadmpeg:sketch:entityIds = [7]
            uniform token[] cadmpeg:sketch:entityTypes = ["circle"]
            uniform int[] cadmpeg:sketch:entityPointCounts = [1]
            uniform point3d[] cadmpeg:sketch:entityPoints = [(1, 2, 0)]
            uniform int[] cadmpeg:sketch:entityScalarCounts = [1]
            uniform double[] cadmpeg:sketch:entityScalars = [0.5]
            uniform int[] cadmpeg:sketch:loopCounts = [1]
            uniform int[] cadmpeg:sketch:loopEntities = [7]
            uniform bool[] cadmpeg:sketch:loopReversed = [false]
            uniform int[] cadmpeg:sketch:constraintIds = [3]
            uniform token[] cadmpeg:sketch:constraintTypes = ["radius"]
            uniform int[] cadmpeg:sketch:constraintOperandCounts = [1]
            uniform int[] cadmpeg:sketch:operandEntities = [7]
            uniform double[] cadmpeg:sketch:constraintValues = [0.5]
            custom rel cadmpeg:op:_references = </Plate/Design/Profile>
            custom uniform int64 cadmpeg:op:owner:_ref = 0
            custom uniform int64 cadmpeg:op:plane:after:_count = 0
            custom uniform int64 cadmpeg:op:plane:inputs:_count = 0
            custom uniform string cadmpeg:op:plane:kind = "placed"
            custom uniform bool cadmpeg:op:plane:resolvedIn:_empty = true
            custom uniform string cadmpeg:op:solve:status = "current"
        }
        def CadmpegFeature "Profile"
        {
            uniform token cadmpeg:feature:operation = "sketch"
            custom rel cadmpeg:op:_references = </Plate/Design/Sketch>
            custom uniform int64 cadmpeg:op:operation:_ref = 0
        }
        def CadmpegFeature "Extrude" (
            prepend apiSchemas = ["CadmpegExtrudeAPI", "CadmpegLimitAPI:end", "CadmpegLimitAPI:start"]
        )
        {
            uniform token cadmpeg:feature:operation = "extrude"
            uniform token cadmpeg:extrude:directionType = "profileNormal"
            uniform token cadmpeg:limit:start:type = "atOrigin"
            uniform token cadmpeg:limit:end:type = "amount"
            double cadmpeg:limit:end:amount = 2.5
            double cadmpeg:limit:end:amount.connect = </Plate/Design/Parameters/Depth.cadmpeg:parameter:value>
            custom rel cadmpeg:op:_references = </Plate/Design/Sketch>
            custom uniform bool cadmpeg:op:operation:nativeOptions:_empty = true
            custom uniform bool cadmpeg:op:operation:output:_empty = true
            custom uniform string cadmpeg:op:operation:profile:at:kind = "input"
            custom uniform string cadmpeg:op:operation:profile:picks:kind = "named"
            custom uniform int64 cadmpeg:op:operation:profile:picks:value:_count = 1
            custom uniform string cadmpeg:op:operation:profile:picks:value:_0:target:kind = "sketch"
            custom uniform int64 cadmpeg:op:operation:profile:picks:value:_0:target:value:_ref = 0
            custom uniform bool cadmpeg:op:operation:sourceSettings:_empty = true
            custom uniform string cadmpeg:op:operation:span:kind = "between"
        }
    }
}
"#;

fn given_up(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<&str> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| gives_up(&loss.code))
        .map(|loss| loss.message.as_str())
        .collect()
}

fn assert_valid(ir: &CadIr) {
    let check = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    assert!(check.is_ok(), "{:#?}", check.findings);
}

/// The messages of the losses of `code`.
fn charged(result: &cadmpeg_ir::codec::DecodeResult, code: UsdLossCode) -> Vec<&str> {
    let losses = result.report().losses.iter();
    losses
        .filter(|loss| loss.code == code.kind())
        .map(|loss| loss.message.as_str())
        .collect()
}

fn design(ir: &CadIr) -> serde_json::Value {
    cadmpeg_core::serde_erase::json::to_value(&ir.design).expect("the design has a JSON form")
}

#[test]
fn a_design_prim_is_the_history_of_its_parent() {
    let result = decode(PLATE);
    assert_eq!(given_up(&result), Vec::<&str>::new());
    let design = &result.ir().design;
    let plate = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.name.as_deref() == Some("Plate"))
        .expect("the stage places the plate");
    let [scope] = design.scopes.as_slice() else {
        panic!("{:?}", design.scopes);
    };
    assert_eq!(scope.definition, plate.prototype);
    let [Container::Ordered { id, members, .. }] = design.containers.as_slice() else {
        panic!("{:?}", design.containers);
    };
    assert_eq!(scope.roots, std::slice::from_ref(id));
    assert_eq!(members.len(), 2);
    let named = |name: &str| {
        design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no feature {name}"))
    };
    assert!(matches!(
        &named("Profile").definition.operation,
        FeatureOperation::Sketch(sketch) if *sketch == design.sketches[0].id
    ));
    assert!(matches!(
        named("Extrude").definition.operation,
        FeatureOperation::Extrude(_)
    ));
}

/// The layer unit is 10 mm. CADIR holds millimetres and radians.
#[test]
fn design_numbers_are_in_cadir_units() {
    let result = decode(PLATE);
    let design = design(result.ir());
    let number = |path: &str| {
        design
            .pointer(path)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or_else(|| panic!("no number at {path}: {design}"))
    };
    for (path, expected) in [
        ("/parameters/0/value/value", 25.0),
        ("/parameters/1/value/value", std::f64::consts::FRAC_PI_2),
        ("/sketches/0/plane/resolved/origin/z", 40.0),
        ("/sketch_entities/0/definition/value/value/center/v", 20.0),
        ("/sketch_entities/0/definition/value/value/radius", 5.0),
        ("/sketch_constraints/0/relation/value/value/value", 5.0),
    ] {
        assert!((number(path) - expected).abs() < 1e-12, "{path}");
    }
}

#[test]
fn a_design_round_trips() {
    let source = decode(PLATE);
    let (text, report) = encode(source.ir());
    assert!(!report
        .losses
        .iter()
        .any(|loss| loss.code == UsdLossCode::ExportDesignNotWritten.kind()));
    let back = decode_bytes(text.as_bytes());
    assert_eq!(given_up(&back), Vec::<&str>::new());
    assert_eq!(design(back.ir()), design(source.ir()), "{text}");
}

#[test]
fn a_malformed_design_prim_is_given_up_with_what_needs_it() {
    let text = PLATE.replace(
        "uniform int[] cadmpeg:sketch:entityScalarCounts = [1]",
        "uniform int[] cadmpeg:sketch:entityScalarCounts = [2]",
    );
    let result = decode(&text);
    let design = &result.ir().design;
    assert!(design.sketches.is_empty());
    let losses = given_up(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("entityScalars"), "{losses:?}");
    for changed in ["/Plate/Design/Profile", "/Plate/Design/Extrude"] {
        assert!(losses[0].contains(changed), "{changed}: {losses:?}");
    }
    assert_eq!(design.parameters.len(), 2);
    assert_valid(result.ir());
}

#[test]
fn a_geometry_decode_charges_the_undelivered_history() {
    let result = decode_at(PLATE, DecodeDepth::Geometry);
    assert!(result.ir().design.features.is_empty());
    assert!(!result.ir().geometry.bodies.is_empty());
    assert_eq!(depth_losses(&result).len(), 1);
}

#[test]
fn a_design_that_names_a_missing_prim_is_reported() {
    let text = PLATE.replace(
        "custom rel cadmpeg:op:_references = </Plate/Design/Profile>",
        "custom rel cadmpeg:op:_references = </Plate/Design/Gone>",
    );
    let result = decode(&text);
    let losses = given_up(&result);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(losses[0].contains("/Plate/Design/Gone"), "{losses:?}");
    assert!(result.ir().design.sketches.is_empty());
    assert_valid(result.ir());
}

/// Spec §19.2: a value with no definition is a literal, of any kind and
/// dimension.
#[test]
fn a_parameter_value_without_a_definition_is_a_literal_of_its_kind() {
    use cadmpeg_ir::design::expr::{Expression, Neutral, Node};

    let quantity = |dimension: &str, value: &str| {
        format!(
            "uniform token cadmpeg:parameter:kind = \"quantity\"\n\
             uniform int4 cadmpeg:parameter:dimension = {dimension}\n\
             double cadmpeg:parameter:value = {value}"
        )
    };
    let of = |kind: &str, property: &str| {
        format!("uniform token cadmpeg:parameter:kind = \"{kind}\"\n{property}")
    };
    for (body, area) in [
        (
            of("boolean", "bool cadmpeg:parameter:booleanValue = true"),
            None,
        ),
        (
            of(
                "text",
                "string cadmpeg:parameter:textValue = \"A \\\"b\\\"\"",
            ),
            None,
        ),
        (
            of("integer", "int64 cadmpeg:parameter:integerValue = -4"),
            None,
        ),
        (quantity("(1, 0, 0, 0)", "-2.5"), None),
        (quantity("(2, 0, 0, 0)", "3"), Some(300.0)),
        (quantity("(1, 1, 0, -2)", "7"), None),
        (quantity("(0, 0, 0, 0)", "0.5"), None),
    ] {
        let text = PLATE.replace(
            "def CadmpegParameter \"Turn\"",
            &format!(
                "def CadmpegParameter \"Flag\"\n{{\n{body}\n}}\ndef CadmpegParameter \"Turn\""
            ),
        );
        let result = decode(&text);
        assert_eq!(given_up(&result), Vec::<&str>::new(), "{body}");
        let mut parameters = result.ir().design.parameters.iter();
        let flag = parameters
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .map(cadmpeg_core::text::NonBlankString::as_str)
                    == Some("Flag")
            })
            .expect("the parameter reads");
        let Some(Expression::Neutral(Neutral(node))) = flag.definition.expression() else {
            panic!("{body}: {:?}", flag.definition);
        };
        if let Some(area) = area {
            assert!(
                matches!(node, Node::Number { value, .. } if (value.get() - area).abs() < 1e-9)
            );
        }
        assert_valid(result.ir());
    }
}

/// Each property of a design prim is read or reported.
#[test]
fn a_property_that_no_record_holds_is_reported() {
    assert_eq!(
        charged(&decode(PLATE), UsdLossCode::PropertyNotTransferred),
        Vec::<&str>::new()
    );
    let text = PLATE.replace(
        "uniform token cadmpeg:extrude:directionType = \"profileNormal\"",
        "uniform token cadmpeg:extrude:directionType = \"profileNormal\"\n\
         uniform token cadmpeg:feature:status = \"stale\"\n\
         rel cadmpeg:feature:outputs = </Plate/Blank>\n\
         uniform token cadmpeg:limit:start:amount = \"far\"",
    );
    let result = decode(&text);
    let losses = charged(&result, UsdLossCode::PropertyNotTransferred);
    for name in [
        "cadmpeg:feature:status",
        "cadmpeg:feature:outputs",
        "cadmpeg:limit:start:amount",
    ] {
        assert!(
            losses.iter().any(|loss| loss.contains(name)),
            "{name}: {losses:?}"
        );
    }
}

#[test]
fn a_value_of_an_unset_parameter_stays_and_the_definition_is_reported() {
    let text = PLATE.replace(
        "cadmpeg:parameter:definition = \"driven\"",
        "cadmpeg:parameter:definition = \"unset\"",
    );
    let result = decode(&text);
    let losses = charged(&result, UsdLossCode::PropertyNotTransferred);
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(
        losses[0].contains("cadmpeg:parameter:definition"),
        "{losses:?}"
    );
    let mut parameters = result.ir().design.parameters.iter();
    let literal = parameters.any(|parameter| {
        parameter
            .name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str)
            == Some("Turn")
            && parameter.value.is_some()
            && parameter.definition.expression().is_some()
    });
    assert!(literal);
    assert_valid(result.ir());
}

#[test]
fn the_display_unit_of_a_parameter_survives_a_round_trip() {
    let text = PLATE.replace(
        "uniform int4 cadmpeg:parameter:dimension = (1, 0, 0, 0)",
        "uniform int4 cadmpeg:parameter:dimension = (1, 0, 0, 0)\n\
         uniform string cadmpeg:parameter:displayUnit = \"in\"",
    );
    let first = decode(&text);
    let unit = |ir: &CadIr| {
        let mut parameters = ir.design.parameters.iter();
        parameters.find_map(|parameter| parameter.unit.clone())
    };
    assert!(unit(first.ir()).is_some());
    let (written, _) = crate::test_support::encode(first.ir());
    assert!(
        written.contains("uniform string cadmpeg:parameter:displayUnit = \"in\""),
        "{written}"
    );
    assert_eq!(unit(decode(&written).ir()), unit(first.ir()));
}

/// A layer that the writer makes states no property that the reader leaves.
/// The plate, with the source identity `key` on the extrude feature and, when
/// `twice`, on the sketch feature too.
fn sourced_plate(key: &str, twice: bool) -> String {
    let stated = format!(
        r#"uniform string cadmpeg:sourceId:solidcraft:system = "solidcraft"
            uniform string cadmpeg:sourceId:solidcraft:value = "{key}"
            uniform string[] cadmpeg:sourceId:solidcraft:fieldNames = ["scope", "kind"]
            uniform string[] cadmpeg:sourceId:solidcraft:fieldValues = ["design", "feature"]
            uniform token cadmpeg:feature:operation ="#
    );
    let operation = "uniform token cadmpeg:feature:operation =";
    let text = PLATE.replace(
        r#"["CadmpegExtrudeAPI", "#,
        r#"["CadmpegSourceIdAPI:solidcraft", "CadmpegExtrudeAPI", "#,
    );
    match (text.rsplit_once(operation), twice) {
        (Some((head, tail)), false) => format!("{head}{stated}{tail}"),
        _ => text.replace(operation, &stated),
    }
}

fn feature_ids(ir: &CadIr) -> Vec<&str> {
    let features = ir.design.features.iter();
    features.map(|feature| feature.id.as_str()).collect()
}

#[test]
fn a_record_keeps_the_identity_of_its_source_through_a_layer() {
    let source = decode(&sourced_plate("11", false));
    assert_eq!(given_up(&source), Vec::<&str>::new());
    assert_valid(source.ir());
    assert_eq!(
        feature_ids(source.ir()),
        [
            "solidcraft:design:feature#11",
            "usd:design:feature#/Plate/Design/Profile"
        ]
    );
    for charge in [
        UsdLossCode::PropertyNotTransferred,
        UsdLossCode::ApiSchemaNotTransferred,
    ] {
        assert_eq!(charged(&source, charge), Vec::<&str>::new());
    }
    let (text, _) = encode(source.ir());
    assert!(
        text.contains(r#"uniform string cadmpeg:sourceId:solidcraft:value = "11""#),
        "{text}"
    );
    let back = decode(&text);
    assert_eq!(design(back.ir()), design(source.ir()), "{text}");
}

#[test]
fn a_history_keeps_the_design_format_of_its_source_through_a_layer() {
    let text = PLATE.replace(
        r#"def CadmpegHistory "Timeline"
        {"#,
        r#"def CadmpegHistory "Timeline" (
            prepend apiSchemas = ["CadmpegSourceIdAPI:solidcraft"]
        )
        {
            uniform string cadmpeg:sourceId:solidcraft:system = "solidcraft"
            uniform string cadmpeg:sourceId:solidcraft:value = "timeline"
            uniform string cadmpeg:sourceId:solidcraft:version = "108"
            uniform string[] cadmpeg:sourceId:solidcraft:fieldNames = ["scope", "kind"]
            uniform string[] cadmpeg:sourceId:solidcraft:fieldValues = ["design", "container"]"#,
    );
    let format = |ir: &CadIr| {
        let attributes = &ir.source.as_ref().expect("a source").attributes;
        let stated = attributes.iter();
        let mut stated = stated.filter(|(name, _)| name.as_str() == "design_format.solidcraft");
        stated.next().map(|(_, format)| format.clone())
    };
    let source = decode(&text);
    assert_eq!(given_up(&source), Vec::<&str>::new());
    assert_eq!(format(source.ir()).as_deref(), Some("108"));
    let (written, _) = encode(source.ir());
    assert!(
        written.contains(r#"uniform string cadmpeg:sourceId:solidcraft:version = "108""#),
        "{written}"
    );
    assert_eq!(format(decode(&written).ir()).as_deref(), Some("108"));
}

#[test]
fn two_prims_that_state_one_source_identity_keep_the_identities_of_their_paths() {
    let source = decode(&sourced_plate("11", true));
    assert_eq!(given_up(&source), Vec::<&str>::new());
    assert_eq!(
        feature_ids(source.ir()),
        [
            "usd:design:feature#/Plate/Design/Extrude",
            "usd:design:feature#/Plate/Design/Profile"
        ]
    );
}

#[test]
fn the_reader_takes_each_property_that_the_writer_makes() {
    for text in [PLATE, include_str!("../../schemas/examples/plate.usda")] {
        let (written, _) = crate::test_support::encode(decode(text).ir());
        let again = decode(&written);
        assert_eq!(given_up(&again), Vec::<&str>::new());
        assert_eq!(
            charged(&again, UsdLossCode::PropertyNotTransferred),
            Vec::<&str>::new()
        );
    }
}

#[test]
fn an_applied_schema_that_the_design_does_not_read_is_reported() {
    let plate = decode(include_str!("../../schemas/examples/plate.usda"));
    let hinge = decode(include_str!("../../schemas/examples/hinge.usda"));
    for (result, name) in [
        (&plate, "CadmpegSelectionAPI:profile"),
        (&plate, "CadmpegSelectionAPI:set0"),
        (&hinge, "CadmpegMateAPI"),
    ] {
        let losses = charged(result, UsdLossCode::ApiSchemaNotTransferred);
        assert!(
            losses.iter().any(|loss| loss.contains(name)),
            "{name}: {losses:?}"
        );
        assert!(
            !losses.iter().any(|loss| loss.contains("CadmpegFilletAPI")),
            "{losses:?}"
        );
    }
}

fn fillet_section(properties: &str) -> cadmpeg_ir::design::ops::dressup::FilletSection {
    use cadmpeg_ir::design::ops::dressup::FilletSet;

    const PROFILE: &str = "            uniform token cadmpeg:fillet:set0:sizeType = \"radius\"
            double cadmpeg:fillet:set0:radius = 2
            uniform token cadmpeg:fillet:set0:profile = \"circular\"
";
    let plate = include_str!("../../schemas/examples/plate.usda");
    assert!(plate.contains(PROFILE));
    let result = decode(&plate.replace(PROFILE, &format!("{properties}\n")));
    assert_eq!(given_up(&result), Vec::<&str>::new(), "{properties}");
    let charged = charged(&result, UsdLossCode::PropertyNotTransferred);
    assert!(
        !charged.iter().any(|loss| loss.contains("cadmpeg:fillet")),
        "{charged:?}"
    );
    let mut features = result.ir().design.features.iter();
    features
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Fillet(fillet) => match &fillet.sets[0] {
                FilletSet::Edges { section, .. } => Some(section.clone()),
                other => panic!("{other:?}"),
            },
            _ => None,
        })
        .expect("a fillet")
}

#[test]
fn the_profile_and_the_stations_of_a_fillet_read_from_the_schema() {
    use cadmpeg_ir::design::ops::dressup::{ConicShape, FilletProfile, FilletSize};

    let circular = fillet_section(
        "uniform token cadmpeg:fillet:set0:sizeType = \"radius\"\n\
         double cadmpeg:fillet:set0:radius = 2\n\
         uniform token cadmpeg:fillet:set0:profile = \"circular\"",
    );
    assert!(matches!(circular.profile, Some(FilletProfile::Circular)));
    let smooth = fillet_section(
        "uniform token cadmpeg:fillet:set0:sizeType = \"radius\"\n\
         double cadmpeg:fillet:set0:radius = 2\n\
         uniform token cadmpeg:fillet:set0:profile = \"curvatureContinuous\"",
    );
    assert!(matches!(
        smooth.profile,
        Some(FilletProfile::CurvatureContinuous { shape: None })
    ));
    let conic = fillet_section(
        "uniform token cadmpeg:fillet:set0:sizeType = \"radius\"\n\
         double cadmpeg:fillet:set0:radius = 2\n\
         uniform token cadmpeg:fillet:set0:profile = \"conic\"\n\
         double cadmpeg:fillet:set0:conicRho = 0.4",
    );
    let Some(FilletProfile::Conic(ConicShape::Rho { rho: Some(rho) })) = &conic.profile else {
        panic!("{conic:?}");
    };
    assert!((rho.literal().expect("a literal").get() - 0.4).abs() < 1e-12);
    let varying = fillet_section(
        "uniform token cadmpeg:fillet:set0:sizeType = \"variable\"\n\
         uniform double[] cadmpeg:fillet:set0:stations = [0, 1]\n\
         uniform double[] cadmpeg:fillet:set0:stationRadii = [1, 2]",
    );
    let Some(FilletSize::Variable(stations)) = &varying.size else {
        panic!("{varying:?}");
    };
    assert_eq!(stations.points.len(), 2);
}

#[test]
fn the_schema_examples_read_whole() {
    let read = |text: &str| {
        let result = decode(text);
        let losses = &result.report().losses;
        assert!(
            !losses
                .iter()
                .any(|loss| loss.code.to_string() == "decode/record.undecoded"),
            "{losses:#?}"
        );
        let check = cadmpeg_check::validate::validate_neutral(result.ir()).expect("validate");
        assert!(check.is_ok(), "{:#?}", check.findings);
        result
    };
    let plate = read(include_str!("../../schemas/examples/plate.usda"));
    let design = &plate.ir().design;
    assert_eq!(design.parameters.len(), 3);
    assert_eq!(design.features.len(), 3);
    assert_eq!(design.sketch_entities.len(), 4);
    assert_eq!(design.sketch_constraints.len(), 11);
    assert_eq!(plate.ir().geometry.faces.len(), 6);
    let planes = plate.ir().geometry.surfaces.iter().filter(|surface| {
        matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_))
        )
    });
    assert_eq!(planes.count(), 2);
    let hinge = read(include_str!("../../schemas/examples/hinge.usda"));
    let [joint] = hinge.ir().design.features.as_slice() else {
        panic!("{:?}", hinge.ir().design.features);
    };
    assert!(matches!(
        joint.definition.operation,
        FeatureOperation::Joint(_)
    ));
}

/// A stage that leaves a member out takes the meaning of its absence. A
/// document that leaves it unstated says so on the stage.
#[test]
fn an_unstated_member_is_not_a_default() {
    let mut ir = decode(PLATE).into_parts().0;
    let extrude = |ir: &mut CadIr, change: fn(&mut cadmpeg_ir::design::ops::swept::Extrude)| {
        ir.design
            .features
            .iter_mut()
            .filter_map(|feature| match &mut feature.definition.operation {
                FeatureOperation::Extrude(extrude) => Some(extrude),
                _ => None,
            })
            .for_each(|extrude| change(extrude));
    };
    extrude(&mut ir, |extrude| {
        assert!(extrude.origin.is_some() && extrude.direction.is_some());
        extrude.origin = None;
        extrude.direction = None;
        extrude.span = None;
    });
    for container in &mut ir.design.containers {
        if let Container::Ordered { rollback, .. } = container {
            assert!(rollback.take().is_some());
        }
    }
    let (text, _) = encode(&ir);
    let back = decode_bytes(text.as_bytes());
    assert_eq!(given_up(&back), Vec::<&str>::new());
    assert_eq!(design(back.ir()), design(&ir), "{text}");
}

/// The design of an assembly does not span a part with a design of its own.
#[test]
fn a_body_is_unproduced_in_the_design_of_its_own_definition() {
    let part = "def Xform \"NAME\" (\n    kind = \"component\"\n)\n{\n    def Cube \"Blank\"\n    {\n        double size = 2\n    }\n    def CadmpegDesign \"Design\"\n    {\n        rel cadmpeg:design:histories = <PATH/Design/Timeline>\n        def CadmpegHistory \"Timeline\"\n        {\n            uniform token cadmpeg:history:order = \"ordered\"\n            uniform token cadmpeg:history:role = \"timeline\"\n        }\n        def CadmpegParameter \"Depth\"\n        {\n            double cadmpeg:parameter:value = 2\n            uniform token cadmpeg:parameter:kind = \"quantity\"\n            uniform int4 cadmpeg:parameter:dimension = (1, 0, 0, 0)\n        }\n    }\nINNER}\n";
    let named = |name: &str, path: &str, inner: &str| {
        part.replace("NAME", name)
            .replace("PATH", path)
            .replace("INNER", inner)
    };
    let inner = named("Pin", "/Plate/Pin", "");
    let text = format!("#usda 1.0\n{}", named("Plate", "/Plate", &inner));
    let result = decode(&text);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    let mut unproduced: Vec<_> = ir
        .design
        .scopes
        .iter()
        .flat_map(|scope| &scope.unproduced)
        .collect();
    unproduced.sort();
    let mut bodies: Vec<_> = ir.geometry.bodies.iter().map(|body| &body.id).collect();
    bodies.sort();
    assert_eq!(unproduced, bodies);
    let check = cadmpeg_check::validate::validate_neutral(ir).expect("validate");
    assert!(check.is_ok(), "{:#?}", check.findings);
}
