// SPDX-License-Identifier: Apache-2.0
//! Bounded datum definition rows in `FeatDefsDtm`.

use crate::loss::CreoLossCode;
use crate::psb;
use crate::scalar::{frame_scalar, named_constant, replace_constant_tail};
use cadmpeg_core::bytes::{find_from, find_iter};
use cadmpeg_core::decode::{exactly_one, View};
use cadmpeg_ir::report::loss::LossNote;

const TABLE: &[u8] = b"\xe0\x00feat_defs_";
const ROW: &[u8] = b"\xf6\x02";
const EPS_FRAME: f64 = 1.0e-9;

/// A scalar of a datum definition row: the frame lattice, and the constants
/// `05`, `0d`, and `0e`, which the shared lattice does not accept.
fn definition_scalar(head: u8, view: &mut View<'_>) -> Option<f64> {
    let constant = |selector| {
        matches!(selector, 0x05 | 0x0d | 0x0e)
            .then(|| named_constant(selector))
            .flatten()
    };
    if let Some(value) = constant(head) {
        return Some(value);
    }
    if head <= 0x02 {
        let mut tail = *view;
        if let Some(base) = constant(tail.u8()?) {
            let value = replace_constant_tail(base, &mut tail, usize::from(head).checked_add(1)?)
                .filter(|value| value.is_finite())?;
            *view = tail;
            return Some(value);
        }
    }
    frame_scalar(head, view)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Instruction {
    pub(crate) kind: u32,
    pub(crate) value: f64,
    pub(crate) parent: Option<u32>,
    pub(crate) reference: Option<u32>,
    pub(crate) dimension: Option<u32>,
    pub(crate) geometry: Option<u32>,
}

#[derive(Debug, Clone)]
pub(crate) struct Row {
    pub(crate) feature: u32,
    pub(crate) class: u32,
    pub(crate) values: [f64; 12],
    pub(crate) repeated: [f64; 12],
    pub(crate) instructions: Vec<Instruction>,
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) boundary_assumed: bool,
    pub(crate) parent_compatible: bool,
}

pub(crate) fn agree(a: &[f64], b: &[f64]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.is_finite()
                && b.is_finite()
                && (a - b).abs() <= EPS_FRAME * a.abs().max(b.abs()).max(1.0)
        })
}

/// A stored number, or the null that stands in its place.
pub(crate) struct Nullable(Option<u32>);

pub(crate) struct Cursor<'a>(pub View<'a>);
impl<'a> Cursor<'a> {
    pub(crate) fn new(body: &'a [u8]) -> Self {
        Self(View::over_retained(body))
    }
    pub(crate) fn expect(&mut self, bytes: &[u8]) -> Option<()> {
        psb::expect(&mut self.0, bytes)
    }
    pub(crate) fn peek(&self) -> Option<u8> {
        self.0.unread().first().copied()
    }
    pub(crate) fn number(&mut self) -> Option<u32> {
        psb::compact(&mut self.0)
    }
    pub(crate) fn nullable(&mut self) -> Option<Nullable> {
        if self.peek() == Some(0xf6) {
            self.0.skip(1)?;
            Some(Nullable(None))
        } else {
            self.number().map(|value| Nullable(Some(value)))
        }
    }
    pub(crate) fn class(&mut self) -> Option<()> {
        psb::skip_class_ref(&mut self.0, psb::compact)
    }
    pub(crate) fn scalars<const N: usize>(&mut self) -> Option<[f64; N]> {
        let mut values = Vec::new();
        while values.len() < N {
            let stored = self.0.unread();
            let head = self.0.u8()?;
            let (value, count) = match head {
                0xe4..=0xe7 => {
                    let (count, end) = psb::repeat_run(stored, 0, psb::packed_repeat_count)?;
                    self.0.skip(end.checked_sub(1)?)?;
                    (*values.last()?, count)
                }
                _ => (definition_scalar(head, &mut self.0)?, 1),
            };
            let end = values.len().checked_add(count)?;
            (end <= N).then_some(())?;
            values.resize(end, value);
        }
        values.try_into().ok()
    }
    fn array(&mut self) -> Option<(usize, u32)> {
        let n = psb::array_count(&mut self.0, psb::compact)?;
        let n = self.0.counted(u64::from(n), 1)?.get();
        self.expect(b"\xf7")?;
        Some((n, self.number()?))
    }
    fn integers(&mut self, n: usize) -> Option<()> {
        self.0.counted(u64::try_from(n).ok()?, 1)?;
        let mut read = 0_usize;
        while read < n {
            let count = match self.peek()? {
                0xe4..=0xe7 if read > 0 => {
                    let (count, end) =
                        psb::repeat_run(self.0.unread(), 0, psb::packed_repeat_count)?;
                    self.0.skip(end)?;
                    count
                }
                0xea => {
                    self.0.skip(4)?;
                    1
                }
                _ => {
                    self.number()?;
                    1
                }
            };
            read = read.checked_add(count)?;
        }
        (read == n).then_some(())
    }
    fn find(&mut self, bytes: &[u8]) -> Option<()> {
        let n = if bytes == b"\xe3" {
            find_from(self.0.unread(), bytes, 0)?
        } else {
            exactly_one(find_iter(self.0.unread(), bytes))?
        };
        self.0.skip(n)
    }
}

