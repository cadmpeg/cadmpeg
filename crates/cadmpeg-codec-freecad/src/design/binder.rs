// SPDX-License-Identifier: Apache-2.0
//! Shape binders and sub-shape binders as their properties store them.
//!
//! [`ReadBinder::arena`] is the feature-arena copy. The design statement
//! matches this record.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::binders::{
    BinderConstruction, BinderCopyOnChange, BinderLifecycle, BinderOffset, BinderOffsetJoin,
    BinderPlacement, BinderSource, BinderTarget,
};
use cadmpeg_ir::features::{FeatureId, FeatureOperation};
use cadmpeg_ir::scalar::{FiniteReal, NonZeroLength};

use super::dressup::ReadOffsetJoin;
use super::operand::Links;
use super::PropertyRecord;
use crate::native::LinkTarget;

/// The object a binder links.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadBinderTarget {
    Feature(FeatureId),
    External {
        document: NonBlankString,
        object: NonBlankString,
    },
    Native(NonBlankString),
}

impl ReadBinderTarget {
    fn arena(&self) -> BinderTarget {
        match self {
            Self::Feature(feature) => BinderTarget::Feature {
                feature: feature.clone(),
            },
            Self::External { document, object } => BinderTarget::External {
                document: document.clone(),
                object: object.clone(),
            },
            Self::Native(reference) => BinderTarget::Native {
                reference: reference.clone(),
            },
        }
    }
}

/// One `Support` link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadBinderSource {
    pub(super) target: ReadBinderTarget,
    pub(super) subelements: Vec<NonBlankString>,
}

/// The offset of a sub-shape binder.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadBinderOffset {
    pub(super) distance: NonZeroLength,
    pub(super) join: ReadOffsetJoin,
    pub(super) fill: bool,
    pub(super) open_result: bool,
    pub(super) intersection: bool,
}

/// `BindMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBindMode {
    Synchronized,
    Frozen,
    Detached,
}

/// `BindCopyOnChange`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadCopyOnChange {
    Disabled,
    Enabled,
    Mutated,
}

/// What a sub-shape binder makes of the shapes it copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReadBinderResult {
    pub(super) fuse: bool,
    pub(super) make_face: bool,
    pub(super) refine: bool,
}

/// What the `Placement` of a sub-shape binder does. From `_Version` 1 it moves
/// the copy, and before it follows the support.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBinderPlacement {
    Follows,
    Moves,
}

/// What a sub-shape binder states beside its sources.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadSubShape {
    pub(super) mode: ReadBindMode,
    /// What `Placement` does to the copy.
    pub(super) placement: ReadBinderPlacement,
    pub(super) relative: bool,
    pub(super) copy_on_change: ReadCopyOnChange,
    pub(super) claim_children: bool,
    pub(super) partial_load: bool,
    pub(super) result: ReadBinderResult,
    pub(super) offset: Option<ReadBinderOffset>,
    pub(super) context: Option<ReadBinderTarget>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadBinderForm {
    Shape { trace_support: bool },
    SubShape(Box<ReadSubShape>),
}

/// One binder.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadBinder {
    pub(super) sources: Vec<ReadBinderSource>,
    pub(super) form: ReadBinderForm,
}

impl ReadBinder {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        FeatureOperation::Binder {
            sources: self
                .sources
                .iter()
                .map(|source| BinderSource {
                    target: source.target.arena(),
                    subelements: source.subelements.clone(),
                })
                .collect(),
            construction: match &self.form {
                ReadBinderForm::Shape { trace_support } => BinderConstruction::Shape {
                    trace_support: *trace_support,
                },
                ReadBinderForm::SubShape(read) => read.arena(),
            },
        }
    }
}

