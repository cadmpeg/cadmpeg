// SPDX-License-Identifier: Apache-2.0
//! Welds, their sequence, and the features that show their bodies.

use std::collections::BTreeMap;

use cadmpeg_core::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Picks, Selection, Witness};
use cadmpeg_ir::design::weld::{
    GrooveShape, IntermittentWeld, Weld, WeldContour, WeldEnd, WeldExamination, WeldExtent,
    WeldKind, WeldOperand, WeldPenetration, WeldPreparation, WeldProcedure, WeldRoot, WeldRun,
    WeldSide, WeldSize, WeldSymbol,
};
use cadmpeg_ir::physics::KG_PER_M3_TO_KG_PER_MM3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{Angle, Fraction, NonNegativeLength, PositiveLength, PositiveReal};
use serde_json::{Map, Value};

use super::fields::Fields;
use super::records::{Decoded, Records};
use super::{make, names, sketch};
use crate::document::{is_list, list};
use crate::spelling::{self, Names};

/// The settings that say how the source draws the weld.
const DISPLAY: &[&str] = &[
    "symbol_place",
    "symbol_deleted",
    "symbol_look",
    "spot_look",
    "passes_shown",
    "passes_vertical",
    "penetration_shown",
    "plain_texture",
    "bead_colour",
    "spots_grouped",
];

fn width(value: f64) -> Option<NonNegativeLength> {
    NonNegativeLength::new(value)
}

/// The value that `names` gives to the text of `key`, or the text itself.
fn named<'r, T: Clone>(
    fields: &mut Fields<'r>,
    key: &'r str,
    names: Names<T>,
    native: fn(NonBlankString) -> T,
) -> Option<T> {
    let text = fields.text(key)?;
    Some(spelling::value(names, text.as_str()).unwrap_or_else(|| native(text)))
}

/// The weld that `fields`, the settings of a weld or of its other side, state
/// on one side. The remainder of their sizes stays in `left`.
fn side(fields: &mut Fields<'_>, left: &mut Map<String, Value>) -> WeldSide {
    let kind = fields.text("weld_type");
    let butt = kind.as_ref().is_some_and(|kind| kind.as_str() == "butt");
    let kind = match kind {
        None => WeldKind::Fillet,
        Some(_) if butt => WeldKind::Groove(
            named(fields, "groove", spelling::GROOVES, GrooveShape::Native)
                .unwrap_or(GrooveShape::V),
        ),
        Some(kind) => {
            spelling::value(spelling::WELD_TYPES, kind.as_str()).unwrap_or(WeldKind::Native(kind))
        }
    };
    let penetration = if butt {
        let text = fields.text("penetration");
        Some(match text.as_ref().map(NonBlankString::as_str) {
            None | Some("full") => WeldPenetration::Full,
            Some("partial") => WeldPenetration::Partial,
            Some(_) => text.map_or(WeldPenetration::Full, WeldPenetration::Native),
        })
    } else {
        // A weld that is no groove weld keeps the defaults of one.
        for (key, default) in [("groove", "v"), ("penetration", "full")] {
            fields.take(key, |value| (value == default).then_some(()));
        }
        None
    };
    let mut size = WeldSize::default();
    if let Some(stated) = fields.get("size") {
        let sizes = &mut Fields::of(stated);
        size.throat = sizes.number("a", width);
        size.leg = sizes.number("z", width);
        if size.leg.is_none() && sizes.get("z1").is_some() && sizes.get("z2").is_some() {
            size.leg = sizes.number("z1", width);
            size.second_leg = sizes.number("z2", width);
        }
        size.height = sizes.number("h", width);
        size.second_height = sizes.number("h2", width);
        size.depth = sizes.number("s", width);
        size.diameter = sizes.number("d", width);
        size.width = sizes.number("w", width);
        size.thickness = sizes.number("t", width);
        size.length = sizes.number("l", width);
        size.pitch = sizes.number("e", width);
        size.count = sizes.number("n", whole);
        size.inset = sizes.number("o", width);
        left.insert("size".to_owned(), sizes.remainder());
    }
    fields.skip(&["size"]);
    size.by_leg = fields.flag("size_by_leg");
    let mut side = WeldSide::new(kind, size);
    side.penetration = penetration;
    let standard = fields.take("face", |face| (face == "standard").then_some(()));
    if standard.is_none() {
        side.contour = named(fields, "face", spelling::CONTOURS, WeldContour::Native)
            .or(Some(WeldContour::Convex));
    }
    side
}

