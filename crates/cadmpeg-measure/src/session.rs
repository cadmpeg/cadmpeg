// SPDX-License-Identifier: Apache-2.0
//! One measurement pass over a document: selection, per-item work slices,
//! rows and document totals.

mod boxes;
pub(crate) mod cut;
mod findings;

use crate::{fast_map, FastMap};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodePolicy, ResourceDimension, ResourceLimit,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::strictness::{code_name, Strictness};
use cadmpeg_ir::source_fidelity::SourceFidelity;
use cadmpeg_ir::topology::{Edge, Face};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use crate::aggregate::{BoxUnion, ReadingSum};
use crate::body::BodyInput;
use crate::budget::{ItemBudget, ItemKind, PassAllowance, WorkProfile};
use crate::canonical::placement::Placement;
use crate::canonical::surface::Chart;
use crate::canonical::Carrier;
use crate::context::{Eval, Work};
use crate::edges::{measure_edge, EdgeGeometry};
use crate::face::{FaceInput, FaceResult, Verdict};
use crate::failure::{settle, Missing, Outcome};
use crate::geom::Aabb;
use crate::loss::MeasureLossCode;
use crate::owners::Owners;
use crate::reason::CaveatCode;
use crate::report::{
    BodyBox, BodyMeasures, Caveat, DocumentMeasures, DocumentOrientation, EdgeMeasures,
    FaceMeasures, Histogram, ListedOrder, MeasureReport, NormalReading, ReportTolerances,
    RowPlacement, SurfaceMeasures, WorkReport,
};
use crate::select::Selection;
use crate::surface::SurfaceInput;
use crate::value::{Quantity, Scalar, Unavailable, Unit};
use crate::witness::WitnessInput;
use cut::{
    measure_witness_neighbourhood, measured_until, measured_until_weighted, BodyReads, Every,
    FaceCut, MeasureRun,
};

/// The document a measurement pass reads.
#[derive(Clone, Copy)]
pub struct MeasureInput<'ir> {
    /// The decoded or loaded document.
    pub ir: &'ir CadIr,
    /// The decode sidecar, when one is available.
    pub fidelity: Option<&'ir SourceFidelity>,
    /// Whether the decode transferred geometry.
    pub geometry_transferred: bool,
}

/// Options of a measurement pass.
#[derive(Debug, Clone, Default)]
pub struct MeasureOptions {
    /// The work profile that sets the pass allowance.
    pub work: WorkProfile,
    /// The material density of every body; body rows report mass and
    /// inertia only with one.
    pub density: Option<Density>,
    /// The entries of the completed report on which the caller refuses the
    /// measurement (§3.5). The default refuses none.
    pub strictness: Strictness,
}

/// A material density in kilograms per cubic metre: finite and positive.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Density(f64);

impl Density {
    /// The density `kilograms_per_cubic_metre`, absent unless it is finite
    /// and positive.
    #[must_use]
    pub fn new(kilograms_per_cubic_metre: f64) -> Option<Self> {
        (kilograms_per_cubic_metre.is_finite() && kilograms_per_cubic_metre > 0.0)
            .then_some(Self(kilograms_per_cubic_metre))
    }

    /// The density in kilograms per cubic metre.
    #[must_use]
    pub const fn get(self) -> f64 {
        self.0
    }
}

/// Why a measurement pass did not complete.
#[derive(Debug, thiserror::Error)]
pub enum MeasureError {
    /// The decode session refused.
    #[error(transparent)]
    Codec(#[from] CodecError),
    /// A selector names no entity of its arena.
    #[error("{arena} has no entity {id}")]
    UnknownEntity {
        /// The arena searched.
        arena: &'static str,
        /// The missing ID.
        id: String,
    },
    /// A face or edge selector names an entity outside the body scope.
    #[error("{entity} is not in the selected bodies")]
    OutsideScope {
        /// The entity outside the scope.
        entity: String,
    },
    /// A selector names an entity outside the occurrence's prototype.
    #[error("{entity} is not in the prototype of occurrence {occurrence}")]
    OutsideOccurrence {
        /// The entity outside the prototype.
        entity: String,
        /// The occurrence.
        occurrence: String,
    },
    /// `--instances` and `--occurrence` cannot be combined.
    #[error("--instances and --occurrence cannot be combined")]
    ConflictingSelection,
    /// The caller's [`MeasureOptions::strictness`] refused an entry of the
    /// completed report.
    #[error("the caller's strictness refuses the measurement at {}", code_name(&report.losses()[*entry].code))]
    StrictRejected {
        /// The completed report.
        report: Box<MeasureReport>,
        /// The index of the refused entry in the report's losses.
        entry: usize,
    },
}

impl From<ResourceLimit> for MeasureError {
    fn from(limit: ResourceLimit) -> Self {
        Self::Codec(CodecError::ResourceLimit(limit))
    }
}

/// The `check` findings that measurement exposes in `ir`, as warnings:
/// face rings whose coedges are not listed in traversal order
/// ([`Check::RingOrder`](cadmpeg_ir::report::check::Check::RingOrder)),
/// coedges whose pcurve uses are listed from their end to their start
/// ([`Check::PcurveOrder`](cadmpeg_ir::report::check::Check::PcurveOrder)),
/// faces whose sense disagrees with their loop winding, and bodies whose
/// shells are closed and whose volume readings conflict
/// ([`Check::Orientation`](cadmpeg_ir::report::check::Check::Orientation)).
///
/// The pass computes boundaries, regions, orientation readings, witnesses
/// and, for bodies whose shells are closed, areas and fluxes, under one
/// pass allowance of `options.work`. An item whose work slice runs out
/// gives no finding. A session refusal of `ctx` is the error.
pub fn findings(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    Measurer::new(input, options)
        .orientation_findings(ctx)
        .map_err(CodecError::ResourceLimit)
}

/// Both orientation findings ([`findings`]) and declared-measure findings
/// ([`crate::declared_findings`]) in a single measurement pass over `ir`.
///
/// Bodies referenced by `ir.model.declared_measures` are measured once with
/// full body-row quantities and reused for orientation checks instead of
/// running two separate passes.
pub fn check_findings(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    check_findings_inner(ctx, ir, None, options)
}

/// [`check_findings`] reusing a prebuilt [`cadmpeg_ir::index::ModelIndex`]
/// for `ir` instead of constructing a second index.
pub fn check_findings_with_index<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: &cadmpeg_ir::index::ModelIndex<'ir>,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    check_findings_inner(ctx, ir, Some(index), options)
}

fn check_findings_inner<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    index: Option<&cadmpeg_ir::index::ModelIndex<'ir>>,
    options: MeasureOptions,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, CodecError> {
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let measurer = match index {
        Some(index) => MeasureSession::with_index(input, options, index),
        None => MeasureSession::new(input, options),
    };
    if ir.model.declared_measures.is_empty() {
        return measurer
            .orientation_findings(ctx)
            .map_err(CodecError::ResourceLimit);
    }
    let resolved = crate::declared::resolve_declared(ir);
    if resolved.scope.is_empty() {
        let mut all = measurer
            .orientation_findings(ctx)
            .map_err(CodecError::ResourceLimit)?;
        let empty = std::collections::BTreeMap::new();
        all.extend(crate::declared::findings_from_rows(ir, resolved, &empty));
        return Ok(all);
    }
    let (mut all, body_rows) = measurer
        .combined_findings_and_rows(ctx, &resolved.scope)
        .map_err(CodecError::ResourceLimit)?;
    let rows: std::collections::BTreeMap<&str, &BodyMeasures> = body_rows
        .iter()
        .map(|row| (row.body().as_str(), row))
        .collect();
    all.extend(crate::declared::findings_from_rows(ir, resolved, &rows));
    Ok(all)
}

/// The box of each body of `ir`, in body arena order, in millimetres with
/// the body transform applied.
///
/// The pass resolves edge boxes, face boundaries, regions, orientation
/// readings and witnesses; it computes no area, volume, extent or flux. Each
/// box is the box [`Measurer::measure`] reports for the body row, from the
/// same face boxes, with two differences:
///
/// - A face on a NURBS carrier whose region does not classify has its
///   control-hull box, which contains the whole carrier.
/// - A sphere or torus face whose region rests on its declared orientation,
///   and which only its area or its shell's volume sign would settle, has
///   its declared box with the complement box as a candidate.
///
/// A body box under [`Reading::Declared`](crate::value::Reading::Declared)
/// is therefore more frequent here than in a full pass. Such a box is not
/// an outer bound of the body; [`BodyBox::bbox`] says what holds.
///
/// The pass runs in a session of its own under [`DecodePolicy::service`]
/// and the [`WorkProfile::Service`] allowance. A session refusal, or an
/// allowance that does not fit a `usize`, is the error.
pub fn body_boxes(ir: &CadIr) -> Result<Vec<BodyBox>, MeasureError> {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &DecodePolicy::service(), 0)?;
    let input = MeasureInput {
        ir,
        fidelity: None,
        geometry_transferred: true,
    };
    let options = MeasureOptions {
        work: WorkProfile::Service,
        ..MeasureOptions::default()
    };
    let boxes = Measurer::new(input, options).boxes(&ctx)?;
    ctx.finish_session()?;
    Ok(boxes)
}

