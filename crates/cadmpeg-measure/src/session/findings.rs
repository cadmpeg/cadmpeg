// SPDX-License-Identifier: Apache-2.0
//! Check findings from one orientation pass.
//!
//! The pass reads the defect classes that measurement exposes and reports
//! each as a warning:
//!
//! - [`Check::RingOrder`] on a loop: the ring's coedges form one closed
//!   traversal by vertex identity in another order, several closed
//!   traversals, or none.
//! - [`Check::PcurveOrder`] on a coedge: its pcurve uses form one chain
//!   from its end to its start, the `boundary.pcurve-order` caveat of its
//!   face.
//! - [`Check::Orientation`] on a face: its sense disagrees with the winding
//!   of its loops, its loops disagree with each other, or its declared
//!   spherical region excludes a source-owned pole.
//! - [`Check::Orientation`] on a body whose shells are closed: its volume
//!   readings conflict (`volume.orientation-conflict`), or the flux of the
//!   unit field exceeds its tolerance (`volume.closure-flux`).
//!
//! The pass resolves boundaries, regions, orientation readings and
//! witnesses for every face. Closed bodies also need fluxes, and shell-sign
//! witnesses need the areas of their shell members. Every item draws
//! a slice of one findings allowance; an item whose slice runs out gives no finding, and
//! one [`Check::MeasurementIncomplete`] info finding states how many faces
//! and bodies the pass did not check.

//!
//! A body that a declared measure covers is measured first, under a second
//! allowance, for its row. The pass reads those results and measures only
//! what that work did not finish.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::FastMap;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::declared_measures::DeclaredQuantity;
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::{Check, Finding, RuleName};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::loop_order::LoopOrderError;
use cadmpeg_ir::topology::{Edge, Face, LoopBoundary};

use super::cut::{Every, MeasureRun};
use super::frontier::{run_frontier, FrontierMode, FrontierOutcome, FrontierRun};
use super::{face_weight, faces_by_inverted_boundary, placement_in, MeasureSession};
use crate::body::{body_shells_open, BodyInput};
use crate::boundary::EdgeGeometry;
use crate::budget::{ItemKind, PassAllowance};
use crate::cached_values::Placement;
use crate::context::{Eval, Work};
use crate::edges::measure_edge;
use crate::face::{FaceInput, FaceNeeds, FaceResult, Verdict};
use crate::failure::{Missing, Outcome};
use crate::owners::Owners;
use crate::reason::{CaveatCode, UnavailableReason};
use crate::report::{BodyMeasures, ListedOrder, NormalReading, WitnessKind};
use crate::traversal::traverse_counted;
use crate::witness::established;

const fn reading_name(reading: NormalReading) -> &'static str {
    match reading {
        NormalReading::Surface => "surface",
        NormalReading::Reversed => "reversed",
        NormalReading::Mixed => "mixed",
        NormalReading::NotDeterminable => "not_determinable",
    }
}

fn warning(
    (check, rule): (Check, RuleName),
    entity: &str,
    related: Vec<String>,
    message: String,
) -> Finding {
    Finding {
        entity: Some(entity.to_owned()),
        related,
        ..Finding::new(check, rule, Severity::Warning, message)
    }
}

impl<'ir> MeasureSession<'_, 'ir> {
    pub(super) fn orientation_findings(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<Finding>, ResourceLimit> {
        self.combined_findings_and_rows(ctx, &BTreeSet::new())
            .map(|(findings, _)| findings)
    }

    pub(crate) fn combined_findings_and_rows(
        &self,
        ctx: &DecodeContext<'_>,
        declared_scope: &BTreeSet<&'ir str>,
    ) -> Result<(Vec<Finding>, Vec<BodyMeasures>), ResourceLimit> {
        let pass = self.pass("measurement findings allowance")?;
        let row_pass = self.pass("measurement pass allowance")?;
        let geometry = &self.input.ir.geometry;
        let has_procedural = geometry.surfaces.iter().any(|surface| {
            matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Procedural { .. }
            )
        });
        if has_procedural {
            // `Stage::checks` visits every face in `geometry.faces` (even when
            // `declared_scope` is empty in `orientation_findings`), so sample
            // all faces and only edges used by `declared_scope` or those faces.
            let needed_faces: BTreeSet<&'ir str> =
                geometry.faces.iter().map(|face| face.id.as_str()).collect();
            let mut needed_edges: BTreeSet<&'ir str> = declared_scope
                .iter()
                .flat_map(|body| self.owners.body_edges(body))
                .collect();
            for face in &geometry.faces {
                needed_edges.extend(self.owners.face_edges(face));
            }
            let surfaces =
                self.procedural_surfaces(&needed_faces, &needed_edges, std::iter::empty())?;
            let sampled = self.sample_procedural(ctx, surfaces)?;
            if !sampled.is_empty() {
                let prepared = MeasureSession {
                    input: self.input,
                    options: self.options.clone(),
                    owners: self.owners.with_samples(&sampled),
                };
                return prepared.findings_under(ctx, &pass, &row_pass, declared_scope);
            }
        }
        self.findings_under(ctx, &pass, &row_pass, declared_scope)
    }

    fn findings_under(
        &self,
        ctx: &DecodeContext<'_>,
        pass: &PassAllowance,
        row_pass: &PassAllowance,
        declared_scope: &BTreeSet<&'ir str>,
    ) -> Result<(Vec<Finding>, Vec<BodyMeasures>), ResourceLimit> {
        let owners = &self.owners;
        let geometry = &self.input.ir.geometry;
        let (mut findings, mut unchecked) = self.ring_findings(pass);
        let placements = &self.body_placements()?;

        let stage = |pass| Stage {
            measurer: self,
            ctx,
            pass,
            placements,
        };
        let mut measured = stage(row_pass).rows(declared_scope)?;
        let bodies = measured.bodies(self, placements);
        let rows = geometry
            .bodies
            .iter()
            .filter(|body| declared_scope.contains(body.id.as_str()))
            .map(|body| bodies.row(body))
            .collect();
        stage(pass).checks(&mut measured)?;

        for face in &geometry.faces {
            let id = face.id.as_str();
            if measured.starved.contains(id) {
                unchecked.insert(id);
                continue;
            }
            let Some(result) = measured.faces.get(id) else {
                continue;
            };
            findings.extend(pcurve_order_findings(result));
            findings.extend(face_finding(result));
        }
        let bodies = measured.bodies(self, placements);
        let mut unchecked_bodies = 0_usize;
        for body in &geometry.bodies {
            let id = body.id.as_str();
            if !measured.closed.contains(id) {
                continue;
            }
            if !measured.finished(owners, id) {
                if let Some(next) = unchecked_bodies.checked_add(1_usize) {
                    unchecked_bodies = next;
                }
                continue;
            }
            if let Some(conflict) = bodies.volume_conflict(body) {
                findings.push(warning(
                    (
                        Check::Orientation,
                        cadmpeg_ir::rule_name!("measure/findings.body-volume-readings-conflict"),
                    ),
                    id,
                    conflict.related,
                    format!(
                        "the body's volume readings conflict ({}): {}",
                        conflict.reason.code(),
                        conflict.message
                    ),
                ));
            }
        }
        if !unchecked.is_empty() || unchecked_bodies > 0 {
            findings.push(Finding::new(
                Check::MeasurementIncomplete,
                cadmpeg_ir::rule_name!(
                    "measure/findings.measurement-checks-skipped-findings-allowance-ran"
                ),
                Severity::Info,
                format!(
                    "measurement checks were skipped: the findings allowance ran out before {} \
                     and {} were checked",
                    counted(unchecked.len(), "face", "faces"),
                    counted(unchecked_bodies, "body", "bodies")
                ),
            ));
        }
        Ok((findings, rows))
    }

    fn uses_starved_edge(&self, face: &Face, starved: &BTreeSet<&str>) -> bool {
        self.owners
            .face_edges(face)
            .any(|edge| starved.contains(edge))
    }

    fn ring_findings(&self, pass: &PassAllowance) -> (Vec<Finding>, BTreeSet<&'ir str>) {
        self.ring_findings_with_workers(pass, cadmpeg_core::parallelism())
            .0
    }

    fn ring_findings_with_workers(
        &self,
        pass: &PassAllowance,
        workers: usize,
    ) -> ((Vec<Finding>, BTreeSet<&'ir str>), usize) {
        const RING_BATCH_CAP: usize = 32;
        let faces = &self.input.ir.geometry.faces;
        if faces.len() < 64 || workers <= 1 {
            return (self.ring_findings_range(faces, pass), 0);
        }
        let face_limit = pass.face_limit();
        let edge_limit = pass.edge_limit();
        let Some(spare) = pass.remaining().checked_sub(face_limit) else {
            return (self.ring_findings_range(faces, pass), 0);
        };
        let (batch_results, committed) = run_frontier(
            FrontierRun {
                ctx: None,
                pass,
                total: faces.len(),
                item_limit: face_limit,
                spare,
                workers,
                min_enqueued: 1,
                mode: FrontierMode::ContiguousBatches {
                    max_batch: RING_BATCH_CAP,
                },
            },
            |start, end| {
                let mut out = Vec::with_capacity(end.checked_sub(start)?);
                for face in &faces[start..end] {
                    let local_pass = PassAllowance::with_limits(face_limit, face_limit, edge_limit);
                    let slice = local_pass.face_slice();
                    let (face_findings, face_unchecked) =
                        self.ring_findings_with_slice(face, &slice);
                    drop(slice);
                    let face_used = local_pass.used().min(face_limit);
                    out.push(FrontierOutcome {
                        value: (face_findings, face_unchecked),
                        actual_work: face_used,
                        trace: None,
                    });
                }
                Some(out)
            },
        );
        let mut findings = Vec::new();
        let mut unchecked = BTreeSet::new();
        for (idx, (face_findings, face_unchecked)) in batch_results.into_iter().enumerate() {
            findings.extend(face_findings);
            if face_unchecked {
                unchecked.insert(faces[idx].id.as_str());
            }
        }
        if committed < faces.len() {
            let (tail_findings, tail_unchecked) =
                self.ring_findings_range(&faces[committed..], pass);
            findings.extend(tail_findings);
            unchecked.extend(tail_unchecked);
        }
        ((findings, unchecked), committed)
    }

    fn ring_findings_range(
        &self,
        faces: &'ir [Face],
        pass: &PassAllowance,
    ) -> (Vec<Finding>, BTreeSet<&'ir str>) {
        let mut findings = Vec::new();
        let mut unchecked = BTreeSet::new();
        for face in faces {
            let slice = pass.face_slice();
            let (face_findings, face_unchecked) = self.ring_findings_with_slice(face, &slice);
            findings.extend(face_findings);
            if face_unchecked {
                unchecked.insert(face.id.as_str());
            }
        }
        (findings, unchecked)
    }

    fn ring_findings_with_slice(
        &self,
        face: &'ir Face,
        slice: &crate::budget::ItemBudget<'_>,
    ) -> (Vec<Finding>, bool) {
        let mut findings = Vec::new();
        let mut unchecked = false;
        for loop_id in face.loops.stated() {
            let Some(face_loop) = self.owners.loop_(loop_id.as_str()) else {
                continue;
            };
            let LoopBoundary::Ring(ring) = &face_loop.boundary else {
                continue;
            };
            let Some(coedges) = ring
                .coedges()
                .iter()
                .map(|coedge| self.owners.coedge(coedge.as_str()))
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let ends: Vec<(&str, &str)> = coedges
                .iter()
                .map(|coedge| self.owners.oriented_ends(coedge))
                .collect();
            let Some(steps) = slice.remaining().checked_sub(ends.len()) else {
                unchecked = true;
                break;
            };
            let (result, work) = traverse_counted(&ends, steps);
            if slice.charge(work).is_err() {
                unchecked = true;
                break;
            }
            let message = match result {
                Ok(traversal) => match traversal.listed {
                    ListedOrder::Traversal => continue,
                    ListedOrder::Reversed => {
                        "the ring lists its coedges in reversed traversal order"
                    }
                    ListedOrder::Other => "the ring lists its coedges out of traversal order",
                },
                Err(LoopOrderError::Failed) => {
                    "the ring's coedges form no closed traversal by vertex identity"
                }
                Err(LoopOrderError::Ambiguous) => {
                    "the ring's coedges are not listed in traversal order and form several \
                     closed traversals"
                }
                Err(LoopOrderError::Exhausted) => {
                    unchecked = true;
                    continue;
                }
            };
            findings.push(warning(
                (
                    Check::RingOrder,
                    cadmpeg_ir::rule_name!("measure/findings.loop-coedge-ring-order"),
                ),
                face_loop.id.as_str(),
                vec![face.id.as_str().to_owned()],
                message.to_owned(),
            ));
        }
        (findings, unchecked)
    }
}

