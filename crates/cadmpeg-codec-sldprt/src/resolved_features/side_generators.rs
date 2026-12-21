// SPDX-License-Identifier: Apache-2.0
//! The sketch entity that generates a side face of an extrusion, and the
//! blend picks whose path entries it settles (`docs/formats/sldprt.md` §5).
//!
//! The local identifier of a side face joins to its profile line through the
//! `+80` and `+84` words of the profile's 92-byte line records. A record
//! whose `+80` is zero stores in `+84` the identifier of the side face that
//! the next record sweeps; the first record sweeps the one side identifier
//! that no `+84` names. The decoder states nothing for a face the rule does
//! not settle.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::sketch_lists::{curve_list_header, curve_side_tail, CurveSideTail, SketchRecordLists};
use crate::layout::profile_line_side_words as side_words;
use cadmpeg_core::decode::View;

use crate::design_read::nodes::{Profile, Role};
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
use crate::design_read::DesignRead;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

use crate::records::{
    FeatureHistory, FeatureInputGeneratedSurfaceIdentity, FeatureInputLane, HistoryFeatures,
    LineSides, SketchInputEntity, SketchInputKind,
};

/// Distance within which two profile endpoints are one corner, in the units
/// of the sketch.
const EPS_SAME_CORNER: f64 = 1.0e-6;

/// Classes of the `*SurfIdRep_c` family whose first object of a lane is
/// declared inline: the class declaration is followed by the identity's
/// two zero bytes and its first component signature.
const DECLARATION_PREFIX: u64 = 6;
const INLINE_IDENTITY_GAP: u64 = 2;

const SIDE_CLASSES: [&str; 2] = ["moFromSktEntSurfIdRep_c", "moFromSktEnt3IntSurfIdRep_c"];
const END_CLASSES: [&str; 2] = ["moEndFaceSurfIdRep_c", "moEndFace3IntSurfIdRep_c"];

/// Bit 15 of a class tag word (§2.2).
const CLASS_TAG_BIT: u16 = 0x8000;

/// The class each identity-hop tag of a lane names, by the tag's map index
/// (bit 15 clear), by lane id ([`crate::resolved_features::hops::SelectionHops`]).
pub(crate) type LaneTagClasses = HashMap<String, HashMap<u16, String>>;

/// The classes of the instance cells of a lane's generated-surface
/// identities: whether each cell's class is a side-face class, and the
/// offsets of the side-face identities declared inline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SurfaceClasses {
    /// Each classified cell, `true` where its class is a side-face class.
    cells: BTreeMap<u16, bool>,
    /// The offsets of the side-face identities declared inline.
    side_inline: BTreeSet<u64>,
    pub(crate) assumed: bool,
}

impl SurfaceClasses {
    /// The classes of the instance cells of `lane`.
    ///
    /// Each class of the surface-identity family whose first identity the
    /// lane declares inline takes, in stream order, the next instance cell in
    /// ascending order among the cells the lane's identities carry, where
    /// that cell is first used after the inline identity. A class declared
    /// after the first use of every cell takes none. Where the classes and
    /// cells do not pair one to one, `tags`, the classes that the lane's
    /// identity hops give their tags, name the cells. A lane that holds no
    /// side-face cell states none.
    pub(crate) fn of(lane: &FeatureInputLane, tags: Option<&HashMap<u16, String>>) -> Option<Self> {
        Self::inline_classes(lane)
            .or_else(|| Self::anchored_classes(lane))
            .or_else(|| Self::tagged_classes(lane, tags?))
    }

    /// The classes `tags` gives the cells of the lane's identities. A cell
    /// whose tag `tags` does not name stays unclassified. Where the lane
    /// declares a side-face class, the identity declared inline after the
    /// declaration is a side face; a lane whose declaration has no such
    /// identity states none.
    fn tagged_classes(lane: &FeatureInputLane, tags: &HashMap<u16, String>) -> Option<Self> {
        let mut cells = BTreeMap::new();
        for cell in lane
            .generated_surface_identities
            .iter()
            .filter_map(last_instance)
        {
            if cell & CLASS_TAG_BIT == 0 {
                continue;
            }
            if let Some(class) = tags.get(&(cell & !CLASS_TAG_BIT)) {
                cells.insert(cell, SIDE_CLASSES.contains(&class.as_str()));
            }
        }
        let mut side_inline = BTreeSet::new();
        for (cell, _) in cells.iter().filter(|(_, side)| **side) {
            let class = tags.get(&(cell & !CLASS_TAG_BIT))?;
            if let Some(declaration) = lane.classes.iter().find(|declared| &declared.name == class)
            {
                let first = inline_identity_offset(declaration)?;
                lane.generated_surface_identities
                    .iter()
                    .any(|identity| identity.offset == first && last_instance(identity).is_none())
                    .then_some(())?;
                side_inline.insert(first);
            }
        }
        cells.values().any(|side| *side).then_some(Self {
            cells,
            side_inline,
            assumed: false,
        })
    }

