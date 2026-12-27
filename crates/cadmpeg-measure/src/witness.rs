// SPDX-License-Identifier: Apache-2.0
//! Witnesses of faces whose region rests on their declared orientation.
//!
//! A face is established when its loops and its sense agree, or when a
//! witness confirms its declared reading. Witnesses run over each shell
//! breadth first from its established faces.
//!
//! - Tangent edge: a non-seam edge used by exactly two coedges with
//!   opposite senses, one in the unconfirmed face and one in an established
//!   face, where the two oriented normals are parallel within
//!   `TANGENT_WITNESS_ANGLE` at both vertices and at the midpoint. The edge
//!   votes `agree` when the normals point the same way at every point and
//!   `disagree` when they point opposite ways at every point. A face with
//!   votes that all agree is confirmed; a face with a disagreeing vote is
//!   contradicted. A tangent edge is taken as a smooth continuation of the
//!   two faces.
//! - Shell sign: in a closed shell whose faces are all established except
//!   one unconfirmed face, the shell volume must be positive for an outer
//!   shell and negative for a void. When exactly one reading of that face
//!   gives the required sign beyond the volume error, it is the face's
//!   reading.
//! - Shared sphere: unconfirmed faces of one sphere linked by edges with
//!   opposite senses and agreeing normals lie on opposite sides of each edge,
//!   so their readings flip together. Regions of one sphere have disjoint
//!   interiors: the declared readings need a total area of at most the
//!   sphere's, and the `k` complements need at least `k - 1` spheres' area.
//!   When exactly one holds beyond the errors, it is every linked face's
//!   reading.

use crate::{fast_map, FastMap};
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{Coedge, Face};

use crate::body::closure;
use crate::boundary::EdgeGeometry;
use crate::boundary::FaceFrame;
use crate::budget::PassAllowance;
use crate::canonical::placement::Placement;
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::face::{FaceResult, Verdict};
use crate::failure::{settle, Measure, Outcome};
use crate::owners::Owners;
use crate::report::{NormalReading, RegionRule, Witness, WitnessKind};
use crate::tolerance::TANGENT_WITNESS_ANGLE;
use crate::MIN_PARALLEL_ITEMS;

pub(crate) struct WitnessInput<'a, 'ir> {
    pub(crate) owners: &'a Owners<'a, 'ir>,
    pub(crate) edges: &'a FastMap<&'ir str, EdgeGeometry<'ir>>,
    pub(crate) pass: &'a PassAllowance,
    pub(crate) eval: Eval<'a, 'ir>,
    pub(crate) placements: &'a FastMap<&'ir str, Outcome<Placement>>,
}

fn sign(reading: NormalReading) -> f64 {
    match reading {
        NormalReading::Reversed => -1.0,
        _ => 1.0,
    }
}

pub(crate) fn established(result: &FaceResult<'_>) -> bool {
    match result.verdict {
        Verdict::Confirmed => true,
        Verdict::Settled => {
            result.row.orientation.consistent == Some(true)
                || result.row.measures.region == Some(RegionRule::WholeSurface)
        }
        Verdict::Conflict | Verdict::Unconfirmed | Verdict::Contradicted => false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vote {
    Agree,
    Disagree,
}

type Votes<'ir> = FastMap<VoteKey<'ir>, KnownVote>;

struct KnownVote {
    vote: Option<Vote>,
    due: usize,
}

type VoteKey<'ir> = (&'ir str, &'ir str, &'ir str);

type Side<'ir> = (Chart<'ir>, f64, f64);

fn normal(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    point: Point3,
    alpha: f64,
    orientation: f64,
) -> Measure<Option<Vector3>> {
    if chart.singular_at(point, alpha) {
        return Ok(None);
    }
    let Some(([u, v], partials)) = chart.invert_with_partials(eval, point, None, alpha)? else {
        return Ok(None);
    };
    let partials = match partials {
        Some(partials) => partials,
        None => chart.partials(eval, u, v)?,
    };
    let normal = partials.du.cross(partials.dv);
    let length = normal.norm();
    if length == 0.0 {
        return Ok(None);
    }
    Ok(Some(normal.scale(orientation / length)))
}

