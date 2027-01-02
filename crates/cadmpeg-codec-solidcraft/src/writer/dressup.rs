// SPDX-License-Identifier: Apache-2.0
//! Generate edge fillets and chamfers.

use super::lower::{Lineage, PartialSets};
use super::planes::fixed;
use super::references::{edge_resolver, ResolvedEdge};
use crate::loss::SolidcraftLossCode;
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferMeasure, ChamferSize, Fillet, FilletProfile, FilletSet,
    FilletSize,
};
use cadmpeg_ir::design::options::Targets;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, PickDomain, Picks, Selection, SelectionRule,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength};
use serde_json::{Map, Value};

fn refuse(message: &str) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft {message}"))
}

fn controls(c: &BlendControls) -> Result<(), CodecError> {
    if c.corner_style.is_some()
        || !c.corners.is_empty()
        || !c.limits.is_empty()
        || c.keep.is_some()
        || !c.transitions.is_empty()
        || c.overflow.is_some()
        || c.keep_features.is_some()
        || c.round_corners.is_some()
    {
        return Err(refuse("blend controls are not supported"));
    }
    Ok(())
}

/// The refusal of an edge set whose source selects more than its members
/// name, where nothing states the set.
pub(super) const UNSTATED_SET: &str = "edge selection does not state its whole set";

fn edges<O: MemberOrder>(
    ir: &CadIr,
    lineage: &Lineage,
    name: &str,
    selection: &Selection<O>,
) -> Result<Vec<ResolvedEdge>, CodecError> {
    if !matches!(selection.at, Anchor::Input) {
        return Err(refuse("edge selection has unsupported state"));
    }
    let picks: Vec<_> = match &selection.picks {
        Picks::Named(picks) => picks.as_slice().iter().collect(),
        Picks::Rule {
            terms,
            excluded,
            resolved,
        } if excluded.is_empty() => {
            if let Some(picks) = resolved {
                picks.as_slice().iter().collect()
            } else if terms
                .iter()
                .all(|term| matches!(term.rule, SelectionRule::Explicit))
            {
                terms
                    .iter()
                    .flat_map(|term| term.seeds.as_slice())
                    .collect()
            } else if terms.iter().all(|term| {
                term.rule == SelectionRule::Native(cadmpeg_ir::codec_name!("f3d:operand_group"))
            }) {
                if lineage.partial_sets == PartialSets::Refuse {
                    lineage.refused_partial_set.set(true);
                    return Err(refuse(UNSTATED_SET));
                }
                lineage.losses.borrow_mut().push(
                    SolidcraftLossCode::WriterSelectionPartial.note(format!(
                        "{name}: writes only the edges that its members name; the source selects a set that nothing states."
                    )),
                );
                terms
                    .iter()
                    .flat_map(|term| term.seeds.as_slice())
                    .collect()
            } else {
                return Err(refuse("edge selection rule is unsupported"));
            }
        }
        Picks::Unread => return stated_edges(lineage, selection),
        Picks::Rule { .. } => return Err(refuse("edge selection is unsupported")),
    };
    if picks.is_empty() {
        return Err(refuse("edge selection is empty"));
    }
    let resolve_edge = edge_resolver(ir, lineage);
    picks
        .into_iter()
        .map(|pick| {
            if pick.context.is_some()
                || !matches!(pick.domain, None | Some(PickDomain::EdgeInterval { .. }))
            {
                return Err(refuse("edge selection context or domain is unsupported"));
            }
            resolve_edge(pick)
        })
        .collect()
}

