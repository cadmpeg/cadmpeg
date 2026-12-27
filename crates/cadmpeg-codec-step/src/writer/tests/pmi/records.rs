// SPDX-License-Identifier: Apache-2.0
//! The records that another reader takes, where this reader does not look at
//! an attribute and so cannot find it wrong.

use std::collections::BTreeSet;

use super::components::{assembly, flatness, location, occurrence_id, within, PART};
use super::presentations::{placed, presentation, size};
use super::semantics::{datum, dimension, length, nominal, none, tolerance, NEED_DATUMS};
use super::{
    annotation, charged, cube, face, faces, id, is, json, parse, read, references, rules, target,
    write, CadIr, PmiAnnotation, StepLossCode, StepSchema, Value,
};
use crate::parse::{Exchange, Value as Parameter};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::transform::Transform;

const OTHER: &str = "test:model:product-definition#other";

fn other(name: &str) -> Value {
    let text = face(name)
        .to_string()
        .replace("synthetic:cube", "synthetic:other");
    serde_json::from_str(&text).expect("target")
}

fn two_parts(annotations: Vec<PmiAnnotation>) -> CadIr {
    let mut ir = assembly(annotations);
    let copy = json::to_value(&ir.geometry).expect("geometry").to_string();
    let copy = copy.replace("synthetic:cube", "synthetic:other");
    let copy: Value = serde_json::from_str(&copy).expect("copy");
    let mut geometry = json::to_value(&ir.geometry).expect("geometry");
    for (arena, rows) in copy.as_object().expect("arenas") {
        if let (Some(held), Some(rows)) = (geometry[arena].as_array_mut(), rows.as_array()) {
            held.extend(rows.clone());
        }
    }
    let body = copy["bodies"][0]["id"].as_str().expect("body").to_owned();
    ir.geometry = json::from_value(geometry).expect("geometry");
    let definition = ProductDefinitionId::mint(OTHER).expect("identity");
    let mut other = ProductDefinition::new(definition.clone(), Storage::Embedded);
    other.kind = Some(cadmpeg_ir::products::ProductDefinitionKind::Part);
    other.label = Some("other".into());
    let bodies = ir.geometry.bodies.iter();
    let body = bodies.map(|row| &row.id).find(|id| id.as_str() == body);
    other.bodies = vec![body.expect("body").clone()];
    let three = occurrence_id("three");
    let mut placement = Transform::identity().affine_rows();
    placement[0][3] = 100.0;
    let placement = Transform::affine(placement).expect("finite");
    let mut occurrence = Occurrence::new(three.clone(), definition, Some(placement));
    occurrence.name = Some("three".into());
    ir.model.product_definitions.insert(0, other);
    let mut definitions = ir.model.product_definitions.iter_mut();
    let root = definitions.find(|definition| definition.is_root());
    root.expect("root").occurrences.push(three);
    ir.model.occurrences.push(occurrence);
    ir.model
        .occurrences
        .sort_by(|left, right| left.id.cmp(&right.id));
    ir
}

fn written(ir: &CadIr) -> (Exchange, Vec<(StepLossCode, String)>) {
    let (text, report) = write(ir, StepSchema::Ap242Edition3);
    let charged = charged(&report).into_iter();
    let charged = charged.map(|(code, message)| (code, message.to_owned()));
    (parse(&text), charged.collect())
}

fn parts(exchange: &Exchange, entity: &str) -> Vec<String> {
    let rows = exchange.records().values();
    let rows = rows.filter(|record| is(record, entity)).map(|record| {
        let aspect = rules::aspect(record).expect("an aspect");
        rules::product(exchange, references(&aspect[2])[0])
    });
    rows.collect()
}

fn text(value: &Parameter) -> &str {
    match value {
        Parameter::String(text) => std::str::from_utf8(text).expect("text"),
        value => panic!("{value:?}"),
    }
}

fn named(name: &str) -> Value {
    let name = cadmpeg_core::text::NonBlankString::new(name).expect("a name");
    let target = PmiTarget::unresolved(cadmpeg_ir::codec_id!("step"), name);
    json::to_value(InstanceTarget::new(target)).expect("target")
}

fn refused(annotations: Vec<PmiAnnotation>, why: &str) {
    let ids = annotations.iter().map(|row| row.id.to_string());
    let ids = ids.collect::<Vec<_>>();
    let (exchange, charged) = written(&two_parts(annotations));
    for id in ids {
        assert!(
            charged.iter().any(|(code, message)| {
                *code == StepLossCode::PmiAnnotationNotWritten
                    && message.contains(why)
                    && message.contains(&id)
            }),
            "{why} {id}: {charged:#?}"
        );
    }
    let aspects = exchange.records().values();
    let aspects = aspects.filter(|record| rules::aspect(record).is_some());
    assert_eq!(aspects.count(), 0, "{why}");
}

fn system(key: &str, datums: &[&str]) -> PmiAnnotation {
    let references = datums.iter().zip(1..).map(|(datum, precedence)| {
        cadmpeg_core::json!({"datum": id(datum), "precedence": precedence, "modifiers": []})
    });
    let references = references.collect::<Vec<_>>();
    let definition = cadmpeg_core::json!({"kind": "datum_system", "references": references});
    annotation(key, &Value::Array(Vec::new()), &definition)
}

