// SPDX-License-Identifier: Apache-2.0
//! The property-set streams that the saved-property reader and the scrub read.

use cadmpeg_container::property_set::frame::{PropertySetStream, Section, Slots};
use cadmpeg_container::property_set::value::{code_page, reads_code_page};
use cadmpeg_container::property_set::{Fault, PID_CODE_PAGE};
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

/// Reads the header of the property-set stream `root`. The stream has one or
/// two sections, which stand after the section list in any order and share no
/// byte.
pub(crate) fn open(root: View<'_>) -> Result<PropertySetStream<'_>, CodecError> {
    let stream = match PropertySetStream::read(root) {
        Ok(stream) if stream.version <= 1 => stream,
        Ok(_) | Err(Fault::ByteOrder) => return Err(unread("saved-property stream header")),
        Err(fault) => return Err(fault.into()),
    };
    if !(1..=2).contains(&stream.section_count()) {
        return Err(unread("saved-property section count"));
    }
    let mut previous: Option<View<'_>> = None;
    for entry in stream.sections() {
        if entry.offset < stream.list_end() {
            return Err(CodecError::malformed("saved-property section offset"));
        }
        let section = Section::extent(root, entry.offset)?;
        if previous
            .is_some_and(|other| other.start() < section.end() && section.start() < other.end())
        {
            return Err(CodecError::malformed("saved-property overlapping sections"));
        }
        previous = Some(section);
    }
    Ok(stream)
}

/// The one code page that a section states, which has a text decoder.
pub(crate) fn stated_code_page(slots: &Slots<'_>) -> Result<u16, CodecError> {
    let mut controls = slots.iter().filter(|slot| slot.id == PID_CODE_PAGE);
    let (Some(control), None) = (controls.next(), controls.next()) else {
        return Err(CodecError::malformed("saved-property CodePage identity"));
    };
    let Some(page) = code_page(control.view)? else {
        return Err(unread("saved-property CodePage type"));
    };
    if !reads_code_page(page) {
        return Err(CodecError::NotImplemented(format!(
            "saved-property codepage {page} is retained without a text decoder"
        )));
    }
    Ok(page)
}

/// A stored form that has no reader, as opposed to malformed content.
pub(crate) fn unread(what: &str) -> CodecError {
    CodecError::NotImplemented(format!("{what} is not read"))
}
