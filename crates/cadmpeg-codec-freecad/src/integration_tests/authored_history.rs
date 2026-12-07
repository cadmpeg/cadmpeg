// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::FcstdCodec;

const LENGTH_TOLERANCE: f64 = 1.0e-12;
const VOLUME_TOLERANCE: f64 = 1.0e-6;
const AREA_TOLERANCE: f64 = 1.0e-6;
const BOUNDS_TOLERANCE: f64 = 1.0e-6;

fn owner<'ir>(
    model: &'ir cadmpeg_ir::document::Model,
    occurrence: &OccurrenceId,
) -> &'ir ProductDefinition {
    cadmpeg_ir::products::owner(&model.product_definitions, occurrence)
        .expect("every occurrence has an owning definition")
}

#[test]
fn authored_design_history_keeps_sketches_constraints_and_operations() {
    let bytes = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let design = &decoded.ir().design;
    assert_eq!(design.sketches.len(), 2);
    let sketch = |name: &str| {
        design
            .sketches
            .iter()
            .find(|sketch| sketch.id.as_str() == format!("fcstd:design:sketch#{name}"))
            .unwrap()
    };
    let pad = sketch("PadSketch");
    let pocket = sketch("PocketSketch");
    let entities = |sketch: &cadmpeg_ir::design::ops::sketch::Sketch| {
        design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == sketch.id && entity.native_ref.is_some())
            .collect::<Vec<_>>()
    };
    let rectangle = entities(pad);
    assert_eq!(rectangle.len(), 4);
    for (entity, (start, end)) in rectangle.iter().zip([
        ([0.0, 0.0], [24.0, 0.0]),
        ([24.0, 0.0], [24.0, 16.0]),
        ([24.0, 16.0], [0.0, 16.0]),
        ([0.0, 16.0], [0.0, 0.0]),
    ]) {
        let EntityDefinition::Free(PlanarCurve::Line {
            start: actual_start,
            end: actual_end,
        }) = &entity.definition
        else {
            panic!("rectangle side")
        };
        for (actual, expected) in [
            actual_start.get().u,
            actual_start.get().v,
            actual_end.get().u,
            actual_end.get().v,
        ]
        .into_iter()
        .zip(start.into_iter().chain(end))
        {
            assert!((actual - expected).abs() < LENGTH_TOLERANCE);
        }
    }
    let circle = entities(pocket);
    assert_eq!(circle.len(), 1);
    assert!(
        matches!(&circle[0].definition, EntityDefinition::Free(PlanarCurve::Circle { center, radius }) if (center.get().u - 12.0).abs() < LENGTH_TOLERANCE && (center.get().v - 8.0).abs() < LENGTH_TOLERANCE && (radius.get() - 3.0).abs() < LENGTH_TOLERANCE)
    );
    let SketchPlane::Placed(plane) = &pocket.plane else {
        panic!("placed")
    };
    assert!((plane.resolved.as_ref().unwrap().origin.get().z - 10.0).abs() < LENGTH_TOLERANCE);
    let constraints = |sketch: &cadmpeg_ir::design::ops::sketch::Sketch| {
        design
            .sketch_constraints
            .iter()
            .filter(|c| c.sketch == sketch.id)
            .map(|c| json::to_value(&c.relation).unwrap())
            .collect::<Vec<_>>()
    };
    let pad_constraints = constraints(pad);
    let pocket_constraints = constraints(pocket);
    assert_eq!(pad_constraints.len(), 4);
    assert_eq!(pocket_constraints.len(), 1);
    for (index, direction) in [(0, "horizontal"), (1, "vertical")] {
        assert_eq!(pad_constraints[index]["kind"], direction);
        assert_eq!(
            pad_constraints[index]["value"]["a"]["value"],
            rectangle[index].id.as_str()
        );
    }
    let value = |id: &str| match &design
        .parameters
        .iter()
        .find(|p| p.id.as_str() == id)
        .unwrap()
        .value
    {
        Some(ParameterValue::Number(value)) => value.get(),
        _ => panic!("number"),
    };
    for (index, expected) in [(2, 24.0), (3, 16.0)] {
        let relation = &pad_constraints[index];
        assert_eq!(relation["kind"], "distance");
        assert_eq!(
            relation["value"]["a"]["value"],
            format!("{}:start", rectangle[index - 2].id.as_str())
        );
        assert_eq!(
            relation["value"]["b"]["value"],
            format!("{}:end", rectangle[index - 2].id.as_str())
        );
        assert!(
            (value(relation["value"]["value"]["value"].as_str().unwrap()) - expected).abs()
                < LENGTH_TOLERANCE
        );
    }
    let radial = &pocket_constraints[0];
    assert_eq!(radial["kind"], "radial");
    assert_eq!(radial["value"]["of"], circle[0].id.as_str());
    assert_eq!(radial["value"]["measure"], "diameter");
    assert!(
        (value(radial["value"]["value"]["value"].as_str().unwrap()) - 6.0).abs() < LENGTH_TOLERANCE
    );
    let operation = |name: &str| {
        json::to_value(
            &design
                .features
                .iter()
                .find(|f| crate::test_support::of_object(f, name))
                .unwrap()
                .definition
                .operation,
        )
        .unwrap()
    };
    for (name, expected_sketch, expected_op, expected_length) in [
        ("Pad", &pad.id, "new_body", 10.0),
        ("Pocket", &pocket.id, "apply", 6.0),
    ] {
        let op = operation(name);
        assert_eq!(op["kind"], "extrude");
        assert_eq!(
            op["value"]["profile"]["picks"]["value"][0]["target"]["value"],
            expected_sketch.as_str()
        );
        assert_eq!(op["value"]["output"]["boolean"]["kind"], expected_op);
        if name == "Pocket" {
            assert_eq!(op["value"]["output"]["boolean"]["op"]["kind"], "cut");
        }
        assert!(
            (value(
                op["value"]["span"]["end"]["value"]["value"]
                    .as_str()
                    .unwrap()
            ) - expected_length)
                .abs()
                < LENGTH_TOLERANCE
        );
    }
    for (name, expected_volume, expected_area, bounds) in [
        (
            "Pad",
            24.0 * 16.0 * 10.0,
            2.0 * (24.0 * 16.0 + 24.0 * 10.0 + 16.0 * 10.0),
            [0.0, 0.0, 0.0, 24.0, 16.0, 10.0],
        ),
        (
            "Pocket",
            24.0 * 16.0 * 10.0 - std::f64::consts::PI * 3.0 * 3.0 * 6.0,
            2.0 * (24.0 * 16.0 + 24.0 * 10.0 + 16.0 * 10.0)
                + 2.0 * std::f64::consts::PI * 3.0 * 6.0,
            [0.0, 0.0, 0.0, 24.0, 16.0, 10.0],
        ),
        (
            "Fillet",
            3830.0 - 103.0 * std::f64::consts::PI / 2.0,
            1546.0 + 83.0 * std::f64::consts::PI / 2.0,
            [0.0, 0.0, 0.0, 24.0, 16.0, 10.0],
        ),
    ] {
        // The state after each feature: an evaluation, or the Body's current
        // state at its `Tip` (§5.4).
        let state = crate::test_support::state_of(decoded.ir(), name, false)
            .unwrap_or_else(|| panic!("{name}: no state"));
        let [body] = state.geometry.bodies.as_slice() else {
            panic!(
                "{name}: expected one result body, got {:?}",
                state.geometry.bodies
            )
        };
        let measures =
            cadmpeg_measure::test_support::round_trip::measured("design_history", &state).unwrap();
        let body = measures
            .bodies()
            .iter()
            .find(|row| row.body() == body.id.as_str())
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
        assert!(
            (volume - expected_volume).abs() < VOLUME_TOLERANCE,
            "{name}: volume {volume}"
        );
        let area = body
            .area()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            (area - expected_area).abs() < AREA_TOLERANCE,
            "{name}: area {area}"
        );
        let bbox = body.bbox().measured().unwrap().value();
        for (actual, expected) in bbox
            .min
            .coordinates()
            .into_iter()
            .chain(bbox.max.coordinates())
            .zip(bounds)
        {
            assert!(
                (actual.get() - expected).abs() < BOUNDS_TOLERANCE,
                "{name}: bounding box"
            );
        }
    }
    let fillet = operation("Fillet");
    assert_eq!(fillet["kind"], "fillet");
    assert!(
        (value(
            fillet["value"]["sets"][0]["section"]["size"]["value"]["value"]
                .as_str()
                .unwrap()
        ) - 1.0)
            .abs()
            < LENGTH_TOLERANCE
    );
    let properties = decoded
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let base = properties
        .iter()
        .find(|property| {
            property.owner == crate::native::native_id("object", "Fillet")
                && property.name == "Base"
        })
        .unwrap();
    let [Some(link)] = base.links() else {
        panic!("Fillet.Base link")
    };
    assert_eq!(link.document(), None);
    let pocket_id = crate::native::native_id("object", "Pocket");
    assert_eq!(link.object(), Some(pocket_id.as_str()));
    assert_eq!(link.subelements(), ["Edge1"]);
    assert_eq!(
        fillet["value"]["sets"][0]["edges"]["native"][0],
        base.id.as_str()
    );
    assert_eq!(
        fillet["value"]["sets"][0]["edges"]["picks"]["value"][0]["native"]["value"]["value"],
        "Edge1"
    );
    let pocket = crate::test_support::state_of(decoded.ir(), "Pocket", false).unwrap();
    let geometry = &pocket.geometry;
    let vertex_position = |id: &cadmpeg_ir::ids::VertexId| {
        let vertex = geometry
            .vertices
            .iter()
            .find(|vertex| &vertex.id == id)
            .unwrap();
        geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    let at_bottom = |point: cadmpeg_ir::math::Point3| {
        point.x.abs() < LENGTH_TOLERANCE
            && point.y.abs() < LENGTH_TOLERANCE
            && point.z.abs() < LENGTH_TOLERANCE
    };
    let at_top = |point: cadmpeg_ir::math::Point3| {
        point.x.abs() < LENGTH_TOLERANCE
            && point.y.abs() < LENGTH_TOLERANCE
            && (point.z - 10.0).abs() < LENGTH_TOLERANCE
    };
    let edge = geometry
        .edges
        .iter()
        .find(|edge| {
            edge.ends.as_ref().is_some_and(|ends| {
                let (start, end) = (vertex_position(&ends.start), vertex_position(&ends.end));
                (at_bottom(start) && at_top(end)) || (at_top(start) && at_bottom(end))
            })
        })
        .expect("the Pocket state holds the edge Fillet.Edge1 names");
    let curve_id = edge.curve().unwrap();
    let curve = geometry
        .curves
        .iter()
        .find(|curve| &curve.id == curve_id)
        .unwrap();
    let Some(SolvedCurveGeometry::Line(line)) = curve.geometry.solved() else {
        panic!("Fillet.Edge1 is not a line")
    };
    let direction = *line.direction().as_raw();
    assert!(
        direction.x.abs() < LENGTH_TOLERANCE
            && direction.y.abs() < LENGTH_TOLERANCE
            && (direction.z.abs() - 1.0).abs() < LENGTH_TOLERANCE,
        "Fillet.Edge1 direction: {direction:?}"
    );
    let edges = &fillet["value"]["sets"][0]["edges"];
    assert_eq!(edges["at"]["kind"], "input");
    let resolved = &edges["picks"]["value"][0]["resolved"];
    assert_eq!(resolved.as_array().map(Vec::len), Some(1));
    assert_eq!(resolved[0]["kind"], "edge");
    assert_eq!(resolved[0]["value"], edge.id.as_str());
}