struct Layout {
    instructions: u32,
    transforms: u32,
    attributes: usize,
}
struct Header {
    feature: u32,
    values: [f64; 12],
    count: usize,
    body: usize,
}

fn instruction(
    c: &mut Cursor<'_>,
    named: bool,
    attributes: Option<usize>,
) -> Option<(Instruction, usize)> {
    let label = |c: &mut Cursor<'_>, b: &[u8]| if named { c.expect(b) } else { Some(()) };
    label(c, b"\xe0\x01type\0")?;
    let kind = c.number()?;
    label(c, b"\xe0\x02offset\0")?;
    let [value] = c.scalars()?;
    label(c, b"\xe0\x01dim_id\0")?;
    let dimension = c.nullable()?.0;
    label(c, b"\xe0\x01ref_id\0")?;
    let reference = c.nullable()?.0;
    label(c, b"\xe0\x01geometry1_id\0")?;
    let parent = c.nullable()?.0;
    label(c, b"\xe0\x01geometry2_id\0")?;
    let geometry = c.nullable()?.0;
    label(c, b"\xe0\x01memb_num1\0")?;
    let first_member = c.nullable()?.0;
    label(c, b"\xe0\x01memb_num2\0")?;
    let second_member = c.nullable()?.0;
    (first_member.is_none_or(|n| n == 0) && second_member.is_none_or(|n| n == 0)).then_some(())?;
    label(c, b"\xe0\x01attr\0")?;
    let attributes = match attributes {
        Some(n) => n,
        None => {
            c.expect(b"\xf8")?;
            usize::try_from(c.number()?).ok()?
        }
    };
    (attributes <= 16).then_some(())?;
    c.integers(attributes)?;
    if named {
        c.expect(b"\xe0\x00plin_info_arr\0")?;
    } else {
        c.class()?;
    }
    if kind == 803 {
        c.expect(b"\x18\xe4")?;
    } else {
        (c.peek() == Some(0xf8)).then_some(())?;
    }
    Some((
        Instruction {
            kind,
            value,
            parent,
            reference,
            dimension,
            geometry,
        },
        attributes,
    ))
}