/// Measures the bodies, faces and edges of one document.
pub struct Measurer<'ir>(MeasureSession<'ir, 'ir>);

pub(crate) struct MeasureSession<'a, 'ir> {
    input: MeasureInput<'ir>,
    options: MeasureOptions,
    owners: Owners<'a, 'ir>,
}

struct ResolvedRows<'ir> {
    space: Option<crate::occurrence::Space<'ir>>,
    instances: Option<
        Result<Vec<crate::instances::PlacedInstance<'ir>>, crate::instances::EnumerationFailure>,
    >,
    body_level: bool,
    face_rows: BTreeSet<&'ir str>,
    edge_rows: BTreeSet<&'ir str>,
    body_rows: Vec<&'ir cadmpeg_ir::topology::Body>,
    needed_faces: BTreeSet<&'ir str>,
    needed_edges: BTreeSet<&'ir str>,
}

impl<'ir> Measurer<'ir> {
    /// A measurer over one document.
    #[must_use]
    pub fn new(input: MeasureInput<'ir>, options: MeasureOptions) -> Self {
        Self(MeasureSession::new(input, options))
    }

    /// Measure the selection. Item work runs in slices of one pass allowance;
    /// a session refusal of `ctx` ends the call. A selection with no face or
    /// edge level measures body rows.
    pub fn measure(
        &self,
        ctx: &DecodeContext<'_>,
        selection: &Selection,
    ) -> Result<MeasureReport, MeasureError> {
        self.0.measure_reading(ctx, selection, None)
    }

    /// [`Self::measure`] for a reader of body rows that reads only `reads`
    /// of each body it names: the faces of such a body are measured in ID
    /// order up to the last one those quantities read. The other values of
    /// its row are not those of a full pass.
    #[cfg(test)]
    pub(crate) fn measure_reading(
        &self,
        ctx: &DecodeContext<'_>,
        selection: &Selection,
        reads: Option<&BTreeMap<&str, BodyReads>>,
    ) -> Result<MeasureReport, MeasureError> {
        self.0.measure_reading(ctx, selection, reads)
    }

    pub(super) fn orientation_findings(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<cadmpeg_ir::report::check::Finding>, ResourceLimit> {
        self.0.orientation_findings(ctx)
    }

    pub(super) fn boxes(&self, ctx: &DecodeContext<'_>) -> Result<Vec<BodyBox>, ResourceLimit> {
        self.0.boxes(ctx)
    }
}

impl<'a, 'ir> MeasureSession<'a, 'ir> {
    pub(crate) fn new(input: MeasureInput<'ir>, options: MeasureOptions) -> Self {
        Self {
            input,
            options,
            owners: Owners::new(input.ir),
        }
    }

    pub(crate) fn with_index(
        input: MeasureInput<'ir>,
        options: MeasureOptions,
        index: &'a cadmpeg_ir::index::ModelIndex<'ir>,
    ) -> Self {
        Self {
            input,
            options,
            owners: Owners::with_index(input.ir, index),
        }
    }

    /// [`Measurer::measure`] for a reader of body rows that reads only `reads`
    /// of each body it names: the faces of such a body are measured in ID
    /// order up to the last one those quantities read. The other values of
    /// its row are not those of a full pass.
    pub(crate) fn measure_reading(
        &self,
        ctx: &DecodeContext<'_>,
        selection: &Selection,
        reads: Option<&BTreeMap<&str, BodyReads>>,
    ) -> Result<MeasureReport, MeasureError> {
        let rows = self.resolve_rows(selection)?;
        let mut sampled = std::collections::BTreeMap::new();
        let mut approximator =
            cadmpeg_ir::codec::write::approximation::Approximator::new(self.input.ir, ctx);
        for id in self.procedural_carriers(&rows, selection)? {
            let free_before = approximator.free_form_blend_fits().0;
            let analytic_before = approximator.analytic_blend_fits().0;
            if let Some(geometry) = approximator.surface(id) {
                let fit = if approximator.free_form_blend_fits().0 > free_before {
                    approximator.free_form_blend_fits().1
                } else if approximator.analytic_blend_fits().0 > analytic_before {
                    approximator.analytic_blend_fits().1
                } else {
                    approximator.residual_limit()
                };
                let geometry = match self.owners.surface(id) {
                    Some(surface) => crate::canonical::domain::sampled_blend_facing_away(
                        ctx,
                        &self.owners,
                        surface,
                        geometry,
                    )?,
                    None => geometry,
                };
                sampled.insert(id.to_owned(), (geometry, fit));
            }
        }
        if let Some(limit) = approximator.resource_limit() {
            return Err(limit.into());
        }
        if sampled.is_empty() {
            return self.measure_rows(ctx, selection, rows, reads);
        }
        let owners = self.owners.with_samples(&sampled);
        let prepared = MeasureSession {
            input: self.input,
            options: self.options.clone(),
            owners,
        };
        prepared.measure_rows(ctx, selection, rows, reads)
    }

