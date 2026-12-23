// SPDX-License-Identifier: Apache-2.0
//! Hand-built Parasolid transmit-stream fixtures for unit and host-codec tests.

#[cfg(test)]
pub mod carrier;
#[cfg(test)]
pub(crate) mod derived;
#[cfg(test)]
pub(crate) mod fixed_layout;
#[cfg(test)]
pub(crate) mod fixed_record;
pub mod intersection;
#[cfg(test)]
pub(crate) mod inversion;
pub mod mesh;
pub mod owned_deltas;
#[cfg(test)]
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
#[cfg(test)]
pub(crate) fn encoded_xmt(value: u32) -> Vec<u8> {
    let mut out = Vec::new();
    crate::pointer::write(&mut out, value).expect("fixture pointer is in range");
    out
}

/// Run `f` with a decode context over an empty root.
#[cfg(test)]
pub(crate) fn with_decode_context<T>(
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::service();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("test root is admitted");
    f(&ctx)
}

/// Run `f` with a decode context over `root`, after `adjust` edits the policy.
#[cfg(test)]
pub(crate) fn with_decode_context_over<T>(
    root: &[u8],
    adjust: impl FnOnce(&mut cadmpeg_core::decode::DecodePolicy),
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    adjust(&mut policy);
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(root, &arena, &policy)
        .expect("test root is admitted");
    f(&ctx)
}