fn named(c: &mut Cursor<'_>) -> Option<(Row, Layout)> {
    c.expect(b"\xe0\x01id\0")?;
    let feature = c.number()?;
    c.expect(b"\xe0\x01symbol_key\0")?;
    c.nullable()?;
    c.expect(b"\xe0\x01model_type\0")?;
    (c.number()? == 2).then_some(())?;
    c.expect(
        b"\xe0\x00group_info_ptr\0\xe1\xe0\x00place_rec_ptr\0\xe3\xe0\x02local_sys\0\xf9\x04\x03",
    )?;
    let values = c.scalars()?;
    c.expect(b"\xe0\x01own_ref_id\0")?;
    c.nullable()?;
    c.expect(b"\xe0\x01orient\0")?;
    c.number()?;
    c.expect(b"\xe0\x00place_instruction_ptrs\0")?;
    let (count, instructions) = c.array()?;
    (count == 1).then_some(())?;
    c.expect(b"\xfb\xe3")?;
    let (input, attributes) = instruction(c, true, None)?;
    c.find(b"\xe0\x00trf_arr\0")?;
    c.expect(b"\xe0\x00trf_arr\0")?;
    if c.peek() == Some(0xf2) {
        c.0.skip(1)?;
    }
    let (count, transforms) = c.array()?;
    (count == 1).then_some(())?;
    c.expect(b"\xfb\xe3\xe0\x01type\0")?;
    (c.number()? == 11).then_some(())?;
    c.expect(b"\xe0\x01key\0")?;
    c.nullable()?;
    c.expect(b"\xe0\x01idx\0")?;
    (c.number()? == 0).then_some(())?;
    c.expect(b"\xe0\x02transf\0\xf9\x04\x03")?;
    let repeated = c.scalars()?;
    Some((
        Row {
            feature,
            class: 923,
            values,
            repeated,
            instructions: vec![input],
            points: Vec::new(),
            boundary_assumed: false,
            parent_compatible: true,
        },
        Layout {
            instructions,
            transforms,
            attributes,
        },
    ))
}

fn header(c: &mut Cursor<'_>, feature: u32, l: &Layout) -> Option<Header> {
    c.expect(ROW)?;
    if c.peek() == Some(0xe1) {
        c.0.skip(1)?;
    } else {
        c.expect(b"\xe3")?;
        if c.peek() == Some(0xe0) {
            c.expect(b"\xe0\x01id\0")?;
            c.number()?;
            c.expect(b"\xe0\x01type\0")?;
            c.number()?;
            c.expect(b"\xe0\x01head_feat_id\0")?;
            c.nullable()?;
            c.expect(b"\xe0\x00more_info\0\xe1")?;
        } else {
            c.class()?;
            c.number()?;
            c.number()?;
            c.nullable()?;
            c.expect(b"\xe1")?;
        }
    }
    psb::framing(&mut c.0)?;
    c.class()?;
    c.expect(b"\xe3")?;
    let values = c.scalars()?;
    c.nullable()?;
    c.number()?;
    c.class()?;
    let (count, class) = c.array()?;
    (class == l.instructions && (1..=4096).contains(&count)).then_some(())?;
    c.expect(b"\xfb\xe3\xf7")?;
    (c.number()? == class.checked_add(1)?).then_some(())?;
    Some(Header {
        feature,
        values,
        count,
        body: c.0.read_len(),
    })
}

pub(super) fn packed(n: u32) -> Option<Vec<u8>> {
    if n < 0x80 {
        return Some(vec![u8::try_from(n).ok()?]);
    }
    if n < 0x4000 {
        return Some(vec![
            0x80 | u8::try_from(n >> 8).ok()?,
            u8::try_from(n & 255).ok()?,
        ]);
    }
    (n < 0x0020_0000).then_some(())?;
    Some(vec![
        0xc0 | u8::try_from(n >> 16).ok()?,
        u8::try_from((n >> 8) & 255).ok()?,
        u8::try_from(n & 255).ok()?,
    ])
}

