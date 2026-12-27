// SPDX-License-Identifier: Apache-2.0
//! Parse and transfer independent shape properties in a bounded window.

use cadmpeg_brep::topology_transfer::TopologyOccurrence;
use cadmpeg_brep::{transfer_curves, transfer_surfaces, BrepPayloadRef};
use cadmpeg_core::decode::{DecodeArena, DecodeContext};
use cadmpeg_core::parallelism::{parallelism, stream, Window};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::{CadIr, Topology};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::Tessellation;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};

use super::topology_transfer;
use super::{
    EntryRecord, PayloadJob, PayloadJobs, PropertyRecord, ShapePayloadMeta, ShapePayloadRecord,
};

pub(crate) fn costs_one_shape(error: &CodecError) -> bool {
    matches!(
        error,
        CodecError::Malformed(_) | CodecError::Truncated { .. } | CodecError::NotImplemented(_)
    )
}

pub(crate) fn shape_given_up(
    record: String,
    property: &PropertyRecord,
    error: &CodecError,
) -> Result<LossNote, CodecError> {
    let record = Identity::new(record).map_err(CodecError::malformed)?;
    Ok(
        GivenUpRecord::new(record, Cause::Unreadable.of(error), error)
            .costing(format_args!("property {} states no shape", property.id))
            .loss(),
    )
}

struct Transferred {
    tables: Topology,
    located: Topology,
    tessellations: Vec<Tessellation>,
    occurrences: Vec<TopologyOccurrence>,
    losses: Vec<LossNote>,
}

fn transfer(
    ctx: &DecodeContext<'_>,
    payload: &ShapePayloadRecord,
    owner: &str,
    selection: bool,
) -> Result<Transferred, CodecError> {
    let profile = topology_transfer::freecad_profile();
    let payload_ref = BrepPayloadRef {
        id: &payload.id,
        property: &payload.property,
        payload: &payload.payload,
    };
    let mut curves = transfer_curves(ctx, payload_ref, owner, &profile)?;
    let surfaces = transfer_surfaces(ctx, payload_ref, owner, &profile, &mut curves)?;
    let mut ir = CadIr::empty();
    ir.geometry.curves = curves.curves;
    ir.geometry
        .add_procedural_curves(curves.procedural)?
        .map_err(CodecError::malformed)?;
    ir.geometry.surfaces = surfaces.surfaces;
    ir.geometry
        .add_procedural_surfaces(surfaces.procedural)?
        .map_err(CodecError::malformed)?;
    let lengths = (
        ir.geometry.curves.len(),
        ir.geometry.surfaces.len(),
        ir.geometry.procedural_curves.len(),
        ir.geometry.procedural_surfaces.len(),
    );
    let mut losses = Vec::new();
    let occurrences = if selection {
        topology_transfer::transfer_selection(ctx, &mut ir, payload, owner, &mut losses)?
    } else {
        topology_transfer::transfer(ctx, &mut ir, payload, owner, &mut losses)?
    };
    let mut tables = Topology::default();
    let mut located = ir.geometry;
    macro_rules! separate {
        ($arena:ident, $len:expr) => {
            tables.$arena = std::mem::take(&mut located.$arena);
            located.$arena = tables.$arena.split_off($len);
        };
    }
    separate!(curves, lengths.0);
    separate!(surfaces, lengths.1);
    separate!(procedural_curves, lengths.2);
    separate!(procedural_surfaces, lengths.3);
    Ok(Transferred {
        tables,
        located,
        tessellations: ir.model.tessellations,
        occurrences,
        losses,
    })
}

