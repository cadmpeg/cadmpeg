// SPDX-License-Identifier: Apache-2.0
//! Welds, their sequence, and the features that show their bodies.

use std::collections::BTreeMap;

use cadmpeg_core::json;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::design::weld::{
    GrooveShape, Weld, WeldContour, WeldCorner, WeldEnd, WeldExamination, WeldKind, WeldOperand,
    WeldPenetration, WeldProcedure, WeldRoot, WeldSide, WeldSize,
};
use serde_json::{Map, Value};

use super::records::{own_name, restore, Left, Record, Written};
use super::references::{resolve_edge_name, resolve_face};
use crate::spelling::{self, Names};

/// The members of a weld record that are no settings.
const BESIDE_SETTINGS: &[&str] = &["symbol", "symbol_place", "symbol_deleted"];
const KG_PER_M3_PER_KG_PER_MM3: f64 = 1.0e9;

/// The names that each setting admits.
const ADMITTED: &[(&str, &[&str])] = &[
    ("face", &["standard", "flat", "convex", "concave"]),
    (
        "root",
        &[
            "as_welded",
            "melt_through",
            "backing_run",
            "backing_permanent",
            "backing_removable",
        ],
    ),
    ("corners", &["", "mitred", "rounded", "wrapped"]),
    ("ends", &["square", "tapered", "rounded"]),
    ("last_end", &["square", "tapered", "rounded"]),
    (
        "symbol_standard",
        &["iso2553_2019_a", "iso2553_2019_b", "aws_a2_4_2020"],
    ),
    (
        "position",
        &["PA", "PB", "PC", "PD", "PE", "PF", "PG", "PH", "PJ", "PK"],
    ),
];
const EXAMINATIONS: &[&str] = &["VT", "PT", "MT", "UT", "RT"];
const QUALITY_STANDARDS: &[&str] = &["ISO 5817", "ISO 10042", "ISO 13919-1", "ISO 13919-2"];
/// The sizes that each weld type takes.
const SIZES: &[(&str, &[&str])] = &[
    ("fillet", &["a", "z", "z1", "z2", "h", "h2", "s"]),
    ("butt", &["h", "s", "t", "a", "z", "w"]),
    ("edge", &["w", "h", "c", "s"]),
    ("seam", &["w", "l", "s"]),
    ("plug", &["h", "e"]),
    ("spot", &["d", "e", "n", "o"]),
    ("stud", &["d", "e"]),
    ("surfacing", &["t", "w", "n"]),
    ("tack", &["l", "e", "n"]),
];
/// The sizes that a record admits.
const SIZE_RANGE_MM: std::ops::RangeInclusive<f64> = 1.0e-6..=1.0e5;
/// The weld types that have a layout of passes.
const LAYERED: &[&str] = &["fillet", "butt", "edge", "plug", "surfacing"];
/// The settings of a groove that only a weld along a drawn path takes.
const OF_PATH: &[&str] = &["angle", "root_face", "root_radius"];

fn is_line(text: &str, most: usize) -> bool {
    !text.trim().is_empty() && text.len() <= most && !text.chars().any(char::is_control)
}

/// Whether a record takes `text` as its label: `W12` reads as a number.
fn is_label(text: &str) -> bool {
    let number = text
        .strip_prefix('W')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()));
    is_line(text, 16) && text.trim() == text && !number
}

fn is_process(text: &str) -> bool {
    text.len() <= 32
        && text.split('+').all(|part| {
            let (number, variant) = part.split_once('-').unwrap_or((part, "A"));
            let long = |text: &str| (1..=3).contains(&text.len());
            long(number)
                && number.bytes().all(|byte| byte.is_ascii_digit())
                && long(variant)
                && variant.bytes().all(|byte| byte.is_ascii_uppercase())
        })
}

fn is_quality(text: &str) -> bool {
    text.rsplit_once('-').is_some_and(|(standard, level)| {
        QUALITY_STANDARDS.contains(&standard) && ["B", "C", "D"].contains(&level)
    })
}

