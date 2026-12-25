// SPDX-License-Identifier: Apache-2.0
//! The complete frames of a mesh body and of the component that owns a mesh
//! collection
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

use std::num::NonZeroU32;

use cadmpeg_core::decode::View;

use crate::bytes::property_block::PropertyBlock;
use crate::bytes::{lp_ascii_filtered_view, lp_utf16_bounded_view, take_reference, Reference};
use crate::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID;

/// What the frame of a mesh body states of its place in the mesh collection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReceivedBody {
    /// The one-based position of the body in the order in which the
    /// collection received its bodies.
    pub(super) ordinal: NonZeroU32,
    /// Whether the collection lists the body.
    pub(super) listed: bool,
}

/// Reads the members of a Design record in stored order.
struct Members<'a> {
    record: &'a [u8],
    at: usize,
}

impl Members<'_> {
    /// Passes the exact bytes `expected`.
    fn bytes(&mut self, expected: &[u8]) -> Option<()> {
        let end = self.at.checked_add(expected.len())?;
        (self.record.get(self.at..end)? == expected).then_some(())?;
        self.at = end;
        Some(())
    }

    fn byte(&mut self) -> Option<u8> {
        let byte = *self.record.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn skip(&mut self, len: usize) -> Option<()> {
        self.at = self.at.checked_add(len)?;
        (self.at <= self.record.len()).then_some(())
    }

    fn count(&mut self) -> Option<u32> {
        let count = View::u32_le_at(self.record, self.at)?;
        self.at += 4;
        Some(count)
    }

    fn real(&mut self, expected: f32) -> Option<()> {
        self.bytes(&expected.to_le_bytes())
    }

    fn text(&mut self) -> Option<()> {
        (_, self.at) = lp_utf16_bounded_view(self.record, self.at, 0..=self.record.len())?;
        Some(())
    }

    fn texts(&mut self, count: usize) -> Option<()> {
        (0..count).try_for_each(|_| self.text())
    }

    fn references(&mut self, count: usize) -> Option<()> {
        (0..count).try_for_each(|_| take_reference(self.record, &mut self.at).map(|_| ()))
    }

    fn local_reference(&mut self) -> Option<()> {
        take_reference(self.record, &mut self.at)?
            .local()
            .map(|_| ())
    }

    /// An indexed header with the record index of the record itself.
    fn header(&mut self) -> Option<()> {
        let (_, index) = lp_ascii_filtered_view(self.record, self.at, 3..=3, u8::is_ascii_digit)?;
        (View::u32_le_at(self.record, index)? == View::u32_le_at(self.record, 7)?).then_some(())?;
        self.at = index.checked_add(4)?;
        Some(())
    }

    /// A physical-material instance, its library, a zero u32 and its preset.
    fn presentation(&mut self) -> Option<()> {
        self.text()?;
        let (library, end) = lp_utf16_bounded_view(self.record, self.at, 36..=36)?;
        library
            .to_owned_string()
            .eq_ignore_ascii_case(PHYSICAL_MATERIAL_LIBRARY_ID)
            .then_some(())?;
        self.at = end;
        self.bytes(&[0; 4])?;
        self.text()
    }

    fn end(self) -> Option<()> {
        (self.at == self.record.len()).then_some(())
    }
}

/// The place in its collection of the mesh body whose complete unflagged
/// version-7 frame is `record`.
pub(super) fn received_body(record: &[u8]) -> Option<ReceivedBody> {
    let mut members = Members { record, at: 0 };
    members.header()?;
    members.bytes(&[0; 10])?;
    let ordinal = NonZeroU32::new(members.count()?)?;
    members.bytes(&[0; 5])?;
    members.bytes(&[1])?;
    let listed = match members.byte()? {
        0 => false,
        1 => true,
        _ => return None,
    };
    members.bytes(&[1, 0, 0, 0, 0, 0, 0, 0, 0])?;
    for _ in 0..2 {
        match members.byte()? {
            0 => members.skip(16 * 8)?,
            1 => {}
            _ => return None,
        }
    }
    members.real(1.0)?;
    members.bytes(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    members.presentation()?;
    members.references(4)?;
    members.bytes(&[0])?;
    members.local_reference()?;
    members.text()?;
    members.bytes(&[0; 12])?;
    members.real(1.0)?;
    members.bytes(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])?;
    members.presentation()?;
    members.bytes(&[0; 4])?;
    members.real(1.0)?;
    members.header()?;
    members.bytes(&[0; 8])?;
    members.local_reference()?;
    members.end()?;
    Some(ReceivedBody { ordinal, listed })
}

/// Whether `record` is a complete component aggregate of type version 23
/// whose u32 before the component colour is zero.
pub(super) fn is_component_aggregate(record: &[u8]) -> bool {
    component_aggregate(record).is_some()
}

fn component_aggregate(record: &[u8]) -> Option<()> {
    let mut members = Members { record, at: 0 };
    members.header()?;
    members.bytes(&[0; 9])?;
    members.at = PropertyBlock::read(record, members.at)?.end();
    members.bytes(&[1])?;
    members.real(1.0)?;
    members.references(8)?;
    for _ in 0..members.count()? {
        members.text()?;
        for _ in 0..members.count()? {
            members.texts(2)?;
        }
    }
    members.skip(8)?;
    members.references(3)?;
    for _ in 0..members.count()? {
        members.text()?;
        members.references(1)?;
    }
    members.references(12)?;
    members.header()?;
    members.bytes(&[0; 8])?;
    members.references(2)?;
    for _ in 0..4 {
        members.bytes(&(-1.0_f64).to_le_bytes())?;
    }
    members.references(12)?;
    members.bytes(&[0; 5])?;
    members.skip(4 * 4)?;
    members.references(1)?;
    members.presentation()?;
    members.bytes(&[1])?;
    members.references(1)?;
    members.text()?;
    matches!(
        take_reference(record, &mut members.at)?,
        Reference::CrossSegment { .. }
    )
    .then_some(())?;
    members.references(1)?;
    members.bytes(&[0])?;
    members.texts(2)?;
    members.bytes(&[0])?;
    members.references(1)?;
    members.end()
}
