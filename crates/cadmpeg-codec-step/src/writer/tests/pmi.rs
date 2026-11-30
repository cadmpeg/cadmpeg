// SPDX-License-Identifier: Apache-2.0
//! PMI in STEP export: what is written reads back equal, and the written
//! records satisfy the uniqueness rules of ISO 10303-41, -43, -47 and -101.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::CadIr;
use serde_json::Value;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value as Parameter};
use crate::{StepCodec, StepSchema, StepWriteOptions};

mod charges;
mod components;
mod presentations;
mod records;
mod rules;
mod semantics;

const EDITIONS: [StepSchema; 3] = [
    StepSchema::Ap242Edition1,
    StepSchema::Ap242Edition2,
    StepSchema::Ap242Edition3,
];

fn target(kind: &str, id: &str) -> Value {
    cadmpeg_core::json!({"entity": {"kind": kind, kind: format!("synthetic:cube:{kind}#{id}")}})
}

fn face(name: &str) -> Value {
    target("face", name)
}

fn faces(names: &[&str]) -> Value {
    Value::Array(names.iter().map(|name| face(name)).collect())
}

fn id(key: &str) -> String {
    format!("test:pmi:annotation#{}", key.replace(' ', "-"))
}

/// An annotation with the key and the name `key`.
fn annotation(key: &str, targets: &Value, definition: &Value) -> PmiAnnotation {
    json::from_value(cadmpeg_core::json!({
        "id": id(key),
        "name": key,
        "targets": targets,
        "definition": definition,
        "native_options": {},
        "source_settings": {},
    }))
    .unwrap_or_else(|error| panic!("{key}: {error}"))
}

/// The unit cube of 10 mm with `annotations`.
fn cube(mut annotations: Vec<PmiAnnotation>) -> CadIr {
    annotations.sort_by(|left, right| left.id.cmp(&right.id));
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.model.pmi = annotations;
    ir
}

fn admitted(ir: &CadIr) {
    let validation = cadmpeg_ir::validate_neutral(ir, Vec::new()).expect("checks");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

fn write(ir: &CadIr, schema: StepSchema) -> (String, ExportReport) {
    let mut output = Vec::new();
    let options = StepWriteOptions::default();
    let report = write_step(ir, &mut output, schema, &options).expect("write");
    let text = String::from_utf8(output).expect("STEP text");
    unique(&text);
    (text, report)
}

fn read(text: &str) -> CadIr {
    let result = StepCodec::default()
        .decode(&mut Cursor::new(text), &DecodeOptions::default())
        .expect("decode");
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).expect("checks");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
    result.into_parts().0
}

/// The messages that the writer charges PMI with, by code.
fn charged(report: &ExportReport) -> Vec<(StepLossCode, &str)> {
    [
        StepLossCode::PmiAnnotationNotWritten,
        StepLossCode::PmiAnnotationReduced,
        StepLossCode::PmiDimensionKindAssumed,
        StepLossCode::PmiAllAroundComponentsUnresolved,
        StepLossCode::HiddenPmiVisibilityUnsupported,
    ]
    .into_iter()
    .flat_map(|code| {
        let losses = report
            .losses
            .iter()
            .filter(move |loss| loss.code == code.kind());
        losses.map(move |loss| (code, loss.message.as_str()))
    })
    .collect()
}

/// Asserts that `ir` is written without a charge and reads back equal in each
/// edition that carries PMI.
fn round_trips(ir: &CadIr) {
    admitted(ir);
    for schema in EDITIONS {
        let (text, report) = write(ir, schema);
        assert_eq!(charged(&report), [], "{schema:?}");
        let back = read(&text);
        let (expected, found) = (canonical(ir), canonical(&back));
        for (key, annotation) in &expected {
            assert_eq!(found.get(key), Some(annotation), "{key}\n{text}");
        }
        assert_eq!(
            found.keys().collect::<Vec<_>>(),
            expected.keys().collect::<Vec<_>>()
        );
    }
}

