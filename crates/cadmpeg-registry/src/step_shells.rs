// SPDX-License-Identifier: Apache-2.0
//! The STEP writer with the measured roles of the shells of solid regions.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_codec_step::{RegionShells, ShellRoles, StepCodec, StepWriteOptions};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDemand, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, EditSupport, EncodeInput, EncoderBackend, ExportBody,
};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::FormatId;
use cadmpeg_ir::ids::{BodyId, RegionId, ShellId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::schema::rewrite::typed::RewriteIdentities;
use cadmpeg_ir::topology::shell_volume::{
    bbox_encloses, largest_triangle_center, point_containment, ShellContainment,
};
use cadmpeg_ir::topology::{Body, BodyKind, LoopBoundary, Region};
use cadmpeg_ir::CadIr;

type FastMap<K, V> = HashMap<K, V, FastBuildHasher>;
type FastSet<T> = HashSet<T, FastBuildHasher>;
use cadmpeg_measure::reason::UnavailableReason;
use cadmpeg_measure::report::BodyMeasures;
use cadmpeg_measure::value::{Quantity, Reading};
use cadmpeg_measure::{
    state_document, MeasureError, MeasureInput, MeasureOptions, Measurer, Selection, WorkProfile,
};
use cadmpeg_tessellate::{Options as TessellateOptions, Tessellator};

pub(crate) struct StepWriter;

impl EncoderBackend for StepWriter {
    const FORMAT: FormatId = <StepCodec as EncoderBackend>::FORMAT;
    const NAME: &'static str = StepCodec::NAME;
    const DEMAND: DecodeDemand = StepCodec::DEMAND;
    const REUSES_SOURCE: bool = StepCodec::REUSES_SOURCE;
    const EDIT_SUPPORT: EditSupport = StepCodec::EDIT_SUPPORT;
    const USES_SPOOL: bool = StepCodec::USES_SPOOL;
    const COMPARES_UNEDITED: bool = StepCodec::COMPARES_UNEDITED;
    const APPLIES_DEACTIVATION: bool = StepCodec::APPLIES_DEACTIVATION;
    const DEFINITION_PER_FILE: bool = StepCodec::DEFINITION_PER_FILE;
    type Target = <StepCodec as EncoderBackend>::Target;
    const TARGET: Self::Target = StepCodec::TARGET;

    fn plan_resolved(
        &self,
        ctx: &DecodeContext<'_>,
        token: NativeToken,
        input: EncodeInput<'_>,
        target: ResolvedWrite<'_>,
    ) -> Result<ExportBody, CodecError> {
        StepCodec {
            options: StepWriteOptions {
                region_shells: region_shells(input.ir()),
                ..StepWriteOptions::default()
            },
        }
        .plan_resolved(ctx, token, input, target)
    }
}

fn region_shells(ir: &CadIr) -> Vec<RegionShells> {
    let several: Vec<&Region> = ir
        .geometry
        .regions
        .iter()
        .filter(|region| region.stated_shells().nth(1).is_some())
        .collect();
    if several.is_empty() {
        return Vec::new();
    }
    let solid_bodies: BTreeSet<&BodyId> = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect();
    let children = ir.geometry.child_lists();
    let regions: Vec<(&Region, &[ShellId])> = several
        .into_iter()
        .filter(|region| solid_bodies.contains(&region.body))
        .filter_map(|region| Some((region, children.complete_shells(region)?)))
        .collect();
    if regions.is_empty() {
        return Vec::new();
    }
    let undecided = |error: &dyn std::fmt::Display| {
        regions
            .iter()
            .map(|(region, _)| RegionShells {
                region: region.id.clone(),
                roles: ShellRoles::Undecided(format!("the shells were not measured: {error}")),
            })
            .collect()
    };
    let arena = DecodeArena::new();
    let ctx = match DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0) {
        Ok(ctx) => ctx,
        Err(error) => return undecided(&error),
    };
    let measured = measure_shells(ir, &ctx, regions.iter().flat_map(|(_, shells)| *shells));
    let mut meshes = ShellMeshes::new(ir, &ctx);
    let results: Vec<_> = regions
        .iter()
        .map(|(region, shells)| {
            let roles = match &measured {
                Ok(measured) => roles(shells, measured, &mut meshes),
                Err(error) => Err(format!("the shells were not measured: {error}")),
            };
            RegionShells {
                region: region.id.clone(),
                roles: roles.unwrap_or_else(ShellRoles::Undecided),
            }
        })
        .collect();
    drop(meshes);
    match ctx.finish_session() {
        Ok(()) => results,
        Err(error) => undecided(&error),
    }
}

