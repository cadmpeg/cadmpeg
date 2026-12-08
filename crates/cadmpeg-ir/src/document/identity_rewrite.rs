// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

rewrite_scalar!(super::SourceMeta);

impl crate::one_zero::OneZero for super::SourceMeta {
    fn one_zero(&mut self) {
        let Self {
            identity: _,
            attributes: _,
        } = self;
    }
}
