// SPDX-License-Identifier: Apache-2.0
//! Generate edge fillets and chamfers.

use super::lower::Lineage;
use super::references::{resolve_edge, ResolvedEdge};
use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferMeasure, ChamferSize, Fillet, FilletProfile, FilletSet,
    FilletSize,
};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Picks, Selection, SelectionRule};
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

fn edges<O: MemberOrder>(
    ir: &CadIr,
    lineage: &Lineage,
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
            } else {
                return Err(refuse("edge selection rule is unsupported"));
            }
        }
        _ => return Err(refuse("edge selection is unsupported")),
    };
    if picks.is_empty() {
        return Err(refuse("edge selection is empty"));
    }
    picks
        .into_iter()
        .map(|pick| resolve_edge(ir, lineage, pick))
        .collect()
}

fn tangent_off<O: MemberOrder>(selection: &Selection<O>) -> bool {
    use cadmpeg_ir::design::selection::Propagation;
    matches!(&selection.picks, Picks::Rule { terms, .. } if !terms.is_empty() && terms.iter().all(|term| matches!(term.propagation, Some(Propagation::Off))))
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
    let body = bodies
        .first()
        .copied()
        .or_else(|| (lineage.active_bodies.len() == 1).then(|| &lineage.active_bodies[0]));
    if let Some(body) = body {
        result.insert("body".into(), json!(body));
    }
    let names: Option<Vec<_>> = selected.iter().map(|e| e.name.as_ref()).collect();
    if let Some(names) = names {
        result.insert("edge_names".into(), json!(names));
    }
    let refs: Option<Vec<_>> = selected.iter().map(|e| e.edge_ref.as_ref()).collect();
    if let Some(refs) = refs {
        result.insert("edge_refs".into(), json!(refs));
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
        let next = edges(ir, lineage, selection)?;
        radii.extend(std::iter::repeat_n(radius, next.len()));
        selected.extend(next);
    }
    let mut output = record("fillet", id, name, suppressed, &selected, lineage)?;
    output.insert("radius".into(), json!(radii[0]));
    if chord {
        output.insert("style".into(), json!("chord"));
    }
    if value.sets.len() > 1 {
        output.insert("edge_radii".into(), json!(radii));
    }
    if value.sets.len() > 1 || propagation_off {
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
        &edges(ir, lineage, &set.edges)?,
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
    if tangent_off(&set.edges) {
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
