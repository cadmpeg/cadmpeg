// SPDX-License-Identifier: Apache-2.0
//! Labelled reads over a [`View`], shared by this crate's record cursors.
//!
//! Each read attaches the caller's field name to a truncation, so the
//! diagnostic states the field, the space and the offset. Every record cursor
//! in this crate reports a truncation this way, so a consumer parses one form
//! and covers the codec.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;

use crate::pmdc::{PmDcPairedReferenceList, PmDcReference};

pub(crate) fn u8(view: &mut View<'_>, field: &'static str) -> Result<u8, CodecError> {
    Ok(view.req_u8().map_err(|error| error.during(field))?)
}

pub(crate) fn u16(view: &mut View<'_>, field: &'static str) -> Result<u16, CodecError> {
    Ok(view.req_u16_le().map_err(|error| error.during(field))?)
}

pub(crate) fn i16(view: &mut View<'_>, field: &'static str) -> Result<i16, CodecError> {
    Ok(view.req_i16_le().map_err(|error| error.during(field))?)
}

pub(crate) fn u32(view: &mut View<'_>, field: &'static str) -> Result<u32, CodecError> {
    Ok(view.req_u32_le().map_err(|error| error.during(field))?)
}

pub(crate) fn i32(view: &mut View<'_>, field: &'static str) -> Result<i32, CodecError> {
    Ok(view.req_i32_le().map_err(|error| error.during(field))?)
}

pub(crate) fn u64(view: &mut View<'_>, field: &'static str) -> Result<u64, CodecError> {
    Ok(view.req_u64_le().map_err(|error| error.during(field))?)
}

/// Reads `N` bytes as one read, so a short window names the array's start.
pub(crate) fn array<const N: usize>(
    view: &mut View<'_>,
    field: &'static str,
) -> Result<[u8; N], CodecError> {
    match view.array::<N>() {
        Some(values) => Ok(values),
        None => Err(CodecError::truncated(view.location(), field)),
    }
}

/// Reads `N` elements, each declared on its own, so a short window names the
/// element the read stopped in.
pub(crate) fn u16_array<const N: usize>(
    view: &mut View<'_>,
    field: &'static str,
) -> Result<[u16; N], CodecError> {
    let mut values = [0; N];
    for value in &mut values {
        *value = u16(view, field)?;
    }
    Ok(values)
}

/// Reads `N` elements, each declared on its own, so a short window names the
/// element the read stopped in.
pub(crate) fn u32_array<const N: usize>(
    view: &mut View<'_>,
    field: &'static str,
) -> Result<[u32; N], CodecError> {
    let mut values = [0; N];
    for value in &mut values {
        *value = u32(view, field)?;
    }
    Ok(values)
}

/// Reads the packed reference word: the low 31 bits are the index and the top
/// bit states whether the index is qualified.
pub(crate) fn pmdc_reference(
    view: &mut View<'_>,
    field: &'static str,
) -> Result<PmDcReference, CodecError> {
    let value = u32(view, field)?;
    Ok(PmDcReference::from_packed(value))
}

pub(crate) fn take<'a>(
    view: &mut View<'a>,
    len: usize,
    field: &'static str,
) -> Result<&'a [u8], CodecError> {
    Ok(view.req_take(len).map_err(|error| error.during(field))?)
}

/// Decodes a counted string whose code units may hold unpaired surrogates.
///
/// The text replaces each unpaired surrogate with U+FFFD. The exact code
/// units come back only when the text replaced one.
pub(crate) fn utf16_text_units(
    ctx: &DecodeContext<'_>,
    source: &mut View<'_>,
    count: usize,
    field: &'static str,
    operation: &'static str,
) -> Result<(String, Option<Vec<u16>>), CodecError> {
    let len = count
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("Inventor UTF-16 byte length overflow"))?;
    let mut candidate = *source;
    let bytes = take(&mut candidate, len, field)?;
    let value = match ctx.utf16le_text(bytes, count, false, operation) {
        Ok(text) => (text, None),
        Err(_) => {
            let mut units = View::over_retained(bytes);
            (
                ctx.utf16le_lossy_text(bytes, count, false, operation)?,
                Some(std::iter::from_fn(|| units.u16_le()).collect()),
            )
        }
    };
    *source = candidate;
    Ok(value)
}

