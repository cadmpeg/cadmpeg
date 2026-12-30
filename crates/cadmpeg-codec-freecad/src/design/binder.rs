// SPDX-License-Identifier: Apache-2.0
//! Shape binders and sub-shape binders as their properties store them.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::scalar::{FiniteReal, NonZeroLength};

use super::operand::Links;
use super::PropertyRecord;
use crate::native::LinkTarget;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ReadBinderTarget {
    Feature(FeatureId),
    External {
        document: NonBlankString,
        object: NonBlankString,
    },
    Native(NonBlankString),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadBinderSource {
    pub(super) target: ReadBinderTarget,
    pub(super) subelements: Vec<NonBlankString>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadBinderContext {
    pub(super) target: ReadBinderTarget,
    pub(super) object: NonBlankString,
    pub(super) path: Option<NonBlankString>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadBinderOffset {
    pub(super) distance: FiniteReal,
    pub(super) join: u64,
    pub(super) fill: bool,
    pub(super) open_result: bool,
    pub(super) intersection: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBindMode {
    Synchronized,
    Frozen,
    Detached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadCopyOnChange {
    Disabled,
    Enabled,
    Mutated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReadBinderResult {
    pub(super) fuse: bool,
    pub(super) make_face: bool,
    pub(super) refine: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBinderPlacement {
    Moves,
    Follows,
    Replaces,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadSubShape {
    pub(super) mode: ReadBindMode,
    pub(super) placement: ReadBinderPlacement,
    pub(super) relative: bool,
    pub(super) copy_on_change: ReadCopyOnChange,
    pub(super) claim_children: bool,
    pub(super) partial_load: bool,
    pub(super) result: ReadBinderResult,
    pub(super) offset: ReadBinderOffset,
    pub(super) context: Option<ReadBinderContext>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadBinderForm {
    Shape { trace_support: bool },
    SubShape(Box<ReadSubShape>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadBinder {
    pub(super) sources: Vec<ReadBinderSource>,
    pub(super) form: ReadBinderForm,
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    grouped: bool,
) -> Result<Option<ReadBinder>, CodecError> {
    let support = required!(crate::native::property(properties, "Support"));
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
        let shapes = sources.iter().map(|source| source.subelements.len().max(1));
        let read = read_sub_shape(ctx, properties, links, shapes.sum(), grouped)?;
        ReadBinderForm::SubShape(Box::new(required!(read)))
    };
    Ok(Some(ReadBinder { sources, form }))
}

fn read_sub_shape(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    shapes: usize,
    grouped: bool,
) -> Result<Option<ReadSubShape>, CodecError> {
    let flag = |name: &str, absent: bool| super::bool_selector(ctx, properties, name, absent);
    let relative = required!(flag("Relative", true)?);
    let selector = |name: &str| super::enumeration_selector(properties, name, 0);
    let distance = required!(super::finite_float_selector(
        ctx,
        properties,
        "Offset",
        "App::PropertyFloat",
        FiniteReal::ZERO,
    )?);
    let join = required!(selector("OffsetJoinType"));
    let fill = required!(flag("OffsetFill", false)?);
    let open_result = required!(flag("OffsetOpenResult", false)?);
    let intersection = required!(flag("OffsetIntersection", false)?);
    if distance.get() != 0.0 && (join > 2 || NonZeroLength::from_assigned_real(distance).is_none())
    {
        return Ok(None);
    }
    let offset = ReadBinderOffset {
        distance,
        join,
        fill,
        open_result,
        intersection,
    };
    let context =
        match crate::native::sole_named_property("", properties.iter().copied(), "Context") {
            Ok(Some(property)) => {
                let [link] = property.links() else {
                    return Ok(None);
                };
                if property.type_name != "App::PropertyXLink" {
                    return Ok(None);
                }
                let path = match link.as_ref().map(LinkTarget::subelements) {
                    None | Some([]) => None,
                    Some([path]) if path.ends_with('.') => NonBlankString::new(path.clone()),
                    Some(_) => return Ok(None),
                };
                link.as_ref()
                    .filter(|link| link.object().is_some_and(|object| !object.is_empty()))
                    .and_then(|link| {
                        Some(ReadBinderContext {
                            target: target(link, links.feature_ids)?,
                            object: NonBlankString::new(link.object()?.to_owned())?,
                            path,
                        })
                    })
            }
            Ok(None) => None,
            Err(_) => return Ok(None),
        };
    Ok(Some(ReadSubShape {
        mode: match required!(selector("BindMode")) {
            0 => ReadBindMode::Synchronized,
            1 => ReadBindMode::Frozen,
            2 => ReadBindMode::Detached,
            _ => return Ok(None),
        },
        placement: if relative {
            match super::integer_property(ctx, properties, "_Version")? {
                Some(1..) => ReadBinderPlacement::Moves,
                _ if grouped => ReadBinderPlacement::Follows,
                _ => ReadBinderPlacement::Moves,
            }
        } else if shapes == 1 {
            ReadBinderPlacement::Replaces
        } else {
            ReadBinderPlacement::Moves
        },
        relative,
        copy_on_change: match required!(selector("BindCopyOnChange")) {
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
