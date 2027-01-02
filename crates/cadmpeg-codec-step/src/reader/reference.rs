// SPDX-License-Identifier: Apache-2.0
//! Entity references in a Part 21 value. The walk lives in `parse::reference`.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;

use crate::parse::reference::{references_with, StepRef};
use crate::parse::Value;

/// `value` out of the select wrappers that hold it.
pub(super) fn unwrapped(mut value: &Value) -> &Value {
    while let Value::Typed(_, inner) = value {
        value = inner;
    }
    value
}

/// The members of a list, also where select wrappers hold it. [`entities`]
/// passes over a member that is no reference, which a reader that refuses such
/// a list has to see.
pub(super) fn list(value: &Value) -> Option<&[Value]> {
    match unwrapped(value) {
        Value::List(values) => Some(values),
        _ => None,
    }
}

pub(super) fn references<'a, 'ctx, 'arena, 'out>(
    value: &'a Value,
    ctx: &'ctx DecodeContext<'arena>,
) -> impl Iterator<Item = Result<u64, CodecError>> + 'out
where
    'a: 'out,
    'ctx: 'out,
    'arena: 'out,
{
    entities(value, ctx, "step_reference_value_walk")
}

pub(super) fn entities<'a, 'ctx, 'arena, 'out>(
    value: &'a Value,
    ctx: &'ctx DecodeContext<'arena>,
    operation: &'static str,
) -> impl Iterator<Item = Result<u64, CodecError>> + 'out
where
    'a: 'out,
    'ctx: 'out,
    'arena: 'out,
{
    references_with(value, ctx, operation).filter_map(move |item| match item {
        Ok(StepRef::Entity(id)) => Some(Ok(id)),
        Ok(StepRef::External(_)) => None,
        Err(error) => Some(Err(error)),
    })
}

pub(super) fn each_entity(
    value: &Value,
    ctx: &DecodeContext<'_>,
    operation: &'static str,
    mut visit: impl FnMut(u64),
) -> Result<(), CodecError> {
    for id in entities(value, ctx, operation) {
        visit(id?);
    }
    Ok(())
}

pub(super) fn first_matching<'a>(
    values: impl IntoIterator<Item = &'a Value>,
    ctx: &DecodeContext<'_>,
    mut predicate: impl FnMut(u64) -> bool,
) -> Result<Option<u64>, CodecError> {
    for value in values {
        for reference in references(value, ctx) {
            let id = reference?;

            if predicate(id) {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::{first_matching, references};
    use crate::parse::Value;
    use crate::test_support::{with_policy_context, with_service_context};
    use cadmpeg_core::decode::{DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    #[test]
    fn nested_references_keep_source_order_without_a_collection() {
        let value = Value::List(
            vec![
                Value::Reference(1),
                Value::Typed(
                    "WRAPPER".into(),
                    Box::new(Value::List(
                        vec![Value::Reference(2), Value::Integer(3)].into(),
                    )),
                ),
                Value::Reference(4),
            ]
            .into(),
        );
        with_service_context(b"", |_, ctx| {
            assert_eq!(
                references(&value, ctx)
                    .collect::<Result<Vec<_>, _>>()
                    .expect("admitted traversal"),
                [1, 2, 4]
            );
            assert_eq!(
                first_matching([&value], ctx, |id| id > 1).expect("matching traversal"),
                Some(2)
            );
            let Value::List(members) = &value else {
                panic!("a list");
            };
            let wrapped = Value::Typed("WRAPPER".into(), Box::new(members[0].clone()));
            assert_eq!(crate::reader::ValueExt::reference(&wrapped), Some(1));
        });
    }

    #[test]
    fn reference_iterator_depth_follows_the_session_past_513_levels() {
        let mut value = Value::Reference(9);
        for _ in 0..600 {
            value = Value::List(vec![value].into());
        }
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 601;
        with_policy_context(b"", &policy, |_, ctx| {
            assert_eq!(
                references(&value, ctx)
                    .collect::<Result<Vec<_>, _>>()
                    .expect("admitted traversal"),
                [9]
            );
        });
        policy.limits.max_recursion_depth = 600;
        with_policy_context(b"", &policy, |_, ctx| {
            assert!(matches!(first_matching([&value], ctx, |_| true),
                Err(CodecError::ResourceLimit(refusal)) if refusal.dimension == ResourceDimension::RecursionDepth));
        });
    }

    #[test]
    fn early_matching_releases_reference_depth_guards() {
        let value = Value::List(vec![Value::Reference(9)].into());
        let mut policy = DecodePolicy::service();
        policy.limits.max_recursion_depth = 2;
        with_policy_context(b"", &policy, |_, ctx| {
            assert_eq!(
                first_matching([&value], ctx, |_| true).expect("matching traversal"),
                Some(9)
            );
            let _first = ctx
                .enter_nested("test first released level")
                .expect("root guard was released");
            let _second = ctx
                .enter_nested("test second released level")
                .expect("child guard was released");
        });
    }
}