/// The edges of a selection that the decoder of a `SolidCraft` design keeps
/// as the text of the source fields, because no name of them has a neutral
/// form. The names are those of the source, so the writer states them only
/// where each feature keeps its id.
fn stated_edges<O: MemberOrder>(
    lineage: &Lineage,
    selection: &Selection<O>,
) -> Result<Vec<ResolvedEdge>, CodecError> {
    let unsupported = || refuse("edge selection is unsupported");
    if !lineage.keeps_source_names {
        return Err(unsupported());
    }
    let mut edges = Vec::new();
    for source in selection.native.iter().flat_map(|native| native.iter()) {
        let source: Value = serde_json::from_str(source).map_err(|_| unsupported())?;
        let names = source.get("names").and_then(Value::as_array);
        let picks = source.get("picks").and_then(Value::as_array);
        let (Some(names), Some(picks)) = (names, picks) else {
            return Err(unsupported());
        };
        if names.len() != picks.len() {
            return Err(unsupported());
        }
        for (name, pick) in names.iter().zip(picks) {
            let point = pick
                .as_array()
                .map(|numbers| numbers.iter().filter_map(Value::as_f64).collect::<Vec<_>>())
                .and_then(|numbers| <[f64; 3]>::try_from(numbers).ok())
                .filter(|point| point.iter().all(|number| number.is_finite()));
            let (Some(name), Some(point)) = (name.as_str(), point) else {
                return Err(unsupported());
            };
            edges.push(ResolvedEdge {
                body: None,
                name: Some(name.to_owned()),
                point,
            });
        }
    }
    if edges.is_empty() {
        return Err(unsupported());
    }
    Ok(edges)
}

/// Gives the edges of an unread selection the body that the source record
/// of `settings` names. The names of such edges do not tell the body.
fn with_stated_body<O: MemberOrder>(
    mut edges: Vec<ResolvedEdge>,
    selection: &Selection<O>,
    settings: &cadmpeg_ir::design::options::NativeOptions,
) -> Vec<ResolvedEdge> {
    use cadmpeg_ir::design::options::NativeOption;
    if !matches!(selection.picks, Picks::Unread) {
        return edges;
    }
    let body = settings.iter().find_map(|(name, option)| match option {
        NativeOption::Text(Dimension::Literal(body)) if name.as_str() == "solidcraft:body" => {
            Some(body.as_str().to_owned())
        }
        _ => None,
    });
    for edge in &mut edges {
        edge.body.clone_from(&body);
    }
    edges
}

/// Whether a `SolidCraft` design states that the blend of `settings` follows
/// the tangent chain of each picked edge.
fn chains(settings: &cadmpeg_ir::design::options::NativeOptions) -> bool {
    use cadmpeg_ir::design::options::NativeOption;
    settings.iter().any(|(name, option)| {
        name.as_str().strip_prefix("solidcraft:") == Some(crate::history::make::TANGENT_CHAIN)
            && *option == NativeOption::Bool(Dimension::Literal(true))
    })
}

fn tangent_off<O: MemberOrder>(selection: &Selection<O>) -> bool {
    use cadmpeg_ir::design::selection::Propagation;
    match &selection.picks {
        Picks::Unread
        | Picks::Named(_)
        | Picks::Rule {
            resolved: Some(_), ..
        } => true,
        Picks::Rule { terms, .. } => !terms.iter().any(|term| {
            matches!(
                term.propagation,
                Some(Propagation::Connected {
                    continuity: Some(cadmpeg_ir::design::selection::Continuity::G1),
                    ..
                })
            )
        }),
    }
}

fn record(
    kind: &str,
    id: u64,
    name: &str,
    suppressed: bool,
    selected: &[ResolvedEdge],
    lineage: &Lineage,
) -> Result<Map<String, Value>, CodecError> {
    let mut result = Map::from_iter([
        ("id".into(), json!(id)),
        ("name".into(), json!(name)),
        ("suppressed".into(), json!(suppressed)),
        ("type".into(), json!(kind)),
        (
            "edges".into(),
            json!(selected.iter().map(|e| e.point).collect::<Vec<_>>()),
        ),
    ]);
    let bodies: std::collections::BTreeSet<_> =
        selected.iter().filter_map(|e| e.body.as_ref()).collect();
    if bodies.len() > 1 {
        return Err(refuse("blend edges target different bodies"));
    }
    if selected.iter().any(|edge| edge.body.is_none()) {
        lineage.refuse_omitted_candidate()?;
    }
    let body = if let Some(body) = bodies.first().copied() {
        lineage.require_body(body)?;
        Some(body)
    } else {
        lineage.refuse_untargeted()?;
        lineage.sole_active_body()?
    };
    if let Some(body) = body {
        result.insert("body".into(), json!(body));
    }
    let names: Option<Vec<_>> = selected.iter().map(|e| e.name.as_ref()).collect();
    if let Some(names) = names {
        result.insert("edge_names".into(), json!(names));
    }
    Ok(result)
}