fn positional(body: &[u8], header: &Header, layout: &Layout, class: u32) -> Option<Row> {
    let mut cursor = Cursor::new(body);
    cursor.0.skip(header.body)?;
    let (first, _) = instruction(&mut cursor, false, Some(layout.attributes))?;
    let mut inputs = vec![first];
    let mut boundary_assumed = false;
    while inputs.len() < header.count {
        let mut direct = Cursor(cursor.0);
        let expected = (|| {
            if inputs.last()?.kind != 803 {
                direct.expect(b"\xf8\x00")?;
            }
            psb::framing(&mut direct.0)?;
            direct.class()?;
            (direct.peek() == Some(0xe3)).then_some(())
        })();
        if expected.is_some() {
            cursor = direct;
        } else {
            boundary_assumed = true;
            cursor.find(b"\xe3")?;
        }
        cursor.0.skip(1)?;
        let after = cursor.0;
        match instruction(&mut cursor, false, Some(layout.attributes)) {
            Some((next, _)) if class == 931 || next.geometry == inputs.first()?.geometry => {
                inputs.push(next);
            }
            _ => {
                cursor.0 = after;
                boundary_assumed = true;
            }
        }
    }
    let mut mark = vec![0xf7];
    mark.extend(packed(layout.transforms)?);
    mark.extend(b"\xfb\xe3\xf7");
    cursor.find(&mark)?;
    let at = cursor.0.read_len();
    let count = exactly_one((2..=4_usize).filter_map(|width| {
        let start = at.checked_sub(width)?;
        let mut before = Cursor::new(body);
        before.0.skip(start)?;
        before.expect(b"\xf8")?;
        let count = usize::try_from(before.number()?).ok()?;
        (before.0.read_len() == at).then_some(count)
    }))?;
    ((1..=4096).contains(&count) && (class != 931 || count >= header.count.checked_div(5)?))
        .then_some(())?;
    cursor.expect(&mark)?;
    (cursor.number()? == layout.transforms.checked_add(1)?).then_some(())?;
    let kind = cursor.number()?;
    cursor.nullable()?;
    let index = cursor.number()?;
    let expected = match class {
        923 => 11,
        926 => 8,
        931 => 7,
        _ => return None,
    };
    (kind == expected && index == 0).then_some(())?;
    let mut repeated: [f64; 12] = cursor.scalars()?;
    let mut points = Vec::new();
    if class == 931 {
        let groups = inputs.chunks_exact(5);
        (groups.remainder().is_empty() && !inputs.is_empty()).then_some(())?;
        for (index, group) in groups.enumerate() {
            (group.iter().map(|i| i.kind).eq([801, 48, 48, 803, 803])).then_some(())?;
            if index > 0 {
                psb::framing(&mut cursor.0)?;
                cursor.class()?;
                cursor.expect(b"\xe3")?;
                (cursor.number()? == 7).then_some(())?;
                cursor.nullable()?;
                (usize::try_from(cursor.number()?).ok()? == index).then_some(())?;
                repeated = cursor.scalars()?;
            }
            let [.., x, y, z] = repeated;
            points.push([x, y, z]);
        }
    }
    Some(Row {
        feature: header.feature,
        class,
        values: header.values,
        repeated,
        instructions: inputs,
        points,
        boundary_assumed,
        parent_compatible: true,
    })
}

fn table(body: &[u8], class: u32) -> Option<(&[u8], usize)> {
    let mut label = TABLE.to_vec();
    label.extend(class.to_string().bytes());
    label.push(0);
    let start = exactly_one(find_iter(body, &label))?.checked_add(label.len())?;
    let end = find_from(body, TABLE, start).unwrap_or(body.len());
    Some((body.get(..end)?, start))
}

fn layout(body: &[u8]) -> Option<Layout> {
    fn field<'a>(body: &'a [u8], label: &[u8]) -> Option<Cursor<'a>> {
        let start = exactly_one(find_iter(body, label))?.checked_add(label.len())?;
        Some(Cursor::new(body.get(start..)?))
    }
    let mut inputs = field(body, b"\xe0\x00place_instruction_ptrs\0")?;
    let (_, instructions) = inputs.array()?;
    // A pick payload after the instruction fields can hold its own `attr`.
    let payloads = exactly_one(find_iter(body, b"\xe0\x00plin_info_arr\0"))?;
    let mut attributes = field(body.get(..payloads)?, b"\xe0\x01attr\0")?;
    attributes.expect(b"\xf8")?;
    let attributes = usize::try_from(attributes.number()?).ok()?;
    (attributes <= 16).then_some(())?;
    let mut transforms = field(body, b"\xe0\x00trf_arr\0")?;
    if transforms.peek() == Some(0xf2) {
        transforms.0.skip(1)?;
    }
    let (_, transforms) = transforms.array()?;
    Some(Layout {
        instructions,
        transforms,
        attributes,
    })
}

fn boundaries(body: &[u8], start: usize) -> Vec<(u32, usize)> {
    find_iter(body, ROW)
        .filter(|mark| *mark >= start)
        .filter_map(|mark| {
            exactly_one((2..=4_usize).filter_map(|width| {
                let start = mark.checked_sub(width)?;
                let mut c = Cursor::new(body);
                c.0.skip(start)?;
                c.expect(b"\xe3")?;
                let feature = c.number()?;
                (feature != 0 && c.0.read_len() == mark).then_some((feature, start))
            }))
        })
        .take(4096)
        .collect()
}