/// Whether the setting `key` admits `text`.
fn is_text_of(key: &str, text: &str) -> bool {
    match key {
        "process" => is_process(text),
        "quality" => is_quality(text),
        "wps" => is_line(text, 64),
        "filler" => is_line(text, 128),
        _ => is_line(text, 256),
    }
}

/// Removes from `settings` what a design document refuses, and names it in
/// `left`. A side whose type or sizes a document refuses has no record.
fn admit(settings: &mut Value, left: &mut Vec<String>) -> Result<(), String> {
    let has_path = settings.get("path").is_some();
    let Some(record) = settings.as_object_mut() else {
        return Ok(());
    };
    let kind = record
        .get("weld_type")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let Some((_, sizes)) = SIZES.iter().find(|(known, _)| *known == kind) else {
        return Err("is of a type that has no record".to_owned());
    };
    let groove = record.get("groove").and_then(Value::as_str);
    if groove.is_some_and(|groove| !spelling::GROOVES.iter().any(|(known, _)| *known == groove)) {
        return Err("has a groove that has no record".to_owned());
    }
    let mut size = record
        .remove("size")
        .and_then(|size| match size {
            Value::Object(size) => Some(size),
            _ => None,
        })
        .unwrap_or_default();
    size.retain(|key, value| {
        let fits = sizes.contains(&key.as_str())
            && (has_path || kind != "butt" || key != "t")
            && value
                .as_f64()
                .is_some_and(|size| SIZE_RANGE_MM.contains(&size));
        if !fits {
            left.push(format!("size {key}"));
        }
        fits
    });
    let has = |key: &str| size.contains_key(key);
    let partial = record.get("penetration").and_then(Value::as_str) == Some("partial");
    let sized = match kind.as_str() {
        "edge" => true,
        "butt" => !size.is_empty() && partial == has("s"),
        "spot" => {
            !size.is_empty()
                && if has("o") {
                    has("e") != has("n")
                } else {
                    !has("n")
                }
        }
        "tack" => has("l") && !(has("e") && has("n")),
        _ => !size.is_empty(),
    };
    if !sized {
        return Err("lacks a size that its record needs".to_owned());
    }
    if kind == "tack" {
        let mode = if has("e") {
            "pitch"
        } else if has("n") {
            "count"
        } else {
            "points"
        };
        record.insert("tack_mode".to_owned(), json!(mode));
    }
    record.insert("size".to_owned(), Value::Object(size));

    let mut refused: Vec<&str> = ADMITTED
        .iter()
        .filter(|(key, names)| {
            record
                .get(*key)
                .is_some_and(|value| !value.as_str().is_some_and(|name| names.contains(&name)))
        })
        .map(|(key, _)| *key)
        .collect();
    for key in ["process", "quality", "wps", "tail_text", "filler"] {
        let text = record.get(key).and_then(Value::as_str);
        if text.is_some_and(|text| !is_text_of(key, text)) {
            refused.push(key);
        }
    }
    if !has_path {
        refused.extend(OF_PATH.iter().filter(|key| record.contains_key(**key)));
    }
    if record.contains_key("passes") && !LAYERED.contains(&kind.as_str()) {
        refused.push("passes");
    }
    for key in refused {
        record.remove(key);
        left.push(key.to_owned());
    }
    if let Some(methods) = record
        .get_mut("ndt")
        .and_then(|ndt| ndt.get_mut("methods")?.as_object_mut())
    {
        methods.retain(|method, extent| {
            let fits = EXAMINATIONS.contains(&method.as_str())
                && extent.as_f64().is_some_and(|extent| extent > 0.0);
            if !fits {
                left.push(format!("examination {method}"));
            }
            fits
        });
        if methods.is_empty() && record["ndt"].get("note").is_none() {
            record.remove("ndt");
        }
    }
    match record.get_mut("other_side") {
        Some(other) => admit(other, left),
        None => Ok(()),
    }
}

