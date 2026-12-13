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

use std::collections::{BTreeSet, HashMap};

use crate::layout::profile_line_side_words as side_words;
use cadmpeg_core::decode::View;

use crate::design_read::nodes::{Profile, Role};
use crate::design_read::sketches::{SketchEntity, SketchGeometryDefinition};
use crate::design_read::DesignRead;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};

use crate::records::{
    FeatureHistory, FeatureInputEdgeSelection, FeatureInputGeneratedSurfaceIdentity,
    FeatureInputLane, HistoryFeatures, LineSides, SketchInputEntity, SketchInputKind,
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

/// The instance cells that mark the two classes of generated surface of a
/// lane, and the offset of the side-face identity declared inline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SurfaceClasses {
    /// The instance cell of a side-face identity.
    pub(crate) side: u16,
    /// The instance cell of an end-face identity.
    pub(crate) end: u16,
    /// The offset of the side-face identity declared inline, where the lane
    /// declares the side-face class.
    side_inline: Option<u64>,
    pub(crate) assumed: bool,
}

/// What a path entry of an extrusion's blend names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PathFace {
    /// A side face, by its local identifier.
    Side(u32),
    /// An end face, local identifier 0 or 1.
    End,
}

impl SurfaceClasses {
    /// The side-face and end-face instance cells of `lane`.
    ///
    /// Each class of the surface-identity family whose first identity the
    /// lane declares inline takes, in stream order, the next instance cell in
    /// ascending order among the cells the lane's identities carry, where
    /// that cell is first used after the inline identity. A class declared
    /// after the first use of every cell takes none. Where the classes and
    /// cells do not pair one to one, `tags`, the classes that the lane's
    /// identity hops give their tags, name the cells. A lane that holds no
    /// side-face or no end-face class states none.
    pub(crate) fn of(lane: &FeatureInputLane, tags: Option<&HashMap<u16, String>>) -> Option<Self> {
        Self::inline_classes(lane)
            .or_else(|| Self::anchored_classes(lane))
            .or_else(|| Self::tagged_classes(lane, tags?))
    }

    /// The cells whose tags `tags` name a side-face and an end-face class,
    /// where every cell of the lane's identities has a class there and one
    /// cell takes each of the two. Where the lane declares the side-face
    /// class, the identity declared inline after the declaration is a side
    /// face.
    fn tagged_classes(lane: &FeatureInputLane, tags: &HashMap<u16, String>) -> Option<Self> {
        let cells = lane
            .generated_surface_identities
            .iter()
            .filter_map(last_instance)
            .collect::<BTreeSet<_>>();
        let mut side = None;
        let mut end = None;
        for cell in cells {
            if cell & CLASS_TAG_BIT == 0 {
                return None;
            }
            let class = tags.get(&(cell & !CLASS_TAG_BIT))?;
            let role = if SIDE_CLASSES.contains(&class.as_str()) {
                &mut side
            } else if END_CLASSES.contains(&class.as_str()) {
                &mut end
            } else {
                continue;
            };
            if role.replace((cell, class)).is_some() {
                return None;
            }
        }
        let ((side, side_class), (end, _)) = (side?, end?);
        let side_inline = match lane.classes.iter().find(|class| &class.name == side_class) {
            Some(class) => {
                let first = class
                    .offset
                    .checked_add(DECLARATION_PREFIX)?
                    .checked_add(u64::try_from(class.name.len()).ok()?)?
                    .checked_add(INLINE_IDENTITY_GAP)?;
                let inline = lane
                    .generated_surface_identities
                    .iter()
                    .any(|identity| identity.offset == first && last_instance(identity).is_none());
                Some(inline.then_some(first)?)
            }
            None => None,
        };
        Some(Self {
            side,
            end,
            side_inline,
            assumed: false,
        })
    }