fn read_rows(body: &[u8], losses: &mut Vec<LossNote>) -> (Vec<Row>, Vec<(u32, u32)>) {
    let mut rows = Vec::new();
    let mut owners = Vec::new();
    let plane_layout = table(body, 923).and_then(|(body, _)| layout(body));
    for class in [923, 926, 931] {
        let mut label = TABLE.to_vec();
        label.extend(class.to_string().bytes());
        label.push(0);
        if find_iter(body, &label).take(2).count() > 1 {
            losses.push(
                CreoLossCode::DatumRecordUnread
                    .note(format!("FeatDefsDtm class {class}: repeated table")),
            );
            continue;
        }
        let Some((body, start)) = table(body, class) else {
            continue;
        };
        let mut c = Cursor::new(body);
        let opening = (|| {
            c.0.skip(start)?;
            if c.peek() == Some(0xf2) {
                c.0.skip(1)?;
            }
            let (count, _) = c.array()?;
            (1..=4096).contains(&count).then_some(())?;
            c.expect(b"\xfb\xe3")?;
            if class == 923 {
                let mut identity = c.0;
                psb::expect(&mut identity, b"\xe0\x01id\0")?;
                let feature = psb::compact(&mut identity)?;
                (feature != 0).then_some(())?;
                Some((count, feature, c.0.read_len(), true))
            } else {
                c.expect(b"\xf7")?;
                c.number()?;
                let start = c.0.read_len();
                let feature = c.number()?;
                (feature != 0).then_some(())?;
                Some((count, feature, start, false))
            }
        })();
        let Some((count, first, first_start, named_first)) = opening else {
            losses.push(
                CreoLossCode::DatumRecordUnread
                    .note(format!("FeatDefsDtm class {class}: table header unread")),
            );
            continue;
        };
        let mut bounds = vec![(first, first_start)];
        bounds.extend(boundaries(body, c.0.read_len()));
        if bounds.len() > count {
            losses.push(CreoLossCode::DatumRecordUnread.note(format!(
                "FeatDefsDtm class {class}: row boundaries exceed the declared count"
            )));
            continue;
        }
        for (index, &(feature, start)) in bounds.iter().enumerate() {
            owners.push((feature, class));
            let end = index
                .checked_add(1)
                .and_then(|i| bounds.get(i))
                .map_or(body.len(), |(_, at)| *at);
            let row = (|| {
                let bounded = body.get(..end)?;
                let layout = plane_layout.as_ref()?;
                let mut c = Cursor::new(bounded);
                c.0.skip(start)?;
                if index == 0 && named_first {
                    return named(&mut c).map(|(row, _)| row);
                }
                if index > 0 {
                    c.expect(b"\xe3")?;
                    (c.number()? == feature).then_some(())?;
                } else {
                    (c.number()? == feature).then_some(())?;
                }
                let header = header(&mut c, feature, layout)?;
                positional(bounded, &header, layout, class)
            })();
            if let Some(row) = row {
                if row.boundary_assumed {
                    losses.push(CreoLossCode::DatumRecordBoundaryAssumed.note(format!("FeatDefsDtm class {class} feature {feature}: instruction boundaries through unread pick payloads are assumed")).with_entity(crate::identity::text(&crate::identity::MODEL_FEATURE, feature)));
                }
                rows.push(row);
            } else {
                losses.push(
                    CreoLossCode::DatumRecordUnread
                        .note(format!(
                            "FeatDefsDtm class {class} feature {feature}: bounded record unread"
                        ))
                        .with_entity(crate::identity::text(
                            &crate::identity::MODEL_FEATURE,
                            feature,
                        )),
                );
            }
        }
        if bounds.len() < count {
            losses.push(CreoLossCode::DatumRecordUnread.note(format!(
                "FeatDefsDtm class {class}: declared rows have unread boundaries"
            )));
        }
    }
    (rows, owners)
}

pub(crate) fn owners(body: &[u8], losses: &mut Vec<LossNote>) -> Vec<(u32, u32)> {
    read_rows(body, losses).1
}

pub(crate) fn rows(body: &[u8]) -> Vec<Row> {
    read_rows(body, &mut Vec::new()).0
}

#[cfg(test)]
mod tests;
