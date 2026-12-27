//! Named scalar records, operands and feature object names.

use super::parameter_classes::{ambiguous_count_cell, count_cell, count_trailer};
use super::relation_records::{
    compact_scalar_layout, legacy_scalar_layout, scalar_role, shifted_value_only_scalar_trailer,
};
use super::{
    is_class_token, scalar_header_end, CLASS_MARKER, COMPACT_SCALAR_HEADER, NAME_MARKER,
    SCALAR_HEADER, VALUE_ONLY_SCALAR_HEADER,
};
use crate::carchive::declaration::schema_one_declarations;
use crate::records::{
    Feature, FeatureHistory, FeatureInputLane, FeatureInputName, FeatureInputOperand,
    FeatureInputOperandKind, FeatureInputScalar, FeatureInputScalarRole,
};
use cadmpeg_core::decode::{u64_from_index, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::layout::feature_input_class_reference_trailer as class_reference;
use crate::layout::feature_input_operand_cell12 as operand_cell;
use crate::layout::feature_input_padded_scalar_cell as padded;
use crate::layout::feature_input_padded_sketch_trailer as padded_sketch;
use crate::records::ObjectId;
use crate::sole::unanimous;

/// The scalars that state a dimension, of those that hold its name: the driving
/// ones, or the native ones where none drives.
pub(crate) fn stating<T>(
    mut scalars: Vec<T>,
    role: impl Fn(&T) -> FeatureInputScalarRole,
) -> Vec<T> {
    let drives = |scalar: &T| role(scalar) == FeatureInputScalarRole::Driving;
    let stating = if scalars.iter().any(drives) {
        FeatureInputScalarRole::Driving
    } else {
        FeatureInputScalarRole::Native
    };
    scalars.retain(|scalar| role(scalar) == stating);
    scalars
}

/// The start of a counted UTF-16 string.
const STRING_MARKER: &[u8] = &[0xff, 0xfe, 0xff];

pub(crate) fn named_scalars(
    payload: &[u8],
    parent: &str,
    names: &[FeatureInputName],
) -> Result<Vec<FeatureInputScalar>, CodecError> {
    let lane_key = parent.rsplit_once('#').map_or(parent, |(_, key)| key);
    let mut scalars = Vec::new();
    let padded = padded_header(payload, names);
    let short_classes = short_header_witnesses(payload, names, padded);
    for name in names {
        let Some(name_offset) = usize::try_from(name.offset).ok() else {
            continue;
        };
        let Some(value_offset) = scalar_value_offset(payload, name_offset, padded) else {
            continue;
        };
        // The value of a string parameter is a string, which no dimension holds.
        if payload
            .get(value_offset..)
            .is_some_and(|value| value.starts_with(STRING_MARKER))
        {
            continue;
        }
        let count = count_cell(payload, value_offset).filter(|&cell| {
            !(dimension_class_token(payload, name)
                .is_some_and(|token| short_classes.contains(&token))
                && value_offset.checked_add(4) == Some(cell)
                && !ambiguous_count_cell(payload, value_offset))
        });
        let ambiguous = count.is_some() && ambiguous_count_cell(payload, value_offset);
        let value = if count.is_some() {
            None
        } else {
            let Some(value) = View::f64_le_at(payload, value_offset).and_then(FiniteReal::new)
            else {
                continue;
            };
            Some(value)
        };
        let Some(trailer_offset) = count
            .unwrap_or(value_offset)
            .checked_add(if count.is_some() { 4 } else { 8 })
        else {
            continue;
        };
        let Some(object_id) = trailer_offset
            .checked_add(3)
            .and_then(|offset| View::u32_le_at(payload, offset))
        else {
            continue;
        };
        let ordinal = u32::try_from(scalars.len())
            .map_err(|_| CodecError::malformed("SLDPRT named scalar ordinal overflows u32"))?;
        scalars.push(FeatureInputScalar {
            id: format!("sldprt:feature-input:scalar#{lane_key}:{value_offset}"),
            parent: parent.to_owned(),
            feature_ref: None,
            ordinal,
            offset: u64_from_index(value_offset),
            object_id: (!ambiguous).then_some(object_id),
            name: name.id.clone(),
            value,
            role: if ambiguous {
                crate::records::FeatureInputScalarRole::Native
            } else {
                scalar_role(payload, trailer_offset)
            },
            operands: if ambiguous {
                Vec::new()
            } else {
                scalar_operands(payload, trailer_offset, parent, padded)
            },
            archive_class: None,
            archive_object_id: None,
        });
    }
    Ok(scalars)
}

pub(super) fn dimension_class_token(payload: &[u8], name: &FeatureInputName) -> Option<u16> {
    let digits = name.value.strip_prefix('D')?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let offset = usize::try_from(name.offset).ok()?.checked_sub(2)?;
    let token = View::u16_le_at(payload, offset)?;
    is_class_token(token).then_some(token)
}

/// Framed reals establish a 14-byte header for their repeated dimension
/// class tokens, unless another scalar establishes a longer header. A
/// witness's nonzero low half cannot be 18-byte-header padding.
pub(super) fn short_header_witnesses(
    payload: &[u8],
    names: &[FeatureInputName],
    padded: bool,
) -> HashSet<u16> {
    let mut short = HashSet::new();
    for name in names {
        let Some(name_offset) = usize::try_from(name.offset).ok() else {
            continue;
        };
        let Some(units) = name_offset
            .checked_add(NAME_MARKER.len())
            .and_then(|at| payload.get(at))
            .copied()
        else {
            continue;
        };
        let Some(header) = name_offset
            .checked_add(NAME_MARKER.len() + 1)
            .and_then(|at| at.checked_add(usize::from(units).checked_mul(2)?))
        else {
            continue;
        };
        let Some(value) = scalar_value_offset(payload, name_offset, padded) else {
            continue;
        };
        let Some(width) = value.checked_sub(header) else {
            continue;
        };
        if width == COMPACT_SCALAR_HEADER.len() || width == SCALAR_HEADER.len() {
            return HashSet::new();
        }
        let Some(trailer) = value.checked_add(size_of::<f64>()) else {
            continue;
        };
        let Some(short_trailer) = value.checked_add(size_of::<i32>()) else {
            continue;
        };
        if width == VALUE_ONLY_SCALAR_HEADER.len()
            && payload
                .get(value..trailer)
                .is_some_and(|bytes| bytes[..4] != [0; 4])
            && count_cell(payload, value).is_none()
            && !count_trailer(payload, short_trailer)
            && count_trailer(payload, trailer)
            && View::f64_le_at(payload, value).is_some_and(f64::is_finite)
        {
            if let Some(token) = dimension_class_token(payload, name) {
                short.insert(token);
            }
        }
    }
    for declaration in schema_one_declarations(payload) {
        if super::parameter_classes::relation_kind(declaration.name)
            != Some(crate::records::ArchiveParameterClass::Integer)
        {
            continue;
        }
        let end = declaration.body();
        let Some(token_at) = end.checked_add(4) else {
            continue;
        };
        if payload.get(end..token_at) == Some(&[0; 4]) {
            if let Some(token) = View::u16_le_at(payload, token_at) {
                short.remove(&token);
            }
        }
    }
    short
}

/// Whether the parameter `name` of a `Contents/Config-N` stream stands outside
/// a feature object: a zero byte and the next named object follow its value,
/// and no trailer.
pub(super) fn is_loose(payload: &[u8], name: &FeatureInputName) -> bool {
    let read = || {
        let at = usize::try_from(name.offset).ok()?;
        let units = usize::from(*payload.get(at.checked_add(NAME_MARKER.len())?)?);
        let header = at + NAME_MARKER.len() + 1 + units * 2;
        let after = payload.get(header..)?.strip_prefix(SCALAR_HEADER)?;
        let trailer = after.get(size_of::<f64>()..)?;
        let next = trailer.get(class_reference::CLASS_REFERENCE..)?;
        let head = if let Some(declared) = next.strip_prefix(CLASS_MARKER) {
            let length = usize::from(View::u16_le_at(declared, 0)?);
            declared.get(2 + length..)?
        } else {
            is_class_token(View::u16_le_at(next, 0)?).then_some(next.get(2..)?)?
        };
        // The token of the name object differs between streams.
        let named = is_class_token(View::u16_le_at(head, 0)?)
            && head.get(2..)?.starts_with(&NAME_MARKER[2..]);
        Some(trailer[class_reference::ZERO] == 0 && named)
    };
    read().unwrap_or(false)
}

pub(super) fn scalar_value_offset(
    payload: &[u8],
    name_offset: usize,
    padded: bool,
) -> Option<usize> {
    let units = usize::from(*payload.get(name_offset.checked_add(NAME_MARKER.len())?)?);
    let header_offset = name_offset
        .checked_add(NAME_MARKER.len() + 1)?
        .checked_add(units.checked_mul(2)?)?;
    if let Some(value_offset) = scalar_header_end(payload, header_offset) {
        return Some(value_offset);
    }
    let compact_value_offset = header_offset.checked_add(COMPACT_SCALAR_HEADER.len())?;
    if payload.get(header_offset..compact_value_offset) == Some(COMPACT_SCALAR_HEADER)
        && compact_scalar_layout(payload, compact_value_offset.checked_add(8)?)
    {
        return Some(compact_value_offset);
    }
    let value_only_offset = header_offset.checked_add(VALUE_ONLY_SCALAR_HEADER.len())?;
    let shifted_value_offset = value_only_offset.checked_add(4)?;
    let shifted_trailer_offset = shifted_value_offset.checked_add(8)?;
    if payload.get(header_offset..value_only_offset) == Some(VALUE_ONLY_SCALAR_HEADER)
        && payload.get(value_only_offset..shifted_value_offset) == Some(&[0; 4])
        && View::f64_le_at(payload, shifted_value_offset).is_some_and(f64::is_finite)
        && shifted_value_only_scalar_trailer(payload, shifted_trailer_offset)
    {
        return Some(shifted_value_offset);
    }
    (payload.get(header_offset..value_only_offset) == Some(VALUE_ONLY_SCALAR_HEADER))
        .then(|| value_only_value_offset(payload, value_only_offset, padded))
}

/// Whether the lane `payload` whose object names are `names` writes the
/// zero-padded 22-byte header (`docs/formats/sldprt.md` §2): one of its
/// value-only scalars has eight zero bytes after the 14-byte header, a
/// finite f64 with a framed trailer after them, and no framed trailer after
/// either four-byte cell, and none of its value-only scalars has the
/// 18-byte header with a nonzero low half in its f64.
pub(super) fn padded_header(payload: &[u8], names: &[FeatureInputName]) -> bool {
    let mut witness = false;
    for name in names {
        let Some(header_end) = usize::try_from(name.offset)
            .ok()
            .and_then(|offset| value_only_header_end(payload, offset))
        else {
            continue;
        };
        let eighteen = header_end.checked_add(padded::VALUE);
        if value_only_value_offset(payload, header_end, false) != header_end
            && eighteen.is_some_and(|value| {
                payload
                    .get(value..value + size_of::<u32>())
                    .is_some_and(|low| low != [0; 4])
            })
        {
            return false;
        }
        witness |= unambiguous_padded_value(payload, header_end);
    }
    witness
}

fn value_only_header_end(payload: &[u8], name_offset: usize) -> Option<usize> {
    let units = usize::from(*payload.get(name_offset.checked_add(NAME_MARKER.len())?)?);
    let header_offset = name_offset
        .checked_add(NAME_MARKER.len() + 1)?
        .checked_add(units.checked_mul(2)?)?;
    let header_end = header_offset.checked_add(VALUE_ONLY_SCALAR_HEADER.len())?;
    (payload.get(header_offset..header_end) == Some(VALUE_ONLY_SCALAR_HEADER)).then_some(header_end)
}

/// The value offset behind the zero-padded 22-byte header whose 14-byte
/// value-only part ends at `header_end`: eight zero bytes, then a finite f64
/// whose trailer opens with three zero bytes and the scalar object
/// identifier or with a zero byte and a class reference.
fn padded_value(payload: &[u8], header_end: usize) -> Option<usize> {
    let value = header_end.checked_add(size_of::<f64>())?;
    let trailer = value.checked_add(size_of::<f64>())?;
    (payload.get(header_end..value) == Some(&[0; 8])
        && View::f64_le_at(payload, value).is_some_and(f64::is_finite)
        && (count_trailer(payload, trailer) || class_reference_trailer(payload, trailer)))
    .then_some(value)
}

fn unambiguous_padded_value(payload: &[u8], header_end: usize) -> bool {
    padded_value(payload, header_end).is_some_and(|value| {
        let short_count = header_end.checked_add(size_of::<i32>());
        !count_trailer(payload, value)
            && !class_reference_trailer(payload, value)
            && !short_count.is_some_and(|at| count_trailer(payload, at))
    })
}

/// The value offset of a value-only scalar whose 14-byte header ends at
/// `header_end` (`docs/formats/sldprt.md` §2). In a lane that writes the
/// zero-padded 22-byte header (`padded`, see [`padded_header`]), the end of
/// that header where eight zero bytes and a finite f64 with a framed trailer
/// follow the 14-byte header. Otherwise the 18-byte header's end where the
/// four bytes after the 14-byte header are zero and open no count trailer, a
/// finite f64 follows them, and the trailer after the f64 opens with three
/// zero bytes and the scalar object identifier or with a zero byte and a
/// class reference; else the header's end. The shifted record's role
/// trailer has its own reader.
pub(super) fn value_only_value_offset(payload: &[u8], header_end: usize, padded: bool) -> usize {
    if let Some(value) = padded.then(|| padded_value(payload, header_end)).flatten() {
        return value;
    }
    let at = |field: usize| header_end.checked_add(field);
    let (Some(padding), Some(value), Some(trailer)) = (
        at(padded::PADDING),
        at(padded::VALUE),
        at(padded::TRAILER_ZERO_PREFIX),
    ) else {
        return header_end;
    };
    let eighteen = payload.get(padding..value) == Some(&[0; 4])
        && !count_trailer(payload, value)
        && View::f64_le_at(payload, value).is_some_and(f64::is_finite)
        && ((count_trailer(payload, trailer)
            && !shifted_value_only_scalar_trailer(payload, trailer))
            || class_reference_trailer(payload, trailer));
    if eighteen {
        value
    } else {
        header_end
    }
}

/// Whether a trailer that opens with a zero byte and a class token or class
/// declaration begins at `at` (`docs/formats/sldprt.md` §2).
pub(super) fn class_reference_trailer(payload: &[u8], at: usize) -> bool {
    let (Some(zero), Some(reference)) = (
        at.checked_add(class_reference::ZERO),
        at.checked_add(class_reference::CLASS_REFERENCE),
    ) else {
        return false;
    };
    payload.get(zero) == Some(&0)
        && (View::u16_le_at(payload, reference).is_some_and(is_class_token)
            || payload
                .get(reference..)
                .is_some_and(|rest| rest.starts_with(CLASS_MARKER)))
}

pub(crate) fn scalar_indices_match(
    actual: &[FeatureInputScalar],
    expected: &[FeatureInputScalar],
) -> bool {
    actual.len() == expected.len()
        && actual.iter().zip(expected).all(|(actual, expected)| {
            actual.id == expected.id
                && actual.parent == expected.parent
                && actual.feature_ref == expected.feature_ref
                && actual.ordinal == expected.ordinal
                && actual.offset == expected.offset
                && actual.object_id == expected.object_id
                && actual.name == expected.name
                && match (actual.value, expected.value) {
                    (Some(actual), Some(expected)) => {
                        ulp_distance(actual.get(), expected.get()) <= 4
                    }
                    (None, None) => true,
                    _ => false,
                }
                && actual.role == expected.role
                && actual.operands == expected.operands
        })
}

fn ulp_distance(left: f64, right: f64) -> u64 {
    fn ordered(value: f64) -> u64 {
        let bits = value.to_bits();
        if bits & (1 << 63) == 0 {
            bits | (1 << 63)
        } else {
            !bits
        }
    }
    ordered(left).abs_diff(ordered(right))
}

fn scalar_operands(
    payload: &[u8],
    trailer_offset: usize,
    parent: &str,
    padded: bool,
) -> Vec<FeatureInputOperand> {
    let lane_key = parent.rsplit_once('#').map_or(parent, |(_, key)| key);
    let cells = if padded && padded_sketch_trailer(payload, trailer_offset) {
        [padded_sketch::FIRST_OPERAND, padded_sketch::SECOND_OPERAND]
            .map(|relative| eight_byte_operand(payload, trailer_offset.checked_add(relative)?))
    } else {
        operand_cells(payload, trailer_offset)
    };
    cells
        .into_iter()
        .flatten()
        .map(|(offset, kind, entity_index)| FeatureInputOperand {
            offset: u64_from_index(offset),
            reference_ref: format!("sldprt:feature-input:reference#{lane_key}:{offset}"),
            kind,
            entity_index,
            entity_ref: None,
        })
        .collect()
}

fn operand_cells(
    payload: &[u8],
    trailer_offset: usize,
) -> [Option<(usize, FeatureInputOperandKind, u16)>; 2] {
    let compact = compact_scalar_layout(payload, trailer_offset);
    let first = if compact || !legacy_scalar_layout(payload, trailer_offset) {
        35
    } else {
        36
    };
    let second = if compact {
        43
    } else {
        first + operand_cell::LEN
    };
    [first, second].map(|relative| {
        let offset = trailer_offset.checked_add(relative)?;
        if compact {
            return eight_byte_operand(payload, offset);
        }
        let cell = payload.get(offset..offset.checked_add(operand_cell::LEN)?)?;
        if cell[operand_cell::REFERENCE_SENTINEL..operand_cell::ZERO_TRAILER] != [0xff; 4]
            || cell[operand_cell::ZERO_TRAILER..operand_cell::LEN] != [0; 4]
        {
            return None;
        }
        Some((
            offset,
            operand_kind([
                cell[operand_cell::CLASS_TOKEN],
                cell[operand_cell::CLASS_TOKEN + 1],
            ])?,
            View::u16_le_at(cell, operand_cell::MARKER_ADDRESS)?,
        ))
    })
}

/// The eight-byte operand cell at `offset`: its tag at +0, its marker
/// address at +2, and `ff ff ff ff` at +4.
fn eight_byte_operand(
    payload: &[u8],
    offset: usize,
) -> Option<(usize, FeatureInputOperandKind, u16)> {
    let cell = payload.get(offset..offset.checked_add(8)?)?;
    if cell[4..8] != [0xff; 4] {
        return None;
    }
    Some((
        offset,
        operand_kind([cell[0], cell[1]])?,
        View::u16_le_at(cell, 2)?,
    ))
}

/// Whether the trailer at `trailer_offset` behind the zero-padded 22-byte
/// header is a sketch dimension's (`docs/formats/sldprt.md` §2): three zero
/// bytes, the object identifier, eight zero bytes, `xx 00 00 00 02 00` or
/// `xx 00 00 00 03 00`, a byte `0` or `1`, and seven zero bytes.
fn padded_sketch_trailer(payload: &[u8], trailer_offset: usize) -> bool {
    let at = |field: usize| trailer_offset.checked_add(field);
    let (Some(prefix), Some(id), Some(tail), Some(marker), Some(flag), Some(zeros), Some(end)) = (
        at(padded_sketch::ZERO_PREFIX),
        at(padded_sketch::OBJECT_ID),
        at(padded_sketch::ZERO_OBJECT_TAIL),
        at(padded_sketch::LAYOUT_MARKER),
        at(padded_sketch::FLAG),
        at(padded_sketch::ZERO_TAIL),
        at(padded_sketch::FIRST_OPERAND),
    ) else {
        return false;
    };
    payload.get(prefix..id) == Some(&[0, 0, 0])
        && payload
            .get(tail..marker)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
        && payload
            .get(marker + 1..flag)
            .is_some_and(|bytes| matches!(bytes, [0, 0, 0, 2 | 3, 0]))
        && matches!(payload.get(flag), Some(0 | 1))
        && payload
            .get(zeros..end)
            .is_some_and(|bytes| bytes.iter().all(|byte| *byte == 0))
}

pub(super) fn operand_kind(tag: [u8; 2]) -> Option<FeatureInputOperandKind> {
    match tag {
        [0, 0] | [0xff, 0xff] => None,
        [0xd6, 0x80] => Some(FeatureInputOperandKind::D6),
        [0xe1, 0x80] => Some(FeatureInputOperandKind::E1),
        bytes => Some(FeatureInputOperandKind::Native(
            View::u16_le_at(&bytes, 0)?.try_into().ok()?,
        )),
    }
}

pub(crate) struct FeatureObjectNames<'a> {
    by_source: HashMap<u32, Option<&'a FeatureInputName>>,
    /// The names of the numbers that several objects have, by number and name.
    by_both: HashMap<(u32, &'a str), Option<&'a FeatureInputName>>,
    by_value: HashMap<&'a str, Option<&'a FeatureInputName>>,
    last_repeat: HashMap<u32, &'a FeatureInputName>,
}

impl<'a> FeatureObjectNames<'a> {
    pub(crate) fn new(names: &'a [FeatureInputName]) -> Self {
        let mut by_source = HashMap::new();
        let mut by_both = HashMap::new();
        let mut by_value = HashMap::<&str, Option<&FeatureInputName>>::new();
        let mut repeats = HashMap::<u32, Option<&FeatureInputName>>::new();
        for name in names {
            if let Some(source) = name.object_id.and_then(ObjectId::value) {
                repeats
                    .entry(source)
                    .and_modify(|kept| {
                        *kept = kept
                            .filter(|earlier| earlier.value == name.value)
                            .map(|earlier| {
                                if name.offset > earlier.offset {
                                    name
                                } else {
                                    earlier
                                }
                            });
                    })
                    .or_insert(Some(name));
                cadmpeg_core::decode::insert_unique(&mut by_source, source, name);
                cadmpeg_core::decode::insert_unique(
                    &mut by_both,
                    (source, name.value.as_str()),
                    name,
                );
            }
            cadmpeg_core::decode::insert_unique(&mut by_value, name.value.as_str(), name);
        }
        let last_repeat = repeats
            .into_iter()
            .filter(|(source, _)| matches!(by_source.get(source), Some(None)))
            .filter_map(|(source, last)| Some((source, last?)))
            .collect();
        Self {
            by_source,
            by_both,
            by_value,
            last_repeat,
        }
    }

    pub(crate) fn of_flat_sketch(
        &self,
        feature: &Feature,
        flat: &std::collections::HashSet<&str>,
    ) -> Option<&'a FeatureInputName> {
        self.of(feature).or_else(|| {
            flat.contains(feature.id.as_str())
                .then(|| self.last_repeat(feature))
                .flatten()
        })
    }

    fn last_repeat(&self, feature: &Feature) -> Option<&'a FeatureInputName> {
        let found = self.last_repeat.get(&feature.source_value()?)?;
        (found.value == feature.name).then_some(*found)
    }

    pub(super) fn get(&self, source: Option<u32>, name: &str) -> Option<&'a FeatureInputName> {
        if let Some(source) = source {
            if let Some(found) = self.by_source.get(&source) {
                return found.or_else(|| self.by_both.get(&(source, name)).copied().flatten());
            }
        }
        self.by_value.get(name).copied().flatten()
    }

    pub(super) fn has_candidate(&self, feature: &Feature) -> bool {
        feature
            .source_value()
            .is_some_and(|source| self.by_source.contains_key(&source))
            || self.by_value.contains_key(feature.name.as_str())
    }

    pub(crate) fn of(&self, feature: &Feature) -> Option<&'a FeatureInputName> {
        self.get(feature.source_value(), &feature.name)
    }

    pub(crate) fn start(&self, feature: &Feature) -> Option<usize> {
        usize::try_from(self.of(feature)?.offset).ok()
    }
}