pub(super) fn fillet(
    ir: &CadIr,
    lineage: &Lineage,
    value: &Fillet,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    controls(&value.controls)?;
    if !value.native_options.is_empty() || value.sets.is_empty() {
        return Err(refuse("fillet options or sets are unsupported"));
    }
    let mut selected = Vec::new();
    let mut radii = Vec::new();
    let mut chord = false;
    let mut propagation_off = true;
    for set in &value.sets {
        let FilletSet::Edges {
            edges: selection,
            section,
            spine,
            hold,
        } = set
        else {
            return Err(refuse("fillet requires edge sets"));
        };
        if spine.is_some()
            || hold.iter().any(Option::is_some)
            || section.weight.is_some()
            || !matches!(section.profile, None | Some(FilletProfile::Circular))
        {
            return Err(refuse("fillet profile, spine, or hold is unsupported"));
        }
        let size = match &section.size {
            Some(FilletSize::Radius(size)) => size,
            Some(FilletSize::Chord(size)) if value.sets.len() == 1 => {
                chord = true;
                size
            }
            _ => return Err(refuse("fillet size is unsupported")),
        };
        let radius =
            super::expr::dimension(Some(size), &lineage.parameters, PositiveLength::get, " mm")?;
        propagation_off &= tangent_off(selection);
        let next = edges(ir, lineage, name, selection)?;
        let next = with_stated_body(next, selection, &value.source_settings);
        radii.extend(std::iter::repeat_n(radius, next.len()));
        selected.extend(next);
    }
    let mut output = record("fillet", id, name, suppressed, &selected, lineage)?;
    output.insert("radius".into(), json!(radii[0]));
    if chord {
        output.insert("style".into(), json!({"type":"chord"}));
    }
    if value.sets.len() > 1 {
        output.insert("edge_radii".into(), json!(radii));
    }
    if (value.sets.len() > 1 || propagation_off) && !chains(&value.source_settings) {
        output.insert("tangent_chain".into(), json!(false));
    }
    Ok(Value::Object(output))
}

pub(super) fn chamfer(
    ir: &CadIr,
    lineage: &Lineage,
    value: &Chamfer,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    controls(&value.controls)?;
    if !value.native_options.is_empty() {
        return Err(refuse("chamfer options are unsupported"));
    }
    let [set] = value.sets.as_slice() else {
        return Err(refuse("chamfer requires one edge set"));
    };
    if set.reference.is_some() || !matches!(set.measure, None | Some(ChamferMeasure::AlongFaces)) {
        return Err(refuse("chamfer reference or measure is unsupported"));
    }
    let mut output = record(
        "chamfer",
        id,
        name,
        suppressed,
        &with_stated_body(
            edges(ir, lineage, name, &set.edges)?,
            &set.edges,
            &value.source_settings,
        ),
        lineage,
    )?;
    let length = |v| super::expr::dimension(v, &lineage.parameters, PositiveLength::get, " mm");
    let (distance, second, angle) = match &set.size {
        Some(ChamferSize::Distance(d)) => (Some(d), None, None),
        Some(ChamferSize::Distances { first, second }) => {
            (first.as_ref(), Some(length(second.as_ref())?), None)
        }
        Some(ChamferSize::DistanceAngle { distance, angle }) => (
            distance.as_ref(),
            None,
            Some(super::expr::dimension(
                angle.as_ref(),
                &lineage.parameters,
                InteriorAngle::get,
                " rad",
            )?),
        ),
        _ => return Err(refuse("chamfer size is unsupported")),
    };
    if tangent_off(&set.edges) && !chains(&value.source_settings) {
        output.insert("tangent_chain".into(), json!(false));
    }
    output.insert("distance".into(), json!(length(distance)?));
    if let Some(second) = second {
        output.insert("distance2".into(), json!(second));
    }
    if let Some(angle) = angle {
        output.insert("angle".into(), json!(angle));
    }
    match set.flip {
        Some(Dimension::Literal(true)) => {
            output.insert("flip".into(), json!(true));
        }
        None | Some(Dimension::Literal(false)) => {}
        _ => return Err(refuse("parameterized chamfer flip is unsupported")),
    }
    Ok(Value::Object(output))
}

