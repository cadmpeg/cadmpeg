// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::selection::NativeOwner;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3, UnitVector3};
use serde_json::Value;

use super::{
    picks, BTreeMap, Construction, ConstructionInput, Context, Datum, DatumElement,
    FeatureOperation, InputReference, InputRole, NativeOptions, PlaneValue, Read, Reading, Refusal,
    Relation, Source, Subject,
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
    let result = match helix_point(source, context) {
        Ok(Some(operation)) => Ok(operation),
        Ok(None) => construction(source, context, kind),
        Err(refusal) => Err(refusal),
    };
    result.map_err(|reason| Refusal::form(format!("cplaneType {kind}: {reason}")))
}

/// A plane perpendicular to the curve of an earlier helix at its end vertex, which the
/// helix operation names (`CURVE_POINT`). The plane value is the frame that a sketch on the
/// plane stores, when the history proves it against the helix end point and tangent.
fn helix_point(
    source: &Source<'_>,
    context: &Context<'_, '_>,
) -> Reading<Option<FeatureOperation>> {
    if source.tag("cplaneType") != Some("CURVE_POINT") {
        return Ok(None);
    }
    let mut helix_native: Option<String> = None;
    let (mut vertex, mut edge): (Option<String>, Option<String>) = (None, None);
    for query in crate::reader::features::queries(source.record, "entities")? {
        let leaves = crate::reader::query::resolved_leaves(query)?;
        let [leaf] = leaves.as_slice() else {
            return Ok(None);
        };
        let Some([operation]) = leaf
            .get("operationId")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
        else {
            return Ok(None);
        };
        let Some(native) = operation
            .as_str()
            .and_then(|id| id.strip_suffix(".opHelix"))
        else {
            return Ok(None);
        };
        if helix_native.get_or_insert_with(|| native.to_owned()) != native {
            return Ok(None);
        }
        let ids = crate::reader::rows(query, "deterministicIds")?;
        let [id] = ids else {
            return Err("a helix selection needs one deterministic id".into());
        };
        let id = id.as_str().ok_or("a helix selection id is not a string")?;
        let slot = match leaf.get("entityType").and_then(Value::as_str) {
            Some("VERTEX") if leaf.get("dummyParameter").and_then(Value::as_f64) == Some(1.0) => {
                &mut vertex
            }
            Some("EDGE") => &mut edge,
            _ => return Ok(None),
        };
        if slot.replace(id.to_owned()).is_some() {
            return Ok(None);
        }
    }
    let (Some(native), Some(vertex), Some(edge)) = (helix_native, vertex, edge) else {
        return Ok(None);
    };
    for flag in ["flipNormal", "flipAlignment"] {
        if source.flag(flag)? {
            return Err(format!("{flag} needs an oriented construction frame").into());
        }
    }
    let feature = crate::reader::id("feature", &native);
    let helix = context
        .sources
        .features
        .iter()
        .find(|s| {
            s.id == feature
                && s.kind() == Some("helix")
                && s.ordinal < source.ordinal
                && s.suppressed != Some(true)
        })
        .ok_or("the selected helix is not an earlier active feature")?;
    super::helix::decode(helix, context)
        .map_err(|refusal| Refusal::form(format!("the selected helix is unresolved: {refusal}")))?;
    let owner =
        NativeOwner::Feature(FeatureId::mint(feature).map_err(|_| "invalid helix feature")?);
    let input = |id: &str, relation| -> Reading<ConstructionInput> {
        Ok(ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(picks::selection(vec![
                picks::native(id, Some(owner.clone()))?,
            ])?)),
            value: None,
            reversed: None,
        })
    };
    let inputs = vec![
        input(&edge, Relation::Perpendicular)?,
        input(&vertex, Relation::Coincident)?,
    ];
    let axis = |axis: [f64; 3]| {
        FiniteVector3::new(axis.into())
            .and_then(UnitVector3::normalized_nonzero)
            .ok_or("the plane frame is degenerate")
    };
    let resolved = match &source.read {
        Read::Plane(plane) => Some(PlaneValue {
            origin: FinitePoint3::new(plane.support.origin.into())
                .ok_or("the plane frame is degenerate")?,
            normal: axis(plane.support.normal)?,
            x_axis: axis(plane.support.u_axis)?,
        }),
        _ => None,
    };
    source
        .usage
        .account(&["cplaneType", "entities", "flipNormal", "flipAlignment"]);
    Ok(Some(FeatureOperation::Datum(Box::new(Datum {
        element: DatumElement::Plane(Construction {
            inputs,
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved,
            resolved_in: BTreeMap::new(),
        }),
        link: None,
        native_options: NativeOptions::new(),
        source_settings: display_settings(source),
    }))))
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
