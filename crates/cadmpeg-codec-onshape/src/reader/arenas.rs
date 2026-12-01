// SPDX-License-Identifier: Apache-2.0
//! The arenas of the earlier design model, copied from the records of a Part
//! Studio.
//!
//! Conversion reads them. Nothing in this reader does.

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::features::evaluation::FeatureResultTopology;
use cadmpeg_ir::features::Feature;
use serde_json::Value;

use super::history::History;
use super::sketch::SolvedSketch;
use super::{id, Mapping};

/// The copies of the features read so far, and of their results.
#[derive(Default)]
pub(super) struct Copies {
    pub(super) features: Vec<Feature>,
    pub(super) results: Vec<FeatureResultTopology>,
}

/// The copy that `row` states.
pub(super) fn copy<T: serde::de::DeserializeOwned>(row: Value) -> Mapping<T> {
    json::from_value(row)
        .map_err(|e| format!("the resolved construction is not supported yet ({e})"))
}

/// The copy of the result of the feature `native`, which makes `bodies`.
pub(super) fn result(native: &str, bodies: &[String]) -> Mapping<FeatureResultTopology> {
    copy(json!({
        "id": id("result", native),
        "output_of": id("feature", native),
        "members": bodies.iter().map(|id| json!({"kind": "body", "id": id})).collect::<Vec<_>>(),
    }))
}

/// Copies the records of a Part Studio to the arenas.
pub(super) fn fill(
    copies: Copies,
    history: &History,
    sketches: &[SolvedSketch],
    model: &mut Model,
) -> Mapping<()> {
    model.features.extend(copies.features);
    model.feature_result_topologies.extend(copies.results);
    for parameter in &history.parameters {
        model.parameters.push(parameter.arena()?);
    }
    for state in &history.states {
        model.feature_input_topologies.push(state.arena()?);
    }
    for sketch in sketches {
        sketch.arena()?.push(model);
    }
    Ok(())
}
