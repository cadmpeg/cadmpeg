// SPDX-License-Identifier: Apache-2.0
//! The property-set streams that the saved-property reader and the scrub read.

use crate::sole::sole;
use cadmpeg_container::property_set::frame::{PropertySetStream, Section, Slots};
use cadmpeg_container::property_set::value::{code_page, reads_code_page};
use cadmpeg_container::property_set::{Fault, PID_CODE_PAGE};
use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

pub(crate) fn open(root: View<'_>) -> Result<PropertySetStream<'_>, CodecError> {
    let stream = match PropertySetStream::read_standard(root) {
        Ok(stream) => stream,
        Err(Fault::ByteOrder | Fault::Version(_)) => {
            return Err(unread("saved-property stream header"))
        }
        Err(Fault::SectionCount(_)) => return Err(unread("saved-property section count")),
        Err(fault) => return Err(fault.into()),
    };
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

pub(crate) fn stated_code_page(slots: &Slots<'_>) -> Result<u16, CodecError> {
    let Some(control) = sole(slots.iter().filter(|slot| slot.id == PID_CODE_PAGE)) else {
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

pub(crate) fn unread(what: &str) -> CodecError {
    CodecError::NotImplemented(format!("{what} is not read"))
}
