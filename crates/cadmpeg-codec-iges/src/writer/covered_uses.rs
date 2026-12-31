// SPDX-License-Identifier: Apache-2.0
//! Parameter curve uses that cover part of their curve. An IGES edge use or
//! pole use states no interval: it uses the whole range of the curve it
//! references. The writer gives each such use a copy of its curve over the
//! used interval only, and removes a curve that no reference then names.

use super::placement::{placed_support, placed_transform};
use super::records::TopologyIndex;
use super::{is_analytic_surface, same_range};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeneralForm, PcurveMetadata};
use cadmpeg_ir::geometry::placement::image::UvMap;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{LoopId, PcurveId, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::queries::body_placement::placed_records;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::topology::{Face, Loop, LoopBoundary, LoopRing, PcurveUse, Sense};
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

pub(super) fn visit_pole_use_lists(loop_: &mut Loop, mut visit: impl FnMut(&mut Vec<PcurveUse>)) {
    match &mut loop_.boundary {
        LoopBoundary::Vertex { pcurves, .. } => visit(pcurves),
        LoopBoundary::Ring(ring) => {
            let mut vertex_uses = ring.vertex_uses().to_vec();
            for vertex_use in &mut vertex_uses {
                visit(&mut vertex_use.pcurves);
            }
            if let Ok(replaced) = LoopRing::new(ring.coedges().to_vec(), vertex_uses) {
                *ring = replaced;
            }
        }
    }
}

pub(super) fn over(pcurve: &Pcurve, id: PcurveId, range: FiniteVector<2>) -> Pcurve {
    let covered = match &pcurve.metadata {
        PcurveMetadata::General { form } => {
            let mut covered =
                PcurveGeneralForm::new(form.wrapper_reversed, Some(range), form.fit_tolerance());
            covered.support_surface.clone_from(&form.support_surface);
            covered.uv_offset = form.uv_offset;
            covered
        }
        PcurveMetadata::AsmInline { .. } => {
            PcurveGeneralForm::new(None, Some(range), pcurve.fit_tolerance())
        }
    };
    Pcurve {
        id,
        geometry: pcurve.geometry.clone(),
        metadata: PcurveMetadata::General { form: covered },
    }
}

/// The first id `iges:writer:pcurve#{source}@{use_}{n}` that is neither
/// `stated` nor in `made`, which then holds it.
pub(super) fn copy_id(
    source: &str,
    use_: &str,
    stated: &TopologyRecords<'_>,
    made: &mut BTreeSet<String>,
) -> Option<PcurveId> {
    (0..=usize::MAX)
        .map(|ordinal| crate::ids::writer_id("pcurve", source, format_args!("@{use_}{ordinal}")))
        .find(|id| stated.pcurves(id.as_str()).is_none() && made.insert(id.clone()))
        .and_then(|id| PcurveId::try_from(id).ok())
}

/// What the later steps of the writer do to the parameters of a face. Faces
/// with equal charts can state one parameter curve.
#[derive(Clone, PartialEq)]
struct Chart<'ir> {
    /// The support, where it is restated or written with parameters of its own.
    support: Option<&'ir SurfaceId>,
    /// The map of the parameters under the transform of the body.
    placed: UvMap,
    /// Whether the face is written on its support with exchanged parameters.
    exchanged: bool,
}

/// The document with a copy of each parameter curve for each further chart
/// whose faces use it. The later steps map the curves in place. `restated`
/// tells which analytic supports become B-splines, and `trimmed` whether the
/// faces are written as trimmed surfaces, which state no face sense.
pub(super) fn pcurves_by_chart(
    ir: &CadIr,
    restated: impl Fn(&str) -> bool,
    trimmed: bool,
) -> Cow<'_, CadIr> {
    let index = TopologyIndex::new(ir);
    let transforms = placed_records(&ir.geometry, placed_transform);
    let chart = |face: &Face| {
        let surface = index.records.surfaces(face.surface.as_str())?;
        let analytic = is_analytic_surface(surface) && restated(surface.id.as_str());
        let transform = transforms
            .get(face.id.as_str())
            .map(|(transform, _)| *transform);
        let (geometry, placed, turned) = placed_support(surface, transform);
        let (exchangeable, turned) = match geometry.as_ref() {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(_)) => (true, turned),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs)) => {
                (true, turned != nurbs.normal_reversed())
            }
            _ => (analytic, turned),
        };
        Some(Chart {
            support: (analytic || surface.geometry.solved().is_none()).then_some(&surface.id),
            placed,
            exchanged: trimmed && exchangeable && (face.sense == Sense::Reversed) != turned,
        })
    };
    let mut charts = BTreeMap::<&str, Vec<(Chart<'_>, PcurveId)>>::new();
    let mut moved = BTreeMap::<(LoopId, PcurveId), PcurveId>::new();
    let mut made = BTreeSet::new();
    let mut added = Vec::<(PcurveId, &Pcurve)>::new();
    for face in &ir.geometry.faces {
        let Some(own) = chart(face) else {
            continue;
        };
        for loop_ in face
            .loops
            .stated()
            .filter_map(|id| index.records.loops(id.as_str()))
        {
            for pcurve in index.loop_pcurves(loop_) {
                let owners = charts.entry(pcurve.id.as_str()).or_default();
                let copy = match owners.iter().position(|(chart, _)| *chart == own) {
                    Some(owner) => owners[owner].1.clone(),
                    None if owners.is_empty() => {
                        owners.push((own.clone(), pcurve.id.clone()));
                        continue;
                    }
                    None => {
                        let Some(id) =
                            copy_id(pcurve.id.as_str(), "chart", &index.records, &mut made)
                        else {
                            continue;
                        };
                        added.push((id.clone(), pcurve));
                        owners.push((own.clone(), id.clone()));
                        id
                    }
                };
                if copy != pcurve.id {
                    moved.insert((loop_.id.clone(), pcurve.id.clone()), copy);
                }
            }
        }
    }
    if moved.is_empty() {
        return Cow::Borrowed(ir);
    }
    let mut separated = ir.clone();
    let geometry = &mut separated.geometry;
    geometry
        .pcurves
        .extend(added.into_iter().map(|(id, pcurve)| Pcurve {
            id,
            ..pcurve.clone()
        }));
    let rename = |loop_: &LoopId, pcurve_use: &mut PcurveUse| {
        if let Some(copy) = moved.get(&(loop_.clone(), pcurve_use.pcurve.clone())) {
            pcurve_use.pcurve = copy.clone();
        }
    };
    for coedge in &mut geometry.coedges {
        for pcurve_use in &mut coedge.pcurves {
            rename(&coedge.owner_loop, pcurve_use);
        }
    }
    for loop_ in &mut geometry.loops {
        let id = loop_.id.clone();
        loop_
            .boundary
            .vertex_pcurves_mut()
            .for_each(|pcurve_use| rename(&id, pcurve_use));
    }
    Cow::Owned(separated)
}

