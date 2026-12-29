// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::regions::chains::path;
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point2;
use serde_json::Value;
use std::collections::BTreeSet;

use super::intersection::coordinate_roundoff;
use super::refusal::{Cause, Reading, Refusal};
use super::selection::{Entities, Profile};
use super::sketch::{self, SolvedEntity, SolvedSketch};
use super::{features, rows, text, topology, Mapping};

const PATH_CONNECTION_TOLERANCE_MM: f64 = 1e-6;
const PATH_CONNECTION_WORK_LIMIT: usize = 1_000_000;

pub(super) fn strip_path_operation_suffix(id: &str) -> Option<&str> {
    [".wireOp", ".opHelix"]
        .iter()
        .find_map(|suffix| id.strip_suffix(suffix))
}

pub(super) fn validate_record(feature: &Value) -> Reading<()> {
    read_record(feature).map_err(|refusal| Refusal::new(Cause::Parameters, refusal))
}

fn read_record(feature: &Value) -> Reading<()> {
    let mut seen = BTreeSet::new();
    for row in rows(feature, "parameters")? {
        let key = text(row, "parameterId")?;
        if !seen.insert(key) {
            return Err(format!("parameter {key} repeats").into());
        }
        match key {
            "bodyType"
            | "operationType"
            | "surfaceOperationType"
            | "profileControl"
            | "twistType" => {
                text(row, "value")?;
            }
            "profiles"
            | "surfaceProfiles"
            | "wallShape"
            | "path"
            | "lockFaces"
            | "lockDirectionQuery"
            | "booleanScope"
            | "booleanSurfaceScope" => {
                for query in rows(row, "queries")? {
                    if !query.is_object() {
                        return Err(format!("parameter {key} has a malformed query").into());
                    }
                    if query.get("queryString").is_some() {
                        let source = text(query, "queryString")?;
                        if source.contains("qCompressed(") {
                            super::query::resolved_leaves(query)?;
                        }
                    }
                    if let Some(ids) = query.get("deterministicIds") {
                        if !ids
                            .as_array()
                            .is_some_and(|ids| ids.iter().all(Value::is_string))
                        {
                            return Err(
                                format!("parameter {key} has malformed deterministic ids").into()
                            );
                        }
                    }
                }
            }
            "midplane"
            | "flipWall"
            | "pathOppositeDirection"
            | "extendToFullPath"
            | "hasTwist"
            | "ccw"
            | "keepProfileOrientation"
            | "hasScale"
            | "trimEnds"
            | "defaultScope"
            | "defaultSurfaceScope" => {
                features::required_boolean(feature, key)?;
            }
            _ => {}
        }
    }
    features::parameter(feature, "bodyType")?;
    features::parameter(feature, "operationType")?;
    features::parameter(feature, "profiles")?;
    features::parameter(feature, "path")?;
    Ok(())
}

/// The profile and the path in the order it runs, and whether the path curves
/// state that direction.
pub(super) fn operands(
    feature: &Value,
    profile_key: &str,
    inputs: &topology::Inputs<'_>,
) -> Reading<(Profile, Entities, bool)> {
    let profile = features::profile(feature, profile_key, inputs)?;
    let sketches = inputs.sketches.borrow();
    let selected = features::sketch_path_entities(features::queries(feature, "path")?, &sketches)?;
    let (entities, directed) = order_path(&selected.entities, &sketches)?;
    let path = Entities {
        entities,
        sketch: selected.sketch,
    };
    Ok((profile, path, directed))
}

fn endpoints(entity: &SolvedEntity) -> Mapping<[Point2; 2]> {
    if entity.construction {
        return Err("the sweep path contains a construction curve".into());
    }
    entity
        .geometry
        .ends()?
        .ok_or_else(|| "the sweep path curve needs resolved endpoints".into())
}

fn order_path(
    entities: &[SketchEntityId],
    sketches: &[SolvedSketch],
) -> Reading<(Vec<SketchEntityId>, bool)> {
    if entities
        .len()
        .checked_mul(entities.len())
        .is_none_or(|n| n > PATH_CONNECTION_WORK_LIMIT)
    {
        return Err(Refusal::new(
            Cause::PathBudget,
            "the sweep path connectivity work budget is exhausted",
        ));
    }
    let ends = entities
        .iter()
        .map(|id| {
            let entity = sketch::find_entity(sketches, id.as_str())
                .ok_or("the sweep path curve is missing")?;
            let owner = sketches
                .iter()
                .find(|sketch| sketch.entity(id.as_str()).is_some())
                .ok_or("the sweep path sketch is missing")?;
            Ok(endpoints(entity)?.map(|end| owner.frame.at(end)))
        })
        .collect::<Mapping<Vec<_>>>()?;
    let tolerance = PATH_CONNECTION_TOLERANCE_MM.max(coordinate_roundoff(
        ends.iter().flatten().flatten().copied(),
    ));
    let mut joints = PointGrid::<[f64; 3], 3>::new(tolerance);
    let joints: Vec<_> = ends
        .into_iter()
        .map(|pair| pair.map(|point| joints.weld(point)))
        .collect();
    let path = path(&joints, |curve| curve)
        .ok_or("the sweep path curves do not form one open or closed chain")?;
    let order = path
        .links
        .iter()
        .filter_map(|link| entities.get(link.curve));
    Ok((order.cloned().collect(), path.stated()))
}

#[cfg(test)]
mod tests;
