// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{Transform, Transform2};

rewrite_scalar!(Transform);
rewrite_scalar!(Transform2);

impl crate::one_zero::OneZero for Transform2 {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.rows);
    }
}

impl crate::one_zero::OneZero for Transform {
    fn one_zero(&mut self) {
        crate::one_zero::OneZero::one_zero(&mut self.rows);
    }
}
