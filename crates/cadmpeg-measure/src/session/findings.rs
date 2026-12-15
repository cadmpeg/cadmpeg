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

use crate::{fast_map, fast_map_with_capacity, FastMap};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, ResourceLimit};
use cadmpeg_ir::declared_measures::DeclaredQuantity;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::report::check::{Check, Finding, RuleName};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::topology::{Edge, Face, LoopBoundary};

use super::cut::{measured_until_weighted, Dispatch, Every};
use super::{faces_by_inverted_boundary, measured_in_order, Measurer};
use crate::body::{closure, BodyInput};
use crate::budget::{ItemBudget, ItemKind, PassAllowance};
use crate::canonical::placement::Placement;
use crate::context::{Eval, Work};
use crate::edges::{measure_edge, EdgeGeometry};
use crate::face::{FaceInput, FaceNeeds, FaceResult, Verdict};
use crate::failure::Outcome;
use crate::reason::CaveatCode;
use crate::report::{BodyMeasures, ListedOrder, NormalReading, RegionRule, WitnessKind};
use crate::traversal::{traverse_counted, TraversalError};
use crate::witness::WitnessInput;

fn measured_in_order_weighted<'i, I: Sync, T: Send>(
    ctx: &DecodeContext<'_>,
    pass: &PassAllowance,
    kind: ItemKind,
    workers: usize,
    items: &'i [I],
    weights: &[u64],
    measure: impl Fn(&DecodeContext<'_>, &ItemBudget<'_>, &'i I) -> Result<T, ResourceLimit> + Sync,
) -> Result<Vec<(T, bool)>, ResourceLimit> {
    measured_until_weighted(
        ctx,
        pass,
        kind,
        Dispatch::Weighted { workers, weights },
        items,
        measure,
        Every,
    )
}

/// Deterministic static dispatch weight for scheduling `face` heaviest-first while preserving
/// exact input order on commit (`Canal` > `Procedural` > `Nurbs` > `Analytic`).
fn face_dispatch_weight(owners: &crate::owners::Owners<'_>, face: &Face) -> u64 {
    let mut boundary_edges = 0_u64;
    let mut boundary_poles = 0_u64;
    let mut inverted_poles = 0_u64;
    for loop_id in face.loops.stated() {
        let Some(loop_) = owners.loop_(loop_id.as_str()) else {
            continue;
        };
        for coedge_id in loop_.coedges() {
            let Some(coedge) = owners.coedge(coedge_id.as_str()) else {
                continue;
            };
            boundary_edges += 1;
            let poles = owners
                .edge(coedge.edge.as_str())
                .and_then(|edge| edge.curve())
                .and_then(|curve| owners.curve(curve.as_str()))
                .and_then(|curve| curve.geometry.solved())
                .map_or(1_u64, |solved| match solved {
                    SolvedCurveGeometry::Nurbs(nurbs) => {
                        u64::try_from(nurbs.pole_count()).unwrap_or(1)
                    }
                    _ => 1,
                });
            boundary_poles += poles;
            if coedge.pcurves.is_empty() {
                inverted_poles += poles;
            }
        }
    }
    let Some(mut surface) = owners.surface(face.surface.as_str()) else {
        return 100 + boundary_edges;
    };
    let mut depth = 0_usize;
    while depth < 16 {
        depth += 1;
        let SurfaceGeometry::Procedural { construction, .. } = &surface.geometry else {
            break;
        };
        let Some(ProceduralSurfaceDefinition::CurveBounded { support, .. }) = owners
            .procedural_surface(construction.as_str())
            .map(cadmpeg_ir::geometry::ProceduralSurface::definition)
        else {
            break;
        };
        let Some(next) = owners.surface(support.as_str()) else {
            break;
        };
        surface = next;
    }
    match &surface.geometry {
        SurfaceGeometry::Procedural {
            construction,
            cache,
        } => {
            let definition = owners
                .procedural_surface(construction.as_str())
                .map(cadmpeg_ir::geometry::ProceduralSurface::definition);
            if matches!(
                definition,
                Some(ProceduralSurfaceDefinition::Blend(blend)) if blend.native().is_none()
            ) {
                return 100_000 + boundary_poles * 16;
            }
            if matches!(definition, Some(ProceduralSurfaceDefinition::Offset(_))) || cache.is_none()
            {
                return 50_000 + boundary_poles * 8;
            }
            if let Some(SolvedSurfaceGeometry::Nurbs(nurbs)) = cache {
                let u_poles = u64::try_from(nurbs.u_count()).unwrap_or(0);
                let v_poles = u64::try_from(nurbs.v_count()).unwrap_or(0);
                return 1_000 + u_poles * v_poles + inverted_poles * 64;
            }
            50_000 + boundary_poles * 8
        }
        SurfaceGeometry::Solved(solved) => {
            let mut solved = solved;
            while let SolvedSurfaceGeometry::Transformed(placed) = solved {
                solved = placed.basis();
            }
            if let SolvedSurfaceGeometry::Nurbs(nurbs) = solved {
                let u_poles = u64::try_from(nurbs.u_count()).unwrap_or(0);
                let v_poles = u64::try_from(nurbs.v_count()).unwrap_or(0);
                1_000 + u_poles * v_poles + inverted_poles * 64
            } else {
                100 + boundary_edges
            }
        }
    }
}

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

