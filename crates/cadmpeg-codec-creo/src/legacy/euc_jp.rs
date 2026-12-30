// SPDX-License-Identifier: Apache-2.0
//! EUC-JP selection for the byte strings of one legacy persistence.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use encoding_rs::EUC_JP;

use super::StringValue;

const KANA_RUN: usize = 2;

/// Decodes `values` as EUC-JP when every string that is not UTF-8 has a strict
/// EUC-JP reading and one of them holds a run of kana.
pub(super) fn decode<'a>(values: impl Iterator<Item = &'a mut StringValue>) {
    let mut decoded = Vec::new();
    for value in values {
        let StringValue::Bytes { bytes } = value else {
            continue;
        };
        let Some(text) = EUC_JP.decode_without_bom_handling_and_without_replacement(bytes) else {
            return;
        };
        let text = text.into_owned();
        decoded.push((value, text));
    }
    if !decoded.iter().any(|(_, text)| has_kana_run(text)) {
        return;
    }
    for (value, text) in decoded {
        let StringValue::Bytes { bytes } = value else {
            continue;
        };
        *value = StringValue::EucJp {
            text,
            bytes: bytes.to_vec().into(),
        };
    }
}

fn has_kana_run(text: &str) -> bool {
    let mut run = 0_usize;
    text.chars().any(|character| {
        if matches!(character, '\u{3041}'..='\u{3096}' | '\u{30a1}'..='\u{30fa}') {
            let Some(next) = run.checked_add(1) else {
                return true;
            };
            run = next;
        } else {
            run = 0;
        }
        run == KANA_RUN
    })
}

#[cfg(test)]
mod tests {
    use super::{decode, StringValue};

    const TEST_KATAKANA: &[u8] = &[0xa5, 0xc6, 0xa5, 0xb9, 0xa5, 0xc8];
    const FRONT_KANJI: &[u8] = &[0xc1, 0xb0];

    fn decoded(sources: &[&[u8]]) -> Vec<StringValue> {
        let mut values: Vec<StringValue> = sources
            .iter()
            .map(|bytes| StringValue::Bytes {
                bytes: bytes.to_vec().into(),
            })
            .collect();
        decode(values.iter_mut());
        values
    }

    #[test]
    fn a_kana_run_selects_euc_jp_for_every_string_and_keeps_the_bytes() {
        assert_eq!(
            decoded(&[FRONT_KANJI, TEST_KATAKANA]),
            [
                StringValue::EucJp {
                    text: "\u{524d}".to_owned(),
                    bytes: FRONT_KANJI.to_vec().into(),
                },
                StringValue::EucJp {
                    text: "\u{30c6}\u{30b9}\u{30c8}".to_owned(),
                    bytes: TEST_KATAKANA.to_vec().into(),
                },
            ]
        );
    }

    #[test]
    fn a_string_without_a_reading_or_kana_keeps_every_string_opaque() {
        for sources in [
            &[TEST_KATAKANA, b"\xff"][..],
            &[TEST_KATAKANA, b"\xa5"],
            &[FRONT_KANJI],
            &[&TEST_KATAKANA[..2], FRONT_KANJI],
        ] {
            assert!(
                decoded(sources)
                    .iter()
                    .all(|value| matches!(value, StringValue::Bytes { .. })),
                "{sources:?}"
            );
        }
    }
}
