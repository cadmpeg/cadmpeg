// SPDX-License-Identifier: Apache-2.0
//! Parameter-space curves on surfaces that a writer writes as their solved form.
//!
//! A curve on a surface is drawn in the parameters of its construction. The
//! solved form of a swept surface has other parameters where it states an arc or
//! where it runs over another interval, and that of a subset has the parameters
//! of the support. A writer that writes only the solved form redraws the curve
//! in the parameters of that form. So does a writer that writes an offset, a
//! replica, or a subset over such a form.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;

use cadmpeg_ir::codec::write::listed_message;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::arc_chart::ArcChart;
use cadmpeg_ir::eval::model_surface_point::subset_intervals;
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction;
use cadmpeg_ir::geometry::{
    ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry, MAX_GEOMETRY_NESTING,
};
use cadmpeg_ir::ids::{CoedgeId, LoopId, PcurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::index::records::TopologyRecords;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FiniteVector;

/// A coedge or vertex pcurve use rebound to a cloned pcurve for a second chart.
#[derive(Debug, Clone)]
pub struct ReboundPcurveUse {
    /// The pcurve id that was replaced.
    pub from: PcurveId,
    /// The replacement pcurve id for this use's surface chart.
    pub to: PcurveId,
    /// The owning coedge or loop carrying the use.
    pub owner: ReboundOwner,
    /// Zero-based index among the owner's pcurve uses.
    pub index: usize,
}

/// Owner of a [`ReboundPcurveUse`].
#[derive(Debug, Clone)]
pub enum ReboundOwner {
    /// A coedge pcurve list.
    Coedge(CoedgeId),
    /// A loop's vertex pcurve list.
    Loop(LoopId),
}

/// The parameter-space curves on a model in the parameters of the records that
/// a writer writes for their surfaces.
#[derive(Debug, Default)]
pub struct RedrawnPcurves {
    /// The curves that have other parameters on the solved form. Each keeps its
    /// record and its own parameter.
    pub curves: Vec<Pcurve>,
    /// Uses rebound to a cloned pcurve when one pcurve is shared by surfaces
    /// with different charts.
    pub rebound: Vec<ReboundPcurveUse>,
    /// Uses removed when one chart of a shared pcurve has no image on its
    /// surface's solved form while another chart succeeds.
    pub removed_uses: Vec<(ReboundOwner, usize, PcurveId)>,
    /// The curves that have no image on the solved form: one with a point that
    /// is not finite, and one that is unbounded and has no stated range.
    pub undrawn: Vec<PcurveId>,
    /// The subsets over a surface whose record has other parameters, in the
    /// parameters of that record.
    pub subsets: Vec<(ProceduralSurfaceId, SubsetSurfaceConstruction)>,
}

impl RedrawnPcurves {
    /// Whether every curve and subset is the same on the records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.curves.is_empty()
            && self.rebound.is_empty()
            && self.removed_uses.is_empty()
            && self.undrawn.is_empty()
            && self.subsets.is_empty()
    }

    /// States the redrawn curves and the subsets in `ir` and removes the
    /// undrawn curves with their uses. Returns the curves removed.
    pub fn apply(self, ir: &mut CadIr) -> Vec<PcurveId> {
        let mut redrawn: HashMap<_, _> = self
            .curves
            .into_iter()
            .map(|pcurve| (pcurve.id, pcurve))
            .collect();
        for pcurve in &mut ir.geometry.pcurves {
            if let Some(updated) = redrawn.remove(&pcurve.id) {
                pcurve.geometry = updated.geometry;
            }
        }
        if !redrawn.is_empty() {
            let mut extra: Vec<_> = redrawn.into_values().collect();
            extra.sort_by(|left, right| left.id.cmp(&right.id));
            ir.geometry.pcurves.extend(extra);
        }
        for rebind in self.rebound {
            match rebind.owner {
                ReboundOwner::Coedge(id) => {
                    if let Some(coedge) = ir.geometry.coedges.iter_mut().find(|c| c.id == id) {
                        if let Some(use_) = coedge.pcurves.get_mut(rebind.index) {
                            if use_.pcurve == rebind.from {
                                use_.pcurve = rebind.to;
                            }
                        }
                    }
                }
                ReboundOwner::Loop(id) => {
                    if let Some(boundary) = ir.geometry.loops.iter_mut().find(|l| l.id == id) {
                        let mut at = 0_usize;
                        boundary.visit_vertex_pcurves_mut(|use_| {
                            if at == rebind.index && use_.pcurve == rebind.from {
                                use_.pcurve = rebind.to.clone();
                            }
                            if let Some(next) = at.checked_add(1) {
                                at = next;
                            }
                        });
                    }
                }
            }
        }
        let mut subsets: HashMap<_, _> = self.subsets.into_iter().collect();
        if !subsets.is_empty() {
            for construction in &mut ir.geometry.procedural_surfaces {
                if let Some(subset) = subsets.remove(&construction.id) {
                    construction.edit_definition(|definition| {
                        *definition = ProceduralSurfaceDefinition::Subset(subset);
                    });
                }
            }
        }
        let mut removed_uses = self.removed_uses;
        removed_uses.sort_by(|a, b| b.1.cmp(&a.1));
        for (owner, index, from) in removed_uses {
            match owner {
                ReboundOwner::Coedge(id) => {
                    if let Some(coedge) = ir.geometry.coedges.iter_mut().find(|c| c.id == id) {
                        if coedge.pcurves.get(index).is_some_and(|u| u.pcurve == from) {
                            coedge.pcurves.remove(index);
                        }
                    }
                }
                ReboundOwner::Loop(id) => {
                    if let Some(boundary) = ir.geometry.loops.iter_mut().find(|l| l.id == id) {
                        let mut at = 0_usize;
                        boundary.retain_vertex_pcurves(|use_| {
                            let drop_this = at == index && use_.pcurve == from;
                            if let Some(next) = at.checked_add(1) {
                                at = next;
                            }
                            !drop_this
                        });
                    }
                }
            }
        }
        if !self.undrawn.is_empty() {
            let undrawn: HashSet<_> = self.undrawn.iter().collect();
            let geometry = &mut ir.geometry;
            for coedge in &mut geometry.coedges {
                coedge
                    .pcurves
                    .retain(|use_| !undrawn.contains(&use_.pcurve));
            }
            for boundary in &mut geometry.loops {
                boundary.retain_vertex_pcurves(|use_| !undrawn.contains(&use_.pcurve));
            }
            geometry
                .pcurves
                .retain(|pcurve| !undrawn.contains(&pcurve.id));
        }
        self.undrawn
    }
}

