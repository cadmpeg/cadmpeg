// SPDX-License-Identifier: Apache-2.0
//! Parameter-space curves on surfaces that a writer writes as their solved form.
//!
//! A curve on a surface is drawn in the parameters of its construction. The
//! solved form of a swept surface has other parameters where it states an arc or
//! where it runs over another interval, and that of a subset has the parameters
//! of the support. A writer that writes only the solved form redraws the curve
//! in the parameters of that form. So does a writer that writes an offset, a
//! replica, or a subset over such a form.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::ResourceLimit;

use super::listed_message;
use crate::document::CadIr;
use crate::eval::admission::EvaluationAdmission;
use crate::eval::arc_chart::ArcChart;
use crate::eval::model_surface_point::subset_intervals;
use crate::geometry::pcurve::{Pcurve, PcurveGeometry};
use crate::geometry::procedural_curves::DirectedParameterRange;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::surface_payloads::SubsetSurfaceConstruction;
use crate::geometry::{
    CurveGeometry, ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    MAX_GEOMETRY_NESTING,
};
use crate::ids::{CurveId, PcurveId, ProceduralSurfaceId, SurfaceId};
use crate::math::Point2;
use crate::units::FiniteVector;

/// The parameter-space curves on a model in the parameters of the records that
/// a writer writes for their surfaces.
#[derive(Debug, Default)]
pub struct RedrawnPcurves {
    /// The curves that have other parameters on the solved form. Each keeps its
    /// record and its own parameter.
    pub curves: Vec<Pcurve>,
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
        self.curves.is_empty() && self.undrawn.is_empty() && self.subsets.is_empty()
    }

    /// States the redrawn curves and the subsets in `ir` and removes the
    /// undrawn curves with their uses. Returns the curves removed.
    pub fn apply(self, ir: &mut CadIr) -> Vec<PcurveId> {
        let mut redrawn: HashMap<_, _> = self
            .curves
            .into_iter()
            .map(|pcurve| (pcurve.id, pcurve.geometry))
            .collect();
        for pcurve in &mut ir.geometry.pcurves {
            if let Some(geometry) = redrawn.remove(&pcurve.id) {
                pcurve.geometry = geometry;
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

/// The map from the parameters of a surface to those of the record that a writer
/// writes for it.
struct RecordChart {
    /// The map to the parameters of the solved form that the record is or is over.
    form: ArcChart,
    /// The map from there to the parameters of the record.
    record: ArcChart,
}

impl RecordChart {
    /// The record parameters of the point with the parameters `[u, v]`.
    fn point(&self, [u, v]: [f64; 2]) -> Point2 {
        self.record.point(self.form.point(Point2::new(u, v)))
    }

    /// The chart of the record of a subset over the record with this chart. A
    /// record of a subset runs from zero, as the subset does.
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

/// The surfaces of a model and how a writer writes them.
struct WrittenSurfaces<'ir, F> {
    surfaces: HashMap<&'ir SurfaceId, &'ir Surface>,
    constructions: HashMap<&'ir ProceduralSurfaceId, &'ir ProceduralSurface>,
    curves: HashMap<&'ir CurveId, &'ir CurveGeometry>,
    as_solved_form: F,
}

impl<'ir, F: Fn(&Surface, &ProceduralSurfaceDefinition) -> bool> WrittenSurfaces<'ir, F> {
    fn constructed(&self, id: &SurfaceId) -> Option<(&'ir Surface, &'ir ProceduralSurface)> {
        let surface = *self.surfaces.get(id)?;
        let construction = self
            .constructions
            .get(surface.geometry.procedural_construction()?)?;
        Some((surface, construction))
    }

    /// The chart of the record of `surface`, through at most `depth` surfaces.
    /// `None` where the record has the parameters of the surface.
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

    /// The map from the parameters of `construction` to those of the solved
    /// form of `geometry`, through at most `depth` more surfaces.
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
            _ => {
                ArcChart::of_solved_form(geometry, construction, |id| self.curves.get(id).copied())
            }
        }
    }

    /// The subsets over a record with other parameters than its surface, in the
    /// parameters of that record.
    fn subsets(&self) -> Vec<(ProceduralSurfaceId, SubsetSurfaceConstruction)> {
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
        let mut subsets: Vec<_> = self
            .surfaces
            .values()
            .filter_map(|surface| over_record(*surface))
            .collect();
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
        surfaces: model
            .surfaces
            .iter()
            .map(|surface| (&surface.id, surface))
            .collect(),
        constructions: model
            .procedural_surfaces
            .iter()
            .map(|construction| (&construction.id, construction))
            .collect(),
        curves: model
            .curves
            .iter()
            .map(|curve| (&curve.id, &curve.geometry))
            .collect(),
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
    let edges: HashMap<_, _> = model
        .edges
        .iter()
        .map(|edge| (&edge.id, edge.param_range()))
        .collect();
    let on_edges = model.coedges.iter().filter_map(|coedge| {
        let chart = *loops.get(&coedge.owner_loop)?;
        let edge_range = edges.get(&coedge.edge).copied().flatten();
        Some(
            coedge
                .pcurves
                .iter()
                .map(move |use_| (use_, chart, edge_range)),
        )
    });
    let at_vertices = model.loops.iter().filter_map(|boundary| {
        let chart = *loops.get(&boundary.id)?;
        Some(
            boundary
                .vertex_pcurves()
                .map(move |use_| (use_, chart, None)),
        )
    });
    let mut uses = HashMap::new();
    for (use_, chart, edge_range) in on_edges.flatten().chain(at_vertices.flatten()) {
        let stated = use_.parameter_range.map(DirectedParameterRange::endpoints);
        uses.entry(&use_.pcurve)
            .or_insert_with(|| (chart, Vec::new(), edge_range))
            .1
            .extend(stated);
    }
    let mut redrawn = RedrawnPcurves {
        subsets: written.subsets(),
        ..RedrawnPcurves::default()
    };
    for pcurve in &model.pcurves {
        let Some((chart, stated, edge_range)) = uses.get(&pcurve.id) else {
            continue;
        };
        let range = stated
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
                    .or(*edge_range)
                    .map(FiniteVector::get)
            })
            .map(|[start, end]| [start.min(end), start.max(end)]);
        match chart.redraw(admission, &pcurve.geometry, range)? {
            Some(geometry) => redrawn.curves.push(Pcurve {
                id: pcurve.id.clone(),
                geometry,
                metadata: pcurve.metadata.clone(),
            }),
            None => redrawn.undrawn.push(pcurve.id.clone()),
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
