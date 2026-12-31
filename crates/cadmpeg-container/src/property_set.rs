// SPDX-License-Identifier: Apache-2.0
//! OLE property-set streams, as `docs/formats/property_set.md` describes them.
//!
//! [`frame`] bounds the sections, the values and the dictionary of a stream,
//! and [`value`] decodes one value. A caller decides which sets it reads,
//! which deviation from the layout it accepts, how much one unreadable part
//! costs, and what a property means.

use cadmpeg_core::decode::SourceLocation;
use cadmpeg_core::CodecError;

pub mod frame;
mod layout;
pub mod value;

/// `F29F85E0-4FF9-1068-AB91-08002B27B3D9`, in stored byte order.
pub const SUMMARY_INFORMATION: [u8; 16] = [
    0xe0, 0x85, 0x9f, 0xf2, 0xf9, 0x4f, 0x68, 0x10, 0xab, 0x91, 0x08, 0x00, 0x2b, 0x27, 0xb3, 0xd9,
];

/// `D5CDD502-2E9C-101B-9397-08002B2CF9AE`, in stored byte order.
pub const DOCUMENT_SUMMARY_INFORMATION: [u8; 16] = [
    0x02, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c, 0xf9, 0xae,
];

/// `D5CDD505-2E9C-101B-9397-08002B2CF9AE`, in stored byte order.
pub const USER_DEFINED_PROPERTIES: [u8; 16] = [
    0x05, 0xd5, 0xcd, 0xd5, 0x9c, 0x2e, 0x1b, 0x10, 0x93, 0x97, 0x08, 0x00, 0x2b, 0x2c, 0xf9, 0xae,
];

/// The property that holds the dictionary of a section.
pub const PID_DICTIONARY: u32 = 0;
/// The property that states the code page of a section.
pub const PID_CODE_PAGE: u32 = 1;
/// The property that states the locale of a section (the first system PID).
pub const PID_LOCALE: u32 = 0x8000_0000;

/// `SummaryInformation` / `DocumentSummaryInformation` `Title` or `Category` PID.
pub const PID_TITLE: u32 = 2;
/// `SummaryInformation` `Subject` PID.
pub const PID_SUBJECT: u32 = 3;
/// `SummaryInformation` `Author` PID.
pub const PID_AUTHOR: u32 = 4;
/// `SummaryInformation` `Keywords` PID.
pub const PID_KEYWORDS: u32 = 5;
/// `SummaryInformation` `Comments` PID.
pub const PID_COMMENTS: u32 = 6;
/// `SummaryInformation` `Template` PID.
pub const PID_TEMPLATE: u32 = 7;
/// `SummaryInformation` `LastAuthor` / last-saved-by PID.
pub const PID_LAST_AUTHOR: u32 = 8;
/// `SummaryInformation` `RevisionNumber` PID.
pub const PID_REVISION_NUMBER: u32 = 9;
/// `SummaryInformation` `CreateTime` PID.
pub const PID_CREATE_TIME: u32 = 12;
/// `SummaryInformation` `LastSaveTime` PID.
pub const PID_LAST_SAVE_TIME: u32 = 13;
/// `SummaryInformation` `Thumbnail` PID.
pub const PID_THUMBNAIL: u32 = 17;
/// `SummaryInformation` `AppName` / creating-application PID.
pub const PID_APP_NAME: u32 = 18;
/// `DocumentSummaryInformation` `Category` PID.
pub const PID_CATEGORY: u32 = 2;
/// `DocumentSummaryInformation` `Manager` PID.
pub const PID_MANAGER: u32 = 14;
/// `DocumentSummaryInformation` `Company` PID.
pub const PID_COMPANY: u32 = 15;

/// Iterates decoded text properties (`VT_LPSTR`, and optionally `VT_LPWSTR`) in
/// the section matching `wanted_fmtid` (or the first section when absent),
/// resolving the section code page via [`value::code_page`].
pub fn for_each_text_property(
    bytes: &[u8],
    wanted_fmtid: [u8; 16],
    max_properties: usize,
    allow_utf16: bool,
    mut on_value: impl FnMut(u32, &str),
) {
    let view = cadmpeg_core::decode::View::over_retained(bytes);
    let Ok(header) = frame::PropertySetStream::read(view) else {
        return;
    };
    let Some(entry) = header
        .sections()
        .find(|entry| entry.fmtid == wanted_fmtid)
        .or_else(|| header.sections().next())
    else {
        return;
    };
    let Ok(section) = frame::Section::read(view, entry.offset) else {
        return;
    };
    let code_page = section
        .properties()
        .take(max_properties)
        .find(|prop| prop.id == PID_CODE_PAGE)
        .and_then(|prop| {
            value::code_page(section.value_at(prop.offset).ok()?)
                .ok()
                .flatten()
        })
        .unwrap_or(value::CODE_PAGE_WIN1252);
    for prop in section.properties().take(max_properties) {
        let Ok(mut cursor) = section.value_at(prop.offset) else {
            continue;
        };
        let Ok(value_header) = value::ValueHeader::read(&mut cursor) else {
            continue;
        };
        let is_lpstr = value_header.type_code == value::VT_LPSTR;
        let is_lpwstr = allow_utf16 && value_header.type_code == value::VT_LPWSTR;
        if !is_lpstr && !is_lpwstr {
            continue;
        }
        let Ok(value::Value::Text(stored)) =
            value::Value::read(&mut cursor, value_header.type_code, code_page)
        else {
            continue;
        };
        let Ok(decoded) = stored.decode() else {
            continue;
        };
        on_value(prop.id, &decoded);
    }
}