impl<'ir> WitnessInput<'_, 'ir> {
    pub(crate) fn run(
        &self,
        faces: &mut FastMap<&'ir str, FaceResult<'ir>>,
    ) -> Result<(), ResourceLimit> {
        let mut votes: Votes<'ir> = fast_map();
        loop {
            let mut pending: Vec<&'ir str> = faces
                .iter()
                .filter(|(_, result)| result.verdict == Verdict::Unconfirmed)
                .map(|(id, _)| *id)
                .collect();
            pending.sort_unstable();
            self.prefill_tangent_votes(faces, &pending, &mut votes);
            let mut changed = false;
            for face in pending {
                if let Some((verdict, witness)) = self.tangent(faces, face, &mut votes)? {
                    if let Some(result) = faces.get_mut(face) {
                        result.settle_reading(verdict, Some(witness));
                        changed = true;
                    }
                }
            }
            if !changed && !self.shared_spheres(faces, &mut votes)? {
                break;
            }
        }
        self.shell_signs(faces);
        Ok(())
    }

    fn prefill_tangent_votes(
        &self,
        faces: &FastMap<&'ir str, FaceResult<'ir>>,
        pending: &[&'ir str],
        votes: &mut Votes<'ir>,
    ) {
        if self.pass.remaining() < self.pass.face_limit() {
            return;
        }
        let mut asked = BTreeSet::new();
        let jobs: Vec<_> = pending
            .iter()
            .flat_map(|face_id| self.asked_votes(faces, face_id))
            .filter(|(key, _, _)| !votes.contains_key(key) && asked.insert(*key))
            .collect();
        if jobs.len() < MIN_PARALLEL_ITEMS {
            return;
        }
        let index = self.eval.index;
        let (face_limit, edge_limit) = (self.pass.face_limit(), self.pass.edge_limit());
        let workers = cadmpeg_core::parallelism();
        let computed = self
            .eval
            .ctx
            .fork_prefix(workers, &jobs, |ctx, (key, edge, sides)| {
                let pass = PassAllowance::with_limits(face_limit, face_limit, edge_limit);
                let slice = pass.face_slice();
                let eval = Eval {
                    ctx,
                    index,
                    work: &slice,
                };
                let vote = settle(edge_vote(&eval, edge, sides));
                Some(
                    vote.ok()
                        .filter(|_| slice.refused_nothing(ctx))
                        .map(|vote| {
                            let known = KnownVote {
                                vote: vote.unwrap_or_default(),
                                due: slice.slice().consumed(),
                            };
                            (*key, known)
                        }),
                )
            });
        votes.extend(computed.into_iter().flatten());
    }

    fn asked_votes<'s>(
        &'s self,
        faces: &FastMap<&'ir str, FaceResult<'ir>>,
        face_id: &'ir str,
    ) -> Vec<(VoteKey<'ir>, &'s EdgeGeometry<'ir>, [Side<'ir>; 2])> {
        let (Some(face), Some(result)) = (self.owners.face(face_id), faces.get(face_id)) else {
            return Vec::new();
        };
        let (Some(chart), Some(boundary)) = (&result.chart, face.loops.boundary()) else {
            return Vec::new();
        };
        let mut asked = Vec::new();
        for loop_id in boundary {
            let Some(face_loop) = self.owners.loop_(loop_id.as_str()) else {
                continue;
            };
            for coedge_id in face_loop.coedges() {
                let Some(coedge) = self.owners.coedge(coedge_id.as_str()) else {
                    continue;
                };
                let Some(other_face) = self.opposite_face(face_id, face, coedge) else {
                    continue;
                };
                let Some(neighbour) = faces.get(other_face).filter(|face| established(face)) else {
                    continue;
                };
                let (Some(neighbour_chart), Some(edge)) =
                    (&neighbour.chart, self.edges.get(coedge.edge.as_str()))
                else {
                    continue;
                };
                let sides = [
                    (
                        chart.clone(),
                        result.alpha,
                        sign(result.row.orientation.declared_normal),
                    ),
                    (
                        neighbour_chart.clone(),
                        neighbour.alpha,
                        sign(neighbour.row.orientation.declared_normal),
                    ),
                ];
                asked.push(((coedge.edge.as_str(), face_id, other_face), edge, sides));
            }
        }
        asked
    }

    fn tangent(
        &self,
        faces: &FastMap<&'ir str, FaceResult<'ir>>,
        face_id: &'ir str,
        votes: &mut Votes<'ir>,
    ) -> Result<Option<(Verdict, Witness)>, ResourceLimit> {
        let mut cast: Vec<(&'ir str, Vote)> = Vec::new();
        for (key, edge, sides) in self.asked_votes(faces, face_id) {
            if let Some(vote) = self.vote_of(votes, key, edge, &sides)? {
                cast.push((key.0, vote));
            }
        }
        if let Some((edge, _)) = cast.iter().find(|(_, vote)| *vote == Vote::Disagree) {
            return Ok(Some((
                Verdict::Contradicted,
                Witness {
                    kind: WitnessKind::TangentEdge,
                    entity: (*edge).to_owned(),
                    agrees: false,
                },
            )));
        }
        Ok(cast.first().map(|(edge, _)| {
            (
                Verdict::Confirmed,
                Witness {
                    kind: WitnessKind::TangentEdge,
                    entity: (*edge).to_owned(),
                    agrees: true,
                },
            )
        }))
    }

    fn shared_spheres(
        &self,
        faces: &mut FastMap<&'ir str, FaceResult<'ir>>,
        votes: &mut Votes<'ir>,
    ) -> Result<bool, ResourceLimit> {
        let mut groups: BTreeMap<&'ir str, &'ir str> = faces
            .iter()
            .filter(|(_, result)| {
                result.verdict == Verdict::Unconfirmed
                    && matches!(result.chart, Some(Chart::Sphere(_)))
            })
            .map(|(id, _)| (*id, *id))
            .collect();
        let mut witnesses: BTreeMap<&'ir str, &'ir str> = BTreeMap::new();
        let members: Vec<&'ir str> = groups.keys().copied().collect();
        for face_id in members {
            let Some(face) = self.owners.face(face_id) else {
                continue;
            };
            let Some(boundary) = face.loops.boundary() else {
                continue;
            };
            for loop_id in boundary {
                let Some(face_loop) = self.owners.loop_(loop_id.as_str()) else {
                    continue;
                };
                for coedge_id in face_loop.coedges() {
                    let Some(coedge) = self.owners.coedge(coedge_id.as_str()) else {
                        continue;
                    };
                    let Some(other_face) = self.opposite_face(face_id, face, coedge) else {
                        continue;
                    };
                    let (Some(first), Some(second)) = (faces.get(face_id), faces.get(other_face))
                    else {
                        continue;
                    };
                    let key = (coedge.edge.as_str(), face_id, other_face);
                    if !groups.contains_key(other_face)
                        || !same_sphere(first, second)
                        || self.linked_vote(votes, key, first, second)? != Some(Vote::Agree)
                    {
                        continue;
                    }
                    let keep = group_of(&groups, face_id);
                    let merged = group_of(&groups, other_face);
                    groups.insert(merged, keep);
                    witnesses.insert(face_id, coedge.edge.as_str());
                    witnesses.insert(other_face, coedge.edge.as_str());
                }
            }
        }
        let mut components: BTreeMap<&'ir str, Vec<&'ir str>> = BTreeMap::new();
        for face in groups.keys() {
            components
                .entry(group_of(&groups, face))
                .or_default()
                .push(face);
        }
        let mut settled = false;
        for members in components.into_values().filter(|group| group.len() > 1) {
            let Some(verdict) = shared_sphere_verdict(faces, &members) else {
                continue;
            };
            for face in members {
                let Some(edge) = witnesses.get(face) else {
                    continue;
                };
                if let Some(result) = faces.get_mut(face) {
                    result.settle_reading(
                        verdict,
                        Some(Witness {
                            kind: WitnessKind::SharedSphere,
                            entity: (*edge).to_owned(),
                            agrees: verdict == Verdict::Confirmed,
                        }),
                    );
                    settled = true;
                }
            }
        }
        Ok(settled)
    }

    fn opposite_face(
        &self,
        face_id: &str,
        face: &'ir Face,
        coedge: &'ir Coedge,
    ) -> Option<&'ir str> {
        if FaceFrame::is_seam(self.owners, face, coedge) {
            return None;
        }
        let [first, second] = self.owners.edge_coedges(coedge.edge.as_str()) else {
            return None;
        };
        let other = if first.id == coedge.id { second } else { first };
        let other_face = (other.sense != coedge.sense)
            .then(|| self.owners.coedge_face(other))
            .flatten()?;
        (other_face != face_id).then_some(other_face)
    }

    fn linked_vote(
        &self,
        votes: &mut Votes<'ir>,
        key: VoteKey<'ir>,
        first: &FaceResult<'ir>,
        second: &FaceResult<'ir>,
    ) -> Result<Option<Vote>, ResourceLimit> {
        let (Some(chart), Some(other), Some(edge)) = (
            first.chart.clone(),
            second.chart.clone(),
            self.edges.get(key.0),
        ) else {
            return Ok(None);
        };
        let sides = [
            (
                chart,
                first.alpha,
                sign(first.row.orientation.declared_normal),
            ),
            (
                other,
                second.alpha,
                sign(second.row.orientation.declared_normal),
            ),
        ];
        self.vote_of(votes, key, edge, &sides)
    }

    fn vote_of(
        &self,
        votes: &mut Votes<'ir>,
        key: VoteKey<'ir>,
        edge: &EdgeGeometry<'_>,
        sides: &[Side<'_>; 2],
    ) -> Result<Option<Vote>, ResourceLimit> {
        if let Some(known) = votes.get_mut(&key) {
            if known.due <= self.pass.remaining() && self.pass.charge_committed(known.due) {
                known.due = 0;
            }
            if known.due == 0 {
                return Ok(known.vote);
            }
        }
        let slice = self.pass.face_slice();
        let eval = Eval {
            work: &slice,
            ..self.eval
        };
        let vote = settle(edge_vote(&eval, edge, sides))?.unwrap_or_default();
        if slice.refused_nothing(eval.ctx) {
            votes.insert(key, KnownVote { vote, due: 0 });
        }
        Ok(vote)
    }

    fn shell_signs(&self, faces: &mut FastMap<&'ir str, FaceResult<'ir>>) {
        let mut shells: BTreeSet<&'ir str> = BTreeSet::new();
        for (id, result) in faces.iter() {
            if result.verdict == Verdict::Unconfirmed {
                if let Some(face) = self.owners.face(id) {
                    shells.insert(face.shell.as_str());
                }
            }
        }
        let mut bodies = BTreeMap::new();
        for shell_id in shells {
            let Some(shell) = self.owners.shell(shell_id) else {
                continue;
            };
            let Some(body) = self.owners.body_owners.of_shell(&shell.id) else {
                continue;
            };
            let roles = bodies.entry(body.as_str()).or_insert_with(|| {
                let mut roles = BTreeMap::new();
                for group in self.owners.complete_body_shells(body).unwrap_or_default() {
                    for (i, id) in group.iter().enumerate() {
                        roles.entry(id.as_str()).or_insert(i == 0);
                    }
                }
                roles
            });
            let Some(&outer) = roles.get(shell_id) else {
                continue;
            };
            if let Some((face, verdict)) = self.shell_sign(faces, shell, body.as_str(), outer) {
                if let Some(result) = faces.get_mut(face) {
                    result.settle_reading(
                        verdict,
                        Some(Witness {
                            kind: WitnessKind::ShellSign,
                            entity: shell_id.to_owned(),
                            agrees: verdict == Verdict::Confirmed,
                        }),
                    );
                }
            }
        }
    }

    fn shell_sign(
        &self,
        faces: &FastMap<&'ir str, FaceResult<'ir>>,
        shell: &'ir cadmpeg_ir::topology::Shell,
        body: &str,
        outer: bool,
    ) -> Option<(&'ir str, Verdict)> {
        let shell_faces = self.owners.stated_shell_faces(&shell.id);
        if shell_faces.is_empty() || !closure(self.owners, faces, self.edges, shell).closed() {
            return None;
        }
        let handedness = match self.placements.get(body) {
            Some(Ok(placement)) if placement.reflection => -1.0,
            _ => 1.0,
        };
        let mut unconfirmed = None;
        let mut fixed = 0.0;
        let mut error = 0.0;
        for face in shell_faces {
            let (id, result) = faces.get_key_value(face.id.as_str())?;
            let Some(Ok(flux)) = &result.flux else {
                return None;
            };
            let sigma = handedness * sign(result.row.orientation.declared_normal);
            let area = result.row.measures.area.measured()?.value().value.get();
            error += flux.declared.volume_error() + area * result.tau_b;
            if result.verdict == Verdict::Unconfirmed {
                if unconfirmed.is_some() {
                    return None;
                }
                unconfirmed = Some((*id, sigma, *flux));
            } else if established(result) {
                fixed += sigma * flux.declared.volume();
            } else {
                return None;
            }
        }
        let (face, sigma, flux) = unconfirmed?;
        let complement = flux.complement?;
        error += complement.volume_error();
        let required = if outer { 1.0 } else { -1.0 };
        let declared = required * (fixed + sigma * flux.declared.volume()) > error;
        let opposite = required * (fixed - sigma * complement.volume()) > error;
        match (declared, opposite) {
            (true, false) => Some((face, Verdict::Confirmed)),
            (false, true) => Some((face, Verdict::Contradicted)),
            _ => None,
        }
    }
}

