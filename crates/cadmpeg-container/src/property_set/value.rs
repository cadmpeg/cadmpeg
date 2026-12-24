// SPDX-License-Identifier: Apache-2.0
//! The typed values and the text of a property set.

use std::borrow::Cow;

use cadmpeg_core::decode::{index_from_u32, u64_from_index, ParseError, View};
use encoding_rs::Encoding;

use super::frame::{take_padding, truncated};
use super::layout::value_header;
use super::Fault;

/// The type of no value.
pub const VT_EMPTY: u16 = 0x0000;
/// The type of a null value.
pub const VT_NULL: u16 = 0x0001;
/// The type of an `i16`.
pub const VT_I2: u16 = 0x0002;
/// The type of a `u32`.
pub const VT_UI4: u16 = 0x0013;
/// The type of text in UTF-16.
pub const VT_LPWSTR: u16 = 0x001f;
/// The type of a count of 100-nanosecond intervals since 1601.
pub const VT_FILETIME: u16 = 0x0040;
/// The type of a vector element that states its own type.
const VT_VARIANT: u16 = 0x000c;
/// The bit of a vector type.
const VT_VECTOR: u16 = 0x1000;

/// The code page whose text is UTF-16, little-endian.
pub const CODE_PAGE_UTF16: u16 = 1200;

/// How the values of a type are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// No bytes.
    Empty,
    /// `i8`.
    I1,
    /// `i16`.
    I2,
    /// `i32`.
    I4,
    /// `i64`.
    I8,
    /// `u8`.
    Ui1,
    /// `u16`.
    Ui2,
    /// `u32`.
    Ui4,
    /// `u64`.
    Ui8,
    /// `f32`.
    R4,
    /// `f64`.
    R8,
    /// An `i16` that is 0 or -1.
    Bool,
    /// A `u64` count of 100-nanosecond intervals.
    Filetime,
    /// Text in the code page of the section, after its length in bytes.
    CodePageText,
    /// UTF-16 text, after its length in code units.
    UnicodeText,
    /// Bytes, after their length.
    Binary,
    /// A clipboard format and its data, after their length.
    Clipboard,
    /// 16 bytes.
    Guid,
    /// A count and that many values.
    Vector,
    /// A form that this reader does not know.
    Unknown,
}

impl Form {
    /// The form of type `type_code`.
    #[must_use]
    pub const fn of(type_code: u16) -> Self {
        if type_code & VT_VECTOR != 0 {
            return Self::Vector;
        }
        match type_code {
            VT_EMPTY | VT_NULL => Self::Empty,
            VT_I2 => Self::I2,
            0x0003 | 0x0016 | 0x000a => Self::I4,
            0x0004 => Self::R4,
            0x0005 | 0x0007 => Self::R8,
            0x0006 | 0x0014 => Self::I8,
            0x000b => Self::Bool,
            0x0010 => Self::I1,
            0x0011 => Self::Ui1,
            0x0012 => Self::Ui2,
            VT_UI4 | 0x0017 => Self::Ui4,
            0x0015 => Self::Ui8,
            0x001e | 0x0008 => Self::CodePageText,
            VT_LPWSTR => Self::UnicodeText,
            VT_FILETIME => Self::Filetime,
            0x0041 | 0x0046 => Self::Binary,
            0x0047 => Self::Clipboard,
            0x0048 => Self::Guid,
            _ => Self::Unknown,
        }
    }
}

/// The header of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ValueHeader {
    /// The stated type.
    pub type_code: u16,
    /// The two bytes after the type. The layout stores zero.
    pub padding: u16,
}

impl ValueHeader {
    /// Reads the header at `cursor`.
    ///
    /// # Errors
    ///
    /// Returns a fault when the header is cut.
    pub fn read(cursor: &mut View<'_>) -> Result<Self, Fault> {
        let cut = truncated(*cursor, "type");
        let header = cursor.req_take(value_header::LEN).map_err(|_| cut)?;
        Ok(Self {
            type_code: View::u16_le_at(header, value_header::TYPE).ok_or(cut)?,
            padding: View::u16_le_at(header, value_header::PADDING).ok_or(cut)?,
        })
    }

    /// Reads the header at `cursor`, whose padding must be zero.
    ///
    /// # Errors
    ///
    /// Returns a fault when the header is cut or its padding is not zero.
    pub fn read_padded(cursor: &mut View<'_>) -> Result<Self, Fault> {
        match Self::read(cursor)? {
            header if header.padding == value_header::PADDING_VALUE => Ok(header),
            _ => Err(Fault::Padding),
        }
    }
}

