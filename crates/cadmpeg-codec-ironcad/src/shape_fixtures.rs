// SPDX-License-Identifier: Apache-2.0
//! Builders for `Shape Contents` objects and `Shape Data` items, in the
//! layouts of `ironcad.md` §6 to §6.3.

/// The two forms of the streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Dialect {
    Modern,
    Legacy,
}

/// The content of one parameter slot.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Slot<'a> {
    Unset,
    Lengths(&'a [f64]),
    Angle(f64),
    Integer(i32),
    /// A length that a formula drives.
    Formula(&'a str, f64),
}

pub(crate) fn words(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn halves(values: [u16; 3]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

fn count(length: usize) -> u32 {
    u32::try_from(length).unwrap()
}

fn slot(dialect: Dialect, index: u32, slot: Slot<'_>) -> Vec<u8> {
    let reals = |kind: u16, values: &[f64]| {
        let array = if values.len() == 1 { 0 } else { 0x8000 };
        let mut out = halves([kind | array, u16::try_from(values.len()).unwrap(), 0]);
        out.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        out
    };
    let (elements, formula, content) = match slot {
        Slot::Unset => (1, None, halves([1, 1, 0x1000])),
        Slot::Lengths(values) => (values.len(), None, reals(1, values)),
        Slot::Angle(value) => (1, None, reals(2, &[value])),
        Slot::Integer(value) => {
            let mut out = halves([0x100, 1, 0]);
            out.extend(value.to_le_bytes());
            (1, None, out)
        }
        Slot::Formula(text, value) => (1, Some(text), reals(1, &[value])),
    };
    let mut out = words(&[0, index, count(elements), u32::from(formula.is_some())]);
    if let Some(text) = formula {
        match dialect {
            Dialect::Modern => {
                out.extend(words(&[0, 1]));
                out.extend(crate::test_support::name(text));
            }
            Dialect::Legacy => {
                out.extend(words(&[0, 0x0123_4567]));
                out.push(u8::try_from(text.len()).unwrap());
                out.extend_from_slice(text.as_bytes());
            }
        }
    }
    out.extend(content);
    out
}

/// A parameter table of `kind`.
pub(crate) fn table(dialect: Dialect, kind: u32, slots: &[(u32, Slot<'_>)]) -> Vec<u8> {
    let mut body = words(&[4, kind, 0, count(slots.len())]);
    for &(index, value) in slots {
        body.extend(slot(dialect, index, value));
    }
    let mut out = match dialect {
        Dialect::Modern => {
            let mut out = (-4_i32).to_le_bytes().to_vec();
            out.extend(words(&[count(body.len())]));
            out
        }
        Dialect::Legacy => (-3_i32).to_le_bytes().to_vec(),
    };
    out.extend(body);
    out
}

/// An anchor (`5`) or a placement (`6`) table behind its prefix.
pub(crate) fn frame_item(
    dialect: Dialect,
    kind: u32,
    translation: [f64; 3],
    axis: [f64; 3],
    angle: f64,
) -> Vec<u8> {
    let mut out = words(&[0]);
    let lengths = translation.map(|value| [value]);
    let axes = axis.map(|value| [value]);
    out.extend(table(
        dialect,
        kind,
        &[
            (1, Slot::Lengths(&lengths[0])),
            (2, Slot::Lengths(&lengths[1])),
            (3, Slot::Lengths(&lengths[2])),
            (4, Slot::Lengths(&axes[0])),
            (5, Slot::Lengths(&axes[1])),
            (6, Slot::Lengths(&axes[2])),
            (7, Slot::Angle(angle)),
        ],
    ));
    out
}

/// A profile curve item: the points and bulges of a curve, the code of its
/// first point, and the kind of its edges.
pub(crate) fn curve_item(
    dialect: Dialect,
    points: &[[f64; 2]],
    radius: f64,
    bulges: &[f64],
    code: f64,
    edges: &[u32],
) -> Vec<u8> {
    let column = |axis: usize| -> Vec<f64> { points.iter().map(|point| point[axis]).collect() };
    let mut radii = vec![0.0; points.len()];
    radii[1] = radius;
    let mut codes = vec![1.0; points.len()];
    codes[0] = code;
    let mut out = words(&[0, 1]);
    out.extend(table(
        dialect,
        4,
        &[
            (1, Slot::Lengths(&column(0))),
            (2, Slot::Lengths(&column(1))),
            (3, Slot::Lengths(&radii)),
            (9, Slot::Lengths(bulges)),
            (10, Slot::Lengths(&codes)),
        ],
    ));
    out.extend(words(&[count(edges.len())]));
    for (id, &kind) in edges.iter().enumerate() {
        out.extend(words(&[kind, count(id) + 3]));
    }
    out.extend(words(&[0]));
    out
}

/// A closed rectangle in metres.
pub(crate) fn rectangle_item(dialect: Dialect, low: [f64; 2], high: [f64; 2]) -> Vec<u8> {
    let points = [low, [high[0], low[1]], high, [low[0], high[1]], low];
    curve_item(
        dialect,
        &points,
        0.0,
        &[1.0, 0.0, 0.0, 0.0, 0.0],
        0.0,
        &[0; 4],
    )
}

pub(crate) fn circle_item(dialect: Dialect, center: [f64; 2], radius: f64) -> Vec<u8> {
    let code = match dialect {
        Dialect::Modern => 1.0,
        Dialect::Legacy => 0.0,
    };
    curve_item(dialect, &[center, center], radius, &[1.0, -1.0], code, &[3])
}

/// An object with its lead items and its second item list, each item a kind
/// and its `Shape Data` bytes.
pub(crate) struct Object<'a> {
    pub(crate) id: u32,
    pub(crate) name: &'a str,
    pub(crate) end: u64,
    pub(crate) lead: Vec<(u16, Vec<u8>)>,
    pub(crate) items: Vec<(u16, Vec<u8>)>,
}

/// The `Shape Contents` and `Shape Data` payloads of `objects`.
pub(crate) fn streams(dialect: Dialect, objects: &[Object<'_>]) -> (Vec<u8>, Vec<u8>) {
    let mut contents = match dialect {
        Dialect::Modern => words(&[0x26d]),
        Dialect::Legacy => words(&[0x9c]),
    };
    let mut data = vec![0xee; 7];
    for object in objects {
        match dialect {
            Dialect::Modern if object.items.is_empty() => {
                contents.extend(crate::test_support::name(object.name));
                modern_items(&mut contents, &mut data, &object.lead, object.end);
            }
            Dialect::Modern => {
                if let Some((kind, _)) = object.lead.first() {
                    let first = if *kind == 13 { "" } else { "Block" };
                    contents.extend(crate::test_support::name(first));
                    modern_items(&mut contents, &mut data, &object.lead, object.end);
                }
                // The header overlaps the end of the lead terminator.
                if object.lead.is_empty() {
                    contents.extend(modern_header(object));
                } else {
                    contents.extend(words(&[object.id]));
                }
                contents.extend(crate::test_support::name(object.name));
                contents.extend(words(&[0]));
                modern_items(&mut contents, &mut data, &object.items, object.end);
            }
            Dialect::Legacy => {
                if !object.lead.is_empty() {
                    legacy_items(&mut contents, &mut data, &object.lead);
                }
                contents.extend(words(&[object.id]));
                contents.push(u8::try_from(object.name.len()).unwrap());
                contents.extend_from_slice(object.name.as_bytes());
                contents.extend(words(&[0]));
                legacy_items(&mut contents, &mut data, &object.items);
            }
        }
    }
    (contents, data)
}

fn modern_header(object: &Object<'_>) -> Vec<u8> {
    let mut out = words(&[0x26d]);
    out.extend(object.end.to_le_bytes());
    out.extend(words(&[0, object.id]));
    out
}

fn modern_items(contents: &mut Vec<u8>, data: &mut Vec<u8>, items: &[(u16, Vec<u8>)], end: u64) {
    let mut item = |handle: u64, kind: u16, start: usize, size: usize| {
        contents.extend(words(&[4]));
        contents.extend(handle.to_le_bytes());
        contents.extend(kind.to_le_bytes());
        contents.extend(1_u16.to_le_bytes());
        contents.extend(0_u64.to_le_bytes());
        contents.extend(u64::try_from(start).unwrap().to_le_bytes());
        contents.extend(words(&[16, count(size), 0x26d]));
        contents.extend(end.to_le_bytes());
        contents.extend(words(&[0]));
    };
    for (kind, bytes) in items {
        item(1, *kind, data.len(), bytes.len());
        data.extend_from_slice(bytes);
    }
    item(u64::MAX, 0, data.len(), 0);
}

fn legacy_items(contents: &mut Vec<u8>, data: &mut Vec<u8>, items: &[(u16, Vec<u8>)]) {
    let mut item = |kind: u16, start: usize| {
        contents.extend(kind.to_le_bytes());
        contents.extend(0_u16.to_le_bytes());
        contents.extend(words(&[1, 0, 0]));
        contents.extend(u64::try_from(start).unwrap().to_le_bytes());
    };
    for (kind, bytes) in items {
        item(*kind, data.len());
        data.extend_from_slice(bytes);
    }
    item(0, data.len());
}