pub(crate) struct FeatureObjects<'l, 'f> {
    names: FeatureObjectNames<'l>,
    objects: Vec<(usize, &'f Feature)>,
    payload_len: usize,
}

impl<'l, 'f> FeatureObjects<'l, 'f> {
    pub(crate) fn new(histories: &'f [FeatureHistory], lane: &'l FeatureInputLane) -> Self {
        Self::among(histories.iter().flat_map(|history| &history.features), lane)
    }

    pub(crate) fn among(
        features: impl IntoIterator<Item = &'f Feature>,
        lane: &'l FeatureInputLane,
    ) -> Self {
        let names = FeatureObjectNames::new(&lane.names);
        let mut objects = features
            .into_iter()
            .filter_map(|feature| Some((names.start(feature)?, feature)))
            .collect::<Vec<_>>();
        objects.sort_by_key(|(offset, _)| *offset);
        Self {
            names,
            objects,
            payload_len: lane.native_payload.len(),
        }
    }

    pub(crate) fn names(&self) -> &FeatureObjectNames<'l> {
        &self.names
    }

    pub(crate) fn in_order(&self) -> &[(usize, &'f Feature)] {
        &self.objects
    }

    pub(crate) fn before(&self, offset: usize) -> &[(usize, &'f Feature)] {
        &self.objects[..self.objects.partition_point(|(start, _)| *start < offset)]
    }

    pub(crate) fn after(&self, offset: usize) -> &[(usize, &'f Feature)] {
        &self.objects[self.objects.partition_point(|(start, _)| *start <= offset)..]
    }

    pub(crate) fn next_start(&self, offset: usize) -> Option<usize> {
        self.after(offset).first().map(|(start, _)| *start)
    }

    pub(crate) fn interval(&self, feature: &Feature) -> Option<(usize, Option<usize>)> {
        let start = self.names.start(feature)?;
        let to = self.objects.partition_point(|(other, _)| *other <= start);
        let is_owner = self.objects[..to]
            .last()
            .is_none_or(|(other, owner)| *other < start || owner.id == feature.id);
        let end = if is_owner {
            self.next_start(start)
        } else {
            Some(start)
        };
        Some((start, end))
    }

    pub(crate) fn span(&self, feature: &Feature) -> Option<Range<usize>> {
        let start = self.names.start(feature)?;
        self.range(start, self.next_start(start))
    }

    pub(crate) fn intervals(
        &self,
    ) -> impl Iterator<Item = (usize, Option<usize>, &'f Feature)> + '_ {
        self.objects
            .chunk_by(|(left, _), (right, _)| left == right)
            .filter_map(|same| same.last())
            .map(|&(start, feature)| (start, self.next_start(start), feature))
    }

    pub(crate) fn spans(&self) -> impl Iterator<Item = (&'f Feature, Range<usize>)> + '_ {
        self.intervals()
            .filter_map(|(start, end, feature)| Some((feature, self.range(start, end)?)))
    }

    pub(crate) fn span_until(
        &self,
        feature: &Feature,
        mut ends: impl FnMut(&Feature) -> bool,
    ) -> Option<Range<usize>> {
        let start = self.names.start(feature)?;
        let end = self.after(start).iter().find(|(_, next)| ends(next));
        self.range(start, end.map(|(offset, _)| *offset))
    }

    fn range(&self, start: usize, end: Option<usize>) -> Option<Range<usize>> {
        let end = end.unwrap_or(self.payload_len);
        (start <= end && end <= self.payload_len).then_some(start..end)
    }
}

pub(crate) struct LaneObjects<'a>(Vec<(&'a FeatureInputLane, FeatureObjects<'a, 'a>)>);

impl<'a> LaneObjects<'a> {
    pub(crate) fn new(histories: &'a [FeatureHistory], lanes: &'a [FeatureInputLane]) -> Self {
        let objects = lanes
            .iter()
            .map(|lane| (lane, FeatureObjects::new(histories, lane)));
        Self(objects.collect())
    }

    pub(crate) fn iter(
        &self,
    ) -> impl Iterator<Item = (&'a FeatureInputLane, &FeatureObjects<'a, 'a>)> {
        self.0.iter().map(|(lane, objects)| (*lane, objects))
    }

    pub(crate) fn agreed<T: PartialEq>(
        &self,
        feature: &Feature,
        read: impl Fn(&FeatureInputLane, Range<usize>) -> Option<T>,
    ) -> Option<T> {
        let readings = self
            .iter()
            .filter_map(|(lane, objects)| Some(read(lane, objects.span(feature)?)));
        unanimous(readings).flatten()
    }
}

pub(crate) fn feature_object_name<'a>(
    feature: &Feature,
    lane: &'a FeatureInputLane,
) -> Option<&'a FeatureInputName> {
    if let Some(source_id) = feature.source_value() {
        let mut matches = lane
            .names
            .iter()
            .filter(|name| name.object_id.and_then(ObjectId::value) == Some(source_id));
        if let Some(first) = matches.next() {
            let others = matches.collect::<Vec<_>>();
            if others.is_empty() {
                return Some(first);
            }
            let mut named = std::iter::once(first)
                .chain(others)
                .filter(|name| name.value == feature.name);
            let found = named.next()?;
            return named.next().is_none().then_some(found);
        }
    }
    let mut matches = lane.names.iter().filter(|name| name.value == feature.name);
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[cfg(test)]
mod scalars_tests;