const CHORD_RATIO: f64 = 1e-2;

type ShellMesh = (Vec<[Point3; 3]>, Point3);

struct ShellMeshes<'a, 'ir> {
    ir: &'ir CadIr,
    admission: EvaluationAdmission<'a, 'a>,
    cache: BTreeMap<ShellId, Option<ShellMesh>>,
}

impl<'a, 'ir> ShellMeshes<'a, 'ir> {
    fn new(ir: &'ir CadIr, ctx: &'a DecodeContext<'a>) -> Self {
        Self {
            ir,
            admission: EvaluationAdmission::Write(ctx),
            cache: BTreeMap::new(),
        }
    }

    fn get(
        &mut self,
        id: &ShellId,
        bounds: Option<(Point3, Point3)>,
    ) -> Result<Option<&ShellMesh>, String> {
        if !self.cache.contains_key(id) {
            let built = self.build(id, bounds)?;
            self.cache.insert(id.clone(), built);
        }
        Ok(self.cache.get(id).and_then(Option::as_ref))
    }

    fn build(
        &mut self,
        id: &ShellId,
        bounds: Option<(Point3, Point3)>,
    ) -> Result<Option<ShellMesh>, String> {
        let Some((min, max)) = bounds else {
            return Ok(None);
        };
        let (dx, dy, dz) = (max.x - min.x, max.y - min.y, max.z - min.z);
        let diag = (dx * dx + dy * dy + dz * dz).sqrt();
        if !diag.is_finite() || diag <= 0.0 {
            return Ok(None);
        }
        let faces: Vec<_> = self
            .ir
            .geometry
            .faces
            .iter()
            .filter(|face| &face.shell == id)
            .map(|face| &face.id)
            .collect();
        if faces.is_empty() {
            return Ok(None);
        }
        let mut tessellator = Tessellator::new(
            self.ir,
            TessellateOptions {
                chord: diag * CHORD_RATIO,
                ..TessellateOptions::default()
            },
        )
        .within(self.admission);
        let mut triangles = Vec::new();
        for meshed in tessellator.faces(&faces) {
            let mesh = match meshed {
                Ok(mesh) => mesh,
                Err(refusal) if refusal.is_resource_limit() => {
                    return Err(refusal.reason().to_owned());
                }
                Err(_) => return Ok(None),
            };
            for [a, b, c] in mesh.triangles {
                let (pa, pb, pc) = (mesh.positions[a], mesh.positions[b], mesh.positions[c]);
                let tri = if mesh.sense_reversed {
                    [pa, pc, pb]
                } else {
                    [pa, pb, pc]
                };
                triangles.push(tri);
            }
        }
        let Some(center) = largest_triangle_center(triangles.iter().copied()) else {
            return Ok(None);
        };
        Ok(Some((triangles, center)))
    }

    fn encloses(
        &mut self,
        outer_id: &ShellId,
        outer: &MeasuredShell,
        inner_id: &ShellId,
        inner: &MeasuredShell,
    ) -> Result<ShellContainment, String> {
        let Some(point) = self
            .get(inner_id, Some((inner.min, inner.max)))?
            .map(|mesh| mesh.1)
        else {
            return Ok(ShellContainment::Undetermined);
        };
        let Some(triangles) = self
            .get(outer_id, Some((outer.min, outer.max)))?
            .map(|mesh| &mesh.0)
        else {
            return Ok(ShellContainment::Undetermined);
        };
        Ok(point_containment(triangles.iter().copied(), point))
    }
}

