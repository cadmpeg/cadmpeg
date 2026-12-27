// SPDX-License-Identifier: Apache-2.0
//! Feature objects of the `Shape Contents` stream and the `Shape Data` items
//! that define them (`ironcad.md` §6.2).

use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{View, WorkBudget};
use cadmpeg_ir::transform::Transform;

use crate::layout::{shape_object_header as header, shape_object_item as item, sweep_ends as ends};
use crate::legacy::AccessNode;
use crate::parameter_table::{frame, ParameterTable, ANCHOR_TABLE, FRAME_PREFIX, PLACEMENT_TABLE};
use crate::placement::{name_at, NAME_MARKER};
use crate::sweep::{apart, Curve, End, Extent, Loop, Profile, Segment, Swept};

const SIZE_ITEM: u16 = 1;
const CURVE_ITEM: u16 = 3;
const PLACEMENT_ITEM: u16 = 4;
const ANCHOR_ITEM: u16 = 5;
const PART_ITEM: u16 = 12;
const EDGE_TREATMENT_ITEM: u16 = 13;
const SWEEP_ITEM: u16 = 14;
const MATRIX_ITEM: u16 = 20;
const LOFT_ITEM: u16 = 30;
const SHELL_ITEM: u16 = 32;

const CURVE_TABLE: u32 = 4;
const SWEEP_TABLE: u32 = 13;
const LOFT_TABLE: u32 = 14;
const EDGE_TREATMENT_TABLE: u32 = 17;
const MATRIX_TABLE: u32 = 19;
const SHELL_TABLE: u32 = 50;

const CURVE_PREFIX: usize = 8;
const MATRIX_WORDS: usize = 16;

/// The item of an object whose data lie in `Shape Data`.
const SHAPE_DATA_ITEM: u32 = 16;

const LEGACY_ITEM_LEN: usize = 24;
// resource-cap: MAX_ITEMS = 1
const MAX_ITEMS: usize = 256;

const M_TO_MM: f64 = 1000.0;

/// An object of `Shape Contents` with the `Shape Data` spans of its items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ObjectItems {
    pub(crate) id: Option<u32>,
    pub(crate) name: String,
    /// The end of the object in the `Brep Data` payload; `0` in a legacy
    /// stream, which stores none.
    end: usize,
    items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Item {
    kind: u16,
    span: Range<usize>,
}

impl ObjectItems {
    fn has(&self, kind: u16) -> bool {
        self.items.iter().any(|item| item.kind == kind)
    }

    /// The byte count of the items that `data` holds.
    fn stored_len(&self, data: &[u8]) -> Option<usize> {
        self.items
            .iter()
            .filter_map(|item| data.get(item.span.clone()))
            .try_fold(0_usize, |sum, bytes| sum.checked_add(bytes.len()))
    }

    fn all<'a>(&'a self, kind: u16, data: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
        self.items
            .iter()
            .filter(move |item| item.kind == kind)
            .filter_map(|item| data.get(item.span.clone()))
    }

    fn table(&self, item: u16, table: u32, prefix: usize, data: &[u8]) -> Option<ParameterTable> {
        let bytes = self.all(item, data).next()?;
        let (read, _) = ParameterTable::read(bytes.get(prefix..)?)?;
        (read.kind == table).then_some(read)
    }
}

/// How a feature object names its `Brep Data` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum RecordKey {
    /// The offset after the record.
    End(usize),
    /// The offset of the record.
    Start(usize),
}