#[test]
fn dress_up_after_a_member_that_changes_no_solid_pins_its_edges_to_its_base_state() {
    let bytes = include_bytes!("../../../../corpus/freecad_fcstd/fixtures/design_history.FCStd");
    let bytes = crate::test_support::test_archive::rewrite_entry(bytes, "Document.xml", |xml| {
        let xml = std::str::from_utf8(xml).unwrap();
        let group =
            "<Link value=\"PocketSketch\"/>\n                        <Link value=\"Pocket\"/>";
        assert_eq!(xml.matches(group).count(), 1);
        xml.replace(
            group,
            "<Link value=\"Pocket\"/>\n                        <Link value=\"PocketSketch\"/>",
        )
        .into_bytes()
    });
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let fillet = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Fillet"))
        .unwrap();
    let fillet = json::to_value(&fillet.definition.operation).unwrap();
    let edges = &fillet["value"]["sets"][0]["edges"];
    assert_eq!(edges["at"]["kind"], "pinned");
    assert_eq!(edges["at"]["value"]["kind"], "after");
    assert_eq!(
        edges["at"]["value"]["value"]["value"],
        "fcstd:design:feature#Pocket"
    );
    let pocket = crate::test_support::state_of(decoded.ir(), "Pocket", false).unwrap();
    let resolved = edges["picks"]["value"][0]["resolved"][0]["value"]
        .as_str()
        .unwrap();
    assert!(
        pocket
            .geometry
            .edges
            .iter()
            .any(|edge| edge.id.as_str() == resolved),
        "Fillet.Edge1 resolves to {resolved}, an edge of the Pocket state"
    );
    let findings = cadmpeg_ir::validate_neutral(decoded.ir()).unwrap().findings;
    assert!(
        findings
            .iter()
            .all(|finding| { finding.entity.as_deref() != Some("fcstd:design:feature#Fillet") }),
        "{findings:#?}"
    );
}