fn datum_target(key: &str, targets: &Value, members: &Value) -> PmiAnnotation {
    let mut definition = cadmpeg_core::json!({
        "kind": "datum_target", "identification": "1", "basis": [],
    });
    let rows = definition.as_object_mut().expect("object");
    for (name, value) in members.as_object().expect("object") {
        rows.insert(name.clone(), value.clone());
    }
    annotation(key, targets, &definition)
}

/// `general_datum_reference` WR5: a datum that its datum targets establish is
/// of their definition, and its system also.
#[test]
fn a_datum_is_of_the_definition_of_its_datum_targets() {
    let of_a = cadmpeg_core::json!({"datum": id("A"), "form": {"kind": "area"}});
    let (exchange, _) = written(&two_parts(vec![
        datum("A", &[]),
        datum_target("A1", &faces(&["top"]), &of_a),
        system("system", &["A"]),
    ]));
    for entity in [
        "DATUM",
        "DATUM_TARGET",
        "DATUM_SYSTEM",
        "DATUM_REFERENCE_COMPARTMENT",
        "SHAPE_ASPECT",
    ] {
        let parts = parts(&exchange, entity);
        assert!(!parts.is_empty(), "{entity}");
        assert!(
            parts.iter().all(|part| part == "part"),
            "{entity} {parts:?}"
        );
    }
}

/// `dimensional_location` WR2: the aspects of one annotation are of one shape.
#[test]
fn an_annotation_of_two_definitions_is_not_written() {
    let several = "several product definitions";
    let two = cadmpeg_core::json!([face("top"), other("top")]);
    let mixed = cadmpeg_core::json!([face("top"), within("one", "top")]);
    refused(vec![flatness("flatness", &two)], several);
    refused(vec![location("location", &two)], several);
    refused(vec![flatness("plain and path", &mixed)], several);
    let mut along = dimension("along", &[], "size", &none());
    along.targets = json::from_value(cadmpeg_core::json!([face("top")])).expect("targets");
    along.definition = json::from_value(cadmpeg_core::json!({
        "kind": "dimension",
        "dimension": {"kind": "curve_length", "path": [other("top")]},
        "modifiers": [],
    }))
    .expect("dimension");
    refused(vec![along], several);
}

#[test]
fn a_datum_system_of_two_definitions_is_not_written() {
    let mut second = datum("B", &[]);
    second.targets = json::from_value(Value::Array(vec![other("top")])).expect("targets");
    let ir = two_parts(vec![
        datum("A", &["top"]),
        second,
        system("system", &["A", "B"]),
    ]);
    let (exchange, charged) = written(&ir);
    assert_eq!(parts(&exchange, "DATUM"), ["part", "other"]);
    assert_eq!(exchange.entities("DATUM_SYSTEM").count(), 0);
    assert!(
        charged.iter().any(|(_, message)| {
            message.contains("datums of several product definitions") && message.contains("system")
        }),
        "{charged:#?}"
    );
}

#[test]
fn an_annotation_of_no_definition_is_charged_where_there_are_several() {
    let rows = vec![
        flatness("named", &Value::Array(vec![named("Face7")])),
        flatness("no target", &faces(&[])),
        datum("A", &[]),
        dimension("size", &[], "size", &none()),
    ];
    let ids = rows.iter().map(|row| row.id.to_string());
    let ids = ids.collect::<Vec<_>>();
    let (exchange, charged) = written(&two_parts(rows));
    let message = charged
        .iter()
        .find(|row| row.1.contains("which the document does not state"));
    let (code, message) = message.unwrap_or_else(|| panic!("{charged:#?}"));
    assert_eq!(*code, StepLossCode::PmiAnnotationReduced);
    for id in ids {
        assert!(message.contains(&id), "{id} {message}");
    }
    assert_eq!(parts(&exchange, "DATUM"), ["root"]);
    assert_eq!(parts(&exchange, "SHAPE_ASPECT"), ["root", "root", "root"]);
}

#[test]
fn the_definition_of_an_annotation_that_names_none_is_the_one_with_bodies() {
    let mut ir = assembly(vec![flatness("flat", &faces(&[]))]);
    let (exchange, _) = written(&ir);
    assert_eq!(parts(&exchange, "SHAPE_ASPECT"), ["part"]);
    ir = two_parts(vec![
        datum("A", &["top"]),
        datum_target("A1", &faces(&[]), &cadmpeg_core::json!({"datum": id("A")})),
    ]);
    let (exchange, charged) = written(&ir);
    assert_eq!(parts(&exchange, "DATUM_TARGET"), ["part"]);
    assert_eq!(charged, []);
}

#[test]
fn a_path_that_does_not_place_its_element_has_no_item() {
    let mut wrong = other("top");
    wrong["path"] = within("one", "top")["path"].clone();
    refused(
        vec![flatness("wrong", &Value::Array(vec![wrong]))],
        "none of the targets",
    );
    let (exchange, _) = written(&two_parts(vec![flatness(
        "right",
        &Value::Array(vec![within("one", "top")]),
    )]));
    assert_eq!(
        parts(&exchange, "COMPONENT_PATH_SHAPE_ASPECT"),
        ["root".to_owned()]
    );
    assert_eq!(parts(&exchange, "SHAPE_ASPECT"), ["part"]);
}