impl<'ir> Measurer<'ir> {
    /// The ring-order and orientation findings of the document, under one
    /// pass allowance. A session refusal of `ctx` ends the call.
    pub(super) fn orientation_findings(
        &self,
        ctx: &DecodeContext<'_>,
    ) -> Result<Vec<Finding>, ResourceLimit> {
        self.findings_under(ctx, &self.pass("measurement findings allowance")?)
    }

    /// Combined orientation findings and declared-measure body rows in one
    /// measurement pass so bodies covered by `declared_scope` are measured
    /// once rather than once per pass.
    pub(super) fn combined_findings_and_rows(
        &self,
        ctx: &DecodeContext<'_>,
        declared_scope: &BTreeSet<&'ir str>,
    ) -> Result<(Vec<Finding>, Vec<BodyMeasures>), ResourceLimit> {
        let orientation_pass = self.pass("measurement findings allowance")?;
        let declared_pass = self.pass("measurement pass allowance")?;
        let (mut findings, mut unchecked) = self.ring_findings(&orientation_pass);
        let placements = self.body_placements()?;
        let pass = CombinedPass {
            measurer: self,
            ctx,
            orientation_pass: &orientation_pass,
            declared_pass: &declared_pass,
            placements: &placements,
            declared_scope,
        };
        let scope = pass.collect_scope();
        let mut starved: BTreeSet<&'ir str> = BTreeSet::new();
        let edges = pass.measure_edges(&scope, &mut starved)?;
        let (flux_bodies, flux_origins) = pass.flux_origins(&edges);
        let mut measured =
            pass.measure_faces(&scope, &edges, &flux_bodies, &flux_origins, &mut starved)?;
        let witness_slice = declared_pass.face_slice();
        WitnessInput {
            owners: &self.owners,
            edges: &edges,
            pass: &declared_pass,
            eval: Eval {
                ctx,
                index: &self.owners.index,
                work: &witness_slice,
            },
            placements: &placements,
        }
        .run(&mut measured.faces)?;
        if !measured.orientation_override.is_empty() {
            let orient_witness_slice = orientation_pass.face_slice();
            WitnessInput {
                owners: &self.owners,
                edges: &edges,
                pass: &orientation_pass,
                eval: Eval {
                    ctx,
                    index: &self.owners.index,
                    work: &orient_witness_slice,
                },
                placements: &placements,
            }
            .run(&mut measured.orientation_override)?;
        }
        if let Some(limit) = ctx.resource_refusal() {
            return Err(limit);
        }
        let rows = pass.emit_results(
            &CombinedResults {
                faces: &measured.faces,
                orientation_faces_override: &measured.orientation_override,
                edges: &edges,
                flux_bodies: &flux_bodies,
                flux_origins: &flux_origins,
                starved: &starved,
                witness_exhausted: witness_slice.exhausted(),
            },
            &mut unchecked,
            &mut findings,
        );
        Ok((findings, rows))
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

struct MeasuredFaces<'ir> {
    faces: FastMap<&'ir str, FaceResult<'ir>>,
    orientation_override: FastMap<&'ir str, FaceResult<'ir>>,
}

struct CombinedScope<'ir> {
    declared_faces: BTreeSet<&'ir str>,
    declared_edges: BTreeSet<&'ir str>,
    needed_edges: BTreeSet<&'ir str>,
}

struct CombinedPass<'a, 'ir> {
    measurer: &'a Measurer<'ir>,
    ctx: &'a DecodeContext<'a>,
    orientation_pass: &'a PassAllowance,
    declared_pass: &'a PassAllowance,
    placements: &'a FastMap<&'ir str, Outcome<Placement>>,
    declared_scope: &'a BTreeSet<&'ir str>,
}

struct CombinedResults<'a, 'ir> {
    faces: &'a FastMap<&'ir str, FaceResult<'ir>>,
    orientation_faces_override: &'a FastMap<&'ir str, FaceResult<'ir>>,
    edges: &'a FastMap<&'ir str, EdgeGeometry<'ir>>,
    flux_bodies: &'a BTreeSet<&'ir str>,
    flux_origins: &'a FastMap<&'ir str, cadmpeg_ir::math::Point3>,
    starved: &'a BTreeSet<&'ir str>,
    witness_exhausted: bool,
}

