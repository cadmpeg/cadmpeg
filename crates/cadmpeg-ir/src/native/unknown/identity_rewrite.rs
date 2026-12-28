// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use crate::native::unknown::RawRetainedBytes;

impl crate::one_zero::OneZero for RawRetainedBytes {
    fn one_zero(&mut self) {}
}

rewrite_scalar!(RawRetainedBytes);