#[test]
fn a_zone_is_of_the_definition_of_its_dimension() {
    let mut straight = tolerance(
        "straight",
        &[],
        "straightness",
        &cadmpeg_core::json!({"zones": [{"form": {"kind": "cylindrical_or_circular"}, "projections": []}]}),
    );
    straight.targets = json::from_value(cadmpeg_core::json!([
        {"entity": {"kind": "annotation", "annotation": id("size")}}
    ]))
    .expect("target");
    let (exchange, _) = written(&two_parts(vec![
        dimension("size", &["top"], "diameter", &none()),
        straight,
    ]));
    assert_eq!(parts(&exchange, "TOLERANCE_ZONE"), ["part"]);
}

#[test]
fn a_surface_is_of_the_definition_of_its_faces() {
    let ir = two_parts(Vec::new());
    let mut surfaces = ir.geometry.faces.iter();
    let surface = surfaces.find(|row| row.id.as_str().ends_with("cube:face#top"));
    let surface = surface.expect("face").surface.as_str();
    let targets = cadmpeg_core::json!([
        {"entity": {"kind": "surface", "surface": surface}}
    ]);
    let (exchange, _) = written(&two_parts(vec![flatness("flat", &targets)]));
    assert_eq!(parts(&exchange, "SHAPE_ASPECT"), ["part"]);
}

#[test]
fn a_tolerance_that_needs_datums_is_not_written_without_them() {
    for kind in NEED_DATUMS {
        let (exchange, charged) = written(&cube(vec![tolerance(kind, &["top"], kind, &none())]));
        let entity = format!("{}_TOLERANCE", kind.to_ascii_uppercase());
        assert_eq!(exchange.entities(&entity).count(), 0, "{kind}");
        let [(StepLossCode::PmiAnnotationNotWritten, message)] = &charged[..] else {
            panic!("{charged:#?}")
        };
        assert!(message.contains("requires a datum system"), "{message}");
    }
}

/// `geometric_tolerance_with_defined_area_unit` WR1 to WR4, and the mandatory
/// `unit_size` of its supertype.
#[test]
fn a_unit_area_is_written_with_the_sizes_that_it_has() {
    let angle = cadmpeg_core::json!({"value": 0.5, "quantity": "angle"});
    let cases = [
        ("circular", Some(length(5.0)), None, true),
        ("square", Some(length(5.0)), None, true),
        ("rectangular", Some(length(5.0)), Some(length(6.0)), true),
        ("cylindrical", Some(length(5.0)), Some(angle.clone()), true),
        ("circular", None, None, false),
        ("circular", Some(length(5.0)), Some(length(6.0)), false),
        ("rectangular", Some(length(5.0)), None, false),
        ("rectangular", Some(length(5.0)), Some(angle.clone()), false),
        ("cylindrical", Some(length(5.0)), Some(length(6.0)), false),
        ("spherical", Some(angle.clone()), Some(angle.clone()), true),
        ("spherical", Some(length(5.0)), Some(angle), false),
    ];
    for (area, unit, second, whole) in cases {
        let mut members = cadmpeg_core::json!({"defined_area_unit": {"kind": area}});
        let united = unit.is_some();
        for (name, value) in [("defined_unit", unit), ("defined_area_second_unit", second)] {
            if let Some(value) = value {
                members[name] = value;
            }
        }
        let ir = cube(vec![tolerance("flat", &["top"], "flatness", &members)]);
        let (exchange, charged) = written(&ir);
        let count = |entity: &str| exchange.entities(entity).count();
        assert_eq!(
            count("GEOMETRIC_TOLERANCE_WITH_DEFINED_AREA_UNIT"),
            usize::from(whole),
            "{area}"
        );
        assert_eq!(
            count("GEOMETRIC_TOLERANCE_WITH_DEFINED_UNIT"),
            usize::from(united),
            "{area}"
        );
        assert_eq!(charged.is_empty(), whole, "{area} {charged:#?}");
    }
}

#[test]
fn a_modifier_of_a_datum_reference_has_its_type() {
    let mut row = system("system", &["A"]);
    row.definition = json::from_value(cadmpeg_core::json!({
        "kind": "datum_system",
        "references": [{
            "datum": id("A"), "precedence": 1,
            "modifiers": [{"kind": "maximum_material_requirement"}, {"kind": "distance", "distance": 0.2}],
        }],
    }))
    .expect("system");
    let (exchange, _) = written(&cube(vec![datum("A", &["top"]), row]));
    let compartments = exchange.entities("DATUM_REFERENCE_COMPARTMENT");
    let modifiers = compartments.map(|(_, row)| &row.partials.first().parameters[5]);
    let modifiers = modifiers.collect::<Vec<_>>();
    let [Parameter::List(modifiers)] = &modifiers[..] else {
        panic!("{modifiers:?}")
    };
    let [Parameter::Typed(name, value), Parameter::Reference(_)] = &modifiers[..] else {
        panic!("{modifiers:?}")
    };
    assert_eq!(name, "SIMPLE_DATUM_REFERENCE_MODIFIER");
    assert!(
        matches!(&**value, Parameter::Enumeration(name) if name == "MAXIMUM_MATERIAL_REQUIREMENT"),
        "{value:?}"
    );
}