#[derive(Debug, Clone)]
struct UncertainShell {
    reason: String,
    bounds: Option<[Point3; 2]>,
}

impl From<String> for UncertainShell {
    fn from(reason: String) -> Self {
        Self {
            reason,
            bounds: None,
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct MeasuredShell {
    positive: bool,
    min: Point3,
    max: Point3,
}

impl MeasuredShell {
    fn of(row: &BodyMeasures) -> Result<Self, UncertainShell> {
        let (volume, error) = match row.volume() {
            Some(Quantity::Measured(volume)) => (
                volume.value().value.get(),
                volume.numeric_error().get() + volume.model_uncertainty().get(),
            ),
            Some(Quantity::Unavailable(volume))
                if volume.reason() == UnavailableReason::VolumeOrientationConflict
                    && *row.orientation().consistent() == Some(true) =>
            {
                volume
                    .candidates()
                    .iter()
                    .find(|candidate| candidate.reading() == Reading::FaceSense)
                    .map(|candidate| {
                        (
                            candidate.value().value.get(),
                            candidate.numeric_error().get() + candidate.model_uncertainty().get(),
                        )
                    })
                    .ok_or_else(|| volume.message().to_owned())?
            }
            Some(Quantity::Unavailable(volume)) => {
                let bounds = match row.bbox() {
                    Quantity::Measured(bbox)
                        if volume.reason() == UnavailableReason::AggregateMemberUnavailable =>
                    {
                        Some([bbox.value().min.get(), bbox.value().max.get()])
                    }
                    _ => None,
                };
                return Err(UncertainShell {
                    reason: volume.message().to_owned(),
                    bounds,
                });
            }
            None => return Err("it has no face".to_owned().into()),
        };
        if volume.abs() <= error {
            return Err(format!("its volume {volume} mm³ is within its error {error} mm³").into());
        }
        let bbox = match row.bbox() {
            Quantity::Measured(bbox) => bbox.value(),
            Quantity::Unavailable(bbox) => return Err(bbox.message().to_owned().into()),
        };
        Ok(Self {
            positive: volume > 0.0,
            min: bbox.min.get(),
            max: bbox.max.get(),
        })
    }

    fn contains(&self, other: &Self) -> bool {
        bbox_encloses(
            [other.min.into(), other.max.into()],
            [self.min.into(), self.max.into()],
            0.0,
        )
    }

    fn box_volume(&self) -> f64 {
        (self.max.x - self.min.x) * (self.max.y - self.min.y) * (self.max.z - self.min.z)
    }
}

fn extract_shell_subset<'ir>(
    ctx: &DecodeContext<'_>,
    geom: &'ir Topology,
    target_shells: &FastSet<&'ir str>,
) -> Result<Topology, CodecError> {
    if target_shells.len() == geom.shells.len() {
        let mut records = geom.clone();
        records.bodies.clear();
        records.regions.clear();
        return Ok(records);
    }
    // `coedge.radial_next` is not traversed because `cadmpeg-measure` does not read it.
    let mut keep_shells: FastSet<&'ir str> = FastSet::default();
    let mut keep_faces: FastSet<&'ir str> = FastSet::default();
    let mut keep_loops: FastSet<&'ir str> = FastSet::default();
    let mut keep_coedges: FastSet<&'ir str> = FastSet::default();
    let mut keep_edges: FastSet<&'ir str> = FastSet::default();
    let mut keep_vertices: FastSet<&'ir str> = FastSet::default();
    let mut keep_points: FastSet<&'ir str> = FastSet::default();
    let mut keep_surfaces: FastSet<&'ir str> = FastSet::default();
    let mut keep_curves: FastSet<&'ir str> = FastSet::default();
    let mut keep_pcurves: FastSet<&'ir str> = FastSet::default();
    let mut keep_subds: FastSet<&'ir str> = FastSet::default();
    let mut keep_proc_surfaces: FastSet<&'ir str> = FastSet::default();
    let mut keep_proc_curves: FastSet<&'ir str> = FastSet::default();

    let loop_map: FastMap<&'ir str, &_> = geom.loops.iter().map(|l| (l.id.as_str(), l)).collect();
    let coedge_map: FastMap<&'ir str, &_> =
        geom.coedges.iter().map(|c| (c.id.as_str(), c)).collect();
    let edge_map: FastMap<&'ir str, &_> = geom.edges.iter().map(|e| (e.id.as_str(), e)).collect();
    let vertex_map: FastMap<&'ir str, &_> =
        geom.vertices.iter().map(|v| (v.id.as_str(), v)).collect();
    let point_map: FastMap<&'ir str, &_> = geom.points.iter().map(|p| (p.id.as_str(), p)).collect();
    let surface_map: FastMap<&'ir str, &_> =
        geom.surfaces.iter().map(|s| (s.id.as_str(), s)).collect();
    let curve_map: FastMap<&'ir str, &_> = geom.curves.iter().map(|c| (c.id.as_str(), c)).collect();
    let pcurve_map: FastMap<&'ir str, &_> =
        geom.pcurves.iter().map(|p| (p.id.as_str(), p)).collect();
    let proc_surf_map: FastMap<&'ir str, &_> = geom
        .procedural_surfaces
        .iter()
        .map(|s| (s.id.as_str(), s))
        .collect();
    let proc_curve_map: FastMap<&'ir str, &_> = geom
        .procedural_curves
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    let surface_owners = geom.procedural_surface_owners();
    let mut proc_by_surface: FastMap<&'ir str, Vec<&'ir str>> = FastMap::default();
    for ps in &geom.procedural_surfaces {
        if let Some(owner) = surface_owners.get(ps.id.as_str()) {
            proc_by_surface
                .entry(owner.as_str())
                .or_default()
                .push(ps.id.as_str());
        }
    }
    let curve_owners = geom.procedural_curve_owners();
    let mut proc_by_curve: FastMap<&'ir str, Vec<&'ir str>> = FastMap::default();
    for pc in &geom.procedural_curves {
        if let Some(owner) = curve_owners.get(pc.id.as_str()) {
            proc_by_curve
                .entry(owner.as_str())
                .or_default()
                .push(pc.id.as_str());
        }
    }

    let mut pending_surfaces: Vec<&'ir str> = Vec::new();
    let mut pending_curves: Vec<&'ir str> = Vec::new();
    let mut pending_pcurves: Vec<&'ir str> = Vec::new();
    let mut pending_proc_surfaces: Vec<&'ir str> = Vec::new();
    let mut pending_proc_curves: Vec<&'ir str> = Vec::new();

    for shell in &geom.shells {
        if !target_shells.contains(shell.id.as_str()) {
            continue;
        }
        keep_shells.insert(shell.id.as_str());
        for vid in shell.free_vertices() {
            if let Some((&k, v)) = vertex_map.get_key_value(vid.as_str()) {
                if keep_vertices.insert(k) {
                    if let Some((&pid, _)) = point_map.get_key_value(v.point.as_str()) {
                        keep_points.insert(pid);
                    }
                }
            }
        }
        for eid in shell.wire_edges() {
            if let Some((&k, edge)) = edge_map.get_key_value(eid.as_str()) {
                if keep_edges.insert(k) {
                    if let Some(ends) = &edge.ends {
                        for vid in [ends.start.as_str(), ends.end.as_str()] {
                            if let Some((&vk, v)) = vertex_map.get_key_value(vid) {
                                if keep_vertices.insert(vk) {
                                    if let Some((&pid, _)) =
                                        point_map.get_key_value(v.point.as_str())
                                    {
                                        keep_points.insert(pid);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(cid) = edge.curve() {
                        if let Some((&ck, _)) = curve_map.get_key_value(cid.as_str()) {
                            pending_curves.push(ck);
                        }
                    }
                }
            }
        }
        for subd in shell.subds() {
            keep_subds.insert(subd.as_str());
        }
    }

    for face in &geom.faces {
        if !keep_shells.contains(face.shell.as_str()) {
            continue;
        }
        keep_faces.insert(face.id.as_str());
        if let Some((&sid, _)) = surface_map.get_key_value(face.surface.as_str()) {
            pending_surfaces.push(sid);
        }
        for loop_id in face.loops.stated() {
            if let Some((&lid, lp)) = loop_map.get_key_value(loop_id.as_str()) {
                if !keep_loops.insert(lid) {
                    continue;
                }
                match &lp.boundary {
                    LoopBoundary::Vertex { vertex, pcurves } => {
                        if let Some((&vk, v)) = vertex_map.get_key_value(vertex.as_str()) {
                            if keep_vertices.insert(vk) {
                                if let Some((&pid, _)) = point_map.get_key_value(v.point.as_str()) {
                                    keep_points.insert(pid);
                                }
                            }
                        }
                        for p in pcurves {
                            if let Some((&pid, _)) = pcurve_map.get_key_value(p.pcurve.as_str()) {
                                pending_pcurves.push(pid);
                            }
                        }
                    }
                    LoopBoundary::Ring(_) => {
                        for coedge_id in lp.coedges() {
                            if let Some((&cid, coedge)) =
                                coedge_map.get_key_value(coedge_id.as_str())
                            {
                                if !keep_coedges.insert(cid) {
                                    continue;
                                }
                                for p in &coedge.pcurves {
                                    if let Some((&pid, _)) =
                                        pcurve_map.get_key_value(p.pcurve.as_str())
                                    {
                                        pending_pcurves.push(pid);
                                    }
                                }
                                if let Some(use_curve) = &coedge.use_curve {
                                    if let Some((&k, _)) =
                                        curve_map.get_key_value(use_curve.curve.as_str())
                                    {
                                        pending_curves.push(k);
                                    }
                                }
                                if let Some((&ek, edge)) =
                                    edge_map.get_key_value(coedge.edge.as_str())
                                {
                                    if keep_edges.insert(ek) {
                                        if let Some(ends) = &edge.ends {
                                            for vid in [ends.start.as_str(), ends.end.as_str()] {
                                                if let Some((&vk, v)) =
                                                    vertex_map.get_key_value(vid)
                                                {
                                                    if keep_vertices.insert(vk) {
                                                        if let Some((&pid, _)) = point_map
                                                            .get_key_value(v.point.as_str())
                                                        {
                                                            keep_points.insert(pid);
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                        if let Some(cid) = edge.curve() {
                                            if let Some((&ck, _)) =
                                                curve_map.get_key_value(cid.as_str())
                                            {
                                                pending_curves.push(ck);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    let mut discovered: Vec<&'ir str> = Vec::new();
    while !pending_surfaces.is_empty()
        || !pending_curves.is_empty()
        || !pending_pcurves.is_empty()
        || !pending_proc_surfaces.is_empty()
        || !pending_proc_curves.is_empty()
    {
        let mut queue_ref = |target: &str| {
            if let Some((&k, _)) = surface_map.get_key_value(target) {
                discovered.push(k);
            } else if let Some((&k, _)) = curve_map.get_key_value(target) {
                discovered.push(k);
            } else if let Some((&k, _)) = pcurve_map.get_key_value(target) {
                discovered.push(k);
            } else if let Some((&k, _)) = proc_surf_map.get_key_value(target) {
                discovered.push(k);
            } else if let Some((&k, _)) = proc_curve_map.get_key_value(target) {
                discovered.push(k);
            } else if let Some((&k, _)) = point_map.get_key_value(target) {
                keep_points.insert(k);
            } else if let Some((&k, v)) = vertex_map.get_key_value(target) {
                if keep_vertices.insert(k) {
                    if let Some((&pid, _)) = point_map.get_key_value(v.point.as_str()) {
                        keep_points.insert(pid);
                    }
                }
            } else if let Some((&k, e)) = edge_map.get_key_value(target) {
                if keep_edges.insert(k) {
                    if let Some(ends) = &e.ends {
                        for vid in [ends.start.as_str(), ends.end.as_str()] {
                            if let Some((&vk, v)) = vertex_map.get_key_value(vid) {
                                if keep_vertices.insert(vk) {
                                    if let Some((&pid, _)) =
                                        point_map.get_key_value(v.point.as_str())
                                    {
                                        keep_points.insert(pid);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(cid) = e.curve() {
                        if let Some((&ck, _)) = curve_map.get_key_value(cid.as_str()) {
                            discovered.push(ck);
                        }
                    }
                }
            }
        };
        while let Some(sid) = pending_surfaces.pop() {
            if !keep_surfaces.insert(sid) {
                continue;
            }
            if let Some(procs) = proc_by_surface.get(sid) {
                pending_proc_surfaces.extend(procs.iter().copied());
            }
            if let Some(surface) = surface_map.get(sid) {
                surface.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(cid) = pending_curves.pop() {
            if !keep_curves.insert(cid) {
                continue;
            }
            if let Some(procs) = proc_by_curve.get(cid) {
                pending_proc_curves.extend(procs.iter().copied());
            }
            if let Some(curve) = curve_map.get(cid) {
                curve.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(pid) = pending_pcurves.pop() {
            if !keep_pcurves.insert(pid) {
                continue;
            }
            if let Some(pcurve) = pcurve_map.get(pid) {
                pcurve.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(psid) = pending_proc_surfaces.pop() {
            if !keep_proc_surfaces.insert(psid) {
                continue;
            }
            if let Some(ps) = proc_surf_map.get(psid) {
                ps.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        while let Some(pcid) = pending_proc_curves.pop() {
            if !keep_proc_curves.insert(pcid) {
                continue;
            }
            if let Some(pc) = proc_curve_map.get(pcid) {
                pc.visit_identity_references(ctx, &mut |id| {
                    queue_ref(id);
                    Ok(())
                })?;
            }
        }
        for key in discovered.drain(..) {
            if surface_map.contains_key(key) {
                pending_surfaces.push(key);
            } else if curve_map.contains_key(key) {
                pending_curves.push(key);
            } else if pcurve_map.contains_key(key) {
                pending_pcurves.push(key);
            } else if proc_surf_map.contains_key(key) {
                pending_proc_surfaces.push(key);
            } else if proc_curve_map.contains_key(key) {
                pending_proc_curves.push(key);
            }
        }
    }

    Ok(Topology {
        bodies: Vec::new(),
        regions: Vec::new(),
        shells: geom
            .shells
            .iter()
            .filter(|s| keep_shells.contains(s.id.as_str()))
            .cloned()
            .collect(),
        faces: geom
            .faces
            .iter()
            .filter(|f| keep_faces.contains(f.id.as_str()))
            .cloned()
            .collect(),
        loops: geom
            .loops
            .iter()
            .filter(|l| keep_loops.contains(l.id.as_str()))
            .cloned()
            .collect(),
        coedges: geom
            .coedges
            .iter()
            .filter(|c| keep_coedges.contains(c.id.as_str()))
            .cloned()
            .collect(),
        edges: geom
            .edges
            .iter()
            .filter(|e| keep_edges.contains(e.id.as_str()))
            .cloned()
            .collect(),
        vertices: geom
            .vertices
            .iter()
            .filter(|v| keep_vertices.contains(v.id.as_str()))
            .cloned()
            .collect(),
        points: geom
            .points
            .iter()
            .filter(|p| keep_points.contains(p.id.as_str()))
            .cloned()
            .collect(),
        surfaces: geom
            .surfaces
            .iter()
            .filter(|s| keep_surfaces.contains(s.id.as_str()))
            .cloned()
            .collect(),
        curves: geom
            .curves
            .iter()
            .filter(|c| keep_curves.contains(c.id.as_str()))
            .cloned()
            .collect(),
        subds: geom
            .subds
            .iter()
            .filter(|s| keep_subds.contains(s.id.as_str()))
            .cloned()
            .collect(),
        pcurves: geom
            .pcurves
            .iter()
            .filter(|p| keep_pcurves.contains(p.id.as_str()))
            .cloned()
            .collect(),
        procedural_surfaces: geom
            .procedural_surfaces
            .iter()
            .filter(|s| keep_proc_surfaces.contains(s.id.as_str()))
            .cloned()
            .collect(),
        procedural_curves: geom
            .procedural_curves
            .iter()
            .filter(|c| keep_proc_curves.contains(c.id.as_str()))
            .cloned()
            .collect(),
    })
}

fn measure_shells<'ir>(
    ir: &CadIr,
    ctx: &DecodeContext<'_>,
    shells: impl Iterator<Item = &'ir ShellId>,
) -> Result<BTreeMap<&'ir ShellId, Result<MeasuredShell, UncertainShell>>, MeasureError> {
    let shell_list: Vec<&'ir ShellId> = shells.collect();
    let target_shells: FastSet<&'ir str> = shell_list.iter().map(|s| s.as_str()).collect();
    let mut records = extract_shell_subset(ctx, &ir.geometry, &target_shells)?;
    let mut owners = BTreeMap::new();
    for (index, shell) in shell_list.into_iter().enumerate() {
        let body = BodyId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-roles", "body"),
            index,
        );
        let region = RegionId::compose(
            &cadmpeg_ir::identity_namespace!("cadir", "shell-roles", "region"),
            index,
        );
        records.regions.push(Region::new(
            region.clone(),
            body.clone(),
            vec![shell.clone()],
        ));
        records
            .bodies
            .push(Body::new(body.clone(), BodyKind::Solid));
        owners.insert(shell, (body, region));
    }
    for shell in &mut records.shells {
        if let Some((_, region)) = owners.get(&shell.id) {
            shell.region = region.clone();
        }
    }
    let document = state_document(ir, records);
    let input = MeasureInput {
        ir: &document,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let measurer = Measurer::new(input, options);
    let report = measurer.measure_shell_roles(ctx, &Selection::default())?;
    let rows: BTreeMap<&str, &BodyMeasures> = report
        .bodies()
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    let mut results: BTreeMap<&'ir ShellId, Result<MeasuredShell, UncertainShell>> = owners
        .iter()
        .filter_map(|(&shell, (body, _))| {
            Some((shell, MeasuredShell::of(rows.get(body.as_str())?)))
        })
        .collect();
    let uncertain_bodies: Vec<BodyId> = owners
        .iter()
        .filter(|(&shell, _)| matches!(results.get(shell), Some(Err(_))))
        .map(|(_, (body, _))| body.clone())
        .collect();
    if !uncertain_bodies.is_empty() {
        let fallback = measurer.measure(
            ctx,
            &Selection {
                bodies: uncertain_bodies,
                ..Selection::default()
            },
        )?;
        let fallback_rows: BTreeMap<&str, &BodyMeasures> = fallback
            .bodies()
            .iter()
            .map(|row| (row.body().as_str(), row))
            .collect();
        for (&shell, (body, _)) in &owners {
            if matches!(results.get(shell), Some(Err(_))) {
                if let Some(row) = fallback_rows.get(body.as_str()) {
                    results.insert(shell, MeasuredShell::of(row));
                }
            }
        }
    }
    Ok(results)
}

fn roles(
    shells: &[ShellId],
    measured: &BTreeMap<&ShellId, Result<MeasuredShell, UncertainShell>>,
    meshes: &mut ShellMeshes<'_, '_>,
) -> Result<ShellRoles, String> {
    if let Some(solid) = around_every_void(shells, measured) {
        return Ok(ShellRoles::Solids(vec![solid]));
    }
    let mut outer = Vec::new();
    let mut voids = Vec::new();
    for id in shells {
        match measured.get(id) {
            Some(Ok(shell)) if shell.positive => outer.push((shell, vec![id.clone()])),
            Some(Ok(shell)) => voids.push((id, shell)),
            Some(Err(uncertain)) => {
                return Err(format!(
                    "shell {id} has no certain sign: {}",
                    uncertain.reason
                ))
            }
            None => return Err(format!("shell {id} was not measured")),
        }
    }
    if outer.is_empty() {
        return Err("no shell has a positive volume".to_owned());
    }
    if let Some((inner, around)) = unseparated(&outer, &voids, meshes)? {
        return Err(format!(
            "shell {inner} of positive volume lies in the box of shell {around} of positive volume, and no cavity shell separates them"
        ));
    }
    let mut assumed = Vec::new();
    for (id, void) in voids {
        let mut containers = Vec::new();
        for (shell, solid) in &mut outer {
            if shell.contains(void)
                && meshes.encloses(&solid[0], shell, id, void)? != ShellContainment::Outside
            {
                containers.push((*shell, solid));
            }
        }
        containers.sort_by(|(a, _), (b, _)| a.box_volume().total_cmp(&b.box_volume()));
        let container_count = containers.len();
        match containers.as_mut_slice() {
            [] => {
                return Err(format!(
                    "no shell of positive volume contains the cavity shell {id}"
                ))
            }
            [(first, _), (second, _), ..] if first.box_volume() >= second.box_volume() => {
                return Err(format!(
                    "two shells of positive volume with equal boxes contain the cavity shell {id}"
                ))
            }
            [(_, solid), others @ ..] => {
                if !others.is_empty() {
                    assumed.push(format!(
                        "cavity shell {id} is enclosed by {container_count} shells of positive volume (or containment could not exclude them) and was given to the smallest",
                    ));
                }
                solid.push(id.clone());
            }
        }
    }
    let solids = outer.into_iter().map(|(_, solid)| solid).collect();
    Ok(if assumed.is_empty() {
        ShellRoles::Solids(solids)
    } else {
        ShellRoles::AssumedVoids {
            solids,
            reason: assumed.join("; "),
        }
    })
}

fn around_every_void(
    shells: &[ShellId],
    measured: &BTreeMap<&ShellId, Result<MeasuredShell, UncertainShell>>,
) -> Option<Vec<ShellId>> {
    let mut around = None;
    let mut voids = Vec::new();
    for id in shells {
        match measured.get(id)? {
            Ok(shell) if shell.positive => return None,
            Ok(shell) => voids.push((id, shell)),
            Err(uncertain) => {
                let [min, max] = uncertain.bounds?;
                let shell = MeasuredShell {
                    positive: true,
                    min,
                    max,
                };
                if around.replace((id, shell)).is_some() {
                    return None;
                }
            }
        }
    }
    let (id, shell) = around?;
    (!voids.is_empty() && voids.iter().all(|(_, void)| shell.contains(void))).then(|| {
        std::iter::once(id)
            .chain(voids.into_iter().map(|(void, _)| void))
            .cloned()
            .collect()
    })
}

fn unseparated<'a>(
    outer: &'a [(&MeasuredShell, Vec<ShellId>)],
    voids: &[(&ShellId, &MeasuredShell)],
    meshes: &mut ShellMeshes<'_, '_>,
) -> Result<Option<(&'a ShellId, &'a ShellId)>, String> {
    for (index, (inner, inner_ids)) in outer.iter().enumerate() {
        let Some(inner_id) = inner_ids.first() else {
            return Ok(None);
        };
        for (other, (shell, around_ids)) in outer.iter().enumerate() {
            if other == index || !shell.contains(inner) {
                continue;
            }
            let Some(around_id) = around_ids.first() else {
                return Ok(None);
            };
            if meshes.encloses(around_id, shell, inner_id, inner)? == ShellContainment::Outside {
                continue;
            }
            let mut separated = false;
            for (void_id, void) in voids {
                if shell.contains(void)
                    && void.contains(inner)
                    && meshes.encloses(around_id, shell, void_id, void)?
                        != ShellContainment::Outside
                    && meshes.encloses(void_id, void, inner_id, inner)? != ShellContainment::Outside
                {
                    separated = true;
                    break;
                }
            }
            if !separated {
                return Ok(Some((inner_id, around_id)));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