/// Whether `pid` is a user-defined (non-reserved, non-system) property identifier.
#[must_use]
pub const fn is_user_pid(pid: u32) -> bool {
    pid > PID_CODE_PAGE && pid < PID_LOCALE
}

/// Why a part of a property-set stream does not read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// `field` starts at `location` and ends outside the bytes that hold it.
    Truncated {
        /// The field.
        field: &'static str,
        /// Where the field starts.
        location: SourceLocation,
    },
    /// The stream is shorter than its header.
    Header(SourceLocation),
    /// The header has another byte-order mark.
    ByteOrder,
    /// The header states a version that the format does not define.
    Version(u16),
    /// The stream does not have one or two sections.
    SectionCount(usize),
    /// The stream cannot hold the section entries that its header counts.
    SectionList(SourceLocation),
    /// The stated size of a section passes the end of the stream.
    Section,
    /// The section cannot hold the property entries that its header counts.
    PropertyList(SourceLocation),
    /// The dictionary counts more entries than its section can hold.
    Dictionary(SourceLocation),
    /// A value starts in the property list, off a multiple of four bytes, with
    /// another value, or outside its section.
    ValueOffset {
        /// The property that has the value.
        id: u32,
    },
    /// Bytes that only pad the layout are not zero.
    Padding,
    /// A string has bytes but no terminating NUL.
    Unterminated,
    /// A string is not text of this code page.
    Encoding(u16),
    /// Text is stored in a code page without a decoder.
    CodePage(u16),
}

impl Fault {
    /// The reason, as a clause.
    #[must_use]
    pub const fn reason(self) -> &'static str {
        match self {
            Self::Truncated { .. } => "a field lies outside the stream or its section",
            Self::Header(_) => "the stream is shorter than the 28-byte property-set header",
            Self::ByteOrder => "the byte-order mark is not FFFE",
            Self::Version(_) => "the version is not 0 or 1",
            Self::SectionCount(_) => "the stream does not have one or two sections",
            Self::SectionList(_) => "the section list lies outside the stream",
            Self::Section => "the section lies outside the stream",
            Self::PropertyList(_) => "the property list lies outside its section",
            Self::Dictionary(_) => "the dictionary lies outside its section",
            Self::ValueOffset { .. } => "a property value has an invalid offset",
            Self::Padding => "padding bytes are not zero",
            Self::Unterminated => "a string does not end with a NUL code unit",
            Self::Encoding(value::CODE_PAGE_UTF16) => "a string is not valid UTF-16",
            Self::Encoding(_) => "a string is not valid in its code page",
            Self::CodePage(_) => "the code page of a string has no decoder",
        }
    }
}

impl From<Fault> for CodecError {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::Truncated { field, location } => Self::truncated(location, field),
            Fault::Header(location) => Self::truncated(location, "property-set header"),
            Fault::SectionList(location) => Self::truncated(location, "property-set section list"),
            Fault::PropertyList(location) => Self::truncated(location, "property directory"),
            Fault::Dictionary(location) => Self::truncated(location, "property dictionary"),
            Fault::ValueOffset { id } => {
                Self::malformed(format_args!("OLE property {id} has an invalid offset"))
            }
            Fault::Version(version) => Self::malformed(format_args!(
                "OLE property-set version {version} is invalid"
            )),
            Fault::SectionCount(count) => Self::malformed(format_args!(
                "OLE property-set stream has {count} sections, not 1 or 2"
            )),
            Fault::CodePage(page) => {
                Self::NotImplemented(format!("OLE code page {page} is not implemented"))
            }
            Fault::ByteOrder
            | Fault::Section
            | Fault::Padding
            | Fault::Unterminated
            | Fault::Encoding(_) => {
                Self::malformed(format_args!("OLE property set: {}", fault.reason()))
            }
        }
    }
}

#[cfg(test)]
mod tests;
