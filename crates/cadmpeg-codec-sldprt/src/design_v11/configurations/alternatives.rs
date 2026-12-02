// SPDX-License-Identifier: Apache-2.0
//! The alternatives that the lane of a configuration chooses for an extrude
//! or a revolve: the kind of each end, and the operation.

use std::mem::discriminant;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{Boolean, SolidOutput};
use cadmpeg_ir::scalar::Length;

use super::super::read::objects::Objects;

/// Which alternatives of a feature the base holds from a record.
#[derive(Clone, Copy)]
pub(super) struct Held {
    end: bool,
    operation: bool,
}

impl Held {
    pub(super) fn of(objects: &Objects<'_>, feature: &Feature) -> Self {
        let record = feature
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .unwrap_or_default();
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
            let before = base.span.clone();
            if let (true, Some(base), Some(own)) = (held.end, &mut base.span, &own.span) {
                span(base, own);
            }
            if base.span != before {
                base.native_options.clone_from(&own.native_options);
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

/// Whether `own` chooses the alternatives of `base`, whatever its parameters
/// and its picks. A dimension of a lane alone is one of its alternatives, and
/// so is the sense of a revolve whose turn is `partial`.
pub(super) fn same(
    base: &FeatureDefinition,
    own: &FeatureDefinition,
    partial: impl Fn() -> bool,
) -> bool {
    let mut own = own.clone();
    match (&base.operation, &mut own.operation) {
        (FeatureOperation::Extrude(base), FeatureOperation::Extrude(own)) => {
            own.profile.clone_from(&base.profile);
            own.native_options.clone_from(&base.native_options);
            if own.span.as_ref().is_some_and(two_sided) {
                own.direction.clone_from(&base.direction);
            }
            if let (Some(base), Some(own)) = (&base.span, &mut own.span) {
                same_ends(base, own);
            }
            same_bodies(&base.output, &mut own.output);
        }
        (FeatureOperation::Revolve(base), FeatureOperation::Revolve(own)) => {
            own.profile.clone_from(&base.profile);
            if !(opposed(base, own) && partial()) {
                own.axis.clone_from(&base.axis);
            }
            if let (Some(base), Some(own)) = (&base.span, &mut own.span) {
                same_ends(base, own);
            }
            same_bodies(&base.output, &mut own.output);
        }
        _ => {}
    }
    own == *base
}

/// Whether an extrude over `span` is the same in both directions.
fn two_sided(span: &Span<Length>) -> bool {
    match span {
        Span::Between { start, end } => {
            matches!((&**start, &**end), (Limit::ThroughAll, Limit::ThroughAll))
        }
        Span::Symmetric { .. } => true,
    }
}

/// Whether the axes of two revolves have opposed directions.
fn opposed(base: &Revolve, own: &Revolve) -> bool {
    let direction = |revolve: &Revolve| {
        let axis = revolve.axis.as_ref()?.resolved.as_ref()?;
        Some(*axis.direction.as_raw())
    };
    match (direction(base), direction(own)) {
        (Some(base), Some(own)) => base.dot(own) < 0.0,
        _ => false,
    }
}

/// Takes the ends of `base` into `own` where they are of the same kinds and
/// hold no value of a lane alone that differs.
fn same_ends<Q: Clone + PartialEq>(base: &Span<Q>, own: &mut Span<Q>) {
    let alike = match (base, &*own) {
        (
            Span::Between { start, end },
            Span::Between {
                start: own_start,
                end: own_end,
            },
        ) => same_end(start, own_start) && same_end(end, own_end),
        (Span::Symmetric { amount, .. }, Span::Symmetric { amount: own, .. }) => {
            match (amount, own) {
                (Some(base), Some(own)) => same_amount(base, own),
                _ => true,
            }
        }
        _ => false,
    };
    if alike {
        own.clone_from(base);
    }
}

fn same_end<Q: PartialEq>(base: &Limit<Q>, own: &Limit<Q>) -> bool {
    match (base, own) {
        (Limit::Amount(base), Limit::Amount(own)) => same_amount(base, own),
        _ => discriminant(base) == discriminant(own),
    }
}

/// Whether two dimensions at one place are one, or have a parameter that can
/// hold the difference.
fn same_amount<Q: PartialEq>(base: &Dimension<Q>, own: &Dimension<Q>) -> bool {
    match (base, own) {
        (Dimension::Literal(base), Dimension::Literal(own)) => base == own,
        _ => true,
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