    fn anchored_classes(lane: &FeatureInputLane) -> Option<Self> {
        let mut cells = BTreeSet::new();
        let mut bound = BTreeMap::new();
        let mut side = None;
        let mut missing_end = 0;
        for identity in &lane.generated_surface_identities {
            if let Some(cell) = last_instance(identity) {
                cells.insert(cell);
            }
        }
        for class in &lane.classes {
            if !class.name.ends_with("SurfIdRep_c") {
                continue;
            }
            let first = inline_identity_offset(class)?;
            let inline = lane
                .generated_surface_identities
                .iter()
                .find(|identity| identity.offset == first && last_instance(identity).is_none());
            let Some(inline) = inline else {
                if END_CLASSES.contains(&class.name.as_str()) {
                    missing_end += 1;
                } else {
                    return None;
                }
                continue;
            };
            let matches = lane
                .generated_surface_identities
                .iter()
                .filter(|identity| {
                    identity.offset > inline.offset
                        && identity.type_prefix == inline.type_prefix
                        && identity.feature_source_id == inline.feature_source_id
                        && identity.local_identity == inline.local_identity
                        && identity.components.len() == 1
                        && inline.components.len() == 1
                        && identity.components[0].type_signature
                            == inline.components[0].type_signature
                })
                .filter_map(last_instance)
                .collect::<BTreeSet<_>>();
            if matches.len() > 1 {
                return None;
            }
            if let Some(&cell) = matches.first() {
                let is_side = SIDE_CLASSES.contains(&class.name.as_str());
                if bound.insert(cell, is_side).is_some() {
                    return None;
                }
                if is_side && side.replace(first).is_some() {
                    return None;
                }
            }
        }
        let mut unbound = cells.iter().filter(|cell| !bound.contains_key(cell));
        let end = *unbound.next()?;
        if missing_end != 1 || unbound.next().is_some() {
            return None;
        }
        let side_inline = BTreeSet::from([side?]);
        bound.insert(end, false);
        Some(Self {
            cells: bound,
            side_inline,
            assumed: true,
        })
    }

    fn inline_classes(lane: &FeatureInputLane) -> Option<Self> {
        let mut inline = Vec::new();
        let mut declared = Vec::new();
        for class in &lane.classes {
            if !class.name.ends_with("SurfIdRep_c") {
                continue;
            }
            let first = inline_identity_offset(class)?;
            declared.push((class.offset, first, class.name.as_str()));
            if lane
                .generated_surface_identities
                .iter()
                .any(|identity| identity.offset == first && last_instance(identity).is_none())
            {
                inline.push((class.offset, first, class.name.as_str()));
            }
        }
        inline.sort_unstable();
        declared.sort_unstable();
        let mut cells = BTreeSet::new();
        let mut first_use = HashMap::new();
        for identity in &lane.generated_surface_identities {
            if let Some(cell) = last_instance(identity) {
                cells.insert(cell);
                first_use
                    .entry(cell)
                    .and_modify(|first: &mut u64| *first = (*first).min(identity.offset))
                    .or_insert(identity.offset);
            }
        }
        let last_first_use = first_use.values().copied().max()?;
        inline.retain(|(_, first, _)| *first < last_first_use);
        // A class declared after the first use of every cell names none of
        // them: each cell is first used after its class's declaration.
        declared.retain(|(_, first, _)| *first < last_first_use);
        // Where the inline identities do not pair with the cells but the
        // declared classes do, every declared class takes a cell: a class
        // whose first identity the lane does not hold inline still takes the
        // next cell in its turn.
        if inline.len() != cells.len() {
            if declared.len() != cells.len() {
                return None;
            }
            inline = declared;
        }
        let mut classified = BTreeMap::new();
        let mut side_inline = None;
        let mut end = false;
        for ((_, inline_at, name), cell) in inline.into_iter().zip(cells) {
            if first_use.get(&cell).is_none_or(|first| *first <= inline_at) {
                return None;
            }
            let is_side = SIDE_CLASSES.contains(&name);
            if is_side {
                side_inline = Some(inline_at);
            }
            end |= END_CLASSES.contains(&name);
            classified.insert(cell, is_side);
        }
        end.then_some(())?;
        Some(Self {
            cells: classified,
            side_inline: BTreeSet::from([side_inline?]),
            assumed: false,
        })
    }

