// SPDX-License-Identifier: Apache-2.0
//! The complete frames of a mesh body and of the component that owns a mesh
//! collection
//! ([spec §3.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#31-design-metadata)).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_f3d_native::bytes::Utf16Controls;
use std::num::NonZeroU32;

use cadmpeg_core::decode::View;

use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::bytes::{
    lp_ascii_filtered_view, lp_utf16_bounded_view, take_reference, Reference,
};
use cadmpeg_f3d_native::records::presentation::PHYSICAL_MATERIAL_LIBRARY_ID;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ReceivedBody {
    pub(super) ordinal: NonZeroU32,
    pub(super) listed: bool,
}

struct Members<'a> {
    view: View<'a>,
}

impl Members<'_> {
    fn bytes(&mut self, expected: &[u8]) -> Option<()> {
        (self.view.take(expected.len())? == expected).then_some(())
    }

    fn byte(&mut self) -> Option<u8> {
        self.view.u8()
    }

    fn skip(&mut self, len: usize) -> Option<()> {
        self.view.skip(len)
    }

    fn count(&mut self) -> Option<u32> {
        self.view.u32_le()
    }

    fn real(&mut self, expected: f32) -> Option<()> {
        self.bytes(&expected.to_le_bytes())
    }

    fn text(&mut self) -> Option<()> {
        let (_, end) = lp_utf16_bounded_view(
            self.view.window(),
            self.view.position(),
            0..=self.view.window().len(),
            Utf16Controls::Allow,
        )?;
        self.view.seek(end)
    }

    fn texts(&mut self, count: usize) -> Option<()> {
        (0..count).try_for_each(|_| self.text())
    }

    fn references(&mut self, count: usize) -> Option<()> {
        let mut at = self.view.position();
        (0..count).try_for_each(|_| take_reference(self.view.window(), &mut at).map(|_| ()))?;
        self.view.seek(at)
    }

    fn local_reference(&mut self) -> Option<()> {
        let mut at = self.view.position();
        take_reference(self.view.window(), &mut at)?.local()?;
        self.view.seek(at)
    }

    fn header(&mut self) -> Option<()> {
        let bytes = self.view.window();
        let (_, index) =
            lp_ascii_filtered_view(bytes, self.view.position(), 3..=3, u8::is_ascii_digit)?;
        (View::u32_le_at(bytes, index)? == View::u32_le_at(bytes, 7)?).then_some(())?;
        self.view.seek(index.checked_add(4)?)
    }

    fn presentation(&mut self) -> Option<()> {
        self.text()?;
        let (library, end) = lp_utf16_bounded_view(
            self.view.window(),
            self.view.position(),
            36..=36,
            Utf16Controls::Allow,
        )?;
        library
            .to_owned_string()
            .eq_ignore_ascii_case(PHYSICAL_MATERIAL_LIBRARY_ID)
            .then_some(())?;
        self.view.seek(end)?;
        self.bytes(&[0; 4])?;
        self.text()
    }

    fn end(self) -> Option<()> {
        self.view.is_empty().then_some(())
    }
}

/// The place in its collection of the mesh body whose complete unflagged
/// version-7 frame is `record`.
pub(super) fn received_body(record: &[u8]) -> Option<ReceivedBody> {
    let mut members = Members {
        view: View::over_retained(record),
    };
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
    let mut members = Members {
        view: View::over_retained(record),
    };
    members.header()?;
    members.bytes(&[0; 9])?;
    let end = PropertyBlock::read(record, members.view.position())?.end();
    members.view.seek(end)?;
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
    let mut at = members.view.position();
    matches!(
        take_reference(record, &mut at)?,
        Reference::CrossSegment { .. }
    )
    .then_some(())?;
    members.view.seek(at)?;
    members.references(1)?;
    members.bytes(&[0])?;
    members.texts(2)?;
    members.bytes(&[0])?;
    members.references(1)?;
    members.end()
}