pub(crate) fn append_selection(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    payload: &ShapePayloadRecord,
    owner: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<cadmpeg_ir::ids::BodyId>, CodecError> {
    let item = transfer(ctx, payload, owner, true)?;
    let bodies = item
        .located
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    ir.geometry.append(item.tables);
    ir.geometry.append(item.located);
    ir.model.tessellations.extend(item.tessellations);
    losses.extend(item.losses);
    Ok(bodies)
}

pub(crate) struct Read {
    shapes: Vec<ShapePayloadMeta>,
    occurrences: Vec<TopologyOccurrence>,
    losses: Vec<LossNote>,
    tables: Topology,
    located: Topology,
    tessellations: Vec<Tessellation>,
    error: Option<CodecError>,
}

impl Read {
    fn merge(&mut self, mut item: Transferred) {
        macro_rules! append {
            ($part:ident, $($arena:ident),*) => {$(
                self.$part.$arena.append(&mut item.$part.$arena);
            )*};
        }
        append!(
            tables,
            curves,
            surfaces,
            procedural_curves,
            procedural_surfaces
        );
        append!(
            located,
            curves,
            surfaces,
            procedural_curves,
            procedural_surfaces,
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            pcurves
        );
        self.tessellations.append(&mut item.tessellations);
        self.occurrences.append(&mut item.occurrences);
        self.losses.append(&mut item.losses);
    }

    pub(crate) fn install_tables(&mut self, ir: &mut CadIr) -> Result<(), CodecError> {
        if let Some(error) = self.error.take() {
            return Err(error);
        }
        ir.geometry = std::mem::take(&mut self.tables);
        Ok(())
    }

    pub(crate) fn install_topology(
        mut self,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> (Vec<ShapePayloadMeta>, Vec<TopologyOccurrence>) {
        let geometry = &mut ir.geometry;
        macro_rules! append {
            ($($arena:ident),*) => {$(
                if geometry.$arena.is_empty() {
                    geometry.$arena = self.located.$arena;
                } else {
                    geometry.$arena.append(&mut self.located.$arena);
                }
            )*};
        }
        append!(
            curves,
            surfaces,
            procedural_curves,
            procedural_surfaces,
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            pcurves
        );
        ir.model.tessellations.append(&mut self.tessellations);
        losses.append(&mut self.losses);
        (self.shapes, self.occurrences)
    }
}

pub(crate) fn read<'p>(
    ctx: &DecodeContext<'_>,
    properties: &'p [PropertyRecord],
    entries: &[EntryRecord],
    select: impl Fn(&PropertyRecord) -> bool,
) -> Result<(Read, Vec<&'p PropertyRecord>), CodecError> {
    let jobs = PayloadJobs::of(ctx, properties, entries, select);
    let mut output = Read {
        shapes: Vec::with_capacity(jobs.jobs.len()),
        occurrences: Vec::new(),
        losses: Vec::new(),
        tables: Topology::default(),
        located: Topology::default(),
        tessellations: Vec::new(),
        error: None,
    };
    for (property, error) in &jobs.refused {
        let record = crate::native::native_child_id("shape-payload", &property.id, "carrier");
        output.losses.push(shape_given_up(record, property, error)?);
    }
    let workers = parallelism().min(jobs.jobs.len());
    let checkpoint = ctx.checkpoint();
    let run = |worker: &DecodeContext<'_>, job: &PayloadJob<'_, '_>| {
        let payload = job.record(job.parse()?);
        let result = transfer(worker, &payload, &job.property.owner, false);
        Ok::<_, CodecError>((payload.into_meta(), result))
    };
    let mut refused = None;
    stream(
        jobs.jobs.len(),
        workers,
        Window {
            items: workers * 2,
            weight: usize::MAX,
        },
        |index| {
            let arena = DecodeArena::new();
            let worker = checkpoint.resume(&arena);
            let result = run(&worker, &jobs.jobs[index]);
            (result, worker.take_trace())
        },
        |_| 0,
        |index, (result, trace)| {
            let job = &jobs.jobs[index];
            let result = if ctx.accept_trace(&trace) {
                result
            } else {
                drop(result);
                run(ctx, job)
            };
            let failed = match result {
                Ok((meta, Ok(item))) => {
                    output.shapes.push(meta);
                    if output.error.is_none() {
                        output.merge(item);
                    }
                    return true;
                }
                Ok((meta, Err(error))) if !costs_one_shape(&error) => {
                    output.shapes.push(meta);
                    output.error.get_or_insert(error);
                    return true;
                }
                Ok((_, Err(error))) | Err(error) => error,
            };
            let loss = if costs_one_shape(&failed) {
                shape_given_up(job.payload_id(), job.property, &failed)
            } else {
                Err(failed)
            };
            match loss {
                Ok(loss) => {
                    output.losses.push(loss);
                    true
                }
                Err(error) => {
                    refused = Some(error);
                    false
                }
            }
        },
    );
    if let Some(error) = refused.or(jobs.stop) {
        return Err(error);
    }
    Ok((output, jobs.passed))
}