/// Special sweep variants whose full parametric extent or cavity construction
/// is not represented directly as a neutral extrusion or revolution, but whose
/// stored boolean sense and kernel record(s) can still be verified.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SpecialSweep {
    /// Extrusion with at least one end stopping at a face (`end_kind == 2`).
    UpToFace { removes: bool },
    /// Two-stream hollow sweep with wall thickness in millimetres (slot `14`).
    Hollow { removes: bool, thickness: f64 },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shape {
    Sweep {
        /// The sweep turns about an axis.
        revolved: bool,
        /// `None` where a stored value has no established meaning.
        swept: Option<Swept>,
        /// Verified-solid metadata for up-to-face or two-stream hollow sweeps.
        special: Option<SpecialSweep>,
    },
    EdgeTreatment {
        /// `None` where the shape stores no kind.
        kind: Option<i32>,
        /// `None` where the shape stores no such size.
        sizes: [Option<f64>; 2],
    },
    /// A loft joining multiple profile sections.
    Loft {
        /// `None` where the loft stores no recognized boolean sense.
        removes: Option<bool>,
    },
    /// A shell hollowing its part to a wall thickness.
    Shell {
        /// Wall thickness in millimetres, or `None` where not stated.
        thickness: Option<f64>,
    },
    /// A part in the part. Its record holds the solid that its own shapes make.
    Part,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureObject {
    pub(crate) id: u32,
    pub(crate) name: String,
    /// The shape of the same part whose record and definition this one repeats.
    pub(crate) source: Option<u32>,
    pub(crate) record: Option<RecordKey>,
    pub(crate) shape: Shape,
    /// Maps the feature frame into the part frame, in millimetres.
    pub(crate) placement: Option<Transform>,
}

/// The objects of a modern `Shape Contents` payload, in stored order.
///
/// A profile stores one item list behind its name. A shape stores one list
/// behind a first name, then its header, its name, and a second list.
pub(crate) fn modern(contents: &[u8]) -> Vec<ObjectItems> {
    let mut objects: Vec<ObjectItems> = Vec::new();
    let mut lead_stop = None;
    let mut at = 0;
    while let Some(found) = find_from(contents, &NAME_MARKER, at) {
        at = found + NAME_MARKER.len();
        // The first name of an edge treatment is empty.
        let name = if contents.get(at) == Some(&0) {
            String::new()
        } else if let Some(name) = name_at(contents, found) {
            name
        } else {
            continue;
        };
        let after = at + 1 + 2 * name.encode_utf16().count();
        if let Some((items, stop)) = modern_items(contents, after) {
            objects.push(ObjectItems {
                id: None,
                name,
                end: 0,
                items,
            });
            lead_stop = Some(stop);
            at = stop;
            continue;
        }
        if View::u32_le_at(contents, after) != Some(0) {
            continue;
        }
        let Some((mut items, stop)) = modern_items(contents, after + 4) else {
            continue;
        };
        let Some((id, end)) = found.checked_sub(header::LEN).and_then(|start| {
            Some((
                View::u32_le_at(contents, start + header::ID)?,
                usize::try_from(View::u64_le_at(contents, start + header::END)?).ok()?,
            ))
        }) else {
            continue;
        };
        if lead_stop == found.checked_sub(4) {
            if let Some(lead) = objects.pop_if(|object| object.id.is_none()) {
                items.splice(0..0, lead.items);
            }
        }
        objects.push(ObjectItems {
            id: Some(id),
            name,
            end,
            items,
        });
        lead_stop = None;
        at = stop;
    }
    objects
}

fn modern_items(contents: &[u8], mut at: usize) -> Option<(Vec<Item>, usize)> {
    let mut items = Vec::new();
    loop {
        contents.get(at..at.checked_add(item::LEN)?)?;
        if View::u32_le_at(contents, at + item::TAG)? != item::TAG_VALUE {
            return None;
        }
        let next = at + item::LEN;
        if View::u64_le_at(contents, at + item::HANDLE)? == u64::MAX {
            return Some((items, next));
        }
        if View::u16_le_at(contents, at + item::COUNT)? != item::COUNT_VALUE {
            return None;
        }
        if View::u32_le_at(contents, at + item::SIZE_TAG)? == SHAPE_DATA_ITEM {
            let start = usize::try_from(View::u64_le_at(contents, at + item::DATA_OFFSET)?).ok()?;
            let size = usize::try_from(View::u32_le_at(contents, at + item::DATA_SIZE)?).ok()?;
            items.push(Item {
                kind: View::u16_le_at(contents, at + item::KIND)?,
                span: start..start.checked_add(size)?,
            });
        }
        at = next;
    }
}

/// The objects of a legacy `Shape Contents` payload, in stored order. The
/// first item list of an object is absent where the object links the shape of
/// another.
pub(crate) fn legacy(contents: &[u8]) -> Vec<ObjectItems> {
    let mut objects = Vec::new();
    let mut at = 0;
    let mut follows = false;
    while at < contents.len() {
        let lead = legacy_items(contents, at).filter(|(items, _)| !items.is_empty());
        let (mut items, named) = match lead {
            Some((items, stop)) => (items, stop),
            None if follows => (Vec::new(), at),
            None => {
                at += 1;
                continue;
            }
        };
        let object = legacy_object(contents, named)
            .filter(|(_, _, second, _)| !(items.is_empty() && second.is_empty()));
        if let Some((id, name, second, stop)) = object {
            items.extend(second);
            objects.push(ObjectItems {
                id: Some(id),
                name,
                end: 0,
                items,
            });
            at = stop;
            follows = true;
        } else {
            at += 1;
            follows = false;
        }
    }
    objects
}

fn legacy_object(contents: &[u8], at: usize) -> Option<(u32, String, Vec<Item>, usize)> {
    let id = View::u32_le_at(contents, at)?;
    let length = usize::from(*contents.get(at + 4)?);
    let after = at + 5 + length;
    let name = contents.get(at + 5..after)?;
    if name.iter().any(|byte| !(b' '..=b'~').contains(byte))
        || View::u32_le_at(contents, after)? != 0
    {
        return None;
    }
    let name = std::str::from_utf8(name).ok()?.to_owned();
    let (items, stop) = legacy_items(contents, after + 4)?;
    Some((id, name, items, stop))
}

fn legacy_items(contents: &[u8], mut at: usize) -> Option<(Vec<Item>, usize)> {
    let mut starts = Vec::new();
    loop {
        contents.get(at..at.checked_add(LEGACY_ITEM_LEN)?)?;
        let kind = View::u16_le_at(contents, at)?;
        let start = usize::try_from(View::u64_le_at(contents, at + 16)?).ok()?;
        at += LEGACY_ITEM_LEN;
        if kind == 0 {
            let ends = starts
                .iter()
                .skip(1)
                .map(|(_, start)| *start)
                .chain([start]);
            let items = starts
                .iter()
                .zip(ends)
                .map(|(&(kind, start), end)| Item {
                    kind,
                    span: start..end,
                })
                .collect();
            return Some((items, at));
        }
        if View::u32_le_at(contents, at - LEGACY_ITEM_LEN + 4)? != 1
            || View::u32_le_at(contents, at - LEGACY_ITEM_LEN + 12)? != 0
            || starts.len() == MAX_ITEMS
        {
            return None;
        }
        starts.push((kind, start));
    }
}

/// The work that reads the shapes of a scene whose `Shape Data` is `data`: one
/// read of each byte, since items do not overlap and a profile serves one shape.
pub(crate) fn work(data: &[u8]) -> WorkBudget {
    WorkBudget::new(data.len())
}

/// The feature objects whose `Brep Data` ends lie in `span`, the child node of
/// a part and its result record without the end of the record.
pub(crate) fn modern_part(
    objects: &[ObjectItems],
    span: Range<usize>,
    data: &[u8],
    work: &WorkBudget,
) -> Vec<FeatureObject> {
    features(
        objects
            .iter()
            .enumerate()
            .filter(|(_, object)| span.start < object.end && object.end < span.end)
            .map(|(at, _)| at),
        objects,
        data,
        false,
        work,
    )
}

/// The feature objects of the legacy part that `node` of the scene tree names.
///
/// The children of a node are the shapes of the part. Their objects come
/// before the object of the part, each part in it directly after its own
/// shapes. A part whose objects are not those of its node has no shapes here.
pub(crate) fn legacy_part(
    objects: &[ObjectItems],
    node: &AccessNode,
    data: &[u8],
    work: &WorkBudget,
) -> Vec<FeatureObject> {
    let own = objects
        .iter()
        .enumerate()
        .filter(|(_, object)| object.id == Some(node.id) && object.has(PART_ITEM))
        .find_map(|(at, _)| children(objects, at, node));
    let Some((own, _)) = own else {
        return Vec::new();
    };
    let mut shapes = features(own.into_iter(), objects, data, true, work);
    let sources: HashMap<u32, u32> = node
        .children
        .iter()
        .filter_map(|child| match child.copy_path[..] {
            [part, source] if part == node.id => Some((child.id, source)),
            _ => None,
        })
        .collect();
    for shape in shapes.iter_mut().filter(|shape| shape.record.is_none()) {
        shape.source = sources.get(&shape.id).copied();
    }
    shapes
}

/// The objects of the children of `node`, whose object is `at`, in stored
/// order, and the first object that serves them.
fn children(objects: &[ObjectItems], at: usize, node: &AccessNode) -> Option<(Vec<usize>, usize)> {
    let mut left: HashMap<u32, &AccessNode> = node
        .children
        .iter()
        .map(|child| (child.id, child))
        .collect();
    (left.len() == node.children.len()).then_some(())?;
    let mut own = Vec::with_capacity(left.len());
    let mut next = at;
    while !left.is_empty() {
        next = next.checked_sub(1)?;
        let object = &objects[next];
        if object.has(CURVE_ITEM) {
            continue;
        }
        let child = left.remove(&object.id?)?;
        own.push(next);
        if object.has(PART_ITEM) {
            next = children(objects, next, child)?.1;
        }
    }
    own.reverse();
    Some((own, next))
}

fn features(
    own: impl Iterator<Item = usize>,
    objects: &[ObjectItems],
    data: &[u8],
    legacy: bool,
    work: &WorkBudget,
) -> Vec<FeatureObject> {
    own.filter_map(|at| {
        let object = &objects[at];
        let id = object.id?;
        let profile = at
            .checked_sub(1)
            .map(|before| &objects[before])
            .filter(|object| object.has(CURVE_ITEM));
        let stored = object
            .stored_len(data)
            .zip(profile.map_or(Some(0), |profile| profile.stored_len(data)))
            .and_then(|(own, profile)| own.checked_add(profile));
        // Without the work to read its items, a shape has no known kind.
        let data = if stored.is_some_and(|stored| work.charge_by(stored)) {
            data
        } else {
            &[]
        };
        Some(feature(id, object, profile, data, legacy))
    })
    .collect()
}

fn feature(
    id: u32,
    object: &ObjectItems,
    profile: Option<&ObjectItems>,
    data: &[u8],
    legacy: bool,
) -> FeatureObject {
    let sweep = object.all(SWEEP_ITEM, data).next();
    let part = object.all(PART_ITEM, data).next();
    let loft = object.all(LOFT_ITEM, data).next();
    let shell = object.all(SHELL_ITEM, data).next();
    let record = if legacy {
        sweep.or(part).or(loft).or(shell).and_then(|bytes| {
            let words = [View::u32_le_at(bytes, 0)?, View::u32_le_at(bytes, 4)?];
            (words == [1, 1])
                .then(|| View::u32_le_at(bytes, 8))
                .flatten()
                .and_then(|offset| usize::try_from(offset).ok())
                .map(RecordKey::Start)
        })
    } else {
        Some(RecordKey::End(object.end))
    };
    let shape = if let Some(bytes) = sweep {
        sweep_shape(bytes, profile, data, legacy)
    } else if object.has(EDGE_TREATMENT_ITEM) {
        edge_treatment(object, data)
    } else if let Some(bytes) = loft {
        Some(loft_shape(bytes))
    } else if let Some(bytes) = shell {
        Some(shell_shape(bytes))
    } else {
        part.map(|_| Shape::Part)
    };
    FeatureObject {
        id,
        name: object.name.clone(),
        source: None,
        record,
        shape: shape.unwrap_or(Shape::Other),
        placement: placement(object, data),
    }
}

fn edge_treatment(object: &ObjectItems, data: &[u8]) -> Option<Shape> {
    let table = object.table(EDGE_TREATMENT_ITEM, EDGE_TREATMENT_TABLE, 0, data)?;
    let size = |slot| Some(table.real(slot).filter(|_| table.is_set(slot))? * M_TO_MM);
    Some(Shape::EdgeTreatment {
        kind: table.integer(1),
        sizes: [size(3), size(4)],
    })
}

const REMOVES: u32 = 1;
const HOLLOW_MODE: u32 = 13;
const HOLLOW_THICKNESS: u32 = 14;
const TURN: u32 = 37;
/// The angle from the profile normal to the sides, negative where the sides
/// lean to the material.
const DRAFT: u32 = 47;
const AHEAD: u32 = 55;
const BEHIND: u32 = 56;
const SHELL_THICKNESS: u32 = 57;

/// Slots of the sweep table whose meaning is not known, with the one value
/// that the swept shapes of this section hold.
const CONSTANT: [(u32, i32); 3] = [(62, 3), (75, 1), (78, 2)];

/// The kind of an end at a stored distance.
const AT_DISTANCE: u32 = 0;
/// The kind of an end that goes through the part.
const THROUGH_ALL: u32 = 1;
/// The kind of an end that stops at a face of the part.
const UP_TO_FACE: u32 = 2;

fn loft_shape(bytes: &[u8]) -> Shape {
    let Some((table, _)) = find_table(bytes, LOFT_TABLE) else {
        return Shape::Loft { removes: None };
    };
    let removes = if !table.is_set(REMOVES) {
        Some(false)
    } else if table.integer(REMOVES) == Some(1) {
        Some(true)
    } else {
        None
    };
    Shape::Loft { removes }
}

fn shell_shape(bytes: &[u8]) -> Shape {
    let Some((table, _)) = find_table(bytes, SHELL_TABLE) else {
        return Shape::Shell { thickness: None };
    };
    let thickness = (table.integer(REMOVES) == Some(1))
        .then(|| {
            table
                .real(SHELL_THICKNESS)
                .filter(|value| table.is_set(SHELL_THICKNESS) && *value > 0.0)
                .map(|value| value * M_TO_MM)
        })
        .flatten();
    Shape::Shell { thickness }
}

fn sweep_shape(
    bytes: &[u8],
    profile: Option<&ObjectItems>,
    data: &[u8],
    legacy: bool,
) -> Option<Shape> {
    let (table, rest) = find_table(bytes, SWEEP_TABLE)?;
    let revolved = match (table.is_set(TURN), table.is_set(AHEAD)) {
        (true, false) => true,
        (false, true) => false,
        _ => return None,
    };
    let removes = match table.integer(REMOVES) {
        None => Some(false),
        Some(1) => Some(true),
        Some(_) => None,
    };
    let known = table.set().all(|index| {
        [REMOVES, TURN, DRAFT, AHEAD, BEHIND].contains(&index)
            || CONSTANT
                .iter()
                .any(|&(slot, value)| slot == index && table.integer(slot) == Some(value))
    });
    let end_kinds = (!revolved)
        .then(|| {
            Some([
                View::u32_le_at(rest, ends::BEHIND)?,
                View::u32_le_at(rest, ends::AHEAD)?,
            ])
        })
        .flatten();
    let has_up_to_face = end_kinds.is_some_and(|[behind, ahead]| {
        [behind, ahead].iter().all(|kind| *kind <= UP_TO_FACE)
            && [behind, ahead].contains(&UP_TO_FACE)
    });
    let swept = (|| {
        let removes = removes?;
        let extent = if revolved {
            let turn = table.real(TURN).filter(|_| !table.is_set(BEHIND))?;
            (!table.is_set(DRAFT)).then_some(Extent::Turn(turn))?
        } else {
            let [behind, ahead] = end_kinds?;
            if has_up_to_face {
                return None;
            }
            let end = |kind: u32, slot: u32| match kind {
                AT_DISTANCE => Some(End::At(table.real(slot)? * M_TO_MM)),
                THROUGH_ALL => Some(End::ThroughAll),
                _ => None,
            };
            Extent::Length {
                behind: end(behind, BEHIND)?,
                ahead: end(ahead, AHEAD)?,
            }
        };
        known.then_some(Swept {
            profile: self::profile(profile?, data, legacy)?,
            extent,
            draft: -table.real(DRAFT).unwrap_or(0.0),
            removes,
        })
    })();
    let special = if swept.is_some() {
        None
    } else if let (true, true, Some(removes)) = (known, has_up_to_face, removes) {
        Some(SpecialSweep::UpToFace { removes })
    } else if let (Some(removes), Some(1..=3)) = (removes, table.integer(HOLLOW_MODE)) {
        table
            .real(HOLLOW_THICKNESS)
            .filter(|value| table.is_set(HOLLOW_THICKNESS) && value.is_finite() && *value > 0.0)
            .map(|value| SpecialSweep::Hollow {
                removes,
                thickness: value * M_TO_MM,
            })
    } else {
        None
    };
    Some(Shape::Sweep {
        revolved,
        swept,
        special,
    })
}

/// The first parameter table of `wanted_kind` in an item, and the bytes
/// after it. A topology block of no stored length precedes it, so the table is
/// the first position that reads as one.
fn find_table(bytes: &[u8], wanted_kind: u32) -> Option<(ParameterTable, &[u8])> {
    let mut at = 0;
    while let Some(found) = find_from(bytes, &[0xff, 0xff, 0xff], at) {
        at = found + 1;
        let read = found.checked_sub(1).and_then(|start| {
            let (table, end) = ParameterTable::read(&bytes[start..])?;
            Some((table, &bytes[start + end..]))
        });
        if let Some(read) = read.filter(|(table, _)| table.kind == wanted_kind) {
            return Some(read);
        }
    }
    None
}

fn profile(object: &ObjectItems, data: &[u8], legacy: bool) -> Option<Profile> {
    let table = object.table(PLACEMENT_ITEM, PLACEMENT_TABLE, FRAME_PREFIX, data)?;
    let mut curves = Vec::new();
    for bytes in object.all(CURVE_ITEM, data) {
        curves.push(curve(bytes, legacy)?);
    }
    (object.has(SIZE_ITEM)).then_some(())?;
    Some(Profile {
        frame: table_frame(&table)?,
        curves,
    })
}

const CURVE_X: u32 = 1;
const CURVE_Y: u32 = 2;
/// The radius of a rounded corner, and the x component of the vector from the
/// centre of a circle to a point on it.
const CURVE_RADIUS: u32 = 3;
/// Whether an edge is an arc, and the y component of the vector from the
/// centre of a circle to a point on it.
const CURVE_FLAG: u32 = 4;
const CURVE_BULGE: u32 = 9;
const CURVE_CODE: u32 = 10;

const LINE_EDGE: u32 = 0;
const ARC_EDGE: u32 = 1;
const CIRCLE_EDGE: u32 = 3;
const CORNER_EDGE: u32 = 7;

/// The distance up to which two stored points are the same.
const COINCIDENT_MM: f64 = 1.0e-9;

/// Codes of the first point of a construction line.
const CONSTRUCTION_CODES: [f64; 2] = [2.0, 4.0];
/// The code of the centre of a construction circle in a legacy scene. The
/// points of a modern profile have the same code.
const CONSTRUCTION_CIRCLE: f64 = 1.0;

fn curve(bytes: &[u8], legacy: bool) -> Option<Curve> {
    let (table, end) = ParameterTable::read(bytes.get(CURVE_PREFIX..)?)?;
    if table.kind != CURVE_TABLE {
        return None;
    }
    let edges = bytes.get(CURVE_PREFIX + end..)?;
    let count = usize::try_from(View::u32_le_at(edges, 0)?).ok()?;
    let first_edge = View::u32_le_at(edges, 4)?;
    let (x, y) = (table.reals(CURVE_X)?, table.reals(CURVE_Y)?);
    let radius = table.reals(CURVE_RADIUS)?;
    let codes = table.reals(CURVE_CODE)?;
    if count == 0 || count >= x.len() {
        return None;
    }
    let point = |at: usize| Some([x.get(at)? * M_TO_MM, y.get(at)? * M_TO_MM]);
    let points: Vec<[f64; 2]> = (0..=count).map(point).collect::<Option<_>>()?;
    if first_edge == CIRCLE_EDGE {
        let across = table.reals(CURVE_FLAG).unwrap_or_default();
        let to_circle = [
            radius.get(1)? * M_TO_MM,
            across.get(1).copied().unwrap_or(0.0) * M_TO_MM,
        ];
        let [center, end] = points[..] else {
            return None;
        };
        let from_center = [end[0] - center[0], end[1] - center[1]];
        return (end == center || apart(from_center, to_circle) <= COINCIDENT_MM).then_some(
            Curve::Circle {
                center,
                radius: apart(to_circle, [0.0; 2]),
                construction: legacy && *codes.first()? == CONSTRUCTION_CIRCLE,
            },
        );
    }
    if CONSTRUCTION_CODES.contains(codes.first()?) {
        (count == 1 && first_edge == LINE_EDGE).then_some(())?;
        return Some(if apart(points[0], points[1]) > COINCIDENT_MM {
            Curve::Construction {
                points: [points[0], points[1]],
            }
        } else {
            Curve::Chain(Loop {
                segments: Vec::new(),
            })
        });
    }
    if ![LINE_EDGE, ARC_EDGE, CORNER_EDGE].contains(&first_edge) {
        return None;
    }
    let bulge = match table.reals(CURVE_BULGE) {
        Some(bulge) => bulge,
        None if first_edge != ARC_EDGE => vec![0.0; x.len()],
        None => return None,
    };
    let edges = points
        .windows(2)
        .zip(bulge.get(1..=count)?)
        .zip(radius.get(1..=count)?)
        .map(|((ends, &bulge), &radius)| Edge {
            segment: Segment {
                start: ends[0],
                end: ends[1],
                bulge,
            },
            radius: radius * M_TO_MM,
        })
        .collect();
    Some(Curve::Chain(Loop {
        segments: rounded(edges)?,
    }))
}

struct Edge {
    segment: Segment,
    radius: f64,
}

impl Edge {
    fn is_empty(&self) -> bool {
        apart(self.segment.start, self.segment.end) <= COINCIDENT_MM
    }
}

/// The segments of a chain of stored edges.
///
/// An edge whose ends coincide is no curve. Where it stores a radius, it
/// rounds the corner between the lines before and after it. The first line of a
/// closed chain comes after its last one.
fn rounded(mut edges: Vec<Edge>) -> Option<Vec<Segment>> {
    let leading = edges.iter().take_while(|edge| edge.is_empty()).count();
    edges.rotate_left(leading);
    let mut segments: Vec<Segment> = Vec::with_capacity(edges.len());
    let mut corner = None;
    for edge in edges {
        let Edge { segment, radius } = edge;
        match (edge.is_empty(), radius == 0.0) {
            (true, true) => {}
            (true, false) if corner.is_none() => corner = Some(radius),
            (false, true) => {
                let Some(radius) = corner.take() else {
                    segments.push(segment);
                    continue;
                };
                let before = segments.pop()?;
                segments.extend(before.rounded(segment, radius)?);
            }
            _ => return None,
        }
    }
    if let Some(radius) = corner {
        let [first, .., last] = &mut segments[..] else {
            return None;
        };
        (apart(last.end, first.start) <= COINCIDENT_MM).then_some(())?;
        let [before, arc, after] = last.rounded(*first, radius)?;
        (*first, *last) = (after, before);
        segments.push(arc);
    }
    Some(segments)
}

/// The map from the feature frame into the part frame: the placement after the
/// inverse of the anchor. `None` where the object also stores the matrix of
/// the map and the two do not agree.
fn placement(object: &ObjectItems, data: &[u8]) -> Option<Transform> {
    let anchor = object.table(ANCHOR_ITEM, ANCHOR_TABLE, FRAME_PREFIX, data)?;
    let placement = object.table(PLACEMENT_ITEM, PLACEMENT_TABLE, FRAME_PREFIX, data)?;
    let placed = table_frame(&placement)?
        .compose(table_frame(&anchor)?.try_inverse_affine().ok()?)
        .ok()?;
    let bytes = object.all(MATRIX_ITEM, data).next();
    match bytes.and_then(matrix) {
        None => Some(placed),
        Some(stored) => stored
            .agrees_with(placed, FRAME_TOLERANCE_MM, FRAME_AXIS_TOLERANCE)
            .then_some(stored),
    }
}

const FRAME_TOLERANCE_MM: f64 = 1.0e-6;
const FRAME_AXIS_TOLERANCE: f64 = 1.0e-9;

fn matrix(bytes: &[u8]) -> Option<Transform> {
    let (table, end) = ParameterTable::read(bytes)?;
    if table.kind != MATRIX_TABLE {
        return None;
    }
    let m = View::finite_f64s_le_at::<16>(bytes, end + MATRIX_WORDS)?;
    if m[3] != 0.0 || m[7] != 0.0 || m[11] != 0.0 || m[15] != 1.0 {
        return None;
    }
    Transform::affine([0, 1, 2].map(|column| {
        [
            m[column],
            m[4 + column],
            m[8 + column],
            m[12 + column] * M_TO_MM,
        ]
    }))
}

fn table_frame(table: &ParameterTable) -> Option<Transform> {
    frame(table, M_TO_MM)
}

#[cfg(test)]
mod tests;
