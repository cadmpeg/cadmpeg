// SPDX-License-Identifier: Apache-2.0
//! Typed traversal admission for canonical JSON serialization.

use cadmpeg_core::decode::DecodeContext;

#[derive(Clone, Copy)]
pub(crate) struct CanonicalAdmission<'ctx, 'input> {
    context: Option<(&'ctx DecodeContext<'input>, &'static str)>,
}

impl<'ctx, 'input> CanonicalAdmission<'ctx, 'input> {
    pub(crate) fn unlimited() -> Self {
        Self { context: None }
    }

    pub(crate) fn limited(ctx: &'ctx DecodeContext<'input>, operation: &'static str) -> Self {
        Self {
            context: Some((ctx, operation)),
        }
    }

    pub(crate) fn context(&self) -> Option<(&'ctx DecodeContext<'input>, &'static str)> {
        self.context
    }
}
