// SPDX-License-Identifier: Apache-2.0
//! Source-closed outer Fill inputs and directed planar boundary components.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{index_from_u32, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::numeric::planar::{segments_intersect, strictly_inside_polygon};
use cadmpeg_ir::scalar::OrthonormalFrame3;

use crate::boundary_roles::MAX_PLANAR_BOUNDARY_POINTS;
use crate::native::entity_record::{CatiaEntityRecord, CatiaEntityRecordBody};
use crate::native::paired_records::{entities_by_graph, pair_in_graph};
use crate::native::{CatiaCatalog, CatiaNative, CatiaObjectGraph};
use crate::object_graph::ModelingGraphScope;
use crate::wire::source_frame::{compact, framed, identity};
use crate::wire::tokens::read_catalog_entry;

use super::{geometry, SheetLine, SheetPlan};

const ENDPOINT_TOLERANCE: f64 = 1.0e-6;
const CONTOUR_TOLERANCE: f64 = 1.0e-10;
const RETAIN: &str = "bind outer Fill sheet boundaries";

#[derive(Clone, Copy)]
struct Record<'a, 's> {
    entity: &'a CatiaEntityRecord,
    payload: View<'s>,
    owner: u32,
    key: u32,
}

/// The members of each open body of a graph that a fill has asked for.
type OpenBodies = HashMap<u32, Option<HashSet<(u32, u32)>>>;

struct Graph<'a, 's, 'e> {
    root: &'a CatiaObjectGraph,
    catalog: &'a CatiaCatalog,
    entities: &'e [&'a CatiaEntityRecord],
    source: View<'s>,
}

fn add_to(dst: &mut usize, delta: usize, label: &'static str) -> Result<(), CodecError> {
    *dst = dst
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed(label))?;
    Ok(())
}

fn next_ring_index(index: usize, len: usize) -> Result<usize, CodecError> {
    let next = index
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("outer sheet component index overflow"))?;
    Ok(if next == len { 0 } else { next })
}

fn allocate<T: Clone>(
    ctx: &DecodeContext<'_>,
    count: usize,
    value: T,
) -> Result<Vec<T>, CodecError> {
    ctx.alloc_filled(count, value, RETAIN)
}

fn names<'a>(entity: &CatiaEntityRecord, catalog: &'a CatiaCatalog) -> Option<[&'a str; 2]> {
    let CatiaEntityRecordBody::Nested {
        definition_prefix, ..
    } = &entity.body
    else {
        return None;
    };
    let mut prefix = View::over_retained(definition_prefix);
    prefix.skip(2)?;
    let mut result = [""; 2];
    for name in &mut result {
        let ordinal = read_catalog_entry(&mut prefix)?;
        let entry = catalog.entries.get(index_from_u32(ordinal))?;
        if entry.ordinal != ordinal {
            return None;
        }
        *name = &entry.value;
    }
    prefix.is_empty().then_some(result)
}

fn definition_identity(entity: &CatiaEntityRecord) -> Option<(u32, u32)> {
    entity.definition_class_and_key()
}

