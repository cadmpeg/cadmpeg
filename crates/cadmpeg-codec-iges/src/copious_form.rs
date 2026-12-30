// SPDX-License-Identifier: Apache-2.0
//! The interpretation flag that each form of Copious Data (Type 106) expects.

pub(crate) fn expected_interpretation(form: i64) -> Option<i64> {
    match form {
        1 | 11 | 20 | 21 | 31..=38 | 40 | 63 => Some(1),
        2 | 12 => Some(2),
        3 | 13 => Some(3),
        _ => None,
    }
}
