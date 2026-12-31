// SPDX-License-Identifier: Apache-2.0
//! Font table flattening and markup text decoding for PRC globals.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::model::globals::FileStructureGlobals;

use super::kinds::charset_label;

/// One flattened font entry addressed 1-based by markup tessellation font codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontEntry {
    pub(crate) name: String,
    pub(crate) character_set: u32,
    pub(crate) size: u32,
    pub(crate) attributes: u8,
}

impl FontEntry {
    /// Human-readable font character-set tag.
    pub(crate) const fn charset_name(&self) -> &'static str {
        charset_label(self.character_set)
    }
}

/// Flattens `globals.font_keys` into the 1-based lookup table indexed by
/// markup tessellation font entities (`extra_data_type == 13`).
pub(super) fn flatten_fonts(globals: Option<&FileStructureGlobals>) -> Vec<FontEntry> {
    let Some(globals) = globals else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for group in &globals.font_keys {
        for key in &group.keys {
            out.push(FontEntry {
                name: group.font_name.clone(),
                character_set: group.character_set,
                size: key.font_size,
                attributes: u8::from_ne_bytes(key.font_attributes.to_ne_bytes()),
            });
        }
    }
    out
}

/// Resolves a 1-based markup tessellation font code against the flattened table.
pub(super) fn resolve_font(fonts: &[FontEntry], code: u32) -> Option<&FontEntry> {
    let zero_based = code.checked_sub(1)?;
    let idx = usize::try_from(zero_based).ok()?;
    fonts.get(idx)
}

/// Normalizes line endings in a markup text string. The stored text is UTF-8,
/// symbols included.
pub(super) fn normalize_line_ends(raw: &str) -> String {
    raw.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::globals::{FontKey, FontKeysSameFont};

    const CHARSET_UNICODE_FLAG: u32 = 0x4000_0000;

    #[test]
    fn flattens_multi_key_font_groups_in_order() {
        let globals = FileStructureGlobals {
            font_keys: vec![
                FontKeysSameFont {
                    font_name: "Myriad CAD".to_owned(),
                    character_set: CHARSET_UNICODE_FLAG,
                    keys: vec![
                        FontKey {
                            font_size: 11,
                            font_attributes: 1,
                        },
                        FontKey {
                            font_size: 11,
                            font_attributes: 7,
                        },
                    ],
                },
                FontKeysSameFont {
                    font_name: "Arial".to_owned(),
                    character_set: 0,
                    keys: vec![FontKey {
                        font_size: 9,
                        font_attributes: 0,
                    }],
                },
            ],
            ..FileStructureGlobals::default()
        };
        let flat = flatten_fonts(Some(&globals));
        assert_eq!(flat.len(), 3);
        assert!(resolve_font(&flat, 0).is_none());
        let f1 = resolve_font(&flat, 1).expect("font 1");
        assert_eq!(f1.name, "Myriad CAD");
        assert_eq!(f1.attributes, 1);
        let f2 = resolve_font(&flat, 2).expect("font 2");
        assert_eq!(f2.name, "Myriad CAD");
        assert_eq!(f2.attributes, 7);
        let f3 = resolve_font(&flat, 3).expect("font 3");
        assert_eq!(f3.name, "Arial");
        assert_eq!(f3.charset_name(), "roman");
        assert!(resolve_font(&flat, 4).is_none());
    }

    #[test]
    fn normalizes_crlf_and_preserves_unicode_symbols() {
        assert_eq!(normalize_line_ends("⌀0.05\r\n±0.01"), "⌀0.05\n±0.01");
    }
}