/// Decodes a counted string and advances the source only after admission.
pub(crate) fn utf16_text(
    ctx: &DecodeContext<'_>,
    source: &mut View<'_>,
    count: usize,
    field: &'static str,
    operation: &'static str,
) -> Result<String, CodecError> {
    let len = count
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("Inventor UTF-16 byte length overflow"))?;
    let mut candidate = *source;
    let bytes = take(&mut candidate, len, field)?;
    let value = ctx.utf16le_text(bytes, count, false, operation)?;
    *source = candidate;
    Ok(value)
}

/// Takes `len` bytes as a bounded window over the same space.
///
/// The take is the whole bounds proof: a `len` the window does not hold is the
/// located truncation this states, and the window it returns is exactly the
/// bytes it advanced over, so no caller recomputes the range.
pub(crate) fn take_child<'a>(
    view: &mut View<'a>,
    len: usize,
    field: &'static str,
) -> Result<View<'a>, CodecError> {
    Ok(view
        .req_take_child(len)
        .map_err(|error| error.during(field))?)
}

/// Takes the bytes from the position of `view` to its end as a bounded window.
pub(crate) fn take_rest<'a>(
    view: &mut View<'a>,
    field: &'static str,
) -> Result<View<'a>, CodecError> {
    let rest = view
        .child(view.position(), view.end())
        .ok_or_else(|| CodecError::malformed(format_args!("Inventor {field} range is invalid")))?;
    view.seek(view.end())
        .ok_or_else(|| CodecError::malformed(format_args!("Inventor {field} range is invalid")))?;
    Ok(rest)
}

/// Returns a copy of `view` positioned at an absolute position in its space.
///
/// A position the window does not hold is the truncation the caller was about
/// to report from the read itself, so it states the same field and the
/// position it could not reach.
pub(crate) fn at<'a>(
    view: View<'a>,
    position: usize,
    field: &'static str,
) -> Result<View<'a>, CodecError> {
    let mut view = view;
    match view.seek(position) {
        Some(()) => Ok(view),
        None => Err(CodecError::truncated(view.location_at(position), field)),
    }
}

/// The most UTF-16 code units that a counted text of a record holds, where the
/// record states no smaller bound.
// resource-cap: MAX_TEXT_UNITS = 2
const MAX_TEXT_UNITS: usize = 1_048_576;

/// The two metadata words that follow the count of a list with entries.
type ListWords<'a, M> = fn(&mut Cursor<'a>, &'static str) -> Result<M, CodecError>;

/// Labelled reads of a record one after the other.
///
/// `scope` starts the text of each error that is not a truncation.
#[derive(Clone, Copy)]
pub(crate) struct Cursor<'a> {
    pub(crate) view: View<'a>,
    pub(crate) scope: &'static str,
}

impl<'a> Cursor<'a> {
    /// A cursor over a `PmDc` record.
    pub(crate) const fn new(source: View<'a>) -> Self {
        Self::scoped("Inventor PmDc", source)
    }

    pub(crate) const fn scoped(scope: &'static str, view: View<'a>) -> Self {
        Self { view, scope }
    }