/// The annotations of `ir` by name, or by kind and targets where they have
/// none, with every reference as the geometry or the annotation that it names.
fn canonical(ir: &CadIr) -> BTreeMap<String, Value> {
    let mut names = BTreeMap::<String, String>::new();
    let geometry = &ir.geometry;
    let mut note = |id: &str, name: String| names.insert(id.to_owned(), name);
    let points = geometry.points.iter().map(|point| {
        let at = point.position().get();
        (point.id.as_str(), format!("{},{},{}", at.x, at.y, at.z))
    });
    let points = points.collect::<BTreeMap<_, _>>();
    for (id, at) in &points {
        note(id, format!("point {at}"));
    }
    let vertices = geometry.vertices.iter();
    let vertices = vertices
        .map(|vertex| (vertex.id.as_str(), points[vertex.point.as_str()].as_str()))
        .collect::<BTreeMap<_, _>>();
    for (id, at) in &vertices {
        note(id, format!("vertex {at}"));
    }
    let mut edges = BTreeMap::new();
    for edge in &geometry.edges {
        let mut ends = edge
            .vertices()
            .map(|vertex| vertices[vertex.as_str()])
            .collect::<Vec<_>>();
        ends.sort_unstable();
        edges.insert(edge.id.as_str(), ends);
    }
    for edge in &geometry.edges {
        let ends = format!("{:?}", edges[edge.id.as_str()]);
        note(edge.id.as_str(), format!("edge {ends}"));
        if let Some(curve) = edge.curve() {
            note(curve.as_str(), format!("curve {ends}"));
        }
    }
    for curve in &geometry.curves {
        let shape = json::to_value(&curve.geometry).expect("curve");
        let shape = shape["value"].get("cache").unwrap_or(&shape["value"]);
        names
            .entry(curve.id.as_str().to_owned())
            .or_insert_with(|| format!("curve {shape}"));
    }
    for face in &geometry.faces {
        let mut on = BTreeSet::new();
        for loop_ in &geometry.loops {
            if loop_.face == face.id {
                for coedge in loop_.coedges() {
                    let mut coedges = geometry.coedges.iter();
                    let coedge = coedges.find(|row| row.id == *coedge).expect("coedge");
                    on.extend(edges[coedge.edge.as_str()].clone());
                }
            }
        }
        names.insert(face.id.as_str().to_owned(), format!("face {on:?}"));
        names.insert(face.surface.as_str().to_owned(), format!("surface {on:?}"));
    }
    for body in &geometry.bodies {
        names.insert(body.id.as_str().to_owned(), "body".to_owned());
    }
    for mesh in &ir.model.tessellations {
        let shape = format!("mesh {:?} {:?}", mesh.vertices(), mesh.triangles());
        names.insert(mesh.id.to_string(), shape);
    }
    for occurrence in &ir.model.occurrences {
        let name = occurrence.name.clone().unwrap_or_default();
        names.insert(
            occurrence.id.as_str().to_owned(),
            format!("occurrence {name}"),
        );
    }
    for definition in &ir.model.product_definitions {
        let name = definition.label.clone().unwrap_or_default();
        names.insert(definition.id.as_str().to_owned(), format!("product {name}"));
    }
    for annotation in &ir.model.pmi {
        if let Some(name) = &annotation.name {
            names.insert(annotation.id.as_str().to_owned(), format!("pmi {name}"));
        }
    }
    let mut annotations = BTreeMap::new();
    for annotation in &ir.model.pmi {
        let mut value = json::to_value(annotation).expect("annotation");
        rename(&mut value, &names);
        let row = value.as_object_mut().expect("annotation");
        row.remove("id");
        row.remove("native_ref");
        if let PmiDefinition::Presentation(presentation) = &annotation.definition {
            let mut drawn = presentation
                .curves
                .iter()
                .map(|curve| names[curve.as_str()].clone())
                .collect::<Vec<_>>();
            for mesh in &ir.model.tessellations {
                if matches!(&mesh.of, Meshed::Presentation { presentation } if *presentation == annotation.id)
                {
                    drawn.push(names[mesh.id.as_str()].clone());
                }
            }
            row.insert("drawn".into(), drawn.into());
        }
        let key = match &annotation.name {
            Some(name) => name.clone(),
            None => format!("{} {}", row["definition"], row["targets"]),
        };
        assert!(annotations.insert(key, value).is_none());
    }
    annotations
}

fn rename(value: &mut Value, names: &BTreeMap<String, String>) {
    match value {
        Value::String(text) => {
            if let Some(name) = names.get(text) {
                text.clone_from(name);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(|item| rename(item, names)),
        Value::Object(fields) => fields.values_mut().for_each(|field| rename(field, names)),
        _ => {}
    }
}

fn parse(text: &str) -> Exchange {
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
            .expect("parse");
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
    exchange
}

fn is(record: &RawRecord, name: &str) -> bool {
    record.partials.iter().any(|partial| partial.name == name)
}

fn references(value: &Parameter) -> Vec<u64> {
    match value {
        Parameter::Reference(id) => vec![*id],
        Parameter::List(items) => items.iter().flat_map(references).collect(),
        Parameter::Typed(_, value) => references(value),
        _ => Vec::new(),
    }
}

/// Asserts the rules of the schema that the PMI entities of a file state.
fn unique(text: &str) {
    let exchange = parse(text);
    rules::hold(&exchange, text);
    let mut seen = BTreeSet::new();
    let mut once = |rule: &str, key: String| {
        assert!(seen.insert(format!("{rule} {key}")), "{rule} {key}\n{text}");
    };
    for record in exchange.records().values() {
        let parameters = &record.partials.first().parameters;
        let key = |indexes: &[usize]| {
            let keys = indexes
                .iter()
                .map(|index| format!("{:?}", parameters[*index]));
            keys.collect::<Vec<_>>().join(" ")
        };
        match record.partials.first().name.as_str() {
            "GEOMETRIC_ITEM_SPECIFIC_USAGE"
            | "ITEM_IDENTIFIED_REPRESENTATION_USAGE"
            | "DRAUGHTING_MODEL_ITEM_ASSOCIATION" => {
                once("item usage UR1", key(&[2, 3]));
                let mut items = references(&parameters[4]);
                let count = items.len();
                items.sort_unstable();
                items.dedup();
                assert_eq!(items.len(), count, "a repeated item\n{text}");
                once("item usage UR2", format!("{items:?} {}", key(&[3])));
            }
            "DIMENSIONAL_LOCATION"
            | "DIRECTED_DIMENSIONAL_LOCATION"
            | "ANGULAR_LOCATION"
            | "DIMENSIONAL_LOCATION_WITH_PATH" => {
                assert_ne!(key(&[2]), key(&[3]), "location on one aspect\n{text}");
            }
            "COMPONENT_PATH_SHAPE_ASPECT" => once("component UR1", key(&[4, 5])),
            "PLUS_MINUS_TOLERANCE" => once("plus minus UR1", key(&[1])),
            "DIMENSIONAL_CHARACTERISTIC_REPRESENTATION" => once("characteristic", key(&[0])),
            "DRAUGHTING_MODEL" => once("draughting model UR1", key(&[0, 2])),
            _ => {}
        }
    }
}