    /// Whether `identity` is a side-face identity of a lane with these
    /// classes, `None` where its cell has no class.
    fn is_side(&self, identity: &FeatureInputGeneratedSurfaceIdentity) -> Option<bool> {
        match last_instance(identity) {
            Some(cell) => self.cells.get(&cell).copied(),
            None => Some(self.side_inline.contains(&identity.offset)),
        }
    }

    /// Whether `cell` is classified as a side-face cell, `None` where it has
    /// no class.
    #[cfg(test)]
    pub(crate) fn side_cell(&self, cell: u16) -> Option<bool> {
        self.cells.get(&cell).copied()
    }
}

/// The offset of the identity that a class declaration `class` declares
/// inline: the declaration, then the identity's two zero bytes.
fn inline_identity_offset(class: &crate::records::FeatureInputClass) -> Option<u64> {
    class
        .offset
        .checked_add(DECLARATION_PREFIX)?
        .checked_add(u64::try_from(class.name.len()).ok()?)?
        .checked_add(INLINE_IDENTITY_GAP)
}

fn last_instance(identity: &FeatureInputGeneratedSurfaceIdentity) -> Option<u16> {
    identity
        .components
        .last()
        .and_then(|component| component.instance)
}

/// One 92-byte line record of an extruded polygon.
#[derive(Debug, Clone)]
struct Record {
    sides: LineSides,
    /// The two ends of the record's line where the decoder reads its
    /// geometry, with the entity that carries it.
    read: Option<([f64; 2], [f64; 2], SketchEntityId)>,
}

/// The local identifier of the side face each record sweeps, where the rule
/// settles it. `records` is in stream order, `sides` the side identifiers of
/// the extrusion.
fn join(records: &[Record], sides: &BTreeSet<u32>) -> Vec<Option<u32>> {
    let none = vec![None; records.len()];
    let Some((last, others)) = records.split_last() else {
        return none;
    };
    if last.sides.state == 0 && last.sides.next_side.is_some_and(|face| face != 0) {
        return none;
    }
    let mut faces = vec![None; records.len()];
    let mut named = BTreeSet::new();
    for (index, record) in others.iter().enumerate() {
        if record.sides.state != 0 {
            continue;
        }
        let face = match record.sides.next_side {
            Some(face) => face,
            // The word `1` beside an identity reads as the direct-form
            // selector of §2. It is the identifier of side face 1 where the
            // extrusion has that side face and no other record names it.
            None if sides.contains(&DIRECT_FORM_FACE) && !names_direct_form_face(others) => {
                DIRECT_FORM_FACE
            }
            None => continue,
        };
        if !sides.contains(&face) || !named.insert(face) {
            return none;
        }
        faces[index + 1] = Some(face);
    }
    let unnamed = faces.iter().filter(|face| face.is_none()).count();
    let mut remaining = sides.difference(&named);
    if let (1, Some(&face), None) = (unnamed, remaining.next(), remaining.next()) {
        faces[0] = Some(face);
    }
    faces
}

/// The side identifier that a `+84` word of `1` beside an identity states.
const DIRECT_FORM_FACE: u32 = 1;

/// Whether a record of `records` names side face 1 by a word that is not the
/// direct-form selector.
fn names_direct_form_face(records: &[Record]) -> bool {
    records
        .iter()
        .any(|record| record.sides.state == 0 && record.sides.next_side == Some(DIRECT_FORM_FACE))
}

/// Whether the read lines of consecutive records share a corner, the last
/// record with the first.
fn contour_closes(records: &[Record]) -> bool {
    let same = |a: [f64; 2], b: [f64; 2]| {
        (a[0] - b[0]).abs() <= EPS_SAME_CORNER && (a[1] - b[1]).abs() <= EPS_SAME_CORNER
    };
    let shares = |left: &Record, right: &Record| match (&left.read, &right.read) {
        (Some((a, b, _)), Some((c, d, _))) => {
            same(*a, *c) || same(*a, *d) || same(*b, *c) || same(*b, *d)
        }
        _ => true,
    };
    records.len() >= 3
        && records
            .iter()
            .zip(records.iter().cycle().skip(1))
            .all(|(left, right)| shares(left, right))
}

/// The faces of `records` where they form a closed polygon, else none.
fn polygon_faces(records: &[Record], sides: &BTreeSet<u32>) -> Vec<Option<u32>> {
    if contour_closes(records) {
        join(records, sides)
    } else {
        vec![None; records.len()]
    }
}

/// The next-side word an object-linked list reads for a record. A direct-form
/// record, whose u32 at +84 is a selector that names no side face (§2), has
/// none, and the list is then read without its object links.
fn linked_next_side(stated: Option<LineSides>, word: Option<u32>) -> Option<u32> {
    match stated {
        Some(LineSides {
            next_side: None, ..
        }) => None,
        _ => word,
    }
}

