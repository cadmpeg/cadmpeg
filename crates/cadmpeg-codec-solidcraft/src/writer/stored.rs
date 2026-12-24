// SPDX-License-Identifier: Apache-2.0
//! A stored base feature writes a STEP import of the bodies it held before
//! later features changed them.

use std::collections::BTreeSet;

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId};
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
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

pub(super) fn import(request: &StoredRequest<'_>) -> Result<StoredImport, CodecError> {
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
    let subset = selected_bodies(&topology, request.bodies)?;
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
            let matches_current = scope_record.current.iter().any(|current| {
                current.at == position
                    && current.status == EvaluationStatus::Current
                    && current.poses.is_empty()
                    && bodies.iter().all(|id| current.bodies.contains(id))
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
    selected_bodies(topology, ids)
}

fn selected_bodies(topology: &Topology, ids: &[BodyId]) -> Result<Topology, CodecError> {
    let mut seen = BTreeSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(refuse("stored feature repeats a body"));
        }
    }
    let mut bodies = Vec::new();
    let mut regions = Vec::new();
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
        let matched: Vec<_> = topology
            .regions
            .iter()
            .filter(|region| &region.body == id)
            .cloned()
            .collect();
        if matched.len() != 1 {
            return Err(refuse(format!(
                "stored body {id} must own exactly one region"
            )));
        }
        bodies.push(body.clone());
        regions.extend(matched);
    }
    let mut subset = topology.clone();
    subset.bodies = bodies;
    subset.regions = regions;
    retain_owned_entities(&mut subset)?;
    Ok(subset)
}