#[test]
fn an_annotation_whose_element_is_lost_is_not_written() {
    let lost = cadmpeg_core::json!({
        "entity": {"kind": "external", "document": "other", "object": "7"}
    });
    let one = Value::Array(vec![lost.clone()]);
    let sides = cadmpeg_core::json!([face("top"), lost]);
    let sized = |key: &str, kind: &Value, targets: &Value| {
        annotation(
            key,
            targets,
            &cadmpeg_core::json!({
                "kind": "dimension", "dimension": kind, "modifiers": [], "first_side": 1,
            }),
        )
    };
    let mut whole = sized("size", &cadmpeg_core::json!({"kind": "size"}), &one);
    if let cadmpeg_ir::pmi::PmiDefinition::Dimension(dimension) = &mut whole.definition {
        dimension.first_side = None;
    }
    let path = cadmpeg_core::json!({"kind": "curve_length", "path": [lost]});
    let edge = cadmpeg_core::json!({
        "kind": "curve_length", "path": [target("edge", "0")]
    });
    let annotations = [
        flatness("flatness", &one),
        whole,
        sized("linear", &cadmpeg_core::json!({"kind": "linear"}), &sides),
        sized("angular", &cadmpeg_core::json!({"kind": "angular"}), &sides),
        sized(
            "location",
            &cadmpeg_core::json!({"kind": "location"}),
            &sides,
        ),
        sized(
            "path",
            &path,
            &cadmpeg_core::json!([face("top"), face("left")]),
        ),
        sized("along", &edge, &sides),
    ];
    for row in annotations {
        let key = row.id.to_string();
        let (exchange, charged) = written(&cube(vec![row]));
        let [(StepLossCode::PmiAnnotationNotWritten, message)] = &charged[..] else {
            panic!("{key} {charged:#?}")
        };
        assert!(message.contains(&key), "{message}");
        let aspects = exchange.records().values();
        let aspects = aspects.filter(|record| rules::aspect(record).is_some());
        assert_eq!(aspects.count(), 0, "{key}");
    }
}

#[test]
fn annotations_without_targets_share_no_aspect() {
    let (exchange, _) = written(&cube(vec![
        flatness("flatness", &faces(&[])),
        dimension("size", &[], "diameter", &none()),
        dimension("second size", &[], "radius", &none()),
    ]));
    let sizes = exchange.entities("DIMENSIONAL_SIZE");
    let mut aspects = sizes
        .flat_map(|(_, row)| references(&row.partials.first().parameters[0]))
        .collect::<BTreeSet<_>>();
    for (_, row) in exchange.entities("FLATNESS_TOLERANCE") {
        aspects.extend(references(&row.partials.first().parameters[3]));
    }
    assert_eq!(aspects.len(), 3);
}

#[test]
fn a_datum_target_is_placed_only_with_its_orientation_and_sizes() {
    let at = cadmpeg_core::json!([
        [0.0, -1.0, 0.0, 5.0],
        [1.0, 0.0, 0.0, 6.0],
        [0.0, 0.0, 1.0, 10.0]
    ]);
    let cases = [
        (cadmpeg_core::json!({"kind": "point"}), true, true),
        (
            cadmpeg_core::json!({"kind": "circle", "diameter": 4.0}),
            true,
            true,
        ),
        (
            cadmpeg_core::json!({"kind": "rectangle", "length": 4.0, "width": 2.0}),
            true,
            true,
        ),
        (
            cadmpeg_core::json!({"kind": "circle", "diameter": 4.0}),
            false,
            false,
        ),
        (cadmpeg_core::json!({"kind": "circle"}), true, false),
        (cadmpeg_core::json!({"kind": "line"}), true, false),
        (
            cadmpeg_core::json!({"kind": "line", "length": 4.0}),
            false,
            false,
        ),
        (
            cadmpeg_core::json!({"kind": "rectangle", "width": 2.0}),
            true,
            false,
        ),
    ];
    for (form, positioned, placed) in cases {
        let mut members = cadmpeg_core::json!({"form": form, "datum": id("A")});
        if positioned {
            members["placement"] = at.clone();
        }
        let ir = cube(vec![
            datum("A", &["bottom"]),
            datum_target("A1", &faces(&["top"]), &members),
        ]);
        let (exchange, charged) = written(&ir);
        let count = |entity: &str| exchange.entities(entity).count();
        assert_eq!(
            [count("PLACED_DATUM_TARGET_FEATURE"), count("DATUM_TARGET")],
            [usize::from(placed), usize::from(!placed)],
            "{form}"
        );
        let message = charged.iter().any(|(code, message)| {
            *code == StepLossCode::PmiAnnotationReduced && message.contains("the placed feature")
        });
        assert_eq!(message, !placed, "{form} {charged:#?}");
        let (text, _) = write(&ir, StepSchema::Ap242Edition3);
        let back = read(&text);
        let mut rows = back.model.pmi.iter();
        let back = rows.find_map(|row| {
            let row = json::to_value(&row.definition).expect("definition");
            (row["kind"] == "datum_target").then(|| row["form"].clone())
        });
        assert_eq!(back, Some(form));
    }
}