/// The whole number that a size states.
fn whole(value: f64) -> Option<u32> {
    (value.fract() == 0.0 && (0.0..=f64::from(u32::MAX)).contains(&value))
        .then(|| format!("{value:.0}").parse().ok())?
}

fn procedure(fields: &mut Fields<'_>, left: &mut Map<String, Value>) -> WeldProcedure {
    let mut procedure = WeldProcedure::new(false);
    procedure.process = fields.text("process");
    procedure.position = fields.text("position");
    procedure.quality = fields.text("quality");
    procedure.specification = fields.text("wps");
    procedure.filler = fields.text("filler");
    procedure.density = fields.number("density", |density| {
        PositiveReal::new(density * KG_PER_M3_TO_KG_PER_MM3)
    });
    if let Some(stated) = fields.get("treatment") {
        let treatment = &mut Fields::of(stated);
        procedure.preheat = treatment.text("preheat");
        procedure.post_heat = treatment.text("pwht");
        procedure.low_hydrogen = treatment.flag("low_hydrogen");
        left.insert("treatment".to_owned(), treatment.remainder());
        fields.skip(&["treatment"]);
    }
    if let Some(stated) = fields.get("ndt") {
        let tests = &mut Fields::of(stated);
        procedure.examinations = tests
            .take("methods", |methods| {
                methods
                    .as_object()?
                    .iter()
                    .map(|(method, percent)| {
                        Some(WeldExamination {
                            method: make::text(method)?,
                            extent: Fraction::new(percent.as_f64()? / 100.0)?,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        procedure.examination_note = tests.text("note");
        left.insert("ndt".to_owned(), tests.remainder());
        fields.skip(&["ndt"]);
    }
    procedure
}

fn run(fields: &mut Fields<'_>) -> WeldRun {
    let mut run = WeldRun::new();
    let staggered = fields.get("staggered") == Some(&Value::Bool(true));
    run.intermittent = fields.take("spans", |spans| {
        let number = |key: &str| PositiveLength::new(spans.get(key)?.as_f64()?);
        Some(IntermittentWeld {
            count: spans.get("count")?.as_u64()?.try_into().ok()?,
            length: number("length_mm")?,
            pitch: number("pitch_mm")?,
            staggered,
        })
    });
    if run.intermittent.is_some() {
        fields.skip(&["staggered"]);
    }
    run.extent = fields.take("extent", |extent| {
        let [start, length] = extent.as_array()?.as_slice() else {
            return None;
        };
        Some(WeldExtent {
            start: NonNegativeLength::new(start.as_f64()?)?,
            length: PositiveLength::new(length.as_f64()?)?,
        })
    });
    run.corners = named(
        fields,
        "corners",
        spelling::CORNERS,
        cadmpeg_ir::design::weld::WeldCorner::Native,
    );
    run.start =
        named(fields, "ends", spelling::WELD_ENDS, WeldEnd::Native).or(Some(WeldEnd::Square));
    run.end = named(fields, "last_end", spelling::WELD_ENDS, WeldEnd::Native)
        .or_else(|| run.start.clone());
    run
}

/// A pick of a group: its point alone, or the named element it lies on.
fn operand(role: CodecName, picks: &[Value], faces: names::FaceCatalog<'_>) -> WeldOperand {
    let mut operand = WeldOperand::new(role);
    let point = |pick: &Value, key: &str| -> Option<FinitePoint3> {
        make::point3(sketch::numbers3(pick.get(key))?)
    };
    let points: Option<Vec<_>> = picks
        .iter()
        .map(|pick| {
            let alone = pick
                .as_object()?
                .iter()
                .all(|(key, value)| key == "point" || value.is_null());
            alone.then(|| point(pick, "point"))?
        })
        .collect();
    if let Some(points) = points {
        operand.points = points;
        return operand;
    }
    let element = |pick: &Value| {
        let name = pick.get("name").and_then(Value::as_str);
        let parsed = name.and_then(|name| {
            let (target, at) = match point(pick, "face") {
                Some(at) => (names::parse_face(name, faces)?, at),
                None => (names::parse_edge(name, faces)?, point(pick, "edge")?),
            };
            Some((PickTarget::Entity(target), at))
        });
        let (target, at, ok) = match parsed {
            Some((target, at)) => (target, Some(at), true),
            None => (
                PickTarget::Native { within: None },
                point(pick, "face").or_else(|| point(pick, "edge")),
                false,
            ),
        };
        let mut picked = Picked::new(target);
        picked.native = name
            .and_then(make::native_name)
            .or_else(|| make::native_name(&pick.to_string()));
        if let Some(at) = at {
            picked.witness = Some(Witness {
                point: Some(at),
                ..Witness::default()
            });
        }
        (picked, ok)
    };
    let native: Vec<String> = picks.iter().map(Value::to_string).collect();
    let results: Vec<(Picked, bool)> = picks.iter().map(element).collect();
    let has_entity = results.iter().any(|(_, ok)| *ok);
    let named: Vec<Picked> = results.into_iter().map(|(pick, _)| pick).collect();
    operand.selection = Some(Selection {
        native: native.try_into().ok(),
        ..Selection::new(
            Anchor::Current,
            has_entity
                .then(|| named.try_into().ok())
                .flatten()
                .map_or(Picks::Unread, Picks::Named),
        )
    });
    operand
}

/// The curves of a sketch that a weld runs along. Whole contours are not read.
fn drawn_path(records: &Records<'_>, path: &Value) -> Option<WeldOperand> {
    let number = path.get("sketch")?.as_u64()?;
    let sketch = records.sketches.get(&number)?;
    let contours = path.get("contours").and_then(Value::as_array);
    if contours.is_some_and(|contours| !contours.is_empty()) {
        return None;
    }
    let picks = path.get("curves")?.as_array()?.iter().map(|curve| {
        let curve = curve.as_str()?;
        let entity = make::entity_id(&format!("{number}:{curve}"));
        sketch
            .entities
            .contains(curve)
            .then(|| Picked::new(PickTarget::SketchEntity(entity)))
    });
    let mut operand = WeldOperand::new(make::codec_name("path")?);
    operand.selection =
        Some(Selection::named(Anchor::Current, picks.collect::<Option<_>>()?).ok()?);
    Some(operand)
}

fn weld(records: &Records<'_>, record: &Value) -> Option<(Weld, Vec<String>)> {
    let fields = &mut Fields::of(record);
    let number = fields.take("id", Value::as_u64)?;
    let settings = &mut Fields::of(fields.get("settings").filter(|value| value.is_object())?);
    fields.skip(&["settings"]);
    let mut left = Map::new();
    let main = side(settings, &mut left);
    let both = settings.flag("both_sides");
    let far = settings.take("side", Value::as_str) == Some("other");
    let mut other = None;
    if both {
        other = Some(match settings.get("other_side") {
            None => main.clone(),
            Some(stated) => {
                settings.skip(&["other_side"]);
                let own = &mut Fields::of(stated);
                let mut unread = Map::new();
                let other = side(own, &mut unread);
                let mut rest = own.remainder();
                unread.retain(|_, value| value != &json!({}));
                if let Some(rest) = rest.as_object_mut() {
                    rest.extend(unread);
                }
                left.insert("other_side".to_owned(), rest);
                other
            }
        });
    }
    let (arrow_side, other_side) = match other {
        Some(other) => (Some(main), Some(other)),
        None if far => (None, Some(main)),
        None => (Some(main), None),
    };
    let mut preparation = WeldPreparation::new();
    preparation.root =
        named(settings, "root", spelling::ROOTS, WeldRoot::Native).or(Some(WeldRoot::AsWelded));
    preparation.root_gap = settings.number("root_gap", width);
    preparation.root_face = settings.number("root_face", width);
    preparation.root_radius = settings.number("root_radius", width);
    preparation.angle = settings.number("angle", |angle| Angle::new(angle.to_radians()));
    let mut symbol = WeldSymbol::new(settings.flag("all_around"), settings.flag("field_weld"));
    symbol.standard = settings.text("symbol_standard");
    symbol.tail = settings.text("tail_text");
    let mut weld = Weld::new(
        make::weld_id(&number.to_string()),
        records.root.clone(),
        fields.flag("suppressed"),
        preparation,
        run(settings),
        symbol,
        procedure(settings, &mut left),
    );
    weld.arrow_side = arrow_side;
    weld.other_side = other_side;
    weld.name = fields.text("label");
    weld.number = fields.count("number");
    weld.passes = settings
        .all("passes", |pass| pass.as_u64()?.try_into().ok())
        .unwrap_or_default();
    let mut bad_picks = 0_usize;
    weld.operands = settings
        .take("picks", |picks| {
            picks
                .as_object()?
                .iter()
                .map(|(role, picks)| {
                    let picks = picks.as_array()?;
                    let op = operand(make::codec_name(role)?, picks, records.faces);
                    if let Some(sel) = &op.selection {
                        match &sel.picks {
                            Picks::Unread => bad_picks = bad_picks.checked_add(picks.len())?,
                            Picks::Named(members) => {
                                let n = members
                                    .as_slice()
                                    .iter()
                                    .filter(|p| matches!(p.target, PickTarget::Native { .. }))
                                    .count();
                                bad_picks = bad_picks.checked_add(n)?;
                            }
                            Picks::Rule { .. } => {}
                        }
                    }
                    Some(op)
                })
                .collect()
        })
        .unwrap_or_default();
    weld.operands
        .extend(settings.take("path", |path| drawn_path(records, path)));
    for (key, default) in [
        ("tack_mode", json!("pitch")),
        ("spot_look", json!("marks")),
        ("reference_plane", json!("sketch")),
        ("merge_crossing", json!(true)),
    ] {
        settings.take(key, |value| (*value == default).then_some(()));
    }
    let mut unstated = settings.remainder();
    // The one false value that differs from the default.
    if settings.get("merge_crossing") == Some(&Value::Bool(false)) {
        unstated["merge_crossing"] = json!(false);
    }
    left.retain(|_, value| value != &json!({}));
    for rest in [Value::Object(left), fields.remainder()] {
        if let (Some(unstated), Value::Object(rest)) = (unstated.as_object_mut(), rest) {
            unstated.extend(rest);
        }
    }
    let make::Stated {
        options,
        mut omitted,
    } = make::options(&unstated, &[]);
    if bad_picks > 0 {
        omitted.push(format!("{bad_picks} unread pick(s)"));
    }
    let shown = |name: &CodecName| {
        DISPLAY
            .iter()
            .any(|key| make::codec_name(key).as_ref() == Some(name))
    };
    (weld.source_settings, weld.native_options) = options
        .into_iter()
        .partition::<NativeOptions, _>(|(name, _)| shown(name));
    Some((weld, omitted))
}

/// The welds of `document`, in the order of the document.
pub(super) fn decode(records: &Records<'_>, document: &Map<String, Value>) -> Decoded<Weld> {
    let mut decoded = Decoded::default();
    for section in ["welds", "weld_sequence", "weld_bodies"] {
        if !is_list(document, section) {
            decoded.unread(section, "the section, which is no list");
        }
    }
    let mut places = BTreeMap::new();
    for (record, index) in list(document, "welds").iter().zip(0_usize..) {
        match weld(records, record) {
            Some((weld, omitted))
                if !decoded
                    .records
                    .iter()
                    .any(|(known, _): &(Weld, _)| known.id == weld.id) =>
            {
                places.insert(weld.id.clone(), decoded.records.len());
                if !omitted.is_empty() {
                    decoded.unread_sections.insert("welds");
                }
                decoded.records.push((weld, omitted));
            }
            _ => decoded.unread("welds", format!("weld record {index}")),
        }
    }
    let place = |id: &Value| {
        let id = make::weld_id(&id.as_u64()?.to_string());
        places.get(&id).copied()
    };
    for (id, position) in list(document, "weld_sequence").iter().zip(0_u32..) {
        match place(id) {
            Some(at) if decoded.records[at].0.position.is_none() => {
                decoded.records[at].0.position = Some(position);
            }
            _ => decoded.unread("weld_sequence", format!("sequence entry {position}")),
        }
    }
    for (record, index) in list(document, "weld_bodies").iter().zip(0_usize..) {
        let weld = record.get("weld").and_then(place);
        let feature = record
            .get("feature")
            .and_then(Value::as_u64)
            .and_then(|feature| records.feature(feature));
        match weld.zip(feature) {
            Some((at, feature)) => decoded.records[at].0.bodies.push(feature),
            None => decoded.unread("weld_bodies", format!("weld body {index}")),
        }
    }
    decoded
}
