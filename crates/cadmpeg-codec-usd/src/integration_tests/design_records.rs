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
                uniform token cadmpeg:parameter:definition = "unset"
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
    assert_eq!(design.parameters.len(), 2);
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