#[derive(Default)]
struct Measured<'ir> {
    edges: FastMap<&'ir str, EdgeGeometry<'ir>>,
    faces: FastMap<&'ir str, FaceResult<'ir>>,
    closed: BTreeSet<&'ir str>,
    origins: FastMap<&'ir str, Point3>,
    unsummed_shells: FastMap<&'ir str, Missing>,
    starved: BTreeSet<&'ir str>,
    witnesses_ran_out: bool,
}

impl<'ir> Measured<'ir> {
    fn finished(&self, owners: &Owners<'_, 'ir>, body: &str) -> bool {
        !self.witnesses_ran_out
            && !self.starved.contains(body)
            && !owners
                .body_faces(body)
                .any(|face| self.starved.contains(face))
            && !owners
                .body_edges(body)
                .any(|edge| self.starved.contains(edge))
    }

    fn bodies<'a>(
        &'a self,
        measurer: &'a MeasureSession<'a, 'ir>,
        placements: &'a FastMap<&'ir str, Outcome<Placement>>,
    ) -> BodyInput<'a, 'ir> {
        BodyInput {
            owners: &measurer.owners,
            faces: &self.faces,
            edges: &self.edges,
            origins: &self.origins,
            placements,
            density: measurer.options.density,
        }
    }
}

struct Stage<'a, 'ir> {
    measurer: &'a MeasureSession<'a, 'ir>,
    ctx: &'a DecodeContext<'a>,
    pass: &'a PassAllowance,
    placements: &'a FastMap<&'ir str, Outcome<Placement>>,
}