#[test]
fn a_nominal_is_the_measure_of_its_quantity() {
    let angle = cadmpeg_core::json!({
        "nominal": {"kind": "literal", "value": {"value": 0.5, "quantity": "angle"}},
        "angle_selection": "small",
    });
    let long = cadmpeg_core::json!({
        "nominal": nominal(10.0), "tolerance": {"kind": "single_limit", "value": "maximum"}
    });
    let (exchange, _) = written(&cube(vec![
        dimension("angle", &["top"], "angular_size", &angle),
        dimension("length", &["top"], "size", &long),
    ]));
    let items = exchange.entities("MEASURE_REPRESENTATION_ITEM");
    let items = items.map(|(id, item)| {
        assert!(is(item, "MEASURE_WITH_UNIT"));
        let measure = ["LENGTH_MEASURE_WITH_UNIT", "PLANE_ANGLE_MEASURE_WITH_UNIT"];
        let measure = measure.map(|name| is(item, name));
        (
            rules::value(&exchange, id).to_string(),
            measure,
            is(item, "QUALIFIED_REPRESENTATION_ITEM"),
        )
    });
    let items = items.collect::<BTreeSet<_>>();
    let expected = [
        ("0.5".to_owned(), [false, true], false),
        ("10".to_owned(), [true, false], true),
    ];
    assert_eq!(items, BTreeSet::from(expected));
}

#[test]
fn a_native_value_that_is_not_written_is_charged() {
    for (key, value) in [
        ("sldprt:foo", "x"),
        ("step:lower_limit", "x"),
        ("step:zone_variance", "x"),
    ] {
        let mut row = flatness("flat", &faces(&["top"]));
        row.native_options = json::from_value(cadmpeg_core::json!({
            key: {"kind": "text", "value": {"kind": "literal", "value": value}}
        }))
        .expect("options");
        let (_, charged) = written(&cube(vec![row]));
        let [(StepLossCode::PmiAnnotationReduced, message)] = &charged[..] else {
            panic!("{key} {charged:#?}")
        };
        assert!(message.contains("a native value"), "{message}");
    }
}

#[test]
fn a_zone_variance_of_the_other_zone_is_not_written() {
    let fit = cadmpeg_core::json!({"form_variance": "H", "zone": "shaft", "grade": "7"});
    let fit = cadmpeg_core::json!({
        "nominal": nominal(10.0), "tolerance": {"kind": "fit", "value": {"fit": fit}}
    });
    for (text, kept) in [("hole", false), ("shaft", true), ("A-B", true)] {
        let mut row = dimension("fit", &["top"], "size", &fit);
        row.native_options = json::from_value(cadmpeg_core::json!({
            "step:zone_variance": {"kind": "text", "value": {"kind": "literal", "value": text}}
        }))
        .expect("options");
        let (exchange, charged) = written(&cube(vec![row]));
        let (_, fit) = exchange.entities("LIMITS_AND_FITS").next().expect("fit");
        let variance = self::text(&fit.partials.first().parameters[1]);
        assert_eq!(variance, if kept { text } else { "" });
        assert_eq!(charged.is_empty(), kept, "{charged:#?}");
    }
}

#[test]
fn a_value_format_states_the_digits_of_the_nominal() {
    let cases = [
        (120.0, 0, false, None, "NR2 3.0"),
        (9.96, 1, false, None, "NR2 2.1"),
        (9.94, 1, false, None, "NR2 1.1"),
        (-0.5, 2, true, None, "NR2..1.2"),
        (10.0, 2, false, Some("NR2 1.3"), "NR2 2.2"),
        (10.0, 2, false, Some("NR2 4.2"), "NR2 4.2"),
    ];
    for (value, decimals, trimmed, setting, expected) in cases {
        let members = cadmpeg_core::json!({"nominal": nominal(value)});
        let mut row = dimension("size", &["top"], "location", &members);
        row.targets = json::from_value(faces(&["top", "bottom"])).expect("targets");
        if let cadmpeg_ir::pmi::PmiDefinition::Dimension(dimension) = &mut row.definition {
            dimension.first_side = std::num::NonZeroU32::new(1);
        }
        if let Some(text) = setting {
            row.source_settings = json::from_value(cadmpeg_core::json!({
                "step:value_format": {"kind": "text", "value": {"kind": "literal", "value": text}}
            }))
            .expect("settings");
        }
        let form = cadmpeg_core::json!({
            "kind": "dimension", "anchors": [],
            "number_format": {"decimals": decimals, "trim_zeros": trimmed},
        });
        let shown = presentation(
            "shown",
            &faces(&[]),
            &cadmpeg_core::json!({
                "form": form, "text": "t", "placement": placed(None), "semantics": [id("size")]
            }),
        );
        let (exchange, charged) = written(&cube(vec![row, shown]));
        assert_eq!(charged, []);
        let formats = exchange.entities("VALUE_FORMAT_TYPE_QUALIFIER");
        let formats = formats.map(|(_, row)| text(&row.partials.first().parameters[0]));
        assert_eq!(formats.collect::<Vec<_>>(), [expected]);
    }
}