    fn anchored_classes(lane: &FeatureInputLane) -> Option<Self> {
        let mut cells = BTreeSet::new();
        let mut bound = BTreeSet::new();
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
            let first = class
                .offset
                .checked_add(DECLARATION_PREFIX)?
                .checked_add(u64::try_from(class.name.len()).ok()?)?
                .checked_add(INLINE_IDENTITY_GAP)?;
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
                if !bound.insert(cell) {
                    return None;
                }
                if SIDE_CLASSES.contains(&class.name.as_str())
                    && side.replace((cell, Some(first))).is_some()
                {
                    return None;
                }
            }
        }
        let mut unbound = cells.difference(&bound);
        let end = *unbound.next()?;
        if missing_end != 1 || unbound.next().is_some() {
            return None;
        }
        let (side, side_inline) = side?;
        Some(Self {
            side,
            end,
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
            let length = u64::try_from(class.name.len()).ok()?;
            let first = class
                .offset
                .checked_add(DECLARATION_PREFIX)?
                .checked_add(length)?
                .checked_add(INLINE_IDENTITY_GAP)?;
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
        let mut side = None;
        let mut end = None;
        for ((_, inline_at, name), cell) in inline.into_iter().zip(cells) {
            if first_use.get(&cell).is_none_or(|first| *first <= inline_at) {
                return None;
            }
            if SIDE_CLASSES.contains(&name) {
                side = Some((cell, Some(inline_at)));
            } else if END_CLASSES.contains(&name) {
                end = Some((cell, inline_at));
            }
        }
        let ((side, side_inline), (end, _)) = (side?, end?);
        Some(Self {
            side,
            end,
            side_inline,
            assumed: false,
        })
    }

    /// Whether `identity` is a side-face identity of a lane with these
    /// classes.
    fn is_side(&self, identity: &FeatureInputGeneratedSurfaceIdentity) -> bool {
        match last_instance(identity) {
            Some(cell) => cell == self.side,
            None => self.side_inline == Some(identity.offset),
        }
    }

    /// What the path entry with instance cell `instance` and local identifier
    /// `local` names, or `None` where its class is not one of the two.
    pub(crate) fn face(&self, instance: Option<u16>, local: Option<u32>) -> Option<PathFace> {
        let cell = instance?;
        if cell == self.side {
            local.map(PathFace::Side)
        } else if cell == self.end {
            local.filter(|local| *local <= 1).map(|_| PathFace::End)
        } else {
            None
        }
    }

    #[cfg(test)]
    pub(crate) fn for_test(side: u16, end: u16) -> Self {
        Self {
            side,
            end,
            side_inline: None,
            assumed: false,
        }
    }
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
            out.extrusion(source, entities, &markers, tags);
        }
        out
    }

    fn extrusion(
        &mut self,
        source: u32,
        entities: &[&SketchEntity],
        markers: &HashMap<&str, (&FeatureInputLane, &SketchInputEntity)>,
        tags: &LaneTagClasses,
    ) {
        let Some((lane, first)) = entities
            .iter()
            .find_map(|entity| markers.get(entity.native_ref.as_deref()?))
        else {
            return;
        };
        let Some(owner) = first.feature_ref.as_deref() else {
            return;
        };
        let Some(classes) = SurfaceClasses::of(lane, tags.get(&lane.id)) else {
            return;
        };
        let sides = lane
            .generated_surface_identities
            .iter()
            .filter(|identity| {
                identity.feature_source_id.value() == source && classes.is_side(identity)
            })
            .map(|identity| identity.local_identity)
            .collect::<BTreeSet<_>>();
        let by_marker = entities
            .iter()
            .filter_map(|entity| Some((entity.native_ref.as_deref()?, *entity)))
            .collect::<HashMap<_, _>>();
        let mut stream = lane
            .sketch_entities
            .iter()
            .filter(|marker| {
                marker.feature_ref.as_deref() == Some(owner)
                    && marker.kind() == SketchInputKind::LineOrCircle
                    && (marker.line_sides().is_some()
                        || usize::try_from(marker.offset()).ok().is_some_and(|offset| {
                            super::endpoints::current_extended_zero_tail_92_profile_curve(
                                &lane.native_payload,
                                offset,
                            )
                        })
                        || by_marker.get(marker.id()).is_some_and(|entity| {
                            matches!(
                                entity.geometry.definition(),
                                SketchGeometryDefinition::Line { .. }
                            ) && usize::try_from(marker.offset()).ok().is_some_and(|offset| {
                                zero_tail_geometry_line(&lane.native_payload, offset)
                            })
                        }))
                    && !by_marker
                        .get(marker.id())
                        .is_some_and(|entity| entity.construction)
            })
            .collect::<Vec<_>>();
        stream.sort_unstable_by_key(|marker| marker.offset());
        let record_ids = stream.iter().map(|marker| marker.id()).collect::<Vec<_>>();
        for entity in entities.iter().filter(|entity| !entity.construction) {
            let admitted = match entity.geometry.definition() {
                SketchGeometryDefinition::Line { .. } | SketchGeometryDefinition::Point { .. } => {
                    true
                }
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
                let sides = marker.line_sides().unwrap_or(LineSides {
                    state: 0,
                    next_side: Some(0),
                });
                let entity = by_marker.get(marker.id()).copied();
                let read = entity.and_then(|entity| {
                    let SketchGeometryDefinition::Line { start, end } =
                        entity.geometry.definition()
                    else {
                        return None;
                    };
                    let (start, end) = (start.get(), end.get());
                    Some(([start.u, start.v], [end.u, end.v], entity.id().clone()))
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

    pub(crate) fn retain_stated(mut self, stated: impl Fn(&SketchEntityId) -> bool) -> Self {
        self.by_face
            .retain(|_, entities| matches!(entities.as_slice(), [one] if stated(one)));
        self
    }

    /// The one sketch entity that generates the side face with local
    /// identifier `face` of the feature with source identifier `source`.
    pub(crate) fn generator(&self, source: u32, face: u32) -> Option<&SketchEntityId> {
        match self.by_face.get(&(source, face))?.as_slice() {
            [one] => Some(one),
            _ => None,
        }
    }

    pub(crate) fn unresolved_components(
        &self,
        selection: &FeatureInputEdgeSelection,
        classes: &SurfaceClasses,
        source: u32,
    ) -> Vec<String> {
        let mut reasons = Vec::new();
        let face_references = selection.references.len() == selection.components.len()
            && selection.references.iter().zip(&selection.components).all(
                |(reference, component)| reference.as_slice() == std::slice::from_ref(component),
            );
        if !selection.references.is_empty() && !face_references {
            reasons.push("component path carries edge references".into());
        }
        if selection.components.len() != 4 {
            reasons.push("component path does not have four face entries".into());
        }
        for (index, entry) in selection.components.iter().enumerate() {
            let reason = match classes.face(entry.instance, entry.local_id) {
                Some(PathFace::Side(face)) if self.generator(source, face).is_none() => {
                    Some(format!("side face {face} has no unique sketch generator"))
                }
                None => Some(format!(
                    "unresolved face class or local identifier (instance {:?}, local {:?})",
                    entry.instance, entry.local_id
                )),
                _ => None,
            };
            if let Some(reason) = reason {
                reasons.push(format!("component {index}: {reason}"));
            }
        }
        reasons
    }

    #[cfg(test)]
    pub(crate) fn with_face(mut self, source: u32, face: u32, entity: SketchEntityId) -> Self {
        self.by_face.entry((source, face)).or_default().push(entity);
        self
    }
}

#[cfg(test)]
mod tests;
