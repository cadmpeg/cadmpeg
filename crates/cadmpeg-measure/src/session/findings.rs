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

use crate::{fast_map, FastMap};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Condvar, Mutex, PoisonError};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::declared_measures::DeclaredQuantity;
use cadmpeg_ir::ids::ShellId;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::check::{Check, Finding, RuleName};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::loop_order::LoopOrderError;
use cadmpeg_ir::topology::{Body, Edge, Face, LoopBoundary};

use super::{
    face_weight, faces_by_inverted_boundary, measured_faces_in_order, measured_in_order,
    MeasureSession,
};
use crate::body::{closure, BodyInput};
use crate::budget::{ItemKind, PassAllowance};
use crate::canonical::placement::Placement;
use crate::context::{Eval, Work};
use crate::edges::{measure_edge, EdgeGeometry};
use crate::face::{FaceInput, FaceNeeds, FaceResult, Verdict};
use crate::failure::Outcome;
use crate::owners::Owners;
use crate::reason::{CaveatCode, UnavailableReason};
use crate::report::{BodyMeasures, ListedOrder, NormalReading, WitnessKind};
use crate::traversal::traverse_counted;
use crate::witness::{established, WitnessInput};

/// The serialized name of a normal reading.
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
        check,
        rule,
        severity: Severity::Warning,
        message,
        entity: Some(entity.to_owned()),
        related,
    }
}