impl<'ir> CombinedPass<'_, 'ir> {
    fn collect_scope(&self) -> CombinedScope<'ir> {
        let mut declared_faces: BTreeSet<&'ir str> = BTreeSet::new();
        let mut declared_edges: BTreeSet<&'ir str> = BTreeSet::new();
        for &body_id in self.declared_scope {
            declared_faces.extend(self.measurer.owners.body_faces(body_id));
            declared_edges.extend(self.measurer.owners.body_edges(body_id));
        }
        let mut needed_edges: BTreeSet<&'ir str> = declared_edges.clone();
        for face in &self.measurer.input.ir.geometry.faces {
            let in_declared = declared_faces.contains(face.id.as_str());
            for loop_id in face.loops.stated() {
                if let Some(face_loop) = self.measurer.owners.loop_(loop_id.as_str()) {
                    for coedge in face_loop.coedges() {
                        if let Some(coedge) = self.measurer.owners.coedge(coedge.as_str()) {
                            let edge_id = coedge.edge.as_str();
                            needed_edges.insert(edge_id);
                            if in_declared {
                                declared_edges.insert(edge_id);
                            }
                        }
                    }
                }
            }
        }
        CombinedScope {
            declared_faces,
            declared_edges,
            needed_edges,
        }
    }

    /// The edges of `scope`: those of declared bodies under the declared
    /// pass, then, in edge order under the orientation pass, the other edges
    /// and the declared edges whose declared slice ran out. Each pass is
    /// charged in the order a single walk over the edges charges it.
    fn measure_edges(
        &self,
        scope: &CombinedScope<'ir>,
        starved: &mut BTreeSet<&'ir str>,
    ) -> Result<FastMap<&'ir str, EdgeGeometry<'ir>>, ResourceLimit> {
        let owners = &self.measurer.owners;
        let index = &owners.index;
        let placements = self.placements;
        let measure = |work: Work| {
            move |ctx: &DecodeContext<'_>,
                  slice: &ItemBudget<'_>,
                  &(edge_id, edge): &(&'ir str, &'ir Edge)| {
                let eval = Eval {
                    ctx,
                    index,
                    work: slice,
                };
                let placement = placement_in(placements, owners.edge_body(edge_id));
                measure_edge(&eval, owners, edge, &placement, work)
            }
        };
        let needed: Vec<(&'ir str, &'ir Edge)> = scope
            .needed_edges
            .iter()
            .filter_map(|&edge_id| owners.edge(edge_id).map(|edge| (edge_id, edge)))
            .collect();
        let declared: Vec<(&'ir str, &'ir Edge)> = needed
            .iter()
            .copied()
            .filter(|(edge_id, _)| scope.declared_edges.contains(edge_id))
            .collect();
        let rows = measured_in_order(
            self.ctx,
            self.declared_pass,
            ItemKind::Edge,
            cadmpeg_core::parallelism(),
            &declared,
            measure(Work::Row),
        )?;
        let mut edges = fast_map_with_capacity(needed.len());
        let mut ran_out: BTreeSet<&'ir str> = BTreeSet::new();
        for (&(edge_id, _), (geometry, exhausted)) in declared.iter().zip(rows) {
            if exhausted {
                ran_out.insert(edge_id);
            }
            edges.insert(edge_id, geometry);
        }
        let oriented: Vec<(&'ir str, &'ir Edge)> = needed
            .into_iter()
            .filter(|(edge_id, _)| {
                !scope.declared_edges.contains(edge_id) || ran_out.contains(edge_id)
            })
            .collect();
        let orientations = measured_in_order(
            self.ctx,
            self.orientation_pass,
            ItemKind::Edge,
            cadmpeg_core::parallelism(),
            &oriented,
            measure(Work::Orientation),
        )?;
        for (&(edge_id, _), (geometry, exhausted)) in oriented.iter().zip(orientations) {
            if exhausted {
                starved.insert(edge_id);
            }
            // A declared edge keeps its row geometry; its orientation
            // measurement only tells whether the edge is starved.
            edges.entry(edge_id).or_insert(geometry);
        }
        Ok(edges)
    }

    fn flux_origins(
        &self,
        edges: &FastMap<&'ir str, EdgeGeometry<'ir>>,
    ) -> (
        BTreeSet<&'ir str>,
        FastMap<&'ir str, cadmpeg_ir::math::Point3>,
    ) {
        let owners = &self.measurer.owners;
        let no_faces: FastMap<&'ir str, FaceResult<'ir>> = fast_map();
        let flux_bodies: BTreeSet<&'ir str> = self
            .measurer
            .input
            .ir
            .geometry
            .bodies
            .iter()
            .filter(|body| {
                let Some(regions) = owners.complete_body_shells(&body.id) else {
                    return false;
                };
                let shells: Vec<_> = regions
                    .into_iter()
                    .flatten()
                    .filter_map(|shell| owners.shell(shell.as_str()))
                    .collect();
                !shells.is_empty()
                    && shells.iter().all(|shell| {
                        !owners.stated_shell_faces(&shell.id).is_empty()
                            && closure(owners, &no_faces, edges, shell).closed()
                    })
            })
            .map(|body| body.id.as_str())
            .collect();
        let mut flux_origins = fast_map();
        for &id in flux_bodies.iter().chain(self.declared_scope.iter()) {
            flux_origins.entry(id).or_insert_with(|| {
                self.measurer
                    .flux_origin(id, edges, &placement_in(self.placements, Some(id)))
            });
        }
        (flux_bodies, flux_origins)
    }

    fn face_uses_starved(
        &self,
        face: &cadmpeg_ir::topology::Face,
        starved: &BTreeSet<&'ir str>,
    ) -> bool {
        let owners = &self.measurer.owners;
        face.loops
            .stated()
            .filter_map(|loop_id| owners.loop_(loop_id.as_str()))
            .flat_map(cadmpeg_ir::topology::Loop::coedges)
            .filter_map(|coedge| owners.coedge(coedge.as_str()))
            .any(|coedge| starved.contains(coedge.edge.as_str()))
    }

    /// The faces of the document: those of declared bodies under the
    /// declared pass, then under the orientation pass the declared faces
    /// whose declared slice ran out and the other faces. Each pass is
    /// charged in the order a single walk over the faces charges it.
    fn measure_faces(
        &self,
        scope: &CombinedScope<'ir>,
        edges: &FastMap<&'ir str, EdgeGeometry<'ir>>,
        flux_bodies: &BTreeSet<&'ir str>,
        flux_origins: &FastMap<&'ir str, cadmpeg_ir::math::Point3>,
        starved: &mut BTreeSet<&'ir str>,
    ) -> Result<MeasuredFaces<'ir>, ResourceLimit> {
        let owners = &self.measurer.owners;
        let index = &owners.index;
        let placements = self.placements;
        let fidelity = self.measurer.input.fidelity;
        let geometry = &self.measurer.input.ir.geometry;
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
        let measure = |work: Work| {
            move |ctx: &DecodeContext<'_>, slice: &ItemBudget<'_>, &face: &&'ir Face| {
                let body = owners.face_body(face);
                let eval = Eval {
                    ctx,
                    index,
                    work: slice,
                };
                let (fidelity, flux_body) = match work {
                    Work::Body => (fidelity, body),
                    _ => (None, body.filter(|body| flux_bodies.contains(body))),
                };
                let input = FaceInput {
                    work,
                    owners,
                    edges,
                    fidelity,
                    body,
                    placement: placement_in(placements, body),
                    flux_origin: flux_body.and_then(|body| flux_origins.get(body).copied()),
                };
                let needs = if work == Work::Body
                    && !reports_moments
                    && body.is_some_and(|id| flux_bodies.contains(id))
                {
                    FaceNeeds::Solid
                } else {
                    FaceNeeds::Report
                };
                input.measure_for(&eval, face, needs)
            }
        };
        let declared: Vec<&'ir Face> = faces_by_inverted_boundary(owners, &scope.declared_faces)
            .into_iter()
            .filter_map(|face_id| owners.face(face_id))
            .collect();
        let declared_weights: Vec<u64> = declared
            .iter()
            .map(|face| face_dispatch_weight(owners, face))
            .collect();
        let rows = measured_in_order_weighted(
            self.ctx,
            self.declared_pass,
            ItemKind::Face,
            cadmpeg_core::parallelism(),
            &declared,
            &declared_weights,
            measure(Work::Body),
        )?;
        let mut faces = fast_map_with_capacity(geometry.faces.len());
        let mut oriented: Vec<&'ir Face> = Vec::new();
        for (&face, (result, exhausted)) in declared.iter().zip(rows) {
            if exhausted {
                oriented.push(face);
            } else if self.face_uses_starved(face, starved) {
                starved.insert(face.id.as_str());
            }
            faces.insert(face.id.as_str(), result);
        }
        let overridden = oriented.len();
        oriented.extend(
            geometry
                .faces
                .iter()
                .filter(|face| !scope.declared_faces.contains(face.id.as_str())),
        );
        let oriented_weights: Vec<u64> = oriented
            .iter()
            .map(|face| face_dispatch_weight(owners, face))
            .collect();
        let orientations = measured_in_order_weighted(
            self.ctx,
            self.orientation_pass,
            ItemKind::Face,
            cadmpeg_core::parallelism(),
            &oriented,
            &oriented_weights,
            measure(Work::Orientation),
        )?;
        let mut orientation_override = fast_map();
        for (position, (&face, (result, exhausted))) in
            oriented.iter().zip(orientations).enumerate()
        {
            let face_id = face.id.as_str();
            if exhausted || self.face_uses_starved(face, starved) {
                starved.insert(face_id);
            }
            if position < overridden {
                orientation_override.insert(face_id, result);
            } else {
                faces.insert(face_id, result);
            }
        }
        Ok(MeasuredFaces {
            faces,
            orientation_override,
        })
    }

    fn emit_results(
        &self,
        results: &CombinedResults<'_, 'ir>,
        unchecked: &mut BTreeSet<&'ir str>,
        findings: &mut Vec<Finding>,
    ) -> Vec<BodyMeasures> {
        let CombinedResults {
            faces,
            orientation_faces_override,
            edges,
            flux_bodies,
            flux_origins,
            starved,
            witness_exhausted,
        } = *results;
        let geometry = &self.measurer.input.ir.geometry;
        for face in &geometry.faces {
            let face_id = face.id.as_str();
            if starved.contains(face_id) {
                unchecked.insert(face_id);
                continue;
            }
            let Some(result) = orientation_faces_override
                .get(face_id)
                .or_else(|| faces.get(face_id))
            else {
                continue;
            };
            findings.extend(pcurve_order_findings(result));
            if let Some(finding) = face_finding(result) {
                findings.push(finding);
            }
        }
        let bodies = BodyInput {
            owners: &self.measurer.owners,
            faces,
            edges,
            origins: flux_origins,
            placements: self.placements,
            density: self.measurer.options.density,
        };
        let mut unchecked_bodies = 0_usize;
        for body in &geometry.bodies {
            let id = body.id.as_str();
            let starved_member = witness_exhausted
                || self
                    .measurer
                    .owners
                    .body_faces(id)
                    .any(|face| starved.contains(face))
                || self
                    .measurer
                    .owners
                    .body_edges(id)
                    .any(|edge| starved.contains(edge));
            if !flux_bodies.contains(id) {
                continue;
            }
            if starved_member {
                unchecked_bodies += 1;
                continue;
            }
            if let Some(conflict) = bodies.volume_conflict(body) {
                findings.push(warning(
                    (
                        Check::Orientation,
                        cadmpeg_ir::rule_name!("measure/findings.body-volume-readings-conflict"),
                    ),
                    body.id.as_str(),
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
        geometry
            .bodies
            .iter()
            .filter(|body| self.declared_scope.contains(body.id.as_str()))
            .map(|body| bodies.row(body))
            .collect()
    }
}

impl<'ir> Measurer<'ir> {
    /// Whether a loop of `face` uses an edge in `starved`.
    fn uses_starved_edge(&self, face: &Face, starved: &BTreeSet<&str>) -> bool {
        face.loops
            .stated()
            .filter_map(|loop_id| self.owners.loop_(loop_id.as_str()))
            .flat_map(cadmpeg_ir::topology::Loop::coedges)
            .filter_map(|coedge| self.owners.coedge(coedge.as_str()))
            .any(|coedge| starved.contains(coedge.edge.as_str()))
    }

    /// The findings under `pass`. A face or edge whose slice refused a
    /// charge is starved: no finding names it or the body that owns it, and
    /// the info finding counts the faces and bodies left unchecked.
    fn findings_under(
        &self,
        ctx: &DecodeContext<'_>,
        pass: &PassAllowance,
    ) -> Result<Vec<Finding>, ResourceLimit> {
        let geometry = &self.input.ir.geometry;
        let (mut findings, mut unchecked) = self.ring_findings(pass);
        let mut starved: BTreeSet<&'ir str> = BTreeSet::new();

        let placements = self.body_placements()?;

        let mut needed_edges: BTreeSet<&'ir str> = BTreeSet::new();
        for face in &geometry.faces {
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
        let owners = &self.owners;
        let index = &self.owners.index;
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
                let placement = placement_in(&placements, owners.edge_body(edge_id));
                measure_edge(&eval, owners, edge, &placement, Work::Orientation)
            },
        )?;
        let mut edges: FastMap<&'ir str, EdgeGeometry<'ir>> =
            fast_map_with_capacity(needed_edges.len());
        for (&(edge_id, _), (geometry, exhausted)) in needed_edges.iter().zip(measured_edges) {
            if exhausted {
                starved.insert(edge_id);
            }
            edges.insert(edge_id, geometry);
        }

        let no_faces: FastMap<&'ir str, FaceResult<'ir>> = fast_map();
        let flux_bodies: BTreeSet<&'ir str> = geometry
            .bodies
            .iter()
            .filter(|body| {
                let Some(regions) = self.owners.complete_body_shells(&body.id) else {
                    return false;
                };
                let shells: Vec<_> = regions
                    .into_iter()
                    .flatten()
                    .filter_map(|shell| self.owners.shell(shell.as_str()))
                    .collect();
                !shells.is_empty()
                    && shells.iter().all(|shell| {
                        !self.owners.stated_shell_faces(&shell.id).is_empty()
                            && closure(&self.owners, &no_faces, &edges, shell).closed()
                    })
            })
            .map(|body| body.id.as_str())
            .collect();
        let mut flux_origins: FastMap<&'ir str, cadmpeg_ir::math::Point3> =
            fast_map_with_capacity(flux_bodies.len());
        for id in &flux_bodies {
            flux_origins.insert(
                *id,
                self.flux_origin(id, &edges, &placement_in(&placements, Some(id))),
            );
        }

        let (edge_map, placement_map, origin_map) = (&edges, &placements, &flux_origins);
        let measure = |needs| {
            move |ctx: &DecodeContext<'_>, slice: &ItemBudget<'_>, face: &'ir Face| {
                let body = owners.face_body(face);
                let eval = Eval {
                    ctx,
                    index,
                    work: slice,
                };
                let input = FaceInput {
                    work: Work::Orientation,
                    owners,
                    edges: edge_map,
                    fidelity: None,
                    body,
                    placement: placement_in(placement_map, body),
                    flux_origin: body.and_then(|body| origin_map.get(body).copied()),
                };
                input.measure_for(&eval, face, needs)
            }
        };
        let face_weights: Vec<u64> = geometry
            .faces
            .iter()
            .map(|face| face_dispatch_weight(owners, face))
            .collect();
        let measured_faces = measured_in_order_weighted(
            ctx,
            pass,
            ItemKind::Face,
            cadmpeg_core::parallelism(),
            &geometry.faces,
            &face_weights,
            measure(FaceNeeds::Orientation),
        )?;
        let mut faces: FastMap<&'ir str, FaceResult<'ir>> =
            fast_map_with_capacity(geometry.faces.len());
        for (face, (result, exhausted)) in geometry.faces.iter().zip(measured_faces) {
            if exhausted || self.uses_starved_edge(face, &starved) {
                starved.insert(face.id.as_str());
            }
            faces.insert(face.id.as_str(), result);
        }
        // A shell-sign witness bounds its uncertainty with every member's
        // area. A closure warning prints the adaptive error. Only these
        // bodies need those readings, and their work draws on the same pass.
        let provisional = BodyInput {
            owners,
            faces: &faces,
            edges: &edges,
            origins: &flux_origins,
            placements: &placements,
            density: None,
        };
        let mut detailed: BTreeMap<&'ir str, FaceNeeds> = BTreeMap::new();
        for &id in &flux_bodies {
            if !owners.body_faces(id).any(|face| starved.contains(face))
                && !owners.body_edges(id).any(|edge| starved.contains(edge))
                && owners
                    .body(id)
                    .and_then(|body| provisional.volume_conflict(body))
                    .is_some_and(|c| {
                        c.reason == crate::reason::UnavailableReason::VolumeClosureFlux
                    })
            {
                for face in owners.body_faces(id) {
                    detailed.entry(face).or_insert(FaceNeeds::ClosureFlux);
                }
                continue;
            }
            let mut shells = BTreeSet::new();
            for face in owners.body_faces(id) {
                if faces
                    .get(face)
                    .is_some_and(|r| r.verdict == Verdict::Unconfirmed)
                {
                    if let Some(face) = owners.face(face) {
                        shells.insert(&face.shell);
                    }
                }
            }
            for shell in shells {
                let members = owners.stated_shell_faces(shell);
                if members.iter().all(|face| {
                    faces.get(face.id.as_str()).is_some_and(|result| {
                        matches!(result.flux, Some(Ok(_)))
                            && match result.verdict {
                                Verdict::Unconfirmed | Verdict::Confirmed => true,
                                Verdict::Settled => {
                                    result.row.orientation.consistent == Some(true)
                                        || result.row.measures.region
                                            == Some(RegionRule::WholeSurface)
                                }
                                Verdict::Conflict | Verdict::Contradicted => false,
                            }
                    })
                }) {
                    // A witness can establish the last orientation and make
                    // the body's closure error observable for the first time.
                    for face in owners.body_faces(id) {
                        detailed.insert(face, FaceNeeds::Report);
                    }
                    break;
                }
            }
        }
        let detailed: Vec<(&'ir Face, FaceNeeds)> = detailed
            .into_iter()
            .filter(|(face, _)| !starved.contains(face))
            .filter_map(|(face, needs)| owners.face(face).map(|f| (f, needs)))
            .collect();
        let detailed_weights: Vec<u64> = detailed
            .iter()
            .map(|&(face, _)| face_dispatch_weight(owners, face))
            .collect();
        let readings = measured_in_order_weighted(
            ctx,
            pass,
            ItemKind::Face,
            cadmpeg_core::parallelism(),
            &detailed,
            &detailed_weights,
            |ctx, slice, &(face, needs)| measure(needs)(ctx, slice, face),
        )?;
        for ((face, _), (result, exhausted)) in detailed.into_iter().zip(readings) {
            if exhausted {
                // The face check finished. Only the shell witness and body
                // check lack a reading, so keep the original face findings.
                if let Some(original) = faces.get_mut(face.id.as_str()) {
                    original.flux = None;
                }
                if let Some(body) = owners.face_body(face) {
                    starved.insert(body);
                }
            } else {
                faces.insert(face.id.as_str(), result);
            }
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
            placements: &placements,
        }
        .run(&mut faces)?;
        if let Some(limit) = ctx.resource_refusal() {
            return Err(limit);
        }

        for face in &geometry.faces {
            if starved.contains(face.id.as_str()) {
                unchecked.insert(face.id.as_str());
                continue;
            }
            let Some(result) = faces.get(face.id.as_str()) else {
                continue;
            };
            findings.extend(pcurve_order_findings(result));
            if let Some(finding) = face_finding(result) {
                findings.push(finding);
            }
        }
        let bodies = BodyInput {
            owners: &self.owners,
            faces: &faces,
            edges: &edges,
            origins: &flux_origins,
            placements: &placements,
            density: None,
        };
        let mut unchecked_bodies = 0_usize;
        for body in &geometry.bodies {
            let id = body.id.as_str();
            let starved_member = witness_slice.exhausted()
                || starved.contains(id)
                || self
                    .owners
                    .body_faces(id)
                    .any(|face| starved.contains(face))
                || self
                    .owners
                    .body_edges(id)
                    .any(|edge| starved.contains(edge));
            if !flux_bodies.contains(id) {
                continue;
            }
            if starved_member {
                unchecked_bodies += 1;
                continue;
            }
            if let Some(conflict) = bodies.volume_conflict(body) {
                findings.push(warning(
                    (
                        Check::Orientation,
                        cadmpeg_ir::rule_name!("measure/findings.body-volume-readings-conflict"),
                    ),
                    body.id.as_str(),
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
        Ok(findings)
    }

    /// One finding per face ring whose listed coedges are not a closed
    /// traversal by vertex identity, and the faces with a ring left
    /// unchecked when the face's slice ran out.
    fn ring_findings(&self, pass: &PassAllowance) -> (Vec<Finding>, BTreeSet<&'ir str>) {
        let mut findings = Vec::new();
        let mut unchecked = BTreeSet::new();
        for face in &self.input.ir.geometry.faces {
            let slice = pass.face_slice();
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
                    unchecked.insert(face.id.as_str());
                    break;
                };
                let (result, work) = traverse_counted(&ends, steps);
                if slice.charge(work).is_err() {
                    unchecked.insert(face.id.as_str());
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
                    Err(TraversalError::Failed) => {
                        "the ring's coedges form no closed traversal by vertex identity"
                    }
                    Err(TraversalError::Ambiguous) => {
                        "the ring's coedges are not listed in traversal order and form several \
                         closed traversals"
                    }
                    Err(TraversalError::Exhausted) => {
                        unchecked.insert(face.id.as_str());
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
        }
        (findings, unchecked)
    }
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
    use crate::session::{MeasureInput, MeasureOptions, Measurer};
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
        let cube = defective_cube();
        let ctx = service_context();
        let input = MeasureInput {
            ir: &cube,
            fidelity: None,
            geometry_transferred: true,
        };
        Measurer::new(input, MeasureOptions::default())
            .findings_under(&ctx, &PassAllowance::new(allowance))
            .expect("findings")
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
    fn a_v_periodic_ring_needs_only_resolution_to_report_pcurve_order() {
        use crate::boundary::FaceFrame;
        use crate::canonical::Carrier;

        for implicit_outer in [false, true] {
            let ir = periodic_square(implicit_outer);
            let ctx = service_context();
            let input = MeasureInput {
                ir: &ir,
                fidelity: None,
                geometry_transferred: true,
            };
            let measurer = Measurer::new(input, MeasureOptions::default());
            let owners = &measurer.owners;
            let face = &ir.geometry.faces[0];
            let body = Placement::identity();
            let surface = owners.surface(face.surface.as_str()).unwrap();
            let carrier = Carrier::resolve_in(owners, surface, body).unwrap();
            assert_eq!(carrier.implicit_outer, implicit_outer);
            let pass = PassAllowance::new(1 << 26);
            let mut edges = fast_map();
            for edge in &ir.geometry.edges {
                let slice = pass.edge_slice();
                let eval = Eval {
                    ctx: &ctx,
                    index: &owners.index,
                    work: &slice,
                };
                let geometry =
                    measure_edge(&eval, owners, edge, &Ok(body), Work::Orientation).unwrap();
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
                measurer.findings_under(&ctx, &pass).unwrap()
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
    }

    #[test]
    fn a_v_periodic_ring_keeps_its_winding_but_has_no_region() {
        use crate::reason::UnavailableReason;
        use crate::report::{NormalReading, Winding};
        use crate::value::Quantity;

        let selection = crate::Selection {
            all_faces: true,
            ..Default::default()
        };
        for implicit_outer in [false, true] {
            let ir = periodic_square(implicit_outer);
            let report = crate::test_support::builders::measure(&ir, &selection);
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
        let measurer = Measurer::new(input, MeasureOptions::default());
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
    fn weighted_face_dispatch_matches_serial_and_budget_cutoff() {
        use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
        use cadmpeg_ir::geometry::{ProceduralSurface, SurfaceGeometry};
        use cadmpeg_ir::ids::ProceduralSurfaceId;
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
        for idx in 0..16 {
            let p = builder.plane(
                [f64::from(idx) * 10.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
            );
            builder.face(&p, Sense::Forward, &[], false);
        }
        let nurbs = builder.nurbs(
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            (3, vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]),
            &nurbs_rows,
        );
        builder.face(&nurbs, Sense::Forward, &[], false);
        let proc_surf = builder.plane([0.0, 10.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        builder.face(&proc_surf, Sense::Forward, &[], false);
        let canal_surf = builder.plane([0.0, 20.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        builder.face(&canal_surf, Sense::Forward, &[], false);
        let mut ir = builder.finish(BodyKind::Sheet);

        // Mark the last two surfaces as procedural offset and circular blend (no native).
        let proc_id = ProceduralSurfaceId::mint("test:weight:procedural#offset").unwrap();
        let proc_target = ir.geometry.surfaces[0].id.clone();
        let offset_def: ProceduralSurfaceDefinition =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "kind": "offset",
                "support": proc_target.as_str(),
                "distance": 1.0,
            }))
            .unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            proc_id.clone(),
            offset_def,
            None,
        ));
        let proc_surf_idx = ir.geometry.surfaces.len() - 2;
        ir.geometry.surfaces[proc_surf_idx].geometry = SurfaceGeometry::Procedural {
            construction: proc_id,
            cache: None,
        };

        let blend_id = ProceduralSurfaceId::mint("test:weight:procedural#blend").unwrap();
        let spine_id = cadmpeg_ir::ids::CurveId::mint("test:weight:curve#spine").unwrap();
        let blend_def: ProceduralSurfaceDefinition =
            cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
                "kind": "blend",
                "supports": [
                    {"surface": proc_target.as_str(), "reversed": false},
                    {"surface": ir.geometry.surfaces[1].id.as_str(), "reversed": false},
                ],
                "spine": spine_id.as_str(),
                "radius": {"kind": "constant", "signed_radius": 1.0},
                "cross_section": "circular",
            }))
            .unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            blend_id.clone(),
            blend_def,
            None,
        ));
        let canal_surf_idx = ir.geometry.surfaces.len() - 1;
        ir.geometry.surfaces[canal_surf_idx].geometry = SurfaceGeometry::Procedural {
            construction: blend_id,
            cache: None,
        };

        let owners = crate::owners::Owners::new(&ir);
        let faces = &ir.geometry.faces;
        let weights: Vec<u64> = faces
            .iter()
            .map(|face| super::face_dispatch_weight(&owners, face))
            .collect();
        let w_analytic = weights[0];
        let w_nurbs = weights[16];
        let w_proc = weights[17];
        let w_canal = weights[18];
        assert!(w_canal > w_proc && w_proc > w_nurbs && w_nurbs > w_analytic);

        let ctx = service_context();
        let items: Vec<usize> = (0..faces.len()).collect();
        let item_weights: Vec<u64> = items.iter().map(|&i| weights[i]).collect();
        // Verify heaviest-first dispatch while preserving exact input commit order & cutoff.
        for (allowance, expect_exhausted) in [(1_usize << 28, false), (300_usize, true)] {
            let pass_serial = PassAllowance::with_limits(allowance, 100, 100);
            let pass_par = PassAllowance::with_limits(allowance, 100, 100);
            let measure_fn =
                |_ctx: &super::DecodeContext<'_>, slice: &ItemBudget<'_>, &idx: &usize| {
                    let cost = match idx {
                        18 => 50,
                        17 => 40,
                        16 => 30,
                        _ => 20,
                    };
                    let charged = slice.charge(cost).is_ok();
                    Ok((idx, cost, charged, slice.remaining()))
                };
            let serial = super::super::cut::measured_until_weighted(
                &ctx,
                &pass_serial,
                ItemKind::Face,
                super::super::cut::Dispatch::Weighted {
                    workers: 1,
                    weights: &item_weights,
                },
                &items,
                measure_fn,
                super::super::cut::Every,
            )
            .unwrap();
            let first_started = AtomicUsize::new(usize::MAX);
            let parallel = super::super::cut::measured_until_weighted(
                &ctx,
                &pass_par,
                ItemKind::Face,
                super::super::cut::Dispatch::Weighted {
                    workers: 8,
                    weights: &item_weights,
                },
                &items,
                |ctx, slice, idx| {
                    first_started.fetch_min(*idx, Ordering::Relaxed);
                    measure_fn(ctx, slice, idx)
                },
                super::super::cut::Every,
            )
            .unwrap();
            assert_eq!(parallel, serial);
            assert_eq!(pass_par.used(), pass_serial.used());
            assert_eq!(
                serial.iter().any(|&(_, exhausted)| exhausted),
                expect_exhausted
            );
        }

        // Also verify full findings() runs cleanly with zero unexpected findings.
        let found = crate::session::findings(&ctx, &ir, MeasureOptions::default()).unwrap();
        ctx.finish_session().expect("session stays unrefused");
        assert!(checks(&found).is_empty());
    }
}
