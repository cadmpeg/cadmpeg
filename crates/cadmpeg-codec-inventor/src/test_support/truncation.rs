// SPDX-License-Identifier: Apache-2.0
//! Truncation diagnostics for crate tests, read without an unwrap on the route.
//!
//! The two forms differ in what they state. [`displayed_truncation`] returns
//! the error's own `Display` text, which names the space as well as the field
//! and the offset. [`located_truncation`] returns the variant, the field and
//! the offset, so an assertion states the truncation without the space.

use cadmpeg_core::CodecError;

/// The diagnostic a truncated read produces, without an unwrap on the route.
pub(crate) fn displayed_truncation<T: std::fmt::Debug>(result: Result<T, CodecError>) -> String {
    match result {
        Ok(value) => format!("the read succeeded with {value:?}"),
        Err(error) => error.to_string(),
    }
}

/// The truncation a read reports, as its variant, field and offset,
/// without an unwrap on the route.
pub(crate) fn located_truncation<T: std::fmt::Debug>(result: Result<T, CodecError>) -> String {
    match result {
        Ok(value) => format!("the read succeeded with {value:?}"),
        Err(CodecError::Truncated {
            location,
            operation,
        }) => format!("Truncated {operation} at offset {}", location.offset),
        Err(error) => error.to_string(),
    }
}

/// Asserts that each case, a field with its [`displayed_truncation`], reports
/// that field at offset 0 of space 0.
#[track_caller]
pub(crate) fn assert_displayed_truncations<const N: usize>(cases: [(&str, String); N]) {
    for (field, text) in cases {
        assert_eq!(
            text,
            format!("truncated input during {field} at space 0 offset 0")
        );
    }
}

/// Asserts that each case, a field with its [`located_truncation`], reports
/// that field at offset 0.
#[track_caller]
pub(crate) fn assert_located_truncations<const N: usize>(cases: [(&str, String); N]) {
    for (field, text) in cases {
        assert_eq!(text, format!("Truncated {field} at offset 0"));
    }
}

/// Asserts that `refused` holds for every truncation of `bytes` and for `bytes`
/// with a zero byte appended.
#[track_caller]
pub(crate) fn assert_exact_frame(bytes: &[u8], refused: impl Fn(&[u8]) -> bool) {
    for len in 0..bytes.len() {
        assert!(refused(&bytes[..len]), "truncated to {len} bytes");
    }
    let mut extended = bytes.to_vec();
    extended.push(0);
    assert!(refused(&extended), "one appended byte");
}
