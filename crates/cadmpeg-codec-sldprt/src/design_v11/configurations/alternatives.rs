// SPDX-License-Identifier: Apache-2.0
//! The alternatives that the lane of a configuration chooses for an extrude
//! or a revolve: the kind of each end, and the operation.

use std::mem::discriminant;

use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{Boolean, SolidOutput};

use super::super::read::objects::Objects;

/// Which alternatives of a feature the base holds from a record.
#[derive(Clone, Copy)]
pub(super) struct Held {
    end: bool,
    operation: bool,
}

impl Held {
    pub(super) fn of(objects: &Objects<'_>, feature: &Feature) -> Self {
        let record = feature.native_ref.as_deref().unwrap_or_default();
        let spec = objects.end_specs.get(record);
        Self {
            end: spec.is_some_and(|spec| spec.termination.is_some()),
            operation: objects.operations.contains_key(record),
        }
    }
}

/// `base` with the alternatives that `own` chooses. A place that both have
/// keeps the dimensions and the picks of `base`, and an alternative that
/// needs another pick is not taken.
pub(super) fn restate(
    base: &FeatureDefinition,
    own: &FeatureDefinition,
    held: Held,
) -> FeatureDefinition {
    let mut restated = base.clone();
    match (&mut restated.operation, &own.operation) {
        (FeatureOperation::Extrude(base), FeatureOperation::Extrude(own)) => {
            if let (true, Some(base), Some(own)) = (held.end, &mut base.span, &own.span) {
                span(base, own);
            }
            if held.operation {
                operation(&mut base.output, &own.output);
            }
        }
        (FeatureOperation::Revolve(base), FeatureOperation::Revolve(own)) if held.operation => {
            operation(&mut base.output, &own.output);
        }
        _ => {}
    }
    restated
}

fn span<Q: Clone>(base: &mut Span<Q>, own: &Span<Q>) {
    match (&mut *base, own) {
        (
            Span::Between { start, end },
            Span::Between {
                start: own_start,
                end: own_end,
            },
        ) => {
            limit(start, own_start);
            limit(end, own_end);
        }
        (
            Span::Between { start, end },
            Span::Symmetric {
                amount: Some(_), ..
            },
        ) if known(start) && known(end) => base.clone_from(own),
        (
            Span::Symmetric {
                amount: Some(_), ..
            },
            Span::Between { start, end },
        ) if plain(start) && plain(end) => base.clone_from(own),
        _ => {}
    }
}

fn limit<Q: Clone>(base: &mut Limit<Q>, own: &Limit<Q>) {
    if discriminant(base) != discriminant(own) && known(base) && plain(own) {
        base.clone_from(own);
    }
}

/// Whether the decoder reads which alternative `limit` is.
fn known<Q>(limit: &Limit<Q>) -> bool {
    !matches!(limit, Limit::Unread | Limit::Native(_))
}

/// Whether `limit` picks nothing.
fn plain<Q>(limit: &Limit<Q>) -> bool {
    matches!(
        limit,
        Limit::AtOrigin | Limit::Amount(_) | Limit::ThroughAll
    )
}

fn operation(base: &mut SolidOutput, own: &SolidOutput) {
    match (&mut base.boolean, &own.boolean) {
        (Some(Boolean::Apply { op, .. }), Some(Boolean::Apply { op: own, .. })) => {
            op.clone_from(own);
        }
        (base @ Some(Boolean::Apply { .. }), Some(Boolean::NewBody)) => {
            *base = Some(Boolean::NewBody);
        }
        _ => {}
    }
}

/// Whether `own` chooses the alternatives of `base`, whatever its dimensions
/// and its picks.
pub(super) fn same(base: &FeatureDefinition, own: &FeatureDefinition) -> bool {
    let mut own = own.clone();
    match (&base.operation, &mut own.operation) {
        (FeatureOperation::Extrude(base), FeatureOperation::Extrude(own)) => {
            own.profile.clone_from(&base.profile);
            own.native_options.clone_from(&base.native_options);
            if let (Some(base), Some(own)) = (&base.span, &mut own.span) {
                same_ends(base, own);
            }
            same_bodies(&base.output, &mut own.output);
        }
        (FeatureOperation::Revolve(base), FeatureOperation::Revolve(own)) => {
            own.profile.clone_from(&base.profile);
            own.axis.clone_from(&base.axis);
            if let (Some(base), Some(own)) = (&base.span, &mut own.span) {
                same_ends(base, own);
            }
            same_bodies(&base.output, &mut own.output);
        }
        _ => {}
    }
    own == *base
}

/// Takes the ends of `base` into `own` where they are of the same kinds.
fn same_ends<Q: Clone>(base: &Span<Q>, own: &mut Span<Q>) {
    let alike = match (base, &*own) {
        (
            Span::Between { start, end },
            Span::Between {
                start: own_start,
                end: own_end,
            },
        ) => {
            discriminant(&**start) == discriminant(&**own_start)
                && discriminant(&**end) == discriminant(&**own_end)
        }
        (Span::Symmetric { .. }, Span::Symmetric { .. }) => true,
        _ => false,
    };
    if alike {
        own.clone_from(base);
    }
}

/// Takes the bodies that `base` combines with into `own`.
fn same_bodies(base: &SolidOutput, own: &mut SolidOutput) {
    if let (Some(Boolean::Apply { targets, .. }), Some(Boolean::Apply { targets: own, .. })) =
        (&base.boolean, &mut own.boolean)
    {
        own.clone_from(targets);
    }
}