impl<'ir> Stage<'_, 'ir> {
    fn rows(&self, scope: &BTreeSet<&'ir str>) -> Result<Measured<'ir>, ResourceLimit> {
        let owners = &self.measurer.owners;
        let mut measured = Measured::default();
        let edges = scope
            .iter()
            .flat_map(|body| owners.body_edges(body))
            .collect();
        self.edges(&mut measured, edges, Work::Row)?;
        measured.closed = self.closed(&measured.edges, |body| scope.contains(body));
        self.origins(&mut measured, scope);
        let reports_moments =
            self.measurer
                .input
                .ir
                .model
                .declared_measures
                .iter()
                .any(|measure| {
                    matches!(
                        measure.quantity,
                        DeclaredQuantity::SheetCentroid { .. }
                            | DeclaredQuantity::Volume { .. }
                            | DeclaredQuantity::SolidCentroid { .. }
                    )
                });
        let faces = scope
            .iter()
            .flat_map(|body| owners.body_faces(body))
            .collect();
        let faces: Vec<(&'ir Face, FaceNeeds)> = faces_by_inverted_boundary(owners, &faces)
            .into_iter()
            .filter_map(|id| owners.face(id))
            .map(|face| {
                let solid = !reports_moments
                    && owners
                        .face_body(face)
                        .is_some_and(|body| measured.closed.contains(body));
                let needs = if solid {
                    FaceNeeds::Solid
                } else {
                    FaceNeeds::Report
                };
                (face, needs)
            })
            .collect();
        let results = self.faces(&measured, &faces, Work::Body)?;
        self.keep_faces(&mut measured, &faces, results);
        self.witnesses(&mut measured)?;
        Ok(measured)
    }

    fn checks(&self, measured: &mut Measured<'ir>) -> Result<(), ResourceLimit> {
        let starved = std::mem::take(&mut measured.starved);
        measured.witnesses_ran_out = false;
        let faces: Vec<(&'ir Face, FaceNeeds)> = self
            .measurer
            .input
            .ir
            .geometry
            .faces
            .iter()
            .filter(|face| {
                let id = face.id.as_str();
                starved.contains(id) || !measured.faces.contains_key(id)
            })
            .map(|face| (face, FaceNeeds::Orientation))
            .collect();
        let edges = faces
            .iter()
            .flat_map(|(face, _)| self.measurer.owners.face_edges(face))
            .filter(|edge| starved.contains(edge) || !measured.edges.contains_key(edge))
            .collect();
        self.edges(measured, edges, Work::Orientation)?;
        measured.closed = self.closed(&measured.edges, |_| true);
        let closed = measured.closed.clone();
        measured.origins.retain(|body, _| closed.contains(body));
        self.origins(measured, &closed);
        let (suspects, rest) = self.split_unchartable_suspects(measured, &faces);
        if !suspects.is_empty() {
            let results = self.faces(measured, &suspects, Work::Orientation)?;
            for (&(face, _), (result, exhausted)) in suspects.iter().zip(&results) {
                if !exhausted && !self.measurer.uses_starved_edge(face, &measured.starved) {
                    if let Some(Err(missing)) = &result.flux {
                        if missing.reason != UnavailableReason::EvaluationWorkExhausted {
                            measured
                                .unsummed_shells
                                .entry(face.shell.as_str())
                                .or_insert_with(|| missing.clone());
                        }
                    }
                }
            }
            self.keep_faces(measured, &suspects, results);
        }
        if !rest.is_empty() {
            let results = self.faces(measured, &rest, Work::Orientation)?;
            self.keep_faces(measured, &rest, results);
        }
        let coarse = faces.iter().map(|(face, _)| face.id.as_str()).collect();
        self.detail(measured, &coarse)?;
        self.witnesses(measured)
    }

    fn edges(
        &self,
        measured: &mut Measured<'ir>,
        ids: BTreeSet<&'ir str>,
        work: Work,
    ) -> Result<(), ResourceLimit> {
        let owners = &self.measurer.owners;
        let index: &ModelIndex<'ir> = &owners.index;
        let placements = self.placements;
        let needed: Vec<(&'ir str, &'ir Edge)> = ids
            .into_iter()
            .filter_map(|id| owners.edge(id).map(|edge| (id, edge)))
            .collect();
        let results = MeasureRun {
            ctx: self.ctx,
            pass: self.pass,
            kind: ItemKind::Edge,
            workers: cadmpeg_core::parallelism(),
        }
        .measure_all(&needed, |ctx, slice, &(id, edge)| {
            let eval = Eval {
                ctx,
                index,
                work: slice,
            };
            let placement = placement_in(placements, owners.edge_body(id));
            measure_edge(&eval, owners, edge, &placement, work)
        })?;
        measured.edges.reserve(needed.len());
        for (&(id, _), (geometry, exhausted)) in needed.iter().zip(results) {
            if exhausted {
                measured.starved.insert(id);
            }
            measured.edges.insert(id, geometry);
        }
        Ok(())
    }

    fn closed(
        &self,
        edges: &FastMap<&'ir str, EdgeGeometry<'ir>>,
        member: impl Fn(&str) -> bool,
    ) -> BTreeSet<&'ir str> {
        let owners = &self.measurer.owners;
        let bodies = &self.measurer.input.ir.geometry.bodies;
        bodies
            .iter()
            .filter(|body| {
                member(body.id.as_str())
                    && body_shells_open(owners, edges, body)
                        .is_some_and(|(shells, open)| !shells.is_empty() && open.is_empty())
            })
            .map(|body| body.id.as_str())
            .collect()
    }

    fn origins(&self, measured: &mut Measured<'ir>, bodies: &BTreeSet<&'ir str>) {
        let Measured { edges, origins, .. } = measured;
        for &body in bodies {
            origins.entry(body).or_insert_with(|| {
                let placement = placement_in(self.placements, Some(body));
                self.measurer.flux_origin(body, edges, &placement)
            });
        }
    }

    fn split_unchartable_suspects(
        &self,
        measured: &mut Measured<'ir>,
        faces: &[(&'ir Face, FaceNeeds)],
    ) -> (Vec<(&'ir Face, FaceNeeds)>, Vec<(&'ir Face, FaceNeeds)>) {
        let owners = &self.measurer.owners;
        let placements = self.placements;
        let in_faces: BTreeSet<&'ir str> = faces.iter().map(|(face, _)| face.id.as_str()).collect();
        let mut shells: BTreeSet<&'ir ShellId> = BTreeSet::new();
        for &(face, _) in faces {
            if let Some(body) = owners.face_body(face) {
                if measured.origins.contains_key(body)
                    && !measured.unsummed_shells.contains_key(face.shell.as_str())
                {
                    shells.insert(&face.shell);
                }
            }
        }
        let mut chosen: BTreeSet<&'ir str> = BTreeSet::new();
        'scan: for shell in shells {
            let mut fallback: Option<&'ir str> = None;
            for face in owners.stated_shell_faces(shell) {
                if self.ctx.resource_refusal().is_some() || !self.pass.charge_committed(1) {
                    break 'scan;
                }
                let body = owners.face_body(face);
                let input = FaceInput {
                    work: Work::Orientation,
                    owners,
                    edges: &measured.edges,
                    fidelity: self.measurer.input.fidelity,
                    body,
                    placement: placement_in(placements, body),
                    flux_origin: None,
                    unsummed: None,
                };
                match input.unchartable_rank(face) {
                    Some(0) => {
                        if !in_faces.contains(face.id.as_str())
                            && !self.measurer.uses_starved_edge(face, &measured.starved)
                        {
                            if let Some(Err(missing)) = measured
                                .faces
                                .get(face.id.as_str())
                                .and_then(|prev| prev.flux.as_ref())
                            {
                                if missing.reason != UnavailableReason::EvaluationWorkExhausted {
                                    measured
                                        .unsummed_shells
                                        .entry(shell.as_str())
                                        .or_insert_with(|| missing.clone());
                                    fallback = None;
                                    break;
                                }
                            }
                        } else if in_faces.contains(face.id.as_str()) {
                            chosen.insert(face.id.as_str());
                            fallback = None;
                            break;
                        }
                    }
                    Some(_) if fallback.is_none() && in_faces.contains(face.id.as_str()) => {
                        fallback = Some(face.id.as_str());
                    }
                    _ => {}
                }
            }
            if let Some(id) = fallback {
                chosen.insert(id);
            }
        }
        if chosen.is_empty() {
            return (Vec::new(), faces.to_vec());
        }
        faces
            .iter()
            .copied()
            .partition(|&(face, _)| chosen.contains(face.id.as_str()))
    }

    fn faces(
        &self,
        measured: &Measured<'ir>,
        faces: &[(&'ir Face, FaceNeeds)],
        work: Work,
    ) -> Result<Vec<(FaceResult<'ir>, bool)>, ResourceLimit> {
        self.faces_with_reuse(measured, faces, work, false)
    }

    fn faces_with_reuse(
        &self,
        measured: &Measured<'ir>,
        faces: &[(&'ir Face, FaceNeeds)],
        work: Work,
        reuse_cached: bool,
    ) -> Result<Vec<(FaceResult<'ir>, bool)>, ResourceLimit> {
        let owners = &self.measurer.owners;
        let index: &ModelIndex<'ir> = &owners.index;
        let fidelity = self.measurer.input.fidelity;
        let placements = self.placements;
        MeasureRun {
            ctx: self.ctx,
            pass: self.pass,
            kind: ItemKind::Face,
            workers: cadmpeg_core::parallelism(),
        }
        .measure_until_weighted(
            faces,
            |&(face, _)| face_weight(owners, face),
            |ctx, slice, &(face, needs)| {
                let body = owners.face_body(face);
                let eval = Eval {
                    ctx,
                    index,
                    work: slice,
                };
                let input = FaceInput {
                    work,
                    owners,
                    edges: &measured.edges,
                    fidelity,
                    body,
                    placement: placement_in(placements, body),
                    flux_origin: body.and_then(|body| measured.origins.get(body).copied()),
                    unsummed: measured.unsummed_shells.get(face.shell.as_str()),
                };
                if reuse_cached {
                    let prev = measured.faces.get(face.id.as_str());
                    input.measure_with_cached(
                        &eval,
                        face,
                        needs,
                        prev.and_then(|r| r.chart.as_ref()),
                        prev.and_then(|r| r.span_bases.as_ref()),
                    )
                } else {
                    input.measure(&eval, face, needs)
                }
            },
            Every,
        )
    }

    fn keep_faces(
        &self,
        measured: &mut Measured<'ir>,
        faces: &[(&'ir Face, FaceNeeds)],
        results: Vec<(FaceResult<'ir>, bool)>,
    ) {
        measured.faces.reserve(faces.len());
        for (&(face, _), (result, exhausted)) in faces.iter().zip(results) {
            let id = face.id.as_str();
            if exhausted || self.measurer.uses_starved_edge(face, &measured.starved) {
                measured.starved.insert(id);
            }
            measured.faces.insert(id, result);
        }
    }

    fn detail(
        &self,
        measured: &mut Measured<'ir>,
        coarse: &BTreeSet<&'ir str>,
    ) -> Result<(), ResourceLimit> {
        let owners = &self.measurer.owners;
        let bodies = measured.bodies(self.measurer, self.placements);
        let mut detailed: BTreeMap<&'ir str, FaceNeeds> = BTreeMap::new();
        for &id in &measured.closed {
            if measured.finished(owners, id)
                && owners
                    .body(id)
                    .and_then(|body| bodies.volume_conflict(body))
                    .is_some_and(|conflict| conflict.reason == UnavailableReason::VolumeClosureFlux)
            {
                for face in owners.body_faces(id) {
                    detailed.entry(face).or_insert(FaceNeeds::ClosureFlux);
                }
                continue;
            }
            let unconfirmed: BTreeSet<&ShellId> = owners
                .body_faces(id)
                .filter(|face| {
                    measured
                        .faces
                        .get(face)
                        .is_some_and(|result| result.verdict == Verdict::Unconfirmed)
                })
                .filter_map(|face| Some(&owners.face(face)?.shell))
                .collect();
            if unconfirmed
                .into_iter()
                .any(|shell| can_settle_by_sign(owners, &measured.faces, shell))
            {
                for face in owners.body_faces(id) {
                    detailed.insert(face, FaceNeeds::Report);
                }
            }
        }
        let detailed: Vec<(&'ir Face, FaceNeeds)> = detailed
            .into_iter()
            .filter(|(face, _)| coarse.contains(face) && !measured.starved.contains(face))
            .filter(|&(face, needs)| {
                measured
                    .faces
                    .get(face)
                    .is_none_or(|result| result.needs_detailed_remeasure(needs))
            })
            .filter_map(|(face, needs)| owners.face(face).map(|face| (face, needs)))
            .collect();
        let results = self.faces_with_reuse(measured, &detailed, Work::Orientation, true)?;
        for ((face, _), (result, exhausted)) in detailed.into_iter().zip(results) {
            if !exhausted {
                measured.faces.insert(face.id.as_str(), result);
                continue;
            }
            if let Some(original) = measured.faces.get_mut(face.id.as_str()) {
                original.flux = None;
            }
            measured.starved.extend(owners.face_body(face));
        }
        Ok(())
    }

    fn witnesses(&self, measured: &mut Measured<'ir>) -> Result<(), ResourceLimit> {
        measured.witnesses_ran_out = self.measurer.run_witnesses(
            self.ctx,
            self.pass,
            &measured.edges,
            self.placements,
            &mut measured.faces,
        )?;
        Ok(())
    }
}

fn can_settle_by_sign(
    owners: &Owners<'_, '_>,
    faces: &FastMap<&str, FaceResult<'_>>,
    shell: &ShellId,
) -> bool {
    owners.stated_shell_faces(shell).iter().all(|face| {
        faces.get(face.id.as_str()).is_some_and(|result| {
            matches!(result.flux, Some(Ok(_)))
                && (result.verdict == Verdict::Unconfirmed || established(result))
        })
    })
}

fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn pcurve_order_findings<'a>(result: &'a FaceResult<'_>) -> impl Iterator<Item = Finding> + 'a {
    result
        .row
        .caveats
        .iter()
        .filter(|caveat| caveat.code() == CaveatCode::BoundaryPcurveOrder)
        .filter_map(|caveat| caveat.entity.as_deref())
        .map(|coedge| {
            warning(
                (
                    Check::PcurveOrder,
                    cadmpeg_ir::rule_name!("measure/findings.coedge-pcurve-use-order"),
                ),
                coedge,
                vec![result.row.face.clone()],
                "the coedge lists its pcurve uses from its end to its start".to_owned(),
            )
        })
}

fn face_finding(result: &FaceResult<'_>) -> Option<Finding> {
    if result.verdict == Verdict::Contradicted {
        if let Some(witness) = result
            .row
            .orientation
            .witness
            .as_ref()
            .filter(|witness| witness.kind == WitnessKind::OwnedPole)
        {
            return Some(warning(
                (
                    Check::Orientation,
                    cadmpeg_ir::rule_name!("measure/findings.face-spherical-region-excludes-pole"),
                ),
                &result.row.face,
                vec![witness.entity.clone()],
                "the face's declared spherical region excludes a source-owned pole".to_owned(),
            ));
        }
    }
    if matches!(result.verdict, Verdict::Conflict | Verdict::Contradicted) {
        return None;
    }
    let orientation = &result.row.orientation;
    if orientation.consistent != Some(false) {
        return None;
    }
    let message = match orientation.loop_normal {
        NormalReading::Mixed => {
            "the face's loops disagree with each other on its oriented normal".to_owned()
        }
        loops => format!(
            "the face's sense gives the {} normal and its loop winding the {} normal",
            reading_name(orientation.declared_normal),
            reading_name(loops)
        ),
    };
    Some(warning(
        (
            Check::Orientation,
            cadmpeg_ir::rule_name!("measure/findings.face-readings-conflict"),
        ),
        &result.row.face,
        Vec::new(),
        message,
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use crate::fast_map;

    use cadmpeg_ir::report::check::{Check, Finding};
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::topology::Sense;

    use crate::budget::{ItemBudget, ItemKind, PassAllowance};
    use crate::cached_values::Placement;
    use crate::context::{Eval, Work};
    use crate::edges::measure_edge;
    use crate::face::FaceInput;
    use crate::flux::Flux;
    use crate::session::{MeasureInput, MeasureOptions, MeasureSession};
    use crate::test_support::builders::{
        rotated_cuboid, rotation, service_context, TEST_ABSOLUTE_FLOOR,
    };

    fn defective_cube() -> cadmpeg_ir::CadIr {
        let mut cube = cadmpeg_ir::examples::unit_cube().expect("fixture");
        cube.geometry.faces[0].sense = match cube.geometry.faces[0].sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
        let face_loop = &mut cube.geometry.loops[0];
        let mut coedges = face_loop.coedges().to_vec();
        coedges.reverse();
        face_loop.replace_ring(coedges, Vec::new()).expect("ring");
        cube
    }

    fn findings_under(allowance: usize) -> Vec<Finding> {
        declared_findings_under(allowance, 0, &[])
    }

    fn declared_findings_under(allowance: usize, rows: usize, declared: &[&str]) -> Vec<Finding> {
        findings_of(&defective_cube(), allowance, rows, declared)
    }

    fn findings_of(
        ir: &cadmpeg_ir::CadIr,
        allowance: usize,
        rows: usize,
        declared: &[&str],
    ) -> Vec<Finding> {
        let ctx = service_context();
        let input = MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        };
        let scope: BTreeSet<&str> = ir
            .geometry
            .bodies
            .iter()
            .map(|body| body.id.as_str())
            .filter(|id| declared.contains(id))
            .collect();
        assert_eq!(scope.len(), declared.len());
        let [pass, row_pass] = [allowance, rows].map(PassAllowance::new);
        let (findings, body_rows) = MeasureSession::new(input, MeasureOptions::default())
            .findings_under(&ctx, &pass, &row_pass, &scope)
            .expect("findings");
        assert_eq!(body_rows.len(), declared.len());
        findings
    }

    fn checks(found: &[Finding]) -> Vec<Check> {
        found.iter().map(|finding| finding.check).collect()
    }

    fn incomplete(found: &[Finding]) -> &Finding {
        let [finding] = found
            .iter()
            .filter(|finding| finding.check == Check::MeasurementIncomplete)
            .collect::<Vec<_>>()[..]
        else {
            panic!("one measurement_incomplete finding: {found:#?}");
        };
        assert_eq!(finding.severity, Severity::Info);
        assert!(finding.entity.is_none());
        finding
    }

    fn periodic_square(implicit_outer: bool) -> cadmpeg_ir::CadIr {
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::{
            ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
        };
        use cadmpeg_ir::ids::{ProceduralSurfaceId, SurfaceId};
        use cadmpeg_ir::math::Point3;

        let (mut ir, _, _) = crate::test_support::builders::square_with_split_side(true);
        let rows = [-1.0, 2.0].map(|x| {
            vec![
                Point3::new(x, -1.0, 0.0),
                Point3::new(x, 2.0, 0.0),
                Point3::new(x, 2.0, 1.0),
                Point3::new(x, -1.0, 0.0),
            ]
        });
        let prism = NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![-1.0, -1.0, 2.0, 2.0], false),
            NurbsSurfaceAxis::new(1, vec![-1.0, -1.0, 2.0, 3.0, 4.0, 4.0], true),
            NurbsPoleGrid::Polynomial { rows: rows.into() },
            false,
        )
        .expect("prism");
        let support = SurfaceId::mint("test:model:surface#prism").unwrap();
        let construction = ProceduralSurfaceId::mint("test:model:construction#bounded").unwrap();
        ir.geometry.surfaces.push(Surface::new(
            support.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(prism)),
        ));
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::CurveBounded {
                support,
                boundaries: Vec::new(),
                boundary_pcurves: Vec::new(),
                implicit_outer,
            },
            None,
        ));
        ir.geometry.surfaces[0].geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
        ir.finalize();
        ir
    }

    #[test]
    fn an_unsupported_periodic_ring_needs_only_resolution_to_report_pcurve_order() {
        use crate::boundary::FaceFrame;
        use crate::canonical::Carrier;

        let ir = periodic_square(true);
        let ctx = service_context();
        let input = MeasureInput {
            ir: &ir,
            fidelity: None,
            geometry_transferred: true,
        };
        let measurer = MeasureSession::new(input, MeasureOptions::default());
        let owners = &measurer.owners;
        let face = &ir.geometry.faces[0];
        let body = Placement::identity();
        let surface = owners.surface(face.surface.as_str()).unwrap();
        let carrier = Carrier::resolve_in(owners, surface, body).unwrap();
        assert!(carrier.implicit_outer);
        let pass = PassAllowance::new(1 << 26);
        let mut edges = fast_map();
        for edge in &ir.geometry.edges {
            let slice = pass.edge_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let geometry = measure_edge(&eval, owners, edge, &Ok(body), Work::Orientation).unwrap();
            edges.insert(edge.id.as_str(), geometry);
        }
        let slice = pass.face_slice();
        let frame = FaceFrame {
            owners,
            edges: &edges,
            face,
            chart: carrier.chart().unwrap(),
            body,
            alpha: crate::tolerance::allowance(ir.tolerances.linear.get(), []),
        };
        let before = slice.remaining();
        frame
            .resolve(&Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            })
            .unwrap();
        let resolution = before - slice.remaining();
        let run = |cap| {
            let pass = PassAllowance::with_limits(pass.allowance(), cap, pass.edge_limit());
            measurer
                .findings_under(&ctx, &pass, &PassAllowance::new(0), &BTreeSet::new())
                .unwrap()
                .0
        };
        let found = run(resolution);
        assert_eq!(checks(&found), [Check::PcurveOrder]);
        assert_eq!(found[0].severity, Severity::Warning);
        assert_eq!(
            found[0].entity.as_deref(),
            Some(ir.geometry.loops[0].coedges()[0].as_str())
        );
        assert_eq!(found[0].related, [face.id.as_str()]);
        let short = run(resolution - 1);
        assert_eq!(checks(&short), [Check::MeasurementIncomplete]);
        incomplete(&short);
        ctx.finish_session().expect("session");
    }

    #[test]
    fn a_v_periodic_ring_measures_with_explicit_outer_and_refuses_implicit_outer() {
        use crate::reason::UnavailableReason;
        use crate::report::{NormalReading, Winding};
        use crate::value::Quantity;

        let selection = crate::Selection {
            all_faces: true,
            ..Default::default()
        };
        let explicit = periodic_square(false);
        let report = crate::test_support::builders::measure(&explicit, &selection);
        let row = &report.faces()[0];
        assert_eq!(
            row.measures.loops[0].winding,
            Some(Winding::Counterclockwise)
        );
        assert_eq!(row.orientation.consistent, Some(true));
        let Quantity::Measured(area) = &row.measures.area else {
            panic!("explicit outer on v-periodic NURBS measures area: {row:?}");
        };
        assert!(
            (area.value().value.get() - 1.0).abs() < 1.0e-6,
            "area={}",
            area.value().value.get()
        );

        let implicit = periodic_square(true);
        let report = crate::test_support::builders::measure(&implicit, &selection);
        let row = &report.faces()[0];
        assert_eq!(
            row.measures.loops[0].winding,
            Some(Winding::Counterclockwise)
        );
        assert_eq!(row.orientation.loop_normal, NormalReading::NotDeterminable);
        assert_eq!(row.orientation.consistent, None);
        let Quantity::Unavailable(area) = &row.measures.area else {
            panic!("unsupported region")
        };
        assert_eq!(area.reason(), UnavailableReason::RegionDomainUnsupported);
    }

    #[test]
    fn items_measured_in_parallel_charge_and_run_out_as_in_order() {
        use cadmpeg_core::decode::{DecodeContext, ResourceLimit};

        let limit = 128;
        let units: Vec<usize> = (0..40).map(|item| (item * 7919) % 150 + 1).collect();
        let measure = |_: &DecodeContext<'_>,
                       slice: &ItemBudget<'_>,
                       &units: &usize|
         -> Result<bool, ResourceLimit> { Ok(slice.charge(units).is_ok()) };
        let total: usize = units.iter().sum();
        let ctx = service_context();
        for allowance in 0..=total + 2 * limit {
            let in_order = PassAllowance::with_limits(allowance, limit, limit);
            let expected = units
                .iter()
                .map(|item| {
                    let slice = in_order.edge_slice();
                    let charged = measure(&ctx, &slice, item)?;
                    Ok((charged, slice.exhausted()))
                })
                .collect::<Result<Vec<_>, ResourceLimit>>()
                .expect("no refusal");
            let parallel = PassAllowance::with_limits(allowance, limit, limit);
            let got = super::MeasureRun {
                ctx: &ctx,
                pass: &parallel,
                kind: ItemKind::Edge,
                workers: 4,
            }
            .measure_all(&units, measure)
            .expect("no refusal");
            assert_eq!(expected, got, "{allowance}");
            assert_eq!(
                (in_order.used(), in_order.exhausted()),
                (parallel.used(), parallel.exhausted()),
                "{allowance}"
            );
        }
        ctx.finish_session().expect("session stays unrefused");
    }

    #[test]
    fn an_exhausted_pass_states_what_it_did_not_check() {
        let full = findings_under(1 << 26);
        assert_eq!(
            checks(&full),
            [Check::RingOrder, Check::Orientation, Check::Orientation]
        );
        let empty = findings_under(0);
        assert_eq!(checks(&empty), [Check::MeasurementIncomplete]);
        assert!(
            incomplete(&empty)
                .message
                .ends_with("before 6 faces and 1 body were checked"),
            "{}",
            incomplete(&empty).message
        );
    }

    #[test]
    fn a_declared_measure_changes_no_finding_and_no_unchecked_count() {
        let cube = defective_cube();
        let body = cube.geometry.bodies[0].id.as_str();
        let full = 1 << 26;
        let expected = findings_under(full);
        for rows in (0..26).step_by(2).map(|power| 1 << power).chain([0, full]) {
            let found = declared_findings_under(full, rows, &[body]);
            assert_eq!(found, expected, "row allowance {rows}");
        }
        assert_eq!(declared_findings_under(0, 0, &[body]), findings_under(0));
    }

    fn reversed_patch() -> cadmpeg_ir::CadIr {
        use cadmpeg_ir::topology::BodyKind;

        let mut builder = crate::test_support::builders::Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0_u8..3)
            .map(|i| {
                (0_u8..3)
                    .map(|j| {
                        let height = if (i, j) == (1, 1) { 1.0 } else { 0.0 };
                        (
                            [f64::from(i) / 2.0, f64::from(j) / 2.0, height],
                            1.0 + f64::from(i % 2) * f64::from(j % 2),
                        )
                    })
                    .collect()
            })
            .collect();
        let knots = || (2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let patch = builder.nurbs(knots(), knots(), &rows);
        let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let vertices = corners.map(|[x, y]| builder.vertex([x, y, 0.0]));
        let ring = (0..4)
            .map(|at| {
                let edge = builder.line(&vertices[at], &vertices[(at + 1) % 4]);
                (edge, Sense::Forward)
            })
            .collect();
        let face = builder.face(&patch, Sense::Reversed, &[ring], true);
        for (at, start) in corners.into_iter().enumerate() {
            let end = corners[(at + 1) % 4];
            let direction = [end[0] - start[0], end[1] - start[1]];
            builder.line_pcurve(&face, [0, at], start, direction, [0.0, 1.0]);
        }
        builder.finish(BodyKind::Sheet)
    }

    #[test]
    fn a_declared_measure_of_an_open_body_takes_no_work_from_its_checks() {
        let patch = reversed_patch();
        let body = patch.geometry.bodies[0].id.as_str();
        let found = findings_of(&patch, 1 << 26, 0, &[]);
        assert_eq!(checks(&found), [Check::Orientation]);
        let mut allowance = 0;
        while allowance < 1 << 20 {
            assert_eq!(
                findings_of(&patch, allowance, 0, &[body]),
                findings_of(&patch, allowance, 0, &[]),
                "allowance {allowance}"
            );
            allowance += allowance / 8 + 1;
        }
    }

    #[test]
    fn a_pass_that_pays_only_the_rings_gives_only_the_ring_finding() {
        let cube = defective_cube();
        let owners = crate::owners::Owners::new(&cube);
        let rings: usize = cube
            .geometry
            .loops
            .iter()
            .map(|face_loop| {
                let ends: Vec<(&str, &str)> = face_loop
                    .coedges()
                    .iter()
                    .map(|coedge| owners.oriented_ends(owners.coedge(coedge.as_str()).unwrap()))
                    .collect();
                crate::traversal::traverse_counted(&ends, usize::MAX).1
            })
            .sum();
        let found = findings_under(rings);
        assert_eq!(
            checks(&found),
            [Check::RingOrder, Check::MeasurementIncomplete]
        );
        assert!(incomplete(&found)
            .message
            .ends_with("before 6 faces and 1 body were checked"));
    }

    fn planar_fluxes(ir: &cadmpeg_ir::CadIr) -> Vec<(Flux, Flux)> {
        let ctx = service_context();
        let input = MeasureInput {
            ir,
            fidelity: None,
            geometry_transferred: true,
        };
        let measurer = MeasureSession::new(input, MeasureOptions::default());
        let pass = PassAllowance::new(1 << 30);
        let placement = Ok(Placement::identity());
        let mut edges = fast_map();
        for edge in &ir.geometry.edges {
            let slice = pass.edge_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &measurer.owners.index,
                work: &slice,
            };
            let geometry = measure_edge(&eval, &measurer.owners, edge, &placement, Work::Row)
                .expect("session stays unrefused");
            edges.insert(edge.id.as_str(), geometry);
        }
        let body = ir.geometry.bodies[0].id.as_str();
        let origin = measurer.flux_origin(body, &edges, &placement);
        let mut fluxes = Vec::new();
        for face in &ir.geometry.faces {
            let [row, orientation] = [Work::Row, Work::Orientation].map(|work| {
                let slice = pass.face_slice();
                let eval = Eval {
                    ctx: &ctx,
                    index: &measurer.owners.index,
                    work: &slice,
                };
                let result = FaceInput {
                    work,
                    owners: &measurer.owners,
                    edges: &edges,
                    fidelity: None,
                    body: Some(body),
                    placement: placement.clone(),
                    flux_origin: Some(origin),
                    unsummed: None,
                }
                .measure(&eval, face, crate::face::FaceNeeds::Report)
                .expect("session stays unrefused");
                result
                    .flux
                    .expect("a flux")
                    .expect("a measured flux")
                    .declared
            });
            fluxes.push((row, orientation));
        }
        ctx.finish_session().expect("session stays unrefused");
        fluxes
    }

    #[test]
    fn planar_findings_fluxes_agree_with_the_measured_fluxes() {
        let half = [500.0, 0.5, 2.0];
        for ir in [
            rotated_cuboid(
                &rotation([1.0, 2.0, 3.0], 0.7),
                [5.0, 7.0, 9.0],
                half.map(|h| -h),
                half,
            ),
            crate::test_support::builders::plate_with_hole(true),
        ] {
            let fluxes = planar_fluxes(&ir);
            assert!(!fluxes.is_empty());
            for (row, orientation) in fluxes {
                let pairs = std::iter::once((
                    row.volume(),
                    orientation.volume(),
                    row.volume_error() + orientation.volume_error(),
                ))
                .chain((0..3).map(|axis| {
                    (
                        row.closure()[axis],
                        orientation.closure()[axis],
                        row.closure_error() + orientation.closure_error(),
                    )
                }));
                for (measured, closed, error) in pairs {
                    let floor = TEST_ABSOLUTE_FLOOR * measured.abs().max(1.0);
                    assert!(
                        (measured - closed).abs() <= error + floor,
                        "{measured} against {closed} within {error}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_needle_bar_is_checked_within_the_findings_allowance() {
        let length = 100_000.0;
        let half = [length / 2.0, 0.5, 0.5];
        for angle in [0.7, 1.3, 2.9] {
            let ir = rotated_cuboid(
                &rotation([1.0, 2.0, 3.0], angle),
                [5.0, 7.0, 9.0],
                half.map(|h| -h),
                half,
            );
            let ctx = service_context();
            let found =
                crate::session::findings(&ctx, &ir, MeasureOptions::default()).expect("findings");
            ctx.finish_session().expect("session stays unrefused");
            assert_eq!(checks(&found), [], "{angle}: {found:#?}");
        }
    }

    #[test]
    fn check_findings_matches_separate_orientation_and_declared_passes() {
        use cadmpeg_ir::declared_measures::{
            DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
        };
        use cadmpeg_ir::ids::DeclaredMeasureId;
        use cadmpeg_ir::scalar::FiniteReal;

        let mut cube = defective_cube();
        let body_id = cube.geometry.bodies[0].id.clone();
        cube.model.declared_measures.push(DeclaredMeasure {
            id: DeclaredMeasureId::mint("test:cube:declared_measure#vol").expect("id"),
            target: DeclaredTarget::Bodies {
                bodies: vec![body_id],
            },
            quantity: DeclaredQuantity::Volume {
                value: FiniteReal::new(999.0).expect("volume"),
            },
            label: None,
            basis: Some(MeasureBasis::Validation),
            precision: None,
            native_ref: None,
        });
        let options = MeasureOptions::default();
        let ctx_sep = service_context();
        let mut expected =
            crate::session::findings(&ctx_sep, &cube, options.clone()).expect("findings");
        expected.extend(
            crate::declared_findings(&ctx_sep, &cube, options.clone()).expect("declared findings"),
        );
        ctx_sep.finish_session().expect("session");

        let ctx_combined = service_context();
        let actual = crate::check_findings(&ctx_combined, &cube, options).expect("check findings");
        ctx_combined.finish_session().expect("session");

        assert_eq!(actual, expected);
    }

    #[test]
    fn closure_flux_recheck_skips_area_and_preserves_adaptive_error() {
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::topology::{BodyKind, Sense};

        use crate::context::Eval;
        use crate::face::{FaceInput, FaceNeeds};
        use crate::reason::UnavailableReason;
        use crate::test_support::builders::Builder;
        use crate::value::Quantity;

        let mut builder = Builder::new();
        let rows: Vec<Vec<([f64; 3], f64)>> = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        let x = f64::from(i);
                        let y = f64::from(j);
                        ([x, y, 0.2 * (x - 1.0) * (x - 1.0) + 0.1 * y], 1.0)
                    })
                    .collect()
            })
            .collect();
        let patch = builder.nurbs(
            (2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            (2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
            &rows,
        );
        let f_id = builder.face(&patch, Sense::Forward, &[], false);
        let ir = builder.finish(BodyKind::Solid);
        assert!(matches!(
            &ir.geometry.surfaces[0].geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));

        let owners = crate::owners::Owners::new(&ir);
        let edges = crate::fast_map();
        let face = owners.face(f_id.as_str()).expect("face");
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 26);
        let slice_cf = pass.face_slice();
        let slice_rep = pass.face_slice();
        let input = FaceInput {
            work: crate::context::Work::Orientation,
            owners: &owners,
            edges: &edges,
            fidelity: None,
            body: owners.face_body(face),
            placement: Ok(crate::cached_values::Placement::identity()),
            flux_origin: Some(Point3::new(0.0, 0.0, 0.0)),
            unsummed: None,
        };
        let eval_cf = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice_cf,
        };
        let eval_rep = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slice_rep,
        };
        let res_cf = input
            .measure(&eval_cf, face, FaceNeeds::ClosureFlux)
            .expect("closure flux");
        let res_rep = input
            .measure(&eval_rep, face, FaceNeeds::Report)
            .expect("report");

        assert!(matches!(
            &res_cf.row.measures.area,
            Quantity::Unavailable(u) if u.reason() == UnavailableReason::EvaluationWorkExhausted
        ));
        let flux_cf = res_cf.flux.expect("flux").expect("ok").declared;
        let flux_rep = res_rep.flux.expect("flux").expect("ok").declared;
        assert_eq!(
            flux_cf.closure().map(f64::to_bits),
            flux_rep.closure().map(f64::to_bits)
        );
        assert_eq!(
            flux_cf.closure_error().to_bits(),
            flux_rep.closure_error().to_bits()
        );
        assert_eq!(
            res_cf.boundary_length.to_bits(),
            res_rep.boundary_length.to_bits()
        );
        assert_eq!(res_cf.tau_b.to_bits(), res_rep.tau_b.to_bits());
    }

    #[test]
    fn ring_findings_parallel_matches_serial_and_starvation() {
        let base = defective_cube();
        let mut ir = cadmpeg_ir::CadIr::empty();
        let surf = base.geometry.surfaces[0].clone();
        let shell = base.geometry.shells[0].clone();
        ir.geometry.surfaces.push(surf);
        ir.geometry.shells.push(shell);
        for rep in 0..14_usize {
            let remap = |s: &str| format!("{s}_r{rep}");
            for v in &base.geometry.vertices {
                let mut v = v.clone();
                v.id = cadmpeg_ir::ids::VertexId::mint(remap(v.id.as_str())).unwrap();
                ir.geometry.vertices.push(v);
            }
            for e in &base.geometry.edges {
                let mut e = e.clone();
                e.id = cadmpeg_ir::ids::EdgeId::mint(remap(e.id.as_str())).unwrap();
                e.ends = e.ends.map(|ends| cadmpeg_ir::topology::EdgeEnds {
                    start: cadmpeg_ir::ids::VertexId::mint(remap(ends.start.as_str())).unwrap(),
                    end: cadmpeg_ir::ids::VertexId::mint(remap(ends.end.as_str())).unwrap(),
                });
                ir.geometry.edges.push(e);
            }
            for c in &base.geometry.coedges {
                let mut c = c.clone();
                c.id = cadmpeg_ir::ids::CoedgeId::mint(remap(c.id.as_str())).unwrap();
                c.edge = cadmpeg_ir::ids::EdgeId::mint(remap(c.edge.as_str())).unwrap();
                c.owner_loop = cadmpeg_ir::ids::LoopId::mint(remap(c.owner_loop.as_str())).unwrap();
                c.radial_next =
                    cadmpeg_ir::ids::CoedgeId::mint(remap(c.radial_next.as_str())).unwrap();
                ir.geometry.coedges.push(c);
            }
            for lp in &base.geometry.loops {
                let mut lp = lp.clone();
                lp.id = cadmpeg_ir::ids::LoopId::mint(remap(lp.id.as_str())).unwrap();
                lp.face = cadmpeg_ir::ids::FaceId::mint(remap(lp.face.as_str())).unwrap();
                let coedges: Vec<_> = lp
                    .coedges()
                    .iter()
                    .map(|id| cadmpeg_ir::ids::CoedgeId::mint(remap(id.as_str())).unwrap())
                    .collect();
                lp.boundary = cadmpeg_ir::topology::LoopBoundary::Ring(
                    cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).unwrap(),
                );
                ir.geometry.loops.push(lp);
            }
            for f in &base.geometry.faces {
                let mut f = f.clone();
                f.id = cadmpeg_ir::ids::FaceId::mint(remap(f.id.as_str())).unwrap();
                f.loops = match &f.loops {
                    cadmpeg_ir::topology::FaceLoops::Classified { outer, inner } => {
                        cadmpeg_ir::topology::FaceLoops::Classified {
                            outer: cadmpeg_ir::ids::LoopId::mint(remap(outer.as_str())).unwrap(),
                            inner: inner
                                .iter()
                                .map(|id| {
                                    cadmpeg_ir::ids::LoopId::mint(remap(id.as_str())).unwrap()
                                })
                                .collect(),
                        }
                    }
                    cadmpeg_ir::topology::FaceLoops::Unspecified { loops } => {
                        cadmpeg_ir::topology::FaceLoops::Unspecified {
                            loops: loops
                                .iter()
                                .map(|id| {
                                    cadmpeg_ir::ids::LoopId::mint(remap(id.as_str())).unwrap()
                                })
                                .collect(),
                        }
                    }
                    other => other.clone(),
                };
                ir.geometry.faces.push(f);
            }
        }
        assert!(ir.geometry.faces.len() >= 64);
        let session = MeasureSession::new(
            MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        );
        let pass_full_par = PassAllowance::with_limits(1 << 20, 1000, 1000);
        let pass_full_ser = PassAllowance::with_limits(1 << 20, 1000, 1000);
        let ((f_par, u_par), committed_full) =
            session.ring_findings_with_workers(&pass_full_par, 8);
        let (f_ser, u_ser) = session.ring_findings_range(&ir.geometry.faces, &pass_full_ser);
        assert_eq!(f_par, f_ser);
        assert_eq!(u_par, u_ser);
        assert_eq!(pass_full_par.used(), pass_full_ser.used());
        assert_eq!(committed_full, ir.geometry.faces.len());
        assert!(!f_par.is_empty());

        let pass_cap_par = PassAllowance::with_limits(1 << 20, 4, 4);
        let pass_cap_ser = PassAllowance::with_limits(1 << 20, 4, 4);
        let ((cf_par, cu_par), committed_cap) =
            session.ring_findings_with_workers(&pass_cap_par, 8);
        let (cf_ser, cu_ser) = session.ring_findings_range(&ir.geometry.faces, &pass_cap_ser);
        assert_eq!(cf_par, cf_ser);
        assert_eq!(cu_par, cu_ser);
        assert_eq!(pass_cap_par.used(), pass_cap_ser.used());
        assert_eq!(committed_cap, ir.geometry.faces.len());
        assert!(!cu_par.is_empty());

        let pass_cut_par = PassAllowance::with_limits(160, 40, 40);
        let pass_cut_ser = PassAllowance::with_limits(160, 40, 40);
        let ((xf_par, xu_par), committed_cut) =
            session.ring_findings_with_workers(&pass_cut_par, 8);
        let (xf_ser, xu_ser) = session.ring_findings_range(&ir.geometry.faces, &pass_cut_ser);
        assert_eq!(xf_par, xf_ser);
        assert_eq!(xu_par, xu_ser);
        assert_eq!(pass_cut_par.used(), pass_cut_ser.used());
        assert!(committed_cut > 0 && committed_cut < ir.geometry.faces.len());
        assert!(!xu_par.is_empty());

        let pass_tight_par = PassAllowance::with_limits(25, 1000, 1000);
        let pass_tight_ser = PassAllowance::with_limits(25, 1000, 1000);
        let ((tf_par, tu_par), committed_tight) =
            session.ring_findings_with_workers(&pass_tight_par, 8);
        let (tf_ser, tu_ser) = session.ring_findings_range(&ir.geometry.faces, &pass_tight_ser);
        assert_eq!(tf_par, tf_ser);
        assert_eq!(tu_par, tu_ser);
        assert_eq!(pass_tight_par.used(), pass_tight_ser.used());
        assert_eq!(committed_tight, 0);
        assert!(!tu_par.is_empty());
    }

    #[test]
    fn a_healthy_shell_keeps_its_flux_beside_a_shell_without_a_chart() {
        use crate::face::FaceNeeds;
        use crate::reason::UnavailableReason;
        use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::math::Point3;

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("fixture");
        let base_shell = ir.geometry.shells[0].id.clone();
        let region_id = ir.geometry.regions[0].id.clone();
        let shell1_id = cadmpeg_ir::ids::ShellId::mint("test:model:shell#broken").unwrap();
        let remap = |s: &str| format!("{s}_s1");

        let orig_curves = ir.geometry.curves.clone();
        let orig_surfaces = ir.geometry.surfaces.clone();
        let orig_vertices = ir.geometry.vertices.clone();
        let orig_edges = ir.geometry.edges.clone();
        let orig_coedges = ir.geometry.coedges.clone();
        let orig_loops = ir.geometry.loops.clone();
        let orig_faces = ir.geometry.faces.clone();

        for mut c in orig_curves {
            c.id = cadmpeg_ir::ids::CurveId::mint(remap(c.id.as_str())).unwrap();
            ir.geometry.curves.push(c);
        }
        for mut s in orig_surfaces {
            s.id = cadmpeg_ir::ids::SurfaceId::mint(remap(s.id.as_str())).unwrap();
            ir.geometry.surfaces.push(s);
        }
        for mut v in orig_vertices {
            v.id = cadmpeg_ir::ids::VertexId::mint(remap(v.id.as_str())).unwrap();
            ir.geometry.vertices.push(v);
        }
        for mut e in orig_edges {
            e.id = cadmpeg_ir::ids::EdgeId::mint(remap(e.id.as_str())).unwrap();
            match &mut e.carrier {
                cadmpeg_ir::topology::EdgeCarrier::Curve(curve)
                | cadmpeg_ir::topology::EdgeCarrier::Bounded(curve, _) => {
                    *curve = cadmpeg_ir::ids::CurveId::mint(remap(curve.as_str())).unwrap();
                }
                cadmpeg_ir::topology::EdgeCarrier::Free
                | cadmpeg_ir::topology::EdgeCarrier::Endpoints(_) => {}
            }
            e.ends = e.ends.map(|ends| cadmpeg_ir::topology::EdgeEnds {
                start: cadmpeg_ir::ids::VertexId::mint(remap(ends.start.as_str())).unwrap(),
                end: cadmpeg_ir::ids::VertexId::mint(remap(ends.end.as_str())).unwrap(),
            });
            ir.geometry.edges.push(e);
        }
        for mut c in orig_coedges {
            c.id = cadmpeg_ir::ids::CoedgeId::mint(remap(c.id.as_str())).unwrap();
            c.edge = cadmpeg_ir::ids::EdgeId::mint(remap(c.edge.as_str())).unwrap();
            c.owner_loop = cadmpeg_ir::ids::LoopId::mint(remap(c.owner_loop.as_str())).unwrap();
            c.radial_next = cadmpeg_ir::ids::CoedgeId::mint(remap(c.radial_next.as_str())).unwrap();
            ir.geometry.coedges.push(c);
        }
        for mut lp in orig_loops {
            lp.id = cadmpeg_ir::ids::LoopId::mint(remap(lp.id.as_str())).unwrap();
            lp.face = cadmpeg_ir::ids::FaceId::mint(remap(lp.face.as_str())).unwrap();
            let coedges: Vec<_> = lp
                .coedges()
                .iter()
                .map(|id| cadmpeg_ir::ids::CoedgeId::mint(remap(id.as_str())).unwrap())
                .collect();
            lp.boundary = cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(coedges, Vec::new()).unwrap(),
            );
            ir.geometry.loops.push(lp);
        }
        let mut s1_face_ids = Vec::new();
        for mut f in orig_faces {
            f.id = cadmpeg_ir::ids::FaceId::mint(remap(f.id.as_str())).unwrap();
            f.surface = cadmpeg_ir::ids::SurfaceId::mint(remap(f.surface.as_str())).unwrap();
            f.shell = shell1_id.clone();
            f.loops = match &f.loops {
                cadmpeg_ir::topology::FaceLoops::Classified { outer, inner } => {
                    cadmpeg_ir::topology::FaceLoops::Classified {
                        outer: cadmpeg_ir::ids::LoopId::mint(remap(outer.as_str())).unwrap(),
                        inner: inner
                            .iter()
                            .map(|id| cadmpeg_ir::ids::LoopId::mint(remap(id.as_str())).unwrap())
                            .collect(),
                    }
                }
                cadmpeg_ir::topology::FaceLoops::Unspecified { loops } => {
                    cadmpeg_ir::topology::FaceLoops::Unspecified {
                        loops: loops
                            .iter()
                            .map(|id| cadmpeg_ir::ids::LoopId::mint(remap(id.as_str())).unwrap())
                            .collect(),
                    }
                }
                other => other.clone(),
            };
            s1_face_ids.push(f.id.clone());
            ir.geometry.faces.push(f);
        }
        ir.geometry.shells.push(cadmpeg_ir::topology::Shell::new(
            shell1_id.clone(),
            region_id,
        ));
        ir.geometry.regions[0].push_shell(shell1_id.clone());

        let broken_surface_id = ir.geometry.faces[6].surface.clone();
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == broken_surface_id)
            .expect("broken surface")
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });

        let nurbs_surface_id = ir.geometry.faces[7].surface.clone();
        let rows =
            [0.0, 5.0, 10.0].map(|x| [0.0, 5.0, 10.0].map(|y| Point3::new(x, y, 10.0)).to_vec());
        let top_nurbs = NurbsSurface::new(
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0], false),
            NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 10.0, 10.0, 10.0], false),
            NurbsPoleGrid::Polynomial { rows: rows.into() },
            false,
        )
        .expect("top nurbs");
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == nurbs_surface_id)
            .expect("nurbs surface")
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(top_nurbs));

        let flipped_face_id = ir.geometry.faces[8].id.clone();
        ir.geometry.faces[8].sense = match ir.geometry.faces[8].sense {
            Sense::Forward => Sense::Reversed,
            Sense::Reversed => Sense::Forward,
        };
        ir.finalize();

        let ctx = service_context();
        let input = MeasureInput {
            ir: &ir,
            fidelity: None,
            geometry_transferred: true,
        };
        let session = MeasureSession::new(input, MeasureOptions::default());
        let placements = session.body_placements().expect("placements");
        let pass = PassAllowance::new(1 << 26);
        let row_pass = PassAllowance::new(0);
        let stage = super::Stage {
            measurer: &session,
            ctx: &ctx,
            pass: &pass,
            placements: &placements,
        };
        let mut measured = super::Measured::default();
        stage.checks(&mut measured).expect("checks");

        assert!(
            !measured.unsummed_shells.contains_key(base_shell.as_str()),
            "healthy shell must not be marked unsummed"
        );
        let unsummed = measured
            .unsummed_shells
            .get(shell1_id.as_str())
            .expect("broken shell must be marked unsummed");
        assert_eq!(unsummed.reason, UnavailableReason::CarrierUnknown);
        assert_eq!(unsummed.entity.as_deref(), Some(broken_surface_id.as_str()));

        for face in ir
            .geometry
            .faces
            .iter()
            .filter(|face| face.shell == base_shell)
        {
            let result = measured.faces.get(face.id.as_str()).expect("healthy face");
            assert!(
                matches!(result.flux, Some(Ok(_))),
                "healthy shell face {} lost its flux",
                face.id.as_str()
            );
        }
        for face_id in &s1_face_ids {
            let result = measured
                .faces
                .get(face_id.as_str())
                .expect("broken shell face");
            assert!(
                matches!(
                    &result.flux,
                    Some(Err(missing))
                        if missing.reason == UnavailableReason::CarrierUnknown
                            && missing.entity.as_deref() == Some(broken_surface_id.as_str())
                ),
                "broken shell face {} unexpected flux: {:?}",
                face_id.as_str(),
                result.flux
            );
        }

        let nurbs_face = session
            .owners
            .face(s1_face_ids[1].as_str())
            .expect("nurbs face");
        let body_id = ir.geometry.bodies[0].id.as_str();
        let origin = measured.origins.get(body_id).copied().expect("origin");
        let [with_flux_pass, skipped_flux_pass] =
            [PassAllowance::new(1 << 24), PassAllowance::new(1 << 24)];
        let [with_flux_slice, skipped_flux_slice] =
            [with_flux_pass.face_slice(), skipped_flux_pass.face_slice()];
        let make_input = |unsummed| FaceInput {
            work: Work::Orientation,
            owners: &session.owners,
            edges: &measured.edges,
            fidelity: None,
            body: Some(body_id),
            placement: Ok(Placement::identity()),
            flux_origin: Some(origin),
            unsummed,
        };
        let _ = make_input(None)
            .measure(
                &Eval {
                    ctx: &ctx,
                    index: &session.owners.index,
                    work: &with_flux_slice,
                },
                nurbs_face,
                FaceNeeds::Orientation,
            )
            .expect("measure with flux");
        let _ = make_input(Some(unsummed))
            .measure(
                &Eval {
                    ctx: &ctx,
                    index: &session.owners.index,
                    work: &skipped_flux_slice,
                },
                nurbs_face,
                FaceNeeds::Orientation,
            )
            .expect("measure without flux");
        assert!(
            skipped_flux_pass.used() < with_flux_pass.used(),
            "skipping flux should reduce work: {} vs {}",
            skipped_flux_pass.used(),
            with_flux_pass.used()
        );

        let (found, _) = session
            .findings_under(
                &ctx,
                &PassAllowance::new(1 << 26),
                &row_pass,
                &BTreeSet::new(),
            )
            .expect("findings");
        assert!(
            found.iter().any(|finding| {
                finding.check == Check::Orientation
                    && finding.entity.as_deref() == Some(flipped_face_id.as_str())
            }),
            "flipped face in broken shell must still report orientation finding: {found:#?}"
        );
        ctx.finish_session().expect("session");
    }

    #[test]
    fn declared_row_keeps_first_face_error_before_unchartable_face() {
        use cadmpeg_ir::declared_measures::{DeclaredMeasure, DeclaredQuantity, DeclaredTarget};
        use cadmpeg_ir::geometry::analytic::PlaneSurface;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
        use cadmpeg_ir::ids::DeclaredMeasureId;
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FiniteReal;

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("fixture");
        ir.finalize();
        let first_face_id = ir.geometry.faces[0].id.clone();
        let first_surface_id = ir.geometry.faces[0].surface.clone();
        let second_surface_id = ir.geometry.faces[1].surface.clone();
        let body_id = ir.geometry.bodies[0].id.clone();

        let first_surface = ir
            .geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == first_surface_id)
            .expect("first surface");
        if let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) =
            &first_surface.geometry
        {
            let origin = plane.origin().get();
            let axis = *plane.frame().axis().as_raw();
            let shifted = PlaneSurface::new(
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(
                    origin.x + 5.0 * axis.x,
                    origin.y + 5.0 * axis.y,
                    origin.z + 5.0 * axis.z,
                ))
                .expect("point"),
                plane.frame().clone(),
            );
            first_surface.geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(shifted));
        } else {
            panic!("expected plane");
        }
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == second_surface_id)
            .expect("second surface")
            .geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
        ir.model.declared_measures.push(DeclaredMeasure::new(
            DeclaredMeasureId::mint("test:model:declared_measure#volume").expect("id"),
            DeclaredTarget::Bodies {
                bodies: vec![body_id.clone()],
            },
            DeclaredQuantity::Volume {
                value: FiniteReal::new(1000.0).expect("finite"),
            },
        ));
        ir.finalize();

        let ctx = service_context();
        let session = MeasureSession::new(
            MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        );
        let scope: BTreeSet<&str> = [body_id.as_str()].into_iter().collect();
        let placements = session.body_placements().expect("placements");
        let row_pass = PassAllowance::new(1 << 26);
        let measured = super::Stage {
            measurer: &session,
            ctx: &ctx,
            pass: &row_pass,
            placements: &placements,
        }
        .rows(&scope)
        .expect("rows");
        assert!(
            measured.unsummed_shells.is_empty(),
            "Stage::rows must not mark shells unsummed"
        );
        let first_result = measured
            .faces
            .get(first_face_id.as_str())
            .expect("first face");
        let Some(Err(first_missing)) = &first_result.flux else {
            panic!(
                "expected first face flux error, got {:?}",
                first_result.flux
            );
        };
        assert_ne!(
            first_missing.reason,
            crate::reason::UnavailableReason::CarrierUnknown
        );
        let bodies = measured.bodies(&session, &placements);
        let row = bodies.row(&ir.geometry.bodies[0]);
        let volume = row.volume().as_ref().expect("volume");
        let crate::value::Quantity::Unavailable(unavailable) = volume else {
            panic!("expected unavailable volume, got {volume:?}");
        };
        assert_eq!(
            unavailable.reason(),
            crate::reason::UnavailableReason::AggregateMemberUnavailable
        );
        assert!(
            unavailable.message().contains(first_missing.reason.code()),
            "Stage::rows volume must report first face's error code {}: {unavailable:?}",
            first_missing.reason.code()
        );
        assert!(
            !unavailable
                .message()
                .contains(crate::reason::UnavailableReason::CarrierUnknown.code()),
            "Stage::rows volume must not substitute second face's carrier.unknown: {unavailable:?}"
        );
        ctx.finish_session().expect("session");
    }

    #[test]
    fn a_wrong_suspect_guess_keeps_its_shell_flux() {
        use crate::face::FaceNeeds;
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};
        use cadmpeg_ir::ids::ProceduralSurfaceId;
        use cadmpeg_ir::math::Vector3;

        let mut ir = cadmpeg_ir::examples::unit_cube().expect("fixture");
        let shell_id = ir.geometry.shells[0].id.clone();
        ir.finalize();
        let face_id = ir.geometry.faces[0].id.clone();
        let surface_id = ir.geometry.faces[0].surface.clone();
        let plane = match &ir
            .geometry
            .surfaces
            .iter()
            .find(|s| s.id == surface_id)
            .expect("surface")
            .geometry
        {
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(plane),
            ) => plane.clone(),
            _ => panic!("expected plane"),
        };
        let origin = plane.origin().get();
        let eu = *plane.frame().reference().as_raw();
        let ev = plane.frame().axis().as_raw().cross(eu);
        let directrix = cadmpeg_ir::ids::CurveId::mint("test:model:curve#directrix").unwrap();
        ir.geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
            directrix.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(origin, eu).unwrap(),
                ),
            ),
        ));
        let construction = ProceduralSurfaceId::mint("test:model:construction#sweep").unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::LinearSweep(
                cadmpeg_ir::geometry::surface_payloads::LinearSweepSurfaceConstruction::try_new(
                    directrix,
                    Vector3::new(ev.x, ev.y, ev.z),
                )
                .unwrap(),
            ),
            None,
        ));
        ir.geometry
            .surfaces
            .iter_mut()
            .find(|s| s.id == surface_id)
            .expect("surface")
            .geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
        ir.finalize();

        let ctx = service_context();
        let session = MeasureSession::new(
            MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            },
            MeasureOptions::default(),
        );
        let placements = session.body_placements().expect("placements");
        let pass = PassAllowance::new(1 << 26);
        let stage = super::Stage {
            measurer: &session,
            ctx: &ctx,
            pass: &pass,
            placements: &placements,
        };
        let mut measured = super::Measured::default();
        let all_faces: Vec<(&cadmpeg_ir::topology::Face, FaceNeeds)> = ir
            .geometry
            .faces
            .iter()
            .map(|face| (face, FaceNeeds::Orientation))
            .collect();
        let edges = ir.geometry.edges.iter().map(|e| e.id.as_str()).collect();
        stage
            .edges(&mut measured, edges, Work::Orientation)
            .expect("edges");
        measured.closed = stage.closed(&measured.edges, |_| true);
        let closed = measured.closed.clone();
        stage.origins(&mut measured, &closed);
        let (suspects, _) = stage.split_unchartable_suspects(&mut measured, &all_faces);
        assert_eq!(
            suspects
                .iter()
                .map(|(face, _)| face.id.as_str())
                .collect::<Vec<_>>(),
            [face_id.as_str()],
            "the cache-less procedural face should be picked as the shell suspect"
        );
        stage.checks(&mut measured).expect("checks");

        assert!(
            !measured.unsummed_shells.contains_key(shell_id.as_str()),
            "a chartable suspect must not mark its shell unsummed"
        );
        assert!(
            matches!(
                measured
                    .faces
                    .get(face_id.as_str())
                    .and_then(|r| r.flux.as_ref()),
                Some(Ok(_))
            ),
            "suspect face should keep its measured flux"
        );
        for face in &ir.geometry.faces {
            let result = measured.faces.get(face.id.as_str()).expect("face");
            assert!(
                matches!(result.flux, Some(Ok(_))),
                "face {} lost its flux after wrong suspect guess",
                face.id.as_str()
            );
        }
        ctx.finish_session().expect("session");
    }
}
