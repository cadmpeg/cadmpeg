// SPDX-License-Identifier: Apache-2.0
//! Body operands and retained target identity of a Combine feature.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_ir::native::bytes::NativeBytes;

use super::{
    PmDcFeature, PmDcFeatureProperty, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
    ProjectionIndex,
};
use crate::label::ClassId;
use crate::pmdc::PmDcReference;

pub(super) const CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x33, 0x67, 0x23, 0xc0, 0x7e, 0x40, 0xea, 0xcb, 0x2e, 0xff, 0x66, 0x9e, 0x9a, 0xdd, 0x87, 0xf8,
]));

pub(super) fn stated<'a>(
    source: &PmDcFeature,
    resolve: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
) -> Result<super::operation::Operation, &'static str> {
    const TARGET: &str = "slot 0 is not a body selection of one surface body";
    const TOOLS: &str = "slot 1 is not an object collection of surface bodies";
    let [target, tools, operation, keep_tools] = source.properties.references() else {
        return Err("the property vector differs from the four-slot form");
    };
    let members = |reference: &PmDcReference, expected| match &resolve(reference.index())?.kind {
        PmDcFeaturePropertyKind::References { family, items } if *family == expected => {
            Some(items.references())
        }
        _ => None,
    };
    let body = |reference: &PmDcReference| {
        let property = resolve(reference.index())?;
        matches!(property.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }).then(|| property.id())
    };
    let Some([target]) = members(target, PmDcFeatureReferenceFamily::BodySelection) else {
        return Err(TARGET);
    };
    let target = body(target).ok_or(TARGET)?;
    let tools = members(tools, PmDcFeatureReferenceFamily::ObjectCollection)
        .and_then(|tools| tools.iter().map(body).collect::<Option<Vec<_>>>())
        .ok_or(TOOLS)?;
    if tools.is_empty() {
        return Err("slot 1 is an empty tool collection");
    }
    if tools.contains(&target) {
        return Err("a tool body is the target body");
    }
    let op = resolve(operation.index())
        .and_then(PmDcFeatureProperty::part_operation)
        .and_then(super::operation::BodyBoolean::from_code)
        .and_then(super::operation::BodyBoolean::boolean_op)
        .ok_or("slot 2 is not a cut, join, or intersect operation")?;
    let Some(PmDcFeaturePropertyKind::Boolean {
        value: keep_tools, ..
    }) = resolve(keep_tools.index()).map(|property| &property.kind)
    else {
        return Err("slot 3 is not a Boolean");
    };
    Ok(super::operation::Operation::Combine {
        target: super::maps::BodyOperand::one(target),
        tools: match tools.as_slice() {
            [one] => super::maps::BodyOperand::one(one.clone()),
            _ => super::maps::BodyOperand::set(tools),
        },
        op,
        keep_tools: *keep_tools,
    })
}

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> super::Admitted {
    let operation = stated(source, |reference| {
        super::resolve_property(source.identity.segment_token.as_str(), reference, index)
    })?;
    let result = super::slot_property(source, 0, index).and_then(|selector| {
        let PmDcFeaturePropertyKind::References { items, .. } = &selector.kind else {
            return None;
        };
        super::feature_result_members(ctx, &source.identity, selector, items, index)
    });
    super::noted_result(ctx, source, index, result, operation).ok_or(super::NO_RESULT)
}

#[cfg(test)]
mod tests;