fn faces(
    ir: &CadIr,
    lineage: &Lineage,
    selection: &cadmpeg_ir::design::selection::SetSelection,
) -> Result<Vec<super::references::ResolvedFace>, CodecError> {
    if selection.at != Anchor::Input {
        return Err(refuse("face selection state is unsupported"));
    }
    let Picks::Named(picks) = &selection.picks else {
        return Err(refuse("face selection is unsupported"));
    };
    picks
        .as_slice()
        .iter()
        .map(|pick| {
            if pick.context.is_some() || pick.domain.is_some() {
                return Err(refuse("face selection context or domain is unsupported"));
            }
            if !pick
                .witness
                .as_ref()
                .is_some_and(|w| w.point.is_some() || w.frame.is_some() || w.surface.is_some())
            {
                return Err(refuse("face has no witness point"));
            }
            super::references::resolve_face(ir, lineage, pick, None)
        })
        .collect()
}

fn face_record(
    kind: &str,
    id: u64,
    name: &str,
    suppressed: bool,
    selected: &[super::references::ResolvedFace],
    lineage: &Lineage,
) -> Result<Value, CodecError> {
    let mut bodies = selected.iter().map(|face| &face.body);
    let first = bodies.next();
    if bodies.any(|other| Some(other) != first) {
        return Err(refuse("faces target different bodies"));
    }
    let body = if let Some(body) = first {
        lineage.require_body(body)?;
        Some(body)
    } else {
        lineage.refuse_untargeted()?;
        lineage.refuse_omitted_candidate()?;
        lineage.sole_active_body()?
    };
    let mut record = json!({"id":id,"name":name,"suppressed":suppressed,"type":kind,
        "faces":selected.iter().map(|face| face.point).collect::<Vec<_>>(),
        "face_names":selected.iter().map(|face| &face.name).collect::<Vec<_>>()});
    if let Some(body) = body {
        record["body"] = json!(body);
    }
    Ok(record)
}

pub(super) fn shell(
    ir: &CadIr,
    lineage: &Lineage,
    value: &cadmpeg_ir::design::ops::dressup::ShellFeature,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    if !value.faces.is_empty()
        || value.join.is_some()
        || value.face_meeting.is_some()
        || !value.native_options.is_empty()
    {
        return Err(refuse("shell options are unsupported"));
    }
    let Some(Thickness::OneSide {
        value: thickness,
        side,
    }) = &value.thickness
    else {
        return Err(refuse("shell thickness is unsupported"));
    };
    let direction = match side {
        Some(WallSide::Inside) => "inside",
        Some(WallSide::Outside) => "outside",
        _ => return Err(refuse("shell side is unsupported")),
    };
    let mut record = face_record(
        "shell",
        id,
        name,
        suppressed,
        &faces(ir, lineage, &value.removed)?,
        lineage,
    )?;
    if let Some(bodies) = &value.bodies {
        let bodies = super::body_ops::bodies(lineage, bodies)?;
        let [body] = bodies.as_slice() else {
            return Err(refuse("shell requires one body"));
        };
        if record
            .get("body")
            .and_then(Value::as_str)
            .is_some_and(|selected| selected != body)
        {
            return Err(refuse("shell body conflicts with faces"));
        }
        record["body"] = json!(body);
    }
    if record.get("body").is_none() {
        return Err(refuse("shell body is ambiguous"));
    }
    record["direction"] = json!(direction);
    record["thickness"] = json!(super::expr::dimension(
        thickness.as_ref(),
        &lineage.parameters,
        PositiveLength::get,
        " mm"
    )?);
    Ok(record)
}

pub(super) fn offset(
    ir: &CadIr,
    lineage: &Lineage,
    value: &cadmpeg_ir::design::ops::dressup::Offset,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::dressup::OffsetResult;
    if !matches!(value.result, OffsetResult::Move {})
        || value.join.is_some()
        || value.face_meeting.is_some()
        || !value.native_options.is_empty()
    {
        return Err(refuse("offset options are unsupported"));
    }
    let [set] = value.sets.as_slice() else {
        return Err(refuse("offset requires one set"));
    };
    let mut record = face_record(
        "offset_face",
        id,
        name,
        suppressed,
        &faces(ir, lineage, &set.faces)?,
        lineage,
    )?;
    if record["faces"].as_array().is_none_or(Vec::is_empty) {
        return Err(refuse("offset faces are empty"));
    }
    record["distance"] = json!(super::expr::dimension(
        set.distance.as_ref(),
        &lineage.parameters,
        cadmpeg_ir::scalar::Length::get,
        " mm"
    )?);
    Ok(record)
}