    fn procedural_carriers(
        &self,
        rows: &ResolvedRows<'ir>,
        selection: &Selection,
    ) -> Result<BTreeSet<&'ir str>, MeasureError> {
        if matches!(&rows.instances, Some(Err(_))) {
            return Ok(BTreeSet::new());
        }
        let mut surface_ids: BTreeSet<&str> = rows
            .needed_faces
            .iter()
            .filter_map(|id| self.owners.face(id))
            .map(|face| face.surface.as_str())
            .collect();
        surface_ids.extend(
            selection
                .surfaces
                .iter()
                .map(cadmpeg_ir::ids::SurfaceId::as_str),
        );
        for id in &rows.needed_edges {
            let Some(edge) = self.owners.edge(id) else {
                continue;
            };
            if edge.carrier.curve().is_some()
                || edge
                    .start()
                    .and_then(|id| self.owners.vertex_position(id.as_str()))
                    .is_none()
                || edge
                    .end()
                    .and_then(|id| self.owners.vertex_position(id.as_str()))
                    .is_none()
            {
                continue;
            }
            if let Some(coedge) = self
                .owners
                .edge_coedges(id)
                .iter()
                .copied()
                .find(|coedge| !coedge.pcurves.is_empty())
            {
                if let Some(face) = self
                    .owners
                    .coedge_face(coedge)
                    .and_then(|id| self.owners.face(id))
                {
                    surface_ids.insert(face.surface.as_str());
                }
            }
        }
        let mut carriers = BTreeSet::new();
        for id in surface_ids {
            let Some(surface) = self.owners.surface(id) else {
                continue;
            };
            if !matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Procedural { .. }
            ) {
                continue;
            }
            let carrier = settle(Carrier::resolve_in(
                &self.owners,
                surface,
                Placement::identity(),
            ))?;
            let Ok(carrier) = carrier else { continue };
            if carrier.chart().is_ok() {
                continue;
            }
            carriers.insert(surface.id.as_str());
        }
        Ok(carriers)
    }

    fn resolve_rows(&self, selection: &Selection) -> Result<ResolvedRows<'ir>, MeasureError> {
        if selection.instances && selection.occurrence.is_some() {
            return Err(MeasureError::ConflictingSelection);
        }
        let geometry = &self.input.ir.geometry;
        let space = match &selection.occurrence {
            None => None,
            Some(id) => Some(
                crate::occurrence::space(self.input.ir, &selection.occurrence_above, id)
                    .ok_or_else(|| MeasureError::UnknownEntity {
                        arena: "model.occurrences",
                        id: selection
                            .occurrence_above
                            .iter()
                            .chain([id])
                            .map(cadmpeg_ir::ids::OccurrenceId::as_str)
                            .collect::<Vec<_>>()
                            .join(" / "),
                    })?,
            ),
        };
        let (scope, instances) = if selection.instances {
            let scope = self.scope(selection, None)?;
            let enumerated =
                crate::instances::enumerate_instances(self.input.ir).map(|mut list| {
                    if let Some(scope) = &scope {
                        list.retain(|inst| scope.contains(inst.body.as_str()));
                    }
                    list
                });
            let active_scope = match &enumerated {
                Ok(list) => Some(
                    list.iter()
                        .map(|inst| inst.body.as_str())
                        .collect::<BTreeSet<_>>(),
                ),
                Err(_) => Some(BTreeSet::new()),
            };
            (active_scope, Some(enumerated))
        } else {
            (self.scope(selection, space.as_ref())?, None)
        };
        let face_level = selection.face_level();
        let edge_level = selection.edge_level();
        let body_level = !face_level && !edge_level && !selection.surface_level();

        let in_scope = |body: Option<&str>| match &scope {
            None => true,
            Some(bodies) => body.is_some_and(|body| bodies.contains(body)),
        };
        let mut face_rows: BTreeSet<&'ir str> = BTreeSet::new();
        if face_level {
            let all = selection.all_faces || selection.faces.is_empty();
            let selected_ids: BTreeSet<_> = selection.faces.iter().collect();
            for face in &geometry.faces {
                let selected = all || selected_ids.contains(&face.id);
                if selected && in_scope(self.owners.face_body(face)) {
                    face_rows.insert(face.id.as_str());
                }
            }
        }
        let mut edge_rows: BTreeSet<&'ir str> = BTreeSet::new();
        if edge_level {
            let all = selection.all_edges || selection.edges.is_empty();
            let selected_ids: BTreeSet<_> = selection.edges.iter().collect();
            for edge in &geometry.edges {
                let selected = all || selected_ids.contains(&edge.id);
                if selected && in_scope(self.owners.edge_body(edge.id.as_str())) {
                    edge_rows.insert(edge.id.as_str());
                }
            }
        }
        let body_rows: Vec<&'ir cadmpeg_ir::topology::Body> = if body_level {
            geometry
                .bodies
                .iter()
                .filter(|body| in_scope(Some(body.id.as_str())))
                .collect()
        } else {
            Vec::new()
        };

        let (needed_faces, needed_edges) = self.needed_entities(&body_rows, &face_rows, &edge_rows);

        Ok(ResolvedRows {
            space,
            instances,
            body_level,
            face_rows,
            edge_rows,
            body_rows,
            needed_faces,
            needed_edges,
        })
    }

    fn needed_entities(
        &self,
        body_rows: &[&'ir cadmpeg_ir::topology::Body],
        face_rows: &BTreeSet<&'ir str>,
        edge_rows: &BTreeSet<&'ir str>,
    ) -> (BTreeSet<&'ir str>, BTreeSet<&'ir str>) {
        let mut needed_faces: BTreeSet<&'ir str> = face_rows.clone();
        let mut needed_edges: BTreeSet<&'ir str> = edge_rows.clone();
        for body in body_rows {
            needed_faces.extend(self.owners.body_faces(body.id.as_str()));
            needed_edges.extend(self.owners.body_edges(body.id.as_str()));
        }
        if face_rows.len() < self.input.ir.geometry.faces.len() {
            let shells: BTreeSet<_> = face_rows
                .iter()
                .filter_map(|id| self.witness_shell(id))
                .collect();
            for shell in shells {
                needed_faces.extend(
                    self.owners
                        .stated_shell_faces(shell)
                        .iter()
                        .map(|face| face.id.as_str()),
                );
            }
        }
        for face in &needed_faces {
            if let Some(face) = self.owners.face(face) {
                for loop_id in face.loops.stated() {
                    if let Some(face_loop) = self.owners.loop_(loop_id.as_str()) {
                        for coedge in face_loop.coedges() {
                            if let Some(coedge) = self.owners.coedge(coedge.as_str()) {
                                needed_edges.insert(coedge.edge.as_str());
                            }
                        }
                    }
                }
            }
        }
        (needed_faces, needed_edges)
    }

    fn measure_rows(
        &self,
        ctx: &DecodeContext<'_>,
        selection: &Selection,
        rows: ResolvedRows<'ir>,
        reads: Option<&BTreeMap<&str, BodyReads>>,
    ) -> Result<MeasureReport, MeasureError> {
        let ResolvedRows {
            space,
            instances,
            body_level,
            face_rows,
            edge_rows,
            body_rows,
            needed_faces,
            needed_edges,
        } = rows;
        if let Some(instances) = instances {
            return self.measure_instances(
                ctx, selection, instances, body_level, &face_rows, &edge_rows,
            );
        }
        let geometry = &self.input.ir.geometry;

        let pass = self.pass("measurement pass allowance")?;

        let world = |body: &str| space.as_ref().and_then(|space| space.placements.get(body));
        let mut composed: FastMap<&'ir str, Option<Transform>> = fast_map();
        let mut placements: FastMap<&'ir str, Outcome<Placement>> =
            crate::fast_map_with_capacity(geometry.bodies.len());
        for body in &geometry.bodies {
            let (body_composed, placement) = compose_body_placement(body, world(body.id.as_str()))?;
            composed.insert(body.id.as_str(), body_composed);
            placements.insert(body.id.as_str(), placement);
        }

        let surface_ids: BTreeSet<&str> = selection
            .surfaces
            .iter()
            .map(cadmpeg_ir::ids::SurfaceId::as_str)
            .collect();
        let placed = space.as_ref().is_none_or(crate::occurrence::Space::placed);
        let subset = self.measure_subset(
            ctx,
            &pass,
            SubsetInput {
                selection,
                body_rows: &body_rows,
                face_rows: &face_rows,
                edge_rows: &edge_rows,
                needed_faces,
                needed_edges,
                surface_ids,
                surface_scope: space.as_ref().map(|space| &space.bodies),
                placed,
                composed: &composed,
                placements: &placements,
                edge_body_override: None,
                reads,
            },
        )?;
        let SubsetMeasures {
            mut body_out,
            mut face_out,
            mut edge_out,
            mut surface_out,
            faces,
        } = subset;
        if !body_out.is_empty() {
            let visibility = crate::visibility::bodies(self.input.ir, selection, ctx)?;
            for row in &mut body_out {
                if row.visible != Some(false) {
                    row.visible = visibility
                        .get(row.body.as_str())
                        .copied()
                        .unwrap_or(row.visible);
                }
            }
        }
        if let Some(space) = space.as_ref().filter(|space| space.placed()) {
            let placement = RowPlacement::Occurrence {
                occurrence: space.report.occurrence.clone(),
            };
            stamp_placement(
                &placement,
                &mut body_out,
                &mut face_out,
                &mut edge_out,
                &mut surface_out,
            );
        }

        let rows = Rows {
            bodies: &body_out,
            faces: &face_out,
            edges: &edge_out,
            surfaces: &surface_out,
            body_level,
            unplaced: space
                .as_ref()
                .and_then(crate::occurrence::Space::unavailable),
        };
        let document = Self::document(
            &rows,
            orientation_of_faces(&faces),
            &pass,
            [
                if body_level {
                    body_rows
                        .iter()
                        .map(|body| self.owners.body_faces(body.id.as_str()).count())
                        .sum()
                } else {
                    face_out.len()
                },
                if body_level {
                    body_rows
                        .iter()
                        .map(|body| self.owners.body_edges(body.id.as_str()).count())
                        .sum()
                } else {
                    edge_out.len()
                },
            ],
        );
        self.finish_report(
            space.map(|space| space.report),
            body_out,
            face_out,
            edge_out,
            surface_out,
            document,
        )
    }

    fn measure_instances(
        &self,
        ctx: &DecodeContext<'_>,
        selection: &Selection,
        instances: Result<
            Vec<crate::instances::PlacedInstance<'ir>>,
            crate::instances::EnumerationFailure,
        >,
        body_level: bool,
        face_rows: &BTreeSet<&'ir str>,
        edge_rows: &BTreeSet<&'ir str>,
    ) -> Result<MeasureReport, MeasureError> {
        type PlacementKey<'a> = (&'a str, [[u64; 4]; 3]);
        struct BodySelection<'a> {
            body: &'a cadmpeg_ir::topology::Body,
            body_rows: Vec<&'a cadmpeg_ir::topology::Body>,
            face_rows: BTreeSet<&'a str>,
            edge_rows: BTreeSet<&'a str>,
            surface_ids: BTreeSet<&'a str>,
            needed_faces: BTreeSet<&'a str>,
            needed_edges: BTreeSet<&'a str>,
        }

        let enumerated = match instances {
            Ok(enumerated) => enumerated,
            Err(failure) => {
                let unplaced =
                    Unavailable::new(failure.reason, failure.entity.as_deref(), failure.message);
                let pass = self.pass_items(0, "measurement pass allowance")?;
                let rows = Rows {
                    bodies: &[],
                    faces: &[],
                    edges: &[],
                    surfaces: &[],
                    body_level,
                    unplaced: Some(&unplaced),
                };
                let document = Self::document(&rows, DocumentOrientation::default(), &pass, [0, 0]);
                return self.finish_report(
                    None,
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    Vec::new(),
                    document,
                );
            }
        };

        let all_edges = selection.all_edges || selection.edges.is_empty();
        let selected_edges: BTreeSet<_> = selection
            .edges
            .iter()
            .map(cadmpeg_ir::ids::EdgeId::as_str)
            .collect();
        let selected_surfaces: BTreeSet<&str> = selection
            .surfaces
            .iter()
            .map(cadmpeg_ir::ids::SurfaceId::as_str)
            .collect();
        let face_level = selection.face_level();
        let edge_level = selection.edge_level();
        let surface_level = selection.surface_level();

        let key_of = |body: &'ir str, transform: &Transform| -> PlacementKey<'ir> {
            (
                body,
                transform.affine_rows().map(|row| row.map(f64::to_bits)),
            )
        };

        let mut per_body: FastMap<&'ir str, BodySelection<'ir>> = fast_map();
        let mut unique_keys: Vec<(PlacementKey<'ir>, Transform)> = Vec::new();
        let mut seen_keys: FastMap<PlacementKey<'ir>, usize> = fast_map();
        let mut total_items = 0_usize;

        for instance in &enumerated {
            let body_id = instance.body.as_str();
            let selection_for_body = match per_body.entry(body_id) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let Some(body) = self.owners.body(body_id) else {
                        continue;
                    };
                    let body_faces: BTreeSet<&'ir str> = if face_level {
                        self.owners
                            .body_faces(body_id)
                            .filter(|id| face_rows.contains(id))
                            .collect()
                    } else {
                        BTreeSet::new()
                    };
                    let body_edges: BTreeSet<&'ir str> = if edge_level {
                        self.owners
                            .body_edges(body_id)
                            .filter(|id| {
                                edge_rows.contains(id) || all_edges || selected_edges.contains(id)
                            })
                            .collect()
                    } else {
                        BTreeSet::new()
                    };
                    let body_surfaces: BTreeSet<&'ir str> = if surface_level {
                        self.owners
                            .body_faces(body_id)
                            .filter_map(|face_id| self.owners.face(face_id))
                            .map(|face| face.surface.as_str())
                            .filter(|surface| selected_surfaces.contains(surface))
                            .collect()
                    } else {
                        BTreeSet::new()
                    };
                    let body_vec = if body_level { vec![body] } else { Vec::new() };
                    let (needed_faces, needed_edges) =
                        self.needed_entities(&body_vec, &body_faces, &body_edges);
                    entry.insert(BodySelection {
                        body,
                        body_rows: body_vec,
                        face_rows: body_faces,
                        edge_rows: body_edges,
                        surface_ids: body_surfaces,
                        needed_faces,
                        needed_edges,
                    })
                }
            };
            let has_work = !selection_for_body.body_rows.is_empty()
                || !selection_for_body.face_rows.is_empty()
                || !selection_for_body.edge_rows.is_empty()
                || !selection_for_body.surface_ids.is_empty();
            if !has_work {
                continue;
            }
            let key = key_of(body_id, &instance.placement);
            if let std::collections::hash_map::Entry::Vacant(entry) = seen_keys.entry(key) {
                let items =
                    selection_for_body.needed_faces.len() + selection_for_body.needed_edges.len();
                total_items = total_items.checked_add(items).ok_or_else(|| {
                    ResourceLimit::budget_exceeded(
                        ResourceDimension::Entities,
                        0,
                        u64::MAX,
                        0,
                        "measurement pass allowance",
                    )
                })?;
                entry.insert(unique_keys.len());
                unique_keys.push((key, instance.placement));
            }
        }

        let pass = self.pass_items(total_items, "measurement pass allowance")?;
        let mut templates: Vec<SubsetMeasures<'ir>> = Vec::with_capacity(unique_keys.len());
        for ((body_id, _), occ_transform) in &unique_keys {
            let spec = &per_body[body_id];
            let (body_composed, placement) =
                compose_body_placement(spec.body, Some(occ_transform))?;
            let mut composed = crate::fast_map_with_capacity(1);
            composed.insert(*body_id, body_composed);
            let mut placements = crate::fast_map_with_capacity(1);
            placements.insert(*body_id, placement);
            let scope = BTreeSet::from([*body_id]);
            let subset = self.measure_subset(
                ctx,
                &pass,
                SubsetInput {
                    selection,
                    body_rows: &spec.body_rows,
                    face_rows: &spec.face_rows,
                    edge_rows: &spec.edge_rows,
                    needed_faces: spec.needed_faces.clone(),
                    needed_edges: spec.needed_edges.clone(),
                    surface_ids: spec.surface_ids.clone(),
                    surface_scope: Some(&scope),
                    placed: true,
                    composed: &composed,
                    placements: &placements,
                    edge_body_override: Some(*body_id),
                    reads: None,
                },
            )?;
            templates.push(subset);
        }

        let mut body_out = Vec::new();
        let mut face_out = Vec::new();
        let mut edge_out = Vec::new();
        let mut surface_out = Vec::new();
        let mut emitted_surfaces: BTreeSet<&'ir str> = BTreeSet::new();
        let mut orientation_sets = OrientationSets::default();

        for instance in &enumerated {
            let body_id = instance.body.as_str();
            let key = key_of(body_id, &instance.placement);
            let Some(&index) = seen_keys.get(&key) else {
                continue;
            };
            let template = &templates[index];
            let placement = RowPlacement::Instance {
                chain: instance
                    .chain
                    .iter()
                    .map(|id| id.as_str().to_owned())
                    .collect(),
            };
            let mut bodies = template.body_out.clone();
            for row in &mut bodies {
                row.placement = placement.clone();
                if row.visible != Some(false) {
                    row.visible = crate::visibility::body_instance(
                        self.input.ir,
                        instance.body,
                        &instance.chain,
                        ctx,
                    )?;
                }
            }
            let mut faces = template.face_out.clone();
            let mut edges = template.edge_out.clone();
            let mut surfaces = template.surface_out.clone();
            for surface in &surfaces {
                if let Some(id) = self.owners.surface(&surface.surface) {
                    emitted_surfaces.insert(id.id.as_str());
                }
            }
            stamp_placement(&placement, &mut [], &mut faces, &mut edges, &mut surfaces);
            body_out.extend(bodies);
            face_out.extend(faces);
            edge_out.extend(edges);
            surface_out.extend(surfaces);
            orientation_sets.record(&template.faces);
        }

        if surface_level {
            let empty_scope: BTreeSet<&'ir str> = BTreeSet::new();
            let empty_composed: FastMap<&'ir str, Option<Transform>> = fast_map();
            let empty_placements: FastMap<&'ir str, Outcome<Placement>> = fast_map();
            let unused = SurfaceInput {
                owners: &self.owners,
                fidelity: self.input.fidelity,

                scope: Some(&empty_scope),
                transform: &|body: &str| empty_composed.get(body).copied().flatten(),
                placement: &|body: Option<&str>| {
                    body.and_then(|body| empty_placements.get(body))
                        .cloned()
                        .unwrap_or(Ok(Placement::identity()))
                },
            };
            for id in selected_surfaces {
                if !emitted_surfaces.contains(id) {
                    if let Some(surface) = self.owners.surface(id) {
                        surface_out.push(unused.row(surface)?);
                    }
                }
            }
        }

        let rows = Rows {
            bodies: &body_out,
            faces: &face_out,
            edges: &edge_out,
            surfaces: &surface_out,
            body_level,
            unplaced: None,
        };
        let counts = if body_level {
            [
                body_out.iter().map(|body| *body.faces()).sum(),
                body_out.iter().map(|body| *body.edges()).sum(),
            ]
        } else {
            [face_out.len(), edge_out.len()]
        };
        let document = Self::document(&rows, orientation_sets.finish(), &pass, counts);
        self.finish_report(None, body_out, face_out, edge_out, surface_out, document)
    }

    fn measure_subset(
        &self,
        ctx: &DecodeContext<'_>,
        pass: &PassAllowance,
        input: SubsetInput<'_, 'ir>,
    ) -> Result<SubsetMeasures<'ir>, MeasureError> {
        let SubsetInput {
            selection,
            body_rows,
            face_rows,
            edge_rows,
            mut needed_faces,
            needed_edges,
            surface_ids,
            surface_scope,
            placed,
            composed,
            placements,
            edge_body_override,
            reads,
        } = input;
        let placement_of = |body: Option<&str>| -> Outcome<Placement> {
            body.and_then(|body| placements.get(body))
                .cloned()
                .unwrap_or(Ok(Placement::identity()))
        };

        let surfaces = SurfaceInput {
            owners: &self.owners,
            fidelity: self.input.fidelity,

            scope: surface_scope,
            transform: &|body: &str| composed.get(body).copied().flatten(),
            placement: &placement_of,
        };
        let mut surface_out: Vec<SurfaceMeasures> = Vec::new();
        for id in surface_ids.into_iter().filter(|_| placed) {
            if let Some(surface) = self.owners.surface(id) {
                surface_out.push(surfaces.row(surface)?);
            }
        }

        let owners = &self.owners;
        let index: &cadmpeg_ir::index::ModelIndex<'ir> = &self.owners.index;
        let needed_edges: Vec<(&'ir str, &'ir Edge)> = needed_edges
            .into_iter()
            .filter_map(|edge_id| owners.edge(edge_id).map(|edge| (edge_id, edge)))
            .collect();
        let measured_edges = measured_in_order(
            ctx,
            pass,
            ItemKind::Edge,
            cadmpeg_core::parallelism(),
            &needed_edges,
            |ctx, slice, &(edge_id, edge)| {
                let eval = Eval {
                    ctx,
                    index,
                    work: slice,
                };
                let placement =
                    placement_of(edge_body_override.or_else(|| owners.edge_body(edge_id)));
                measure_edge(&eval, owners, edge, &placement, Work::Row)
            },
        )?;
        let mut edges: FastMap<&'ir str, EdgeGeometry<'ir>> =
            crate::fast_map_with_capacity(needed_edges.len());
        for (&(edge_id, _), (geometry, _)) in needed_edges.iter().zip(measured_edges) {
            edges.insert(edge_id, geometry);
        }

        let flux_bodies: BTreeSet<&'ir str> = needed_faces
            .iter()
            .filter_map(|face| self.owners.face(face))
            .filter_map(|face| self.owners.face_body(face))
            .collect();
        let mut flux_origins: FastMap<&'ir str, cadmpeg_ir::math::Point3> =
            crate::fast_map_with_capacity(flux_bodies.len());
        for id in flux_bodies {
            flux_origins.insert(id, self.flux_origin(id, &edges, &placement_of(Some(id))));
        }
        let fidelity = self.input.fidelity;
        let measure_face = |need_flux: bool,
                            ctx: &DecodeContext<'_>,
                            slice: &ItemBudget<'_>,
                            &(face_id, face): &(&'ir str, &'ir Face)| {
            let body = owners.face_body(face);
            let eval = Eval {
                ctx,
                index,
                work: slice,
            };
            let input = FaceInput {
                work: if face_rows.contains(face_id) {
                    Work::Row
                } else {
                    Work::Body
                },
                owners,
                edges: &edges,
                fidelity,
                body,
                placement: placement_of(body),
                flux_origin: body
                    .filter(|_| need_flux)
                    .and_then(|body| flux_origins.get(body).copied()),
            };
            input.measure(&eval, face)
        };
        let workers = cadmpeg_core::parallelism();
        let mut faces: FastMap<&'ir str, FaceResult<'ir>> =
            crate::fast_map_with_capacity(needed_faces.len());
        for body in body_rows {
            let id = body.id.as_str();
            let Some(&body_reads) = reads.and_then(|reads| reads.get(id)) else {
                continue;
            };
            if body_reads.every {
                continue;
            }
            let body_faces: Vec<(&'ir str, &'ir Face)> = owners
                .body_faces(id)
                .filter(|face_id| needed_faces.remove(face_id))
                .filter_map(|face_id| owners.face(face_id).map(|face| (face_id, face)))
                .collect();
            let cut = FaceCut::new(body_reads, owners, &edges, body, &body_faces);
            let measured = measured_until(
                ctx,
                pass,
                ItemKind::Face,
                workers,
                &body_faces,
                |ctx, slice, item| measure_face(cut.needs_flux(item.1), ctx, slice, item),
                cut.clone(),
            )?;
            let cut = cut.read_all(
                body_faces
                    .iter()
                    .zip(measured.iter().map(|(result, _)| result)),
            );
            let read = measured.len();
            for (&(face_id, _), (result, _)) in body_faces.iter().zip(measured) {
                faces.insert(face_id, result);
            }
            if read < body_faces.len() && !cut.witnessed().is_empty() {
                measure_witness_neighbourhood(
                    owners,
                    &edges,
                    cut.witnessed(),
                    &mut faces,
                    |missing| {
                        let measured = measured_until_weighted(
                            MeasureRun {
                                ctx,
                                pass,
                                kind: ItemKind::Face,
                                workers,
                            },
                            missing,
                            |&(_, face)| face_weight(owners, face),
                            |ctx, slice, item| {
                                measure_face(cut.needs_flux(item.1), ctx, slice, item)
                            },
                            Every,
                        )?;
                        Ok(measured.into_iter().map(|(result, _)| result).collect())
                    },
                )?;
            }
            if read < body_faces.len() && cut.needs_closure() {
                let placement = placement_of(Some(id)).ok();
                let remaining: Vec<_> = body_faces[read..]
                    .iter()
                    .copied()
                    .filter(|(id, _)| !faces.contains_key(id))
                    .filter(|(_, face)| {
                        placement
                            .is_some_and(|body| crate::face::can_open_shell(owners, face, body))
                    })
                    .collect();
                let measured = measured_faces_in_order(
                    ctx,
                    pass,
                    workers,
                    &remaining,
                    |&(_, face)| face_weight(owners, face),
                    |ctx, slice, item| measure_face(false, ctx, slice, item),
                )?;
                for (&(id, _), (result, _)) in remaining.iter().zip(measured) {
                    faces.insert(id, result);
                }
            }
        }
        let needed_faces: Vec<(&'ir str, &'ir Face)> =
            faces_by_inverted_boundary(owners, &needed_faces)
                .into_iter()
                .filter_map(|face_id| owners.face(face_id).map(|face| (face_id, face)))
                .collect();
        let measured_faces = measured_faces_in_order(
            ctx,
            pass,
            workers,
            &needed_faces,
            |&(_, face)| face_weight(owners, face),
            |ctx, slice, item| measure_face(true, ctx, slice, item),
        )?;
        for (&(face_id, _), (result, _)) in needed_faces.iter().zip(measured_faces) {
            faces.insert(face_id, result);
        }
        let witness_slice = pass.face_slice();
        WitnessInput {
            owners: &self.owners,
            edges: &edges,
            pass,
            eval: Eval {
                ctx,
                index: &self.owners.index,
                work: &witness_slice,
            },
            placements,
        }
        .run(&mut faces)?;
        if let Some(limit) = ctx.resource_refusal() {
            return Err(limit.into());
        }

        let face_out: Vec<FaceMeasures> = face_rows
            .iter()
            .filter_map(|id| faces.get(id))
            .filter(|result| filter_matches(selection, result))
            .map(|result| result.row.as_ref().clone())
            .collect();
        let edge_out: Vec<EdgeMeasures> = edge_rows
            .iter()
            .filter_map(|id| edges.get(id))
            .map(|geometry| geometry.row(&self.owners, self.input.fidelity))
            .collect();
        let bodies = BodyInput {
            owners: &self.owners,
            faces: &faces,
            edges: &edges,
            origins: &flux_origins,
            placements,
            density: self.options.density,
        };
        let body_out: Vec<BodyMeasures> = body_rows.iter().map(|body| bodies.row(body)).collect();
        Ok(SubsetMeasures {
            body_out,
            face_out,
            edge_out,
            surface_out,
            faces,
        })
    }

    fn finish_report(
        &self,
        occurrence: Option<crate::report::OccurrenceMeasures>,
        body_out: Vec<BodyMeasures>,
        face_out: Vec<FaceMeasures>,
        edge_out: Vec<EdgeMeasures>,
        surface_out: Vec<SurfaceMeasures>,
        document: DocumentMeasures,
    ) -> Result<MeasureReport, MeasureError> {
        let mut caveats = Vec::new();
        if self.input.fidelity.is_none() {
            caveats.push(Caveat::new(
                CaveatCode::MeasureProvenanceNotRecorded,
                None,
                "the document carries no decode sidecar; source exactness is not recorded",
            ));
        }
        if !self.input.geometry_transferred {
            caveats.push(Caveat::new(
                CaveatCode::MeasureGeometryNotTransferred,
                None,
                "the decode transferred no geometry",
            ));
        }
        caveats.sort();
        let losses = if self.input.ir.scope().model {
            Vec::new()
        } else {
            vec![MeasureLossCode::OutputEmpty
                .note("the document's scope holds no model class, so the pass measured no body")]
        };
        let report = MeasureReport {
            occurrence,
            tolerances: ReportTolerances {
                linear: self.input.ir.tolerances.linear.get(),
                angular: self.input.ir.tolerances.angular.get(),
            },
            caveats,
            bodies: body_out,
            faces: face_out,
            edges: edge_out,
            surfaces: surface_out,
            document,
            losses,
        };
        match self.options.strictness.first_refused(&report.losses, false) {
            None => Ok(report),
            Some(entry) => Err(MeasureError::StrictRejected {
                report: Box::new(report),
                entry,
            }),
        }
    }

    /// One pass allowance of the options' work profile for every face and
    /// edge of the document; `operation` names it in the limit.
    fn pass(&self, operation: &'static str) -> Result<PassAllowance, ResourceLimit> {
        let geometry = &self.input.ir.geometry;
        let items = geometry.faces.len() + geometry.edges.len();
        self.pass_items(items, operation)
    }

    fn pass_items(
        &self,
        items: usize,
        operation: &'static str,
    ) -> Result<PassAllowance, ResourceLimit> {
        let allowance = self.options.work.pass_allowance(items).ok_or_else(|| {
            ResourceLimit::budget_exceeded(
                ResourceDimension::Entities,
                0,
                cadmpeg_core::decode::u64_from_index(items),
                0,
                operation,
            )
        })?;
        Ok(PassAllowance::new(allowance))
    }

    /// The placement of each body from its own transform.
    fn body_placements(&self) -> Result<FastMap<&'ir str, Outcome<Placement>>, ResourceLimit> {
        let mut placements = crate::fast_map_with_capacity(self.input.ir.geometry.bodies.len());
        for body in &self.input.ir.geometry.bodies {
            let placement = match body.transform {
                Some(transform) => settle(Placement::of(transform)),
                None => Ok(Ok(Placement::identity())),
            }?;
            placements.insert(body.id.as_str(), placement);
        }
        Ok(placements)
    }

    /// A face whose region may rest on its declared orientation needs witnesses from its whole shell.
    fn witness_shell(&self, face: &str) -> Option<&'ir cadmpeg_ir::ids::ShellId> {
        let face = self.owners.face(face)?;
        let settled = self
            .owners
            .surface(face.surface.as_str())
            .is_some_and(|surface| {
                matches!(
                    &surface.geometry,
                    cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(_)
                            | cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(_)
                            | cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cone(_)
                    )
                )
            });
        (!settled).then_some(&face.shell)
    }

    /// The reference point of a body's fluxes: the centre of the box of its
    /// edges and vertices, else of its faces' whole carriers, else the
    /// origin. No orientation reading enters it, so every reading of the
    /// body uses the same point.
    fn flux_origin(
        &self,
        body: &str,
        edges: &FastMap<&'ir str, EdgeGeometry<'ir>>,
        placement: &Outcome<Placement>,
    ) -> cadmpeg_ir::math::Point3 {
        let union =
            |aabb: Option<Aabb>, other: Aabb| Some(aabb.map_or(other, |aabb| aabb.union(other)));
        let mut aabb: Option<Aabb> = None;
        for edge in self.owners.body_edges(body) {
            if let Some(Ok(curve_box)) = edges.get(edge).map(|geometry| &geometry.bbox) {
                aabb = union(aabb, curve_box.aabb);
            }
        }
        if let Ok(placement) = placement {
            for point in self.owners.body_vertex_points(body) {
                aabb = union(aabb, Aabb::of_point(placement.point(point)));
            }
            if aabb.is_none() {
                for face in self.owners.body_faces(body) {
                    if let Some(carrier_box) = self.carrier_box(face, *placement) {
                        aabb = union(aabb, carrier_box);
                    }
                }
            }
        }
        aabb.map_or(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0), |aabb| {
            let [low, high] = [aabb.min_point(), aabb.max_point()];
            cadmpeg_ir::math::Point3::new(
                low.x.midpoint(high.x),
                low.y.midpoint(high.y),
                low.z.midpoint(high.z),
            )
        })
    }

    /// The box of a face's whole carrier: the critical points of a sphere
    /// or torus, the control net of a NURBS carrier, the vertices of a
    /// polygonal carrier.
    fn carrier_box(&self, face: &str, placement: Placement) -> Option<Aabb> {
        let face = self.owners.face(face)?;
        let surface = self.owners.surface(face.surface.as_str())?;
        let carrier = Carrier::resolve_in(&self.owners, surface, placement).ok()?;
        if let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Polygonal(mesh)) = carrier.leaf {
            return mesh
                .vertices()
                .iter()
                .map(|vertex| Aabb::of_point(carrier.placement.point(vertex.get())))
                .reduce(Aabb::union);
        }
        let chart = carrier.chart().ok()?;
        match chart {
            Chart::Nurbs(nurbs) => nurbs.control_hull().ok(),
            other => other.critical_box(),
        }
    }

    /// The body scope, or `None` for every body. With an occurrence, the
    /// scope is the bodies of its subtree, and empty when its space has no
    /// rows.
    fn scope(
        &self,
        selection: &Selection,
        space: Option<&crate::occurrence::Space<'ir>>,
    ) -> Result<Option<BTreeSet<&'ir str>>, MeasureError> {
        let outside = |entity: &str| match space {
            Some(space) => MeasureError::OutsideOccurrence {
                entity: entity.to_owned(),
                occurrence: space.report.occurrence.clone(),
            },
            None => MeasureError::OutsideScope {
                entity: entity.to_owned(),
            },
        };
        let mut scope = BTreeSet::new();
        for body in &selection.bodies {
            let Some(body) = self.owners.body(body.as_str()) else {
                return Err(MeasureError::UnknownEntity {
                    arena: "geometry.bodies",
                    id: body.as_str().to_owned(),
                });
            };
            if space.is_some_and(|space| !space.bodies.contains(body.id.as_str())) {
                return Err(outside(body.id.as_str()));
            }
            scope.insert(body.id.as_str());
        }
        let scope = match space {
            Some(space) if scope.is_empty() => Some(space.bodies.clone()),
            Some(_) => Some(scope),
            None => (!scope.is_empty()).then_some(scope),
        };
        for face in &selection.faces {
            let Some(record) = self.owners.face(face.as_str()) else {
                return Err(MeasureError::UnknownEntity {
                    arena: "geometry.faces",
                    id: face.as_str().to_owned(),
                });
            };
            if let Some(scope) = &scope {
                if !self
                    .owners
                    .face_body(record)
                    .is_some_and(|body| scope.contains(body))
                {
                    return Err(outside(face.as_str()));
                }
            }
        }
        for surface in &selection.surfaces {
            if self.owners.surface(surface.as_str()).is_none() {
                return Err(MeasureError::UnknownEntity {
                    arena: "geometry.surfaces",
                    id: surface.as_str().to_owned(),
                });
            }
            if let Some(scope) = &scope {
                let used = self
                    .owners
                    .surface_faces
                    .get(surface.as_str())
                    .into_iter()
                    .flatten()
                    .any(|face| {
                        self.owners
                            .face_body(face)
                            .is_some_and(|body| scope.contains(body))
                    });
                if !used {
                    return Err(outside(surface.as_str()));
                }
            }
        }
        for edge in &selection.edges {
            if self.owners.edge(edge.as_str()).is_none() {
                return Err(MeasureError::UnknownEntity {
                    arena: "geometry.edges",
                    id: edge.as_str().to_owned(),
                });
            }
            if let Some(scope) = &scope {
                if !self
                    .owners
                    .edge_body(edge.as_str())
                    .is_some_and(|body| scope.contains(body))
                {
                    return Err(outside(edge.as_str()));
                }
            }
        }
        if space.is_some_and(|space| !space.placed()) {
            return Ok(Some(BTreeSet::new()));
        }
        Ok(scope)
    }

    fn document(
        rows: &Rows<'_>,
        orientation: DocumentOrientation,
        pass: &PassAllowance,
        counts: [usize; 2],
    ) -> DocumentMeasures {
        let Rows {
            bodies,
            faces,
            edges,
            surfaces,
            body_level,
            unplaced,
        } = *rows;
        let mut histogram = Histogram::default();
        if let Some(unplaced) = unplaced {
            histogram.count(unplaced);
        }
        for body in bodies {
            body.visit(&mut histogram);
        }
        for face in faces {
            face.visit(&mut histogram);
        }
        for edge in edges {
            edge.visit(&mut histogram);
        }
        for surface in surfaces {
            surface.visit(&mut histogram);
        }
        let (area, bbox, closed_volume) = match unplaced {
            Some(unplaced) if body_level => (
                Some(Quantity::Unavailable(unplaced.recast())),
                Some(Quantity::Unavailable(unplaced.recast())),
                Some(Quantity::Unavailable(unplaced.recast())),
            ),
            _ if body_level && !bodies.is_empty() => (
                Some(total_area(bodies)),
                Some(union_box(bodies)),
                bodies
                    .iter()
                    .any(|body| body.volume.is_some())
                    .then(|| total_volume(bodies)),
            ),
            _ => (None, None, None),
        };
        DocumentMeasures {
            bodies: bodies.len(),
            faces: counts[0],
            edges: counts[1],
            surfaces: surfaces.len(),
            area,
            closed_volume,
            bbox,
            orientation,
            unavailable: histogram.0,
            work: WorkReport {
                allowance: pass.allowance(),
                used: pass.used(),
                exhausted: pass.exhausted(),
            },
        }
    }
}

