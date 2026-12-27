// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::{NativeOwner, OrderedSelection};

use super::{
    kinds, picks, Construction, ConstructionInput, Context, Datum, DatumElement, FeatureOperation,
    InputReference, InputRole, NativeOptions, OnshapeLossCode, Read, Reading, Refusal, Relation,
    Source, Subject,
};
use crate::reader::design::options;
use crate::reader::planes;

const DISPLAY_EXTENT: [&str; 3] = ["size", "width", "height"];

pub(super) fn display_settings(source: &Source<'_>) -> NativeOptions {
    let rows = crate::reader::rows(source.record, "parameters").unwrap_or_default();
    let shown = rows.iter().filter(|row| {
        row["parameterId"]
            .as_str()
            .is_some_and(|key| DISPLAY_EXTENT.contains(&key))
    });
    let lost = options::unstated(shown.clone());
    for key in DISPLAY_EXTENT {
        if !lost.contains(&key) {
            source.usage.account(&[key]);
        }
    }
    options::stored(shown)
}

pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    super::distinct_parameters(source.record)?;
    let kind = source.tag("cplaneType").unwrap_or("<missing>");
    let result = match helix_point(source, context) {
        Ok(Some(operation)) => Ok(operation),
        Ok(None) => construction(source, context, kind),
        Err(refusal) => Err(refusal),
    };
    result.map_err(|reason| Refusal::form(format!("cplaneType {kind}: {reason}")))
}

fn helix_point(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<Option<FeatureOperation>> {
    if source.tag("cplaneType") != Some("CURVE_POINT") {
        return Ok(None);
    }
    let Some(end) = planes::helix_end(source.record, source.ordinal, context.topology)? else {
        return Ok(None);
    };
    refuse_flips(source)?;
    let id = crate::reader::id("feature", &end.native);
    let features = &context.sources.features;
    let helix = features
        .iter()
        .find(|feature| feature.id == id)
        .ok_or("the selected helix is not an earlier active feature")?;
    super::helix::read(helix, context)
        .map_err(|refusal| Refusal::form(format!("the selected helix is unresolved: {refusal}")))?;
    let owner = NativeOwner::Feature(FeatureId::mint(id).map_err(|_| "invalid helix feature")?);
    let input = |id: &str, relation| -> Reading<ConstructionInput> {
        let pick = picks::native(id, Some(owner.clone()))?;
        Ok(related(relation, picks::selection(vec![pick])?))
    };
    let inputs = vec![
        input(&end.edge, Relation::Perpendicular)?,
        input(&end.vertex, Relation::Coincident)?,
    ];
    let resolved = match &source.read {
        Read::Plane(plane) => {
            source.assume(
                OnshapeLossCode::PlaneAxisAssumed,
                planes::HELIX_END_AXIS_ASSUMED,
            );
            Some(plane.support.plane()?)
        }
        _ => None,
    };
    Ok(Some(datum(source, Construction::new(inputs, resolved))))
}

fn refuse_flips(source: &Source<'_>) -> Reading<()> {
    for flag in ["flipNormal", "flipAlignment"] {
        if source.flag(flag)? {
            return Err(format!("{flag} needs an oriented construction frame").into());
        }
    }
    Ok(())
}

fn related(relation: Relation, picks: OrderedSelection) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation,
        }),
        reference: Some(InputReference::Picks(picks)),
        ..ConstructionInput::new()
    }
}

pub(super) fn datum(source: &Source<'_>, plane: Construction<kinds::Plane>) -> FeatureOperation {
    source
        .usage
        .account(&["cplaneType", "entities", "flipNormal", "flipAlignment"]);
    FeatureOperation::Datum(Box::new(Datum {
        source_settings: display_settings(source),
        ..Datum::new(DatumElement::Plane(plane))
    }))
}

fn construction(
    source: &Source<'_>,
    context: &Context<'_, '_>,
    kind: &str,
) -> Reading<FeatureOperation> {
    refuse_flips(source)?;
    let ids = picks::ids(source, "entities")?;
    let state = context.topology.load(source.ordinal, source.record)?;
    let mut operands = Vec::new();
    for id in &ids {
        operands.push(
            state
                .plane_operand(id)
                .ok_or("the selected entity kind is unresolved")?,
        );
    }
    let roles = roles(kind, &operands)?;
    let mut inputs = Vec::new();
    for (indices, relation) in roles {
        let selection = picks::owned_ids(
            source,
            "entities",
            indices.iter().map(|i| ids[*i]).collect(),
        )?;
        inputs.push(related(relation, selection));
    }
    Ok(datum(source, Construction::new(inputs, None)))
}

fn roles(kind: &str, operands: &[&str]) -> Reading<Vec<(Vec<usize>, Relation)>> {
    if kind == "THREE_POINT" && operands == ["point", "point", "point"] {
        return Ok(vec![
            (vec![0], Relation::Coincident),
            (vec![1], Relation::Coincident),
            (vec![2], Relation::Coincident),
        ]);
    }
    if kind == "MID_PLANE" && operands == ["plane", "plane"] {
        return Ok(vec![(vec![0, 1], Relation::Midway)]);
    }
    let support = match kind {
        "PLANE_POINT" => "plane",
        "LINE_POINT" => "line",
        "CURVE_POINT" => "curve",
        _ => return Err("the construction needs a source orientation or solution selector".into()),
    };
    if operands.len() != 2 {
        return Err("the construction needs one support and one point".into());
    }
    let index = operands
        .iter()
        .position(|operand| *operand == support || kind == "CURVE_POINT" && *operand == "line")
        .ok_or("the construction support kind is unresolved")?;
    if operands[1 - index] != "point" {
        return Err("the construction point is unresolved".into());
    }
    Ok(vec![
        (
            vec![index],
            if kind == "PLANE_POINT" {
                Relation::Parallel
            } else {
                Relation::Perpendicular
            },
        ),
        (vec![1 - index], Relation::Coincident),
    ])
}
