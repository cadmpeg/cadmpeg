// SPDX-License-Identifier: Apache-2.0
//! A stored base feature writes a STEP import of the bodies it held before
//! later features changed them.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeContext, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::edit::state_view::CurrentResult;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::geometry::carrier_use::reach_named_carriers;
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::topology::body_reach::{BodyIndex, ReachedIds, UsedRecord};
use cadmpeg_ir::topology::BodyKind;
use serde_json::Value;

use super::builder::Encoding;
use super::import::Blob;

pub(super) struct StoredImport {
    pub record: Value,
    pub blob: Option<Blob>,
    pub names: Vec<String>,
    pub bodies: Vec<BodyId>,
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
    pub tessellations: &'a [cadmpeg_ir::tessellation::TessellationId],
    pub native_options: &'a cadmpeg_ir::design::options::NativeOptions,
    pub has_later_features: bool,
    pub body_counter: u64,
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
    let topology = source_topology(
        request.ir,
        scope,
        request.configuration,
        request.feature_id,
        request.bodies,
        request.has_later_features,
    )?;
    let subset = selected_bodies(ctx, &topology, request.bodies)?;
    let names: Vec<String> = request
        .bodies
        .iter()
        .enumerate()
        .map(|(index, _)| {
            format!(
                "Body{}",
                request.body_counter + cadmpeg_core::decode::u64_from_index(index) + 1
            )
        })
        .collect();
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
    })
}

fn source_topology(
    ir: &CadIr,
    scope: &ProductDefinitionId,
    configuration: Option<&ConfigurationId>,
    feature_id: &FeatureId,
    bodies: &[BodyId],
    has_later_features: bool,
) -> Result<Topology, CodecError> {
    let position = Position::After(Member::Feature(feature_id.clone()));
    if let Some((_, state)) = ir
        .usable_state_at(
            scope,
            configuration,
            [&position],
            &ResourceLimits::default(),
        )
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

/// The bodies `ids` of `topology`, in the order of `ids`, with each record
/// that they use and each carrier that a construction of theirs names. STEP
/// treats a carrier that no written face uses as a geometry loss.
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
    let index = BodyIndex::new(topology);
    let mut reached = ReachedIds::default();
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
        index.walk(UsedRecord::Body(id), |record| {
            reached.insert(record.as_str())
        });
    }
    reach_named_carriers(ctx, topology, &mut reached)?;
    let mut subset = topology.subset(|id| reached.contains(id));
    let place = |body: &BodyId| order.get(body).copied();
    subset.bodies.sort_by_key(|body| place(&body.id));
    subset.regions.sort_by_key(|region| place(&region.body));
    Ok(subset)
}

fn refuse(message: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(message.into())
}