struct SubsetInput<'a, 'ir> {
    selection: &'a Selection,
    body_rows: &'a [&'ir cadmpeg_ir::topology::Body],
    face_rows: &'a BTreeSet<&'ir str>,
    edge_rows: &'a BTreeSet<&'ir str>,
    needed_faces: BTreeSet<&'ir str>,
    needed_edges: BTreeSet<&'ir str>,
    surface_ids: BTreeSet<&'a str>,
    surface_scope: Option<&'a BTreeSet<&'ir str>>,
    placed: bool,
    composed: &'a FastMap<&'ir str, Option<Transform>>,
    placements: &'a FastMap<&'ir str, Outcome<Placement>>,
    edge_body_override: Option<&'ir str>,
    reads: Option<&'a BTreeMap<&'a str, BodyReads>>,
}

struct SubsetMeasures<'ir> {
    body_out: Vec<BodyMeasures>,
    face_out: Vec<FaceMeasures>,
    edge_out: Vec<EdgeMeasures>,
    surface_out: Vec<SurfaceMeasures>,
    faces: FastMap<&'ir str, FaceResult<'ir>>,
}

#[derive(Default)]
struct OrientationSets {
    inconsistent: BTreeSet<String>,
    mixed: BTreeSet<String>,
    unconfirmed: BTreeSet<String>,
    conflict: BTreeSet<String>,
    ring_order: BTreeSet<String>,
}