#[test]
fn a_number_format_that_is_not_written_is_charged() {
    let shows = |key: &str, decimals: u8| {
        let form = cadmpeg_core::json!({
            "kind": "dimension", "anchors": [],
            "number_format": {"decimals": decimals, "trim_zeros": false},
        });
        presentation(
            key,
            &faces(&[]),
            &cadmpeg_core::json!({
                "form": form, "text": "t", "placement": placed(None), "semantics": [id("size")]
            }),
        )
    };
    let mut row = size("size");
    row.source_settings = json::from_value(cadmpeg_core::json!({
        "step:value_format": {"kind": "text", "value": {"kind": "literal", "value": "NR2 2.3"}}
    }))
    .expect("settings");
    let (exchange, charged) = written(&cube(vec![row, shows("one", 2), shows("two", 3)]));
    assert_eq!(exchange.entities("VALUE_FORMAT_TYPE_QUALIFIER").count(), 0);
    let [(StepLossCode::PmiAnnotationReduced, message)] = &charged[..] else {
        panic!("{charged:#?}")
    };
    assert!(message.contains("number format"), "{message}");
    assert!(
        message.contains(&id("one")) && message.contains(&id("two")),
        "{message}"
    );
}

fn note(key: &str, targets: &Value) -> PmiAnnotation {
    let members = cadmpeg_core::json!({"text": key, "placement": placed(None)});
    presentation(key, targets, &members)
}

fn spaces(exchange: &Exchange) -> BTreeSet<(Option<String>, Vec<String>)> {
    let representation_of = |id: u64| {
        let links = exchange.entities("MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP");
        let mut links = links.map(|(_, row)| &row.partials.first().parameters);
        let link = links.find(|row| references(&row[3]) == [id])?;
        Some(references(&link[2])[0])
    };
    let product_of = |representation: u64| {
        let links = exchange.entities("SHAPE_DEFINITION_REPRESENTATION");
        let mut links = links.map(|(_, row)| &row.partials.first().parameters);
        let link = links.find(|row| references(&row[1]) == [representation]);
        rules::product(exchange, references(&link.expect("a shape")[0])[0])
    };
    let models = exchange.entities("DRAUGHTING_MODEL").map(|(id, model)| {
        let items = references(&model.partials.first().parameters[1]);
        let names = items.into_iter().filter_map(|item| {
            let item = &exchange.records()[&item];
            let mut partials = item.partials.iter();
            let name = partials.find(|partial| partial.name == "REPRESENTATION_ITEM")?;
            Some(text(&name.parameters[0]).to_owned())
        });
        let part = representation_of(id).map(product_of);
        (part, names.collect())
    });
    models.collect()
}

/// ISO 10303-43: the items of one representation are in one space.
#[test]
fn the_presentations_of_each_definition_are_in_a_model_of_its_own() {
    let depicts = |key: &str, of: &str| {
        let members = cadmpeg_core::json!({
            "text": key, "placement": placed(None), "semantics": [id(of)]
        });
        presentation(key, &faces(&[]), &members)
    };
    let (exchange, charged) = written(&two_parts(vec![
        note("of part", &cadmpeg_core::json!([face("top")])),
        note("of other", &cadmpeg_core::json!([other("top")])),
        note("of root", &cadmpeg_core::json!([within("one", "top")])),
        size("size"),
        depicts("of size", "size"),
        note("of none", &faces(&[])),
        note(
            "product",
            &cadmpeg_core::json!([{"entity": {"kind": "product", "product": PART}}]),
        ),
    ]));
    let row = |part: Option<&str>, names: &[&str]| {
        let names = names.iter().map(|name| (*name).to_owned());
        (part.map(str::to_owned), names.collect::<Vec<_>>())
    };
    assert_eq!(
        spaces(&exchange),
        BTreeSet::from([
            row(None, &["of none"]),
            row(Some("other"), &["of other"]),
            row(Some("part"), &["of part", "of size", "product"]),
            row(Some("root"), &["of root"]),
        ])
    );
    let [(StepLossCode::PmiAnnotationReduced, message)] = &charged[..] else {
        panic!("{charged:#?}")
    };
    assert!(
        message.contains("whose space it is in") && message.contains(&id("of none")),
        "{message}"
    );
}

#[test]
fn the_models_of_the_only_definition_are_tied_to_its_shape() {
    let (exchange, charged) = written(&cube(vec![
        note("one", &faces(&["top"])),
        note("two", &faces(&["top"])),
        note("three", &faces(&[])),
    ]));
    assert_eq!(charged, []);
    let spaces = spaces(&exchange);
    assert_eq!(spaces.len(), 2);
    assert!(spaces.iter().all(|(part, _)| part.is_some()));
}