fn group_of<'ir>(groups: &BTreeMap<&'ir str, &'ir str>, face: &'ir str) -> &'ir str {
    let mut current = face;
    while let Some(parent) = groups.get(current).filter(|parent| **parent != current) {
        current = parent;
    }
    current
}

fn same_sphere(first: &FaceResult<'_>, second: &FaceResult<'_>) -> bool {
    let (Some(Chart::Sphere(a)), Some(Chart::Sphere(b))) = (&first.chart, &second.chart) else {
        return false;
    };
    let allowance = first.alpha.max(second.alpha);
    a.center.distance(b.center) <= allowance && (a.radius.abs() - b.radius.abs()).abs() <= allowance
}

fn shared_sphere_verdict(
    faces: &FastMap<&str, FaceResult<'_>>,
    members: &[&str],
) -> Option<Verdict> {
    let mut total = 0.0;
    let mut error = 0.0;
    let mut sphere = None;
    let mut alpha = 0.0_f64;
    for member in members {
        let result = faces.get(member)?;
        let area = result.row.measures.area.measured()?;
        total += area.value().value.get();
        error += area.numeric_error().get() + area.model_uncertainty().get();
        alpha = alpha.max(result.alpha);
        sphere = result.chart.as_ref();
    }
    let Some(Chart::Sphere(chart)) = sphere else {
        return None;
    };
    let whole = sphere?.closed_area()?;
    let count = f64_from_index(members.len())?;
    error += count * 2.0 * std::f64::consts::TAU * chart.radius.abs() * alpha;
    let declared = total + error < whole;
    let complement = total - error > (count - 1.0) * whole;
    match (declared, complement) {
        (true, false) => Some(Verdict::Confirmed),
        (false, true) => Some(Verdict::Contradicted),
        _ => None,
    }
}