/// One stored value. Text and bytes stay in the stream.
#[derive(Debug, Clone, Copy)]
pub enum Value<'a> {
    /// A value of a type without bytes.
    Empty,
    /// A signed integer.
    Signed(i64),
    /// An unsigned integer.
    Unsigned(u64),
    /// A real number.
    Float(f64),
    /// A Boolean as stored: 0 is false and -1 is true.
    Bool(i16),
    /// A count of 100-nanosecond intervals.
    Filetime(u64),
    /// Text.
    Text(StoredText<'a>),
    /// Bytes.
    Binary(View<'a>),
    /// Clipboard data.
    Clipboard {
        /// The clipboard format.
        format: u32,
        /// The data after the format.
        data: View<'a>,
    },
    /// 16 bytes of an identifier, in stored order.
    Guid([u8; 16]),
    /// A vector whose elements are bounded.
    Vector {
        /// The number of elements.
        len: u32,
        /// Whether an element is text in the code page of the section.
        code_page_text: bool,
    },
    /// A value of a type that this reader does not know.
    Unknown,
}

impl<'a> Value<'a> {
    /// Reads the value of type `type_code` at `cursor`, whose window starts
    /// with the header of the value. `code_page` is the code page of the
    /// section.
    ///
    /// The cursor stops after the value and before the bytes that pad it. It
    /// stops at the end of the window after a value of an unknown type.
    ///
    /// # Errors
    ///
    /// Returns a fault when the window cuts the value, or when bytes that pad
    /// a vector element are not zero.
    pub fn read(cursor: &mut View<'a>, type_code: u16, code_page: u16) -> Result<Self, Fault> {
        Ok(match Form::of(type_code) {
            Form::Empty => Self::Empty,
            Form::I1 => Self::Signed(i64::from(field(cursor.req_u8(), "VT_I1")?.cast_signed())),
            Form::I2 => Self::Signed(i64::from(field(cursor.req_i16_le(), "VT_I2")?)),
            Form::I4 => Self::Signed(i64::from(field(cursor.req_i32_le(), "VT_I4")?)),
            Form::I8 => Self::Signed(field(cursor.req_i64_le(), "VT_I8")?),
            Form::Ui1 => Self::Unsigned(u64::from(field(cursor.req_u8(), "VT_UI1")?)),
            Form::Ui2 => Self::Unsigned(u64::from(field(cursor.req_u16_le(), "VT_UI2")?)),
            Form::Ui4 => Self::Unsigned(u64::from(field(cursor.req_u32_le(), "VT_UI4")?)),
            Form::Ui8 => Self::Unsigned(field(cursor.req_u64_le(), "VT_UI8")?),
            Form::R4 => Self::Float(f64::from(field(cursor.req_f32_le(), "VT_R4")?)),
            Form::R8 => Self::Float(field(cursor.req_f64_le(), "VT_R8")?),
            Form::Bool => Self::Bool(field(cursor.req_i16_le(), "VT_BOOL")?),
            Form::Filetime => Self::Filetime(field(cursor.req_u64_le(), "FILETIME")?),
            Form::CodePageText => {
                let size = field(cursor.req_u32_le(), "code-page string size")?;
                let view = field(cursor.req_take_child(index_from_u32(size)), "string")?;
                Self::Text(StoredText { view, code_page })
            }
            Form::UnicodeText => {
                let units = field(cursor.req_u32_le(), "Unicode string length")?;
                Self::Text(StoredText::take_units(
                    cursor,
                    units,
                    CODE_PAGE_UTF16,
                    "Unicode string",
                )?)
            }
            Form::Binary => {
                let size = field(cursor.req_u32_le(), "BLOB size")?;
                Self::Binary(field(cursor.req_take_child(index_from_u32(size)), "BLOB")?)
            }
            Form::Clipboard => {
                let size = field(cursor.req_u32_le(), "clipboard size")?;
                let mut data = field(
                    cursor.req_take_child(index_from_u32(size)),
                    "clipboard data",
                )?;
                Self::Clipboard {
                    format: field(data.req_u32_le(), "clipboard format")?,
                    data: field(data.req_take_child(data.remaining()), "clipboard data")?,
                }
            }
            Form::Guid => {
                let cut = truncated(*cursor, "CLSID");
                Self::Guid(cursor.array().ok_or(cut)?)
            }
            Form::Vector => Self::read_vector(cursor, type_code & !VT_VECTOR, code_page)?,
            Form::Unknown => {
                cursor.seek_to_end();
                Self::Unknown
            }
        })
    }

    fn read_vector(cursor: &mut View<'a>, element: u16, code_page: u16) -> Result<Self, Fault> {
        let len = field(cursor.req_u32_le(), "vector element count")?;
        let mut code_page_text = false;
        if element != VT_VARIANT && matches!(Form::of(element), Form::Empty | Form::Unknown) {
            cursor.seek_to_end();
            return Ok(Self::Vector {
                len,
                code_page_text,
            });
        }
        // Each element takes bytes, so the window bounds the loop.
        for _ in 0..len {
            let type_code = if element == VT_VARIANT {
                ValueHeader::read_padded(cursor)?.type_code
            } else {
                element
            };
            let form = Form::of(type_code);
            code_page_text |= form == Form::CodePageText;
            if form == Form::Vector {
                cursor.seek_to_end();
            } else {
                Self::read(cursor, type_code, code_page)?;
            }
            let padded = element == VT_VARIANT
                || matches!(
                    form,
                    Form::CodePageText | Form::UnicodeText | Form::Binary | Form::Clipboard
                );
            // The section can end without the padding of its last value.
            if padded
                && take_padding(cursor).is_ok_and(|padding| padding.iter().any(|byte| *byte != 0))
            {
                return Err(Fault::Padding);
            }
        }
        Ok(Self::Vector {
            len,
            code_page_text,
        })
    }
}

/// Reads the code page that the value in `slot` states, or `None` when it has
/// another type than [`VT_I2`].
///
/// # Errors
///
/// Returns a fault when the value is cut or the padding of its type is not
/// zero.
pub fn code_page(slot: View<'_>) -> Result<Option<u16>, Fault> {
    let mut cursor = slot;
    if ValueHeader::read_padded(&mut cursor)?.type_code != VT_I2 {
        return Ok(None);
    }
    field(cursor.req_u16_le(), "code page").map(Some)
}

/// Text as a property set stores it, with its terminating NUL.
#[derive(Debug, Clone, Copy)]
pub struct StoredText<'a> {
    /// The stored bytes.
    pub view: View<'a>,
    /// The code page of the bytes.
    pub code_page: u16,
}

