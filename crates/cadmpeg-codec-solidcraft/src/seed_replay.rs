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

/// The replay class of one seed feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeedReplay {
    /// The seed tool is rigid and is transformed onto each copy.
    Rigid,
    /// The seed is a hole, re-drilled on the model from before the pattern.
    Hole,
    /// The replay does not match either explicit method.
    Other,
}

/// The replay class of a decoded operation.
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

/// The method a pattern of `replays` carries. Mixed and model-dependent seeds
/// carry none, so the writer keeps its previous acceptance of an unstated method.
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

/// Whether `method` is the replay of every seed. An unstated method stays
/// accepted. A stated method that disagrees is refused, never cleared.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_method_is_identical_for_rigid_seeds_and_adjust_for_holes() {
        assert_eq!(decoded_method(&[]), None);
        assert_eq!(
            decoded_method(&[SeedReplay::Rigid, SeedReplay::Rigid]),
            Some(PatternMethod::Identical)
        );
        assert_eq!(
            decoded_method(&[SeedReplay::Hole]),
            Some(PatternMethod::Adjust {
                against: Some(AdjustAgainst::ModelBefore),
            })
        );
        assert_eq!(decoded_method(&[SeedReplay::Rigid, SeedReplay::Hole]), None);
        assert_eq!(decoded_method(&[SeedReplay::Other]), None);
    }

    #[test]
    fn a_stated_method_that_disagrees_is_refused() {
        let rigid = [SeedReplay::Rigid];
        let hole = [SeedReplay::Hole];
        let model_before = PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelBefore),
        };
        let model_so_far = PatternMethod::Adjust {
            against: Some(AdjustAgainst::ModelSoFar),
        };
        let unstated_against = PatternMethod::Adjust { against: None };
        assert!(admits_method(None, &rigid));
        assert!(admits_method(Some(&PatternMethod::Identical), &rigid));
        assert!(!admits_method(Some(&PatternMethod::Identical), &hole));
        assert!(admits_method(Some(&model_before), &hole));
        assert!(!admits_method(Some(&model_before), &rigid));
        assert!(!admits_method(Some(&model_so_far), &hole));
        assert!(!admits_method(Some(&unstated_against), &hole));
        assert!(!admits_method(Some(&PatternMethod::Identical), &[]));
    }
}