/// The message of the loss for the curves that a `format` writer leaves out
/// because they are [`RedrawnPcurves::undrawn`]. `None` when there is none.
#[must_use]
pub fn undrawn_message(format: &str, undrawn: &[PcurveId]) -> Option<String> {
    listed_message(
        format,
        "leaves out each parameter-space curve that has no image on the solved form of its \
         surface",
        undrawn.iter().map(ToString::to_string),
    )
}

#[derive(PartialEq)]
struct RecordChart {
    form: ArcChart,
    record: ArcChart,
}

impl RecordChart {
    fn point(&self, [u, v]: [f64; 2]) -> Point2 {
        self.record.point(self.form.point(Point2::new(u, v)))
    }

    fn of_subset(self, intervals: [[[f64; 2]; 2]; 2]) -> Self {
        let [[runs_u, states_u], [runs_v, states_v]] = intervals;
        let ends = |[u, v]: [[f64; 2]; 2]| [[u[0], v[0]], [u[1], v[1]]];
        let [start, end] = ends([states_u, states_v]).map(|end| self.point(end));
        let form = self.form.over_part(intervals);
        let [from, until] = ends([runs_u, runs_v]).map(|[u, v]| form.point(Point2::new(u, v)));
        Self {
            form,
            record: ArcChart::linear([
                [[from.u, until.u], [0.0, (end.u - start.u).abs()]],
                [[from.v, until.v], [0.0, (end.v - start.v).abs()]],
            ]),
        }
    }