#[test]
fn authored_core_product_keeps_primitive_dimensions_and_results() {
    use cadmpeg_measure::report::RowPlacement;

    let bytes =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/core_design_product.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let model = &decoded.ir().model;
    let design = &decoded.ir().design;
    let feature = |name: &str| {
        design
            .features
            .iter()
            .find(|feature| crate::test_support::of_object(feature, name))
            .unwrap()
    };
    let operation = |name: &str| json::to_value(&feature(name).definition.operation).unwrap();
    let value = |id: &str| match &design
        .parameters
        .iter()
        .find(|p| p.id.as_str() == id)
        .unwrap()
        .value
    {
        Some(ParameterValue::Number(value)) => value.get(),
        _ => panic!("number"),
    };
    for (name, shape, dimensions) in [
        (
            "Box",
            "box",
            vec![("Length", 30.0), ("Width", 20.0), ("Height", 10.0)],
        ),
        (
            "Cylinder",
            "cylinder",
            vec![
                ("Radius", 4.0),
                ("Height", 16.0),
                ("Angle", std::f64::consts::TAU),
            ],
        ),
    ] {
        let op = operation(name);
        assert_eq!(op["kind"], "primitive");
        assert_eq!(op["value"]["shape"]["kind"], shape);
        for (field, expected) in dimensions {
            assert!(
                (value(&format!("fcstd:design:parameter#{name}:{field}")) - expected).abs()
                    < LENGTH_TOLERANCE
            );
        }
    }
    let cylinder = operation("Cylinder");
    for (axis, expected) in [("x", 15.0), ("y", 10.0), ("z", 0.0)] {
        assert!(
            (cylinder["value"]["placement"]["resolved"]["origin"][axis]
                .as_f64()
                .unwrap()
                - expected)
                .abs()
                < LENGTH_TOLERANCE
        );
    }
    let cut = operation("Cut");
    assert_eq!(cut["kind"], "combine");
    assert_eq!(cut["value"]["op"]["kind"], "cut");
    assert_eq!(
        cut["value"]["target"]["picks"]["value"][0]["target"]["value"],
        feature("Box").id.as_str()
    );
    assert_eq!(
        cut["value"]["tools"]["picks"]["value"][0]["target"]["value"],
        feature("Cylinder").id.as_str()
    );
    assert_eq!(operation("DesignedFeature")["kind"], "stored");
    let properties = decoded
        .ir()
        .native
        .namespace("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    let length = properties
        .iter()
        .find(|property| {
            property.owner == crate::native::native_id("object", "DesignedFeature")
                && property.name == "Length"
        })
        .unwrap();
    let [stored_value] = length.values() else {
        panic!("one authored feature length")
    };
    let length = stored_value.attributes["value"].parse::<f64>().unwrap();
    assert!((length - 5.0).abs() < LENGTH_TOLERANCE);
    let [profile] = design.sketches.as_slice() else {
        panic!("one profile")
    };
    assert_eq!(profile.id.as_str(), "fcstd:design:sketch#Profile");
    let geometry = design
        .sketch_entities
        .iter()
        .filter(|entity| entity.sketch == profile.id && entity.native_ref.is_some())
        .collect::<Vec<_>>();
    assert_eq!(geometry.len(), 4);
    for (entity, (start, end)) in geometry.iter().zip([
        ([0.0, 0.0], [12.0, 0.0]),
        ([12.0, 0.0], [12.0, 8.0]),
        ([12.0, 8.0], [0.0, 8.0]),
        ([0.0, 8.0], [0.0, 0.0]),
    ]) {
        let EntityDefinition::Free(PlanarCurve::Line {
            start: actual_start,
            end: actual_end,
        }) = &entity.definition
        else {
            panic!("profile side")
        };
        for (actual, expected) in [
            actual_start.get().u,
            actual_start.get().v,
            actual_end.get().u,
            actual_end.get().v,
        ]
        .into_iter()
        .zip(start.into_iter().chain(end))
        {
            assert!((actual - expected).abs() < LENGTH_TOLERANCE);
        }
    }
    let constraints = design
        .sketch_constraints
        .iter()
        .filter(|constraint| constraint.sketch == profile.id)
        .map(|constraint| json::to_value(&constraint.relation).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(constraints.len(), 4);
    for (index, direction) in [(0, "horizontal"), (1, "vertical")] {
        assert_eq!(constraints[index]["kind"], direction);
        assert_eq!(
            constraints[index]["value"]["a"]["value"],
            geometry[index].id.as_str()
        );
    }
    for (index, expected) in [(2, 12.0), (3, 8.0)] {
        assert_eq!(constraints[index]["kind"], "distance");
        assert_eq!(
            constraints[index]["value"]["a"]["value"],
            format!("{}:start", geometry[index - 2].id.as_str())
        );
        assert_eq!(
            constraints[index]["value"]["b"]["value"],
            format!("{}:end", geometry[index - 2].id.as_str())
        );
        assert!(
            (value(
                constraints[index]["value"]["value"]["value"]
                    .as_str()
                    .unwrap()
            ) - expected)
                .abs()
                < LENGTH_TOLERANCE
        );
    }
    let source = properties.iter().find(|p| {
        p.owner == crate::native::native_id("object", "DesignedFeature") && p.name == "Profile"
    });
    if let Some(source) = source {
        assert!(source
            .links()
            .iter()
            .flatten()
            .any(|link| link.object() == Some("fcstd:native:object#Profile")));
    }
    let product = model
        .product_definitions
        .iter()
        .find(|definition| definition.source_name.as_deref() == Some("Product"))
        .unwrap();
    assert_eq!(product.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(product.label.as_deref(), Some("CC0 Product"));
    let product_occurrence = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str() == "fcstd:model:occurrence#Product:container")
        .unwrap();
    assert!(owner(model, &product_occurrence.id).is_root());
    assert_eq!(product_occurrence.prototype, product.id);
    // The part owns its members' occurrences, in member order.
    let members = ["Box", "Cylinder", "Cut", "Profile", "DesignedFeature"].map(|name| {
        model
            .occurrences
            .iter()
            .find(|occurrence| {
                occurrence
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(crate::native::native_id("object", name).as_str())
            })
            .unwrap()
            .id
            .clone()
    });
    assert_eq!(product.occurrences, members);
    let cylinder_occurrence = model
        .occurrences
        .iter()
        .find(|occurrence| occurrence.id.as_str().ends_with("#Cylinder:container"))
        .unwrap();
    let frame = cylinder_occurrence.transform.unwrap().rows();
    for (actual, expected) in [frame[0][3], frame[1][3], frame[2][3]]
        .into_iter()
        .zip([15.0, 10.0, 0.0])
    {
        assert!((actual - expected).abs() < LENGTH_TOLERANCE);
    }
    let occurrence = model
        .occurrences
        .iter()
        .find(|occurrence| {
            occurrence
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                .is_some_and(|id| id.ends_with("#Occurrence"))
        })
        .unwrap();
    assert!(owner(model, &occurrence.id).is_root());
    let prototype = model
        .product_definitions
        .iter()
        .find(|prototype| prototype.id == occurrence.prototype)
        .unwrap();
    assert_eq!(prototype.source_name.as_deref(), Some("DesignedFeature"));
    let rows = occurrence.transform.unwrap().rows();
    for (actual, expected) in [rows[0][3], rows[1][3], rows[2][3]]
        .into_iter()
        .zip([40.0, 0.0, 0.0])
    {
        assert!((actual - expected).abs() < LENGTH_TOLERANCE);
    }
    let sheets = &decoded.ir().design.spreadsheets;
    assert_eq!(sheets.len(), 1);
    let sheet = &sheets[0];
    assert_eq!(sheet.cells().len(), 4);
    for (address, expected) in [("A1", "Length"), ("A2", "Width")] {
        let cell = sheet
            .cells()
            .iter()
            .find(|cell| cell.address.a1() == address)
            .unwrap();
        let parameter = design
            .parameters
            .iter()
            .find(|parameter| parameter.id == cell.parameter)
            .unwrap();
        assert!(matches!(&parameter.value, Some(ParameterValue::Text(value)) if value == expected));
    }
    for (address, expected) in [("B1", 30.0), ("B2", 20.0)] {
        let cell = sheet
            .cells()
            .iter()
            .find(|cell| cell.address.a1() == address)
            .unwrap();
        let parameter = design
            .parameters
            .iter()
            .find(|parameter| parameter.id == cell.parameter)
            .unwrap();
        let Some(ParameterValue::Number(value)) = &parameter.value else {
            panic!("{address}: length")
        };
        if address == "B1" {
            assert_eq!(parameter.name.as_ref().unwrap().as_str(), "ProductLength");
        }
        assert!((value.get() - expected).abs() < LENGTH_TOLERANCE);
    }
    let report =
        cadmpeg_measure::test_support::round_trip::measured("core_design_product", decoded.ir())
            .unwrap();
    for (name, expected_volume, expected_area, bounds) in [
        (
            "Box",
            30.0 * 20.0 * 10.0,
            2.0 * (30.0 * 20.0 + 20.0 * 10.0 + 30.0 * 10.0),
            [0.0, 0.0, 0.0, 30.0, 20.0, 10.0],
        ),
        (
            "Cylinder",
            std::f64::consts::PI * 4.0 * 4.0 * 16.0,
            2.0 * std::f64::consts::PI * 4.0 * (4.0 + 16.0),
            [-4.0, -4.0, 0.0, 4.0, 4.0, 16.0],
        ),
        (
            "Cut",
            30.0 * 20.0 * 10.0 - std::f64::consts::PI * 4.0 * 4.0 * 10.0,
            2.0 * (30.0 * 20.0 + 20.0 * 10.0 + 30.0 * 10.0)
                + 2.0 * std::f64::consts::PI * 4.0 * (10.0 - 4.0),
            [0.0, 0.0, 0.0, 30.0, 20.0, 10.0],
        ),
        (
            "DesignedFeature",
            12.0 * 8.0 * 5.0,
            2.0 * (12.0 * 8.0 + 8.0 * 5.0 + 12.0 * 5.0),
            [0.0, 0.0, 0.0, 12.0, 8.0, 5.0],
        ),
    ] {
        let at = cadmpeg_ir::design::refs::Position::After(
            cadmpeg_ir::design::refs::Member::Feature(feature(name).id.clone()),
        );
        let current = design
            .scopes
            .iter()
            .flat_map(|scope| &scope.current)
            .find(|state| state.at == at)
            .unwrap();
        let [body] = current.bodies.as_slice() else {
            panic!("{name}: expected one body")
        };
        let row = report
            .bodies()
            .iter()
            .find(|row| {
                row.body() == body.as_str() && matches!(row.placement(), RowPlacement::Model {})
            })
            .unwrap();
        let actual_volume = row
            .volume()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            (actual_volume - expected_volume).abs() < VOLUME_TOLERANCE,
            "{name}: volume {actual_volume}"
        );
        let actual_area = row
            .area()
            .as_ref()
            .unwrap()
            .measured()
            .unwrap()
            .value()
            .value
            .get();
        assert!(
            (actual_area - expected_area).abs() < AREA_TOLERANCE,
            "{name}: area {actual_area}"
        );
        let bbox = row.bbox().measured().unwrap().value();
        for (actual, expected) in bbox
            .min
            .coordinates()
            .into_iter()
            .chain(bbox.max.coordinates())
            .zip(bounds)
        {
            assert!(
                (actual.get() - expected).abs() < BOUNDS_TOLERANCE,
                "{name}: bounding box"
            );
        }
    }
}