pub(super) fn draft(
    ir: &CadIr,
    lineage: &Lineage,
    value: &cadmpeg_ir::design::ops::dressup::Draft,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::dressup::DraftAngle;
    if value.parting.is_some() || value.steps.is_some() || !value.native_options.is_empty() {
        return Err(refuse("draft options are unsupported"));
    }
    let [set] = value.sets.as_slice() else {
        return Err(refuse("draft requires one set"));
    };
    if set.fixed.is_some() {
        return Err(refuse("draft fixed edges are unsupported"));
    }
    let Some(DraftAngle::One(angle)) = &set.angle else {
        return Err(refuse("draft angle is unsupported"));
    };
    if value.neutral.as_ref().is_some_and(|p| !fixed(p))
        || value.pull.as_ref().is_some_and(|p| !fixed(p))
    {
        return Err(refuse("draft construction references are unsupported"));
    }
    let plane = value
        .neutral
        .as_ref()
        .and_then(|p| p.resolved.as_ref())
        .ok_or_else(|| refuse("draft plane is unresolved"))?;
    let pull = value
        .pull
        .as_ref()
        .and_then(|p| p.resolved)
        .ok_or_else(|| refuse("draft direction is unresolved"))?;
    let origin = plane.origin.get();
    let x = cadmpeg_ir::math::Vector3::from(plane.x_axis);
    let n = cadmpeg_ir::math::Vector3::from(plane.normal);
    let y = n.cross(x);
    let pull = cadmpeg_ir::math::Vector3::from(pull);
    let selected = faces(
        ir,
        lineage,
        set.faces
            .as_ref()
            .ok_or_else(|| refuse("draft faces are missing"))?,
    )?;
    if selected.is_empty() {
        return Err(refuse("draft faces are empty"));
    }
    let mut record = face_record("draft", id, name, suppressed, &selected, lineage)?;
    record["neutral"] = json!({"type":"custom", "plane":{"origin":[origin.x,origin.y,origin.z],"x_dir":[x.x,x.y,x.z],"y_dir":[y.x,y.y,y.z]}});
    record["pull"] = json!([pull.x, pull.y, pull.z]);
    record["angle"] = json!(super::expr::dimension(
        Some(angle),
        &lineage.parameters,
        cadmpeg_ir::scalar::SlopeAngle::get,
        " rad"
    )?);
    Ok(record)
}