/// The name of `value`, which is its own text where it is native.
fn named<'v, T: PartialEq>(
    names: Names<T>,
    value: &'v T,
    native: impl Fn(&'v T) -> Option<&'v str>,
) -> &'v str {
    spelling::name(names, value)
        .or_else(|| native(value))
        .unwrap_or_default()
}

fn size(size: &WeldSize) -> Value {
    let mut record = Map::new();
    let legs = match (size.leg, size.second_leg) {
        (Some(first), Some(second)) => [("z1", Some(first)), ("z2", Some(second))],
        (leg, _) => [("z", leg), ("z", None)],
    };
    let sizes = [
        ("a", size.throat),
        ("h", size.height),
        ("h2", size.second_height),
        ("s", size.depth),
        ("d", size.diameter),
        ("w", size.width),
        ("t", size.thickness),
        ("l", size.length),
        ("e", size.pitch),
        ("o", size.inset),
    ];
    for (key, value) in legs.into_iter().chain(sizes) {
        if let Some(value) = value {
            record.insert(key.to_owned(), json!(value.get()));
        }
    }
    if let Some(count) = size.count {
        record.insert("n".to_owned(), json!(count));
    }
    Value::Object(record)
}

fn side(side: &WeldSide) -> Value {
    let kind = match &side.kind {
        WeldKind::Groove(_) => "butt",
        kind => named(spelling::WELD_TYPES, kind, |kind| match kind {
            WeldKind::Native(text) => Some(text.as_str()),
            _ => None,
        }),
    };
    let contour = side.contour.as_ref().map(|contour| {
        named(spelling::CONTOURS, contour, |contour| match contour {
            WeldContour::Native(text) => Some(text.as_str()),
            _ => None,
        })
    });
    let mut record = json!({
        "weld_type": kind, "face": contour.unwrap_or("standard"),
        "size": size(&side.size), "size_by_leg": side.size.by_leg,
    });
    if let WeldKind::Groove(groove) = &side.kind {
        record["groove"] = json!(named(spelling::GROOVES, groove, |groove| match groove {
            GrooveShape::Native(text) => Some(text.as_str()),
            _ => None,
        }));
        record["penetration"] = json!(match &side.penetration {
            None | Some(WeldPenetration::Full) => "full",
            Some(WeldPenetration::Partial) => "partial",
            Some(WeldPenetration::Native(text)) => text.as_str(),
        });
    }
    record
}

/// The picks of `operand`. A pick on a part names the part as it is written.
fn picks(
    written: &Written<'_>,
    operand: &WeldOperand,
    left: &mut Vec<String>,
) -> Result<Value, String> {
    let mut records: Vec<Value> = operand
        .points
        .iter()
        .map(|point| point.get())
        .map(|point| json!({"point": [point.x, point.y, point.z]}))
        .collect();
    let Some(selection) = &operand.selection else {
        return Ok(Value::Array(records));
    };
    let Picks::Named(picks) = &selection.picks else {
        return Err("runs along picks that were not read".to_owned());
    };
    let sources: Vec<Value> = selection
        .native
        .iter()
        .flat_map(|texts| texts.iter())
        .filter_map(|text| serde_json::from_str(text.as_str()).ok())
        .collect();
    let picks = picks.as_slice();
    if sources.len() != picks.len() {
        return Err("runs along picks without the index that a record needs".to_owned());
    }
    for (pick, mut source) in picks.iter().zip(sources) {
        let lineage = written.lineage;
        let (body, name) = if source.get("face").is_some_and(|face| !face.is_null()) {
            resolve_face(written.ir, lineage, pick, None)
                .ok()
                .map(|face| (face.body, face.name))
        } else {
            resolve_edge_name(written.ir, lineage, pick).ok().flatten()
        }
        .ok_or("runs along a face or an edge that has no name in the written design")?;
        source["body"] = json!(body);
        source["name"] = json!(name);
        if let Some(source) = source.as_object_mut() {
            // It names edges of the design that was read.
            if source
                .remove("from_edges")
                .is_some_and(|edges| !edges.is_null())
            {
                left.push("from_edges of a pick".to_owned());
            }
        }
        records.push(source);
    }
    Ok(Value::Array(records))
}