impl<'a, 's> Graph<'a, 's, '_> {
    fn schema_index(&self, name: &str) -> Option<u32> {
        let mut entries = self
            .catalog
            .entries
            .iter()
            .filter(|entry| entry.value == name);
        let (Some(entry), None) = (entries.next(), entries.next()) else {
            return None;
        };
        Some(entry.ordinal)
    }

    fn record(&self, id: u32) -> Option<Record<'a, 's>> {
        let (entity, object) = pair_in_graph(self.root, self.entities, id)?;
        let frame = framed(self.source, object.byte_offset, object.byte_len, 9)?;
        let mut children =
            frame
                .unread()
                .windows(2)
                .enumerate()
                .filter_map(|(relative, marker)| {
                    if marker != [0x7c, 0x0a] {
                        return None;
                    }
                    let start = frame.position().checked_add(relative)?;
                    let mut child = frame.child(start, frame.end())?;
                    child.skip(2)?;
                    let length = usize::try_from(child.u32_le()?).ok()?;
                    (length >= 7 && start.checked_add(length) == Some(frame.end()))
                        .then_some((start, child))
                });
        let ((head_end, payload), None) = (children.next()?, children.next()) else {
            return None;
        };
        if payload.window().last() != Some(&0xfe) {
            return None;
        }
        let mut head = frame.child(frame.position(), head_end)?;
        let lead = head.u8()?;
        if !matches!(lead, 0x14 | 0x54) || lead != object.lead || head.u8()? != 1 {
            return None;
        }
        let class = compact(&mut head)?;
        let owner = identity(&mut head)?;
        if lead == 0x54 {
            identity(&mut head)?;
        }
        let (definition_class, key) = definition_identity(entity)?;
        (head.is_empty() && class == definition_class).then_some(Record {
            entity,
            payload,
            owner,
            key,
        })
    }

    fn persistent_members(
        &self,
        ctx: &DecodeContext<'_>,
        payload: &mut View<'_>,
    ) -> Result<Option<Vec<(u32, u32)>>, CodecError> {
        let Some(count) = compact(payload).and_then(|count| count.checked_sub(1)) else {
            return Ok(None);
        };
        let Some(count) = payload.counted(u64::from(count), 6) else {
            return Ok(None);
        };
        if payload.u8() != Some(0x81) {
            return Ok(None);
        }
        let mut members = allocate(ctx, count.get(), (0, 0))?;
        let mut seen = HashSet::new();
        for slot in 0..members.len() {
            let Some(id) = identity(payload) else {
                return Ok(None);
            };
            if payload.u8() != Some(0x80) {
                return Ok(None);
            }
            let Some(key) = payload.u32_le() else {
                return Ok(None);
            };
            let Some(record) = self.record(id) else {
                return Ok(None);
            };
            if record.key != key || !seen.insert(id) {
                return Ok(None);
            }
            members[slot] = (id, key);
        }
        Ok(Some(members))
    }

    /// The members of the open body with the number `owner`, where the body
    /// reads and owns each of them.
    fn open_body_members(
        &self,
        ctx: &DecodeContext<'_>,
        owner: u32,
    ) -> Result<Option<HashSet<(u32, u32)>>, CodecError> {
        let Some(parent) = self.record(owner) else {
            return Ok(None);
        };
        if names(parent.entity, self.catalog) != Some(["GSMTool", "Open_body"]) {
            return Ok(None);
        }
        let mut payload = parent.payload;
        if payload.u8() != Some(0x3b) {
            return Ok(None);
        }
        let Some(members) = self.persistent_members(ctx, &mut payload)? else {
            return Ok(None);
        };
        if payload.u8() != Some(0xfe) || !payload.is_empty() {
            return Ok(None);
        }
        for &(id, _) in &members {
            if self.record(id).is_none_or(|member| member.owner != owner) {
                return Ok(None);
            }
        }
        Ok(Some(members.into_iter().collect()))
    }

    fn parent_contains(
        &self,
        ctx: &DecodeContext<'_>,
        bodies: &mut OpenBodies,
        fill: Record<'_, '_>,
        sketch: Record<'_, '_>,
    ) -> Result<bool, CodecError> {
        if fill.owner != sketch.owner {
            return Ok(false);
        }
        let members = match bodies.entry(fill.owner) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(slot) => slot.insert(self.open_body_members(ctx, fill.owner)?),
        };
        Ok(members.as_ref().is_some_and(|members| {
            members.contains(&(fill.entity.entity_id, fill.key))
                && members.contains(&(sketch.entity.entity_id, sketch.key))
        }))
    }

    fn sketch_members(
        &self,
        ctx: &DecodeContext<'_>,
        sketch: Record<'_, '_>,
    ) -> Result<Option<(Vec<u32>, u32)>, CodecError> {
        let mut payload = sketch.payload;
        if payload.u8() != Some(0x3b) {
            return Ok(None);
        }
        let Some(count) = compact(&mut payload).and_then(|count| count.checked_sub(1)) else {
            return Ok(None);
        };
        let Some(count) = payload.counted(u64::from(count), 2) else {
            return Ok(None);
        };
        let mut members = allocate(ctx, count.get(), 0)?;
        for slot in 0..members.len() {
            if payload.u8() != Some(0x81) {
                return Ok(None);
            }
            let Some(id) = identity(&mut payload) else {
                return Ok(None);
            };
            let Some(member) = self.record(id) else {
                return Ok(None);
            };
            if member.owner != sketch.entity.entity_id || members[..slot].contains(&id) {
                return Ok(None);
            }
            members[slot] = id;
        }
        if payload.u8() != Some(0x81) {
            return Ok(None);
        }
        let Some(mut field) = read_catalog_entry(&mut payload) else {
            return Ok(None);
        };
        if Some(field) == self.schema_index("CurrentCenterLine") {
            let Some(center) = identity(&mut payload) else {
                return Ok(None);
            };
            let Some(center_record) = self.record(center) else {
                return Ok(None);
            };
            let Some(flags) = self.schema_index("MngFlgs") else {
                return Ok(None);
            };
            if !members.contains(&center)
                || names(center_record.entity, self.catalog) != Some(["2DLine", "Line"])
                || !matches!(geometry::flags(center_record.entity, self.catalog, flags), Ok(Some(flags)) if flags & 1 != 0)
            {
                return Ok(None);
            }
            let Some(next) = read_catalog_entry(&mut payload) else {
                return Ok(None);
            };
            field = next;
        }
        if Some(field) != self.schema_index("SolveManager") {
            return Ok(None);
        }
        let Some(solver) = identity(&mut payload).and_then(|id| self.record(id)) else {
            return Ok(None);
        };
        if !members.contains(&solver.entity.entity_id)
            || names(solver.entity, self.catalog) != Some(["SolveManager", "SolveManager"])
            || read_catalog_entry(&mut payload) != self.schema_index("AbsoluteAxis")
        {
            return Ok(None);
        }
        let Some(axis) = identity(&mut payload).and_then(|id| self.record(id)) else {
            return Ok(None);
        };
        if !members.contains(&axis.entity.entity_id)
            || names(axis.entity, self.catalog) != Some(["SketchSupport", "SketchSupport"])
        {
            return Ok(None);
        }
        Ok(Some((members, axis.entity.entity_id)))
    }

    fn line(
        &self,
        record: Record<'_, '_>,
        members: &[u32],
        data: u32,
        sense: u32,
        linear_tolerance: f64,
    ) -> Option<SheetLine> {
        let forward = match geometry::integer(record.entity, self.catalog, sense)? {
            1 => true,
            -1 => false,
            _ => return None,
        };
        let mut payload = record.payload;
        if read_catalog_entry(&mut payload)? != self.schema_index("StartPoint")? {
            return None;
        }
        let start_id = identity(&mut payload)?;
        if read_catalog_entry(&mut payload)? != self.schema_index("EndPoint")? {
            return None;
        }
        let end_id = identity(&mut payload)?;
        if payload.u8()? != 0xfe || !payload.is_empty() || start_id == end_id {
            return None;
        }
        let point = |id| {
            let point = self.record(id)?;
            (members.contains(&id)
                && point.owner == record.owner
                && names(point.entity, self.catalog) == Some(["2DPoint", "Point"]))
            .then(|| geometry::point(point.entity, self.catalog, data))?
        };
        let start = point(start_id)?;
        let end = point(end_id)?;
        let (origin, direction, bounds) = geometry::line(record.entity, self.catalog, data)?;
        for (parameter, point) in bounds.into_iter().zip([start, end]) {
            if (origin.u + parameter * direction.u - point.u)
                .hypot(origin.v + parameter * direction.v - point.v)
                > linear_tolerance
            {
                return None;
            }
        }
        let line = SheetLine {
            source_offset: record.entity.byte_offset,
            start_id,
            end_id,
            start,
            end,
            origin,
            direction,
            interval: bounds,
            forward,
        };
        // An edge takes increasing parameters; a line with decreasing bounds
        // runs from its second point to its first.
        Some(if bounds[0] < bounds[1] {
            line
        } else {
            SheetLine {
                start_id: end_id,
                end_id: start_id,
                start: end,
                end: start,
                interval: [bounds[1], bounds[0]],
                forward: !forward,
                ..line
            }
        })
    }

    fn plan(
        &self,
        ctx: &DecodeContext<'_>,
        bodies: &mut OpenBodies,
        fill: Record<'_, '_>,
        linear_tolerance: f64,
    ) -> Result<Option<SheetPlan>, CodecError> {
        let (Some(boundary), Some(data), Some(sense), Some(flags)) = (
            self.schema_index("Boundary"),
            self.schema_index("DataBloc"),
            self.schema_index("Sense"),
            self.schema_index("MngFlgs"),
        ) else {
            return Ok(None);
        };
        let mut payload = fill.payload;
        if read_catalog_entry(&mut payload) != Some(boundary) {
            return Ok(None);
        }
        let Some(boundaries) = self.persistent_members(ctx, &mut payload)? else {
            return Ok(None);
        };
        let [(sketch_id, _)] = boundaries.as_slice() else {
            return Ok(None);
        };
        if !self.fill_metadata(payload, fill.entity.entity_id) {
            return Ok(None);
        }
        let Some(sketch) = self.record(*sketch_id) else {
            return Ok(None);
        };
        if names(sketch.entity, self.catalog) != Some(["PRTSketch", "Sketch"])
            || !self.parent_contains(ctx, bodies, fill, sketch)?
        {
            return Ok(None);
        }
        let Some((members, axis_id)) = self.sketch_members(ctx, sketch)? else {
            return Ok(None);
        };
        let mut chart = None;
        let mut lines = allocate(ctx, members.len(), None::<SheetLine>)?;
        let mut line_count = 0_usize;
        for id in &members {
            let Some(member) = self.record(*id) else {
                return Ok(None);
            };
            let Some(kind) = names(member.entity, self.catalog) else {
                return Ok(None);
            };
            let Ok(member_flags) = geometry::flags(member.entity, self.catalog, flags) else {
                return Ok(None);
            };
            if member_flags.is_some_and(|flags| flags & 3 != 0)
                && matches!(
                    kind,
                    ["2DLine", "Line"] | ["2DPoint", "Point"] | [_, "ProjectedGeomSet"]
                )
            {
                continue;
            }
            match kind {
                ["SketchSupport", "SketchSupport"] => {
                    if *id != axis_id {
                        return Ok(None);
                    }
                    let Some(value) = geometry::chart(member.entity, self.catalog, data) else {
                        return Ok(None);
                    };
                    if chart.replace(value).is_some() {
                        return Ok(None);
                    }
                }
                ["2DLine", "Line"] => {
                    let Some(line) = self.line(member, &members, data, sense, linear_tolerance)
                    else {
                        return Ok(None);
                    };
                    lines[line_count] = Some(line);
                    add_to(&mut line_count, 1, "outer sheet line count overflow")?;
                }
                ["SolveManager", "SolveManager"]
                | ["2DPoint", "Point"]
                | ["ConstraintDYS", "ConstraintDYS"]
                | ["FeatureFSUR", "FeatureFSUR"] => {}
                _ => return Ok(None),
            }
        }
        let Some((origin, frame, v_axis)) = chart else {
            return Ok(None);
        };
        lines.truncate(line_count);
        let components = components(ctx, &lines)?;
        if components.is_empty() {
            return Ok(None);
        }
        Ok(Some(SheetPlan {
            source_offset: fill.entity.byte_offset,
            origin,
            frame,
            v_axis,
            components,
        }))
    }

    fn fill_metadata(&self, mut payload: View<'_>, fill_id: u32) -> bool {
        let Some(deviation) = self.schema_index("Deviation") else {
            return false;
        };
        let Some(component) = self.schema_index("Component") else {
            return false;
        };
        if read_catalog_entry(&mut payload) != Some(deviation) {
            return false;
        }
        let Some(parameter) = identity(&mut payload) else {
            return false;
        };
        if read_catalog_entry(&mut payload) != Some(component)
            || compact(&mut payload) != Some(2)
            || payload.u8() != Some(0x81)
            || identity(&mut payload) != Some(parameter)
            || payload.u8() != Some(0x81)
            || payload.u8() != Some(0xfe)
            || !payload.is_empty()
        {
            return false;
        }
        self.record(parameter).is_some_and(|record| {
            record.owner == fill_id
                && names(record.entity, self.catalog) == Some(["LENGTH", "Deviation"])
        })
    }
}