pub(super) fn hole(
    ir: &CadIr,
    lineage: &Lineage,
    value: &cadmpeg_ir::design::ops::dressup::Hole,
    id: u64,
    name: &str,
    suppressed: bool,
) -> Result<Value, CodecError> {
    use cadmpeg_ir::design::ops::dressup::{
        DepthTo, HoleBottom, HoleHead, HolePositions, HoleShape,
    };
    use cadmpeg_ir::design::ops::shared::Limit;
    if value.standard.is_some()
        || value.thread.is_some()
        || !value.series.is_empty()
        || !value.native_options.is_empty()
    {
        return Err(refuse("hole options are unsupported"));
    }
    // A hole without a read target is in the only body, or it is refused below.
    let stated = value.targets.as_ref().filter(|targets| {
        !matches!(targets, Targets::Selected(body)
            if body.at == Anchor::Input && body.picks == Picks::Unread)
    });
    let target = match super::body_ops::targets(lineage, stated)?.as_deref() {
        None => None,
        Some([body]) => Some(body.clone()),
        Some(_) => return Err(refuse("hole requires one target body")),
    };
    let HolePositions::Placed(positions) = &value.positions else {
        return Err(refuse("hole positions are unsupported"));
    };
    let [position] = positions.as_slice() else {
        return Err(refuse("hole requires one position"));
    };
    if !fixed(position) || value.direction.as_ref().is_some_and(|d| !fixed(d)) {
        return Err(refuse("hole construction references are unsupported"));
    }
    let position = position
        .resolved
        .as_ref()
        .ok_or_else(|| refuse("hole position is unresolved"))?
        .get();
    let direction = value
        .direction
        .as_ref()
        .and_then(|d| d.resolved)
        .ok_or_else(|| refuse("hole direction is unresolved"))?;
    let direction = cadmpeg_ir::math::Vector3::from(direction);
    let HoleShape::Bore(bore) = &value.shape else {
        return Err(refuse("hole shape is unsupported"));
    };
    if bore.taper.is_some()
        || bore.near_chamfer.is_some()
        || bore.neck_chamfer.is_some()
        || bore.far_chamfer.is_some()
    {
        return Err(refuse("hole bore options are unsupported"));
    }
    let length = |v| super::expr::dimension(v, &lineage.parameters, PositiveLength::get, " mm");
    let angle = |v| super::expr::dimension(v, &lineage.parameters, InteriorAngle::get, " rad");
    let tip = match &bore.bottom {
        None | Some(HoleBottom::Flat) => None,
        Some(HoleBottom::DrillPoint {
            angle: a,
            depth_to: None | Some(DepthTo::Shoulder),
        }) => Some(angle(a.as_ref())?),
        _ => return Err(refuse("hole bottom is unsupported")),
    };
    let mut treatment = match &bore.head {
        None | Some(HoleHead::Plain) => match &tip {
            Some(t) => json!({"type":"drilled","tip_angle":t}),
            None => json!({"type":"simple"}),
        },
        Some(HoleHead::Counterbore { diameter, depth }) => {
            json!({"type":"counterbore","cb_diameter":length(diameter.as_ref())?,"cb_depth":length(depth.as_ref())?})
        }
        Some(HoleHead::Countersink(cone)) if cone.depth.is_none() => {
            json!({"type":"countersink","cs_diameter":length(cone.diameter.as_ref())?,"cs_angle":angle(cone.angle.as_ref())?})
        }
        _ => return Err(refuse("hole head is unsupported")),
    };
    if let Some(tip) = tip {
        treatment["tip_angle"] = json!(tip);
    }
    let depth = match &value.extent {
        Some(Limit::ThroughAll) => Value::Null,
        Some(Limit::Amount(v)) => json!(super::expr::dimension(
            Some(v),
            &lineage.parameters,
            cadmpeg_ir::scalar::Length::get,
            " mm"
        )?),
        _ => return Err(refuse("hole extent is unsupported")),
    };
    let mut record = json!({"id":id,"name":name,"suppressed":suppressed,"type":"hole","position":[position.x,position.y,position.z],"direction":[direction.x,direction.y,direction.z],"diameter":length(bore.diameter.as_ref())?,"depth":depth,"hole":treatment});
    if let Some(start) = &value.start {
        let selected = faces(ir, lineage, start)?;
        let [face] = selected.as_slice() else {
            return Err(refuse("hole requires one start face"));
        };
        if target.is_some_and(|body| body != face.body) {
            return Err(refuse("hole starts on a face of another body"));
        }
        record["face_names"] = json!([face.name]);
        record["body"] = json!(face.body);
    } else if let Some(body) = target {
        record["body"] = json!(body);
    } else {
        lineage.refuse_untargeted()?;
        match lineage.sole_active_body()? {
            Some(body) => record["body"] = json!(body),
            None => return Err(refuse("hole body is ambiguous")),
        }
    }
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::design::ops::dressup::ShellFeature;
    use cadmpeg_ir::design::options::{NativeOption, Thickness, WallSide};
    use cadmpeg_ir::design::selection::Members;
    use cadmpeg_test_support::design;

    #[test]
    fn an_edge_set_that_is_not_stated_whole_is_written_only_as_a_last_resort() {
        let ir = design::cube();
        let mut lineage = Lineage::default();
        let selection: Selection<cadmpeg_ir::design::selection::Unordered> =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "at": {"kind": "input"},
                "picks": {"kind": "rule", "value": {
                    "terms": [{
                        "rule": {"kind": "native", "value": "f3d:operand_group"},
                        "seeds": [{
                            "target": {"kind": "native", "value": {}},
                            "native": {"codec": "f3d", "value": {"kind": "integers", "value": [201]}}
                        }]
                    }],
                    "excluded": []
                }}
            }))
            .unwrap();
        assert!(matches!(
            edges(&ir, &lineage, "Fillet", &selection),
            Err(CodecError::NotImplemented(reason)) if reason.contains(UNSTATED_SET)
        ));
        assert!(lineage.losses.borrow().is_empty());
        lineage.partial_sets = PartialSets::Write;
        // The set is then read as its one seed, and the loss says so.
        let read = edges(&ir, &lineage, "Fillet", &selection);
        assert!(!matches!(
            read,
            Err(CodecError::NotImplemented(reason)) if reason.contains(UNSTATED_SET)
        ));
        assert_eq!(lineage.losses.borrow().len(), 1);
    }

    #[test]
    fn a_closed_shell_ignores_source_settings_but_not_options_or_unread_faces() {
        let ir = design::cube();
        let lineage = Lineage {
            active_bodies: vec!["Body1".into()],
            ..Default::default()
        };
        let mut value = ShellFeature {
            thickness: Some(Thickness::OneSide {
                value: Some(Dimension::Literal(PositiveLength::new(1.0).unwrap())),
                side: Some(WallSide::Inside),
            }),
            source_settings: [(
                cadmpeg_ir::codec_name!("test:display"),
                NativeOption::Bool(Dimension::Literal(true)),
            )]
            .into(),
            ..ShellFeature::new(Selection {
                native: Some(vec!["group".to_owned()].try_into().unwrap()),
                ..Selection::new(Anchor::Input, Picks::Named(Members::new(vec![]).unwrap()))
            })
        };
        let write = |value: &ShellFeature| shell(&ir, &lineage, value, 2, "Shell", false);
        let record = write(&value).unwrap();
        assert_eq!(record["body"], "Body1");
        assert_eq!(record["thickness"], "1 mm");
        value.native_options = std::mem::take(&mut value.source_settings);
        assert!(write(&value).is_err());
        value.native_options.clear();
        value.removed.picks = Picks::Unread;
        assert!(write(&value).is_err());
    }

    #[test]
    fn draft_on_origin_plane_round_trips() {
        let doc = json!({
            "format": "solidcraft/87",
            "name": "DraftTest",
            "units": "mm",
            "params": [],
            "features": [
                cadmpeg_test_support::solidcraft::rectangle(
                    1,
                    "Sketch",
                    &json!({"type": "origin", "name": "XY"}),
                    [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]],
                ),
                {
                    "id": 2,
                    "name": "Extrude1",
                    "type": "extrude",
                    "sketch": 1,
                    "profiles": {"type": "all"},
                    "extent": {"distance": "5 mm", "direction": "positive"},
                    "operation": "new_body"
                },
                {
                    "id": 3,
                    "name": "Draft1",
                    "type": "draft",
                    "faces": [[5.0, 5.0, 5.0]],
                    "face_names": ["F2:top"],
                    "neutral": "XY",
                    "pull": [0.0, 0.0, 1.0],
                    "angle": "3 deg"
                }
            ]
        });
        let ir = crate::test_support::design_ir(&doc);
        let mut lowered = super::super::lower::lower(&ir).unwrap();
        let sketch = &ir.design.sketches[0];
        let (_, entities) = super::super::sketch::record(
            &super::super::sketch::SketchSource::new(&ir),
            &sketch.id,
            lowered.features[0].id,
            "Sketch",
            false,
            false,
            &lowered.lineage,
        )
        .unwrap();
        lowered.lineage.sketches.insert(sketch.id.clone(), entities);
        lowered.lineage.producers.insert(
            ir.design.features[1].id.clone(),
            super::super::lower::ProducerMeta::Extrude {
                target_id: 2,
                sketch: sketch.id.clone(),
                body: "Body1".to_owned(),
                plane_origin: [0.0; 3],
                plane_normal: [0.0, 0.0, 1.0],
                reversed: false,
                symmetric: false,
                start_offset: false,
                two_sided: false,
            },
        );
        let cadmpeg_ir::design::feature::FeatureOperation::Draft(value) =
            &ir.design.features[2].definition.operation
        else {
            panic!("draft");
        };
        let written = draft(&ir, &lowered.lineage, value, 3, "Draft1", false).unwrap();
        let mut round_trip_doc = doc;
        round_trip_doc["features"][2] = written;
        let round_trip = crate::test_support::design_ir(&round_trip_doc);
        assert!(
            matches!(
                round_trip.design.features[2].definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Draft(_)
            ),
            "round-tripped draft decoded as {:?}",
            round_trip.design.features[2].definition.operation
        );
    }
}
