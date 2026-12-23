// SPDX-License-Identifier: Apache-2.0
//! Fillet, chamfer, shell, and hole operations (§6.4).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    Along, BlendControls, Bore, Chamfer, ChamferMeasure, ChamferSet, ChamferSize, Cone, DepthTo,
    Fillet, FilletProfile, FilletSection, FilletSet, FilletSize, Hole, HoleBottom, HoleHead,
    HolePositions, HoleShape, Overflow, ShellFeature, StandardSize, StationAt, Stations,
    ThreadLength, ThreadSpec, ValueStation,
};
use cadmpeg_ir::design::ops::shared::{Interpolation, Limit};
use cadmpeg_ir::design::options::{
    Hand, NativeOption, NativeOptions, Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::selection::{Anchor, Picked};
use cadmpeg_ir::scalar::{Fraction, InteriorAngle, Length, NonNegativeLength, PositiveLength};

use super::picks::{self, Mapping};
use super::{bound, signed, Context};
use crate::reader::design::Source;
use crate::reader::expression;
use crate::reader::features;
use crate::reader::history::History;
use crate::reader::query;
use crate::reader::refusal::{Cause, Reading, Refusal};
use crate::reader::topology::InputState;
use serde_json::Value;
use std::collections::BTreeSet;

/// The assumption a sided chamfer states: with `oppositeDirection` false
/// the first setback lies on the face whose loop runs along the edge's own
/// direction.
pub(super) const CHAMFER_SIDE: &str =
    "the first chamfer setback is read on the face whose loop runs along the edge when oppositeDirection is false (ONSHAPE-013)";

/// The assumption a constant-radius fillet states when its record omits
/// `crossSection`.
pub(super) const FILLET_SECTION: &str =
    "a fillet that states no crossSection takes the circular cross section";

/// The assumption a variable fillet states when an item names only one end
/// of a selected edge: the other end takes the feature's `radius`.
pub(super) const FILLET_END: &str =
    "a variable fillet edge end that no vertexSettings item names takes the feature radius";

/// The assumption a hole states when its record omits a value that the
/// reader takes from the usual Onshape reading: a tapped thread without a
/// stored hand is right-handed, a thread mode flag without a stored value is
/// off, a blind hole without any drill-point row has the 118 degree default
/// drill point with its depth measured to the shoulder, and a blind thread
/// without a stored depth runs the whole hole depth.
pub(super) const HOLE_DEFAULTS: &str =
    "the hole record omits a thread hand, a thread mode flag, a drill point or a tapped depth; the reader takes a right-hand thread, unmodeled and non-cosmetic threads, a 118 degree drill point with the depth measured to the shoulder and a thread over the whole hole depth for each omitted one";

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

/// Refuse an edge selection that repeats an id.
fn stored_edges(ids: &[&str]) -> Reading<()> {
    let mut distinct = BTreeSet::new();
    if !ids.iter().all(|id| distinct.insert(*id)) {
        return Err(Refusal::new(
            Cause::Parameter("entities".into()),
            "a deterministic selection repeats an id",
        ));
    }
    Ok(())
}

fn fillet_controls(source: &Source<'_>) -> Reading<BlendControls> {
    let mut result = controls();
    let allow = if features::parameter(source.record, "allowEdgeOverflow").is_ok() {
        let allow = source.flag("allowEdgeOverflow")?;
        source.usage.account(&["allowEdgeOverflow"]);
        allow
    } else {
        true
    };
    if allow {
        result.overflow = Some(Overflow::Default);
        source.usage.account(&["keepEdges"]);
    } else {
        result.overflow = Some(Overflow::KeepEdge);
        let has_keep = features::parameter(source.record, "keepEdges")
            .ok()
            .and_then(|param| param.get("queries"))
            .and_then(Value::as_array)
            .is_some_and(|queries| !queries.is_empty());
        if has_keep {
            result.keep = Some(picks::selected(source, "keepEdges")?);
        } else {
            source.usage.account(&["keepEdges"]);
        }
    }
    Ok(result)
}

pub(super) fn fillet(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(FeatureOperation, bool)> {
    let section = source.tag("crossSection");
    if source.tag("filletType").is_some_and(|kind| kind != "EDGE")
        || section.map_or(!features::circular_section(source.record), |kind| {
            kind != "CIRCULAR"
        })
    {
        return Err("filletType or crossSection is outside the circular edge form".into());
    }
    source.usage.ignore_false(&[
        "isVariable",
        "isPartial",
        "smoothCorners",
        "smoothTransition",
    ]);
    source
        .usage
        .account(&["defaultsChanged", "nonCircularRadius", "rho", "magnitude"]);
    if source.peek_flag("isVariable") == Ok(false) {
        source.usage.account(&[
            "vertexSettings",
            "pointOnEdgeSettings",
            "pointSettings.edge",
            "pointSettings.pointRadius",
            "smoothTransition",
        ]);
    }
    if source.peek_flag("isPartial") == Ok(false) {
        source.usage.account(&[
            "startPartialType",
            "startPartialEntity",
            "startPartialOffset",
            "partialFirstEdgeTotalParameter",
            "partialOppositeParameter",
            "secondBound",
            "endPartialType",
            "endPartialEntity",
            "endPartialOffset",
            "partialSecondEdgeTotalParameter",
        ]);
    }
    if source.peek_flag("smoothCorners") == Ok(false) {
        source.usage.account(&["smoothCornerExceptions"]);
    }
    let controls = fillet_controls(source)?;
    let input = context.state(source);
    let ids = picks::references(source, "entities")?;
    stored_edges(&ids)?;
    let seeds = picks::edge_picks(source, "entities", &ids, input.as_deref())?;
    if seeds.is_empty() {
        return Err(Refusal::new(
            Cause::Parameter("entities".into()),
            "entities names no edges",
        ));
    }
    let length = |key, role| {
        signed(
            source,
            key,
            context.owned(source, role),
            || source.quantity_value(key, PositiveLength::new),
            false,
        )
    };
    if source.peek_flag("isVariable") == Ok(true) {
        if source
            .peek_tag("blendControlType")
            .is_some_and(|control| control != "RADIUS")
        {
            return Err(Refusal::new(
                Cause::Parameter("blendControlType".to_owned()),
                "blendControlType: a variable fillet is read for the radius control only",
            ));
        }
        let default = length("radius", "Radius")?;
        let (sets, filled) = variable_sets(source, &ids, seeds, input.as_deref(), &default)?;
        return Ok((
            FeatureOperation::Fillet(Box::new(Fillet {
                sets,
                controls,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            })),
            filled,
        ));
    }
    let blend = source.peek_tag("blendControlType");
    let size = if blend == Some("WIDTH") {
        source.usage.account(&[
            "blendControlType",
            "radius",
            "isAsymmetric",
            "otherRadius",
            "flipAsymmetric",
        ]);
        FilletSize::Chord(length("width", "Width")?)
    } else {
        source.usage.account(&["width"]);
        if blend == Some("RADIUS") {
            source.usage.account(&["blendControlType"]);
        }
        let radius = length("radius", "Radius")?;
        if source.flag("isAsymmetric")? {
            let other = length("otherRadius", "OtherRadius")?;
            let (first, second) = if source.flag("flipAsymmetric")? {
                (other, radius)
            } else {
                (radius, other)
            };
            FilletSize::Offsets {
                first: Some(first),
                second: Some(second),
            }
        } else {
            source.usage.account(&["otherRadius", "flipAsymmetric"]);
            FilletSize::Radius(radius)
        }
    };
    let tangent = source.flag("tangentPropagation")?;
    let edges = if features::parameter(source.record, "tangentPropagation").is_ok() {
        picks::blend(seeds, tangent, Vec::new())?
    } else {
        picks::selection(seeds)?
    };
    Ok((
        FeatureOperation::Fillet(Box::new(Fillet {
            sets: vec![FilletSet::Edges {
                edges,
                section: FilletSection {
                    size: Some(size),
                    profile: Some(FilletProfile::Circular),
                    weight: None,
                },
                spine: None,
                hold: [None, None],
            }],
            controls,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
        false,
    ))
}

/// The parameters a `vertexSettings` item states.
const VERTEX_ITEM: [&str; 6] = [
    "vertex",
    "vertexRadius",
    "vertexOtherRadius",
    "variableMagnitude",
    "variableRho",
    "vertexFlipAsymmetric",
];

fn widen(radius: Dimension<PositiveLength>) -> Dimension<NonNegativeLength> {
    match radius {
        Dimension::Literal(value) => Dimension::Literal(NonNegativeLength::from(value)),
        Dimension::Parameter(id) => Dimension::Parameter(id),
        Dimension::Negated(id) => Dimension::Negated(id),
    }
}

/// The vertex a `vertexSettings` item names, and its radius.
fn vertex_setting(item: &Value) -> Reading<(&str, Dimension<NonNegativeLength>)> {
    let refuse = |key: &str, reason: &str| Refusal::new(Cause::Parameter(key.to_owned()), reason);
    for row in crate::reader::rows(item, "parameters")
        .map_err(|reason| refuse("vertexSettings", &reason))?
    {
        if !row
            .get("parameterId")
            .and_then(Value::as_str)
            .is_some_and(|key| VERTEX_ITEM.contains(&key))
        {
            return Err(refuse(
                "vertexSettings",
                "vertexSettings: an item states a parameter that the reader does not know",
            ));
        }
    }
    if features::enabled(item, "vertexFlipAsymmetric")? {
        return Err(refuse(
            "vertexFlipAsymmetric",
            "vertexFlipAsymmetric: an asymmetric vertex radius is outside the circular variable form",
        ));
    }
    let mut named = Vec::new();
    for query in crate::reader::rows(features::parameter(item, "vertex")?, "queries")
        .map_err(|reason| refuse("vertex", &reason))?
    {
        if query::needs_deterministic_ids(query) {
            return Err(refuse("vertex", picks::UNREADABLE));
        }
        for id in crate::reader::rows(query, "deterministicIds")
            .map_err(|reason| refuse("vertex", &reason))?
        {
            named.push(
                id.as_str()
                    .ok_or_else(|| refuse("vertex", "a selected id is not a string"))?,
            );
        }
    }
    let [vertex] = named.as_slice() else {
        return Err(refuse("vertex", "an item does not name exactly one vertex"));
    };
    let row = features::parameter(item, "vertexRadius")?;
    let value = match row.get("expression").and_then(Value::as_str) {
        Some(text) if expression::literal(text) => {
            expression::evaluate(text, expression::Dimension::Length, &History::default())
                .ok()
                .map(|evaluated| evaluated.value)
        }
        Some(_) => {
            return Err(refuse(
                "vertexRadius",
                "vertexRadius: a vertex radius that states a formula is not projected",
            ))
        }
        None => expression::stored(row, expression::Dimension::Length),
    };
    let radius = value.and_then(NonNegativeLength::new).ok_or_else(|| {
        refuse(
            "vertexRadius",
            "vertexRadius has no resolved quantity in range",
        )
    })?;
    Ok((vertex, Dimension::Literal(radius)))
}

/// The sets of a variable circular edge fillet: one for each edge, with the
/// radius at each end that a `vertexSettings` item states or else `default`,
/// and a linear law between the ends.
fn variable_sets(
    source: &Source<'_>,
    ids: &[&str],
    seeds: Vec<Picked>,
    state: Option<&InputState>,
    default: &Dimension<PositiveLength>,
) -> Reading<(Vec<FilletSet>, bool)> {
    let refuse = |key: &str, reason: &str| Refusal::new(Cause::Parameter(key.to_owned()), reason);
    for (key, reason) in [
        (
            "isAsymmetric",
            "isAsymmetric: an asymmetric variable fillet is outside the circular variable form",
        ),
        (
            "smoothTransition",
            "smoothTransition between vertex radii is outside the linear variable form",
        ),
        (
            "tangentPropagation",
            "tangentPropagation of a variable fillet is outside the per-edge variable form",
        ),
    ] {
        if source.peek_flag(key)? {
            return Err(refuse(key, reason));
        }
    }
    if let Ok(row) = features::parameter(source.record, "pointOnEdgeSettings") {
        match row.get("items") {
            None | Some(Value::Null) => {}
            Some(Value::Array(items)) if items.is_empty() => {}
            _ => {
                return Err(refuse(
                    "pointOnEdgeSettings",
                    "pointOnEdgeSettings: a radius at a point on an edge is outside the vertex variable form",
                ))
            }
        }
    }
    let settings = match features::parameter(source.record, "vertexSettings") {
        Ok(row) => {
            crate::reader::rows(row, "items").map_err(|reason| refuse("vertexSettings", &reason))?
        }
        Err(_) => &[],
    };
    let mut ends: Vec<[Option<Dimension<NonNegativeLength>>; 2]> = vec![[None, None]; ids.len()];
    let mut named = BTreeSet::new();
    for item in settings {
        let (vertex, radius) = vertex_setting(item)?;
        if !named.insert(vertex) {
            return Err(refuse("vertexSettings", "two items name one vertex"));
        }
        let mut matched = false;
        for (edge, id) in ids.iter().enumerate() {
            let stored = state
                .and_then(|state| state.samples.iter().find(|sample| sample.edge == *id))
                .and_then(|sample| sample.vertices.as_ref())
                .ok_or_else(|| {
                    refuse(
                        "entities",
                        "a selected edge has no two end vertices in the stored state",
                    )
                })?;
            if stored[0] == stored[1] {
                return Err(refuse("entities", "a selected edge has one end vertex"));
            }
            for (end, stored) in stored.iter().enumerate() {
                if stored == vertex {
                    ends[edge][end] = Some(radius.clone());
                    matched = true;
                }
            }
        }
        if !matched {
            return Err(refuse(
                "vertexSettings",
                "an item names a vertex that is not an end of a selected edge",
            ));
        }
    }
    let tangent_stated = features::parameter(source.record, "tangentPropagation").is_ok();
    let mut sets = Vec::new();
    let mut filled = false;
    for (seed, [start, end]) in seeds.into_iter().zip(ends) {
        let edges = if tangent_stated {
            picks::blend(vec![seed.clone()], false, Vec::new())?
        } else {
            picks::selection(vec![seed.clone()])?
        };
        let size = if start.is_none() && end.is_none() {
            FilletSize::Radius(default.clone())
        } else {
            filled |= start.is_none() || end.is_none();
            let station = |fraction: f64, radius: Option<Dimension<NonNegativeLength>>| {
                Ok::<_, Refusal>(ValueStation {
                    at: StationAt::Parameter {
                        along: Along::Edge(picks::selection(vec![seed.clone()])?),
                        fraction: Some(Dimension::Literal(
                            Fraction::new(fraction).ok_or("a station fraction is out of range")?,
                        )),
                    },
                    value: Some(radius.unwrap_or_else(|| widen(default.clone()))),
                })
            };
            FilletSize::Variable(Stations {
                points: vec![station(0.0, start)?, station(1.0, end)?],
                law: Some(Interpolation::Linear),
                chain_start: None,
            })
        };
        sets.push(FilletSet::Edges {
            edges,
            section: FilletSection {
                size: Some(size),
                profile: Some(FilletProfile::Circular),
                weight: None,
            },
            spine: None,
            hold: [None, None],
        });
    }
    source.usage.account(&[
        "isVariable",
        "vertexSettings",
        "pointOnEdgeSettings",
        "pointSettings.edge",
        "pointSettings.pointRadius",
        "smoothTransition",
        "tangentPropagation",
        "isAsymmetric",
        "otherRadius",
        "flipAsymmetric",
        "width",
        "blendControlType",
    ]);
    Ok((sets, filled))
}

pub(super) fn chamfer(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(FeatureOperation, bool)> {
    let length = |key, role| {
        signed(
            source,
            key,
            context.owned(source, role),
            || source.quantity_value(key, PositiveLength::new),
            false,
        )
    };
    let size = match source.tag("chamferType") {
        None | Some("EQUAL_OFFSETS") => {
            source.usage.account(&[
                "width1",
                "width2",
                "angle",
                "oppositeDirection",
                "directionOverrides",
            ]);
            ChamferSize::Distance(length("width", "Distance")?)
        }
        Some("TWO_OFFSETS") => {
            source.usage.account(&["width", "angle"]);
            ChamferSize::Distances {
                first: Some(length("width1", "FirstDistance")?),
                second: Some(length("width2", "SecondDistance")?),
            }
        }
        Some("OFFSET_ANGLE" | "DISTANCE_ANGLE") => {
            source.usage.account(&["width1", "width2"]);
            ChamferSize::DistanceAngle {
                distance: Some(length("width", "Distance")?),
                angle: Some(bound(
                    context.owned(source, "Angle"),
                    source.quantity("angle", InteriorAngle::new)?,
                )),
            }
        }
        _ => {
            return Err(
                "chamferType is outside the equal, two-offset and offset-angle forms".into(),
            )
        }
    };
    let sided = !matches!(size, ChamferSize::Distance(_));
    let measure = match source.tag("chamferMethod") {
        None | Some("FACE_OFFSET") => ChamferMeasure::OffsetFaces,
        Some(other) => {
            let reason = if other == "APEX_RANGE" {
                "keeps APEX_RANGE as a native measure with no neutral equivalent"
            } else {
                "keeps a native measure with no neutral equivalent"
            };
            source.usage.remark("chamferMethod", reason);
            ChamferMeasure::Native(text(other)?)
        }
    };
    let input = context.state(source);
    let ids = picks::references(source, "entities")?;
    if ids.is_empty() {
        return Err(Refusal::new(
            Cause::Parameter("entities".into()),
            "entities names no edges",
        ));
    }
    stored_edges(&ids)?;
    let tangent = source.flag("tangentPropagation")?;
    let flip = sided && source.flag("oppositeDirection")?;
    let overridden = if sided && features::parameter(source.record, "directionOverrides").is_ok() {
        picks::ids(source, "directionOverrides")?
    } else {
        Vec::new()
    };
    let base: Vec<_> = ids
        .iter()
        .copied()
        .filter(|id| tangent || !overridden.contains(id))
        .collect();
    let overrides = picks::edge_picks(source, "entities", &overridden, input.as_deref())?;
    let set = |edges, flip| ChamferSet {
        edges,
        size: Some(size.clone()),
        reference: None,
        flip: Some(Dimension::Literal(flip)),
        measure: Some(measure.clone()),
    };
    let mut sets = Vec::new();
    if !base.is_empty() {
        let base = picks::edge_picks(source, "entities", &base, input.as_deref())?;
        let edges = if tangent || features::parameter(source.record, "tangentPropagation").is_ok() {
            picks::blend(
                base,
                tangent,
                if tangent {
                    overrides.clone()
                } else {
                    Vec::new()
                },
            )?
        } else {
            picks::selection(base)?
        };
        sets.push(set(edges, flip));
    }
    if !overrides.is_empty() {
        sets.push(set(picks::blend(overrides, false, Vec::new())?, !flip));
    }
    let mut native_options = NativeOptions::new();
    if matches!(measure, ChamferMeasure::OffsetFaces) && ids.len() > 1 {
        option(
            &mut native_options,
            "chamfer_seed_order",
            NativeOption::OrderedSelection(picks::selection(picks::edge_picks(
                source,
                "entities",
                &ids,
                input.as_deref(),
            )?)?),
        )?;
    }
    Ok((
        FeatureOperation::Chamfer(Box::new(Chamfer {
            sets,
            controls: controls(),
            native_options,
            source_settings: NativeOptions::new(),
        })),
        sided,
    ))
}

pub(super) fn shell(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    if !features::shell_record_valid(source.record) {
        return Err("a parameter is outside the shell definition".into());
    }
    let hollow = source.flag("isHollow")?;
    let value = bound(
        context.owned(source, "Thickness"),
        source.quantity("thickness", PositiveLength::new)?,
    );
    let side = if source.flag("oppositeDirection")? {
        WallSide::Outside
    } else {
        WallSide::Inside
    };
    let (bodies, removed) = if hollow {
        source.usage.account(&["entities"]);
        (
            Some(picks::selected(source, "parts")?),
            picks::selection(Vec::new())?,
        )
    } else {
        source.usage.account(&["parts"]);
        (
            None,
            picks::selected_in(source, "entities", context.state(source).as_deref())?,
        )
    };
    Ok(FeatureOperation::Shell(Box::new(ShellFeature {
        bodies,
        removed,
        thickness: Some(Thickness::OneSide {
            value: Some(value),
            side: Some(side),
        }),
        faces: Vec::new(),
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

/// The hole operation and whether it took a default for an omitted value.
pub(super) fn hole(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<(FeatureOperation, bool)> {
    let mut defaulted = false;
    let standard_key = features::standard_row(source.record).map_or("isoHoleTableEx", |(id, _)| id);
    let source_standard = features::parameter(source.record, standard_key)
        .ok()
        .and_then(|parameter| parameter.get("value"))
        .filter(|value| !value.is_null());
    let tapped = source_standard.is_some_and(|standard| standard["type"] == "Tapped");
    if source.flag("isTapped")? && !tapped {
        return Err("isTapped selects a thread with no readable standard".into());
    }
    let versioned = source.flag("isV2")? || source.peek_tag("holeVersion") == Some("V3");
    if versioned {
        source.usage.account(&["holeVersion"]);
        for key in [
            "isMultiple",
            "hasClearance",
            "offset",
            "tapClearance",
            "toleranceMatching",
            "oppositeDirection",
        ] {
            if source.flag(key)? {
                return Err(Refusal::form(format!(
                    "versioned hole row {key} selects unsupported geometry"
                )));
            }
        }
        for row in source.record["parameters"]
            .as_array()
            .ok_or("hole parameters are absent")?
        {
            if let Some(key) = row["parameterId"].as_str() {
                if key.ends_with("V3")
                    || (key.ends_with("V2")
                        && !matches!(
                            key,
                            "isV2"
                                | "styleV2"
                                | "endStyleV2"
                                | "holeDiameterV2"
                                | "tapDrillDiameterV2"
                                | "majorDiameterV2"
                                | "cBoreDiameterV2"
                                | "cBoreDepthV2"
                                | "cSinkDiameterV2"
                                | "cSinkAngleV2"
                                | "holeDepthV2"
                                | "tipAngleV2"
                                | "depthToTipV2"
                                | "tappedDepthV2"
                                | "isTappedThroughV2"
                        ))
                {
                    return Err(Refusal::form(format!(
                        "versioned hole row {key} changes the V2 definition"
                    )));
                }
            }
        }
    }
    source.usage.ignore_false(&[
        "isMultiple",
        "hasClearance",
        "offset",
        "showTappedDepth",
        "showThreadClass",
        "tapClearance",
        "toleranceMatching",
        "oppositeDirection",
    ]);
    source
        .usage
        .ignore_value(&["holeVersion"], &Value::from("LEGACY"));
    source
        .usage
        .ignore_value(&["threadStandard"], &Value::from("UNSET"));
    source
        .usage
        .ignore_value(&["featureName"], &Value::from(""));
    source
        .usage
        .account(&["standardBlindInLast", "styleV2", "endStyleV2"]);
    source
        .usage
        .ignore_value(&["standardTappedOrClearance"], &Value::Null);
    source.usage.ignore_empty_queries(&["initEntities"]);
    if source.peek_flag("offset") == Ok(false) {
        source
            .usage
            .account(&["offsetDistance", "oppositeOffsetDirection"]);
    }
    let points = super::source_profile(
        source,
        if features::parameter(source.record, "locations").is_ok() {
            "locations"
        } else {
            "entities"
        },
        context,
    )?;
    let start = match source.tag("startStyle") {
        None | Some("PART") => {
            source.usage.account(&["startBoundEntity"]);
            None
        }
        Some("SKETCH") => {
            source.usage.account(&["startBoundEntity"]);
            source
                .usage
                .partial("startStyle", "uses SKETCH as the hole depth reference");
            None
        }
        Some("PLANE") => Some(picks::selected_in(
            source,
            "startBoundEntity",
            context.state(source).as_deref(),
        )?),
        _ => return Err("startStyle does not name a supported hole start".into()),
    };
    let owned = |role| context.owned(source, role);
    let length = |key, role| {
        signed(
            source,
            key,
            owned(role),
            || source.quantity_value(key, PositiveLength::new),
            false,
        )
    };
    let style = source.tag("style");
    if style != Some("C_BORE") {
        source.usage.account(&["cBoreDiameter", "cBoreDepth"]);
    }
    if style != Some("C_SINK") {
        source.usage.account(&["cSinkDiameter", "cSinkAngle"]);
    }
    let head = match style {
        Some("SIMPLE") => HoleHead::Plain,
        Some("C_BORE") => HoleHead::Counterbore {
            diameter: Some(length("cBoreDiameter", "CounterboreDiameter")?),
            depth: Some(length("cBoreDepth", "CounterboreDepth")?),
        },
        Some("C_SINK") => HoleHead::Countersink(Cone {
            diameter: Some(length("cSinkDiameter", "CountersinkDiameter")?),
            depth: None,
            angle: Some(bound(
                owned("CountersinkAngle"),
                source.quantity("cSinkAngle", InteriorAngle::new)?,
            )),
        }),
        _ => return Err("style does not name a simple, counterbored or countersunk hole".into()),
    };
    let (extent, bottom) = match source.tag("endStyle") {
        Some("THROUGH" | "THROUGH_ALL") => {
            source.usage.account(&[
                "holeDepth",
                "tipAngleStyle",
                "tipAngle",
                "depthToTip",
                "useTipDepth",
            ]);
            (Limit::ThroughAll, None)
        }
        Some("BLIND") => {
            let preset = features::tip_angle_preset(source.record);
            let omitted = features::tip_angle_omitted(source.record);
            defaulted |= omitted;
            let tip = match preset {
                Some(tip) => {
                    source.usage.account(&["tipAngleStyle", "tipAngle"]);
                    tip
                }
                None => {
                    source
                        .usage
                        .ignore_value(&["tipAngleStyle"], &Value::from("CUSTOM"));
                    source.quantity("tipAngle", Some)?
                }
            };
            let bottom = if (tip - std::f64::consts::PI).abs() < features::DRILL_TIP_ANGLE_TOLERANCE
            {
                if preset.is_none() && owned("TipAngle").is_some() {
                    source.usage.remark(
                        "tipAngle",
                        "keeps an evaluated flat bottom and omits its angle formula binding",
                    );
                }
                source.usage.account(&["depthToTip", "useTipDepth"]);
                HoleBottom::Flat
            } else {
                HoleBottom::DrillPoint {
                    angle: Some(bound(
                        preset.is_none().then(|| owned("TipAngle")).flatten(),
                        InteriorAngle::new(tip)
                            .ok_or("tipAngle is outside the drill-point range")?,
                    )),
                    depth_to: Some(
                        if !omitted && (source.flag("depthToTip")? || source.flag("useTipDepth")?) {
                            source.usage.account(&["useTipDepth"]);
                            DepthTo::Tip
                        } else {
                            DepthTo::Shoulder
                        },
                    ),
                }
            };
            (
                Limit::Amount(bound(
                    owned("Depth"),
                    source.quantity("holeDepth", Length::new)?,
                )),
                Some(bottom),
            )
        }
        _ => return Err("endStyle is outside the blind and through hole forms".into()),
    };
    let targets = if let Ok(scope) = features::parameter(source.record, "scope") {
        let ids = picks::references(source, "scope")?;
        if ids.is_empty() {
            if crate::reader::query::has_unresolved_ids(scope) {
                source.usage.remark("scope", picks::UNREADABLE);
            }
            Targets::unread(Anchor::Input)
        } else {
            Targets::Selected(picks::owned_ids(source, "scope", ids)?)
        }
    } else {
        Targets::unread(Anchor::Input)
    };
    let mut native_options = NativeOptions::new();
    let (standard, thread) = match source_standard {
        None => (None, None),
        Some(table) => {
            let dimensions = standard(source, table, context, &mut native_options, &mut defaulted)?;
            source.usage.account(&[standard_key]);
            dimensions
        }
    };
    if !tapped {
        source.usage.account(&[
            "majorDiameter",
            "tapDrillDiameter",
            "tappedDepth",
            "isTappedThrough",
            "tappedAngle",
            "tapClearance",
        ]);
    }
    let diameter_key = if tapped
        && features::parameter(source.record, source.hole_key("tapDrillDiameter")).is_ok()
    {
        source.usage.account(&["holeDiameter"]);
        "tapDrillDiameter"
    } else {
        "holeDiameter"
    };
    let operation = FeatureOperation::Hole(Box::new(Hole {
        positions: HolePositions::Points {
            points,
            centers: None,
        },
        start,
        direction: None,
        shape: HoleShape::Bore(Bore {
            diameter: Some(length(diameter_key, "Diameter")?),
            head: Some(head),
            taper: None,
            bottom,
            near_chamfer: None,
            neck_chamfer: None,
            far_chamfer: None,
        }),
        extent: Some(extent),
        standard,
        thread,
        targets: Some(targets),
        series: Vec::new(),
        native_options,
        source_settings: NativeOptions::new(),
    }));
    Ok((operation, defaulted))
}

fn text(value: &str) -> Mapping<NonBlankString> {
    NonBlankString::new(value.trim()).ok_or("a source text value is blank")
}

fn option(options: &mut NativeOptions, key: &str, value: NativeOption) -> Mapping<()> {
    let name = cadmpeg_ir::design::names::CodecName::new(
        &cadmpeg_ir::codec_id!(crate::dialect::registry_ids::FORMAT),
        key,
    )
    .ok_or("a native option name is invalid")?;
    options.insert(name, value);
    Ok(())
}

fn standard(
    source: &Source<'_>,
    table: &Value,
    context: &Context<'_, '_>,
    options: &mut NativeOptions,
    defaulted: &mut bool,
) -> Reading<(Option<StandardSize>, Option<ThreadSpec>)> {
    let get = |key| table.get(key).and_then(Value::as_str);
    let mut flag = |key| match table.get(key) {
        None => {
            *defaulted = true;
            Ok(false)
        }
        Some(value) => value.as_bool().ok_or_else(|| {
            Refusal::from(format!(
                "the standard table does not state {key} as a Boolean"
            ))
        }),
    };
    let kind = get("type").ok_or("the hole standard has no type")?;
    let standard = StandardSize {
        standard: text(get("standard").ok_or("the hole standard has no name")?)?,
        kind: None,
        size: get("size").map(text).transpose()?.map(Dimension::Literal),
        class: get(if kind == "Tapped" { "class" } else { "fit" })
            .map(text)
            .transpose()?,
    };
    let stated_hand = match get("hand") {
        Some("left") => Some(Hand::Left),
        Some("right") => Some(Hand::Right),
        None if !table
            .as_object()
            .is_some_and(|row| row.contains_key("hand")) =>
        {
            None
        }
        _ => return Err("the hole standard has no resolved hand".into()),
    };
    let modeled = Dimension::Literal(flag("modeled")?);
    let cosmetic = Dimension::Literal(flag("cosmetic")?);
    match kind {
        "Clearance" => {
            if let Some(hand) = get("hand") {
                option(
                    options,
                    "hole_hand",
                    NativeOption::Text(Dimension::Literal(text(hand)?)),
                )?;
            }
            option(options, "hole_modeled", NativeOption::Bool(modeled))?;
            option(options, "hole_cosmetic", NativeOption::Bool(cosmetic))?;
            Ok((Some(standard), None))
        }
        "Tapped" => {
            let hand = stated_hand.unwrap_or_else(|| {
                *defaulted = true;
                Hand::Right
            });
            let owned = |role| context.owned(source, role);
            let length = |key, role| {
                signed(
                    source,
                    key,
                    owned(role),
                    || source.quantity_value(key, PositiveLength::new),
                    false,
                )
            };
            option(options, "thread_cosmetic", NativeOption::Bool(cosmetic))?;
            let pitch = get("pitch")
                .and_then(features::pitch_mm)
                .and_then(PositiveLength::new)
                .map(Dimension::Literal);
            let major = features::parameter(source.record, source.hole_key("majorDiameter"))
                .is_ok()
                .then(|| length("majorDiameter", "MajorDiameter"))
                .transpose()?;
            let through = matches!(source.peek_tag("endStyle"), Some("THROUGH" | "THROUGH_ALL"));
            if !through {
                source.usage.account(&["isTappedThrough"]);
            }
            let depth = if through && source.flag("isTappedThrough")? {
                source.usage.account(&["tappedDepth"]);
                ThreadLength::Full
            } else if features::parameter(source.record, source.hole_key("tappedDepth")).is_err() {
                *defaulted = true;
                ThreadLength::Full
            } else {
                ThreadLength::Blind(length("tappedDepth", "TappedDepth")?)
            };
            Ok((
                None,
                Some(ThreadSpec {
                    standard: Some(standard),
                    major_diameter: major,
                    minor_diameter: None,
                    pitch_diameter: None,
                    pitch,
                    hand: Some(hand),
                    length: Some(depth),
                    modeled: Some(modeled),
                }),
            ))
        }
        _ => Err("the hole standard is outside the clearance and tapped forms".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_repeated_id_is_refused_on_the_entities_parameter() {
        assert_eq!(
            stored_edges(&["upright", "upright"]).unwrap_err(),
            Refusal::new(
                Cause::Parameter("entities".into()),
                "a deterministic selection repeats an id",
            )
        );
    }

    #[test]
    fn every_distinct_edge_is_admitted() {
        assert_eq!(stored_edges(&["upright", "other"]), Ok(()));
    }
}