/// The curves of one sketch that a weld runs along.
fn drawn_path(written: &Written<'_>, operand: &WeldOperand) -> Result<Value, String> {
    let selection = operand.selection.as_ref().ok_or("has a path of no curve")?;
    let (_, entities, sketch) =
        super::extrude::picked_sketch(written.ir, written.lineage, selection)?;
    let Picks::Named(picks) = &selection.picks else {
        return Err("runs along picks that were not read".to_owned());
    };
    let curves = picks
        .as_slice()
        .iter()
        .map(|pick| match &pick.target {
            PickTarget::SketchEntity(entity) => entities.0.get(entity)?.curve_id.as_ref(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("runs along a sketch curve that has no record")?;
    Ok(json!({"sketch": sketch, "curves": curves}))
}

fn procedure(stated: &WeldProcedure, settings: &mut Value) {
    for (key, text) in [
        ("process", &stated.process),
        ("position", &stated.position),
        ("quality", &stated.quality),
        ("wps", &stated.specification),
        ("filler", &stated.filler),
    ] {
        if let Some(text) = text {
            settings[key] = json!(text.as_str());
        }
    }
    if let Some(density) = stated.density {
        settings["density"] = json!(density.get() * KG_PER_M3_PER_KG_PER_MM3);
    }
    let mut treatment = Map::new();
    for (key, text) in [("preheat", &stated.preheat), ("pwht", &stated.post_heat)] {
        if let Some(text) = text {
            treatment.insert(key.to_owned(), json!(text.as_str()));
        }
    }
    if stated.low_hydrogen {
        treatment.insert("low_hydrogen".to_owned(), json!(true));
    }
    if !treatment.is_empty() {
        settings["treatment"] = Value::Object(treatment);
    }
    if !stated.examinations.is_empty() || stated.examination_note.is_some() {
        let methods: Map<String, Value> = stated
            .examinations
            .iter()
            .map(|WeldExamination { method, extent }| {
                (method.as_str().to_owned(), json!(extent.get() * 100.0))
            })
            .collect();
        settings["ndt"] = json!({"methods": methods});
        if let Some(note) = &stated.examination_note {
            settings["ndt"]["note"] = json!(note.as_str());
        }
    }
}

fn end(end: &WeldEnd) -> &str {
    named(spelling::WELD_ENDS, end, |end| match end {
        WeldEnd::Native(text) => Some(text.as_str()),
        _ => None,
    })
}

fn weld(written: &Written<'_>, weld: &Weld, id: usize) -> Record {
    written.of_root(&weld.scope)?;
    let mut left = Vec::new();
    let mut settings = match (&weld.arrow_side, &weld.other_side) {
        (None, None) => return Err("states no side".to_owned()),
        (Some(arrow), None) => side(arrow),
        (None, Some(other)) => {
            let mut settings = side(other);
            settings["side"] = json!("other");
            settings
        }
        (Some(arrow), Some(other)) => {
            let mut settings = side(arrow);
            settings["both_sides"] = json!(true);
            if arrow != other {
                settings["other_side"] = side(other);
            }
            settings
        }
    };
    let mut groups = Map::new();
    for operand in &weld.operands {
        match own_name(&operand.role) {
            Some("path") => settings["path"] = drawn_path(written, operand)?,
            Some(role) => {
                groups.insert(role.to_owned(), picks(written, operand, &mut left)?);
            }
            None => return Err(format!("has the operand {}", operand.role.as_str())),
        }
    }
    settings["picks"] = Value::Object(groups);

    let preparation = &weld.preparation;
    if let Some(root) = &preparation.root {
        settings["root"] = json!(named(spelling::ROOTS, root, |root| match root {
            WeldRoot::Native(text) => Some(text.as_str()),
            _ => None,
        }));
    }
    for (key, value) in [
        ("root_gap", preparation.root_gap),
        ("root_face", preparation.root_face),
        ("root_radius", preparation.root_radius),
    ] {
        if let Some(value) = value {
            settings[key] = json!(value.get());
        }
    }
    if let Some(angle) = preparation.angle {
        settings["angle"] = json!(angle.get().to_degrees());
    }

    let run = &weld.run;
    if let Some(spans) = &run.intermittent {
        settings["spans"] = json!({
            "count": spans.count, "length_mm": spans.length.get(), "pitch_mm": spans.pitch.get(),
        });
        settings["staggered"] = json!(spans.staggered);
    }
    if let Some(extent) = &run.extent {
        settings["extent"] = json!([extent.start.get(), extent.length.get()]);
    }
    if let Some(corners) = &run.corners {
        settings["corners"] = json!(named(spelling::CORNERS, corners, |corners| match corners {
            WeldCorner::Native(text) => Some(text.as_str()),
            _ => None,
        }));
    }
    let start = run.start.as_ref().or(run.end.as_ref());
    if let Some(start) = start {
        settings["ends"] = json!(end(start));
    }
    if run.end.as_ref() != start {
        if let Some(last) = &run.end {
            settings["last_end"] = json!(end(last));
        }
    }

    if !weld.passes.is_empty() {
        settings["passes"] = json!(weld.passes);
    }
    settings["all_around"] = json!(weld.symbol.all_around);
    settings["field_weld"] = json!(weld.symbol.field_weld);
    for (key, text) in [
        ("symbol_standard", &weld.symbol.standard),
        ("tail_text", &weld.symbol.tail),
    ] {
        if let Some(text) = text {
            settings[key] = json!(text.as_str());
        }
    }
    procedure(&weld.procedure, &mut settings);

    let mut record = json!({
        "id": id, "number": weld.number.map_or(json!(id), |number| json!(number)),
        "suppressed": weld.suppressed,
    });
    if let Some(name) = &weld.name {
        if is_label(name.as_str()) {
            record["label"] = json!(name.as_str());
        } else {
            left.push("name".to_owned());
        }
    }
    let options = weld.native_options.iter().chain(&weld.source_settings);
    let (beside, inside): (Vec<_>, Vec<_>) = options
        .partition(|(name, _)| own_name(name).is_some_and(|name| BESIDE_SETTINGS.contains(&name)));
    restore(beside, &mut record, |_| true, &mut left);
    if record.get("symbol").is_none() {
        record["symbol"] = Value::Null;
    }
    // Its contours name curves of the design that was read.
    restore(inside, &mut settings, |name| name != "path", &mut left);
    admit(&mut settings, &mut left)?;
    record["settings"] = settings;
    Ok((record, left))
}

pub(super) fn write(written: &Written<'_>, document: &mut Value, left: &mut Left) {
    let mut records = Vec::new();
    let mut sequence = BTreeMap::new();
    let mut bodies = Vec::new();
    for (stated, id) in written.ir.design.welds.iter().zip(1_usize..) {
        let Some(record) = left.keep(stated.id.as_str(), weld(written, stated, id)) else {
            continue;
        };
        records.push(record);
        if let Some(position) = stated.position {
            sequence.insert((position, id), id);
        }
        for feature in &stated.bodies {
            let body = written
                .feature(feature)
                .map(|feature| (json!({"weld": id, "feature": feature}), Vec::new()));
            bodies.extend(left.keep(stated.id.as_str(), body));
        }
    }
    for (key, records) in [
        ("welds", records),
        (
            "weld_sequence",
            sequence.into_values().map(|id| json!(id)).collect(),
        ),
        ("weld_bodies", bodies),
    ] {
        if !records.is_empty() {
            document[key] = json!(records);
        }
    }
}