fn linked_polygon_faces(
    records: &[Record],
    sides: &BTreeSet<u32>,
    links: &[(u32, u32)],
) -> Option<Vec<Option<u32>>> {
    if records.len() < 3 || records.len() != links.len() {
        return None;
    }
    let mut visited = vec![false; records.len()];
    let (start, end, _) = records.first()?.read.as_ref()?;
    let mut end = *end;
    visited[0] = true;
    let same = |a: [f64; 2], b: [f64; 2]| {
        (a[0] - b[0]).abs() <= EPS_SAME_CORNER && (a[1] - b[1]).abs() <= EPS_SAME_CORNER
    };
    for _ in 1..records.len() {
        let mut next = None;
        for (index, record) in records.iter().enumerate().filter(|(i, _)| !visited[*i]) {
            let (a, b, _) = record.read.as_ref()?;
            let other = match (same(end, *a), same(end, *b)) {
                (true, false) => *b,
                (false, true) => *a,
                (false, false) => continue,
                (true, true) => return None,
            };
            if next.replace((index, other)).is_some() {
                return None;
            }
        }
        let (index, other) = next?;
        visited[index] = true;
        end = other;
    }
    if !same(end, *start)
        || links.iter().any(|(id, _)| *id == 0)
        || links
            .iter()
            .map(|(id, _)| id)
            .collect::<BTreeSet<_>>()
            .len()
            != links.len()
        || links.windows(2).any(|pair| pair[0].1 != pair[1].0)
        || links.last()?.1 != 0
        || records.iter().any(|record| record.sides.state != 0)
    {
        return None;
    }
    let faces = join(records, sides);
    faces.iter().all(Option::is_some).then_some(faces)
}

/// Two endpoints of a line or bounded arc in sketch coordinates.
fn curve_endpoints(
    geometry: &crate::design_read::sketches::SketchGeometry,
) -> Option<([f64; 2], [f64; 2])> {
    match geometry.definition() {
        SketchGeometryDefinition::Line { start, end } => {
            let (start, end) = (start.get(), end.get());
            Some(([start.u, start.v], [end.u, end.v]))
        }
        SketchGeometryDefinition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let center = center.get();
            let radius = radius.get();
            let point = |angle: f64| {
                let (sin, cos) = angle.sin_cos();
                [center.u + radius * cos, center.v + radius * sin]
            };
            Some((point(start_angle.get()), point(end_angle.get())))
        }
        _ => None,
    }
}

/// Converts a raw `CurveSideTail` into `LineSides` for the marker-stream join.
fn tail_line_sides(tail: CurveSideTail) -> LineSides {
    let direct_form =
        tail.next_side == DIRECT_FORM_FACE && tail.identity != 0 && tail.identity != u32::MAX;
    LineSides {
        state: tail.state,
        next_side: (!direct_form).then_some(tail.next_side),
    }
}

/// Candidate side-face resolution for a curve record in a sketch list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FaceCandidate {
    /// Side face explicitly stated by `prev.next_side` or a 14-byte list header.
    Explicit(u32),
    /// Side word `1` alongside a nonzero, non-null identity word.
    DirectFormOne,
}

/// Extracts `(lane_key, record_offset)` from a `:record:{offset}` entity id.
fn record_id_lane_and_offset(id: &SketchEntityId) -> Option<(&str, usize)> {
    let rest = id
        .as_str()
        .strip_prefix("sldprt:model:sketch-entity#markers:")?;
    let (lane_and_ordinal, offset) = rest.rsplit_once(":record:")?;
    let (lane_key, _ordinal) = lane_and_ordinal.rsplit_once(':')?;
    Some((lane_key, offset.parse().ok()?))
}

/// Finds the lane whose `:record:{offset}` id suffix matches `entities`.
fn record_lane<'l>(
    entities: &[&SketchEntity],
    lanes: &'l [FeatureInputLane],
) -> Option<&'l FeatureInputLane> {
    let (want_key, _) = entities
        .iter()
        .find_map(|entity| record_id_lane_and_offset(entity.id()))?;
    lanes.iter().find(|lane| {
        let key = lane
            .id
            .rsplit_once('#')
            .map_or(lane.id.as_str(), |(_, tail)| tail);
        key == want_key
    })
}

