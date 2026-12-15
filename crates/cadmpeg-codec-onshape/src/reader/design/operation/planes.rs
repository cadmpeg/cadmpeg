// SPDX-License-Identifier: Apache-2.0
use super::{
    picks, BTreeMap, Construction, ConstructionInput, Context, Datum, DatumElement,
    FeatureOperation, InputReference, InputRole, NativeOptions, Reading, Refusal, Relation, Source,
    Subject,
};

/// The `cPlane` parameters that size the display of the plane.
const DISPLAY_EXTENT: [&str; 3] = ["size", "width", "height"];

/// The display extent of a construction plane, as datum source settings.
/// The extent does not affect the plane, so the datum accounts for it.
pub(super) fn display_settings(source: &Source<'_>) -> NativeOptions {
    let rows = crate::reader::rows(source.record, "parameters").unwrap_or_default();
    let settings = super::super::options::stored(rows.iter().filter(|row| {
        row["parameterId"]
            .as_str()
            .is_some_and(|key| DISPLAY_EXTENT.contains(&key))
    }));
    source.usage.account(&DISPLAY_EXTENT);
    settings
}

/// Project the construction constraints without inventing an oriented frame.
pub(super) fn project(source: &Source<'_>, context: &Context<'_, '_>) -> Reading<FeatureOperation> {
    super::distinct_parameters(source.record)?;
    let kind = source.tag("cplaneType").unwrap_or("<missing>");
    let result = construction(source, context, kind);
    result.map_err(|reason| Refusal::form(format!("cplaneType {kind}: {reason}")))
}

fn construction(
    source: &Source<'_>,
    context: &Context<'_, '_>,
    kind: &str,
) -> Reading<FeatureOperation> {
    for flag in ["flipNormal", "flipAlignment"] {
        if source.flag(flag)? {
            return Err(format!("{flag} needs an oriented construction frame").into());
        }
    }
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
        inputs.push(ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(selection)),
            value: None,
            reversed: None,
        });
    }
    source
        .usage
        .account(&["cplaneType", "entities", "flipNormal", "flipAlignment"]);
    Ok(FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        }),
        link: None,
        native_options: NativeOptions::new(),
        source_settings: display_settings(source),
    })))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_relations_follow_entity_kinds() {
        for (kind, operands, relation) in [
            ("PLANE_POINT", vec!["plane", "point"], Relation::Parallel),
            ("LINE_POINT", vec!["line", "point"], Relation::Perpendicular),
            (
                "CURVE_POINT",
                vec!["curve", "point"],
                Relation::Perpendicular,
            ),
            (
                "THREE_POINT",
                vec!["point", "point", "point"],
                Relation::Coincident,
            ),
            ("MID_PLANE", vec!["plane", "plane"], Relation::Midway),
        ] {
            assert_eq!(roles(kind, &operands).unwrap()[0].1, relation);
        }
        assert_eq!(
            roles("LINE_POINT", &["point", "line"]).unwrap()[0].0,
            vec![1]
        );
    }

    #[test]
    fn unresolved_orientation_and_wrong_operand_kinds_stay_native() {
        for kind in ["LINE_ANGLE", "TANGENT_PLANE", "unknown"] {
            assert!(roles(kind, &["line", "plane"]).is_err());
        }
        assert!(roles("THREE_POINT", &["plane", "point", "point"]).is_err());
        assert!(roles("MID_PLANE", &["plane"]).is_err());
    }
}