impl<'a> StoredText<'a> {
    /// Takes `field`, which has `units` code units of `code_page`, from
    /// `cursor`.
    pub(super) fn take_units(
        cursor: &mut View<'a>,
        units: u32,
        code_page: u16,
        field: &'static str,
    ) -> Result<Self, Fault> {
        let cut = truncated(*cursor, field);
        let view = index_from_u32(units)
            .checked_mul(unit_width(code_page))
            .and_then(|size| cursor.req_take_child(size).ok())
            .ok_or(cut)?;
        Ok(Self { view, code_page })
    }

    /// The most bytes that the decoded text takes, or `None` when `u64` cannot
    /// state them.
    #[must_use]
    pub fn decoded_bound(&self) -> Option<u64> {
        let units = u64_from_index(self.view.window().len() / unit_width(self.code_page));
        // A code unit of 16 bits gives at most three bytes, and a byte of a
        // code page one character of at most three.
        units.checked_mul(if self.code_page == 65001 { 1 } else { 3 })
    }

    /// Decodes the text without its terminating NUL. Text without bytes is
    /// empty.
    ///
    /// # Errors
    ///
    /// Returns a fault when the bytes have no terminating NUL or are not text
    /// of the code page, or when the code page has no decoder.
    pub fn decode(&self) -> Result<String, Fault> {
        let stored = self.view.window();
        let encoding = encoding(self.code_page).ok_or(Fault::CodePage(self.code_page))?;
        if stored.is_empty() {
            return Ok(String::new());
        }
        let terminator: &[u8] = if self.code_page == CODE_PAGE_UTF16 {
            &[0, 0]
        } else {
            &[0]
        };
        if !stored.len().is_multiple_of(terminator.len()) {
            return Err(Fault::Encoding(self.code_page));
        }
        let text = stored.strip_suffix(terminator).ok_or(Fault::Unterminated)?;
        encoding
            .decode_without_bom_handling_and_without_replacement(text)
            .map(Cow::into_owned)
            .ok_or(Fault::Encoding(self.code_page))
    }
}

/// The bytes of one code unit of `code_page`.
#[must_use]
pub const fn unit_width(code_page: u16) -> usize {
    if code_page == CODE_PAGE_UTF16 {
        2
    } else {
        1
    }
}

/// Whether text in `code_page` can be decoded.
#[must_use]
pub fn reads_code_page(code_page: u16) -> bool {
    encoding(code_page).is_some()
}

fn encoding(code_page: u16) -> Option<&'static Encoding> {
    Some(match code_page {
        874 => encoding_rs::WINDOWS_874,
        932 => encoding_rs::SHIFT_JIS,
        936 => encoding_rs::GBK,
        949 => encoding_rs::EUC_KR,
        950 => encoding_rs::BIG5,
        CODE_PAGE_UTF16 => encoding_rs::UTF_16LE,
        1250 => encoding_rs::WINDOWS_1250,
        1251 => encoding_rs::WINDOWS_1251,
        1252 => encoding_rs::WINDOWS_1252,
        1253 => encoding_rs::WINDOWS_1253,
        1254 => encoding_rs::WINDOWS_1254,
        1255 => encoding_rs::WINDOWS_1255,
        1256 => encoding_rs::WINDOWS_1256,
        1257 => encoding_rs::WINDOWS_1257,
        1258 => encoding_rs::WINDOWS_1258,
        65001 => encoding_rs::UTF_8,
        _ => return None,
    })
}

/// Names `field` in the fault of a read that the window cuts.
fn field<T>(read: Result<T, ParseError>, field: &'static str) -> Result<T, Fault> {
    read.map_err(|error| Fault::Truncated {
        field,
        location: error.location,
    })
}