fn zero_tail_geometry_line(payload: &[u8], offset: usize) -> bool {
    super::markers::marker_native_code(payload, offset) == Some(1)
        && super::markers::marker_is_geometry_locus(payload, offset)
        && [
            side_words::LINE_STATE,
            side_words::NEXT_SIDE,
            side_words::IDENTITY,
        ]
        .into_iter()
        .all(|word| {
            offset
                .checked_add(word)
                .and_then(|at| View::u32_le_at(payload, at))
                == Some(0)
        })
}

/// The sketch whose profile each record of `read` names.
fn profile_sketches(read: &DesignRead) -> HashMap<&str, &SketchId> {
    let nodes = read
        .nodes
        .iter()
        .map(|node| (&node.id, node))
        .collect::<HashMap<_, _>>();
    let profiles = read
        .sketches
        .iter()
        .map(|sketch| (&sketch.id, sketch.profiles.len()))
        .collect::<HashMap<_, _>>();
    let sketch_of = |id: &FeatureId| nodes.get(id)?.sketch();
    let mut found = HashMap::new();
    for node in &read.nodes {
        let sketch = match &node.role {
            Role::Dissected(owner) => {
                sketch_of(owner).filter(|sketch| profiles.get(sketch) == Some(&1))
            }
            _ => node
                .sketch()
                .or_else(|| sketch_of(node.repeats.as_ref()?))
                .filter(|sketch| profiles.get(sketch).is_some_and(|count| *count > 0)),
        };
        if let Some(sketch) = sketch {
            found.insert(node.native_ref.as_str(), sketch);
        }
    }
    found
}

/// The sketch entity that generates each side face the join settles, by the
/// source identifier of the extruding feature and the face's local
/// identifier.
#[derive(Clone, Debug, Default)]
pub(crate) struct SideGenerators {
    by_face: HashMap<(u32, u32), Vec<SketchEntityId>>,
}

impl SideGenerators {
    /// The generators of the extrusions of the nodes of `read`.
    pub(crate) fn derive(
        read: &DesignRead,
        histories: &[FeatureHistory],
        lanes: &[FeatureInputLane],
        tags: &LaneTagClasses,
        outside_profile: &HashSet<SketchEntityId>,
    ) -> Self {
        let history = HistoryFeatures::new(histories);
        let mut markers = HashMap::<&str, (&FeatureInputLane, &SketchInputEntity)>::new();
        for lane in lanes {
            for marker in &lane.sketch_entities {
                markers.insert(marker.id(), (lane, marker));
            }
        }
        let mut entities = HashMap::<&SketchId, Vec<&SketchEntity>>::new();
        for entity in &read.sketch_entities {
            entities.entry(&entity.sketch).or_default().push(entity);
        }
        let mut out = Self::default();
        let profiles = profile_sketches(read);
        let mut lists_by_lane = HashMap::new();
        for node in &read.nodes {
            let Role::Extrude(profile) = &node.role else {
                continue;
            };
            let sketch = match profile {
                Profile::Unread => None,
                Profile::Sketch(sketch) => Some(sketch),
                Profile::Record(record) => profiles.get(record.as_str()).copied(),
            };
            let Some(sketch) = sketch else {
                continue;
            };
            let Some(source) = history
                .get(node.native_ref.as_str())
                .and_then(crate::records::Feature::source_value)
            else {
                continue;
            };
            let Some(entities) = entities.get(sketch) else {
                continue;
            };
            out.extrusion(
                source,
                entities,
                &markers,
                (tags, lanes),
                outside_profile,
                &mut lists_by_lane,
            );
        }
        out
    }