impl<'ir> MeasureSession<'_, 'ir> {
    /// The ring-order and orientation findings of the document, under one
    /// pass allowance. A session refusal of `ctx` ends the call.
    pub(super) fn orientation_findings(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<Finding>, ResourceLimit> {
        self.combined_findings_and_rows(ctx, &BTreeSet::new())
            .map(|(findings, _)| findings)
    }

    /// The findings of the document with the rows of the bodies in
    /// `declared_scope`. Such a body is measured once, for its row and for
    /// its findings, under a pass allowance for the rows.
    pub(super) fn combined_findings_and_rows(
        &self,
        ctx: &DecodeContext<'_>,
        declared_scope: &BTreeSet<&'ir str>,
    ) -> Result<(Vec<Finding>, Vec<BodyMeasures>), ResourceLimit> {
        let pass = self.pass("measurement findings allowance")?;
        let row_pass = self.pass("measurement pass allowance")?;
        self.findings_under(ctx, &pass, &row_pass, declared_scope)
    }

    /// The findings under `pass`, and the rows of the bodies in
    /// `declared_scope` under `row_pass`. What `row_pass` did not finish of
    /// them is measured under `pass` with the other bodies. A face or edge
    /// whose slice refused a charge is starved: no finding names it or the
    /// body that owns it, and the info finding counts the faces and bodies
    /// left unchecked.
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
                unchecked_bodies += 1;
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
            findings.push(Finding {
                rule: cadmpeg_ir::rule_name!(
                    "measure/findings.measurement-checks-skipped-findings-allowance-ran"
                ),
                check: Check::MeasurementIncomplete,
                severity: Severity::Info,
                message: format!(
                    "measurement checks were skipped: the findings allowance ran out before {} \
                     and {} were checked",
                    counted(unchecked.len(), "face", "faces"),
                    counted(unchecked_bodies, "body", "bodies")
                ),
                entity: None,
                related: Vec::new(),
            });
        }
        Ok((findings, rows))
    }

    /// Whether a loop of `face` uses an edge in `starved`.
    fn uses_starved_edge(&self, face: &Face, starved: &BTreeSet<&str>) -> bool {
        self.face_edges(face).any(|edge| starved.contains(edge))
    }

    /// The edges that the loops of `face` use, once for each use.
    fn face_edges<'a>(&'a self, face: &'a Face) -> impl Iterator<Item = &'ir str> + 'a {
        face.loops
            .stated()
            .filter_map(|loop_id| self.owners.loop_(loop_id.as_str()))
            .flat_map(cadmpeg_ir::topology::Loop::coedges)
            .filter_map(|coedge| self.owners.coedge(coedge.as_str()))
            .map(|coedge| coedge.edge.as_str())
    }

    /// One finding per face ring whose listed coedges are not a closed
    /// traversal by vertex identity, and the faces with a ring left
    /// unchecked when the face's slice ran out.
    fn ring_findings(&self, pass: &PassAllowance) -> (Vec<Finding>, BTreeSet<&'ir str>) {
        self.ring_findings_with_workers(pass, cadmpeg_core::parallelism())
            .0
    }

    /// Runs [`Self::ring_findings`] with an explicit worker count, returning
    /// the findings/unchecked set alongside how many prefix faces committed
    /// through the parallel frontier.
    fn ring_findings_with_workers(
        &self,
        pass: &PassAllowance,
        workers: usize,
    ) -> ((Vec<Finding>, BTreeSet<&'ir str>), usize) {
        const RING_BATCH_CAP: usize = 32;
        struct RingFrontier {
            next: usize,
            reserved: usize,
            active: usize,
            results: Vec<Option<(Vec<Finding>, bool, usize)>>,
        }

        let faces = &self.input.ir.geometry.faces;
        if faces.len() < 64 || workers <= 1 {
            return (self.ring_findings_range(faces, pass), 0);
        }
        let face_limit = pass.face_limit();
        let edge_limit = pass.edge_limit();
        let Some(spare) = pass.remaining().checked_sub(face_limit) else {
            return (self.ring_findings_range(faces, pass), 0);
        };
        if face_limit == 0 || spare < face_limit {
            return (self.ring_findings_range(faces, pass), 0);
        }

        let frontier = Mutex::new(RingFrontier {
            next: 0,
            reserved: 0,
            active: 0,
            results: std::iter::repeat_with(|| None).take(faces.len()).collect(),
        });
        let cvar = Condvar::new();
        let worker_count = workers.min(faces.len());
        cadmpeg_core::parallelism::Schedule::at_once(worker_count).map(worker_count, |_| loop {
            let range = {
                let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
                loop {
                    let avail_slots = spare
                        .checked_sub(state.reserved)
                        .map_or(0, |rem| rem / face_limit);
                    if state.next < faces.len() && avail_slots > 0 {
                        let remaining_faces = faces.len() - state.next;
                        let target_batch = (avail_slots / worker_count).clamp(1, RING_BATCH_CAP);
                        let batch = target_batch.min(avail_slots).min(remaining_faces);
                        let Some(reserve) = batch.checked_mul(face_limit) else {
                            cvar.notify_all();
                            return;
                        };
                        let Some(next_reserved) = state.reserved.checked_add(reserve) else {
                            cvar.notify_all();
                            return;
                        };
                        let start = state.next;
                        let end = start + batch;
                        state.next = end;
                        state.reserved = next_reserved;
                        state.active += 1;
                        break (start, end, reserve);
                    }
                    if state.active == 0 || state.next >= faces.len() {
                        cvar.notify_all();
                        return;
                    }
                    state = cvar.wait(state).unwrap_or_else(PoisonError::into_inner);
                }
            };
            let (start, end, reserve) = range;
            let mut batch_out = Vec::with_capacity(end - start);
            let mut batch_used = 0_usize;
            for face in &faces[start..end] {
                let local_pass = PassAllowance::with_limits(face_limit, face_limit, edge_limit);
                let slice = local_pass.face_slice();
                let (face_findings, face_unchecked) = self.ring_findings_with_slice(face, &slice);
                drop(slice);
                let face_used = local_pass.used().min(face_limit);
                batch_used = batch_used.checked_add(face_used).unwrap_or(reserve);
                batch_out.push((face_findings, face_unchecked, face_used));
            }
            let refund = reserve.checked_sub(batch_used);
            let mut state = frontier.lock().unwrap_or_else(PoisonError::into_inner);
            for (offset, entry) in batch_out.into_iter().enumerate() {
                state.results[start + offset] = Some(entry);
            }
            if let Some(next_reserved) =
                refund.and_then(|refund| state.reserved.checked_sub(refund))
            {
                state.reserved = next_reserved;
            }
            state.active -= 1;
            cvar.notify_all();
        });

        let state = frontier
            .into_inner()
            .unwrap_or_else(PoisonError::into_inner);
        let mut findings = Vec::new();
        let mut unchecked = BTreeSet::new();
        let mut committed = 0_usize;
        let mut total_used = 0_usize;
        for (idx, entry) in state.results.into_iter().enumerate() {
            let Some((face_findings, face_unchecked, face_used)) = entry else {
                break;
            };
            let Some(next_used) = total_used.checked_add(face_used) else {
                break;
            };
            if next_used > spare {
                break;
            }
            total_used = next_used;
            findings.extend(face_findings);
            if face_unchecked {
                unchecked.insert(faces[idx].id.as_str());
            }
            committed = idx + 1;
        }
        if total_used > 0 {
            // discarded-value: frontier reservations kept total_used <= spare < pass.remaining().
            let _ = pass.charge_committed(total_used);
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

/// What the stages measured.
#[derive(Default)]
struct Measured<'ir> {
    edges: FastMap<&'ir str, EdgeGeometry<'ir>>,
    faces: FastMap<&'ir str, FaceResult<'ir>>,
    /// The bodies of the last stage whose shells are all closed.
    closed: BTreeSet<&'ir str>,
    /// The reference point of each body whose fluxes the faces hold.
    origins: FastMap<&'ir str, Point3>,
    /// The edges and faces that a slice of the last stage did not finish, and
    /// the bodies that lack the detail of a face.
    starved: BTreeSet<&'ir str>,
    witnesses_ran_out: bool,
}

impl<'ir> Measured<'ir> {
    /// Whether the stages did all the work that the findings of `body` read.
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

/// Measurement work under one allowance.
struct Stage<'a, 'ir> {
    measurer: &'a MeasureSession<'a, 'ir>,
    ctx: &'a DecodeContext<'a>,
    pass: &'a PassAllowance,
    placements: &'a FastMap<&'ir str, Outcome<Placement>>,
}

impl<'ir> Stage<'_, 'ir> {
    /// Every quantity of the rows of the bodies in `scope`.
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
        // A declared volume or centroid can print the adaptive error itself.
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

    /// What the findings read of every face and body, where `measured` lacks
    /// it: no stage measured it, or a slice of the stage before did not
    /// finish it.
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
            .flat_map(|(face, _)| self.measurer.face_edges(face))
            .filter(|edge| starved.contains(edge) || !measured.edges.contains_key(edge))
            .collect();
        self.edges(measured, edges, Work::Orientation)?;
        measured.closed = self.closed(&measured.edges, |_| true);
        let closed = measured.closed.clone();
        // No finding reads a flux of an open body.
        measured.origins.retain(|body, _| closed.contains(body));
        self.origins(measured, &closed);
        let results = self.faces(measured, &faces, Work::Orientation)?;
        self.keep_faces(measured, &faces, results);
        let coarse = faces.iter().map(|(face, _)| face.id.as_str()).collect();
        self.detail(measured, &coarse)?;
        self.witnesses(measured)
    }

    /// Measure the edges `ids` under `work`.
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
        let results = measured_in_order(
            self.ctx,
            self.pass,
            ItemKind::Edge,
            cadmpeg_core::parallelism(),
            &needed,
            |ctx, slice, &(id, edge)| {
                let eval = Eval {
                    ctx,
                    index,
                    work: slice,
                };
                let placement = placement_in(placements, owners.edge_body(id));
                measure_edge(&eval, owners, edge, &placement, work)
            },
        )?;
        measured.edges.reserve(needed.len());
        for (&(id, _), (geometry, exhausted)) in needed.iter().zip(results) {
            if exhausted {
                measured.starved.insert(id);
            }
            measured.edges.insert(id, geometry);
        }
        Ok(())
    }

    /// The bodies that `member` admits whose shells are all closed over
    /// `edges`.
    fn closed(
        &self,
        edges: &FastMap<&'ir str, EdgeGeometry<'ir>>,
        member: impl Fn(&str) -> bool,
    ) -> BTreeSet<&'ir str> {
        let owners = &self.measurer.owners;
        let bodies = &self.measurer.input.ir.geometry.bodies;
        bodies
            .iter()
            .filter(|body| member(body.id.as_str()) && all_shells_closed(owners, edges, body))
            .map(|body| body.id.as_str())
            .collect()
    }

    /// Give each of `bodies` a reference point for its fluxes. A body keeps
    /// the one that its measured faces refer to.
    fn origins(&self, measured: &mut Measured<'ir>, bodies: &BTreeSet<&'ir str>) {
        let Measured { edges, origins, .. } = measured;
        for &body in bodies {
            origins.entry(body).or_insert_with(|| {
                let placement = placement_in(self.placements, Some(body));
                self.measurer.flux_origin(body, edges, &placement)
            });
        }
    }

    /// `faces` in order under `work`, each with whether its slice ran out.
    /// A face has a flux when its body has a reference point.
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
        measured_faces_in_order(
            self.ctx,
            self.pass,
            cadmpeg_core::parallelism(),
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
                    input.measure_for(&eval, face, needs)
                }
            },
        )
    }

    /// Keep the results of `faces`.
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

    /// Measure again, with their areas or adaptive errors, the faces of
    /// `coarse` whose orientation readings leave that detail open. A
    /// shell-sign witness bounds its uncertainty with the area of every
    /// member, and a closure warning prints the adaptive error.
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
            // A witness can establish the last orientation and make the
            // body's closure error observable for the first time.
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
            // The face check finished. Only the shell witness and the body
            // check lack a reading, so keep the original face findings.
            if let Some(original) = measured.faces.get_mut(face.id.as_str()) {
                original.flux = None;
            }
            measured.starved.extend(owners.face_body(face));
        }
        Ok(())
    }

    /// Run the witnesses over the measured faces.
    fn witnesses(&self, measured: &mut Measured<'ir>) -> Result<(), ResourceLimit> {
        let slice = self.pass.face_slice();
        WitnessInput {
            owners: &self.measurer.owners,
            edges: &measured.edges,
            pass: self.pass,
            eval: Eval {
                ctx: self.ctx,
                index: &self.measurer.owners.index,
                work: &slice,
            },
            placements: self.placements,
        }
        .run(&mut measured.faces)?;
        measured.witnesses_ran_out = slice.exhausted();
        self.ctx.resource_refusal().map_or(Ok(()), Err)
    }
}