impl OrientationSets {
    fn record(&mut self, face_results: &FastMap<&str, FaceResult<'_>>) {
        for result in face_results.values() {
            let face = &result.row;
            match (
                face.orientation.consistent,
                face.orientation.loop_normal,
                result.verdict,
            ) {
                (_, _, Verdict::Conflict | Verdict::Contradicted) => {}
                (Some(false), NormalReading::Mixed, _) => {
                    self.mixed.insert(face.face.clone());
                }
                (Some(false), _, _) => {
                    self.inconsistent.insert(face.face.clone());
                }
                _ => {}
            }
            match result.verdict {
                Verdict::Unconfirmed => {
                    self.unconfirmed.insert(face.face.clone());
                }
                Verdict::Conflict | Verdict::Contradicted => {
                    self.conflict.insert(face.face.clone());
                }
                Verdict::Settled | Verdict::Confirmed => {}
            }
            if face.measures.loops.iter().any(|entry| {
                matches!(
                    entry.listed_order,
                    Some(ListedOrder::Reversed | ListedOrder::Other)
                )
            }) {
                self.ring_order.insert(face.face.clone());
            }
        }
    }

    fn finish(self) -> DocumentOrientation {
        DocumentOrientation {
            inconsistent: self.inconsistent.into_iter().collect(),
            mixed: self.mixed.into_iter().collect(),
            unconfirmed: self.unconfirmed.into_iter().collect(),
            conflict: self.conflict.into_iter().collect(),
            ring_order: self.ring_order.into_iter().collect(),
        }
    }
}