    fn extrusion(
        &mut self,
        source: u32,
        entities: &[&SketchEntity],
        markers: &HashMap<&str, (&FeatureInputLane, &SketchInputEntity)>,
        (tags, lanes): (&LaneTagClasses, &[FeatureInputLane]),
        outside_profile: &HashSet<SketchEntityId>,
        lists_by_lane: &mut HashMap<*const FeatureInputLane, SketchRecordLists>,
    ) {
        let marker_hit = entities
            .iter()
            .find_map(|entity| markers.get(entity.native_ref.as_deref()?))
            .copied();
        let Some(lane) = marker_hit
            .map(|(lane, _)| lane)
            .or_else(|| record_lane(entities, lanes))
        else {
            return;
        };
        let Some(classes) = SurfaceClasses::of(lane, tags.get(&lane.id)) else {
            return;
        };
        // Every identity of the extrusion needs a class: a side face of a
        // cell left unclassified would be missing from the sides the join
        // settles the first record by.
        let mut sides = BTreeSet::new();
        for identity in &lane.generated_surface_identities {
            if identity.feature_source_id.value() != source {
                continue;
            }
            match classes.is_side(identity) {
                Some(true) => {
                    sides.insert(identity.local_identity);
                }
                Some(false) => {}
                None => return,
            }
        }
        let excluded =
            |entity: &&SketchEntity| entity.construction || outside_profile.contains(entity.id());
        let lists = lists_by_lane
            .entry(std::ptr::from_ref(lane))
            .or_insert_with(|| SketchRecordLists::new(&lane.native_payload));
        if self.try_sketch_list_join(source, entities, (lane, lists), markers, &sides, &excluded) {
            return;
        }
        let Some(owner) = marker_hit.and_then(|(_, first)| first.feature_ref.as_deref()) else {
            return;
        };
        let by_marker = entities
            .iter()
            .filter_map(|entity| Some((entity.native_ref.as_deref()?, *entity)))
            .collect::<HashMap<_, _>>();
        let mut stream = lane
            .sketch_entities
            .iter()
            .filter(|marker| {
                marker.feature_ref.as_deref() == Some(owner)
                    && matches!(
                        marker.kind(),
                        SketchInputKind::LineOrCircle | SketchInputKind::Arc
                    )
                    && (marker.line_sides().is_some()
                        || usize::try_from(marker.offset()).ok().is_some_and(|offset| {
                            super::endpoints::current_extended_zero_tail_92_profile_curve(
                                &lane.native_payload,
                                offset,
                            ) || curve_side_tail(&lane.native_payload, offset).is_some()
                        })
                        || by_marker.get(marker.id()).is_some_and(|entity| {
                            matches!(
                                entity.geometry.definition(),
                                SketchGeometryDefinition::Line { .. }
                                    | SketchGeometryDefinition::Arc { .. }
                            ) && usize::try_from(marker.offset()).ok().is_some_and(|offset| {
                                zero_tail_geometry_line(&lane.native_payload, offset)
                            })
                        }))
                    && !by_marker.get(marker.id()).is_some_and(&excluded)
            })
            .collect::<Vec<_>>();
        stream.sort_unstable_by_key(|marker| marker.offset());
        let record_ids = stream.iter().map(|marker| marker.id()).collect::<Vec<_>>();
        for entity in entities.iter().filter(|entity| !excluded(entity)) {
            let admitted = match entity.geometry.definition() {
                SketchGeometryDefinition::Line { .. }
                | SketchGeometryDefinition::Arc { .. }
                | SketchGeometryDefinition::Circle { .. }
                | SketchGeometryDefinition::Point { .. } => true,
                SketchGeometryDefinition::Native { .. } => entity
                    .native_ref
                    .as_deref()
                    .is_some_and(|marker| record_ids.contains(&marker)),
                _ => false,
            };
            if !admitted {
                return;
            }
        }
        let mut records = stream
            .iter()
            .map(|marker| {
                let tail = usize::try_from(marker.offset())
                    .ok()
                    .and_then(|offset| curve_side_tail(&lane.native_payload, offset));
                let sides = marker
                    .line_sides()
                    .or_else(|| tail.map(tail_line_sides))
                    .unwrap_or(LineSides {
                        state: 0,
                        next_side: Some(0),
                    });
                let entity = by_marker.get(marker.id()).copied();
                let read = entity.and_then(|entity| {
                    let (start, end) = curve_endpoints(&entity.geometry)?;
                    Some((start, end, entity.id().clone()))
                });
                Record { sides, read }
            })
            .collect::<Vec<_>>();
        let linked = stream
            .iter()
            .map(|marker| {
                let offset = usize::try_from(marker.offset()).ok()?;
                Some((
                    marker.object_index()?,
                    View::u32_le_at(
                        &lane.native_payload,
                        offset.checked_add(side_words::IDENTITY)?,
                    )?,
                ))
            })
            .collect::<Option<Vec<_>>>();
        let linked_faces = linked.and_then(|links| {
            let mut linked_records = records.clone();
            for (record, marker) in linked_records.iter_mut().zip(&stream) {
                let offset = usize::try_from(marker.offset()).ok()?;
                record.sides.next_side = Some(linked_next_side(
                    marker.line_sides(),
                    View::u32_le_at(
                        &lane.native_payload,
                        offset.checked_add(side_words::NEXT_SIDE)?,
                    ),
                )?);
            }
            let faces = linked_polygon_faces(&linked_records, &sides, &links)?;
            records = linked_records;
            Some(faces)
        });
        let faces = linked_faces.unwrap_or_else(|| polygon_faces(&records, &sides));
        for (record, face) in records.iter().zip(faces) {
            if let (Some(face), Some((_, _, entity))) = (face, &record.read) {
                self.by_face
                    .entry((source, face))
                    .or_default()
                    .push(entity.clone());
            }
        }
    }

