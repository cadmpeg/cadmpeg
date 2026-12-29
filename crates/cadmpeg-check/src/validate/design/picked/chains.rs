// SPDX-License-Identifier: Apache-2.0
//! The rules of §6 that read the chain a selection's edges form in a stored
//! state: a path is one connected chain, a patch loop is closed, a contour
//! flange's profile is open, a wall's side fits whether its profile is open,
//! a chain's start is an end of it, a vertex bend sits where two pieces
//! meet, a patch condition's support meets its curve, a natural extend
//! picks whole loops, and a spine limit is a point or a plane on its spine.
//!
//! A chain is read where every pick of the selection resolves to edges of
//! the state, or picks a curve of one sketch whose solve is current. Two
//! ends are one node where they are one vertex or lie within the linear
//! tolerance of each other.

use cadmpeg_ir::disjoint_set;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{DraftAngle, FilletSet, FilletSize, Stations};
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetalKind, VertexBend};
use cadmpeg_ir::design::ops::surface::{ExtendLimit, PatchBounds, PatchEdge};
use cadmpeg_ir::design::ops::swept::{Spine, SpineLimits, SweepSection};
use cadmpeg_ir::design::options::{
    BodyForm, CornerRound, SectionCondition, SolidOutput, Support, Thickness, WallSide,
};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::regions::chains;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picked, Selection, SetSelection};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::EdgeCarrier;

use super::super::matching::StateTopology;
use super::super::ops::picks::{class, is_point_or_plane, Class};
use super::apart::{apart, curve_distance, placed_position};
use super::{
    all_from, all_of_kind, all_resolvable_picks, has_resolvable_picks, picks, planar, push_ids,
    resolve_pick_ids, resolve_selection_ids, sole_of_kind, Entity, InState, Probe,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Shape {
    Open,
    Closed,
    Branched,
    Disconnected,
}

struct Chain<'a> {
    shape: Shape,
    node: BTreeMap<&'a str, usize>,
    degree: Vec<usize>,
}

impl Chain<'_> {
    fn degree_at(&self, vertex: &str) -> Option<usize> {
        self.node.get(vertex).map(|&node| self.degree[node])
    }
}

fn edges_from<'a>(
    topology: &StateTopology<'a>,
    groups: &[Option<Vec<&'a str>>],
) -> Option<BTreeSet<&'a str>> {
    all_of_kind(topology, groups, |entity| match entity {
        Entity::Edge(edge) => Some(edge),
        _ => None,
    })
    .map(BTreeSet::from_iter)
}

fn chain<'a>(
    topology: &StateTopology<'a>,
    edges: &BTreeSet<&'a str>,
    tolerance: f64,
) -> Option<Chain<'a>> {
    let mut ends: Vec<(&'a str, &'a str)> = Vec::new();
    for &edge in edges {
        let record = topology.edges.get(edge)?;
        match &record.ends {
            Some(pair) => ends.push((pair.start.as_str(), pair.end.as_str())),
            None if edges.len() == 1 => {
                return Some(Chain {
                    shape: Shape::Closed,
                    node: BTreeMap::new(),
                    degree: Vec::new(),
                });
            }
            None => return None,
        }
    }
    let mut slots = BTreeMap::new();
    let mut points: Vec<Point3> = Vec::new();
    let mut curves = Vec::with_capacity(ends.len());
    for (start, end) in ends {
        for vertex in [start, end] {
            if let std::collections::btree_map::Entry::Vacant(slot) = slots.entry(vertex) {
                slot.insert(points.len());
                points.push(placed_position(topology, vertex)?);
            }
        }
        curves.push([slots[start], slots[end]]);
    }
    let linked = link(&points, &curves, tolerance);
    Some(Chain {
        shape: linked.shape,
        node: slots
            .into_iter()
            .map(|(vertex, i)| (vertex, linked.node[i]))
            .collect(),
        degree: linked.degree,
    })
}

