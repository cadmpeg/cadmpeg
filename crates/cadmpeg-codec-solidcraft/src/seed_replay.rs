// SPDX-License-Identifier: Apache-2.0
//! How `SolidCraft` replays a feature pattern, and which neutral method says so.
//!
//! A non-hole seed whose tool is built once and transformed is `identical`.
//! A hole is drilled again at each copy against the model from before the
//! pattern. A seed whose tool length depends on the model, and a pattern
//! whose copies would see one another, has no matching method.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{AdjustAgainst, PatternMethod};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::ExtrudeOrigin;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeedReplay {
    /// The seed tool is rigid and is transformed onto each copy.
    Rigid,
    /// The seed is a hole, re-drilled on the model from before the pattern.
    Hole,
    /// The replay does not match either explicit method.
    Other,
}

pub(crate) fn seed_replay(operation: &FeatureOperation) -> SeedReplay {
    match operation {
        FeatureOperation::Hole(_) => SeedReplay::Hole,
        FeatureOperation::Extrude(extrude)
            if rigid_origin(extrude.origin.as_ref()) && rigid_span(extrude.span.as_ref()) =>
        {
            SeedReplay::Rigid
        }
        FeatureOperation::Revolve(revolve) if rigid_span(revolve.span.as_ref()) => {
            SeedReplay::Rigid
        }
        FeatureOperation::Primitive(_) => SeedReplay::Rigid,
        _ => SeedReplay::Other,
    }
}

pub(crate) fn decoded_method(replays: &[SeedReplay]) -> Option<PatternMethod> {
    if replays.is_empty() {
        return None;
    }
    if replays.iter().all(|replay| *replay == SeedReplay::Hole) {
        Some(PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelBefore),
        })
    } else if replays.iter().all(|replay| *replay == SeedReplay::Rigid) {
        Some(PatternMethod::Identical)
    } else {
        None
    }
}

pub(crate) fn admits_method(method: Option<&PatternMethod>, replays: &[SeedReplay]) -> bool {
    if replays.is_empty() {
        return false;
    }
    match method {
        None => true,
        Some(PatternMethod::Identical) => replays.iter().all(|replay| *replay == SeedReplay::Rigid),
        Some(PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelBefore),
        }) => replays.iter().all(|replay| *replay == SeedReplay::Hole),
        Some(
            PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelSoFar) | None,
            }
            | PatternMethod::Native(_),
        ) => false,
    }
}

fn rigid_origin(origin: Option<&ExtrudeOrigin>) -> bool {
    matches!(
        origin,
        None | Some(ExtrudeOrigin::ProfilePlane | ExtrudeOrigin::Offset(_))
    )
}

fn rigid_limit<Q>(limit: &Limit<Q>) -> bool {
    matches!(limit, Limit::AtOrigin | Limit::Amount(_))
}

fn rigid_span<Q>(span: Option<&Span<Q>>) -> bool {
    match span {
        Some(Span::Symmetric {
            amount: Some(_), ..
        }) => true,
        Some(Span::Between { start, end }) => rigid_limit(start) && rigid_limit(end),
        _ => false,
    }
}