    /// Joins curves of `entities` directly from `SketchRecordLists` (`curve_side_tail`
    /// and 14-byte curve-list headers). Returns `false` when the lane carries no
    /// unique curve list for `entities` so the marker-stream join can run.
    fn try_sketch_list_join(
        &mut self,
        source: u32,
        entities: &[&SketchEntity],
        (lane, lists): (&FeatureInputLane, &SketchRecordLists),
        markers: &HashMap<&str, (&FeatureInputLane, &SketchInputEntity)>,
        sides: &BTreeSet<u32>,
        excluded: &dyn Fn(&&SketchEntity) -> bool,
    ) -> bool {
        let entity_offset = |entity: &SketchEntity| -> Option<usize> {
            if let Some(native_ref) = entity.native_ref.as_deref() {
                let (marker_lane, marker) = markers.get(native_ref)?;
                if marker_lane.id == lane.id {
                    return usize::try_from(marker.offset()).ok();
                }
            }
            record_id_lane_and_offset(entity.id()).map(|(_, offset)| offset)
        };
        let mut by_offset = HashMap::<usize, Vec<&SketchEntity>>::new();
        let mut list_indices = BTreeSet::new();
        let mut all_curves_mapped = true;
        for entity in entities {
            let is_curve = !matches!(
                entity.geometry.definition(),
                SketchGeometryDefinition::Point { .. }
            );
            let offset = entity_offset(entity);
            if !excluded(entity) && is_curve {
                if let Some(list) = offset.and_then(|offset| lists.list_of(offset)) {
                    list_indices.insert(list);
                } else {
                    all_curves_mapped = false;
                }
            }
            if let Some(offset) = offset {
                by_offset.entry(offset).or_default().push(*entity);
            }
        }
        let (Some(&list_index), true) = (list_indices.first(), list_indices.len() == 1) else {
            return false;
        };
        let raw_offsets = lists.curves_of(list_index);
        if raw_offsets.is_empty() {
            return false;
        }
        let tails = raw_offsets
            .iter()
            .map(|&offset| curve_side_tail(&lane.native_payload, offset))
            .collect::<Vec<_>>();
        if tails.iter().all(Option::is_none) {
            return false;
        }
        let mut active_slots = Vec::<Option<&SketchEntity>>::with_capacity(raw_offsets.len());
        let mut raw_candidates = Vec::<Option<FaceCandidate>>::with_capacity(raw_offsets.len());
        let mut at_list_boundary = Vec::<bool>::with_capacity(raw_offsets.len());
        let mut duplicate_offset = false;
        for (index, &offset) in raw_offsets.iter().enumerate() {
            let mut active = by_offset
                .get(&offset)
                .into_iter()
                .flatten()
                .copied()
                .filter(|entity| {
                    !excluded(entity)
                        && matches!(
                            entity.geometry.definition(),
                            SketchGeometryDefinition::Line { .. }
                                | SketchGeometryDefinition::Arc { .. }
                                | SketchGeometryDefinition::Circle { .. }
                        )
                })
                .collect::<Vec<_>>();
            let entity = match active.len() {
                1 => Some(active.swap_remove(0)),
                0 => None,
                _ => {
                    duplicate_offset = true;
                    None
                }
            };
            active_slots.push(entity);
            let prev_tail = index
                .checked_sub(1)
                .and_then(|prev| tails[prev])
                .filter(|prev| prev.full_end == offset);
            at_list_boundary.push(prev_tail.is_none());
            let candidate = if let Some(prev) = prev_tail {
                if prev.state == 0 && prev.next_side != 0 {
                    if prev.next_side == DIRECT_FORM_FACE
                        && prev.identity != 0
                        && prev.identity != u32::MAX
                    {
                        Some(FaceCandidate::DirectFormOne)
                    } else {
                        Some(FaceCandidate::Explicit(prev.next_side))
                    }
                } else {
                    None
                }
            } else {
                let header_start = offset.checked_sub(14);
                let header_clear = index == 0
                    || header_start.is_some_and(|header| {
                        tails[index - 1].is_none_or(|prev| {
                            prev.short_end == Some(header) || prev.full_end <= header
                        })
                    });
                header_clear
                    .then(|| curve_list_header(&lane.native_payload, offset))
                    .flatten()
                    .and_then(|(first_side, first_id)| {
                        (first_side != 0
                            && sides.contains(&first_side)
                            && (first_side != DIRECT_FORM_FACE
                                || (first_id != 0 && first_id != u32::MAX)))
                            .then_some(FaceCandidate::Explicit(first_side))
                    })
            };
            raw_candidates.push(candidate);
        }
        if duplicate_offset {
            return true;
        }
        let has_explicit_one = active_slots
            .iter()
            .zip(&raw_candidates)
            .any(|(entity, cand)| {
                entity.is_some() && matches!(cand, Some(FaceCandidate::Explicit(DIRECT_FORM_FACE)))
            });
        let mut resolved = vec![None; raw_offsets.len()];
        let mut claimed = BTreeSet::new();
        let mut duplicate_claim = false;
        let mut outside_sides = false;
        for (index, (entity, cand)) in active_slots.iter().zip(&raw_candidates).enumerate() {
            if entity.is_none() {
                continue;
            }
            let face = match cand {
                Some(FaceCandidate::Explicit(face)) => Some(*face),
                Some(FaceCandidate::DirectFormOne)
                    if !has_explicit_one && sides.contains(&DIRECT_FORM_FACE) =>
                {
                    Some(DIRECT_FORM_FACE)
                }
                Some(FaceCandidate::DirectFormOne) | None => None,
            };
            if let Some(face) = face {
                if !sides.contains(&face) {
                    outside_sides = true;
                    continue;
                }
                if !claimed.insert(face) {
                    duplicate_claim = true;
                }
                resolved[index] = Some(face);
            }
        }
        let unnamed = active_slots
            .iter()
            .enumerate()
            .filter_map(|(index, entity)| {
                (entity.is_some() && resolved[index].is_none()).then_some(index)
            })
            .collect::<Vec<_>>();
        let mut remaining = sides.difference(&claimed).copied();
        let active_curves = active_slots.iter().flatten().copied().collect::<Vec<_>>();
        let open_end_records = active_curves
            .iter()
            .filter_map(|entity| {
                let (start, end) = curve_endpoints(&entity.geometry)?;
                Some(Record {
                    sides: LineSides {
                        state: 0,
                        next_side: None,
                    },
                    read: Some((start, end, entity.id().clone())),
                })
            })
            .collect::<Vec<_>>();
        let only_circle = active_curves.len() == 1
            && matches!(
                active_curves[0].geometry.definition(),
                SketchGeometryDefinition::Circle { .. }
            );
        let first_active = active_slots.iter().position(Option::is_some);
        if !outside_sides && !duplicate_claim {
            if let ([only_idx], Some(only_face), None) =
                (unnamed.as_slice(), remaining.next(), remaining.next())
            {
                if all_curves_mapped
                    && active_curves.len() == sides.len()
                    && (at_list_boundary[*only_idx] || first_active == Some(*only_idx))
                    && (only_circle || contour_closes(&open_end_records))
                {
                    resolved[*only_idx] = Some(only_face);
                }
            }
        }
        if resolved.iter().all(Option::is_none) {
            return false;
        }
        for (entity, face) in active_slots.into_iter().zip(resolved) {
            if let (Some(entity), Some(face)) = (entity, face) {
                self.by_face
                    .entry((source, face))
                    .or_default()
                    .push(entity.id().clone());
            }
        }
        true
    }