struct Linked {
    shape: Shape,
    node: Vec<usize>,
    degree: Vec<usize>,
}

fn link(points: &[Point3], curves: &[[usize; 2]], tolerance: f64) -> Linked {
    let mut parent: Vec<usize> = (0..points.len()).collect();
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_unstable_by(|&a, &b| points[a].x.total_cmp(&points[b].x));
    let reach = tolerance * (1.0 + 8.0 * f64::EPSILON);
    for (at, &first) in order.iter().enumerate() {
        for &second in &order[at + 1..] {
            if points[second].x - points[first].x > reach {
                break;
            }
            if points[first].vector_from(points[second]).norm() <= tolerance {
                disjoint_set::union(&mut parent, second, first);
            }
        }
    }
    let node: Vec<usize> = (0..points.len())
        .map(|at| disjoint_set::root(&mut parent, at))
        .collect();
    let ends: Vec<[usize; 2]> = curves.iter().map(|ends| ends.map(|at| node[at])).collect();
    let mut degree = vec![0; points.len()];
    for &at in ends.iter().flatten() {
        degree[at] += 1;
    }
    let shape = match chains::chains(&ends).as_slice() {
        [] | [chains::Chain::Closed(_)] => Shape::Closed,
        [chains::Chain::Open(_)] => Shape::Open,
        [chains::Chain::Branched(_)] => Shape::Branched,
        _ => Shape::Disconnected,
    };
    Linked {
        shape,
        node,
        degree,
    }
}

fn one_vertex<'a>(
    topology: &StateTopology<'a>,
    groups: &[Option<Vec<&'a str>>],
) -> Option<&'a str> {
    sole_of_kind(topology, groups, |entity| match entity {
        Entity::Vertex(vertex) => Some(vertex),
        _ => None,
    })
}

fn collinear_points(points: &[Point3], tolerance: f64) -> Option<bool> {
    let (&first, rest) = points.split_first()?;
    let far = rest
        .iter()
        .copied()
        .max_by(|a, b| first.distance(*a).total_cmp(&first.distance(*b)))?;
    if first.distance(far) <= tolerance {
        return None;
    }
    let direction = far.vector_from(first).unit()?;
    Some(
        points
            .iter()
            .all(|point| point.vector_from(first).cross(direction).norm() <= tolerance),
    )
}

fn on_line(topology: &StateTopology<'_>, edge: &str, tolerance: f64) -> Option<bool> {
    let (EdgeCarrier::Curve(curve) | EdgeCarrier::Bounded(curve, _)) =
        &topology.edges.get(edge)?.carrier
    else {
        return None;
    };
    let geometry = topology.curves.get(curve.as_str())?.geometry.solved()?;
    let flat = geometry.flattened();
    match flat.as_deref().unwrap_or(geometry) {
        cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(nurbs) => {
            let points: Vec<Point3> = nurbs
                .control_points()
                .into_iter()
                .map(cadmpeg_ir::scalar::FinitePoint3::get)
                .collect();
            collinear_points(&points, tolerance)
        }
        other => other.stated_line(),
    }
}

fn support(condition: &SectionCondition) -> Option<&SetSelection> {
    match condition {
        SectionCondition::Free { support }
        | SectionCondition::Tangent { support, .. }
        | SectionCondition::Curvature { support, .. } => match support {
            Some(Support::Faces(faces)) => Some(faces),
            Some(Support::Computed) | None => None,
        },
        SectionCondition::Default
        | SectionCondition::Direction { .. }
        | SectionCondition::NormalToProfile { .. }
        | SectionCondition::Native(_) => None,
    }
}

fn touches(topology: &StateTopology<'_>, face: &str, edges: &BTreeSet<&str>) -> bool {
    let holds =
        |faces: Option<&Vec<&str>>| faces.is_some_and(|faces| faces.binary_search(&face).is_ok());
    edges.iter().any(|&edge| {
        holds(topology.edge_faces.get(edge))
            || topology.edges.get(edge).is_some_and(|record| {
                record
                    .vertices()
                    .any(|vertex| holds(topology.vertex_faces.get(vertex.as_str())))
            })
    })
}