    fn redraw(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        source: &PcurveGeometry,
        range: Option<[f64; 2]>,
    ) -> Result<Option<PcurveGeometry>, ResourceLimit> {
        let Some(drawn) = self.form.redraw(admission, source, range)? else {
            return Ok(None);
        };
        if self.record.is_identity() {
            return Ok(Some(drawn));
        }
        self.record.redraw(admission, &drawn, range)
    }
}

struct WrittenSurfaces<'ir, F> {
    records: TopologyRecords<'ir>,
    as_solved_form: F,
}

impl<'ir, F: Fn(&Surface, &ProceduralSurfaceDefinition) -> bool> WrittenSurfaces<'ir, F> {
    fn constructed(&self, id: &SurfaceId) -> Option<(&'ir Surface, &'ir ProceduralSurface)> {
        let surface = self.records.surfaces(id.as_str())?;
        let construction = self
            .records
            .procedural_surfaces(surface.geometry.procedural_construction()?.as_str())?;
        Some((surface, construction))
    }

    fn chart(&self, surface: &SurfaceId, depth: usize) -> Option<RecordChart> {
        let depth = depth.checked_sub(1)?;
        let (surface, construction) = self.constructed(surface)?;
        let definition = construction.definition();
        if (self.as_solved_form)(surface, definition) {
            let form = self.form_chart(&surface.geometry, construction, depth);
            return (!form.is_identity()).then(|| RecordChart {
                form,
                record: ArcChart::default(),
            });
        }
        match definition {
            ProceduralSurfaceDefinition::Subset(subset) => self
                .chart(subset.support(), depth)
                .zip(subset_intervals(subset))
                .map(|(support, intervals)| support.of_subset(intervals)),
            ProceduralSurfaceDefinition::Replica { source, .. } => self.chart(source, depth),
            _ => self.chart(definition.uniform_offset()?.0, depth),
        }
    }

    fn form_chart(
        &self,
        geometry: &SurfaceGeometry,
        construction: &ProceduralSurface,
        depth: usize,
    ) -> ArcChart {
        if matches!(
            geometry.solved(),
            None | Some(SolvedSurfaceGeometry::Unknown { .. })
        ) {
            return ArcChart::default();
        }
        let of_support = |support: &SurfaceId| {
            depth
                .checked_sub(1)
                .zip(self.constructed(support))
                .map_or_else(ArcChart::default, |(depth, (_, construction))| {
                    self.form_chart(geometry, construction, depth)
                })
        };
        match construction.definition() {
            ProceduralSurfaceDefinition::CurveBounded { support, .. }
            | ProceduralSurfaceDefinition::Replica {
                source: support, ..
            } => of_support(support),
            ProceduralSurfaceDefinition::Subset(subset) => {
                let support = of_support(subset.support());
                match subset_intervals(subset) {
                    Some(intervals) => support.over_part(intervals),
                    None => support,
                }
            }
            _ => ArcChart::of_solved_form(geometry, construction, |id| {
                self.records.curves(id.as_str())
            }),
        }
    }

    fn subsets(
        &self,
        surfaces: &[Surface],
    ) -> Vec<(ProceduralSurfaceId, SubsetSurfaceConstruction)> {
        let over_record = |surface: &Surface| {
            let (_, construction) = self.constructed(&surface.id)?;
            let definition = construction.definition();
            let ProceduralSurfaceDefinition::Subset(subset) = definition else {
                return None;
            };
            if (self.as_solved_form)(surface, definition) {
                return None;
            }
            let support = self.chart(subset.support(), MAX_GEOMETRY_NESTING)?;
            let [u, v] = subset
                .parameter_ranges()
                .map(DirectedParameterRange::endpoints);
            let [start, end] = [0, 1].map(|end| support.point([u[end], v[end]]));
            let restated = SubsetSurfaceConstruction::try_new(
                subset.support().clone(),
                [[start.u, end.u], [start.v, end.v]],
                *subset.u_sense(),
                *subset.v_sense(),
                None,
            );
            Some((construction.id.clone(), restated.ok()?))
        };
        let mut subsets: Vec<_> = surfaces.iter().filter_map(over_record).collect();
        subsets.sort_by(|(left, _), (right, _)| left.cmp(right));
        subsets
    }
}