pub(super) fn covered_pcurve_uses(ir: &CadIr) -> Cow<'_, CadIr> {
    let records = TopologyRecords::new(&ir.geometry);
    let restricts = |pcurve_use: &PcurveUse| {
        let Some(used) = pcurve_use.parameter_range else {
            return false;
        };
        let [start, end] = used.endpoints();
        start != end
            && records
                .pcurves(pcurve_use.pcurve.as_str())
                .is_some_and(|pcurve| {
                    pcurve.parameter_range().is_none_or(|range| {
                        let range = range.get();
                        !same_range(range, [start, end]) && !same_range(range, [end, start])
                    })
                })
    };
    let geometry = &ir.geometry;
    let restricted = geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter())
        .chain(geometry.loops.iter().flat_map(Loop::vertex_pcurves))
        .any(restricts);
    if !restricted {
        return Cow::Borrowed(ir);
    }
    let mut covered = ir.clone();
    let mut copies = BTreeMap::<(String, [u64; 2]), PcurveId>::new();
    let mut made = BTreeSet::new();
    let mut added = Vec::new();
    let mut cover = |pcurve_use: &mut PcurveUse| {
        if !restricts(pcurve_use) {
            return;
        }
        let Some(used) = pcurve_use.parameter_range else {
            return;
        };
        let [start, end] = used.endpoints();
        let (low, high) = (start.min(end), start.max(end));
        let source = pcurve_use.pcurve.as_str();
        let key = (source.to_owned(), [low.to_bits(), high.to_bits()]);
        if let Some(copy) = copies.get(&key) {
            pcurve_use.pcurve = copy.clone();
            return;
        }
        let Some(id) = copy_id(source, "use", &records, &mut made) else {
            return;
        };
        let Some(range) = FiniteVector::new([low, high]) else {
            return;
        };
        let Some(copy) = records
            .pcurves(source)
            .map(|pcurve| over(pcurve, id.clone(), range))
        else {
            return;
        };
        added.push(copy);
        copies.insert(key, id.clone());
        pcurve_use.pcurve = id;
    };
    for coedge in &mut covered.geometry.coedges {
        coedge.pcurves.iter_mut().for_each(&mut cover);
    }
    for loop_ in &mut covered.geometry.loops {
        loop_.boundary.vertex_pcurves_mut().for_each(&mut cover);
    }
    let sources = copies
        .into_keys()
        .map(|(source, _)| source)
        .collect::<BTreeSet<_>>();
    let geometry = &mut covered.geometry;
    geometry.pcurves.extend(added);
    let referenced = referenced_pcurves(geometry);
    geometry.pcurves.retain(|pcurve| {
        !sources.contains(pcurve.id.as_str()) || referenced.contains(pcurve.id.as_str())
    });
    Cow::Owned(covered)
}

pub(super) fn referenced_pcurves(geometry: &Topology) -> BTreeSet<String> {
    let uses = geometry
        .coedges
        .iter()
        .flat_map(|coedge| coedge.pcurves.iter())
        .chain(geometry.loops.iter().flat_map(Loop::vertex_pcurves))
        .map(|pcurve_use| pcurve_use.pcurve.as_str().to_owned());
    let bounds = geometry
        .procedural_surfaces
        .iter()
        .flat_map(|surface| match surface.definition() {
            ProceduralSurfaceDefinition::CurveBounded {
                boundary_pcurves, ..
            } => boundary_pcurves.as_slice(),
            _ => &[],
        })
        .map(|pcurve| pcurve.as_str().to_owned());
    uses.chain(bounds).collect()
}
