// SPDX-License-Identifier: Apache-2.0
//! Hand-built Parasolid transmit-stream fixtures for unit and host-codec tests.

#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

#[cfg(test)]
pub mod carrier;
#[cfg(test)]
pub(crate) mod derived;
pub mod emitted_records;
#[cfg(test)]
pub(crate) mod fixed_layout;
pub mod fixed_record;
pub mod fixed_streams;
pub mod intersection;
#[cfg(test)]
pub(crate) mod inversion;
pub mod mesh;
pub mod owned_deltas;
pub mod parasolid;
pub mod pcurve;
pub mod polyline;
pub mod replay;
pub mod sequence;
pub mod test_pmarks;
pub mod transmit;
#[cfg(test)]
pub(crate) mod wavy;
pub mod world;
pub mod xt_nodes;

use std::fmt;

/// A hand-built fixture that does not state a value its construction needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureError {
    expected: String,
}

impl FixtureError {
    pub(crate) fn new(expected: impl Into<String>) -> Self {
        Self {
            expected: expected.into(),
        }
    }
}

impl fmt::Display for FixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the fixture does not state {}", self.expected)
    }
}

impl std::error::Error for FixtureError {}

/// Turns a fixture lookup or construction step into a [`FixtureError`].
pub(crate) trait Stated<T> {
    fn stated(self, expected: &str) -> Result<T, FixtureError>;
}

impl<T> Stated<T> for Option<T> {
    fn stated(self, expected: &str) -> Result<T, FixtureError> {
        self.ok_or_else(|| FixtureError::new(expected))
    }
}

impl<T, E: fmt::Debug> Stated<T> for Result<T, E> {
    fn stated(self, expected: &str) -> Result<T, FixtureError> {
        self.map_err(|error| FixtureError::new(format!("{expected}: {error:?}")))
    }
}

/// Encode one stream-local identity in its variable-width wire form.
#[must_use]
pub fn encoded_xmt(value: u32) -> Vec<u8> {
    let mut out = Vec::new();
    crate::pointer::write(&mut out, value).expect("fixture pointer is in range");
    out
}

/// Run `f` with a decode context over an empty root.
#[cfg(test)]
pub(crate) fn with_decode_context<T>(
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[],
        &cadmpeg_core::decode::DecodePolicy::service(),
        f,
    )
}
