// SPDX-License-Identifier: Apache-2.0
//! A stored base feature writes a STEP import of the bodies it held before
//! later features changed them.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::queries::body_reach::BodyIndex;
use cadmpeg_ir::queries::carrier_use::reach_bodies;
use cadmpeg_ir::queries::state_view::CurrentResult;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::BodyKind;
use serde_json::Value;

use super::builder::Encoding;
use super::import::Blob;
use crate::loss::SolidcraftLossCode;

pub(super) struct StoredImport {
    pub record: Value,
    pub blob: Option<Blob>,
    pub names: Vec<String>,
    pub bodies: Vec<BodyId>,
    pub losses: Vec<LossNote>,
}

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
    pub body_counter: &'a crate::body_counter::BodyCounter<FeatureId>,
    pub encoding: Encoding,
    pub step_exporter: Option<crate::StepExporter>,
}

pub(super) fn import(
    ctx: &DecodeContext<'_>,
    request: &StoredRequest<'_>,
) -> Result<StoredImport, CodecError> {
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
    let mut losses = Vec::new();
    let topology = source_topology(
        &ctx.policy().limits,
        request.ir,
        scope,
        request.configuration,
        request.feature_id,
        request.bodies,
        request.has_later_features,
        &mut losses,
    )?;
    let subset = selected_bodies(ctx, &topology, request.bodies)?;
    let names = request
        .body_counter
        .preview_implicit(request.bodies.len())
        .ok_or_else(|| refuse("SolidCraft body counter is unavailable"))?;
    let boundary = super::import::boundary_ir(request.ir, &subset, scope);
    let (mut record, blob) = super::import::record(
        &boundary,
        request.encoding,
        request.id,
        request.name,
        &names,
        request.step_exporter,
    )?;
    record["suppressed"] = cadmpeg_core::json!(request.suppressed);
    Ok(StoredImport {
        record,
        blob,
        names,
        bodies: request.bodies.to_vec(),
        losses,
    })
}

#[allow(clippy::too_many_arguments)]
fn source_topology(
    limits: &ResourceLimits,
    ir: &CadIr,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    feature_id: &FeatureId,
    bodies: &[BodyId],
    has_later_features: bool,
    losses: &mut Vec<LossNote>,
) -> Result<Topology, CodecError> {
    let position = Position::After(Member::Feature(feature_id.clone()));
    if let Some((_, state)) = ir
        .usable_state_at(scope, configuration, [&position], limits)
        .map_err(CodecError::ResourceLimit)?
    {
        if state.poses().is_empty() && state.instance_bodies().is_empty() {
            return Ok(state.records().clone());
        }
        return Err(refuse(
            "stored feature state has unsupported poses or instances",
        ));
    }
    let scope_record = ir.design.scopes.iter().find(|item| {
        &item.definition == scope && item.active_configuration.as_ref() == configuration
    });
    if let Some(scope_record) = scope_record {
        if !scope_record.current.is_empty() {
            let matches_current = ir
                .current_results_at(scope_record, std::slice::from_ref(&position))
                .any(|result| match result {
                    CurrentResult::Stated(current) => {
                        current.status == EvaluationStatus::Current
                            && current.poses.is_empty()
                            && bodies.iter().all(|id| current.bodies.contains(id))
                    }
                    CurrentResult::RollbackUnstated(_) => false,
                });
            if matches_current {
                return Ok(ir.geometry.clone());
            }
            return Err(refuse("stored feature has no pre-modification body state"));
        }
    }
    if !has_later_features {
        losses.push(SolidcraftLossCode::WriterStoredCurrentAssumed.note(format!(
            "stored feature {feature_id} has no recorded current state; assumed document current geometry"
        )));
        return Ok(ir.geometry.clone());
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