impl ReadSubShape {
    fn arena(&self) -> BinderConstruction {
        BinderConstruction::SubShape {
            lifecycle: match self.mode {
                ReadBindMode::Synchronized => BinderLifecycle::Synchronized,
                ReadBindMode::Frozen => BinderLifecycle::Frozen,
                ReadBindMode::Detached => BinderLifecycle::Detached,
            },
            placement: if self.relative {
                BinderPlacement::Relative
            } else {
                BinderPlacement::Global
            },
            copy_on_change: match self.copy_on_change {
                ReadCopyOnChange::Disabled => BinderCopyOnChange::Disabled,
                ReadCopyOnChange::Enabled => BinderCopyOnChange::Enabled,
                ReadCopyOnChange::Mutated => BinderCopyOnChange::Mutated,
            },
            claim_children: self.claim_children,
            fuse: self.result.fuse,
            make_face: self.result.make_face,
            partial_load: self.partial_load,
            refine: self.result.refine,
            offset: self.offset.as_ref().map(|offset| BinderOffset {
                distance: offset.distance,
                join: match offset.join {
                    ReadOffsetJoin::Arc => BinderOffsetJoin::Arcs,
                    ReadOffsetJoin::Tangent => BinderOffsetJoin::Tangent,
                    ReadOffsetJoin::Intersection => BinderOffsetJoin::Intersection,
                },
                fill: offset.fill,
                open_result: offset.open_result,
                intersection: offset.intersection,
            }),
            context: self.context.as_ref().map(ReadBinderTarget::arena),
        }
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadBinder>, CodecError> {
    let support = required!(super::property(properties, "Support"));
    let mut sources = Vec::new();
    for link in support
        .links()
        .iter()
        .flatten()
        .filter(|link| link.object().is_some())
    {
        let target = required!(target(link, links.feature_ids));
        let mut subelements = Vec::new();
        for selector in super::link_selectors(link) {
            subelements.push(required!(NonBlankString::new(selector.to_owned())));
        }
        sources.push(ReadBinderSource {
            target,
            subelements,
        });
    }
    let flag = |name: &str, absent: bool| super::bool_selector(ctx, properties, name, absent);
    let form = if kind == "PartDesign::ShapeBinder" {
        ReadBinderForm::Shape {
            trace_support: required!(flag("TraceSupport", false)?),
        }
    } else {
        ReadBinderForm::SubShape(Box::new(required!(read_sub_shape(ctx, properties, links)?)))
    };
    Ok(Some(ReadBinder { sources, form }))
}

fn read_sub_shape(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadSubShape>, CodecError> {
    let flag = |name: &str, absent: bool| super::bool_selector(ctx, properties, name, absent);
    let selector = |name: &str| super::enumeration_selector(ctx, properties, name, 0);
    let distance = required!(super::finite_float_selector(
        ctx,
        properties,
        "Offset",
        "App::PropertyFloat",
        FiniteReal::ZERO,
    )?);
    let join = required!(selector("OffsetJoinType")?);
    let fill = required!(flag("OffsetFill", false)?);
    let open_result = required!(flag("OffsetOpenResult", false)?);
    let intersection = required!(flag("OffsetIntersection", false)?);
    let offset = if distance.get() == 0.0 {
        None
    } else {
        Some(ReadBinderOffset {
            distance: required!(NonZeroLength::from_assigned_real(distance)),
            join: match join {
                0 => ReadOffsetJoin::Arc,
                1 => ReadOffsetJoin::Tangent,
                2 => ReadOffsetJoin::Intersection,
                _ => return Ok(None),
            },
            fill,
            open_result,
            intersection,
        })
    };
    let mut contexts = properties
        .iter()
        .filter(|property| property.name == "Context");
    let context = match contexts.next() {
        Some(property) => {
            let [link] = property.links() else {
                return Ok(None);
            };
            if contexts.next().is_some()
                || property.type_name != "App::PropertyXLink"
                || !link
                    .as_ref()
                    .is_none_or(|link| link.subelements().is_empty())
            {
                return Ok(None);
            }
            link.as_ref()
                .filter(|link| link.object().is_some_and(|object| !object.is_empty()))
                .and_then(|link| target(link, links.feature_ids))
        }
        None => None,
    };
    Ok(Some(ReadSubShape {
        mode: match required!(selector("BindMode")?) {
            0 => ReadBindMode::Synchronized,
            1 => ReadBindMode::Frozen,
            2 => ReadBindMode::Detached,
            _ => return Ok(None),
        },
        placement: match super::integer_property(ctx, properties, "_Version")? {
            Some(1..) => ReadBinderPlacement::Moves,
            _ => ReadBinderPlacement::Follows,
        },
        relative: required!(flag("Relative", true)?),
        copy_on_change: match required!(selector("BindCopyOnChange")?) {
            0 => ReadCopyOnChange::Disabled,
            1 => ReadCopyOnChange::Enabled,
            2 => ReadCopyOnChange::Mutated,
            _ => return Ok(None),
        },
        claim_children: required!(flag("ClaimChildren", false)?),
        partial_load: required!(flag("PartialLoad", false)?),
        result: ReadBinderResult {
            fuse: required!(flag("Fuse", false)?),
            make_face: required!(flag("MakeFace", true)?),
            refine: required!(flag("Refine", true)?),
        },
        offset,
        context,
    }))
}

fn target(link: &LinkTarget, features: &HashMap<&str, FeatureId>) -> Option<ReadBinderTarget> {
    let object = link.object()?;
    if let Some(document) = link.document() {
        return Some(ReadBinderTarget::External {
            document: NonBlankString::new(document.as_str().to_owned())?,
            object: NonBlankString::new(object.to_owned())?,
        });
    }
    Some(match features.get(object) {
        Some(feature) => ReadBinderTarget::Feature(feature.clone()),
        None => ReadBinderTarget::Native(NonBlankString::new(object.to_owned())?),
    })
}
