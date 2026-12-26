// SPDX-License-Identifier: Apache-2.0
use crate::geometry::revision_forms::RevisionCompoundLoftTail;
use crate::ids::CurveId;
use cadmpeg_core::serde_erase::json;

#[test]
fn an_admitted_loft_tail_holds_finite_bounds() {
    use crate::scalar::FiniteReal;

    let id = CurveId::mint("test:model:curve#tail").expect("valid identity");
    let raw = RevisionCompoundLoftTail::Curve {
        interval: [2.0, 3.0],
        curve: id.clone(),
    };
    let admitted = raw.clone().admit().expect("finite bounds");
    assert_eq!(
        admitted.interval(),
        [FiniteReal::new(2.0), FiniteReal::new(3.0)]
    );
    assert_eq!(admitted.curve(), Some(&id));
    assert_eq!(
        json::to_value(&admitted).unwrap(),
        json::to_value(&raw).unwrap()
    );
    for tail in [
        RevisionCompoundLoftTail::LowerBound { lower: f64::NAN },
        RevisionCompoundLoftTail::UpperBound {
            upper: f64::INFINITY,
        },
        RevisionCompoundLoftTail::Curve {
            interval: [2.0, f64::NEG_INFINITY],
            curve: id.clone(),
        },
    ] {
        assert!(tail.admit().is_none());
    }
    assert_eq!(
        RevisionCompoundLoftTail::<CurveId>::Unbounded {}
            .admit()
            .expect("no bound to admit")
            .interval(),
        [None, None]
    );
}