fn collect_strings<'a>(value: &'a Value, into: &mut Vec<&'a str>) {
    match value {
        Value::String(text) => into.push(text),
        Value::Array(items) => items.iter().for_each(|item| collect_strings(item, into)),
        Value::Object(fields) => fields.values().for_each(|item| collect_strings(item, into)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

/// Drops carriers the selected bodies do not use. STEP treats an owned
/// carrier that no written face uses as a geometry loss.
fn retain_owned_entities(topology: &mut Topology) -> Result<(), CodecError> {
    let shells: BTreeSet<_> = topology
        .regions
        .iter()
        .flat_map(|region| region.stated_shells().cloned())
        .collect();
    topology.shells.retain(|shell| shells.contains(&shell.id));
    topology.faces.retain(|face| shells.contains(&face.shell));
    let loops: BTreeSet<_> = topology
        .faces
        .iter()
        .flat_map(|face| face.loops.stated().cloned())
        .collect();
    topology.loops.retain(|loop_| loops.contains(&loop_.id));
    let coedges: BTreeSet<_> = topology
        .loops
        .iter()
        .flat_map(|loop_| loop_.coedges().iter().cloned())
        .collect();
    topology
        .coedges
        .retain(|coedge| coedges.contains(&coedge.id));
    let mut edges: BTreeSet<_> = topology
        .coedges
        .iter()
        .map(|coedge| coedge.edge.clone())
        .collect();
    for shell in &topology.shells {
        edges.extend(shell.wire_edges().cloned());
    }
    topology.edges.retain(|edge| edges.contains(&edge.id));
    let mut vertices: BTreeSet<_> = topology
        .edges
        .iter()
        .flat_map(|edge| edge.vertices().cloned())
        .collect();
    for shell in &topology.shells {
        vertices.extend(shell.free_vertices().cloned());
    }
    for loop_ in &topology.loops {
        vertices.extend(loop_.vertices().cloned());
    }
    topology
        .vertices
        .retain(|vertex| vertices.contains(&vertex.id));
    let points: BTreeSet<_> = topology
        .vertices
        .iter()
        .map(|vertex| vertex.point.clone())
        .collect();
    topology.points.retain(|point| points.contains(&point.id));
    let mut surfaces: BTreeSet<_> = topology
        .faces
        .iter()
        .map(|face| face.surface.clone())
        .collect();
    let mut curves: BTreeSet<_> = topology
        .edges
        .iter()
        .filter_map(|edge| edge.curve().cloned())
        .chain(
            topology
                .coedges
                .iter()
                .filter_map(|coedge| coedge.use_curve.as_ref().map(|use_| use_.curve.clone())),
        )
        .collect();
    let mut pcurves: BTreeSet<_> = topology
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter().map(|use_| use_.pcurve.clone()))
        .chain(
            topology
                .loops
                .iter()
                .flat_map(|loop_| loop_.vertex_pcurves().map(|use_| use_.pcurve.clone())),
        )
        .collect();
    let mut procedural_surfaces = BTreeSet::new();
    let mut procedural_curves = BTreeSet::new();
    let all_surfaces: std::collections::BTreeMap<&str, cadmpeg_ir::ids::SurfaceId> = topology
        .surfaces
        .iter()
        .map(|surface| (surface.id.as_str(), surface.id.clone()))
        .collect();
    let all_curves: std::collections::BTreeMap<&str, cadmpeg_ir::ids::CurveId> = topology
        .curves
        .iter()
        .map(|curve| (curve.id.as_str(), curve.id.clone()))
        .collect();
    let all_pcurves: std::collections::BTreeMap<&str, cadmpeg_ir::ids::PcurveId> = topology
        .pcurves
        .iter()
        .map(|pcurve| (pcurve.id.as_str(), pcurve.id.clone()))
        .collect();
    let mut visited_surfaces = BTreeSet::new();
    let mut visited_curves = BTreeSet::new();
    let mut visited_proc_surfaces = BTreeSet::new();
    let mut visited_proc_curves = BTreeSet::new();
    let mut grew = true;
    while grew {
        grew = false;
        for surface in &topology.procedural_surfaces {
            if topology
                .procedural_surface_owner(&surface.id)
                .is_some_and(|owner| surfaces.contains(owner))
                && procedural_surfaces.insert(surface.id.clone())
            {
                grew = true;
            }
        }
        for curve in &topology.procedural_curves {
            if topology
                .procedural_curve_owner(&curve.id)
                .is_some_and(|owner| curves.contains(owner))
                && procedural_curves.insert(curve.id.clone())
            {
                grew = true;
            }
        }
        let mut pending = Vec::new();
        for surface in &topology.surfaces {
            if surfaces.contains(&surface.id) && visited_surfaces.insert(surface.id.clone()) {
                pending.push(
                    cadmpeg_core::serde_erase::to_json_value(surface)
                        .map_err(CodecError::malformed)?,
                );
            }
        }
        for curve in &topology.curves {
            if curves.contains(&curve.id) && visited_curves.insert(curve.id.clone()) {
                pending.push(
                    cadmpeg_core::serde_erase::to_json_value(curve)
                        .map_err(CodecError::malformed)?,
                );
            }
        }
        for surface in &topology.procedural_surfaces {
            if procedural_surfaces.contains(&surface.id)
                && visited_proc_surfaces.insert(surface.id.clone())
            {
                pending.push(
                    cadmpeg_core::serde_erase::to_json_value(surface)
                        .map_err(CodecError::malformed)?,
                );
            }
        }
        for curve in &topology.procedural_curves {
            if procedural_curves.contains(&curve.id) && visited_proc_curves.insert(curve.id.clone())
            {
                pending.push(
                    cadmpeg_core::serde_erase::to_json_value(curve)
                        .map_err(CodecError::malformed)?,
                );
            }
        }
        for value in pending {
            let mut found = Vec::new();
            collect_strings(&value, &mut found);
            for text in found {
                if let Some(id) = all_surfaces.get(text) {
                    if surfaces.insert(id.clone()) {
                        grew = true;
                    }
                }
                if let Some(id) = all_curves.get(text) {
                    if curves.insert(id.clone()) {
                        grew = true;
                    }
                }
                if let Some(id) = all_pcurves.get(text) {
                    if pcurves.insert(id.clone()) {
                        grew = true;
                    }
                }
            }
        }
    }
    topology
        .surfaces
        .retain(|surface| surfaces.contains(&surface.id));
    topology.curves.retain(|curve| curves.contains(&curve.id));
    topology
        .pcurves
        .retain(|pcurve| pcurves.contains(&pcurve.id));
    let subds: BTreeSet<_> = topology
        .shells
        .iter()
        .flat_map(|shell| shell.subds().cloned())
        .collect();
    topology.subds.retain(|subd| subds.contains(&subd.id));
    topology
        .procedural_surfaces
        .retain(|surface| procedural_surfaces.contains(&surface.id));
    topology
        .procedural_curves
        .retain(|curve| procedural_curves.contains(&curve.id));
    Ok(())
}

fn refuse(message: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(message.into())
}