#[test]
fn a_body_is_all_its_solids() {
    let ir = cube(Vec::new());
    let copy = json::to_value(&ir.geometry).expect("geometry").to_string();
    let copy = copy.replace("synthetic:cube", "synthetic:other");
    let copy: Value = serde_json::from_str(&copy).expect("copy");
    let mut geometry = json::to_value(&ir.geometry).expect("geometry");
    for (arena, rows) in copy.as_object().expect("arenas") {
        let (Some(held), Some(rows)) = (geometry[arena].as_array_mut(), rows.as_array()) else {
            continue;
        };
        if arena != "bodies" {
            held.extend(rows.clone());
        }
    }
    let body = geometry["bodies"][0]["id"].clone();
    let other = copy["bodies"][0]["id"].clone();
    for region in geometry["regions"].as_array_mut().expect("regions") {
        if region["body"] == other {
            region["body"] = body.clone();
        }
    }
    let targets = cadmpeg_core::json!([{"entity": {"kind": "body", "body": body}}]);
    let mut ir = cube(vec![flatness("flat", &targets)]);
    ir.geometry = json::from_value(geometry).expect("geometry");
    let (exchange, charged) = written(&ir);
    assert_eq!(charged, []);
    let usages = exchange.entities("ITEM_IDENTIFIED_REPRESENTATION_USAGE");
    let items = usages.map(|(_, row)| references(&row.partials.first().parameters[4]));
    let items = items.collect::<Vec<_>>();
    let [items] = &items[..] else {
        panic!("{items:?}")
    };
    assert_eq!(items.len(), 2);
    for item in items {
        assert!(is(&exchange.records()[item], "MANIFOLD_SOLID_BREP"));
    }
}

#[test]
fn a_charge_names_every_annotation() {
    let kind = cadmpeg_core::json!({"kind": "dimension", "dimension": {"kind": "extent"}, "modifiers": [], "decimals": 2});
    let rows = ["one", "two", "three"];
    let lost = rows.map(|key| tolerance(&format!("lost {key}"), &["top"], "parallelism", &none()));
    let kept = rows.map(|key| annotation(key, &faces(&["top"]), &kind));
    let (_, charged) = written(&cube(lost.into_iter().chain(kept).collect()));
    for (code, prefix) in [
        (StepLossCode::PmiAnnotationNotWritten, "lost "),
        (StepLossCode::PmiAnnotationReduced, ""),
        (StepLossCode::PmiDimensionKindAssumed, ""),
    ] {
        let message = charged.iter().find(|row| row.0 == code).expect("a charge");
        for key in rows {
            let id = id(&format!("{prefix}{key}"));
            assert!(message.1.contains(&id), "{id} {message:?}");
        }
    }
}

#[test]
fn a_fit_without_its_mate_is_charged_as_restated() {
    let fit = cadmpeg_core::json!({"form_variance": "H", "zone": "hole", "grade": "7"});
    let mate = cadmpeg_core::json!({"form_variance": "G", "zone": "shaft", "grade": "6"});
    let members = cadmpeg_core::json!({
        "nominal": nominal(10.0),
        "tolerance": {"kind": "fit", "value": {"fit": fit, "mate": mate}},
    });
    let ir = cube(vec![dimension("fit", &["top"], "size", &members)]);
    let (_, report) = write(&ir, StepSchema::Ap242Edition3);
    assert_eq!(charged(&report), []);
    let mut losses = report.losses.iter();
    let restated = losses.find(|loss| format!("{:?}", loss.code).contains("fit.restated"));
    let restated = restated.unwrap_or_else(|| panic!("{:#?}", report.losses));
    assert!(restated.message.contains(&id("fit")), "{restated:?}");
}

/// `datum_system.constituents` is `LIST [1:3]`, and UR1.
#[test]
fn datum_systems_satisfy_their_rules() {
    let mut four = system("four", &["A", "B", "C", "D"]);
    four.name = None;
    let datums = ["A", "B", "C", "D"].map(|key| datum(key, &["top"]));
    let mut unnamed = system("unnamed", &["B"]);
    unnamed.name = None;
    let mut second = system("second", &["A"]);
    second.name = None;
    let mut rows = datums.into_iter().collect::<Vec<_>>();
    rows.extend([four, unnamed, second]);
    let (exchange, charged) = written(&cube(rows));
    let systems = exchange.entities("DATUM_SYSTEM");
    let names = systems.map(|(_, row)| text(&row.partials.first().parameters[0]));
    assert_eq!(names.collect::<BTreeSet<_>>(), BTreeSet::from(["", "2"]));
    let has = |code: StepLossCode, what: &str, key: &str| {
        charged
            .iter()
            .any(|row| row.0 == code && row.1.contains(what) && row.1.contains(&id(key)))
    };
    assert!(has(
        StepLossCode::PmiAnnotationNotWritten,
        "three compartments",
        "four"
    ));
    assert!(has(
        StepLossCode::PmiAnnotationReduced,
        "the name of a datum system is unique",
        "unnamed"
    ));
}