fn components(
    ctx: &DecodeContext<'_>,
    lines: &[Option<SheetLine>],
) -> Result<Vec<Vec<SheetLine>>, CodecError> {
    if lines.len() > MAX_PLANAR_BOUNDARY_POINTS {
        return Ok(Vec::new());
    }
    let mut outgoing = std::collections::BTreeMap::new();
    let mut incoming = std::collections::BTreeMap::new();
    for (index, line) in lines.iter().enumerate() {
        if let Some(line) = line {
            let [(start, _), (end, _)] = line.ports();
            cadmpeg_core::decode::insert_unique(&mut outgoing, start, index);
            cadmpeg_core::decode::insert_unique(&mut incoming, end, ());
        }
    }
    let mut seen = allocate(ctx, lines.len(), false)?;
    let mut path = allocate(ctx, lines.len(), 0usize)?;
    let mut result = allocate(ctx, lines.len() / 3, Vec::<SheetLine>::new())?;
    let mut component_count = 0_usize;
    for seed in 0..lines.len() {
        if seen[seed] {
            continue;
        }
        let Some(first) = lines[seed] else { continue };
        let initial = first.ports()[0].0;
        let mut current = seed;
        let mut count = 0_usize;
        let closed = loop {
            if seen[current] {
                break false;
            }
            seen[current] = true;
            path[count] = current;
            add_to(&mut count, 1, "outer sheet path length overflow")?;
            let Some(line) = lines[current] else {
                break false;
            };
            let [(start, _), (end, _)] = line.ports();
            if outgoing.get(&start) != Some(&Some(current))
                || incoming.get(&start) != Some(&Some(()))
            {
                break false;
            }
            if end == initial {
                break count >= 3;
            }
            let Some(&Some(index)) = outgoing.get(&end) else {
                break false;
            };
            current = index;
        };
        if closed {
            let mut component = allocate(ctx, count, first)?;
            for (slot, index) in component.iter_mut().zip(&path[..count]) {
                let Some(line) = lines[*index] else {
                    return Ok(Vec::new());
                };
                *slot = line;
            }
            result[component_count] = component;
            add_to(
                &mut component_count,
                1,
                "outer sheet component count overflow",
            )?;
        }
    }
    result.truncate(component_count);
    if !valid_components(ctx, &result)? {
        result.clear();
    }
    let scale = result
        .iter()
        .flatten()
        .flat_map(|line| [line.start, line.end])
        .chain(
            lines
                .iter()
                .flatten()
                .flat_map(|line| [line.start, line.end]),
        )
        .flat_map(|point| [point.u.abs(), point.v.abs()])
        .fold(1.0, f64::max);
    let tolerance = CONTOUR_TOLERANCE * scale;
    for line in lines.iter().flatten() {
        if result
            .iter()
            .flatten()
            .any(|selected| selected.source_offset == line.source_offset)
        {
            continue;
        }
        for component in &result {
            for (a, b) in component
                .iter()
                .zip(component.iter().cycle().skip(1))
                .take(component.len())
            {
                if segments_intersect(
                    line.start,
                    line.end,
                    a.ports()[0].1,
                    b.ports()[0].1,
                    tolerance,
                ) {
                    return Ok(Vec::new());
                }
            }
        }
    }
    Ok(result)
}