    pub(crate) fn into_view(self) -> View<'a> {
        self.view
    }

    /// The bytes from the cursor to the end of the record.
    pub(crate) fn rest(&mut self, field: &'static str) -> Result<View<'a>, CodecError> {
        take_rest(&mut self.view, field)
    }

    pub(crate) fn remaining(&self) -> usize {
        self.view.remaining()
    }

    /// The bytes already read.
    pub(crate) fn position(&self) -> usize {
        self.view.read_len()
    }

    pub(crate) fn peek_u32(&self, field: &'static str) -> Result<u32, CodecError> {
        let mut view = self.view;
        u32(&mut view, field)
    }

    pub(crate) fn take(&mut self, len: usize, field: &'static str) -> Result<&'a [u8], CodecError> {
        take(&mut self.view, len, field)
    }

    pub(crate) fn skip(&mut self, len: usize, field: &'static str) -> Result<(), CodecError> {
        self.take(len, field).map(|_| ())
    }

    /// The next `len` bytes as a bounded window.
    pub(crate) fn child(
        &mut self,
        len: usize,
        field: &'static str,
    ) -> Result<View<'a>, CodecError> {
        take_child(&mut self.view, len, field)
    }

    pub(crate) fn array<const N: usize>(
        &mut self,
        field: &'static str,
    ) -> Result<[u8; N], CodecError> {
        array(&mut self.view, field)
    }

    pub(crate) fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        u8(&mut self.view, field)
    }

    pub(crate) fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        u16(&mut self.view, field)
    }

    pub(crate) fn i16(&mut self, field: &'static str) -> Result<i16, CodecError> {
        i16(&mut self.view, field)
    }

    pub(crate) fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        u32(&mut self.view, field)
    }

    pub(crate) fn i32(&mut self, field: &'static str) -> Result<i32, CodecError> {
        i32(&mut self.view, field)
    }

    pub(crate) fn u64(&mut self, field: &'static str) -> Result<u64, CodecError> {
        u64(&mut self.view, field)
    }

    /// A byte that is 0 or 1.
    pub(crate) fn boolean(&mut self, field: &'static str) -> Result<bool, CodecError> {
        match self.u8(field)? {
            0 => Ok(false),
            1 => Ok(true),
            value => Err(CodecError::malformed(format_args!(
                "{} {field} is {value}, expected 0 or 1",
                self.scope
            ))),
        }
    }

    pub(crate) fn u16_array<const N: usize>(
        &mut self,
        field: &'static str,
    ) -> Result<[u16; N], CodecError> {
        u16_array(&mut self.view, field)
    }

    pub(crate) fn u32_array<const N: usize>(
        &mut self,
        field: &'static str,
    ) -> Result<[u32; N], CodecError> {
        u32_array(&mut self.view, field)
    }

    pub(crate) fn reference(&mut self, field: &'static str) -> Result<PmDcReference, CodecError> {
        pmdc_reference(&mut self.view, field)
    }

    pub(crate) fn f64(&mut self, field: &'static str) -> Result<FiniteReal, CodecError> {
        let value = self
            .view
            .req_f64_le()
            .map_err(|error| error.during(field))?;
        FiniteReal::new(value).ok_or_else(|| {
            CodecError::malformed(format_args!("{} {field} is not finite", self.scope))
        })
    }

    pub(crate) fn f64_array<const N: usize>(
        &mut self,
        field: &'static str,
    ) -> Result<[FiniteReal; N], CodecError> {
        let mut values = [FiniteReal::ZERO; N];
        for value in &mut values {
            *value = self.f64(field)?;
        }
        Ok(values)
    }

    /// A u32 count that is not above the bound `maximum` of the decoder.
    pub(crate) fn count(
        &mut self,
        field: &'static str,
        maximum: usize,
    ) -> Result<usize, CodecError> {
        let offset = self.position();
        let count = self.u32(field)?;
        self.bounded(field, count, offset, maximum)
    }

    /// A u16 count that is not above the bound `maximum` of the decoder.
    pub(crate) fn count16(
        &mut self,
        field: &'static str,
        maximum: usize,
    ) -> Result<usize, CodecError> {
        let offset = self.position();
        let count = self.u16(field)?;
        self.bounded(field, u32::from(count), offset, maximum)
    }

    /// The format states no maximum for a count. A count above `maximum` is a
    /// short record when the bytes left do not hold one byte for each entry,
    /// and else a form that the decoder does not read.
    fn bounded(
        &self,
        field: &'static str,
        count: u32,
        offset: usize,
        maximum: usize,
    ) -> Result<usize, CodecError> {
        let value = cadmpeg_core::decode::index_from_u32(count);
        if value <= maximum {
            Ok(value)
        } else if self.view.counted(u64::from(count), 1).is_none() {
            Err(CodecError::truncated(self.view.location(), field))
        } else {
            Err(CodecError::NotImplemented(format!(
                "{} {field} value {value} at offset {offset} is above the decoder's bound {maximum}",
                self.scope
            )))
        }
    }

    /// The head of a counted list: its kind, the word 0x3000, the count and,
    /// for a list with entries, two metadata words. Kinds 3 and 8 store the
    /// metadata as u16 and every other kind stores it as u32; `words` reads it.
    ///
    /// An entry takes `entry_len` bytes or more, so a count that the bytes left
    /// cannot hold is refused.
    pub(crate) fn list_head<M>(
        &mut self,
        kind: u16,
        entry_len: usize,
        field: &str,
        words: ListWords<'a, M>,
    ) -> Result<(usize, Option<M>), CodecError> {
        let marker = self.u16_array("list marker")?;
        if marker != [kind, 0x3000] {
            return Err(CodecError::malformed(format_args!(
                "{} {field} marker is {marker:?}",
                self.scope
            )));
        }
        let count = self.u32("list count")?;
        let metadata = (count != 0)
            .then(|| words(self, "list metadata"))
            .transpose()?;
        let count = self
            .view
            .counted(u64::from(count), entry_len)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "{} {field} count exceeds remaining payload",
                    self.scope
                ))
            })?;
        Ok((count.get(), metadata))
    }

    /// A list of references that keeps its metadata and not its kind.
    pub(crate) fn paired_reference_list<M>(
        &mut self,
        kind: u16,
        field: &'static str,
        words: ListWords<'a, M>,
    ) -> Result<PmDcPairedReferenceList<M>, CodecError> {
        let (count, metadata) = self.list_head(kind, 4, field, words)?;
        let references = (0..count)
            .map(|_| self.reference(field))
            .collect::<Result<_, _>>()?;
        PmDcPairedReferenceList::new(metadata, references).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} {field} metadata disagrees with length",
                self.scope
            ))
        })
    }

    /// The words of a type-2 list, without its metadata.
    pub(crate) fn words(&mut self, field: &'static str) -> Result<Vec<u32>, CodecError> {
        let (count, _) = self.list_head(2, 4, field, Self::u32_array::<2>)?;
        (0..count).map(|_| self.u32(field)).collect()
    }

    /// A counted text of at most the usual bound.
    pub(crate) fn utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
    ) -> Result<String, CodecError> {
        self.utf16_max(ctx, field, MAX_TEXT_UNITS)
    }

    /// A counted text of at most `maximum` code units.
    pub(crate) fn utf16_max(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
        maximum: usize,
    ) -> Result<String, CodecError> {
        let count = self.count(field, maximum)?;
        self.utf16_counted(ctx, field, count)
    }

    /// A text of `count` code units.
    pub(crate) fn utf16_counted(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
        count: usize,
    ) -> Result<String, CodecError> {
        utf16_text(ctx, &mut self.view, count, field, "retain Inventor text")
    }

    /// The bytes of a counted text.
    pub(crate) fn counted_units(&mut self, field: &'static str) -> Result<&'a [u8], CodecError> {
        let count = self.count(field, MAX_TEXT_UNITS)?;
        self.take(2 * count, field)
    }

    /// A counted text that keeps its exact code units when they hold an
    /// unpaired surrogate.
    pub(crate) fn utf16_units(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
    ) -> Result<(String, Option<Vec<u16>>), CodecError> {
        let count = self.count(field, MAX_TEXT_UNITS)?;
        utf16_text_units(ctx, &mut self.view, count, field, "retain Inventor text")
    }

    /// A counted UTF-8 text of at most `maximum` bytes.
    pub(crate) fn utf8(
        &mut self,
        field: &'static str,
        maximum: usize,
    ) -> Result<String, CodecError> {
        let count = self.count(field, maximum)?;
        std::str::from_utf8(self.take(count, field)?)
            .map(str::to_owned)
            .map_err(|_| CodecError::malformed(format_args!("{} {field} is not UTF-8", self.scope)))
    }

    pub(crate) fn finish(&self, record: &str) -> Result<(), CodecError> {
        match self.remaining() {
            0 => Ok(()),
            trailing => Err(CodecError::malformed(format_args!(
                "{} {record} has {trailing} trailing bytes",
                self.scope
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{array, at, u16_array, utf16_text, Cursor};
    use crate::test_support::truncation::{assert_displayed_truncations, displayed_truncation};
    use crate::test_support::truncation::{assert_located_truncations, located_truncation};
    use cadmpeg_core::decode::test_support::service_decode_context;
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;

    #[test]
    fn a_short_array_read_names_the_array_start_and_a_short_element_read_names_the_element() {
        let bytes = [0_u8; 6];
        let mut view = View::over_retained(&bytes);
        assert_eq!(
            located_truncation(array::<8>(&mut view, "identifier")),
            "Truncated identifier at offset 0"
        );
        assert_eq!(view.read_len(), 0, "a refused array read does not advance");

        let mut view = View::over_retained(&bytes);
        assert_eq!(
            located_truncation(u16_array::<4>(&mut view, "prefix")),
            "Truncated prefix at offset 6"
        );
    }

    #[test]
    fn a_truncated_cursor_read_is_located_and_names_its_field() {
        let empty = Cursor::new(View::over_retained(&[]));
        assert_displayed_truncations([
            ("u8", displayed_truncation({ empty }.u8("u8"))),
            ("u16", displayed_truncation({ empty }.u16("u16"))),
            ("i16", displayed_truncation({ empty }.i16("i16"))),
            ("u32", displayed_truncation({ empty }.u32("u32"))),
            ("i32", displayed_truncation({ empty }.i32("i32"))),
            ("u64", displayed_truncation({ empty }.u64("u64"))),
            ("f64", displayed_truncation({ empty }.f64("f64"))),
            ("peek", displayed_truncation(empty.peek_u32("peek"))),
            (
                "reference",
                displayed_truncation({ empty }.reference("reference")),
            ),
            (
                "boolean",
                displayed_truncation({ empty }.boolean("boolean")),
            ),
        ]);
        let ctx = service_decode_context();
        let short = Cursor::new(View::over_retained(&[0x41, 0]));
        assert_located_truncations([
            ("array", located_truncation({ short }.array::<16>("array"))),
            ("take", located_truncation({ short }.take(4, "take"))),
            ("child", located_truncation({ short }.child(4, "child"))),
            (
                "text",
                located_truncation({ short }.utf16_counted(&ctx, "text", 4)),
            ),
        ]);
    }

    #[test]
    fn a_count_above_the_decoder_bound_is_short_or_a_form_that_is_not_read() {
        let mut bytes = 3_u32.to_le_bytes().to_vec();
        bytes.extend_from_slice(&[0; 2]);
        let cursor = Cursor::scoped("Test", View::over_retained(&bytes));
        assert_eq!({ cursor }.count("entries", 3).ok(), Some(3));
        assert_eq!(
            located_truncation({ cursor }.count("entries", 2)),
            "Truncated entries at offset 4"
        );
        bytes.push(0);
        let cursor = Cursor::scoped("Test", View::over_retained(&bytes));
        assert!(matches!(
            { cursor }.count("entries", 2),
            Err(CodecError::NotImplemented(detail))
                if detail == "Test entries value 3 at offset 0 is above the decoder's bound 2"
        ));
    }

    #[test]
    fn a_list_head_states_its_kind_and_a_count_that_the_bytes_hold() {
        let head = |kind: u16, count: u32, tail: &[u8]| {
            let mut bytes = kind.to_le_bytes().to_vec();
            bytes.extend_from_slice(&0x3000_u16.to_le_bytes());
            bytes.extend_from_slice(&count.to_le_bytes());
            bytes.extend_from_slice(tail);
            let mut cursor = Cursor::new(View::over_retained(&bytes));
            let head = cursor.list_head(2, 4, "test", Cursor::u32_array::<2>);
            (head.ok(), cursor.position())
        };
        assert_eq!(head(2, 0, &[]), (Some((0, None)), 8));
        assert_eq!(head(2, 1, &[1; 12]).0, Some((1, Some([0x0101_0101; 2]))));
        assert_eq!(head(2, 1, &[1; 11]).0, None);
        assert_eq!(head(2, u32::MAX, &[1; 12]).0, None);
        assert_eq!(head(6, 1, &[1; 12]).0, None);
    }

    #[test]
    fn a_position_the_window_does_not_hold_is_a_located_truncation() {
        let bytes = [0_u8; 6];
        let view = View::over_retained(&bytes);
        assert_eq!(
            located_truncation(at(view, 7, "section size")),
            "Truncated section size at offset 7"
        );
        assert_eq!(
            at(view, 4, "section size").ok().map(View::read_len),
            Some(4)
        );
    }

    #[test]
    fn utf16_preflight_counts_utf8_bytes_and_rejects_invalid_pairs() {
        let ctx = service_decode_context();
        let euro = [0xac, 0x20];
        assert_eq!(
            utf16_text(
                &ctx,
                &mut View::over_retained(&euro),
                1,
                "test text",
                "Inventor UTF-16 test"
            )
            .ok()
            .map(|text| text.len()),
            Some(3)
        );
        let emoji = [0x3d, 0xd8, 0x00, 0xde];
        assert_eq!(
            utf16_text(
                &ctx,
                &mut View::over_retained(&emoji),
                2,
                "test text",
                "Inventor UTF-16 test"
            )
            .ok()
            .map(|text| text.len()),
            Some(4)
        );
        assert_eq!(
            utf16_text(
                &ctx,
                &mut View::over_retained(&emoji),
                3,
                "test text",
                "Inventor UTF-16 test"
            )
            .ok()
            .map(|text| text.len()),
            None
        );
        assert_eq!(
            utf16_text(
                &ctx,
                &mut View::over_retained(&emoji[..2]),
                1,
                "test text",
                "Inventor UTF-16 test"
            )
            .ok()
            .map(|text| text.len()),
            None
        );
        assert_eq!(
            utf16_text(
                &ctx,
                &mut View::over_retained(&emoji[2..]),
                1,
                "test text",
                "Inventor UTF-16 test"
            )
            .ok()
            .map(|text| text.len()),
            None
        );
    }
}