fn orientation_of_faces(face_results: &FastMap<&str, FaceResult<'_>>) -> DocumentOrientation {
    let mut sets = OrientationSets::default();
    sets.record(face_results);
    sets.finish()
}

fn compose_body_placement(
    body: &cadmpeg_ir::topology::Body,
    world: Option<&Transform>,
) -> Result<(Option<Transform>, Outcome<Placement>), ResourceLimit> {
    let placed = match (world, body.transform) {
        (None, transform) => Ok(transform),
        (Some(world), transform) => world
            .compose(transform.unwrap_or_else(Transform::identity))
            .map(Some),
    };
    let composed = placed
        .as_ref()
        .ok()
        .copied()
        .flatten()
        .filter(|transform| *transform != Transform::identity());
    let placement = match placed {
        Ok(Some(transform)) => settle(Placement::of(transform))?,
        Ok(None) => Ok(Placement::identity()),
        Err(_) => Err(Missing {
            reason: crate::reason::UnavailableReason::PlacementNonFinite,
            entity: Some(body.id.as_str().to_owned()),
            message: "the occurrence placement and the body transform do not \
                      compose to a finite placement"
                .to_owned(),
        }),
    };
    Ok((composed, placement))
}

fn stamp_placement(
    placement: &RowPlacement,
    body_out: &mut [BodyMeasures],
    face_out: &mut [FaceMeasures],
    edge_out: &mut [EdgeMeasures],
    surface_out: &mut [SurfaceMeasures],
) {
    for row in body_out {
        row.placement = placement.clone();
    }
    for row in face_out {
        row.placement = placement.clone();
    }
    for row in edge_out {
        row.placement = placement.clone();
    }
    for row in surface_out {
        if row.placement == (RowPlacement::Model {}) {
            row.placement = placement.clone();
        }
    }
}

