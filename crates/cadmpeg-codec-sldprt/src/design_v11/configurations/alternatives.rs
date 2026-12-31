// SPDX-License-Identifier: Apache-2.0
//! The alternatives that the lane of a configuration chooses for an extrude
//! or a revolve: the kind of each end, and the operation.

use std::mem::discriminant;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::Pattern;
use cadmpeg_ir::design::ops::shared::{Limit, PatternLayout, Span};
use cadmpeg_ir::design::ops::swept::Revolve;
use cadmpeg_ir::design::options::{Boolean, NativeOptions, SolidOutput};
use cadmpeg_ir::scalar::Length;

use super::super::read::objects::Objects;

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
        (FeatureOperation::Pattern(base), FeatureOperation::Pattern(own))
            if is_native_sldprt_pattern(base)
                && is_native_sldprt_pattern(own)
                && has_table_pattern_options(own) =>
        {
            restate_table_pattern(base, own);
        }
        _ => {}
    }
    restated
}

pub(super) fn can_restate_table_pattern(base: &FeatureDefinition, own: &FeatureDefinition) -> bool {
    matches!(
        (&base.operation, &own.operation),
        (FeatureOperation::Pattern(base), FeatureOperation::Pattern(own))
            if is_native_sldprt_pattern(base)
                && is_native_sldprt_pattern(own)
                && has_table_pattern_options(own)
    )
}

fn is_table_pattern_option(name: &CodecName) -> bool {
    name.as_str().starts_with("sldprt:table_pattern_")
}

fn is_native_sldprt_pattern(pattern: &Pattern) -> bool {
    matches!(
        &pattern.layout,
        PatternLayout::Native(kind) if kind.as_str() == "sldprt:pattern"
    )
}

fn has_table_pattern_options(pattern: &Pattern) -> bool {
    pattern.native_options.keys().any(is_table_pattern_option)
}

fn restate_table_pattern(base: &mut Pattern, own: &Pattern) {
    restate_table_pattern_options(&mut base.native_options, &own.native_options);
    base.instances.clone_from(&own.instances);
}

fn restate_table_pattern_options(base: &mut NativeOptions, own: &NativeOptions) {
    base.retain(|name, _| !is_table_pattern_option(name));
    for (name, value) in own {
        if is_table_pattern_option(name) {
            base.insert(name.clone(), value.clone());
        }
    }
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

fn known<Q>(limit: &Limit<Q>) -> bool {
    !matches!(limit, Limit::Unread | Limit::Native(_))
}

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

pub(super) fn same(
    base: &FeatureDefinition,
    own: &FeatureDefinition,
    partial: impl Fn() -> bool,
) -> bool {
    let mut own = own.clone();
    match (&base.operation, &mut own.operation) {
        (FeatureOperation::Extrude(base), FeatureOperation::Extrude(own)) => {
            own.native_options.clone_from(&base.native_options);
            if own.span.as_ref().is_some_and(two_sided) {
                own.direction.clone_from(&base.direction);
            }
            if let (Some(base), Some(own)) = (&base.span, &mut own.span) {
                same_ends(base, own);
            }
        }
        (FeatureOperation::Revolve(base), FeatureOperation::Revolve(own)) => {
            if !(opposed(base, own) && partial()) {
                own.axis.clone_from(&base.axis);
            }
            if let (Some(base), Some(own)) = (&base.span, &mut own.span) {
                same_ends(base, own);
            }
        }
        _ => {}
    }
    own == *base
}

fn two_sided(span: &Span<Length>) -> bool {
    match span {
        Span::Between { start, end } => {
            matches!((&**start, &**end), (Limit::ThroughAll, Limit::ThroughAll))
        }
        Span::Symmetric { .. } => true,
    }
}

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

fn same_amount<Q: PartialEq>(base: &Dimension<Q>, own: &Dimension<Q>) -> bool {
    match (base, own) {
        (Dimension::Literal(base), Dimension::Literal(own)) => base == own,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::same;
    use cadmpeg_ir::design::feature::FeatureDefinition;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::swept::Extrude;
    use cadmpeg_ir::design::options::{Boolean, BooleanOp, SolidOutput, Targets};
    use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, Picks};

    #[test]
    fn same_detects_profile_and_target_body_differences() {
        let unread = OrderedSelection::new(Anchor::Input, Picks::Unread);
        let picked = OrderedSelection::new(
            Anchor::Input,
            Picks::Named(
                cadmpeg_ir::design::selection::Members::new(vec![Picked::new(
                    PickTarget::SketchEntity(
                        cadmpeg_ir::design::ids::SketchEntityId::mint("sldprt:test:entity#1")
                            .unwrap(),
                    ),
                )])
                .unwrap(),
            ),
        );
        let make = |profile: OrderedSelection, target: Targets| {
            let output = SolidOutput {
                boolean: Some(Boolean::Apply {
                    op: BooleanOp::Cut,
                    targets: Some(target),
                }),
                ..SolidOutput::new()
            };
            FeatureDefinition::new(FeatureOperation::Extrude(Box::new(Extrude::new(
                profile, output,
            ))))
        };
        let base = make(unread.clone(), Targets::unread(Anchor::Input));
        let other_profile = make(picked, Targets::unread(Anchor::Input));
        let other_target = make(
            unread,
            Targets::Selected(cadmpeg_ir::design::selection::SetSelection::new(
                Anchor::Input,
                Picks::Named(
                    cadmpeg_ir::design::selection::Members::new(vec![Picked::new(
                        PickTarget::Native { within: None },
                    )])
                    .unwrap(),
                ),
            )),
        );
        assert!(!same(&base, &other_profile, || false));
        assert!(!same(&base, &other_target, || false));
    }
}