#[test]
fn a_target_known_by_name_only_is_charged() {
    let one = flatness("one", &Value::Array(vec![named("Face7")]));
    let (exchange, charged) = written(&cube(vec![one]));
    assert_eq!(exchange.entities("FLATNESS_TOLERANCE").count(), 1);
    assert!(
        matches!(&charged[..], [(StepLossCode::PmiAnnotationReduced, message)] if message.contains("only its name")),
        "{charged:#?}"
    );
    let mut around = flatness(
        "around",
        &Value::Array(vec![named("Face7"), named("Face8")]),
    );
    around.definition = json::from_value(cadmpeg_core::json!({
        "kind": "geometric_tolerance",
        "tolerance": {"kind": "surface_profile"},
        "magnitude": {"value": 0.1, "quantity": "length"},
        "modifiers": [{"kind": "all_around"}],
        "zones": [],
    }))
    .expect("tolerance");
    let (exchange, charged) = written(&cube(vec![around]));
    assert_eq!(exchange.entities("ALL_AROUND_SHAPE_ASPECT").count(), 0);
    assert!(
        charged
            .iter()
            .any(|row| row.0 == StepLossCode::PmiAnnotationNotWritten),
        "{charged:#?}"
    );
}

#[test]
fn a_dimension_with_an_angle_is_an_angular_size() {
    let members = cadmpeg_core::json!({
        "dimension": {"kind": "native", "codec": "step", "value": {"kind": "text", "value": "vendor"}},
        "nominal": {"kind": "literal", "value": {"value": 0.5, "quantity": "angle"}},
    });
    let (exchange, _) = written(&cube(vec![dimension("angle", &["top"], "size", &members)]));
    assert_eq!(exchange.entities("ANGULAR_SIZE").count(), 1);
    assert_eq!(exchange.entities("DIMENSIONAL_SIZE").count(), 0);
}

#[test]
fn geometry_known_by_name_only_is_charged_wherever_it_is_named() {
    let projection = |boundary: Value, end: Value| {
        let projection =
            cadmpeg_core::json!({"boundaries": [boundary], "end": [end], "length": 2.0});
        let form = cadmpeg_core::json!({"kind": "cylindrical_or_circular"});
        let zones = cadmpeg_core::json!([{"form": form, "projections": [projection]}]);
        let members = cadmpeg_core::json!({"zones": zones});
        super::semantics::tolerance("subject", &["top"], "position", &members)
    };
    let path = cadmpeg_core::json!({
        "dimension": {"kind": "curve_length", "path": [named("Edge7")]},
    });
    let region = |basis: Value| {
        let members = cadmpeg_core::json!({"form": {"kind": "area"}, "basis": basis});
        datum_target("subject", &faces(&["top"]), &members)
    };
    let name = "only its name states";
    for (row, what) in [
        (projection(face("left"), face("bottom")), None),
        (projection(named("Face7"), face("bottom")), Some(name)),
        (projection(face("left"), named("Face7")), Some(name)),
        (dimension("subject", &["top"], "size", &path), Some(name)),
        (region(cadmpeg_core::json!([face("left")])), None),
        (
            region(cadmpeg_core::json!([face("left"), named("Face7")])),
            Some("gives its region"),
        ),
    ] {
        let (_, charged) = written(&cube(vec![row]));
        let reduced = charged.iter().filter(|(code, message)| {
            *code == StepLossCode::PmiAnnotationReduced
                && what.is_none_or(|what| message.contains(what))
        });
        assert_eq!(reduced.count(), usize::from(what.is_some()), "{charged:#?}");
    }
}

#[test]
fn the_format_of_an_angle_in_degrees_is_not_that_of_its_radians() {
    let members = cadmpeg_core::json!({
        "nominal": {"kind": "literal", "value": {"value": 0.5, "quantity": "angle"}},
        "angle_selection": "small",
    });
    let row = dimension("angle", &["top"], "angular_size", &members);
    let form = cadmpeg_core::json!({
        "kind": "dimension", "anchors": [],
        "number_format": {"decimals": 2, "trim_zeros": false},
    });
    let members = cadmpeg_core::json!({
        "form": form, "text": "t", "placement": placed(None), "semantics": [id("angle")]
    });
    let shown = presentation("shown", &faces(&[]), &members);
    let (exchange, charged) = written(&cube(vec![row, shown]));
    assert_eq!(exchange.entities("VALUE_FORMAT_TYPE_QUALIFIER").count(), 0);
    assert!(
        charged.iter().any(|(code, message)| {
            *code == StepLossCode::PmiAnnotationReduced && message.contains(&id("angle"))
        }),
        "{charged:#?}"
    );
}

#[test]
fn a_tolerance_of_another_state_of_a_product_is_not_on_the_written_one() {
    let mut row = flatness("subject", &faces(&["top"]));
    row.targets = json::from_value(cadmpeg_core::json!([{
        "entity": {"kind": "product", "product": OTHER},
        "state": {"of": {"kind": "tool", "value": "test:model:feature#tool"}},
    }]))
    .expect("targets");
    let (exchange, charged) = written(&two_parts(vec![row]));
    assert_eq!(exchange.entities("FLATNESS_TOLERANCE").count(), 0);
    assert!(
        charged
            .iter()
            .any(|(code, _)| *code == StepLossCode::PmiAnnotationNotWritten),
        "{charged:#?}"
    );
}
