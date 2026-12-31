// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use crate::native::unknown::RawRetainedBytes;

impl crate::nodes::Nodes for RawRetainedBytes {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {}
}

rewrite_scalar!(RawRetainedBytes);
