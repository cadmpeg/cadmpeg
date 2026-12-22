// SPDX-License-Identifier: Apache-2.0
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use serde_json::Value;

use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::EllipseAxes;

use super::intersection::ROUNDOFF_FACTOR;
use super::selection::{Profile, RingUse, TrimmedRegion};
use super::sketch::{self, SolvedEntity, SolvedSketch};
use super::{id, query, rows, text, topology, Mapping};
const WORK_LIMIT: usize = 1_000_000;
const OUTPUT_LIMIT: usize = 20_000;
const OUTPUT_BYTES: usize = 8 << 20;
const TIED_LOOPS: &str = "the outside sketch region has tied source-loop connections";
const BUDGET_LOSS: &str = "the sketch region recovery work or boundary output budget is exhausted; simplify the sketch or split the bundle";

fn entity_count(sketches: &[SolvedSketch]) -> usize {
    sketches
        .iter()
        .map(|sketch| sketch.all_entities().count())
        .sum()
}

fn relation_count(sketches: &[SolvedSketch]) -> usize {
    sketches.iter().map(|sketch| sketch.relations.len()).sum()
}

struct Budget {
    work: usize,
    output: usize,
    bytes: usize,
    exhausted: bool,
}

impl Budget {
    fn work(&mut self, count: usize) -> Mapping<()> {
        if self.exhausted {
            return Err(BUDGET_LOSS.into());
        }
        self.work = self.work.checked_sub(count).ok_or_else(|| {
            self.work = 0;
            self.exhausted = true;
            BUDGET_LOSS
        })?;
        Ok(())
    }

    fn output(&mut self, count: usize) -> Mapping<()> {
        if self.exhausted {
            return Err(BUDGET_LOSS.into());
        }
        self.output = self.output.checked_sub(count).ok_or_else(|| {
            self.output = 0;
            self.exhausted = true;
            BUDGET_LOSS
        })?;
        Ok(())
    }

    fn boundary(&mut self, edge: &Edge) -> Mapping<()> {
        self.output(1)?;
        serde_json::to_writer(ByteBudget(&mut self.bytes), &edge.boundary(false)).map_err(|_| {
            self.exhausted = true;
            BUDGET_LOSS.to_owned()
        })
    }
}

struct ByteBudget<'a>(&'a mut usize);

impl std::io::Write for ByteBudget<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let Some(remaining) = self.0.checked_sub(bytes.len()) else {
            *self.0 = 0;
            return Err(std::io::Error::other(BUDGET_LOSS));
        };
        *self.0 = remaining;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(super) struct Recovery {
    budget: Budget,
    loops: BTreeMap<String, Mapping<Loops>>,
}

impl Recovery {
    pub(super) fn exhausted(&self) -> bool {
        self.budget.exhausted
    }

    pub(super) fn check(&self) -> Mapping<()> {
        if self.exhausted() {
            Err(BUDGET_LOSS.into())
        } else {
            Ok(())
        }
    }
}

impl Default for Recovery {
    fn default() -> Self {
        Self {
            budget: Budget {
                work: WORK_LIMIT,
                output: OUTPUT_LIMIT,
                bytes: OUTPUT_BYTES,
                exhausted: false,
            },
            loops: BTreeMap::new(),
        }
    }
}

struct Loops {
    rings: Vec<Ring>,
    open: Vec<Edge>,
}

fn operation<'a>(query: &'a Value, suffix: &str) -> Mapping<&'a str> {
    let [operation] = rows(query, "operationId")? else {
        return Err("the sketch-region query has multiple source operations".into());
    };
    operation
        .as_str()
        .and_then(|s| s.strip_suffix(suffix))
        .ok_or_else(|| "the sketch-region query has no resolved sketch operation".into())
}

fn kind(query: &Value, entity: &str, query_type: &str) -> Mapping<()> {
    if query.get("entityType").and_then(Value::as_str) != Some(entity)
        || query.get("historyType").and_then(Value::as_str) != Some("CREATION")
        || query.get("queryType").and_then(Value::as_str) != Some(query_type)
    {
        return Err("this sketch-region boundary query is not supported yet".into());
    }
    Ok(())
}

/// Whether a trimmed conic edge lists one `INTERSECT` vertex only. A conic that one point cuts
/// is one closed edge that starts and ends at that point, so the edge is the whole conic.
fn whole_conic_edge(edge: &Value, native: &str) -> Mapping<bool> {
    let Ok([data]) = rows(edge, "disambiguationData") else {
        return Ok(false);
    };
    if text(data, "disambiguationType")? != "TOPOLOGY" {
        return Ok(false);
    }
    let [pair] = rows(data, "entities")? else {
        return Ok(false);
    };
    let Some([vertex, side]) = pair.as_array().map(Vec::as_slice) else {
        return Ok(false);
    };
    if !matches!(side.as_i64(), Some(-1 | 1)) {
        return Ok(false);
    }
    kind(vertex, "VERTEX", "INTERSECT")?;
    Ok(operation(vertex, ".imprint")? == native && vertex.get("disambiguationData").is_none())
}

struct FaceRegion {
    sketch: SketchId,
    region: TrimmedRegion,
    crossing_order_assumed: bool,
    boundary_inferred: bool,
    arrangement_assumed: bool,
}

/// The region that one resolved face query describes by its directed boundary.
fn face_region(
    resolved: &Value,
    inputs: &topology::Inputs<'_>,
    sketches: &[SolvedSketch],
    recovery: &mut Recovery,
) -> Mapping<FaceRegion> {
    if resolved.get("queryType").is_none() {
        return Err(
            "the sketch-region query is a script outside the query forms that this reader states"
                .into(),
        );
    }
    kind(resolved, "FACE", "IMPRINT")?;
    let native = operation(resolved, ".imprint")?;
    let sketch_id = id("sketch", native);
    recovery.budget.work(sketches.len())?;
    let Some(solved) = sketch::find(sketches, &sketch_id) else {
        return Err("the selected sketch has no resolved geometry and plane".into());
    };
    let peers = sketch_tangent_peers(&sketch_id, sketches, &mut recovery.budget)?;
    let [disambiguation] = rows(resolved, "disambiguationData")? else {
        return Err("the sketch region has no unique boundary disambiguation".into());
    };
    if text(disambiguation, "disambiguationType")? != "TOPOLOGY" {
        return Err("the sketch region has no topology boundary disambiguation".into());
    }
    let mut selected = BTreeSet::new();
    let mut edges = Vec::new();
    let mut joins: Vec<Option<[Join; 2]>> = Vec::new();
    let mut outside = true;
    let mut crossing_order_assumed = false;
    let boundaries = rows(disambiguation, "entities")?;
    let single_boundary = boundaries.len() == 1;
    let entity_work = entity_count(sketches);
    for boundary in boundaries {
        let [edge, side] = boundary
            .as_array()
            .map(Vec::as_slice)
            .ok_or("a sketch-region boundary is missing")?
        else {
            return Err("a sketch-region boundary has no directed edge".into());
        };
        if !matches!(side.as_i64(), Some(-1 | 1)) {
            return Err("a sketch-region boundary has no resolved side".into());
        }
        kind(edge, "EDGE", "IMPRINT")?;
        if operation(edge, ".imprint")? != native {
            return Err("a sketch-region boundary belongs to another sketch".into());
        }
        let derived = edge
            .get("derivedFrom")
            .ok_or("a sketch-region edge has no source sketch entity")?;
        kind(derived, "EDGE", "SKETCH_ENTITY")?;
        if operation(derived, ".wireOp")? != native {
            return Err("a sketch-region edge belongs to another sketch".into());
        }
        let source_id = text(derived, "sketchEntityId")?;
        let entity_id = id("entity", &format!("{native}/{source_id}"));
        recovery.budget.work(entity_work)?;
        let solved_entity = solved
            .entity(&entity_id)
            .ok_or("a sketch-region boundary has no solved source curve")?;
        if solved_entity.construction {
            return Err("a sketch-region boundary selects construction geometry".into());
        }
        let curve = solved_entity.id.clone();
        let mut entity = solved_entity.wire(&solved.id);
        let curve_kind = entity
            .pointer("/geometry/kind")
            .and_then(Value::as_str)
            .unwrap_or("");
        let is_line = curve_kind == "line";
        let is_ellipse = curve_kind == "ellipse";
        let has_trim = edge.get("disambiguationData").is_some()
            && (is_line || !whole_conic_edge(edge, native)?);
        outside &= (!has_trim || single_boundary)
            && match curve_kind {
                "circle" => true,
                "ellipse" => entity
                    .pointer("/geometry/bounds")
                    .is_none_or(Value::is_null),
                _ => false,
            };
        let conic_trim = if has_trim && !is_line {
            let mut base = Edge::new(curve.clone(), &entity)?;
            if let Some(edge_peers) = peers.get(&curve) {
                base.tangent_peers.clone_from(edge_peers);
            }
            let env = ConicTrimEnv {
                solved,
                inputs,
                peers: &peers,
            };
            let range = conic_interval(
                edge,
                native,
                source_id,
                &base,
                &env,
                &mut crossing_order_assumed,
            )?;
            if is_ellipse {
                entity
                    .get_mut("geometry")
                    .and_then(Value::as_object_mut)
                    .ok_or("the sketch-region ellipse geometry is missing")?
                    .insert("bounds".to_owned(), json!(range));
            }
            Some(range)
        } else {
            None
        };
        let mut resolved = Edge::new(curve, &entity)?;
        if let Some(edge_peers) = peers.get(&resolved.id) {
            resolved.tangent_peers.clone_from(edge_peers);
        }
        let mut trim_joins = None;
        if has_trim && is_line {
            let trim = line_interval(
                edge,
                native,
                source_id,
                &resolved,
                solved,
                &peers,
                &mut crossing_order_assumed,
            )?;
            resolved.trim_line(trim.range);
            trim_joins = Some(trim.joins);
        } else if let Some(range) = conic_trim {
            if !is_ellipse {
                resolved.trim_conic(range);
            }
        }
        let clockwise = super::boolean_field(
            inputs
                .sketch_entity(native, source_id)?
                .get("geometry")
                .unwrap_or(&Value::Null),
            "clockwise",
        )?;
        resolved.side =
            side.as_i64().ok_or("boundary side is missing")? * if clockwise { -1 } else { 1 };
        outside &= resolved.side == -1;
        let key = (entity_id, resolved.range.map(f64::to_bits));
        if !selected.insert(key) {
            return Err("a sketch-region boundary repeats a source curve; its trimmed intervals are ambiguous".into());
        }
        edges.push(resolved);
        joins.push(trim_joins);
    }
    if edges.is_empty() {
        return Err("the sketch region has no resolved boundary edges".into());
    }
    let mut arrangement_assumed = false;
    let mut boundary_inferred = false;
    if !outside {
        boundary_inferred = close_boundary(
            &mut edges,
            &joins,
            native,
            solved,
            &peers,
            &mut recovery.budget,
        )?;
    }
    let mut looped = None;
    if !outside {
        let walkable = !boundary_inferred;
        match loop_face(&edges, &joins, &sketch_id, sketches, recovery) {
            Ok(Some(face)) => looped = Some(face),
            Ok(None) => {
                if walkable {
                    boundary_inferred =
                        walk_boundary(&mut edges, solved, &peers, &mut recovery.budget)?;
                    arrangement_assumed |= boundary_inferred;
                }
            }
            Err(reason) => {
                let loops_refused = recovery
                    .loops
                    .get(&sketch_id[..])
                    .is_some_and(Result::is_err);
                if !(walkable
                    && loops_refused
                    && walk_boundary(&mut edges, solved, &peers, &mut recovery.budget)?)
                {
                    return Err(reason);
                }
                boundary_inferred = true;
                arrangement_assumed = true;
            }
        }
    }
    attach_tangencies(&sketch_id, &mut edges, sketches, &mut recovery.budget)?;
    let region = if outside {
        exterior_region(&sketch_id, &edges, sketches, recovery)?
    } else if let Some(face) = looped {
        boundary_inferred = true;
        face
    } else {
        recovery
            .budget
            .work(edges.len().checked_mul(edges.len()).ok_or(BUDGET_LOSS)?)?;
        for edge in &edges {
            recovery.budget.boundary(edge)?;
        }
        region(edges)?
    };
    Ok(FaceRegion {
        sketch: solved.id.clone(),
        region,
        crossing_order_assumed,
        boundary_inferred,
        arrangement_assumed,
    })
}

pub(super) fn profile(queries: &[Value], inputs: &topology::Inputs<'_>) -> Mapping<Profile> {
    let sketches = inputs.sketches.borrow();
    let mut recovery = inputs
        .regions
        .try_borrow_mut()
        .map_err(|_| "the sketch-region recovery state is already in use")?;
    let mut sketch: Option<SketchId> = None;
    let mut regions: Vec<TrimmedRegion> = Vec::new();
    let mut resolved_picks: BTreeMap<&str, TrimmedRegion> = BTreeMap::new();
    let mut assumed_crossing_picks = Vec::new();
    let mut inferred_boundary_picks = Vec::new();
    let mut arrangement_picks = Vec::new();
    let mut unread_alternates = Vec::new();
    let mut undecoded = Vec::new();
    let mut empty_queries = Vec::new();
    let mut faces = Vec::new();
    for source in queries {
        recovery.budget.work(1)?;
        let ids = rows(source, "deterministicIds")?;
        let leaves = query::resolved_leaves(source)?;
        if let ([], [leaf]) = (ids, leaves.as_slice()) {
            empty_queries.push(operation(leaf, ".imprint")?.to_owned());
            continue;
        }
        if ids.is_empty() || ids.len() != leaves.len() {
            return Err(
                "a sketch-region query needs one boundary description per deterministic region"
                    .into(),
            );
        }
        faces.extend(ids.iter().zip(leaves));
    }
    for (pick, resolved) in faces {
        recovery.budget.work(1)?;
        let pick = pick
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or("a sketch-region id is missing")?;
        let face = match face_region(&resolved, inputs, &sketches, &mut recovery) {
            Ok(face) => face,
            Err(reason) if reason != BUDGET_LOSS => {
                undecoded.push((pick, reason));
                continue;
            }
            Err(reason) => return Err(reason),
        };
        if sketch.as_ref().is_some_and(|s| *s != face.sketch) {
            return Err("regions from multiple sketches are not supported yet".into());
        }
        sketch = Some(face.sketch);
        let FaceRegion {
            region,
            crossing_order_assumed,
            boundary_inferred,
            arrangement_assumed,
            ..
        } = face;
        if let Some(existing) = resolved_picks.get(pick) {
            if !same_region(existing, &region) {
                return Err(
                    "the sketch-region selection repeats a deterministic id with conflicting boundaries"
                        .into(),
                );
            }
            continue;
        }
        resolved_picks.insert(pick, region.clone());
        if regions.iter().any(|known| same_region(known, &region)) {
            return Err("different sketch-region ids describe the same boundary".into());
        }
        if crossing_order_assumed {
            assumed_crossing_picks.push(pick.to_owned());
        }
        if boundary_inferred {
            inferred_boundary_picks.push(pick.to_owned());
        }
        if arrangement_assumed {
            arrangement_picks.push(pick.to_owned());
        }
        regions.push(region);
    }
    for (pick, reason) in undecoded {
        if !resolved_picks.contains_key(pick) {
            return Err(reason);
        }
        unread_alternates.push(pick.to_owned());
    }
    if !assumed_crossing_picks.is_empty()
        || !inferred_boundary_picks.is_empty()
        || !unread_alternates.is_empty()
        || !empty_queries.is_empty()
        || !arrangement_picks.is_empty()
    {
        let mut sampling = inputs.sampling_report.borrow_mut();
        for pick in arrangement_picks {
            sampling.push_coded(&pick, crate::loss::OnshapeLossCode::RegionArrangementAssumed,
                "sketch boundary lines split at their crossings and interval endpoints; interior line trees with at most one boundary attachment are read as non-partitioning geometry");
        }
        for pick in unread_alternates {
            sampling.push_coded(
                &pick,
                crate::loss::OnshapeLossCode::RegionAlternateUnread,
                "the sketch-region id has a further description that this reader cannot state; the id names one face, so the description is not checked against the decoded region",
            );
        }
        for subject in empty_queries {
            sampling.push_coded(
                &subject,
                crate::loss::OnshapeLossCode::RegionQueryEmpty,
                "the sketch-region query stores no deterministic id; it resolved to no face when the bundle was captured, so it selects no region",
            );
        }
        for pick in inferred_boundary_picks {
            sampling.push_coded(
                &pick,
                crate::loss::OnshapeLossCode::RegionBoundaryInferred,
                "the sketch-region query lists only part of its boundary; the rest follows the sketch curves that the listed edges end on",
            );
        }
        for pick in assumed_crossing_picks {
            sampling.push_coded(
                &pick,
                crate::loss::OnshapeLossCode::RegionCrossingOrderAssumed,
                "the sketch-region intersection vertex relies on canonical circle-angle crossing order",
            );
        }
    }
    Ok(Profile::Regions {
        sketch: sketch.ok_or("the sketch-region selection is empty")?,
        regions,
    })
}

