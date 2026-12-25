// SPDX-License-Identifier: Apache-2.0
use crate::geometry::revision_forms::RevisionCompoundLoftTail;
use crate::ids::CurveId;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde::{Deserialize, Serialize};

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct TailWire {
    tail: RevisionCompoundLoftTail<CurveId>,
}

#[test]
fn the_revision_compound_loft_tail_names_its_form() {
    let id = CurveId::mint("test:model:curve#tail").expect("valid identity");
    for (tail, expected) in [
        (
            RevisionCompoundLoftTail::Unbounded {},
            json!({"tail": {"kind": "unbounded"}}),
        ),
        (
            RevisionCompoundLoftTail::LowerBound { lower: 2.0 },
            json!({"tail": {"kind": "lower_bound", "lower": 2.0}}),
        ),
        (
            RevisionCompoundLoftTail::UpperBound { upper: 3.0 },
            json!({"tail": {"kind": "upper_bound", "upper": 3.0}}),
        ),
        (
            RevisionCompoundLoftTail::Curve {
                interval: [2.0, 3.0],
                curve: id.clone(),
            },
            json!({"tail": {"kind": "curve", "interval": [2.0, 3.0], "curve": id}}),
        ),
    ] {
        let value = TailWire { tail };
        let wire = json::to_value(&value).unwrap();
        assert_eq!(wire, expected);
        assert_eq!(json::from_value::<TailWire>(wire).unwrap(), value);
    }
}

#[test]
fn a_detached_bound_and_curve_have_no_encoding_in_the_loft_tail() {
    for tail in [
        json!({"kind": "unbounded", "curve": "test:model:curve#tail"}),
        json!({"kind": "lower_bound", "lower": 2.0, "curve": "test:model:curve#tail"}),
        json!({"kind": "curve", "interval": [2.0, 3.0]}),
        json!({"kind": "curve", "curve": "test:model:curve#tail"}),
    ] {
        assert!(
            json::from_value::<TailWire>(json!({"tail": tail.clone()})).is_err(),
            "{tail}"
        );
    }

    let bogus = json!({"tail": {"kind": "unbounded", "zz_bogus": 1}});
    let error = json::from_value::<TailWire>(bogus).unwrap_err().to_string();
    assert!(error.contains("zz_bogus"), "{error}");
}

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
