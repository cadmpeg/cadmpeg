// SPDX-License-Identifier: Apache-2.0
//! Extended entity data (EED) decoding for pre-R13 (`AC1009`) entities.

use cadmpeg_core::decode::View;

/// Maximum EED items decoded from a single entity record.
// resource-cap: MAX_EED_ITEMS = 1
const MAX_EED_ITEMS: usize = 4_096;

/// One decoded extended entity data item (group code `1000 + tag`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LegacyEedItem {
    /// Code 1000 (`0x00`): single-byte length-prefixed string without codepage word.
    String(String),
    /// Code 1001 (`0x01`): 0-based `APPID` table index.
    AppIdIndex(u16),
    /// Code 1002 (`0x02`): control character (`0` = `{`, nonzero = `}`).
    Control(u8),
    /// Code 1003 (`0x03`): 8-byte layer reference.
    Layer([u8; 8]),
    /// Code 1004 (`0x04`): binary byte chunk.
    Binary(Vec<u8>),
    /// Code 1005 (`0x05`): 8-byte entity handle.
    Handle(u64),
    /// Codes 1010..=1013 (`0x0A..=0x0D`): 3D point or vector.
    Point3 { tag: u8, coords: [f64; 3] },
    /// Codes 1040..=1042 (`0x28..=0x2A`): floating-point value.
    Real { tag: u8, value: f64 },
    /// Code 1070 (`0x46`): signed 16-bit integer.
    Int16(i16),
    /// Code 1071 (`0x47`): signed 32-bit integer.
    Int32(i32),
}

/// Decoded extended entity data payload attached to a legacy entity.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LegacyEed {
    pub(crate) items: Vec<LegacyEedItem>,
    pub(crate) raw: Vec<u8>,
    pub(crate) truncated: bool,
}

/// Parses a pre-R13 entity EED byte slice.
///
/// If an unknown tag or truncated payload is encountered, `truncated` is set
/// and the original bytes remain in `raw`.
pub(crate) fn parse_eed(raw: &[u8]) -> LegacyEed {
    let mut cursor = View::over_retained(raw);
    let mut items = Vec::new();
    let mut truncated = false;

    while cursor.remaining() > 0 {
        if items.len() >= MAX_EED_ITEMS {
            truncated = true;
            break;
        }
        let Some(tag) = cursor.u8() else {
            truncated = true;
            break;
        };
        let item = match tag {
            0x00 => {
                let Some(len) = cursor.u8() else {
                    truncated = true;
                    break;
                };
                let Some(bytes) = cursor.take(usize::from(len)) else {
                    truncated = true;
                    break;
                };
                LegacyEedItem::String(bytes.iter().map(|&b| char::from(b)).collect())
            }
            0x01 => match cursor.u16_le() {
                Some(idx) => LegacyEedItem::AppIdIndex(idx),
                None => {
                    truncated = true;
                    break;
                }
            },
            0x02 => match cursor.u8() {
                Some(ch) => LegacyEedItem::Control(ch),
                None => {
                    truncated = true;
                    break;
                }
            },
            0x03 => match cursor.array::<8>() {
                Some(bytes) => LegacyEedItem::Layer(bytes),
                None => {
                    truncated = true;
                    break;
                }
            },
            0x04 => {
                let Some(len) = cursor.u8() else {
                    truncated = true;
                    break;
                };
                let Some(bytes) = cursor.take(usize::from(len)) else {
                    truncated = true;
                    break;
                };
                LegacyEedItem::Binary(bytes.to_vec())
            }
            0x05 => match cursor.u64_be() {
                Some(handle) => LegacyEedItem::Handle(handle),
                None => {
                    truncated = true;
                    break;
                }
            },
            0x0A..=0x0D => {
                let (Some(x), Some(y), Some(z)) =
                    (cursor.f64_le(), cursor.f64_le(), cursor.f64_le())
                else {
                    truncated = true;
                    break;
                };
                LegacyEedItem::Point3 {
                    tag,
                    coords: [x, y, z],
                }
            }
            0x28..=0x2A => match cursor.f64_le() {
                Some(value) => LegacyEedItem::Real { tag, value },
                None => {
                    truncated = true;
                    break;
                }
            },
            0x46 => match cursor.i16_le() {
                Some(v) => LegacyEedItem::Int16(v),
                None => {
                    truncated = true;
                    break;
                }
            },
            0x47 => match cursor.i32_le() {
                Some(v) => LegacyEedItem::Int32(v),
                None => {
                    truncated = true;
                    break;
                }
            },
            _ => {
                truncated = true;
                break;
            }
        };
        items.push(item);
    }

    LegacyEed {
        items,
        raw: raw.to_vec(),
        truncated,
    }
}
