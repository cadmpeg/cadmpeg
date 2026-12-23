// SPDX-License-Identifier: Apache-2.0
//! Selections over the losses a report charged, and the shape of loss codes.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::report::loss::{LossKind, LossNote};
use std::collections::BTreeSet;

/// The messages of the losses whose `namespace/family.detail` name is `code`.
pub fn charged<'a>(losses: &'a [LossNote], code: &str) -> Vec<&'a str> {
    losses
        .iter()
        .filter(|loss| loss.code.to_string() == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The messages of the losses whose `family.detail` code is `code`, in any
/// namespace.
pub fn charged_local<'a>(losses: &'a [LossNote], code: &str) -> Vec<&'a str> {
    losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The messages of the losses of kind `code`.
pub fn charged_kind<'a>(losses: &'a [LossNote], code: &LossKind) -> Vec<&'a str> {
    losses
        .iter()
        .filter(|loss| loss.code == *code)
        .map(|loss| loss.message.as_str())
        .collect()
}

/// The kind of every loss in the decode report, in report order.
pub fn loss_kinds(result: &DecodeResult) -> Vec<LossKind> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect()
}

/// Asserts that no two of `codes` are equal and that each reads
/// `family.detail`: two non-empty parts of `word` bytes, `.` and `-`.
///
/// # Panics
///
/// Panics at the first code that breaks one of those rules.
#[track_caller]
pub fn assert_codes_well_formed<'code>(
    codes: impl IntoIterator<Item = &'code str>,
    word: fn(&u8) -> bool,
) {
    let mut seen = BTreeSet::new();
    for text in codes {
        assert!(seen.insert(text), "duplicate code {text}");
        let (family, detail) = text.split_once('.').expect("family.detail shape");
        assert!(!family.is_empty() && !detail.is_empty());
        assert!(
            text.bytes()
                .all(|byte| word(&byte) || byte == b'.' || byte == b'-'),
            "code {text} is not lowercase kebab"
        );
    }
}