fn valid_components(
    ctx: &DecodeContext<'_>,
    components: &[Vec<SheetLine>],
) -> Result<bool, CodecError> {
    let mut polygons = allocate(ctx, components.len(), Vec::<Point2>::new())?;
    for (polygon, component) in polygons.iter_mut().zip(components) {
        let Some(first) = component.first() else {
            return Ok(false);
        };
        *polygon = allocate(ctx, component.len(), first.ports()[0].1)?;
        for (slot, line) in polygon.iter_mut().zip(component) {
            *slot = line.ports()[0].1;
        }
    }
    let scale = polygons
        .iter()
        .flatten()
        .flat_map(|point| [point.u.abs(), point.v.abs()])
        .fold(1.0, f64::max);
    let coordinate_tolerance = CONTOUR_TOLERANCE * scale;
    let area_tolerance = coordinate_tolerance * scale;
    for (outer, component) in components.iter().enumerate() {
        if cadmpeg_ir::numeric::planar::polygon_area_twice(&polygons[outer])
            .is_none_or(|area| area.get().abs() <= area_tolerance)
        {
            return Ok(false);
        }
        for (left, a) in component.iter().enumerate() {
            let a0 = a.ports()[0].1;
            let next_left = next_ring_index(left, component.len())?;
            let a1 = component[next_left].ports()[0].1;
            if (a1.u - a0.u).hypot(a1.v - a0.v) <= coordinate_tolerance {
                return Ok(false);
            }
            for (other, candidate) in components.iter().enumerate().skip(outer) {
                for (right, b) in candidate.iter().enumerate() {
                    let next_right = next_ring_index(right, candidate.len())?;
                    if outer == other && (left == right || next_left == right || next_right == left)
                    {
                        continue;
                    }
                    let b0 = b.ports()[0].1;
                    let b1 = candidate[next_right].ports()[0].1;
                    if segments_intersect(a0, a1, b0, b1, coordinate_tolerance) {
                        return Ok(false);
                    }
                }
            }
        }
        let next_outer = outer
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("outer sheet component index overflow"))?;
        for (index, other) in components.iter().enumerate().skip(next_outer) {
            let polygon = &polygons[index];
            let reverse = &polygons[outer];
            if strictly_inside_polygon(component[0].ports()[0].1, polygon, coordinate_tolerance)
                || strictly_inside_polygon(other[0].ports()[0].1, reverse, coordinate_tolerance)
            {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub(super) fn plans(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    native: &CatiaNative,
    scope: &ModelingGraphScope,
    linear_tolerance: f64,
) -> Result<(Vec<SheetPlan>, usize), CodecError> {
    if !linear_tolerance.is_finite() || linear_tolerance <= 0.0 {
        return Ok((Vec::new(), 0));
    }
    let linear_tolerance = ENDPOINT_TOLERANCE.min(linear_tolerance);
    let by_graph = entities_by_graph(&native.entity_records);
    let records = |id: &str| by_graph.get(id).into_iter().flatten().copied();
    let mut catalogs = std::collections::BTreeMap::new();
    for item in &native.catalogs {
        cadmpeg_core::decode::insert_unique(&mut catalogs, item.id.as_str(), item);
    }
    let unique_graphs = cadmpeg_core::decode::unique_keys(
        native.object_graphs.iter().map(|graph| graph.id.as_str()),
    );
    let catalog =
        |graph: &CatiaObjectGraph| catalogs.get(graph.catalog.as_deref()?).copied().flatten();
    let fill_count: usize = native
        .object_graphs
        .iter()
        .filter(|graph| scope.contains(&graph.id))
        .filter_map(|graph| catalog(graph).map(|catalog| (graph, catalog)))
        .map(|(graph, catalog)| {
            records(&graph.id)
                .filter(|entity| names(entity, catalog) == Some(["GSMFill", "GSMFill"]))
                .count()
        })
        .try_fold(0_usize, |acc, n| {
            acc.checked_add(n)
                .ok_or_else(|| CodecError::malformed("outer sheet fill count overflow"))
        })?;
    if fill_count == 0 {
        return Ok((Vec::new(), 0));
    }
    let mut result = allocate(
        ctx,
        fill_count,
        SheetPlan {
            source_offset: 0,
            origin: Point3::new(0.0, 0.0, 0.0),
            frame: OrthonormalFrame3::IDENTITY,
            v_axis: Vector3::new(0.0, 1.0, 0.0),
            components: Vec::new(),
        },
    )?;
    let mut count = 0_usize;
    let mut refused = 0_usize;
    for graph in &native.object_graphs {
        if !scope.contains(&graph.id) {
            continue;
        }
        let Some(catalog) = catalog(graph) else {
            continue;
        };
        let graph_fills = records(&graph.id)
            .filter(|entity| names(entity, catalog) == Some(["GSMFill", "GSMFill"]))
            .count();
        if graph_fills == 0 {
            continue;
        }
        if !unique_graphs.contains(graph.id.as_str()) {
            add_to(
                &mut refused,
                graph_fills,
                "outer sheet refused fill count overflow",
            )?;
            continue;
        }
        let Some(graph_view) = framed(source, graph.byte_offset, graph.byte_len, 8) else {
            add_to(
                &mut refused,
                graph_fills,
                "outer sheet refused fill count overflow",
            )?;
            continue;
        };
        let Some(entities) = by_graph.get(graph.id.as_str()) else {
            continue;
        };
        let graph = Graph {
            root: graph,
            catalog,
            entities,
            source: graph_view,
        };
        let mut bodies = OpenBodies::new();
        for entity in graph.entities {
            if names(entity, catalog) != Some(["GSMFill", "GSMFill"]) {
                continue;
            }
            let Some(fill) = graph.record(entity.entity_id) else {
                add_to(&mut refused, 1, "outer sheet refused fill count overflow")?;
                continue;
            };
            if let Some(plan) = graph.plan(ctx, &mut bodies, fill, linear_tolerance)? {
                result[count] = plan;
                add_to(&mut count, 1, "outer sheet plan count overflow")?;
            } else {
                add_to(&mut refused, 1, "outer sheet refused fill count overflow")?;
            }
        }
    }
    result.truncate(count);
    Ok((result, refused))
}

#[cfg(test)]
mod tests;