pub(super) fn single_region(sketch: &SketchId, inputs: &topology::Inputs<'_>) -> Mapping<bool> {
    let sketches = inputs.sketches.borrow();
    let mut recovery = inputs
        .regions
        .try_borrow_mut()
        .map_err(|_| "the sketch-region recovery state is already in use")?;
    let Recovery { budget, loops } = &mut *recovery;
    let topology = loops
        .entry(sketch.as_str().to_owned())
        .or_insert_with(|| source_loops(sketch.as_str(), &sketches, budget))
        .as_ref()
        .map_err(Clone::clone)?;
    if topology.rings.len() != 1 {
        return Ok(false);
    }
    for edge in &topology.open {
        if !isolated(edge, topology, budget)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The regions `qSketchRegion(sketch, true)` selects: every region not contained in another
/// region, each with the loops directly inside it as holes. The whole sketch when no loop is
/// contained. Two crossing loops keep the whole sketch; crossing loops among three or more, and
/// loops nested more than one level, are refused.
///
/// Source loops that share vertices or overlap along a line have no separate rings. `stored` is the
/// count of region ids the query lists; straight curves whose arrangement is one connected net with
/// that many bounded faces select the whole sketch.
pub(super) fn filtered_profile(
    sketch: &SketchId,
    stored: usize,
    inputs: &topology::Inputs<'_>,
) -> Mapping<Profile> {
    let sketches = inputs.sketches.borrow();
    let mut recovery = inputs
        .regions
        .try_borrow_mut()
        .map_err(|_| "the sketch-region recovery state is already in use")?;
    let Recovery { budget, loops } = &mut *recovery;
    let cached = loops
        .entry(sketch.as_str().to_owned())
        .or_insert_with(|| source_loops(sketch.as_str(), &sketches, budget));
    if cached.as_ref().err().is_some_and(|e| e == TIED_LOOPS) {
        if stored == 0 {
            return Err(TIED_LOOPS.into());
        }
        let faces = tied_line_faces(sketch.as_str(), &sketches, budget)?;
        if faces != stored {
            return Err(
                "the sketch region ids do not match the bounded faces of the tied source loops"
                    .into(),
            );
        }
        inputs.sampling_report.borrow_mut().push_coded(
            sketch.as_str(),
            crate::loss::OnshapeLossCode::RegionTiedLoopsAssumed,
            "the sketch-region query over tied source loops selects the whole sketch because it lists one id per bounded face; no id is matched to a face",
        );
        return Ok(Profile::Sketch(sketch.clone()));
    }
    let topology = cached.as_ref().map_err(Clone::clone)?;
    if topology.open.is_empty() {
        if let [first, second] = topology.rings.as_slice() {
            if has_exterior_vertex(first, second, budget)?
                && has_exterior_vertex(second, first, budget)?
            {
                return Ok(Profile::Sketch(sketch.clone()));
            }
        }
    }
    let containers = ring_containers(topology, budget)?;
    if containers.iter().any(|c| c.len() > 1) {
        return Err(
            "filtered sketch regions nested more than one level are not supported yet".into(),
        );
    }
    if containers.iter().all(Vec::is_empty) {
        return Ok(Profile::Sketch(sketch.clone()));
    }
    for edge in &topology.open {
        if !isolated(edge, topology, budget)? {
            return Err("the filtered sketch regions have an unresolved open divider".into());
        }
    }
    let mut regions = Vec::new();
    for (i, outer) in topology.rings.iter().enumerate() {
        if !containers.get(i).ok_or(BUDGET_LOSS)?.is_empty() {
            continue;
        }
        let mut holes = Vec::new();
        for (j, hole) in topology.rings.iter().enumerate() {
            budget.work(1)?;
            if containers.get(j).ok_or(BUDGET_LOSS)?.as_slice() == [i] {
                for (edge, _) in &hole.edges {
                    budget.boundary(edge)?;
                }
                holes.push(hole.oriented(false)?);
            }
        }
        for (edge, _) in &outer.edges {
            budget.boundary(edge)?;
        }
        regions.push(TrimmedRegion {
            outer: outer.oriented(true)?,
            holes,
        });
    }
    Ok(Profile::Regions {
        sketch: sketch.clone(),
        regions,
    })
}

/// The face that one untrimmed boundary edge names when that edge is a whole edge of a closed
/// source loop, or the whole of a closed curve and the directed side lies inside the loop. The face is the loop less the loops
/// directly inside it. A side outside the loop, a loop in a deeper nest, or an open divider that
/// is not isolated names no face here.
fn loop_face(
    edges: &[Edge],
    joins: &[Option<[Join; 2]>],
    sketch: &str,
    sketches: &[SolvedSketch],
    recovery: &mut Recovery,
) -> Mapping<Option<TrimmedRegion>> {
    let ([edge], [None]) = (edges, joins) else {
        return Ok(None);
    };
    let Recovery { budget, loops } = recovery;
    let Ok(topology) = loops
        .entry(sketch.to_owned())
        .or_insert_with(|| source_loops(sketch, sketches, budget))
        .as_ref()
    else {
        return Ok(None);
    };
    let mut holder = None;
    for (index, ring) in topology.rings.iter().enumerate() {
        budget.work(ring.edges.len())?;
        for (member, reverse) in &ring.edges {
            if member.id == edge.id && holder.replace((index, *reverse)).is_some() {
                return Ok(None);
            }
        }
    }
    let Some((outer_index, ring_reverse)) = holder else {
        if edge.closed {
            return Ok(None);
        }
        return Err(
            "the sketch-region query lists one untrimmed edge that lies on no closed source loop; the rest of its boundary is not among the sketch curves"
                .into(),
        );
    };
    let outer = topology.rings.get(outer_index).ok_or(BUDGET_LOSS)?;
    let same_direction = (edge.side < 0) == ring_reverse;
    if same_direction != outer.counterclockwise()? {
        return Err("the directed sketch-region side lies outside its source loop".into());
    }
    let containers = ring_containers(topology, budget)?;
    if containers.iter().any(|c| c.len() > 1) {
        return Err(
            "the sketch region has source loops nested more than one level inside its loop".into(),
        );
    }
    let hole_rings: Vec<&Ring> = topology
        .rings
        .iter()
        .zip(&containers)
        .filter(|(_, held)| held.as_slice() == [outer_index])
        .map(|(ring, _)| ring)
        .collect();
    for divider in &topology.open {
        if !divider_clear(divider, topology, outer, &hole_rings, budget)? {
            return Err("the sketch region has an unresolved open divider".into());
        }
    }
    let mut holes = Vec::new();
    for (j, hole) in topology.rings.iter().enumerate() {
        budget.work(1)?;
        if containers.get(j).ok_or(BUDGET_LOSS)?.as_slice() == [outer_index] {
            for (member, _) in &hole.edges {
                budget.boundary(member)?;
            }
            holes.push(hole.oriented(false)?);
        }
    }
    for (member, _) in &outer.edges {
        budget.boundary(member)?;
    }
    Ok(Some(TrimmedRegion {
        outer: outer.oriented(true)?,
        holes,
    }))
}

/// Whether an open curve stays out of the face between `outer` and its `holes`: it touches no
/// other sketch curve, or it is a line that meets the outer ring only at its own ends and lies
/// outside it, or lies inside a hole.
fn divider_clear(
    divider: &Edge,
    topology: &Loops,
    outer: &Ring,
    holes: &[&Ring],
    budget: &mut Budget,
) -> Mapping<bool> {
    if isolated(divider, topology, budget)? {
        return Ok(true);
    }
    if text(&divider.geometry, "kind")? != "line" {
        return Ok(false);
    }
    let roundoff = boundary_roundoff(std::slice::from_ref(divider));
    for ring in std::iter::once(outer).chain(holes.iter().copied()) {
        for (edge, _) in &ring.edges {
            budget.work(1)?;
            for point in intersections(divider, edge)? {
                if distance(point, divider.a) > roundoff && distance(point, divider.b) > roundoff {
                    return Ok(false);
                }
            }
        }
    }
    let middle = [
        f64::midpoint(divider.a[0], divider.b[0]),
        f64::midpoint(divider.a[1], divider.b[1]),
    ];
    budget.work(outer.edges.len())?;
    if !outer.contains(middle)? {
        return Ok(true);
    }
    for hole in holes {
        budget.work(hole.edges.len())?;
        if hole.contains(middle)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// For each source ring, the rings that contain it.
fn ring_containers(topology: &Loops, budget: &mut Budget) -> Mapping<Vec<Vec<usize>>> {
    let mut containers: Vec<Vec<usize>> = topology.rings.iter().map(|_| Vec::new()).collect();
    for (i, ring) in topology.rings.iter().enumerate() {
        let point = ring.edges.first().ok_or("the sketch region is empty")?.0.a;
        for (j, other) in topology.rings.iter().enumerate() {
            if i == j {
                continue;
            }
            budget.work(
                ring.edges
                    .len()
                    .checked_mul(other.edges.len())
                    .ok_or(BUDGET_LOSS)?,
            )?;
            admit_separate_rings(ring, other)?;
            budget.work(other.edges.len())?;
            if other.contains(point)? {
                containers.get_mut(i).ok_or(BUDGET_LOSS)?.push(j);
            }
        }
    }
    Ok(containers)
}

fn has_exterior_vertex(inner: &Ring, outer: &Ring, budget: &mut Budget) -> Mapping<bool> {
    for axis in [[1.0, 0.0], [0.0, 1.0]] {
        let mut low = f64::INFINITY;
        let mut high = f64::NEG_INFINITY;
        for (edge, _) in &outer.edges {
            budget.work(1)?;
            let [from, to] = edge.projection(axis, edge.conic()?);
            low = low.min(from);
            high = high.max(to);
        }
        if !low.is_finite() || !high.is_finite() {
            return Ok(false);
        }
        for (edge, _) in &inner.edges {
            budget.work(1)?;
            for point in [edge.a, edge.b] {
                let value = dot(point, axis);
                let scale = low.abs().max(high.abs()).max(value.abs()).max(1.0);
                let roundoff = ROUNDOFF_FACTOR * f64::EPSILON * scale;
                if value < low - roundoff || value > high + roundoff {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

fn same_ring(a: &[RingUse], b: &[RingUse]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    if a.is_empty() {
        return true;
    }
    (0..a.len()).any(|shift| (0..a.len()).all(|i| a[(i + shift) % a.len()] == b[i]))
}

fn same_region(a: &TrimmedRegion, b: &TrimmedRegion) -> bool {
    if !same_ring(&a.outer, &b.outer) || a.holes.len() != b.holes.len() {
        return false;
    }
    let mut matched = vec![false; b.holes.len()];
    for hole_a in &a.holes {
        let Some(pos) = b
            .holes
            .iter()
            .enumerate()
            .position(|(i, hole_b)| !matched[i] && same_ring(hole_a, hole_b))
        else {
            return false;
        };
        matched[pos] = true;
    }
    true
}

fn sketch_tangent_peers(
    sketch: &str,
    sketches: &[SolvedSketch],
    budget: &mut Budget,
) -> Mapping<BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>>> {
    budget.work(relation_count(sketches))?;
    let mut peers: BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>> = BTreeMap::new();
    let Some(solved) = sketch::find(sketches, sketch) else {
        return Ok(peers);
    };
    for relation in &solved.relations {
        let sketch::Relation::Tangent { first, second } = &relation.relation else {
            continue;
        };
        for (edge, peer) in [(first, second), (second, first)] {
            peers.entry(edge.clone()).or_default().insert(peer.clone());
        }
    }
    Ok(peers)
}

/// The directed end of `edge` that a boundary walk leaves it by, and the vertex there.
fn directed_ends(edge: &Edge) -> ([f64; 2], [f64; 2]) {
    if edge.side < 0 {
        (edge.b, edge.a)
    } else {
        (edge.a, edge.b)
    }
}

/// A closing segment of a solved line, running from `from` to `to` in the walk direction.
fn closing_edge(
    curve: &SolvedEntity,
    solved: &SolvedSketch,
    peers: &BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>>,
    from: [f64; 2],
    to: [f64; 2],
) -> Mapping<Edge> {
    let mut edge = Edge::new(curve.id.clone(), &curve.wire(&solved.id))?;
    if let Some(edge_peers) = peers.get(&edge.id) {
        edge.tangent_peers.clone_from(edge_peers);
    }
    let delta = [edge.b[0] - edge.a[0], edge.b[1] - edge.a[1]];
    let len_sq = dot(delta, delta);
    if text(&edge.geometry, "kind")? != "line" || len_sq == 0.0 || !len_sq.is_finite() {
        return Err("a sketch-region closing curve is not a solved line".into());
    }
    let at = |point: [f64; 2]| dot([point[0] - edge.a[0], point[1] - edge.a[1]], delta) / len_sq;
    let (start, end) = (at(from), at(to));
    let forward = start < end;
    edge.trim_line(if forward { [start, end] } else { [end, start] });
    edge.side = if forward { 1 } else { -1 };
    Ok(edge)
}

/// Whether another solved curve crosses the interior of `segment`.
fn crossed_inside(segment: &Edge, other: &Edge) -> Mapping<bool> {
    let delta = [segment.b[0] - segment.a[0], segment.b[1] - segment.a[1]];
    let len_sq = dot(delta, delta);
    let length = len_sq.sqrt();
    if length == 0.0 || !length.is_finite() {
        return Err("a sketch-region closing curve is degenerate".into());
    }
    let slack = parameter_slack(segment.a.into_iter().chain(segment.b), length);
    let points = if text(&other.geometry, "kind")? == "line" {
        let across = [other.b[0] - other.a[0], other.b[1] - other.a[1]];
        let determinant = cross(delta, across);
        if determinant == 0.0 {
            return Ok(false);
        }
        let offset = [other.a[0] - segment.a[0], other.a[1] - segment.a[1]];
        let along = cross(offset, across) / determinant;
        let beside = cross(offset, delta) / determinant;
        let span = (-slack..=1.0 + slack).contains(&beside);
        if !span || !along.is_finite() {
            return Ok(false);
        }
        return Ok(along > slack && along < 1.0 - slack);
    } else {
        intersections(segment, other)?
    };
    Ok(points.into_iter().any(|point| {
        let t = dot([point[0] - segment.a[0], point[1] - segment.a[1]], delta) / len_sq;
        t > slack && t < 1.0 - slack
    }))
}

/// A sketch curve with the points between which a closing walk follows it.
type ClosingSegment<'a> = (&'a SolvedEntity, [f64; 2], [f64; 2]);

/// Closes a boundary that the pick lists only in part. The listed edges chain up to one open end
/// and one open start. Each of those two trimming vertices names the sketch curves through it.
/// The gap closes along one curve that both vertices name, along the two lines that they name when
/// those meet, or along those two lines and one further sketch line that crosses both, and only
/// when exactly one such choice exists and no other curve crosses it.
fn close_boundary(
    edges: &mut Vec<Edge>,
    joins: &[Option<[Join; 2]>],
    native: &str,
    solved: &SolvedSketch,
    peers: &BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>>,
    budget: &mut Budget,
) -> Mapping<bool> {
    let roundoff = boundary_roundoff(edges);
    budget.work(edges.len().checked_mul(edges.len()).ok_or(BUDGET_LOSS)?)?;
    let mut open_ends = Vec::new();
    let mut open_starts = Vec::new();
    for (i, edge) in edges.iter().enumerate() {
        if edge.closed {
            continue;
        }
        let (start, end) = directed_ends(edge);
        let mut met_end = false;
        let mut met_start = false;
        for (j, other) in edges.iter().enumerate() {
            if i == j || other.closed {
                continue;
            }
            let (other_start, other_end) = directed_ends(other);
            met_end |= distance(end, other_start) <= roundoff;
            met_start |= distance(start, other_end) <= roundoff;
        }
        if !met_end {
            open_ends.push(i);
        }
        if !met_start {
            open_starts.push(i);
        }
    }
    if open_ends.is_empty() && open_starts.is_empty() {
        return Ok(false);
    }
    let ([last], [first]) = (open_ends.as_slice(), open_starts.as_slice()) else {
        return Ok(false);
    };
    let vertex = |index: usize, leaving: bool| -> Mapping<(&Join, [f64; 2])> {
        let edge = &edges[index];
        let pair = joins[index]
            .as_ref()
            .ok_or("the directed sketch-region boundary is open at an untrimmed edge")?;
        // The lower join lies at `a` and the upper at `b`; a walk leaves an edge at `b`
        // unless the edge is reversed.
        let at_b = (edge.side >= 0) == leaving;
        let (join, point) = if at_b {
            (&pair[1], edge.b)
        } else {
            (&pair[0], edge.a)
        };
        Ok((join, point))
    };
    let (Ok((end_join, from)), Ok((start_join, to))) = (vertex(*last, true), vertex(*first, false))
    else {
        return Ok(false);
    };
    let curve = |name: &str| {
        solved
            .entity(&id("entity", &format!("{native}/{name}")))
            .filter(|entity| !entity.construction)
    };
    // Each solution is the closing segments, in walk order, each as (curve, from, to).
    let mut solutions: Vec<Vec<ClosingSegment>> = Vec::new();
    for first_name in &end_join.curves {
        let Some(first_curve) = curve(first_name) else {
            continue;
        };
        let line_of = |entity: &SolvedEntity| -> Option<Edge> {
            let mut edge = Edge::new(entity.id.clone(), &entity.wire(&solved.id)).ok()?;
            if let Some(edge_peers) = peers.get(&edge.id) {
                edge.tangent_peers.clone_from(edge_peers);
            }
            (text(&edge.geometry, "kind").ok()? == "line").then_some(edge)
        };
        let Some(first_line) = line_of(first_curve) else {
            continue;
        };
        if !on_segment(&first_line, from) {
            continue;
        }
        for second_name in &start_join.curves {
            let Some(second_curve) = curve(second_name) else {
                continue;
            };
            let Some(second_line) = line_of(second_curve) else {
                continue;
            };
            if !on_segment(&second_line, to) {
                continue;
            }
            if first_name == second_name {
                solutions.push(vec![(first_curve, from, to)]);
                continue;
            }
            let meeting = |a: &Edge, b: &Edge| match line_contact(a, b) {
                Ok(LineContact::Crossing(t)) => Some([
                    a.a[0] + t * (a.b[0] - a.a[0]),
                    a.a[1] + t * (a.b[1] - a.a[1]),
                ]),
                _ => None,
            };
            if let Some(meet) = meeting(&first_line, &second_line) {
                if distance(meet, from) > roundoff && distance(meet, to) > roundoff {
                    solutions.push(vec![(first_curve, from, meet), (second_curve, meet, to)]);
                }
            }
            for bridge in solved.all_entities().filter(|e| !e.construction) {
                if bridge.id == first_curve.id || bridge.id == second_curve.id {
                    continue;
                }
                let Some(bridge_line) = line_of(bridge) else {
                    continue;
                };
                let (Some(one), Some(two)) = (
                    meeting(&first_line, &bridge_line),
                    meeting(&bridge_line, &second_line),
                ) else {
                    continue;
                };
                if distance(one, from) > roundoff
                    && distance(two, to) > roundoff
                    && distance(one, two) > roundoff
                {
                    solutions.push(vec![
                        (first_curve, from, one),
                        (bridge, one, two),
                        (second_curve, two, to),
                    ]);
                }
            }
        }
    }
    let [solution] = solutions.as_slice() else {
        if solutions.is_empty() {
            return Ok(false);
        }
        return Err(
            "more than one choice of sketch curves closes the directed sketch-region boundary"
                .into(),
        );
    };
    let mut closing = Vec::with_capacity(solution.len());
    for (entity, start, end) in solution {
        closing.push(closing_edge(entity, solved, peers, *start, *end)?);
    }
    budget.work(
        solved
            .entities
            .len()
            .checked_mul(closing.len())
            .ok_or(BUDGET_LOSS)?,
    )?;
    for segment in &closing {
        for entity in solved.all_entities().filter(|e| !e.construction) {
            if closing.iter().any(|own| own.id == entity.id) {
                continue;
            }
            // A point, a text or a curve without a resolved parameter range has no edge to cross.
            let Ok(mut other) = Edge::new(entity.id.clone(), &entity.wire(&solved.id)) else {
                continue;
            };
            if let Some(edge_peers) = peers.get(&other.id) {
                other.tangent_peers.clone_from(edge_peers);
            }
            if crossed_inside(segment, &other)? {
                return Err(
                    "a sketch curve crosses the closing curves of the directed sketch-region boundary"
                        .into(),
                );
            }
        }
    }
    edges.extend(closing);
    Ok(true)
}

/// Roundoff of the turn angle between two lines that leave one vertex.
const TURN_ROUNDOFF: f64 = ROUNDOFF_FACTOR * f64::EPSILON;

/// Recover omitted line boundaries from the solved sketch arrangement.
fn walk_boundary(
    edges: &mut Vec<Edge>,
    solved: &SolvedSketch,
    peers: &BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>>,
    budget: &mut Budget,
) -> Mapping<bool> {
    let roundoff = boundary_roundoff(edges);
    let mut last = Vec::new();
    let mut first = Vec::new();
    for (i, edge) in edges.iter().enumerate() {
        if edge.closed || text(&edge.geometry, "kind")? != "line" {
            return Ok(false);
        }
        let (start, end) = directed_ends(edge);
        let others = || {
            edges
                .iter()
                .enumerate()
                .filter(move |(j, other)| *j != i && !other.closed)
                .map(|(_, other)| directed_ends(other))
        };
        if !others().any(|(other_start, _)| distance(end, other_start) <= roundoff) {
            last.push(i);
        }
        if !others().any(|(_, other_end)| distance(start, other_end) <= roundoff) {
            first.push(i);
        }
    }
    let ([last], [first]) = (last.as_slice(), first.as_slice()) else {
        return Ok(false);
    };
    let target = directed_ends(&edges[*first]).0;
    let (mut previous, mut at) = directed_ends(&edges[*last]);
    let mut pool = Vec::new();
    for entity in solved.all_entities().filter(|e| !e.construction) {
        let Ok(mut line) = Edge::new(entity.id.clone(), &entity.wire(&solved.id)) else {
            continue;
        };
        if line.closed {
            continue;
        }
        if let Some(edge_peers) = peers.get(&line.id) {
            line.tangent_peers.clone_from(edge_peers);
        }
        pool.push((entity, line));
    }
    budget.work(pool.len().checked_mul(pool.len()).ok_or(BUDGET_LOSS)?)?;
    budget.work(pool.len().checked_mul(edges.len()).ok_or(BUDGET_LOSS)?)?;
    let mut split_pool = Vec::new();
    for (entity, line) in &pool {
        if text(&line.geometry, "kind")? != "line" {
            split_pool.push((
                *entity,
                Edge::new(line.id.clone(), &entity.wire(&solved.id))?,
            ));
            continue;
        }
        let delta = [line.b[0] - line.a[0], line.b[1] - line.a[1]];
        let length = distance(line.a, line.b);
        if length <= roundoff {
            continue;
        }
        let mut cuts = vec![0.0, 1.0];
        let mut add = |point: [f64; 2]| {
            if on_segment(line, point) {
                cuts.push(
                    (dot([point[0] - line.a[0], point[1] - line.a[1]], delta) / (length * length))
                        .clamp(0.0, 1.0),
                );
            }
        };
        for (_, other) in &pool {
            add(other.a);
            add(other.b);
            if text(&other.geometry, "kind")? == "line" {
                if let Ok(LineContact::Crossing(t)) = line_contact(line, other) {
                    add([line.a[0] + t * delta[0], line.a[1] + t * delta[1]]);
                }
            }
        }
        for edge in edges.iter() {
            add(edge.a);
            add(edge.b);
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() * length <= roundoff);
        for pair in cuts.windows(2) {
            budget.work(1)?;
            let mut piece = Edge::new(line.id.clone(), &entity.wire(&solved.id))?;
            piece.tangent_peers.clone_from(&line.tangent_peers);
            piece.trim_line([pair[0], pair[1]]);
            split_pool.push((*entity, piece));
        }
    }
    let pool = split_pool;
    budget.work(pool.len().checked_mul(pool.len()).ok_or(BUDGET_LOSS)?)?;
    let listed: Vec<SketchEntityId> = edges.iter().map(|edge| edge.id.clone()).collect();
    let heading = |from: [f64; 2], to: [f64; 2]| (to[1] - from[1]).atan2(to[0] - from[0]);
    let mut walked: Vec<(&SolvedEntity, [f64; 2], [f64; 2])> = Vec::new();
    for _ in 0..=pool.len() {
        if distance(at, target) <= roundoff {
            break;
        }
        let mut leaving: Vec<(f64, &SolvedEntity, [f64; 2])> = Vec::new();
        for (entity, line) in &pool {
            let far = if distance(line.a, at) <= roundoff {
                line.b
            } else if distance(line.b, at) <= roundoff {
                line.a
            } else {
                continue;
            };
            if text(&line.geometry, "kind")? != "line" {
                return Ok(false);
            }
            if distance(far, previous) <= roundoff || distance(far, at) <= roundoff {
                continue;
            }
            let back = [previous[0] - at[0], previous[1] - at[1]];
            let ahead = [far[0] - at[0], far[1] - at[1]];
            if dot(back, ahead) > 0.0
                && cross(back, ahead).abs()
                    <= TURN_ROUNDOFF * distance(at, previous) * distance(at, far)
            {
                continue;
            }
            let turn = (heading(at, previous) - heading(at, far)).rem_euclid(std::f64::consts::TAU);
            if leaving.iter().any(|(other, _, other_far)| {
                (other - turn).abs() <= TURN_ROUNDOFF && distance(*other_far, far) <= roundoff
            }) {
                continue;
            }
            leaving.push((turn, entity, far));
        }
        let Some(next) = leaving.iter().min_by(|a, b| a.0.total_cmp(&b.0)) else {
            return Ok(false);
        };
        if listed.contains(&next.1.id) {
            return Ok(false);
        }
        if leaving
            .iter()
            .any(|other| !std::ptr::eq(other, next) && (other.0 - next.0).abs() <= TURN_ROUNDOFF)
        {
            return Ok(false);
        }
        walked.push((next.1, at, next.2));
        previous = at;
        at = next.2;
    }
    if distance(at, target) > roundoff || walked.is_empty() {
        return Ok(false);
    }
    let mut closing = Vec::with_capacity(walked.len());
    for (entity, from, to) in &walked {
        closing.push(closing_edge(entity, solved, peers, *from, *to)?);
    }
    let crossers: Vec<Edge> = solved
        .all_entities()
        .filter(|e| !e.construction && !closing.iter().any(|own| own.id == e.id))
        .filter_map(|entity| Edge::new(entity.id.clone(), &entity.wire(&solved.id)).ok())
        .collect();
    budget.work(
        crossers
            .len()
            .checked_mul(closing.len())
            .ok_or(BUDGET_LOSS)?,
    )?;
    for segment in &closing {
        for other in &crossers {
            if crossed_inside(segment, other)? {
                return Ok(false);
            }
        }
    }
    let boundary: Vec<([f64; 2], [f64; 2])> = edges
        .iter()
        .chain(&closing)
        .map(|edge| (edge.a, edge.b))
        .collect();
    let on_boundary = |point: [f64; 2]| {
        boundary.iter().any(|&(from, to)| {
            let along = [to[0] - from[0], to[1] - from[1]];
            let length = along[0].hypot(along[1]);
            let gap = [point[0] - from[0], point[1] - from[1]];
            let at = (gap[0] * along[0] + gap[1] * along[1]) / length;
            (-roundoff..=length + roundoff).contains(&at)
                && (gap[0] * along[1] - gap[1] * along[0]).abs() / length <= roundoff
        })
    };
    let inside = |[x, y]: [f64; 2]| {
        let mut inside = false;
        for &(from, to) in &boundary {
            if (from[1] > y) != (to[1] > y) {
                let crossing = from[0] + (y - from[1]) * (to[0] - from[0]) / (to[1] - from[1]);
                if crossing > x {
                    inside = !inside;
                }
            }
        }
        inside
    };
    let mut curves = Vec::new();
    for entity in solved.all_entities().filter(|e| !e.construction) {
        if entity.geometry.kind() == "point" || entity.geometry.kind() == "text" {
            continue;
        }
        let Ok(curve) = Edge::new(entity.id.clone(), &entity.wire(&solved.id)) else {
            return Ok(false);
        };
        curves.push(curve);
    }
    let outline: Vec<&Edge> = edges.iter().chain(&closing).collect();
    budget.work(curves.len().checked_mul(outline.len()).ok_or(BUDGET_LOSS)?)?;
    for curve in &curves {
        if conic_enters(curve, &outline, on_boundary, inside, roundoff)? {
            return Ok(false);
        }
    }
    if !interior_line_trees(&curves, on_boundary, inside, roundoff, budget)? {
        return Ok(false);
    }
    edges.extend(closing);
    Ok(true)
}

/// Whether a conic runs through the face that `outline` bounds. The outline contacts split the
/// conic, also where they are outline vertices; the middle of a piece decides for the piece.
fn conic_enters(
    curve: &Edge,
    outline: &[&Edge],
    on_boundary: impl Fn([f64; 2]) -> bool,
    inside: impl Fn([f64; 2]) -> bool,
    roundoff: f64,
) -> Mapping<bool> {
    let Some(conic) = curve.conic()? else {
        return Ok(false);
    };
    let [from, to] = curve.range;
    let span = if curve.closed {
        std::f64::consts::TAU
    } else {
        to - from
    };
    let mut cuts = vec![0.0, span];
    for edge in outline {
        let Ok(contacts) = intersections(edge, curve) else {
            return Ok(true);
        };
        for [x, y] in contacts {
            let [u, v] = conic.normalize([x - conic.center[0], y - conic.center[1]]);
            let offset = (v.atan2(u) - from).rem_euclid(std::f64::consts::TAU);
            // A contact at an end of the conic can fall just outside its range.
            if offset < span {
                cuts.push(offset);
            }
        }
    }
    cuts.sort_by(f64::total_cmp);
    let (cosine, sine) = conic.vectors();
    let reach = conic.radii[0].max(conic.radii[1]);
    Ok(cuts.windows(2).any(|pair| {
        if (pair[1] - pair[0]) * reach <= roundoff {
            return false;
        }
        let (s, c) = (from + f64::midpoint(pair[0], pair[1])).sin_cos();
        let middle = [
            conic.center[0] + c * cosine[0] + s * sine[0],
            conic.center[1] + c * cosine[1] + s * sine[1],
        ];
        !on_boundary(middle) && inside(middle)
    }))
}

fn interior_line_trees(
    curves: &[Edge],
    on_boundary: impl Fn([f64; 2]) -> bool,
    inside: impl Fn([f64; 2]) -> bool,
    roundoff: f64,
    budget: &mut Budget,
) -> Mapping<bool> {
    let mut vertices: Vec<[f64; 2]> = Vec::new();
    let mut segments = BTreeSet::new();
    budget.work(curves.len().checked_mul(curves.len()).ok_or(BUDGET_LOSS)?)?;
    for line in curves {
        if text(&line.geometry, "kind")? != "line" {
            if [line.a, line.b]
                .into_iter()
                .any(|p| !on_boundary(p) && inside(p))
            {
                return Ok(false);
            }
            continue;
        }
        let delta = [line.b[0] - line.a[0], line.b[1] - line.a[1]];
        let length = distance(line.a, line.b);
        if length <= roundoff {
            continue;
        }
        let mut cuts = vec![0.0, 1.0];
        for other in curves {
            for p in [other.a, other.b] {
                if on_segment(line, p) {
                    cuts.push(
                        (dot([p[0] - line.a[0], p[1] - line.a[1]], delta) / (length * length))
                            .clamp(0.0, 1.0),
                    );
                }
            }
            if text(&other.geometry, "kind")? == "line" {
                if let Ok(LineContact::Crossing(t)) = line_contact(line, other) {
                    cuts.push(t.clamp(0.0, 1.0));
                }
            }
        }
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|a, b| (*a - *b).abs() * length <= roundoff);
        for pair in cuts.windows(2) {
            let at = |t: f64| [line.a[0] + t * delta[0], line.a[1] + t * delta[1]];
            let mid = at(f64::midpoint(pair[0], pair[1]));
            if on_boundary(mid) || !inside(mid) {
                continue;
            }
            let mut ends = Vec::new();
            for t in pair {
                let p = at(*t);
                budget.work(vertices.len().max(1))?;
                let index = match vertices.iter().position(|v| distance(*v, p) <= roundoff) {
                    Some(i) => i,
                    None => {
                        vertices.push(p);
                        vertices.len() - 1
                    }
                };
                ends.push(index);
            }
            let [a, b] = ends.as_slice() else {
                return Err(BUDGET_LOSS.into());
            };
            if a != b {
                segments.insert(((*a).min(*b), (*a).max(*b)));
            }
        }
    }
    let mut parent: Vec<_> = (0..vertices.len()).collect();
    for &(a, b) in &segments {
        let old = parent[b];
        let new = parent[a];
        budget.work(parent.len())?;
        for root in &mut parent {
            if *root == old {
                *root = new;
            }
        }
    }
    let mut counts = BTreeMap::<usize, (usize, usize, usize)>::new();
    for (i, p) in vertices.iter().enumerate() {
        let row = counts.entry(parent[i]).or_default();
        row.0 += 1;
        row.2 += usize::from(on_boundary(*p));
    }
    for &(a, _) in &segments {
        counts.entry(parent[a]).or_default().1 += 1;
    }
    Ok(counts
        .values()
        .all(|&(v, e, attachments)| e < v && attachments <= 1))
}

fn vertex_order(vertex: &Value) -> Mapping<Option<usize>> {
    if vertex.get("disambiguationData").is_none() {
        return Ok(None);
    }
    let [order] = rows(vertex, "disambiguationData")? else {
        return Err("the sketch-region intersection trimming is not supported yet".into());
    };
    if text(order, "disambiguationType")? != "ORDER" {
        return Err("the sketch-region intersection trimming is not supported yet".into());
    }
    match order.get("order").and_then(Value::as_u64) {
        Some(0) => Ok(Some(0)),
        Some(1) => Ok(Some(1)),
        _ => Err("the sketch-region intersection trimming is not supported yet".into()),
    }
}

/// A vertex that ends the kept part of a stored line: the fraction of the line at which it lies
/// and the other sketch curves that pass through it.
struct Join {
    param: f64,
    curves: Vec<String>,
}

/// The kept part of a stored line and the vertices at its two ends, the one at the lower
/// fraction first.
struct LineTrim {
    range: [f64; 2],
    joins: [Join; 2],
}

/// The part of a stored line that a region boundary keeps. The two `INTERSECT` vertices of the
/// boundary edge each lie where the line meets another sketch curve; the kept interval runs
/// between them, as fractions of the stored segment from its start to its end.
fn line_interval(
    edge: &Value,
    native: &str,
    source: &str,
    line: &Edge,
    solved: &SolvedSketch,
    peers: &BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>>,
    crossing_order_assumed: &mut bool,
) -> Mapping<LineTrim> {
    let refused = "the sketch-region intersection trimming is not supported yet";
    let [data] = rows(edge, "disambiguationData")? else {
        return Err(refused.into());
    };
    if text(data, "disambiguationType")? != "TOPOLOGY" {
        return Err(refused.into());
    }
    let [first, second] = rows(data, "entities")? else {
        return Err(refused.into());
    };
    let delta = [line.b[0] - line.a[0], line.b[1] - line.a[1]];
    let len_sq = delta[0] * delta[0] + delta[1] * delta[1];
    let length = len_sq.sqrt();
    if length == 0.0 || !length.is_finite() {
        return Err("the sketch-region intersection is not a solved line crossing".into());
    }
    let slack = parameter_slack(line.a.into_iter().chain(line.b), length);
    let mut sides = Vec::new();
    let mut parameters = Vec::new();
    let mut vertices = Vec::new();
    for vertex in [first, second] {
        let [vertex, side] = vertex.as_array().map(Vec::as_slice).ok_or(refused)? else {
            return Err(refused.into());
        };
        let side = side
            .as_i64()
            .filter(|s| matches!(s, -1 | 1))
            .ok_or(refused)?;
        kind(vertex, "VERTEX", "INTERSECT")?;
        if operation(vertex, ".imprint")? != native {
            return Err(refused.into());
        }
        let curves = rows(vertex, "derivedFrom")?;
        if curves.len() < 2 {
            return Err("the sketch-region intersection vertex names fewer than two curves".into());
        }
        let mut names = Vec::with_capacity(curves.len());
        for curve in curves {
            kind(curve, "EDGE", "SKETCH_ENTITY")?;
            if operation(curve, ".wireOp")? != native {
                return Err(refused.into());
            }
            names.push(text(curve, "sketchEntityId")?);
        }
        if names.iter().filter(|name| **name == source).count() != 1 {
            return Err(refused.into());
        }
        let mut partners = Vec::with_capacity(names.len() - 1);
        for name in names.iter().filter(|name| **name != source) {
            if partners.iter().any(|(seen, _)| seen == name) {
                return Err("the sketch-region intersection vertex repeats a curve".into());
            }
            let other_entity = solved
                .entity(&id("entity", &format!("{native}/{name}")))
                .ok_or("a sketch-region trimming curve has no solved geometry")?;
            if other_entity.construction {
                return Err("a sketch-region boundary selects construction geometry".into());
            }
            let mut other = Edge::new(other_entity.id.clone(), &other_entity.wire(&solved.id))?;
            if let Some(edge_peers) = peers.get(&other.id) {
                other.tangent_peers.clone_from(edge_peers);
            }
            partners.push((*name, other));
        }
        let all_lines = partners
            .iter()
            .map(|(_, other)| text(&other.geometry, "kind").map(|kind| kind == "line"))
            .collect::<Mapping<Vec<bool>>>()?
            .into_iter()
            .all(|is_line| is_line);
        let param = if all_lines {
            let mut common: Option<f64> = None;
            let mut parallel = Vec::new();
            for (_, other) in &partners {
                match line_contact(line, other)? {
                    LineContact::Crossing(t) => match common {
                        Some(seen) if (seen - t).abs() > slack => {
                            return Err(
                                "the sketch-region intersection curves do not meet at one point"
                                    .into(),
                            );
                        }
                        _ => common = Some(common.unwrap_or(t)),
                    },
                    LineContact::Parallel => parallel.push(other),
                }
            }
            let t = common.ok_or("the sketch-region intersection is not a solved line crossing")?;
            let point = [line.a[0] + t * delta[0], line.a[1] + t * delta[1]];
            if !parallel.into_iter().all(|other| on_segment(other, point)) {
                return Err(
                    "the sketch-region intersection curves do not meet at one point".into(),
                );
            }
            t
        } else {
            let mut ts: Vec<f64> = Vec::new();
            let mut parallel = Vec::new();
            let mut seeded = false;
            for (_, other) in &partners {
                let mut found: Vec<f64> = Vec::new();
                let points = if text(&other.geometry, "kind")? == "line" {
                    match line_contact(line, other)? {
                        LineContact::Crossing(t) => {
                            vec![[line.a[0] + t * delta[0], line.a[1] + t * delta[1]]]
                        }
                        LineContact::Parallel => {
                            parallel.push(other);
                            continue;
                        }
                    }
                } else {
                    intersections(line, other)?
                };
                for pt in points {
                    let mut t = dot([pt[0] - line.a[0], pt[1] - line.a[1]], delta) / len_sq;
                    if t.abs() <= slack {
                        t = 0.0;
                    } else if (t - 1.0).abs() <= slack {
                        t = 1.0;
                    }
                    if (-slack..=1.0 + slack).contains(&t)
                        && found.iter().all(|prev| (t - prev).abs() > slack)
                    {
                        found.push(t);
                    }
                }
                if seeded {
                    ts.retain(|t| found.iter().any(|other| (t - other).abs() <= slack));
                } else {
                    ts = found;
                    seeded = true;
                }
            }
            ts.retain(|t| {
                let point = [line.a[0] + t * delta[0], line.a[1] + t * delta[1]];
                parallel.iter().all(|other| on_segment(other, point))
            });
            ts.sort_by(f64::total_cmp);
            let order = vertex_order(vertex)?;
            match (ts.as_slice(), order) {
                ([], _) if partners.len() > 1 => {
                    return Err(
                        "the sketch-region intersection curves do not meet at one point".into(),
                    )
                }
                ([], _) => {
                    return Err(
                        "the sketch-region intersection is not a solved line crossing".into(),
                    )
                }
                ([t], None) => *t,
                ([_], Some(_)) => {
                    return Err("the sketch-region intersection order is ambiguous".into());
                }
                ([_, _], None) => {
                    return Err("the sketch-region intersection order is ambiguous".into());
                }
                ([t0, t1], Some(index)) => {
                    if (t1 - t0).abs() <= slack {
                        return Err("the sketch-region intersection order is ambiguous".into());
                    }
                    if names.first().copied() != Some(source) {
                        *crossing_order_assumed = true;
                    }
                    if index == 0 {
                        *t0
                    } else {
                        *t1
                    }
                }
                _ => return Err(refused.into()),
            }
        };
        sides.push(side);
        parameters.push(param);
        vertices.push(Join {
            param,
            curves: partners
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect(),
        });
    }
    if sides.first() == sides.last() {
        return Err(refused.into());
    }
    let [one, two] = parameters.as_slice() else {
        return Err(refused.into());
    };
    if (two - one).abs() <= slack {
        return Err("the sketch-region intersection interval is ambiguous".into());
    }
    let [first, second] = <[Join; 2]>::try_from(vertices).map_err(|_| refused)?;
    let joins = if first.param <= second.param {
        [first, second]
    } else {
        [second, first]
    };
    Ok(LineTrim {
        range: [one.min(*two), one.max(*two)],
        joins,
    })
}

/// How a stored line meets another stored line.
enum LineContact {
    /// The fraction of the first line at which they cross; a meeting at an end of the first line
    /// is taken as that end. The other line is crossed inside its own stored segment.
    Crossing(f64),
    /// The lines have no single crossing point.
    Parallel,
}

fn line_contact(line: &Edge, other: &Edge) -> Mapping<LineContact> {
    let refused = "the sketch-region intersection is not a solved line crossing";
    let direction = [line.b[0] - line.a[0], line.b[1] - line.a[1]];
    let across = [other.b[0] - other.a[0], other.b[1] - other.a[1]];
    let offset = [other.a[0] - line.a[0], other.a[1] - line.a[1]];
    let determinant = cross(direction, across);
    let along = cross(offset, across);
    let beside = cross(offset, direction);
    if ![determinant, along, beside].iter().all(|n| n.is_finite()) {
        return Err(refused.into());
    }
    let extent = line
        .a
        .into_iter()
        .chain(line.b)
        .chain(other.a)
        .chain(other.b);
    let length = direction[0]
        .hypot(direction[1])
        .min(across[0].hypot(across[1]));
    if length == 0.0 {
        return Err(refused.into());
    }
    if determinant == 0.0 {
        return Ok(LineContact::Parallel);
    }
    let slack = parameter_slack(extent, length);
    let mut parameters = [along / determinant, beside / determinant];
    for parameter in &mut parameters {
        if *parameter < -slack || *parameter > 1.0 + slack {
            return Err(refused.into());
        }
        if parameter.abs() <= slack {
            *parameter = 0.0;
        } else if (*parameter - 1.0).abs() <= slack {
            *parameter = 1.0;
        }
    }
    Ok(LineContact::Crossing(parameters[0]))
}

/// Whether `point` lies on the stored segment of `line`, within the slack of that segment.
fn on_segment(line: &Edge, point: [f64; 2]) -> bool {
    let direction = [line.b[0] - line.a[0], line.b[1] - line.a[1]];
    let length = direction[0].hypot(direction[1]);
    if length == 0.0 || !length.is_finite() {
        return false;
    }
    let slack = parameter_slack(line.a.into_iter().chain(line.b).chain(point), length);
    let offset = [point[0] - line.a[0], point[1] - line.a[1]];
    let along = dot(offset, direction) / (length * length);
    cross(direction, offset).abs() / length <= slack * length
        && (-slack..=1.0 + slack).contains(&along)
}

struct ConicTrimEnv<'a, 'b> {
    solved: &'a SolvedSketch,
    inputs: &'a topology::Inputs<'b>,
    peers: &'a BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>>,
}

fn conic_interval(
    edge: &Value,
    native: &str,
    source: &str,
    base: &Edge,
    env: &ConicTrimEnv<'_, '_>,
    crossing_order_assumed: &mut bool,
) -> Mapping<[f64; 2]> {
    let &ConicTrimEnv {
        solved,
        inputs,
        peers,
    } = env;
    let refused = "the sketch-region intersection trimming is not supported yet";
    let entity = inputs.sketch_entity(native, source)?;
    let bt_entity = text(entity, "btType")?;
    if !matches!(bt_entity, "BTMSketchCurve-4" | "BTMSketchCurveSegment-155") {
        return Err(refused.into());
    }
    let geometry = entity.get("geometry").ok_or(refused)?;
    let bt_geom = text(geometry, "btType")?;
    let is_ellipse = match bt_geom {
        "BTCurveGeometryEllipse-1189" => true,
        "BTCurveGeometryCircle-115" => false,
        _ => return Err(refused.into()),
    };
    let cx = super::coordinate(geometry, "xCenter")? * 1000.0;
    let cy = super::coordinate(geometry, "yCenter")? * 1000.0;
    let (x_dir, y_dir) = if geometry.get("xDir").is_some() || geometry.get("yDir").is_some() {
        (
            super::coordinate(geometry, "xDir")?,
            super::coordinate(geometry, "yDir")?,
        )
    } else if !is_ellipse {
        (1.0, 0.0)
    } else {
        return Err(refused.into());
    };
    if x_dir == 0.0 && y_dir == 0.0 {
        return Err("the conic axis has no resolved direction".into());
    }
    let angle = y_dir.atan2(x_dir);
    let major = super::number(geometry, "radius")? * 1000.0;
    let minor = if is_ellipse {
        super::number(geometry, "minorRadius")? * 1000.0
    } else {
        major
    };
    let clockwise = geometry.get("clockwise").and_then(Value::as_bool) == Some(true);
    let sign = if clockwise { -1.0 } else { 1.0 };
    let coord_extent = cx.abs().max(cy.abs()).max(major.max(minor)).max(1.0);
    let angular_tol = ROUNDOFF_FACTOR * f64::EPSILON * (1.0 + coord_extent / major.min(minor));
    let [data] = rows(edge, "disambiguationData")? else {
        return Err(refused.into());
    };
    if text(data, "disambiguationType")? != "TOPOLOGY" {
        return Err(refused.into());
    }
    let [first_vertex, second_vertex] = rows(data, "entities")? else {
        return Err(refused.into());
    };
    let mut start = None;
    let mut end = None;
    for vertex in [first_vertex, second_vertex] {
        let [vertex, side] = vertex.as_array().map(Vec::as_slice).ok_or(refused)? else {
            return Err(refused.into());
        };
        kind(vertex, "VERTEX", "INTERSECT")?;
        if operation(vertex, ".imprint")? != native {
            return Err(refused.into());
        }
        let [first, second] = rows(vertex, "derivedFrom")? else {
            return Err(refused.into());
        };
        let mut names = Vec::with_capacity(2);
        for curve in [first, second] {
            kind(curve, "EDGE", "SKETCH_ENTITY")?;
            if operation(curve, ".wireOp")? != native {
                return Err(refused.into());
            }
            names.push(text(curve, "sketchEntityId")?);
        }
        let partner_id = match names.as_slice() {
            [a, b] if *a == source && *b != source => *b,
            [a, b] if *b == source && *a != source => *a,
            _ => return Err(refused.into()),
        };
        let order = vertex_order(vertex)?;
        let partner_raw = inputs.sketch_entity(native, partner_id)?;
        if partner_raw.get("isConstruction").and_then(Value::as_bool) == Some(true) {
            return Err("a sketch-region boundary selects construction geometry".into());
        }
        let chord = super::sketch::geometry(partner_raw)?;
        let project_ellipse = |point: [f64; 2]| -> Mapping<(f64, f64)> {
            let dx = point[0] - cx;
            let dy = point[1] - cy;
            let norm_u = (angle.cos() * dx + angle.sin() * dy) / major;
            let norm_v = (-angle.sin() * dx + angle.cos() * dy) / minor;
            let residual = (norm_u * norm_u + norm_v * norm_v - 1.0).abs();
            if !residual.is_finite()
                || residual
                    > ROUNDOFF_FACTOR * f64::EPSILON * (1.0 + coord_extent / major.min(minor))
            {
                return Err(
                    "the sketch-region intersection is not a solved ellipse endpoint".into(),
                );
            }
            Ok((norm_u, norm_v))
        };
        let mut pts = if chord.kind() == "line" {
            let line_start = chord.at("start")?;
            let line_end = chord.at("end")?;
            if distance([line_start.u, line_start.v], [line_end.u, line_end.v])
                <= ROUNDOFF_FACTOR * f64::EPSILON * coord_extent
            {
                project_ellipse([line_start.u, line_start.v])?;
                vec![[line_start.u, line_start.v]]
            } else if is_ellipse && order.is_some() {
                let points = [[line_start.u, line_start.v], [line_end.u, line_end.v]];
                for point in points {
                    project_ellipse(point)?;
                }
                points.to_vec()
            } else {
                let partner_entity = solved
                    .entity(&id("entity", &format!("{native}/{partner_id}")))
                    .ok_or("a sketch-region trimming curve has no solved geometry")?;
                let mut partner =
                    Edge::new(partner_entity.id.clone(), &partner_entity.wire(&solved.id))?;
                if let Some(edge_peers) = peers.get(&partner.id) {
                    partner.tangent_peers.clone_from(edge_peers);
                }
                intersections(base, &partner)?
            }
        } else {
            let partner_entity = solved
                .entity(&id("entity", &format!("{native}/{partner_id}")))
                .ok_or("a sketch-region trimming curve has no solved geometry")?;
            if partner_entity.construction {
                return Err("a sketch-region boundary selects construction geometry".into());
            }
            let mut partner =
                Edge::new(partner_entity.id.clone(), &partner_entity.wire(&solved.id))?;
            if let Some(edge_peers) = peers.get(&partner.id) {
                partner.tangent_peers.clone_from(edge_peers);
            }
            intersections(base, &partner)?
        };
        if pts.is_empty() {
            return Err("the sketch-region intersection is not a solved ellipse endpoint".into());
        }
        let mut params = Vec::with_capacity(pts.len());
        for point in pts.drain(..) {
            let (norm_u, norm_v) = project_ellipse(point)?;
            let angle_param = (sign * norm_v.atan2(norm_u)).rem_euclid(std::f64::consts::TAU);
            if params.iter().all(|prev: &f64| {
                let gap = (angle_param - prev)
                    .abs()
                    .min(std::f64::consts::TAU - (angle_param - prev).abs());
                gap > angular_tol
            }) {
                params.push(angle_param);
            }
        }
        params.sort_by(f64::total_cmp);
        let parameter = match (params.as_slice(), order) {
            ([], _) => {
                return Err(
                    "the sketch-region intersection is not a solved ellipse endpoint".into(),
                )
            }
            ([only], None) => *only,
            ([_], Some(_)) => {
                return Err("the sketch-region intersection order is ambiguous".into());
            }
            ([a, b], Some(index)) => {
                if (b - a).abs() <= angular_tol {
                    return Err("the sketch-region intersection order is ambiguous".into());
                }
                *crossing_order_assumed = true;
                if index == 0 {
                    *a
                } else {
                    *b
                }
            }
            ([_, _], None) => {
                return Err("the sketch-region intersection order is ambiguous".into());
            }
            _ => return Err(refused.into()),
        };
        let target = match side.as_i64() {
            Some(1) => &mut start,
            Some(-1) => &mut end,
            _ => return Err(refused.into()),
        };
        if target.replace(parameter).is_some() {
            return Err(refused.into());
        }
    }
    let (start, end) = (start.ok_or(refused)?, end.ok_or(refused)?);
    if !is_ellipse {
        let tau = std::f64::consts::TAU;
        let world = |native_p: f64| (angle + sign * native_p).rem_euclid(tau);
        let (ws, we) = (world(start), world(end));
        let (mut from, mut to) = if clockwise { (we, ws) } else { (ws, we) };
        if (to - from).abs() <= angular_tol || (tau - (to - from).abs()).abs() <= angular_tol {
            return Err("the sketch-region intersection interval is ambiguous".into());
        }
        if to < from {
            to += tau;
        }
        if !base.closed {
            let [orig_from, orig_to] = base.range;
            let k = ((orig_from - from) / tau).ceil();
            from += k * tau;
            to += k * tau;
            if from - tau >= orig_from - angular_tol {
                from -= tau;
                to -= tau;
            }
            if (from - orig_from).abs() <= angular_tol {
                from = orig_from;
            }
            if (to - orig_to).abs() <= angular_tol {
                to = orig_to;
            }
            if from < orig_from - angular_tol || to > orig_to + angular_tol || to <= from {
                return Err(
                    "the sketch-region intersection is not a solved ellipse endpoint".into(),
                );
            }
        }
        return Ok([from, to]);
    }
    let (start, mut end) = if clockwise {
        (-end, -start)
    } else {
        (start, end)
    };
    if (end - start).abs() <= angular_tol {
        return Err("the sketch-region intersection interval is ambiguous".into());
    }
    if end < start {
        end += std::f64::consts::TAU;
    }
    if (end - start).abs() <= angular_tol {
        return Err("the sketch-region intersection interval is ambiguous".into());
    }
    let axes = EllipseAxes {
        angle,
        radii: [major, minor],
        range: Some([start, end]),
    };
    Ok(axes.major_first().range.unwrap_or([start, end]))
}

pub(super) fn curve_endpoints(entity: &SolvedEntity) -> Mapping<[[f64; 2]; 2]> {
    let edge = Edge::new(
        entity.id.clone(),
        &json!({"geometry": entity.geometry.json()}),
    )?;
    Ok([edge.a, edge.b])
}

struct Edge {
    id: SketchEntityId,
    a: [f64; 2],
    b: [f64; 2],
    range: [f64; 2],
    closed: bool,
    geometry: Value,
    side: i64,
    tangent_peers: BTreeSet<SketchEntityId>,
}

impl Edge {
    fn new(id: SketchEntityId, entity: &Value) -> Mapping<Self> {
        let geometry = entity
            .get("geometry")
            .ok_or("a sketch-region curve has no geometry")?;
        let point = |key| -> Mapping<[f64; 2]> {
            let point = geometry
                .get(key)
                .ok_or("a sketch-region endpoint is missing")?;
            Ok([super::number(point, "u")?, super::number(point, "v")?])
        };
        let (a, b, range, closed) = match text(geometry, "kind")? {
            "line" => {
                let a = point("start")?;
                let b = point("end")?;
                (a, b, [0.0, 1.0], false)
            }
            kind @ ("circle" | "arc") => {
                let [cx, cy] = point("center")?;
                let radius = super::number(geometry, "radius")?;
                let from = if kind == "circle" {
                    0.0
                } else {
                    super::number(geometry, "start_angle")?
                };
                let mut to = if kind == "circle" {
                    std::f64::consts::TAU
                } else {
                    super::number(geometry, "end_angle")?
                };
                if to < from {
                    to += std::f64::consts::TAU;
                }
                let at = |t: f64| [cx + radius * t.cos(), cy + radius * t.sin()];
                let a = at(from);
                let b = if kind == "circle" { a } else { at(to) };
                (a, b, [from, to], kind == "circle")
            }
            "ellipse" => {
                let [cx, cy] = point("center")?;
                let major = super::number(geometry, "major_radius")?;
                let minor = super::number(geometry, "minor_radius")?;
                let angle = super::number(geometry, "major_angle")?;
                let bounds = geometry.get("bounds").filter(|v| !v.is_null());
                let (from, to) = if let Some(bounds) = bounds {
                    let bounds = bounds.as_array().ok_or("ellipse bounds are missing")?;
                    let from = bounds
                        .first()
                        .and_then(Value::as_f64)
                        .ok_or("ellipse start is missing")?;
                    let to = bounds
                        .get(1)
                        .and_then(Value::as_f64)
                        .ok_or("ellipse end is missing")?;
                    (from, to)
                } else {
                    (0.0, std::f64::consts::TAU)
                };
                let at = |t: f64| {
                    [
                        cx + major * angle.cos() * t.cos() - minor * angle.sin() * t.sin(),
                        cy + major * angle.sin() * t.cos() + minor * angle.cos() * t.sin(),
                    ]
                };
                let a = at(from);
                let b = if bounds.is_none() { a } else { at(to) };
                (a, b, [from, to], bounds.is_none())
            }
            _ => {
                return Err(
                    "the sketch-region source curve has no resolved boundary parameter range"
                        .into(),
                )
            }
        };
        if a.iter().chain(&b).chain(&range).any(|n| !n.is_finite()) {
            return Err("the sketch-region boundary exceeds the finite range".into());
        }
        if text(geometry, "kind")? != "line"
            && !(range[1] > range[0] && range[1] - range[0] <= std::f64::consts::TAU)
        {
            return Err("the sketch-region curve interval is missing or exceeds one turn".into());
        }
        Ok(Self {
            id,
            a,
            b,
            range,
            closed,
            geometry: geometry.clone(),
            side: 1,
            tangent_peers: BTreeSet::new(),
        })
    }

    fn trim_conic(&mut self, [from, to]: [f64; 2]) {
        let Some(conic) = self.conic().ok().flatten() else {
            return;
        };
        let (a, b) = conic.vectors();
        let at = |t: f64| {
            [
                conic.center[0] + a[0] * t.cos() + b[0] * t.sin(),
                conic.center[1] + a[1] * t.cos() + b[1] * t.sin(),
            ]
        };
        let (orig_from, orig_to) = (self.range[0], self.range[1]);
        let start = if !self.closed && from == orig_from {
            self.a
        } else {
            at(from)
        };
        let end = if !self.closed && to == orig_to {
            self.b
        } else {
            at(to)
        };
        self.a = start;
        self.b = end;
        self.range = [from, to];
        self.closed = false;
    }

    fn trim_line(&mut self, [from, to]: [f64; 2]) {
        let at = |t: f64| {
            if t == 0.0 {
                self.a
            } else if t == 1.0 {
                self.b
            } else {
                [
                    self.a[0] + t * (self.b[0] - self.a[0]),
                    self.a[1] + t * (self.b[1] - self.a[1]),
                ]
            }
        };
        let (a, b) = (at(from), at(to));
        self.a = a;
        self.b = b;
        self.range = [from, to];
    }

    fn boundary(&self, reversed: bool) -> RingUse {
        RingUse {
            entity: self.id.clone(),
            interval: self.range,
            reversed,
        }
    }
}
fn isolated(edge: &Edge, loops: &Loops, budget: &mut Budget) -> Mapping<bool> {
    let [from, to] = edge.range;
    if !(matches!(text(&edge.geometry, "kind")?, "line")
        || to > from && to - from < std::f64::consts::TAU)
    {
        return Ok(false);
    }
    for other in loops
        .rings
        .iter()
        .flat_map(|ring| ring.edges.iter().map(|(e, _)| e))
        .chain(&loops.open)
    {
        if std::ptr::eq(edge, other) {
            continue;
        }
        budget.work(1)?;
        if !separated(edge, other)? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn attach_tangencies(
    sketch: &str,
    edges: &mut [Edge],
    sketches: &[SolvedSketch],
    budget: &mut Budget,
) -> Mapping<()> {
    budget.work(
        relation_count(sketches)
            .checked_add(edges.len())
            .ok_or(BUDGET_LOSS)?,
    )?;
    let mut peers: BTreeMap<SketchEntityId, BTreeSet<SketchEntityId>> = BTreeMap::new();
    let Some(solved) = sketch::find(sketches, sketch) else {
        return Ok(());
    };
    for relation in &solved.relations {
        let sketch::Relation::Tangent { first, second } = &relation.relation else {
            continue;
        };
        for (edge, peer) in [(first, second), (second, first)] {
            peers.entry(edge.clone()).or_default().insert(peer.clone());
        }
    }
    for edge in edges {
        if let Some(peers) = peers.get(&edge.id) {
            budget.work(peers.len())?;
            edge.tangent_peers = peers.clone();
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Conic {
    center: [f64; 2],
    radii: [f64; 2],
    axis: [f64; 2],
}

impl Conic {
    fn vectors(self) -> ([f64; 2], [f64; 2]) {
        let [a, b] = self.radii;
        let [c, s] = self.axis;
        ([a * c, a * s], [-b * s, b * c])
    }

    fn normalize(self, [point_x, point_y]: [f64; 2]) -> [f64; 2] {
        let [a, b] = self.radii;
        let [c, s] = self.axis;
        [
            (c * point_x + s * point_y) / a,
            (-s * point_x + c * point_y) / b,
        ]
    }
}

impl Edge {
    fn conic(&self) -> Mapping<Option<Conic>> {
        let g = &self.geometry;
        if text(g, "kind")? == "line" {
            return Ok(None);
        }
        let center = g.get("center").ok_or("the region carrier has no center")?;
        let center = [super::number(center, "u")?, super::number(center, "v")?];
        let (a, b, angle) = if text(g, "kind")? == "ellipse" {
            (
                super::number(g, "major_radius")?,
                super::number(g, "minor_radius")?,
                super::number(g, "major_angle")?,
            )
        } else {
            let radius = super::number(g, "radius")?;
            (radius, radius, 0.0)
        };
        if a <= 0.0 || b <= 0.0 {
            return Err("conic radii that are not positive are not supported yet".into());
        }
        Ok(Some(Conic {
            center,
            radii: [a, b],
            axis: [angle.cos(), angle.sin()],
        }))
    }

    fn projection(&self, axis: [f64; 2], conic: Option<Conic>) -> [f64; 2] {
        let Some(conic) = conic else {
            let a = dot(self.a, axis);
            let b = dot(self.b, axis);
            return if a.is_finite() && b.is_finite() {
                [a.min(b), a.max(b)]
            } else {
                [f64::NEG_INFINITY, f64::INFINITY]
            };
        };
        let (cosine, sine) = conic.vectors();
        let [lo, hi] = trig_bounds(dot(cosine, axis), dot(sine, axis), self.chart());
        let center = dot(conic.center, axis);
        [center + lo, center + hi]
    }

    fn chart(&self) -> [f64; 2] {
        let [from, to] = self.range;
        let start = from.sin().atan2(from.cos());
        [start, start + (to - from)]
    }

    fn separation_axis(&self, conic: Option<Conic>) -> Option<[f64; 2]> {
        let Some(conic) = conic else {
            let [ax, ay] = self.a;
            let [bx, by] = self.b;
            return Some([ay - by, bx - ax]);
        };
        if self.closed {
            return None;
        }
        let [from, to] = self.chart();
        let middle = (from + to) * 0.5;
        let [a, b] = conic.radii;
        let [c, s] = conic.axis;
        let normal_x = middle.cos() / a;
        let normal_y = middle.sin() / b;
        Some([c * normal_x - s * normal_y, s * normal_x + c * normal_y])
    }
}

fn dot([x, y]: [f64; 2], [u, v]: [f64; 2]) -> f64 {
    x * u + y * v
}
fn trig_bounds(c: f64, s: f64, [from, to]: [f64; 2]) -> [f64; 2] {
    let amplitude = c.hypot(s);
    if ![c, s, from, to, amplitude].iter().all(|v| v.is_finite()) {
        return [f64::NEG_INFINITY, f64::INFINITY];
    }
    let span = to - from;
    if !(span > 0.0 && span < std::f64::consts::TAU) {
        return [-amplitude, amplitude];
    }
    let a = c * from.cos() + s * from.sin();
    let b = c * to.cos() + s * to.sin();
    if !a.is_finite() || !b.is_finite() {
        return [f64::NEG_INFINITY, f64::INFINITY];
    }
    let mut low = a.min(b);
    let mut high = a.max(b);
    let tolerance =
        ROUNDOFF_FACTOR * f64::EPSILON * from.abs().max(to.abs()).max(std::f64::consts::TAU);
    let phase = s.atan2(c);
    for (angle, maximum) in [(phase, true), (phase + std::f64::consts::PI, false)] {
        let offset = (angle - from).rem_euclid(std::f64::consts::TAU);
        if offset <= span + tolerance || std::f64::consts::TAU - offset <= tolerance {
            if maximum {
                high = amplitude;
            } else {
                low = -amplitude;
            }
        }
    }
    [low, high]
}

fn separated(a: &Edge, b: &Edge) -> Mapping<bool> {
    let ca = a.conic()?;
    let cb = b.conic()?;
    let scale =
        a.a.into_iter()
            .chain(a.b)
            .chain(b.a)
            .chain(b.b)
            .chain(
                ca.into_iter()
                    .chain(cb)
                    .flat_map(|c| c.center.into_iter().chain(c.radii)),
            )
            .map(f64::abs)
            .fold(1.0_f64, f64::max);
    let roundoff = ROUNDOFF_FACTOR * f64::EPSILON * scale;
    for axis in [
        Some([1.0, 0.0]),
        Some([0.0, 1.0]),
        a.separation_axis(ca),
        b.separation_axis(cb),
    ]
    .into_iter()
    .flatten()
    {
        let [x, y] = axis;
        let length = x.hypot(y);
        if !length.is_finite() || length == 0.0 {
            continue;
        }
        let axis = [x / length, y / length];
        let [al, ah] = a.projection(axis, ca);
        let [bl, bh] = b.projection(axis, cb);
        if [al, ah, bl, bh].iter().all(|v| v.is_finite())
            && (al > bh + roundoff || bl > ah + roundoff)
        {
            return Ok(true);
        }
    }
    if let (Some(conic), None) | (None, Some(conic)) = (ca, cb) {
        let line = if ca.is_none() { a } else { b };
        let offset = conic.normalize([line.a[0] - conic.center[0], line.a[1] - conic.center[1]]);
        let delta = conic.normalize([line.b[0] - line.a[0], line.b[1] - line.a[1]]);
        let qa = dot(delta, delta);
        let qb = 2.0 * dot(offset, delta);
        let qc = dot(offset, offset) - 1.0;
        let uncertainty = ROUNDOFF_FACTOR
            * f64::EPSILON
            * (qb * qb + 4.0 * qa * qc.abs()).max(1.0)
            * (1.0 + scale / conic.radii[0].min(conic.radii[1]));
        if (qb * qb - 4.0 * qa * qc).abs() <= uncertainty {
            return Ok(false);
        }
    }
    if let (Some(ca), Some(cb)) = (ca, cb) {
        for (edge, source, target) in [(a, ca, cb), (b, cb, ca)] {
            if conic_separated(edge, source, target, scale) {
                return Ok(true);
            }
        }
    }
    if let (Some(ca), Some(cb)) = (ca, cb) {
        let same_center = distance(ca.center, cb.center) <= roundoff;
        let same_radii = (ca.radii[0] - cb.radii[0]).abs() <= roundoff
            && (ca.radii[1] - cb.radii[1]).abs() <= roundoff;
        let both_circular = circular(ca) && circular(cb);
        let same_axis = both_circular
            || (ca.axis[0] - cb.axis[0]).hypot(ca.axis[1] - cb.axis[1])
                <= ROUNDOFF_FACTOR * f64::EPSILON
            || (ca.axis[0] + cb.axis[0]).hypot(ca.axis[1] + cb.axis[1])
                <= ROUNDOFF_FACTOR * f64::EPSILON;
        if same_center && same_radii && same_axis {
            return Ok(false);
        }
    }
    if ca.is_none() && cb.is_none() {
        let da = [a.b[0] - a.a[0], a.b[1] - a.a[1]];
        let db = [b.b[0] - b.a[0], b.b[1] - b.a[1]];
        let da_len = da[0].hypot(da[1]);
        let db_len = db[0].hypot(db[1]);
        if cross(da, db).abs() <= ROUNDOFF_FACTOR * f64::EPSILON * da_len * db_len {
            return Ok(false);
        }
    }
    Ok(intersections(a, b)?.is_empty())
}
fn conic_separated(edge: &Edge, source: Conic, target: Conic, scale: f64) -> bool {
    let [x, y] = source.center;
    let [cx, cy] = target.center;
    let [u0, v0] = target.normalize([x - cx, y - cy]);
    let (cosine, sine) = source.vectors();
    let [uc, vc] = target.normalize(cosine);
    let [us, vs] = target.normalize(sine);
    let constant = u0 * u0 + v0 * v0 + (uc * uc + vc * vc + us * us + vs * vs) * 0.5;
    let c1 = 2.0 * (u0 * uc + v0 * vc);
    let s1 = 2.0 * (u0 * us + v0 * vs);
    let c2 = (uc * uc + vc * vc - us * us - vs * vs) * 0.5;
    let s2 = uc * us + vc * vs;
    let [from, to] = edge.chart();
    let [l1, h1] = trig_bounds(c1, s1, [from, to]);
    let [l2, h2] = trig_bounds(c2, s2, [2.0 * from, 2.0 * to]);
    let [major, minor] = target.radii;
    let magnitude = (constant.abs() + c1.hypot(s1) + c2.hypot(s2)).max(1.0);
    let tolerance = ROUNDOFF_FACTOR * f64::EPSILON * magnitude * (1.0 + scale / major.min(minor));
    let low = constant + l1 + l2;
    let high = constant + h1 + h2;
    [low, high, tolerance].iter().all(|v| v.is_finite())
        && (low > 1.0 + tolerance || high < 1.0 - tolerance)
}

fn on_curve(edge: &Edge, point: [f64; 2]) -> Mapping<bool> {
    let Some(conic) = edge.conic()? else {
        let delta = [edge.b[0] - edge.a[0], edge.b[1] - edge.a[1]];
        let length = dot(delta, delta);
        if length == 0.0 {
            return Err("a boundary line has no direction".into());
        }
        let t = dot([point[0] - edge.a[0], point[1] - edge.a[1]], delta) / length;
        let slack = parameter_slack(edge.a.into_iter().chain(edge.b).chain(point), length.sqrt());
        return Ok((-slack..=1.0 + slack).contains(&t));
    };
    if edge.closed {
        return Ok(true);
    }
    let [u, v] = conic.normalize([point[0] - conic.center[0], point[1] - conic.center[1]]);
    let offset = (v.atan2(u) - edge.range[0]).rem_euclid(std::f64::consts::TAU);
    let roundoff = ROUNDOFF_FACTOR * f64::EPSILON * std::f64::consts::TAU;
    Ok(offset <= edge.range[1] - edge.range[0] + roundoff
        || std::f64::consts::TAU - offset <= roundoff)
}

fn intersections(a: &Edge, b: &Edge) -> Mapping<Vec<[f64; 2]>> {
    let candidates = if a.tangent_peers.contains(&b.id) || b.tangent_peers.contains(&a.id) {
        if let Some(point) = tangent_contact(a, b)? {
            vec![point]
        } else {
            carrier_intersections(a, b).map_err(|reason| {
                format!(
                    "the {} and {} boundary intersection is unresolved: {reason}",
                    a.geometry
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown"),
                    b.geometry
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("unknown")
                )
            })?
        }
    } else {
        carrier_intersections(a, b).map_err(|reason| {
            format!(
                "the {} and {} boundary intersection is unresolved: {reason}",
                a.geometry
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown"),
                b.geometry
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
            )
        })?
    };
    if candidates.iter().flatten().any(|n| !n.is_finite()) {
        return Err("the analytic boundary intersection exceeds the finite range".into());
    }
    candidates
        .into_iter()
        .filter_map(|point| {
            match on_curve(a, point).and_then(|x| on_curve(b, point).map(|y| x && y)) {
                Ok(true) => Some(Ok(point)),
                Ok(false) => None,
                Err(reason) => Some(Err(reason)),
            }
        })
        .collect()
}
fn circular(conic: Conic) -> bool {
    let [a, b] = conic.radii;
    (a - b).abs() <= ROUNDOFF_FACTOR * f64::EPSILON * (a + b)
}

fn tangent_contact(first: &Edge, second: &Edge) -> Mapping<Option<[f64; 2]>> {
    let roundoff = ROUNDOFF_FACTOR * f64::EPSILON;
    match (first.conic()?, second.conic()?) {
        (Some(conic), None) | (None, Some(conic)) => {
            let line = if first.conic()?.is_none() {
                first
            } else {
                second
            };
            let offset =
                conic.normalize([line.a[0] - conic.center[0], line.a[1] - conic.center[1]]);
            let delta = conic.normalize([line.b[0] - line.a[0], line.b[1] - line.a[1]]);
            let length = dot(delta, delta);
            if length == 0.0 || !length.is_finite() {
                return Err("the stored tangent line has no finite direction".into());
            }
            let t = -dot(offset, delta) / length;
            let normal_distance = cross(offset, delta).abs() / length.sqrt();
            if !t.is_finite()
                || !normal_distance.is_finite()
                || (normal_distance - 1.0).abs() > roundoff * (normal_distance + 1.0)
            {
                return Err(
                    "the stored tangent constraint contradicts its line and conic carriers".into(),
                );
            }
            Ok(Some([
                line.a[0] + t * (line.b[0] - line.a[0]),
                line.a[1] + t * (line.b[1] - line.a[1]),
            ]))
        }
        (Some(ca), Some(cb)) if circular(ca) && circular(cb) => {
            let delta = [cb.center[0] - ca.center[0], cb.center[1] - ca.center[1]];
            let center_distance = delta[0].hypot(delta[1]);
            let first_radius = ca.radii[0];
            let second_radius = cb.radii[0];
            if center_distance == 0.0 || !center_distance.is_finite() {
                return Err("the stored tangent circles have no distinct finite centers".into());
            }
            let tolerance = roundoff * (center_distance + first_radius + second_radius);
            let external = (center_distance - first_radius - second_radius).abs() <= tolerance;
            let internal =
                (center_distance - (first_radius - second_radius).abs()).abs() <= tolerance;
            if external == internal {
                return Err("the stored tangent constraint contradicts its circle carriers".into());
            }
            let along = if external || first_radius > second_radius {
                first_radius
            } else {
                -first_radius
            };
            Ok(Some([
                ca.center[0] + along * delta[0] / center_distance,
                ca.center[1] + along * delta[1] / center_distance,
            ]))
        }
        _ => Ok(None),
    }
}
fn carrier_intersections(first: &Edge, second: &Edge) -> Mapping<Vec<[f64; 2]>> {
    let candidates = match (first.conic()?, second.conic()?) {
        (None, None) => {
            let da = [first.b[0] - first.a[0], first.b[1] - first.a[1]];
            let db = [second.b[0] - second.a[0], second.b[1] - second.a[1]];
            let offset = [second.a[0] - first.a[0], second.a[1] - first.a[1]];
            let da_len = da[0].hypot(da[1]);
            let db_len = db[0].hypot(db[1]);
            let scale = first
                .a
                .into_iter()
                .chain(first.b)
                .chain(second.a)
                .chain(second.b)
                .map(f64::abs)
                .fold(1.0_f64, f64::max);
            let roundoff = ROUNDOFF_FACTOR * f64::EPSILON * scale;
            let determinant = cross(da, db);
            let first_numerator = cross(offset, db);
            let second_numerator = cross(offset, da);
            if ![determinant, first_numerator, second_numerator]
                .iter()
                .all(|n| n.is_finite())
            {
                return Err("the analytic line intersection exceeds the finite range".into());
            }
            if determinant.abs() <= ROUNDOFF_FACTOR * f64::EPSILON * da_len * db_len {
                if da_len > 0.0 && cross(offset, da).abs() <= roundoff * da_len {
                    return Err("the analytic boundary lines overlap or touch".into());
                }
                Vec::new()
            } else {
                let t = first_numerator / determinant;
                let u = second_numerator / determinant;
                if !t.is_finite() || !u.is_finite() {
                    return Err(
                        "the analytic line intersection parameters exceed the finite range".into(),
                    );
                }
                let conditioning = 1.0 + offset[0].hypot(offset[1]) / determinant.abs();
                let slack_t = ROUNDOFF_FACTOR * f64::EPSILON * conditioning * db[0].hypot(db[1]);
                let slack_u = ROUNDOFF_FACTOR * f64::EPSILON * conditioning * da[0].hypot(da[1]);
                if (-slack_t..=1.0 + slack_t).contains(&t)
                    && (-slack_u..=1.0 + slack_u).contains(&u)
                {
                    vec![[first.a[0] + t * da[0], first.a[1] + t * da[1]]]
                } else {
                    Vec::new()
                }
            }
        }
        (Some(conic), None) | (None, Some(conic)) => {
            let line = if first.conic()?.is_none() {
                first
            } else {
                second
            };
            let offset =
                conic.normalize([line.a[0] - conic.center[0], line.a[1] - conic.center[1]]);
            let delta = conic.normalize([line.b[0] - line.a[0], line.b[1] - line.a[1]]);
            let slack = ROUNDOFF_FACTOR * f64::EPSILON;
            super::intersection::roots(&[
                dot(offset, offset) - 1.0,
                2.0 * dot(offset, delta),
                dot(delta, delta),
            ])?
            .into_iter()
            .filter(|t| (-slack..=1.0 + slack).contains(t))
            .map(|t| {
                [
                    line.a[0] + t * (line.b[0] - line.a[0]),
                    line.a[1] + t * (line.b[1] - line.a[1]),
                ]
            })
            .collect()
        }
        (Some(source), Some(target)) => {
            let offset = target.normalize([
                source.center[0] - target.center[0],
                source.center[1] - target.center[1],
            ]);
            let (cosine, sine) = source.vectors();
            let cosine_local = target.normalize(cosine);
            let sine_local = target.normalize(sine);
            let x = [
                offset[0] + cosine_local[0],
                2.0 * sine_local[0],
                offset[0] - cosine_local[0],
            ];
            let y = [
                offset[1] + cosine_local[1],
                2.0 * sine_local[1],
                offset[1] - cosine_local[1],
            ];
            let square = |[p0, p1, p2]: [f64; 3]| {
                [
                    p0 * p0,
                    2.0 * p0 * p1,
                    p1 * p1 + 2.0 * p0 * p2,
                    2.0 * p1 * p2,
                    p2 * p2,
                ]
            };
            let xx = square(x);
            let yy = square(y);
            let mut coefficients: Vec<f64> = Vec::with_capacity(5);
            let mut scale = 1.0_f64;
            for ((xs, ys), unit) in xx.into_iter().zip(yy).zip([1.0, 0.0, 2.0, 0.0, 1.0]) {
                coefficients.push(xs + ys - unit);
                scale = scale.max(xs.abs() + ys.abs() + unit);
            }
            if coefficients
                .iter()
                .all(|c| c.abs() <= ROUNDOFF_FACTOR * f64::EPSILON * scale)
            {
                return Err("the analytic intersection carriers coincide".into());
            }
            let at = |angle: f64| {
                [
                    source.center[0] + cosine[0] * angle.cos() + sine[0] * angle.sin(),
                    source.center[1] + cosine[1] * angle.cos() + sine[1] * angle.sin(),
                ]
            };
            // tan(theta/2) omits theta=pi. The leading coefficient is the value of
            // that chart seam; a seam within roundoff of zero is zero.
            let seam = dot([x[2], y[2]], [x[2], y[2]]) - 1.0;
            let on_seam = seam.abs()
                <= ROUNDOFF_FACTOR * f64::EPSILON * (dot([x[2], y[2]], [x[2], y[2]]) + 1.0);
            if on_seam {
                coefficients[4] = 0.0;
            }
            let mut points: Vec<_> = super::intersection::roots(&coefficients)?
                .into_iter()
                .map(|t| at(2.0 * t.atan()))
                .collect();
            if on_seam {
                points.push(at(std::f64::consts::PI));
            }
            points
        }
    };
    Ok(candidates)
}

/// Roundoff of a line parameter that a point at `extent` from the origin sets, in units of the
/// line length. A contact the parameter misses by less than this stays a contact.
fn parameter_slack(coordinates: impl IntoIterator<Item = f64>, length: f64) -> f64 {
    let extent = coordinates
        .into_iter()
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    ROUNDOFF_FACTOR * f64::EPSILON * (1.0 + extent / length)
}

fn cross([a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    a * d - b * c
}

fn distance([a, b]: [f64; 2], [c, d]: [f64; 2]) -> f64 {
    (a - c).hypot(b - d)
}

fn boundary_roundoff(edges: &[Edge]) -> f64 {
    ROUNDOFF_FACTOR
        * f64::EPSILON
        * edges
            .iter()
            .flat_map(|e| e.a.into_iter().chain(e.b))
            .map(f64::abs)
            .fold(1.0_f64, f64::max)
}
fn region(mut edges: Vec<Edge>) -> Mapping<TrimmedRegion> {
    let roundoff = boundary_roundoff(&edges);
    let mut rings = Vec::new();
    while let Some(first) = edges.pop() {
        let reverse = first.side < 0;
        let start = if reverse { first.b } else { first.a };
        let mut end = if reverse { first.a } else { first.b };
        let mut closed = first.closed;
        let mut boundary = vec![(first, reverse)];
        while !closed {
            let candidates: Vec<_> = edges
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.closed)
                .filter(|(_, e)| distance(end, if e.side < 0 { e.b } else { e.a }) <= roundoff)
                .map(|(i, _)| i)
                .collect();
            let [index] = candidates.as_slice() else {
                return Err("the directed sketch-region boundary is open or ambiguous".into());
            };
            let edge = edges.remove(*index);
            let reverse = edge.side < 0;
            end = if reverse { edge.a } else { edge.b };
            boundary.push((edge, reverse));
            closed = distance(start, end) <= roundoff;
        }
        let ring = Ring { edges: boundary };
        admit_ring(&ring, roundoff)?;
        rings.push(ring);
    }
    let mut outer_indices = Vec::new();
    for (index, ring) in rings.iter().enumerate() {
        if ring.counterclockwise()? {
            outer_indices.push(index);
        }
    }
    let [outer_index] = outer_indices.as_slice() else {
        return Err("the directed sketch region needs one outer loop".into());
    };
    let outer = rings.remove(*outer_index);
    for (i, hole) in rings.iter().enumerate() {
        admit_separate_rings(&outer, hole)?;
        if !outer.contains(hole.edges.first().ok_or("empty hole")?.0.a)? {
            return Err("the sketch-region hole lies outside its outer boundary".into());
        }
        for other in &rings[..i] {
            admit_separate_rings(other, hole)?;
            if other.contains(hole.edges.first().ok_or("empty hole")?.0.a)?
                || hole.contains(other.edges.first().ok_or("empty hole")?.0.a)?
            {
                return Err("the selected sketch-region holes are nested".into());
            }
        }
    }
    Ok(TrimmedRegion {
        outer: outer.boundary(),
        holes: rings.iter().map(Ring::boundary).collect(),
    })
}
fn admit_separate_rings(a: &Ring, b: &Ring) -> Mapping<()> {
    for (first, _) in &a.edges {
        for (second, _) in &b.edges {
            if !separated(first, second)? {
                return Err(
                    "the sketch-region loops intersect or their separation is unresolved".into(),
                );
            }
        }
    }
    Ok(())
}
fn admit_ring(ring: &Ring, roundoff: f64) -> Mapping<()> {
    for (i, (edge, _)) in ring.edges.iter().enumerate() {
        if !edge.closed && distance(edge.a, edge.b) <= roundoff {
            return Err("the sketch-region boundary contains a degenerate edge".into());
        }
        for (j, (other, _)) in ring.edges[..i].iter().enumerate() {
            let adjacent = i == j + 1 || j == 0 && i + 1 == ring.edges.len();
            if separated(edge, other)? {
                continue;
            }
            if !adjacent || !endpoint_contact(edge, other, roundoff)? {
                return Err(
                    "the sketch-region boundary intersects or its intersection is unresolved"
                        .into(),
                );
            }
        }
    }
    Ok(())
}
fn endpoint_contact(first: &Edge, second: &Edge, roundoff: f64) -> Mapping<bool> {
    let endpoint = |point| {
        [first.a, first.b]
            .iter()
            .any(|first| distance(*first, point) <= roundoff)
            && [second.a, second.b]
                .iter()
                .any(|second| distance(*second, point) <= roundoff)
    };
    match (first.conic()?, second.conic()?) {
        (None, None) => {
            let first_delta = [first.b[0] - first.a[0], first.b[1] - first.a[1]];
            let second_delta = [second.b[0] - second.a[0], second.b[1] - second.a[1]];
            let determinant = cross(first_delta, second_delta);
            if determinant.abs()
                <= roundoff
                    * first_delta[0]
                        .hypot(first_delta[1])
                        .max(second_delta[0].hypot(second_delta[1]))
            {
                let shared = [first.a, first.b].into_iter().any(endpoint);
                let axis = usize::from(first_delta[0].abs() < first_delta[1].abs());
                let [a, b, c, d] = [first.a, first.b, second.a, second.b].map(|point| {
                    if axis == 0 {
                        point[0]
                    } else {
                        point[1]
                    }
                });
                let low = a.min(b).max(c.min(d));
                let high = a.max(b).min(c.max(d));
                return Ok(shared && high - low <= roundoff);
            }
            let offset = [second.a[0] - first.a[0], second.a[1] - first.a[1]];
            let parameter = cross(offset, second_delta) / determinant;
            Ok(endpoint([
                first.a[0] + parameter * first_delta[0],
                first.a[1] + parameter * first_delta[1],
            ]))
        }
        (Some(_), None) | (None, Some(_)) => {
            Ok(intersections(first, second)?.into_iter().all(endpoint))
        }
        (Some(ca), Some(cb)) => {
            let same_center = distance(ca.center, cb.center) <= roundoff;
            let same_radii = (ca.radii[0] - cb.radii[0]).abs() <= roundoff
                && (ca.radii[1] - cb.radii[1]).abs() <= roundoff;
            let both_circular = circular(ca) && circular(cb);
            let same_axis = both_circular
                || (ca.axis[0] - cb.axis[0]).hypot(ca.axis[1] - cb.axis[1])
                    <= ROUNDOFF_FACTOR * f64::EPSILON
                || (ca.axis[0] + cb.axis[0]).hypot(ca.axis[1] + cb.axis[1])
                    <= ROUNDOFF_FACTOR * f64::EPSILON;
            if !(same_center && same_radii && same_axis) || first.closed || second.closed {
                return Ok(intersections(first, second)?.into_iter().all(endpoint));
            }
            let tau = std::f64::consts::TAU;
            let a_span = first.range[1] - first.range[0];
            let b_span = second.range[1] - second.range[0];
            let offset = (second.range[0] - first.range[0]).rem_euclid(tau);
            let tolerance = ROUNDOFF_FACTOR * f64::EPSILON * tau;
            Ok(offset >= a_span - tolerance && offset + b_span <= tau + tolerance)
        }
    }
}
fn ray_heights(y: f64, ay: f64, by: f64) -> (f64, f64) {
    let tolerance = ROUNDOFF_FACTOR * f64::EPSILON * ay.abs().max(by.abs()).max(y.abs()).max(1.0);
    let height = |v: f64| {
        if (v - y).abs() <= tolerance {
            0.0
        } else {
            v - y
        }
    };
    (height(ay), height(by))
}

fn ray_crosses_segment([x, y]: [f64; 2], [ax, ay]: [f64; 2], [bx, by]: [f64; 2]) -> bool {
    let (da, db) = ray_heights(y, ay, by);
    (da > 0.0) != (db > 0.0) && ax - da * (bx - ax) / (db - da) > x
}

struct Ring {
    edges: Vec<(Edge, bool)>,
}

impl Ring {
    fn boundary(&self) -> Vec<RingUse> {
        self.edges.iter().map(|(e, r)| e.boundary(*r)).collect()
    }

    /// The boundary uses in the requested sense about the sketch normal. A ring
    /// stored in the other sense is traversed backwards: the edge order reverses
    /// and every use flips.
    fn oriented(&self, counterclockwise: bool) -> Mapping<Vec<RingUse>> {
        if self.counterclockwise()? == counterclockwise {
            return Ok(self.boundary());
        }
        Ok(self
            .edges
            .iter()
            .rev()
            .map(|(e, r)| e.boundary(!*r))
            .collect())
    }

    fn counterclockwise(&self) -> Mapping<bool> {
        let mut turns = 0.0;
        let mut previous = None;
        let mut first = None;
        let angle = |a: [f64; 2], b: [f64; 2]| -> Mapping<f64> {
            let normalize = |[x, y]: [f64; 2]| -> Mapping<[f64; 2]> {
                let scale = x.abs().max(y.abs());
                if !scale.is_finite() || scale == 0.0 {
                    return Err("the stored curve has no finite tangent direction".into());
                }
                Ok([x / scale, y / scale])
            };
            let a = normalize(a)?;
            let b = normalize(b)?;
            Ok(cross(a, b).atan2(dot(a, b)))
        };
        for (edge, reverse) in &self.edges {
            let (mut start, mut end, mut turn) = if let Some(conic) = edge.conic()? {
                let (a, b) = conic.vectors();
                let tangent = |t: f64| {
                    [
                        -a[0] * t.sin() + b[0] * t.cos(),
                        -a[1] * t.sin() + b[1] * t.cos(),
                    ]
                };
                let [from, to] = edge.range;
                if to <= from || to - from > std::f64::consts::TAU {
                    return Err("the closed boundary has an unresolved curve direction".into());
                }
                let start = tangent(from);
                let end = tangent(to);
                let turn = if edge.closed {
                    std::f64::consts::TAU
                } else {
                    angle(start, end)?.rem_euclid(std::f64::consts::TAU)
                };
                (start, end, turn)
            } else {
                let tangent = [edge.b[0] - edge.a[0], edge.b[1] - edge.a[1]];
                (tangent, tangent, 0.0)
            };
            if *reverse {
                (start, end) = (end.map(|v| -v), start.map(|v| -v));
                turn = -turn;
            }
            if let Some(previous) = previous {
                turns += angle(previous, start)?;
            } else {
                first = Some(start);
            }
            turns += turn;
            previous = Some(end);
        }
        turns += angle(
            previous.ok_or("empty closed boundary")?,
            first.ok_or("empty closed boundary")?,
        )?;
        if !turns.is_finite() || turns.abs() < std::f64::consts::PI {
            return Err("the closed boundary has an unresolved curve direction".into());
        }
        Ok(turns > 0.0)
    }

    fn contains(&self, [point_x, point_y]: [f64; 2]) -> Mapping<bool> {
        let mut crossings = 0;
        for (edge, _) in &self.edges {
            let geometry = &edge.geometry;
            if text(geometry, "kind")? == "line" {
                let [ax, ay] = edge.a;
                let [bx, by] = edge.b;
                if ray_crosses_segment([point_x, point_y], [ax, ay], [bx, by]) {
                    crossings += 1;
                }
                continue;
            }
            let center = geometry
                .get("center")
                .ok_or("the region carrier has no center")?;
            let cx = super::number(center, "u")?;
            let cy = super::number(center, "v")?;
            let (major_radius, minor_radius, angle) = if text(geometry, "kind")? == "ellipse" {
                (
                    super::number(geometry, "major_radius")?,
                    super::number(geometry, "minor_radius")?,
                    super::number(geometry, "major_angle")?,
                )
            } else {
                let radius = super::number(geometry, "radius")?;
                (radius, radius, 0.0)
            };
            let ax = major_radius * angle.cos();
            let ay = major_radius * angle.sin();
            let bx = -minor_radius * angle.sin();
            let by = minor_radius * angle.cos();
            let radius = ay.hypot(by);
            let level = (point_y - cy) / radius;
            if level.abs() > 1.0 || edge.closed && level.abs() == 1.0 {
                continue;
            }
            let phase = by.atan2(ay);
            let [from, to] = edge.range;
            let mut stops = vec![from];
            let pi = std::f64::consts::PI;
            let first = from + (phase - from).rem_euclid(pi);
            for i in 0..3 {
                let parameter = first + f64::from(i) * pi;
                if parameter > from && parameter < to {
                    stops.push(parameter);
                }
            }
            stops.push(to);
            for pair in stops.windows(2) {
                let [lo, hi] = pair else {
                    continue;
                };
                let [_, start_y] = edge.a;
                let [_, end_y] = edge.b;
                let ya = if *lo == from {
                    start_y
                } else {
                    cy + ay * lo.cos() + by * lo.sin()
                };
                let yb = if *hi == to {
                    end_y
                } else {
                    cy + ay * hi.cos() + by * hi.sin()
                };
                let (da, db) = ray_heights(point_y, ya, yb);
                if (da > 0.0) == (db > 0.0) || da == 0.0 && *lo != from || db == 0.0 && *hi != to {
                    continue;
                }
                let rising = yb > ya;
                let parameter = if rising {
                    phase - level.acos()
                } else {
                    phase + level.acos()
                };
                if cx + ax * parameter.cos() + bx * parameter.sin() > point_x {
                    crossings += 1;
                }
            }
        }
        Ok(crossings % 2 == 1)
    }
}
fn source_loops(sketch: &str, sketches: &[SolvedSketch], budget: &mut Budget) -> Mapping<Loops> {
    let mut edges = Vec::new();
    budget.work(entity_count(sketches))?;
    if let Some(solved) = sketch::find(sketches, sketch) {
        for entity in &solved.entities {
            if entity.construction {
                continue;
            }
            let wire = entity.wire(&solved.id);
            if entity.geometry.kind() == "point" {
                continue;
            }
            edges.push(Edge::new(entity.id.clone(), &wire)?);
        }
    }
    attach_tangencies(sketch, &mut edges, sketches, budget)?;
    let scale = edges
        .iter()
        .flat_map(|e| e.a.into_iter().chain(e.b))
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    let roundoff = ROUNDOFF_FACTOR * f64::EPSILON * scale;
    let mut rings = Vec::new();
    let mut open = Vec::new();
    while let Some(first) = edges.pop() {
        let start = first.a;
        let mut end = first.b;
        let mut closed = first.closed || distance(start, end) <= roundoff;
        let mut members = vec![(first, false)];
        while !closed {
            budget.work(edges.len())?;
            let candidates: Vec<_> = edges
                .iter()
                .enumerate()
                .filter(|(_, e)| !e.closed)
                .flat_map(|(i, e)| {
                    [
                        (i, false, distance(end, e.a)),
                        (i, true, distance(end, e.b)),
                    ]
                })
                .filter(|(_, _, gap)| *gap <= roundoff)
                .collect();
            let [(index, reverse, _)] = candidates.as_slice() else {
                if candidates.is_empty() {
                    break;
                }
                return Err(TIED_LOOPS.into());
            };
            let edge = edges.remove(*index);
            end = if *reverse { edge.a } else { edge.b };
            members.push((edge, *reverse));
            closed = distance(start, end) <= roundoff;
        }
        let retraced_lines = members.len() < 3
            && members
                .iter()
                .all(|(edge, _)| edge.geometry.get("kind").and_then(Value::as_str) == Some("line"));
        if closed && !retraced_lines {
            let ring = Ring { edges: members };
            budget.work(
                ring.edges
                    .len()
                    .checked_mul(ring.edges.len())
                    .ok_or(BUDGET_LOSS)?,
            )?;
            admit_ring(&ring, roundoff)?;
            rings.push(ring);
        } else {
            open.extend(members.into_iter().map(|(edge, _)| edge));
        }
    }
    Ok(Loops { rings, open })
}

fn push_cut(cuts: &mut [Vec<[f64; 2]>], line: usize, point: [f64; 2]) -> Mapping<()> {
    cuts.get_mut(line).ok_or(BUDGET_LOSS)?.push(point);
    Ok(())
}

/// The number of bounded faces of the arrangement of the non-construction sketch lines. Lines split
/// where another line crosses, meets or overlaps them. The net must be one connected piece in which
/// each line piece bounds a face. A net with a line piece that bounds no face can join an inner
/// loop to an outer loop, and the face of the inner loop then lies inside another face.
fn tied_line_faces(sketch: &str, sketches: &[SolvedSketch], budget: &mut Budget) -> Mapping<usize> {
    let mut segments: Vec<([f64; 2], [f64; 2])> = Vec::new();
    budget.work(entity_count(sketches))?;
    if let Some(solved) = sketch::find(sketches, sketch) {
        for entity in &solved.entities {
            if entity.construction || entity.geometry.kind() == "point" {
                continue;
            }
            let edge = Edge::new(entity.id.clone(), &entity.wire(&solved.id))?;
            if text(&edge.geometry, "kind")? != "line" {
                return Err(
                    "tied source loops that include a curve other than a line are not supported yet"
                        .into(),
                );
            }
            segments.push((edge.a, edge.b));
        }
    }
    let scale = segments
        .iter()
        .flat_map(|(start, end)| start.iter().chain(end))
        .map(|n| n.abs())
        .fold(1.0_f64, f64::max);
    let roundoff = ROUNDOFF_FACTOR * f64::EPSILON * scale;
    let count = segments.len();
    budget.work(count.checked_mul(count).ok_or(BUDGET_LOSS)?)?;
    let sub = |p: [f64; 2], q: [f64; 2]| [p[0] - q[0], p[1] - q[1]];
    let mut cuts: Vec<Vec<[f64; 2]>> = segments
        .iter()
        .map(|(start, end)| vec![*start, *end])
        .collect();
    for (i, &(start, end)) in segments.iter().enumerate() {
        let along = sub(end, start);
        if along[0].hypot(along[1]) <= roundoff {
            return Err("a tied source loop has a line of zero length".into());
        }
        for (j, &(other_start, other_end)) in segments.iter().enumerate().skip(i + 1) {
            let across = sub(other_end, other_start);
            let (along_length, across_length) =
                (along[0].hypot(along[1]), across[0].hypot(across[1]));
            if across_length <= roundoff {
                return Err("a tied source loop has a line of zero length".into());
            }
            let det = cross(along, across);
            if det.abs() <= ROUNDOFF_FACTOR * f64::EPSILON * along_length * across_length {
                if cross(along, sub(other_start, start)).abs() / along_length > roundoff {
                    continue;
                }
                let within =
                    |origin: [f64; 2], direction: [f64; 2], length: f64, point: [f64; 2]| {
                        let gap = sub(point, origin);
                        cross(direction, gap).abs() / length <= roundoff
                            && (-roundoff..=length + roundoff)
                                .contains(&(dot(gap, direction) / length))
                    };
                for p in [other_start, other_end] {
                    if within(start, along, along_length, p) {
                        push_cut(&mut cuts, i, p)?;
                    }
                }
                for p in [start, end] {
                    if within(other_start, across, across_length, p) {
                        push_cut(&mut cuts, j, p)?;
                    }
                }
                continue;
            }
            let offset = sub(other_start, start);
            let at = cross(offset, across) / det;
            let other_at = cross(offset, along) / det;
            let (slack_t, slack_s) = (roundoff / along_length, roundoff / across_length);
            if at < -slack_t
                || at > 1.0 + slack_t
                || other_at < -slack_s
                || other_at > 1.0 + slack_s
            {
                continue;
            }
            let point = if at.abs() <= slack_t {
                start
            } else if (at - 1.0).abs() <= slack_t {
                end
            } else if other_at.abs() <= slack_s {
                other_start
            } else if (other_at - 1.0).abs() <= slack_s {
                other_end
            } else {
                [start[0] + at * along[0], start[1] + at * along[1]]
            };
            push_cut(&mut cuts, i, point)?;
            push_cut(&mut cuts, j, point)?;
        }
    }
    let mut vertices: Vec<[f64; 2]> = Vec::new();
    let mut nets: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (&(start, end), points) in segments.iter().zip(&mut cuts) {
        let along = sub(end, start);
        points.sort_by(|p, q| dot(sub(*p, start), along).total_cmp(&dot(sub(*q, start), along)));
        let mut previous: Option<usize> = None;
        for &point in points.iter() {
            budget.work(vertices.len().max(1))?;
            let index = match vertices
                .iter()
                .position(|known| distance(*known, point) <= roundoff)
            {
                Some(index) => index,
                None => {
                    vertices.push(point);
                    vertices.len() - 1
                }
            };
            if let Some(from) = previous.filter(|from| *from != index) {
                nets.insert((from.min(index), from.max(index)));
            }
            previous = Some(index);
        }
    }
    net_faces(&vertices, &nets, budget)
}

fn net_faces(
    vertices: &[[f64; 2]],
    nets: &BTreeSet<(usize, usize)>,
    budget: &mut Budget,
) -> Mapping<usize> {
    let vertex_count = vertices.len();
    let mut neighbors = vec![Vec::new(); vertices.len()];
    for (rank, &(from, to)) in nets.iter().enumerate() {
        budget.work(vertex_count)?;
        neighbors.get_mut(from).ok_or(BUDGET_LOSS)?.push((to, rank));
        neighbors.get_mut(to).ok_or(BUDGET_LOSS)?.push((from, rank));
    }
    if neighbors.iter().any(|links| links.len() < 2) {
        return Err("a tied source loop has a line end that no other line meets".into());
    }
    // Iterative DFS: a child edge is a bridge if its subtree cannot reach
    // the parent or an earlier ancestor through another edge.
    let mut order = vec![0usize; vertices.len()];
    let mut low = vec![0usize; vertices.len()];
    let mut stack = Vec::new();
    let mut visited = 0;
    let mut first_bridge = nets.len();
    if vertex_count != 0 {
        visited = 1;
        order[0] = 1;
        low[0] = 1;
        stack.push((0usize, None));
    }
    while let Some(&(at, parent)) = stack.last() {
        if let Some((next, rank)) = neighbors[at].pop() {
            if Some((next, rank)) == parent {
                continue;
            }
            if order[next] == 0 {
                visited += 1;
                order[next] = visited;
                low[next] = visited;
                stack.push((next, Some((at, rank))));
            } else {
                low[at] = low[at].min(order[next]);
            }
        } else {
            stack.pop();
            if let Some((parent, rank)) = parent {
                if low[at] > order[parent] {
                    first_bridge = first_bridge.min(rank);
                }
                low[parent] = low[parent].min(low[at]);
            }
        }
    }
    if visited == 0 || visited != vertex_count {
        return Err("tied source loops that form separate nets are not supported yet".into());
    }
    // The original skip-one-link search paid through the first bridge in net order.
    let per_link = nets.len().checked_mul(vertex_count).ok_or(BUDGET_LOSS)?;
    for rank in 0..nets.len() {
        budget.work(per_link)?;
        if rank == first_bridge {
            break;
        }
    }
    if first_bridge < nets.len() {
        return Err(
            "a tied source loop has a line that bounds no face, so a face can be nested in another"
                .into(),
        );
    }
    (nets.len() + 1)
        .checked_sub(vertex_count)
        .ok_or_else(|| "a tied source loop net has no face".into())
}

#[test]
fn tied_net_budget_follows_link_order_even_with_a_single_dfs() {
    let mut budget = Budget {
        work: WORK_LIMIT,
        output: OUTPUT_LIMIT,
        bytes: OUTPUT_BYTES,
        exhausted: false,
    };
    let bridged = BTreeSet::from([(0, 1), (0, 2), (1, 2), (2, 3), (3, 4), (3, 5), (4, 5)]);
    assert!(net_faces(&[[0.0; 2]; 6], &bridged, &mut budget).is_err());
    assert_eq!(budget.work, WORK_LIMIT - 7 * 6 - 4 * 7 * 6);
    let ring = (0..127).map(|i| (i, i + 1)).chain([(0, 127)]).collect();
    budget.work = WORK_LIMIT;
    assert_eq!(
        net_faces(&[[0.0; 2]; 128], &ring, &mut budget).unwrap_err(),
        BUDGET_LOSS
    );
    assert!(budget.exhausted);
}

fn exterior_region(
    sketch: &str,
    witnesses: &[Edge],
    sketches: &[SolvedSketch],
    recovery: &mut Recovery,
) -> Mapping<TrimmedRegion> {
    let refused = "the outside sketch region has no unique enclosing source loop";
    let Recovery { budget, loops } = recovery;
    let topology = loops
        .entry(sketch.to_owned())
        .or_insert_with(|| source_loops(sketch, sketches, budget))
        .as_ref()
        .map_err(Clone::clone)?;
    let rings = &topology.rings;
    let mut candidates = Vec::new();
    for (index, ring) in rings.iter().enumerate() {
        budget.work(
            ring.edges
                .len()
                .checked_mul(witnesses.len())
                .ok_or(BUDGET_LOSS)?,
        )?;
        if ring
            .edges
            .iter()
            .any(|(e, _)| witnesses.iter().any(|w| w.id == e.id))
        {
            continue;
        }
        budget.work(
            ring.edges
                .len()
                .checked_mul(witnesses.len())
                .ok_or(BUDGET_LOSS)?,
        )?;
        if witnesses
            .iter()
            .map(|w| ring.contains(w.a))
            .collect::<Mapping<Vec<_>>>()?
            .iter()
            .all(|v| *v)
        {
            candidates.push(index);
        }
    }
    let [index] = candidates.as_slice() else {
        return Err(refused.into());
    };
    let index = *index;
    let outer = rings.get(index).ok_or(refused)?;
    let mut holes = Vec::new();
    for (i, ring) in rings.iter().enumerate() {
        if i == index {
            continue;
        }
        let point = ring.edges.first().ok_or(refused)?.0.a;
        budget.work(outer.edges.len())?;
        if !outer.contains(point)? {
            continue;
        }
        let mut nested = false;
        for (j, other) in rings.iter().enumerate() {
            budget.work(1)?;
            if j != i && j != index {
                budget.work(
                    other
                        .edges
                        .len()
                        .checked_mul(ring.edges.len())
                        .ok_or(BUDGET_LOSS)?,
                )?;
                budget.work(
                    outer
                        .edges
                        .len()
                        .checked_add(other.edges.len())
                        .ok_or(BUDGET_LOSS)?,
                )?;
                admit_separate_rings(other, ring)?;
                let other_point = other.edges.first().ok_or(refused)?.0.a;
                if outer.contains(other_point)? && other.contains(point)? {
                    nested = true;
                    break;
                }
            }
        }
        if !nested {
            holes.push(ring);
        }
    }
    for edge in &topology.open {
        let mut excluded = false;
        for hole in &holes {
            budget.work(1)?;
            if segment_in_hole(edge, hole)? {
                excluded = true;
                break;
            }
        }
        if !excluded && !isolated(edge, topology, budget)? {
            return Err("the outside sketch region has an open divider whose effect on the selected face is not supported yet".into());
        }
    }
    let boundary_count = std::iter::once(outer)
        .chain(holes.iter().copied())
        .try_fold(0usize, |count, ring| {
            count.checked_add(ring.edges.len()).ok_or(BUDGET_LOSS)
        })?;
    budget.work(
        boundary_count
            .checked_mul(boundary_count)
            .ok_or(BUDGET_LOSS)?,
    )?;
    budget.work(topology.rings.iter().try_fold(0usize, |count, ring| {
        count.checked_add(ring.edges.len()).ok_or(BUDGET_LOSS)
    })?)?;
    let roundoff = ROUNDOFF_FACTOR
        * f64::EPSILON
        * topology
            .rings
            .iter()
            .flat_map(|r| &r.edges)
            .flat_map(|(e, _)| e.a.into_iter().chain(e.b))
            .map(f64::abs)
            .fold(1.0_f64, f64::max);
    admit_ring(outer, roundoff)?;
    for (i, hole) in holes.iter().enumerate() {
        admit_ring(hole, roundoff)?;
        admit_separate_rings(outer, hole)?;
        for other in &holes[..i] {
            admit_separate_rings(other, hole)?;
        }
    }
    for ring in std::iter::once(outer).chain(holes.iter().copied()) {
        for (edge, _) in &ring.edges {
            budget.boundary(edge)?;
        }
    }
    let holes = holes
        .into_iter()
        .map(|hole| hole.oriented(false))
        .collect::<Mapping<Vec<_>>>()?;
    Ok(TrimmedRegion {
        outer: outer.oriented(true)?,
        holes,
    })
}

fn segment_in_hole(edge: &Edge, hole: &Ring) -> Mapping<bool> {
    if text(&edge.geometry, "kind")? != "line" {
        return Ok(false);
    }
    let [(carrier, _)] = hole.edges.as_slice() else {
        return Ok(false);
    };
    if !carrier.closed {
        return Ok(false);
    }
    let geometry = &carrier.geometry;
    let center = geometry
        .get("center")
        .ok_or("the region carrier has no center")?;
    let cx = super::number(center, "u")?;
    let cy = super::number(center, "v")?;
    let (major_radius, minor_radius, angle) = if text(geometry, "kind")? == "ellipse" {
        (
            super::number(geometry, "major_radius")?,
            super::number(geometry, "minor_radius")?,
            super::number(geometry, "major_angle")?,
        )
    } else if text(geometry, "kind")? == "circle" {
        let radius = super::number(geometry, "radius")?;
        (radius, radius, 0.0)
    } else {
        return Ok(false);
    };
    Ok([edge.a, edge.b].iter().all(|[point_x, point_y]| {
        let unit_u = ((point_x - cx) * angle.cos() + (point_y - cy) * angle.sin()) / major_radius;
        let unit_v = (-(point_x - cx) * angle.sin() + (point_y - cy) * angle.cos()) / minor_radius;
        unit_u * unit_u + unit_v * unit_v <= 1.0 + 32.0 * f64::EPSILON
    }))
}

#[cfg(test)]
mod tests;