impl<'a> Probe<'_, 'a> {
    fn chains<O: MemberOrder>(&self, selection: &'a Selection<O>) -> Vec<(InState<'a>, Chain<'a>)> {
        let members = picks(selection);
        if members.is_empty()
            || members.iter().any(|pick| {
                pick.context.is_some()
                    || match &pick.resolved {
                        Some(resolved) => !resolved
                            .iter()
                            .any(|entity| matches!(entity, EntityRef::Edge(_))),
                        None => !matches!(pick.target, PickTarget::Entity(_)),
                    }
            })
        {
            return Vec::new();
        }
        let mut found = Vec::new();
        for state in self.states(&selection.at) {
            let groups = resolve_selection_ids(&state.matcher, selection);
            if groups.iter().any(Option::is_none) {
                continue;
            }
            let mut seeds = Vec::new();
            push_ids(&groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            let Some(chain) = edges_from(&topology, &groups)
                .and_then(|edges| chain(&topology, &edges, self.linear))
            else {
                continue;
            };
            found.push((state, chain));
        }
        found
    }

    fn shapes<O: MemberOrder>(
        &self,
        selection: &'a Selection<O>,
    ) -> Result<BTreeSet<Shape>, cadmpeg_core::decode::ResourceLimit> {
        let mut shapes: BTreeSet<Shape> = self
            .chains(selection)
            .into_iter()
            .map(|(_, chain)| chain.shape)
            .collect();
        shapes.extend(sketch::shape(self.index, selection, self.linear)?);
        Ok(shapes)
    }

    pub(super) fn chain_operation(
        &mut self,
        operation: &'a FeatureOperation,
    ) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
        match operation {
            FeatureOperation::Extrude(extrude) => self.wall(&extrude.profile, &extrude.output)?,
            FeatureOperation::Revolve(revolve) => self.wall(&revolve.profile, &revolve.output)?,
            FeatureOperation::Sweep(sweep) => {
                if let SweepSection::Profile(profile) = &sweep.section {
                    self.wall(profile, &sweep.output)?;
                }
                self.path(&sweep.path, "Sweep.path")?;
                self.spine_limits(Some(&sweep.path), &sweep.limits);
                for guide in &sweep.guides {
                    self.path(&guide.path, "SweepGuide.path")?;
                }
            }
            FeatureOperation::Loft(loft) => {
                for guide in &loft.guides {
                    self.path(&guide.path, "Guide.path")?;
                }
                match &loft.spine {
                    Some(Spine::Path { path, .. }) => self.path(path, "Spine::Path.path")?,
                    Some(Spine::Centerline { path, .. }) => {
                        self.path(path, "Spine::Centerline.path")?;
                    }
                    _ => {}
                }
            }
            FeatureOperation::SheetMetal(sheet) => {
                if let SheetMetalKind::ContourFlange {
                    profile,
                    vertex_bends,
                    ..
                } = &sheet.kind
                {
                    self.contour(profile, vertex_bends)?;
                }
            }
            FeatureOperation::Patch(patch) => {
                if let PatchBounds::Loops { outer, inner } = &patch.bounds {
                    for edges in std::iter::once(outer).chain(inner) {
                        self.patch_loop(edges);
                        self.patch_supports(edges);
                    }
                }
            }
            FeatureOperation::ImplicitSweep(sweep) => {
                self.spine_limits(sweep.spine.as_ref(), &sweep.limits);
            }
            FeatureOperation::Extend(extend) => {
                if let Some(ExtendLimit::Natural) = extend.limit {
                    self.natural(&extend.edges);
                }
            }
            FeatureOperation::Fillet(fillet) => {
                for set in &fillet.sets {
                    if let FilletSet::Edges { edges, section, .. } = set {
                        if let Some(FilletSize::Variable(stations)) = &section.size {
                            self.chain_start(edges, stations);
                        }
                    }
                }
            }
            FeatureOperation::Draft(draft) => {
                for set in &draft.sets {
                    if let (Some(fixed), Some(DraftAngle::Variable(stations))) =
                        (&set.fixed, &set.angle)
                    {
                        self.chain_start(fixed, stations);
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A path's resolved edges form one connected chain (§6).
    fn path<O: MemberOrder>(
        &mut self,
        path: &'a Selection<O>,
        field: &str,
    ) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
        let shapes = self.shapes(path)?;
        if shapes.contains(&Shape::Branched) || shapes.contains(&Shape::Disconnected) {
            self.error(cadmpeg_ir::rule!(
                "design.path-picks-not-one-chain",
                "the edges {field} picks do not form one connected chain"
            ));
        }
        Ok(())
    }

    /// A thin wall's side and corners fit whether its profile's edges form
    /// an open or a closed chain, and a round corner meets only lines (§6).
    fn wall<O: MemberOrder>(
        &mut self,
        profile: &'a Selection<O>,
        output: &'a SolidOutput,
    ) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
        let Some(BodyForm::Thin(wall)) = &output.body else {
            return Ok(());
        };
        let shapes = self.shapes(profile)?;
        let closed = shapes.contains(&Shape::Closed);
        let open = shapes.contains(&Shape::Open);
        for thickness in std::iter::once(&wall.thickness).chain(&wall.start) {
            let Thickness::OneSide {
                side: Some(side), ..
            } = thickness
            else {
                continue;
            };
            let wrong = match side {
                WallSide::Left | WallSide::Right => closed,
                WallSide::Inside | WallSide::Outside => open,
                WallSide::Native(_) => false,
            };
            if wrong {
                let profile = if closed { "a closed" } else { "an open" };
                self.error(cadmpeg_ir::rule!(
                    "design.wall-side-profile-closure",
                    "ThinWall's side {side:?} occurs with {profile} profile chain"
                ));
            }
        }
        if wall.corner_round.is_some() && closed {
            self.error(cadmpeg_ir::rule!(
                "design.corner-round-closed-profile",
                "ThinWall.corner_round occurs with a closed profile chain"
            ));
        }
        if let Some(CornerRound::Round(_)) = &wall.corner_round {
            self.round_corners(profile);
        }
        Ok(())
    }

    /// `CornerRound::Round` occurs only with a profile whose picked curves
    /// are all line segments (§6), edges or sketch curves.
    fn round_corners<O: MemberOrder>(&mut self, profile: &'a Selection<O>) {
        for curve in sketch::curved(self.index, profile, self.linear) {
            self.error(cadmpeg_ir::rule!(
                "design.round-corner-profile-not-lines",
                "CornerRound::Round occurs with a profile that picks curve {curve}, which is no line segment"
            ));
        }
        let curved =
            self.collect_across_states(profile, true, false, |_, topology, groups, curved| {
                for edge in edges_from(topology, groups).into_iter().flatten() {
                    if on_line(topology, edge, self.linear) == Some(false) {
                        curved.insert(edge);
                    }
                }
            });
        for edge in curved {
            self.error(cadmpeg_ir::rule!(
                "design.round-corner-profile-not-lines",
                "CornerRound::Round occurs with a profile that picks edge {edge}, which is no line segment"
            ));
        }
    }

    /// Each patch loop's curves form one closed chain (§6.6).
    fn patch_loop(&mut self, edges: &'a [PatchEdge]) {
        let [first, ..] = edges else {
            return;
        };
        if edges
            .iter()
            .any(|edge| edge.curve.at != first.curve.at || !all_resolvable_picks(&edge.curve))
        {
            return;
        }
        let mut shapes = BTreeSet::new();
        for state in self.states(&first.curve.at) {
            let mut seeds = Vec::new();
            let mut all_groups = Vec::with_capacity(edges.len());
            let mut complete = true;
            for edge in edges {
                let groups = resolve_selection_ids(&state.matcher, &edge.curve);
                if groups.iter().any(Option::is_none) {
                    complete = false;
                    break;
                }
                push_ids(&groups, &mut seeds);
                all_groups.push(groups);
            }
            if !complete {
                continue;
            }
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            let found: Option<BTreeSet<&str>> = all_groups
                .iter()
                .map(|groups| edges_from(&topology, groups))
                .try_fold(BTreeSet::new(), |mut all, some| {
                    all.extend(some?);
                    Some(all)
                });
            if let Some(chain) = found.and_then(|found| chain(&topology, &found, self.linear)) {
                shapes.insert(chain.shape);
            }
        }
        if shapes.iter().any(|shape| *shape != Shape::Closed) {
            self.error(cadmpeg_ir::rule!(
                "design.patch-loop-not-closed-chain",
                "a PatchBounds::Loops loop's curves do not form one closed chain"
            ));
        }
    }

    /// Each patch condition's support faces meet its boundary curve (§6.6).
    /// A face is judged where it shares no edge or vertex with the curve,
    /// and is off it where a bound shows every curve edge apart from it.
    fn patch_supports(&mut self, edges: &'a [PatchEdge]) {
        let mut off = BTreeSet::new();
        for edge in edges {
            let Some(faces) = edge.condition.as_ref().and_then(support) else {
                continue;
            };
            if faces.at != edge.curve.at
                || !all_resolvable_picks(&edge.curve)
                || !all_resolvable_picks(faces)
            {
                continue;
            }
            for state in self.states(&edge.curve.at) {
                let curve_groups = resolve_selection_ids(&state.matcher, &edge.curve);
                if curve_groups.iter().any(Option::is_none) {
                    continue;
                }
                let face_groups = resolve_selection_ids(&state.matcher, faces);
                if face_groups.iter().any(Option::is_none) {
                    continue;
                }
                let mut seeds = Vec::new();
                push_ids(&curve_groups, &mut seeds);
                push_ids(&face_groups, &mut seeds);
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                let Some(curve) = edges_from(&topology, &curve_groups) else {
                    continue;
                };
                for entity in all_from(&topology, &face_groups).into_iter().flatten() {
                    let Entity::Face(face) = entity else {
                        continue;
                    };
                    let separate = curve
                        .iter()
                        .all(|&edge| apart(&topology, face, edge, self.linear) == Some(true));
                    if separate && !touches(&topology, face, &curve) {
                        off.insert(face);
                    }
                }
            }
        }
        for face in off {
            self.error(cadmpeg_ir::rule!(
                "design.patch-support-face-off-curve",
                "a PatchEdge condition's support face {face} does not meet its boundary curve"
            ));
        }
    }

    /// `ExtendLimit::Natural` occurs only where `edges` picks loops of faces
    /// or wire edges (§6.6). An edge that no face loop of the state uses, a
    /// wire edge among them, is not judged.
    fn natural<O: MemberOrder>(&mut self, selection: &'a Selection<O>) {
        let loose =
            self.collect_across_states(selection, true, true, |_, topology, groups, loose| {
                let Some(picked) = edges_from(topology, groups) else {
                    return;
                };
                for &edge in &picked {
                    let Some(loops) = topology.edge_loops.get(edge) else {
                        continue;
                    };
                    let whole = loops.iter().any(|id| {
                        topology
                            .loop_edges
                            .get(id)
                            .is_some_and(|all| all.iter().all(|edge| picked.contains(edge)))
                    });
                    if !whole {
                        loose.insert(edge);
                    }
                }
            });
        for edge in loose {
            self.error(cadmpeg_ir::rule!(
                "design.natural-extend-edge-not-loop",
                "ExtendLimit::Natural occurs with Extend.edges picking edge {edge}, which is an edge of a face loop it does not pick whole"
            ));
        }
    }

    /// `SpineLimits` targets are points or planes on the spine, where the
    /// state exists (§6.6). A target that resolves to an edge, a body, or a
    /// face that is not planar is no point or plane; a pick that states such
    /// a kind is judged by its kind (`ops::swept`), and each other pick of the
    /// target by what it resolves to. A face is off the spine where a bound
    /// shows every spine edge apart from it, and a vertex that ends no spine
    /// edge where a bound shows it apart from every one. A face that is no
    /// plane is reported once, as no plane.
    fn spine_limits<O: MemberOrder>(
        &mut self,
        spine: Option<&'a Selection<O>>,
        limits: &'a SpineLimits,
    ) {
        let mut off = BTreeSet::new();
        let mut shapeless = BTreeSet::new();
        for target in [&limits.start, &limits.end].into_iter().flatten() {
            let judged: Vec<&'a Picked> = picks(target)
                .iter()
                .filter(|pick| {
                    let class = class(pick);
                    class == Class::Unknown || is_point_or_plane(class)
                })
                .collect();
            if judged.is_empty() || !judged.iter().any(|pick| super::is_resolvable_pick(pick)) {
                continue;
            }
            for state in self.states(&target.at) {
                let groups: Vec<_> = judged
                    .iter()
                    .map(|pick| resolve_pick_ids(&state.matcher, pick))
                    .collect();
                let mut seeds = Vec::new();
                push_ids(&groups, &mut seeds);
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                let resolved = groups
                    .iter()
                    .filter_map(|group| super::entities_from(&topology, group.as_deref()))
                    .flatten();
                for entity in resolved {
                    match entity {
                        Entity::Edge(id) | Entity::Body(id) => {
                            shapeless.insert(id);
                        }
                        Entity::Face(face) if planar(&topology, face) == Some(false) => {
                            shapeless.insert(face);
                        }
                        Entity::Face(_) | Entity::Vertex(_) | Entity::Other => {}
                    }
                }
            }
        }
        let spine_targets = spine.into_iter().flat_map(|spine| {
            [&limits.start, &limits.end]
                .into_iter()
                .flatten()
                .filter(move |target| target.at == spine.at)
                .map(move |target| (spine, target))
        });
        for (spine, target) in spine_targets {
            if !all_resolvable_picks(spine) || !has_resolvable_picks(target) {
                continue;
            }
            for state in self.states(&spine.at) {
                let spine_groups = resolve_selection_ids(&state.matcher, spine);
                if spine_groups.iter().any(Option::is_none) {
                    continue;
                }
                let target_groups = resolve_selection_ids(&state.matcher, target);
                if target_groups.iter().any(Option::is_none) {
                    continue;
                }
                let mut seeds = Vec::new();
                push_ids(&spine_groups, &mut seeds);
                push_ids(&target_groups, &mut seeds);
                let Some(topology) = self.topology_for(&state, &seeds, false) else {
                    continue;
                };
                let Some(path) = edges_from(&topology, &spine_groups) else {
                    continue;
                };
                for entity in all_from(&topology, &target_groups).into_iter().flatten() {
                    let separate = match entity {
                        Entity::Face(face) if !shapeless.contains(face) => path
                            .iter()
                            .all(|&edge| apart(&topology, face, edge, self.linear) == Some(true))
                            .then_some(face),
                        Entity::Vertex(vertex) => {
                            let ends = path.iter().any(|&edge| {
                                topology.edges.get(edge).is_some_and(|record| {
                                    record.vertices().any(|end| end.as_str() == vertex)
                                })
                            });
                            let far = placed_position(&topology, vertex).is_some_and(|point| {
                                path.iter().all(|&edge| {
                                    curve_distance(&topology, edge, point)
                                        .is_some_and(|distance| distance > self.linear)
                                })
                            });
                            (!ends && far).then_some(vertex)
                        }
                        Entity::Face(_) | Entity::Body(_) | Entity::Edge(_) | Entity::Other => None,
                    };
                    off.extend(separate);
                }
            }
        }
        for target in off {
            self.error(cadmpeg_ir::rule!(
                "design.spine-limit-off-spine",
                "a SpineLimits target, {target}, does not lie on the spine"
            ));
        }
        for target in shapeless {
            self.error(cadmpeg_ir::rule!(
                "design.spine-limit-resolves-no-point-or-plane",
                "a SpineLimits target resolves to {target}, which is no point or plane"
            ));
        }
    }

    /// A `ContourFlange.profile`'s picks form one open chain, and each
    /// `VertexBend.vertex` picks a vertex of it where two pieces meet (§6.6).
    fn contour<O: MemberOrder>(
        &mut self,
        profile: &'a Selection<O>,
        bends: &'a [VertexBend],
    ) -> Result<(), cadmpeg_core::decode::ResourceLimit> {
        let chains = self.chains(profile);
        let sketched = sketch::shape(self.index, profile, self.linear)?;
        if chains.iter().any(|(_, chain)| chain.shape != Shape::Open)
            || sketched.is_some_and(|shape| shape != Shape::Open)
        {
            self.error(cadmpeg_ir::rule!(
                "design.contour-flange-profile-not-open-chain",
                "ContourFlange.profile's picks do not form one open chain"
            ));
        }
        let mut apart = BTreeSet::new();
        let vertices = bends.iter().map(|bend| &bend.vertex);
        for vertex in
            vertices.filter(|vertex| vertex.at == profile.at && all_resolvable_picks(vertex))
        {
            for (state, chain) in &chains {
                if !matches!(chain.shape, Shape::Open | Shape::Closed) || chain.node.is_empty() {
                    continue;
                }
                let groups = resolve_selection_ids(&state.matcher, vertex);
                let mut seeds = Vec::new();
                push_ids(&groups, &mut seeds);
                let Some(topology) = self.topology_for(state, &seeds, false) else {
                    continue;
                };
                let Some(id) = one_vertex(&topology, &groups) else {
                    continue;
                };
                if chain.degree_at(id) != Some(2) {
                    apart.insert(id);
                }
            }
        }
        for vertex in apart {
            self.error(cadmpeg_ir::rule!(
                "design.vertex-bend-not-chain-joint",
                "VertexBend.vertex picks {vertex}, which is no vertex where two pieces of the profile chain meet"
            ));
        }
        Ok(())
    }

    /// A `chain_start` resolves to an end vertex of the chain (§6.4).
    fn chain_start<O: MemberOrder, Q>(
        &mut self,
        edges: &'a Selection<O>,
        stations: &'a Stations<Q>,
    ) {
        let Some(start) = &stations.chain_start else {
            return;
        };
        if start.at != edges.at || !all_resolvable_picks(start) {
            return;
        }
        let mut off = BTreeSet::new();
        for (state, chain) in self.chains(edges) {
            if chain.node.is_empty() {
                continue;
            }
            let groups = resolve_selection_ids(&state.matcher, start);
            let mut seeds = Vec::new();
            push_ids(&groups, &mut seeds);
            let Some(topology) = self.topology_for(&state, &seeds, false) else {
                continue;
            };
            let Some(vertex) = one_vertex(&topology, &groups) else {
                continue;
            };
            let end = match (chain.shape, chain.degree_at(vertex)) {
                (Shape::Open, degree) => degree == Some(1),
                (Shape::Closed, degree) => degree.is_some(),
                (Shape::Branched | Shape::Disconnected, _) => true,
            };
            if !end {
                off.insert(vertex);
            }
        }
        for vertex in off {
            self.error(cadmpeg_ir::rule!(
                "design.chain-start-not-chain-end",
                "Stations.chain_start picks {vertex}, which is no end vertex of the chain"
            ));
        }
    }
}

mod sketch;