/// The parameter-space curves of `ir` on the surfaces that `as_solved_form`
/// selects with their construction, redrawn in the parameters of the solved
/// forms of the surfaces. A curve on an offset, a replica, or a subset that is
/// not selected is redrawn in the parameters of the record of its support.
///
/// The curves at the boundary vertices of a loop are redrawn with those of its
/// coedges.
///
/// # Errors
///
/// Returns the resource refusal of `admission`.
pub fn redrawn_pcurves(
    admission: EvaluationAdmission<'_, '_>,
    ir: &CadIr,
    as_solved_form: impl Fn(&Surface, &ProceduralSurfaceDefinition) -> bool,
) -> Result<RedrawnPcurves, ResourceLimit> {
    let model = &ir.geometry;
    let has_other_parameters = |construction: &ProceduralSurface| {
        matches!(
            construction.definition(),
            ProceduralSurfaceDefinition::Revolution(_)
                | ProceduralSurfaceDefinition::Extrusion(_)
                | ProceduralSurfaceDefinition::Subset(_)
        )
    };
    if !model.procedural_surfaces.iter().any(has_other_parameters) {
        return Ok(RedrawnPcurves::default());
    }
    let written = WrittenSurfaces {
        records: TopologyRecords::new(model),
        as_solved_form,
    };
    let charts: HashMap<_, _> = model
        .surfaces
        .iter()
        .filter_map(|surface| {
            Some((
                &surface.id,
                written.chart(&surface.id, MAX_GEOMETRY_NESTING)?,
            ))
        })
        .collect();
    if charts.is_empty() {
        return Ok(RedrawnPcurves::default());
    }
    let mut loops = HashMap::new();
    for face in &model.faces {
        if let Some(chart) = charts.get(&face.surface) {
            loops.extend(face.loops.stated().map(|id| (id, chart)));
        }
    }
    let records = &written.records;
    let subsets_by_construction: HashMap<&str, _> = model
        .procedural_curves
        .iter()
        .filter_map(|p| match p.definition() {
            ProceduralCurveDefinition::Subset(subset) => Some((p.id.as_str(), subset)),
            _ => None,
        })
        .collect();
    let edge_local_range = |edge: &cadmpeg_ir::topology::Edge| -> Option<FiniteVector<2>> {
        let range = edge.param_range()?;
        let subset = edge
            .curve()
            .and_then(|id| records.curves(id.as_str()))
            .and_then(|curve| curve.geometry.procedural_construction())
            .and_then(|id| subsets_by_construction.get(id.as_str()).copied());
        match subset {
            Some(subset) => {
                let [start, end] = subset.parameter_range().endpoints();
                let [r0, r1] = range.get();
                let local = if *subset.sense() {
                    [r0 - start, r1 - start]
                } else {
                    [end - r1, end - r0]
                };
                FiniteVector::new(local)
            }
            None => Some(range),
        }
    };
    let on_edges = model.coedges.iter().filter_map(|coedge| {
        let chart = *loops.get(&coedge.owner_loop)?;
        let edge_range = records
            .edges(coedge.edge.as_str())
            .and_then(edge_local_range);
        Some(coedge.pcurves.iter().enumerate().map(move |(index, use_)| {
            (
                use_,
                chart,
                edge_range,
                ReboundOwner::Coedge(coedge.id.clone()),
                index,
            )
        }))
    });
    let at_vertices = model.loops.iter().filter_map(|boundary| {
        let chart = *loops.get(&boundary.id)?;
        Some(
            boundary
                .vertex_pcurves()
                .enumerate()
                .map(move |(index, use_)| {
                    (
                        use_,
                        chart,
                        None,
                        ReboundOwner::Loop(boundary.id.clone()),
                        index,
                    )
                }),
        )
    });
    struct ChartGroup<'a> {
        chart: &'a RecordChart,
        stated: Vec<[f64; 2]>,
        edge_range: Option<FiniteVector<2>>,
        sites: Vec<(ReboundOwner, usize)>,
    }
    let mut uses: HashMap<&PcurveId, Vec<ChartGroup<'_>>> = HashMap::new();
    for (use_, chart, edge_range, owner, index) in on_edges.flatten().chain(at_vertices.flatten()) {
        let stated = use_.parameter_range.map(DirectedParameterRange::endpoints);
        let groups = uses.entry(&use_.pcurve).or_default();
        if let Some(group) = groups.iter_mut().find(|group| group.chart == chart) {
            group.stated.extend(stated);
            if group.edge_range.is_none() {
                group.edge_range = edge_range;
            }
            group.sites.push((owner, index));
        } else {
            groups.push(ChartGroup {
                chart,
                stated: stated.into_iter().collect(),
                edge_range,
                sites: vec![(owner, index)],
            });
        }
    }
    let mut taken_ids: HashSet<String> = model
        .pcurves
        .iter()
        .map(|pcurve| pcurve.id.as_str().to_owned())
        .collect();
    let mut redrawn = RedrawnPcurves {
        subsets: written.subsets(&model.surfaces),
        ..RedrawnPcurves::default()
    };
    for pcurve in &model.pcurves {
        let Some(groups) = uses.get(&pcurve.id) else {
            continue;
        };
        for (group_index, group) in groups.iter().enumerate() {
            let range = group
                .stated
                .iter()
                .copied()
                .reduce(|[start, end], [first, last]| {
                    [
                        start.min(end).min(first.min(last)),
                        start.max(end).max(first.max(last)),
                    ]
                })
                .or_else(|| {
                    pcurve
                        .parameter_range()
                        .or(group.edge_range)
                        .map(FiniteVector::get)
                })
                .map(|[start, end]| [start.min(end), start.max(end)]);
            let target_id = if group_index == 0 {
                pcurve.id.clone()
            } else {
                let mut suffix = group_index;
                loop {
                    let candidate = format!("{}.chart{suffix}", pcurve.id);
                    if !taken_ids.contains(&candidate) {
                        if let Ok(id) = PcurveId::mint(candidate.clone()) {
                            taken_ids.insert(candidate);
                            break id;
                        }
                    }
                    let Some(next) = suffix.checked_add(1) else {
                        return Err(cadmpeg_core::decode::ResourceLimit {
                            scope: cadmpeg_core::decode::LimitScope::Session,
                            dimension: cadmpeg_core::decode::ResourceDimension::Entities,
                            reason: cadmpeg_core::decode::ResourceFailure::BudgetExceeded,
                            limit: 0,
                            used: 0,
                            additional: 1,
                            operation: "mint chart-specific pcurve id",
                        });
                    };
                    suffix = next;
                }
            };
            match group.chart.redraw(admission, &pcurve.geometry, range)? {
                Some(geometry) => {
                    if group_index > 0 {
                        for (owner, index) in &group.sites {
                            redrawn.rebound.push(ReboundPcurveUse {
                                from: pcurve.id.clone(),
                                to: target_id.clone(),
                                owner: owner.clone(),
                                index: *index,
                            });
                        }
                    }
                    redrawn.curves.push(Pcurve {
                        id: target_id,
                        geometry,
                        metadata: pcurve.metadata.clone(),
                    });
                }
                None if group_index == 0 => redrawn.undrawn.push(pcurve.id.clone()),
                None => {
                    for (owner, index) in &group.sites {
                        redrawn
                            .removed_uses
                            .push((owner.clone(), *index, pcurve.id.clone()));
                    }
                }
            }
        }
    }
    Ok(redrawn)
}

/// `ir` with [`redrawn_pcurves`] applied to every surface, and the curves that
/// it removes, for a writer that writes each surface with a solved form only as
/// that form.
///
/// # Errors
///
/// Returns the resource refusal of `admission`.
pub fn with_redrawn_pcurves<'ir>(
    admission: EvaluationAdmission<'_, '_>,
    ir: Cow<'ir, CadIr>,
) -> Result<(Cow<'ir, CadIr>, Vec<PcurveId>), ResourceLimit> {
    let redrawn = redrawn_pcurves(admission, &ir, |_, _| true)?;
    if redrawn.is_empty() {
        return Ok((ir, Vec::new()));
    }
    let mut owned = ir.into_owned();
    let undrawn = redrawn.apply(&mut owned);
    Ok((Cow::Owned(owned), undrawn))
}

#[cfg(test)]
mod tests;
