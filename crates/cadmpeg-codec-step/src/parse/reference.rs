// SPDX-License-Identifier: Apache-2.0
//! Iterative walk of entity and external references in a Part 21 value.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::decode::{DecodeContext, DepthGuard};
use cadmpeg_core::CodecError;

use super::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepRef {
    Entity(u64),
    External(u64),
}

struct Frame<'a, 'ctx> {
    value: &'a Value,
    next_child: usize,
    _depth: DepthGuard<'ctx>,
}

pub(crate) struct References<'a, 'ctx, 'arena> {
    frames: Vec<Frame<'a, 'ctx>>,
    root: Option<&'a Value>,
    ctx: &'ctx DecodeContext<'arena>,
    operation: &'static str,
}

pub(crate) fn references_with<'a, 'ctx, 'arena>(
    value: &'a Value,
    ctx: &'ctx DecodeContext<'arena>,
    operation: &'static str,
) -> References<'a, 'ctx, 'arena> {
    References {
        frames: Vec::new(),
        root: Some(value),
        ctx,
        operation,
    }
}

impl<'a> References<'a, '_, '_> {
    fn push_frame(&mut self, value: &'a Value) -> Result<(), CodecError> {
        let depth = self.ctx.enter_nested(self.operation)?;
        self.frames.push(Frame {
            value,
            next_child: 0,
            _depth: depth,
        });
        Ok(())
    }

    fn advance(&mut self) -> Result<Option<StepRef>, CodecError> {
        if let Some(root) = self.root.take() {
            self.push_frame(root)?;
        }
        while let Some(frame) = self.frames.last_mut() {
            let child = match frame.value {
                Value::Reference(id) => {
                    let id = *id;
                    self.frames.pop();
                    return Ok(Some(StepRef::Entity(id)));
                }
                Value::ExternalReference(id) => {
                    let id = *id;
                    self.frames.pop();
                    return Ok(Some(StepRef::External(id)));
                }
                Value::List(values) => {
                    let child = values.get(frame.next_child);
                    if child.is_some() {
                        frame.next_child = frame.next_child.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("STEP reference index overflow")
                        })?;
                    }
                    child
                }
                Value::Typed(_, value) if frame.next_child == 0 => {
                    frame.next_child = 1;
                    Some(value.as_ref())
                }
                _ => None,
            };
            if let Some(child) = child {
                self.push_frame(child)?;
            } else {
                self.frames.pop();
            }
        }
        Ok(None)
    }
}

impl Iterator for References<'_, '_, '_> {
    type Item = Result<StepRef, CodecError>;

    fn next(&mut self) -> Option<Self::Item> {
        match self.advance() {
            Ok(Some(reference)) => Some(Ok(reference)),
            Ok(None) => None,
            Err(error) => {
                self.root = None;
                self.frames.clear();
                Some(Err(error))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{references_with, StepRef};
    use crate::parse::Value;
    use crate::test_support::with_service_context;

    #[test]
    fn an_external_reference_is_a_different_kind_of_name() {
        let value = Value::List(
            vec![
                Value::Reference(1),
                Value::Typed("WRAPPER".into(), Box::new(Value::ExternalReference(2))),
                Value::Reference(4),
            ]
            .into(),
        );
        with_service_context(b"", |_, ctx| {
            assert_eq!(
                references_with(&value, ctx, "step_reference_value_walk")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("admitted traversal"),
                [StepRef::Entity(1), StepRef::External(2), StepRef::Entity(4)]
            );
        });
    }
}
