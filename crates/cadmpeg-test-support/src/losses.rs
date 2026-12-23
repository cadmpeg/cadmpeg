// SPDX-License-Identifier: Apache-2.0
//! Selections over the losses a report charged.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::report::loss::{LossKind, LossNote};

/// The messages of the losses whose `namespace/family.detail` name is `code`.
pub fn charged<'a>(losses: &'a [LossNote], code: &str) -> Vec<&'a str> {
    losses
        .iter()
        .filter(|loss| loss.code.to_string() == code)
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