    /// The generator of each face that has one, whose entity satisfies
    /// `stated`, by source identifier and local identifier.
    pub(crate) fn into_stated(
        self,
        stated: impl Fn(&SketchEntityId) -> bool,
    ) -> HashMap<(u32, u32), SketchEntityId> {
        self.by_face
            .into_iter()
            .filter_map(|(key, mut entities)| match entities.as_mut_slice() {
                [one] if stated(one) => Some((key, one.clone())),
                _ => None,
            })
            .collect()
    }

    /// Each generator that `to` maps to another entity, as that entity; a
    /// face whose generators become one entity keeps it once.
    pub(crate) fn redirect(
        mut self,
        to: impl Fn(&SketchEntityId) -> Option<SketchEntityId>,
    ) -> Self {
        for entities in self.by_face.values_mut() {
            for entity in entities.iter_mut() {
                if let Some(kept) = to(entity) {
                    *entity = kept;
                }
            }
            let mut seen = HashSet::new();
            entities.retain(|entity| seen.insert(entity.clone()));
        }
        self
    }

    pub(crate) fn retain_stated(mut self, stated: impl Fn(&SketchEntityId) -> bool) -> Self {
        self.by_face
            .retain(|_, entities| matches!(entities.as_slice(), [one] if stated(one)));
        self
    }

    /// The one sketch entity that generates the side face with local
    /// identifier `face` of the feature with source identifier `source`.
    #[cfg(test)]
    pub(crate) fn generator(&self, source: u32, face: u32) -> Option<&SketchEntityId> {
        match self.by_face.get(&(source, face))?.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_face(mut self, source: u32, face: u32, entity: SketchEntityId) -> Self {
        self.by_face.entry((source, face)).or_default().push(entity);
        self
    }
}

#[cfg(test)]
mod tests;
