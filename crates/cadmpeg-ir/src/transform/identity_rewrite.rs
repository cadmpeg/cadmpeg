// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{Transform, Transform2};

impl crate::nodes::Nodes for Transform2 {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        crate::nodes::Nodes::nodes(&mut self.rows, visit);
    }
}

impl crate::nodes::Nodes for Transform {
    fn fields<Visitor: crate::nodes::Visit>(&mut self, visit: &mut Visitor) {
        crate::nodes::Nodes::nodes(&mut self.rows, visit);
    }
}