fn edge_vote(
    eval: &Eval<'_, '_>,
    edge: &EdgeGeometry<'_>,
    sides: &[Side<'_>; 2],
) -> Measure<Option<Vote>> {
    let (Ok(curve), Ok([t0, t1])) = (&edge.curve, &edge.interval) else {
        return Ok(None);
    };
    let tolerance = TANGENT_WITNESS_ANGLE.sin();
    let mut signs = Vec::new();
    for (position, t) in [t0.midpoint(*t1), *t0, *t1].into_iter().enumerate() {
        let point = curve.point(eval, t)?;
        let [(chart, alpha, orientation), (other, other_alpha, other_orientation)] = sides;
        let (Some(n), Some(m)) = (
            normal(eval, chart, point, *alpha, *orientation)?,
            normal(eval, other, point, *other_alpha, *other_orientation)?,
        ) else {
            if position == 0 {
                return Ok(None);
            }
            continue;
        };
        if n.cross(m).norm() > tolerance {
            return Ok(None);
        }
        signs.push(n.dot(m));
    }
    Ok(if signs.iter().all(|dot| *dot > 0.0) {
        Some(Vote::Agree)
    } else if signs.iter().all(|dot| *dot < 0.0) {
        Some(Vote::Disagree)
    } else {
        None
    })
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::topology::{BodyKind, Sense};

    use super::{KnownVote, Vote, WitnessInput};
    use crate::budget::PassAllowance;
    use crate::canonical::placement::Placement;
    use crate::canonical::Carrier;
    use crate::context::{Eval, Work};
    use crate::edges::measure_edge;
    use crate::fast_map;
    use crate::owners::Owners;
    use crate::test_support::builders::{service_context, Builder};

    #[test]
    fn a_vote_charges_its_work_at_its_first_ask_whichever_thread_did_it() {
        let mut builder = Builder::new();
        let start = builder.vertex([0.25, 0.5, 0.0]);
        let end = builder.vertex([0.75, 0.5, 0.0]);
        let line = builder.line(&start, &end);
        let knots = || (1, vec![0.0, 0.0, 1.0, 1.0]);
        let rows = [0.0, 1.0].map(|x| [0.0, 1.0].map(|y| ([x, y, 0.0], 1.0)).to_vec());
        let patch = builder.nurbs(knots(), knots(), &rows);
        builder.face(
            &patch,
            Sense::Forward,
            &[vec![(line, Sense::Forward)]],
            false,
        );
        let ir = builder.finish(BodyKind::Sheet);
        let owners = Owners::new(&ir);
        let ctx = service_context();
        let edges_pass = PassAllowance::new(1 << 30);
        let edges_slice = edges_pass.edge_slice();
        let eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &edges_slice,
        };
        let record = &ir.geometry.edges[0];
        let identity = Placement::identity();
        let edge = measure_edge(&eval, &owners, record, &Ok(identity), Work::Row).unwrap();
        let surface = owners.surface(patch.as_str()).unwrap();
        let carrier = Carrier::resolve_in(&owners, surface, identity).unwrap();
        let chart = carrier.chart().unwrap();
        let sides = [1.0e-6; 2].map(|alpha| (chart.clone(), alpha, 1.0));
        let key = (record.id.as_str(), "first", "second");
        let (edges, placements) = (fast_map(), fast_map());
        let ask_twice = |allowance: usize, known: Option<KnownVote>| {
            let mut votes = fast_map();
            votes.extend(known.map(|known| (key, known)));
            [(); 2].map(|()| {
                let pass = PassAllowance::new(allowance);
                let input = WitnessInput {
                    owners: &owners,
                    edges: &edges,
                    pass: &pass,
                    eval,
                    placements: &placements,
                };
                let vote = input.vote_of(&mut votes, key, &edge, &sides).unwrap();
                (vote, pass.used(), pass.exhausted())
            })
        };

        let [(vote, work, exhausted), again] = ask_twice(1 << 30, None);
        assert_eq!((vote, exhausted), (Some(Vote::Agree), false));
        assert!(work > 0);
        assert_eq!(again, (vote, 0, false));
        for allowance in [0, 1, work - 1, work, 1 << 30] {
            let ahead = KnownVote { vote, due: work };
            assert_eq!(
                ask_twice(allowance, Some(ahead)),
                ask_twice(allowance, None),
                "{allowance}"
            );
        }
    }

    #[test]
    fn shell_sign_refuses_to_settle_when_a_face_area_is_missing() {
        use crate::face::{FaceFlux, FaceInput};
        use crate::reason::UnavailableReason;
        use crate::value::{Quantity, Unavailable};

        let ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let owners = Owners::new(&ir);
        let ctx = service_context();
        let pass = PassAllowance::new(1 << 30);
        let identity = Placement::identity();
        let mut edges = fast_map();
        for edge in &ir.geometry.edges {
            let slice = pass.edge_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            edges.insert(
                edge.id.as_str(),
                measure_edge(&eval, &owners, edge, &Ok(identity), Work::Row).unwrap(),
            );
        }
        let mut faces = fast_map();
        let body = &ir.geometry.bodies[0];
        let shell = &ir.geometry.shells[0];
        for face in &ir.geometry.faces {
            let slice = pass.face_slice();
            let eval = Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            };
            let input = FaceInput {
                work: Work::Body,
                owners: &owners,
                edges: &edges,
                fidelity: None,
                body: Some(body.id.as_str()),
                placement: Ok(identity),
                flux_origin: Some(cadmpeg_ir::math::Point3::new(-5.0, -5.0, -5.0)),
            };
            let mut result = input
                .measure(&eval, face, crate::face::FaceNeeds::Report)
                .unwrap();
            result.verdict = super::Verdict::Confirmed;
            faces.insert(face.id.as_str(), result);
        }
        let first_id = ir.geometry.faces[0].id.as_str();
        let second_id = ir.geometry.faces[1].id.as_str();
        for face in &ir.geometry.faces {
            let entry = faces.get_mut(face.id.as_str()).unwrap();
            entry.flux = Some(Ok(FaceFlux {
                declared: crate::flux::Flux::ZERO,
                complement: None,
            }));
        }
        let target = faces.get_mut(first_id).unwrap();
        target.verdict = super::Verdict::Unconfirmed;
        let sigma = super::sign(target.row.orientation.declared_normal);
        let mut decl = crate::flux::Flux::ZERO;
        decl.value[0] = 10.0 * sigma;
        let mut comp = crate::flux::Flux::ZERO;
        comp.value[0] = 10.0 * sigma;
        target.flux = Some(Ok(FaceFlux {
            declared: decl,
            complement: Some(comp),
        }));
        let established_missing_area = faces.get_mut(second_id).unwrap();
        established_missing_area.row.measures.area = Quantity::Unavailable(Unavailable::new(
            UnavailableReason::QuadratureNotConverged,
            Some(second_id),
            "missing area",
        ));
        established_missing_area.tau_b = 100.0;

        let slice = pass.face_slice();
        let placements = fast_map();
        let input = WitnessInput {
            owners: &owners,
            edges: &edges,
            pass: &pass,
            eval: Eval {
                ctx: &ctx,
                index: &owners.index,
                work: &slice,
            },
            placements: &placements,
        };
        assert_eq!(
            input.shell_sign(&faces, shell, body.id.as_str(), true),
            None
        );
    }
}
