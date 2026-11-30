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

/// The object that a sub-shape binder is placed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReadBinderContext {
    pub(super) target: ReadBinderTarget,
    pub(super) object: NonBlankString,
    /// The path from the object to the binder, which ends in a point.
    pub(super) path: Option<NonBlankString>,
}

/// The offset of a sub-shape binder and its controls. A distance of nothing is
/// no offset.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadBinderOffset {
    pub(super) distance: FiniteReal,
    /// The index of `OffsetJoinType`, at most 2 where there is an offset.
    pub(super) join: u64,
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

/// What the `Placement` of a sub-shape binder does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadBinderPlacement {
    /// It moves the copy.
    Moves,
    /// The binder computes it: below `_Version` 1, in a group.
    Follows,
    /// It takes the place of the location of the one shape that a binder that
    /// is not relative copies.
    Replaces,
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
    pub(super) offset: ReadBinderOffset,
    pub(super) context: Option<ReadBinderContext>,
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
    /// The feature-arena copy. `None` where the arena refuses the context,
    /// which has a path.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(FeatureOperation::Binder {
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
                ReadBinderForm::SubShape(read) => read.arena()?,
            },
        })
    }
}

impl ReadSubShape {
    fn arena(&self) -> Option<BinderConstruction> {
        let context = self.context.as_ref();
        if context.is_some_and(|context| context.path.is_some()) {
            return None;
        }
        Some(BinderConstruction::SubShape {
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
            offset: NonZeroLength::from_assigned_real(self.offset.distance).map(|distance| {
                BinderOffset {
                    distance,
                    join: match self.offset.join {
                        0 => BinderOffsetJoin::Arcs,
                        1 => BinderOffsetJoin::Tangent,
                        _ => BinderOffsetJoin::Intersection,
                    },
                    fill: self.offset.fill,
                    open_result: self.offset.open_result,
                    intersection: self.offset.intersection,
                }
            }),
            context: context.map(|context| context.target.arena()),
        })
    }
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    grouped: bool,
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
        let shapes = sources.iter().map(|source| source.subelements.len().max(1));
        let read = read_sub_shape(ctx, properties, links, shapes.sum(), grouped)?;
        ReadBinderForm::SubShape(Box::new(required!(read)))
    };
    Ok(Some(ReadBinder { sources, form }))
}

/// The controls of a sub-shape binder that copies `shapes` shapes. `grouped`
/// tells whether a group holds the binder.
fn read_sub_shape(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
    shapes: usize,
    grouped: bool,
) -> Result<Option<ReadSubShape>, CodecError> {
    let flag = |name: &str, absent: bool| super::bool_selector(ctx, properties, name, absent);
    let relative = required!(flag("Relative", true)?);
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
    let mut contexts = properties
        .iter()
        .filter(|property| property.name == "Context");
    let context = match contexts.next() {
        Some(property) => {
            let [link] = property.links() else {
                return Ok(None);
            };
            if contexts.next().is_some() || property.type_name != "App::PropertyXLink" {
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
        None => None,
    };
    Ok(Some(ReadSubShape {
        mode: match required!(selector("BindMode")?) {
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