/// The placement of `body` in `placements`, the identity for no body.
fn placement_in(
    placements: &FastMap<&str, Outcome<Placement>>,
    body: Option<&str>,
) -> Outcome<Placement> {
    body.and_then(|body| placements.get(body))
        .cloned()
        .unwrap_or(Ok(Placement::identity()))
}

/// Whether `body` states all of its shells, and each has faces and is closed
/// over `edges`.
fn all_shells_closed<'ir>(
    owners: &Owners<'_, 'ir>,
    edges: &FastMap<&'ir str, EdgeGeometry<'ir>>,
    body: &Body,
) -> bool {
    let Some(regions) = owners.complete_body_shells(&body.id) else {
        return false;
    };
    let no_faces = fast_map();
    let mut shells = regions
        .into_iter()
        .flatten()
        .filter_map(|shell| owners.shell(shell.as_str()))
        .peekable();
    shells.peek().is_some()
        && shells.all(|shell| {
            !owners.stated_shell_faces(&shell.id).is_empty()
                && closure(owners, &no_faces, edges, shell).closed()
        })
}

/// Whether the sign of the volume of `shell` can settle its unconfirmed
/// faces: every face has a flux and none of them conflicts.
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

/// `count` followed by the singular or plural noun.
fn counted(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

/// One finding per coedge of the face whose pcurve uses are listed from its
/// end to its start.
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
    use crate::canonical::placement::Placement;
    use crate::context::{Eval, Work};
    use crate::edges::measure_edge;
    use crate::face::FaceInput;
    use crate::flux::Flux;
    use crate::session::{MeasureInput, MeasureOptions, MeasureSession};
    use crate::test_support::builders::{
        rotated_cuboid, rotation, service_context, TEST_ABSOLUTE_FLOOR,
    };

    /// The cube with its first face flipped and its first ring listed in
    /// reversed order: one ring-order and two orientation findings.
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

    /// The findings of the defective cube where `declared` bodies have a row
    /// under an allowance of `rows`.
    fn declared_findings_under(allowance: usize, rows: usize, declared: &[&str]) -> Vec<Finding> {
        findings_of(&defective_cube(), allowance, rows, declared)
    }

    /// The findings of `ir` where `declared` bodies have a row under an
    /// allowance of `rows`.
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

    /// The one info finding of a pass that ran out, with the faces and
    /// bodies it did not check.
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

    /// The split square lies inside the first span of a triangular prism.
    /// Its other two spans close the seam in v.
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
        ir.geometry.surfaces.push(Surface {
            id: support.clone(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(prism)),
            source_object: None,
        });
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

    /// Items whose slices charge different work, some more than a slice
    /// holds: under every allowance the parallel measurement gives the
    /// results, charges and exhaustion of measuring them in order.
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
            // Several workers whatever `CADMPEG_THREADS` says, so that the
            // parallel path runs.
            let got = super::measured_in_order(&ctx, &parallel, ItemKind::Edge, 4, &units, measure)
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

    /// A body with a declared measure has the findings of the same body
    /// without one, under every allowance of its row. An allowance that ends
    /// inside the row leaves the checks to the findings allowance.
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

    /// One face on a curved patch with straight sides over the unit square,
    /// with the sense against its ring.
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

    /// No finding reads a flux of an open body, so a declared measure of one
    /// spends nothing on it.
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

    /// The volume and closure fluxes of every planar face of `ir`, from the
    /// findings pass and from a measurement pass, about one flux origin.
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
                }
                .measure(&eval, face)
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

    /// On a plane `d·N` is constant over the face, so the findings pass
    /// takes the volume and closure fluxes from the area: they agree with
    /// the quadrature of a measurement pass within both error estimates.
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

    /// A 100 000 × 1 × 1 bar turned about (1, 2, 3). Each end face lies far
    /// from the body's flux origin relative to its own size; on a plane the
    /// volume and closure fluxes follow from the area, so the whole bar is
    /// checked within the findings allowance and has no finding.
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
            placement: Ok(crate::canonical::placement::Placement::identity()),
            flux_origin: Some(Point3::new(0.0, 0.0, 0.0)),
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
            .measure_for(&eval_cf, face, FaceNeeds::ClosureFlux)
            .expect("closure flux");
        let res_rep = input
            .measure_for(&eval_rep, face, FaceNeeds::Report)
            .expect("report");

        // ClosureFlux skips area computation (left as not_computed).
        assert!(matches!(
            &res_cf.row.measures.area,
            Quantity::Unavailable(u) if u.reason() == UnavailableReason::EvaluationWorkExhausted
        ));
        // Flux values and adaptive error bounds match Report bit-for-bit.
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
    fn in_order_face_dispatch_skips_heavy_tail_after_budget_cutoff() {
        use cadmpeg_ir::topology::{BodyKind, Sense};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let mut builder = crate::test_support::builders::Builder::new();
        let nurbs_rows: Vec<Vec<([f64; 3], f64)>> = (0..4)
            .map(|i| {
                (0..4)
                    .map(|j| {
                        (
                            [f64::from(i), f64::from(j), 0.1 * f64::from(i + j)],
                            1.0 + 0.1 * f64::from((i + j) % 3),
                        )
                    })
                    .collect()
            })
            .collect();
        let prefix_count = 48_usize;
        let tail_count = 16_usize;
        for idx in 0..prefix_count {
            let p = builder.plane(
                [f64::from(u32::try_from(idx).unwrap()) * 10.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            );
            builder.face(&p, Sense::Forward, &[], false);
        }
        for _ in 0..tail_count {
            let nurbs = builder.nurbs(
                (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
                (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
                &nurbs_rows,
            );
            builder.face(&nurbs, Sense::Forward, &[], false);
        }
        let ir = builder.finish(BodyKind::Sheet);
        let ctx = service_context();
        let items: Vec<usize> = (0..ir.geometry.faces.len()).collect();
        // Tight allowance: prefix exhausts PassAllowance well before the heavy NURBS tail.
        let allowance = 1_000_usize;
        let pass_serial = PassAllowance::with_limits(allowance, 600, 600);
        let pass_par = PassAllowance::with_limits(allowance, 600, 600);
        let tail_executed = AtomicUsize::new(0);
        let measure_fn = |_ctx: &super::DecodeContext<'_>, slice: &ItemBudget<'_>, &idx: &usize| {
            let cost = if idx >= prefix_count { 500 } else { 50 };
            let charged = slice.charge(cost).is_ok();
            Ok((idx, cost, charged, slice.remaining()))
        };
        let serial = super::super::cut::measured_until(
            &ctx,
            &pass_serial,
            ItemKind::Face,
            1,
            &items,
            measure_fn,
            super::super::cut::Every,
        )
        .unwrap();
        let parallel = super::super::cut::measured_until(
            &ctx,
            &pass_par,
            ItemKind::Face,
            8,
            &items,
            |ctx, slice, idx| {
                let res = measure_fn(ctx, slice, idx)?;
                if *idx >= prefix_count && res.2 {
                    tail_executed.fetch_add(1, Ordering::Relaxed);
                }
                Ok(res)
            },
            super::super::cut::Every,
        )
        .unwrap();
        assert_eq!(parallel, serial);
        assert_eq!(pass_par.used(), pass_serial.used());
        assert!(serial.iter().any(|&(_, exhausted)| exhausted));
        assert_eq!(
            tail_executed.load(Ordering::Relaxed),
            0,
            "workers must not jump ahead to evaluate ultra-heavy tail faces past the prefix cutoff"
        );
    }

    #[test]
    fn ring_findings_parallel_matches_serial_and_starvation() {
        let base = defective_cube();
        let mut ir = cadmpeg_ir::CadIr::empty();
        let surf = base.geometry.surfaces[0].clone();
        let shell = base.geometry.shells[0].clone();
        ir.geometry.surfaces.push(surf);
        ir.geometry.shells.push(shell);
        // Replicate the defective cube's faces/loops/coedges/edges/vertices 14× (84 faces >= 64).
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

        // Per-face cap exhaustion with plenty of pass allowance must commit
        // all faces in parallel without falling back serially.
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

        // Tight pass allowance stops dispatching at the prefix cutoff and
        // matches serial findings, unchecked faces, and work usage exactly.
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
}
