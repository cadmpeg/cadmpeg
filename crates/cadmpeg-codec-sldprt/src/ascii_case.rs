// SPDX-License-Identifier: Apache-2.0
//! Case-insensitive ASCII search.

pub(crate) fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    haystack
        .as_bytes()
        .windows(needle.len())
        .any(|window| window.eq_ignore_ascii_case(needle.as_bytes()))
}