/// The rows one pass emits.
#[derive(Clone, Copy)]
struct Rows<'a> {
    bodies: &'a [BodyMeasures],
    faces: &'a [FaceMeasures],
    edges: &'a [EdgeMeasures],
    surfaces: &'a [SurfaceMeasures],
    body_level: bool,
    /// Why the occurrence space has no rows.
    unplaced: Option<&'a Unavailable<()>>,
}

/// Whether a face row passes the kind and radius filters.
fn filter_matches(selection: &Selection, result: &FaceResult<'_>) -> bool {
    let filter = &selection.face_filter;
    if !filter.kinds.is_empty() && !filter.kinds.contains(&result.row.carrier.kind) {
        return false;
    }
    match &filter.radius {
        None => true,
        Some(range) => result
            .radius
            .is_some_and(|radius| range.contains(radius, result.tau)),
    }
}

fn total_area(bodies: &[BodyMeasures]) -> Quantity<Scalar> {
    total(
        bodies,
        |body| body.area.as_ref(),
        Unit::SquareMillimeter,
        "area",
    )
}

fn total_volume(bodies: &[BodyMeasures]) -> Quantity<Scalar> {
    total(
        bodies,
        |body| body.volume.as_ref(),
        Unit::CubicMillimeter,
        "volume",
    )
}

/// The curve poles of a face's coedges that have no pcurve and must invert
/// onto its NURBS surface. Zero for a face on an analytic carrier.
fn inverted_boundary_poles(owners: &Owners<'_, '_>, face: &cadmpeg_ir::topology::Face) -> usize {
    let on_nurbs = owners
        .surface(face.surface.as_str())
        .is_some_and(|surface| {
            matches!(
                surface.geometry.solved(),
                Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(_))
            )
        });
    if !on_nurbs {
        return 0;
    }
    face.loops
        .stated()
        .filter_map(|id| owners.loop_(id.as_str()))
        .flat_map(cadmpeg_ir::topology::Loop::coedges)
        .filter_map(|id| owners.coedge(id.as_str()))
        .filter(|coedge| coedge.pcurves.is_empty())
        .filter_map(|coedge| owners.edge(coedge.edge.as_str()))
        .filter_map(|edge| owners.curve(edge.curve()?.as_str()))
        .map(|curve| match curve.geometry.solved() {
            Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(nurbs)) => nurbs.pole_count(),
            _ => 1,
        })
        .sum()
}

/// The order faces draw their slices: fewest inverted boundary poles first,
/// so that the costliest boundaries cannot take the allowance of the others.
fn faces_by_inverted_boundary<'ir>(
    owners: &Owners<'_, 'ir>,
    faces: &BTreeSet<&'ir str>,
) -> Vec<&'ir str> {
    let mut order: Vec<&'ir str> = faces.iter().copied().collect();
    order.sort_by_cached_key(|id| {
        owners
            .face(id)
            .map_or(0, |face| inverted_boundary_poles(owners, face))
    });
    order
}

/// `measure` of every item in order, each under the slice of `kind` it
/// draws from `pass`, with whether that slice ran out
/// ([`measured_until`]).
fn measured_in_order<'i, I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    pass: &PassAllowance,
    kind: ItemKind,
    workers: usize,
    items: &'i [I],
    measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
) -> Result<Vec<(T, bool)>, ResourceLimit> {
    measured_until(ctx, pass, kind, workers, items, measure, Every)
}

/// [`measured_in_order`] for faces, prioritizing heavier carriers within
/// guaranteed-safe prefix waves.
pub(super) fn measured_faces_in_order<'i, I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    pass: &PassAllowance,
    workers: usize,
    items: &'i [I],
    weigh: impl Fn(&I) -> u64,
    measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
) -> Result<Vec<(T, bool)>, ResourceLimit> {
    measured_until_weighted(
        MeasureRun {
            ctx,
            pass,
            kind: ItemKind::Face,
            workers,
        },
        items,
        weigh,
        measure,
        Every,
    )
}

/// O(1) carrier-cost weight for ordering faces within guaranteed-safe waves.
pub(super) fn face_weight(owners: &Owners<'_, '_>, face: &Face) -> u64 {
    try_face_weight(owners, face).unwrap_or(1)
}

