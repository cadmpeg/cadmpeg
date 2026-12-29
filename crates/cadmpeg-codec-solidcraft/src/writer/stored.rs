// SPDX-License-Identifier: Apache-2.0
//! A stored base feature writes a STEP import of the bodies it held before
//! later features changed them.

use std::borrow::Cow;
use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::{Evaluated, EvaluationStatus};
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::queries::body_reach::BodyIndex;
use cadmpeg_ir::queries::carrier_use::reach_bodies;
use cadmpeg_ir::queries::state_view::{CurrentResult, EvaluationResolver};
use cadmpeg_ir::topology::BodyKind;
use serde_json::Value;

use super::builder::Encoding;
use super::import::Blob;

pub(super) struct StoredRequest<'a> {
    pub ir: &'a CadIr,
    pub scope: Option<&'a ProductDefinitionId>,
    pub configuration: Option<&'a ConfigurationId>,
    pub feature_id: &'a FeatureId,
    pub name: &'a str,
    pub suppressed: bool,
    pub id: u64,
    pub bodies: &'a [BodyId],
    pub tessellations: &'a [cadmpeg_ir::ids::TessellationId],
    pub native_options: &'a cadmpeg_ir::design::options::NativeOptions,
    pub has_later_features: bool,
    pub encoding: Encoding,
    pub step_exporter: Option<crate::StepExporter>,
}

/// The names of the bodies of the import that `request` states. It resolves no
/// stored state, so a timeline can name each import before one is exported.
pub(super) fn body_names(
    request: &StoredRequest<'_>,
    counter: &crate::body_counter::BodyCounter<FeatureId>,
) -> Result<Vec<String>, CodecError> {
    if !request.tessellations.is_empty() {
        return Err(refuse("stored feature has tessellations"));
    }
    if request.bodies.is_empty() {
        return Err(refuse("stored feature has no bodies"));
    }
    if !request.native_options.is_empty() {
        return Err(refuse("stored feature has native options"));
    }
    if request.step_exporter.is_none() {
        return Err(refuse(
            "STEP export is unavailable in this encoder configuration",
        ));
    }
    let scope = request
        .scope
        .ok_or_else(|| refuse("stored feature has no design scope"))?;
    let position = request.position();
    let evaluations = &request.ir.design.evaluations;
    if !evaluations
        .iter()
        .any(|evaluation| matches!(&evaluation.of, Evaluated::State(at) if *at == position))
    {
        current_topology(request, scope, &position)?;
    }
    counter
        .preview_implicit(request.bodies.len())
        .ok_or_else(|| refuse("SolidCraft body counter is unavailable"))
}

/// The record of the import that `request` states, with its bodies as `names`.
pub(super) fn export(
    ctx: &DecodeContext<'_>,
    states: &mut EvaluationResolver<'_>,
    request: &StoredRequest<'_>,
    names: &[String],
) -> Result<(Value, Option<Blob>), CodecError> {
    let scope = request
        .scope
        .ok_or_else(|| refuse("stored feature has no design scope"))?;
    let topology = source_topology(&ctx.policy().limits, states, request, scope)?;
    let subset = selected_bodies(ctx, &topology, request.bodies)?;
    let boundary = super::import::boundary_ir(request.ir, &subset, scope);
    let (mut record, blob) = super::import::record(
        &boundary,
        request.encoding,
        request.id,
        request.name,
        names,
        request.step_exporter,
    )?;
    record["suppressed"] = cadmpeg_core::json!(request.suppressed);
    Ok((record, blob))
}

impl StoredRequest<'_> {
    fn position(&self) -> Position {
        Position::After(Member::Feature(self.feature_id.clone()))
    }
}

fn source_topology<'a>(
    limits: &ResourceLimits,
    states: &mut EvaluationResolver<'_>,
    request: &StoredRequest<'a>,
    scope: &ProductDefinitionId,
) -> Result<Cow<'a, Topology>, CodecError> {
    let position = request.position();
    if let Some((_, state)) = states
        .usable_state_at(scope, request.configuration, [&position], limits)
        .map_err(CodecError::ResourceLimit)?
    {
        if state.poses().is_empty() && state.instance_bodies().is_empty() {
            return Ok(Cow::Owned(state.into_records()));
        }
        return Err(refuse(
            "stored feature state has unsupported poses or instances",
        ));
    }
    current_topology(request, scope, &position).map(Cow::Borrowed)
}

/// The geometry of the design, where it is the result at `position`.
fn current_topology<'a>(
    request: &StoredRequest<'a>,
    scope: &ProductDefinitionId,
    position: &Position,
) -> Result<&'a Topology, CodecError> {
    let (ir, configuration) = (request.ir, request.configuration);
    let scope_record = ir.design.scopes.iter().find(|item| {
        &item.definition == scope && item.active_configuration.as_ref() == configuration
    });
    if let Some(scope_record) = scope_record {
        if !scope_record.current.is_empty() {
            let matches_current = ir
                .current_results_at(scope_record, std::slice::from_ref(position))
                .any(|result| match result {
                    CurrentResult::Stated(current) => {
                        current.status == EvaluationStatus::Current
                            && current.poses.is_empty()
                            && request.bodies.iter().all(|id| current.bodies.contains(id))
                    }
                    CurrentResult::RollbackUnstated(_) => false,
                });
            if matches_current {
                return Ok(&ir.geometry);
            }
            return Err(refuse("stored feature has no pre-modification body state"));
        }
    }
    if !request.has_later_features {
        return Ok(&ir.geometry);
    }
    Err(refuse("stored feature has no pre-modification body state"))
}

#[cfg(test)]
pub(super) fn selected_bodies_for_test(
    topology: &Topology,
    ids: &[BodyId],
) -> Result<Topology, CodecError> {
    crate::test_support::with_context(|ctx| selected_bodies(ctx, topology, ids))
}

fn selected_bodies(
    ctx: &DecodeContext<'_>,
    topology: &Topology,
    ids: &[BodyId],
) -> Result<Topology, CodecError> {
    let mut order = HashMap::new();
    for (position, id) in ids.iter().enumerate() {
        if order.insert(id, position).is_some() {
            return Err(refuse("stored feature repeats a body"));
        }
    }
    for id in ids {
        let body = topology
            .bodies
            .iter()
            .find(|body| &body.id == id)
            .ok_or_else(|| refuse(format!("stored body {id} is absent from its state")))?;
        if !matches!(body.kind, BodyKind::Solid | BodyKind::Sheet) {
            return Err(refuse(format!(
                "stored body {id} is not a solid or a sheet"
            )));
        }
        if topology.stated_body_regions(id).count() != 1 {
            return Err(refuse(format!(
                "stored body {id} must own exactly one region"
            )));
        }
    }
    let reached = reach_bodies(ctx, &BodyIndex::new(topology), topology, ids)?;
    let mut subset = topology.subset(|id| reached.contains(id));
    let place = |body: &BodyId| order.get(body).copied();
    subset.bodies.sort_by_key(|body| place(&body.id));
    subset.regions.sort_by_key(|region| place(&region.body));
    Ok(subset)
}

fn refuse(message: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(message.into())
}