fn try_face_weight(owners: &Owners<'_, '_>, face: &Face) -> Option<u64> {
    use cadmpeg_ir::geometry::nurbs::NurbsPoleGrid;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    let mut loop_coedge_count = 0_u64;
    let mut inverted_coedge_count = 0_u64;
    for id in face.loops.stated() {
        if let Some(face_loop) = owners.loop_(id.as_str()) {
            for coedge_id in face_loop.coedges() {
                loop_coedge_count = loop_coedge_count.checked_add(1)?;
                if owners
                    .coedge(coedge_id.as_str())
                    .is_some_and(|coedge| coedge.pcurves.is_empty())
                {
                    inverted_coedge_count = inverted_coedge_count.checked_add(1)?;
                }
            }
        }
    }
    let inv_factor = 1_u64.checked_add(inverted_coedge_count.checked_mul(4)?)?;
    let Some(surface) = owners.surface(face.surface.as_str()) else {
        return Some(1);
    };
    match &surface.geometry {
        SurfaceGeometry::Procedural { construction, .. } => {
            let base = match owners
                .procedural_surface(construction.as_str())
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
            {
                Some(ProceduralSurfaceDefinition::Blend(blend)) if blend.native().is_none() => {
                    let mut heavy_supports = 0_usize;
                    for support in blend.supports().iter().flatten() {
                        let is_heavy = match owners
                            .surface(support.surface.as_str())
                            .map(|s| &s.geometry)
                        {
                            Some(SurfaceGeometry::Procedural { .. }) => true,
                            Some(SurfaceGeometry::Solved(solved)) => {
                                let mut s = solved;
                                let mut depth = 0_usize;
                                while let SolvedSurfaceGeometry::Transformed(placed) = s {
                                    depth += 1;
                                    if depth > 64 {
                                        break;
                                    }
                                    s = placed.basis();
                                }
                                matches!(s, SolvedSurfaceGeometry::Nurbs(_))
                            }
                            None => false,
                        };
                        if is_heavy {
                            heavy_supports += 1;
                        }
                    }
                    match heavy_supports {
                        2 => 4_000_000_u64,
                        1 => 2_000_000_u64,
                        _ => 500_000_u64,
                    }
                }
                _ => 500_000_u64,
            };
            base.checked_add(loop_coedge_count)?.checked_mul(inv_factor)
        }
        SurfaceGeometry::Solved(solved) => {
            let mut solved: &SolvedSurfaceGeometry = solved;
            let mut depth = 0_usize;
            while let SolvedSurfaceGeometry::Transformed(placed) = solved {
                depth += 1;
                if depth > 64 {
                    return Some(1);
                }
                solved = placed.basis();
            }
            match solved {
                SolvedSurfaceGeometry::Nurbs(nurbs) => {
                    let poles = u64::try_from(nurbs.u_count())
                        .ok()?
                        .checked_mul(u64::try_from(nurbs.v_count()).ok()?)?;
                    let base = 10_000_u64
                        .checked_add(poles)?
                        .checked_add(loop_coedge_count)?;
                    let carrier = if matches!(nurbs.pole_grid(), NurbsPoleGrid::Rational { .. }) {
                        base.checked_mul(8)?
                    } else {
                        base
                    };
                    carrier.checked_mul(inv_factor)
                }
                _ => Some(1),
            }
        }
    }
}

/// The sum of one member quantity over the bodies that have it.
fn total(
    bodies: &[BodyMeasures],
    member: impl Fn(&BodyMeasures) -> Option<&Quantity<Scalar>>,
    unit: Unit,
    name: &str,
) -> Quantity<Scalar> {
    let mut sum = ReadingSum::new();
    for body in bodies {
        if let Some(quantity) = member(body) {
            sum.add(&body.body, name, quantity);
        }
    }
    sum.finish(unit, "document")
}

fn union_box(bodies: &[BodyMeasures]) -> Quantity<crate::value::BoxValue> {
    let mut union = BoxUnion::new();
    for body in bodies {
        union.add(&body.body, &body.bbox);
    }
    union.finish(None, "the document has no bounded body")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use cadmpeg_ir::ids::{EdgeId, VertexId};
    use cadmpeg_ir::topology::{BodyKind, Sense};

    use crate::owners::Owners;
    use crate::test_support::builders::Builder;

    #[test]
    fn selected_ruled_faces_need_their_whole_shell() {
        use super::{MeasureInput, MeasureOptions, MeasureSession};
        use crate::select::Selection;

        let ir = crate::integration_tests::procedural::ruled_cube();
        let measurer = MeasureSession::new(
            MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        );
        let faces = &ir.geometry.faces;
        let expected: BTreeSet<_> = faces.iter().map(|face| face.id.as_str()).collect();
        for count in [1, 2, faces.len()] {
            let rows = measurer
                .resolve_rows(&Selection {
                    faces: faces
                        .iter()
                        .take(count)
                        .map(|face| face.id.clone())
                        .collect(),
                    ..Selection::default()
                })
                .unwrap();
            assert_eq!(rows.face_rows.len(), count);
            assert_eq!(rows.needed_faces, expected);
        }
    }

    #[test]
    fn procedural_carriers_follow_selected_rows() {
        use super::{MeasureInput, MeasureOptions, MeasureSession};
        use crate::select::Selection;

        let mut ir = crate::integration_tests::procedural::ruled_cube();
        ir.geometry.surfaces[1].geometry =
            cadmpeg_ir::examples::unit_cube().unwrap().geometry.surfaces[1]
                .geometry
                .clone();
        ir.finalize();
        let ruled = &ir.geometry.faces[0];
        let analytic = &ir.geometry.faces[1];
        let edge = &ir.geometry.edges[0];
        assert!(edge.carrier.curve().is_some());
        let measurer = MeasureSession::new(
            MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        );
        let carriers = |selection: Selection| {
            let mut rows = measurer.resolve_rows(&selection).unwrap();
            if selection.face_level() {
                // Test carrier selection without shell witness expansion.
                rows.needed_faces = rows.face_rows.clone();
            }
            measurer.procedural_carriers(&rows, &selection).unwrap()
        };
        assert!(carriers(Selection {
            edges: vec![edge.id.clone()],
            ..Selection::default()
        })
        .is_empty());
        assert!(carriers(Selection {
            faces: vec![analytic.id.clone()],
            ..Selection::default()
        })
        .is_empty());
        assert_eq!(
            carriers(Selection {
                faces: vec![ruled.id.clone()],
                ..Selection::default()
            }),
            BTreeSet::from([ruled.surface.as_str()])
        );
        let expected: BTreeSet<_> = ir
            .geometry
            .surfaces
            .iter()
            .enumerate()
            .filter(|(index, _)| *index != 1)
            .map(|(_, surface)| surface.id.as_str())
            .collect();
        assert_eq!(carriers(Selection::default()), expected);
    }

    /// A square ring of line edges around `[0, 2]²` at `z`.
    fn ring(builder: &mut Builder, z: f64) -> Vec<(EdgeId, Sense)> {
        let vertices: Vec<VertexId> = [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]]
            .map(|[x, y]| builder.vertex([x, y, z]))
            .to_vec();
        (0..4)
            .map(|index| {
                (
                    builder.line(&vertices[index], &vertices[(index + 1) % 4]),
                    Sense::Forward,
                )
            })
            .collect()
    }

    fn patch(builder: &mut Builder) -> cadmpeg_ir::ids::SurfaceId {
        builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 1.0)],
                vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 2.0, 0.0], 1.0)],
            ],
        )
    }

    #[test]
    fn a_face_that_inverts_its_boundary_draws_after_those_that_do_not() {
        let mut builder = Builder::new();

        let inverted_surface = patch(&mut builder);
        let inverted_ring = ring(&mut builder, 0.0);
        let inverted = builder.face(&inverted_surface, Sense::Forward, &[inverted_ring], false);

        let plane = builder.plane([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
        let analytic_ring = ring(&mut builder, 1.0);
        let analytic = builder.face(&plane, Sense::Forward, &[analytic_ring], false);

        let whole_surface = patch(&mut builder);
        let whole = builder.face(&whole_surface, Sense::Forward, &[], false);

        let ir = builder.finish(BodyKind::Sheet);
        let owners = Owners::new(&ir);
        let ids = [&inverted, &analytic, &whole].map(cadmpeg_ir::ids::FaceId::as_str);

        let order = super::faces_by_inverted_boundary(&owners, &BTreeSet::from(ids));

        assert_eq!(order.last(), Some(&inverted.as_str()));
        assert_eq!(order.len(), 3);
        for id in [&analytic, &whole] {
            let face = owners.face(id.as_str()).unwrap();
            assert_eq!(super::inverted_boundary_poles(&owners, face), 0);
        }
    }

    #[test]
    fn face_weight_prioritizes_rational_and_inverted_nurbs_faces() {
        let mut builder = Builder::new();
        let poly_surf = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 1.0)],
                vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 2.0, 0.0], 1.0)],
            ],
        );
        let rat_surf = builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![([0.0, 0.0, 0.0], 1.0), ([0.0, 2.0, 0.0], 2.0)],
                vec![([2.0, 0.0, 0.0], 1.0), ([2.0, 2.0, 0.0], 1.0)],
            ],
        );
        let inv_ring = ring(&mut builder, 0.0);
        let poly_whole = builder.face(&poly_surf, Sense::Forward, &[], false);
        let rat_whole = builder.face(&rat_surf, Sense::Forward, &[], false);
        let rat_inv = builder.face(&rat_surf, Sense::Forward, &[inv_ring], false);
        let ir = builder.finish(BodyKind::Sheet);
        let owners = Owners::new(&ir);
        let w_poly = super::face_weight(&owners, owners.face(poly_whole.as_str()).unwrap());
        let w_rat = super::face_weight(&owners, owners.face(rat_whole.as_str()).unwrap());
        let w_inv = super::face_weight(&owners, owners.face(rat_inv.as_str()).unwrap());
        assert_eq!(w_rat, w_poly * 8);
        assert!(w_inv > w_rat);
    }
}
