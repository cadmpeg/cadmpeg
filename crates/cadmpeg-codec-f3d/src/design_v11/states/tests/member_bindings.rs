// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::dimension::Dimension;

/// A tail that names `history` binds its state in the second history, which
/// the blob `blob` stores.
#[track_caller]
fn assert_member_history_binds(blob: &'static str, history: &str) {
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 5],
        },
        Stored {
            name: blob,
            states: &[3, 5],
        },
    ]);
    let tail = Tail {
        state: Some(5),
        previous: Some(3),
        flags: None,
        history: Some(history),
        linked: &[],
    };
    assert_eq!(bind(&histories, &tail, 5), bound(1, 5, Some(3)));
}

#[test]
fn a_member_scope_binding_selects_its_base_feature_history() {
    assert_member_history_binds("BREP.y", "f3d:member@Breps/BREP.y:asm-history#0");
}

#[test]
fn a_member_history_binding_matches_an_encoded_blob_name() {
    assert_member_history_binds("BREP.y z", "f3d:member@Breps/BREP.y%20z:asm-history#0");
}

#[test]
fn a_current_base_feature_has_an_explicit_after_state_without_copying_geometry() {
    use cadmpeg_ir::design::feature::StoredOrigin;
    for count in [1, 9] {
        let bodies = (1..=count)
            .map(|n| {
                let mut body = body(&n.to_string(), None);
                if count == 1 {
                    body.id = BodyId::mint("f3d:brep/synthetic.smbh/brep:entity#1").unwrap();
                }
                body
            })
            .collect();
        let mut design = design(&["base"], "base", bodies);
        design.ir.design.features[0].definition.operation = FeatureOperation::Stored {
            bodies: Some(
                design
                    .ir
                    .geometry
                    .bodies
                    .iter()
                    .map(|body| body.id.clone())
                    .collect(),
            ),
            tessellations: Vec::new(),
            origin: StoredOrigin::Base {},
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        };
        let losses = project_without_blobs(&mut design, &Tails::new());
        assert!(losses.is_empty());
        let mut out = std::mem::take(&mut design.ir.design.evaluations);
        crate::test_support::with_decode_context(|ctx| {
            super::super::current_base(ctx, &design.ir, &design.scope, &mut out)
        })
        .unwrap();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].of, Evaluated::State(design.scope.at.clone()));
        let content = out[0].content.as_ref().unwrap();
        assert_eq!(content.base, StateBase::Current(design.scope.at.clone()));
        assert_eq!(content.delta, StateDelta::default());
        design.ir.design.evaluations.extend(out);
        let state = design
            .ir
            .resolved_evaluation_state(
                &design.ir.design.evaluations[0].id,
                &cadmpeg_core::decode::ResourceLimits::default(),
            )
            .unwrap();
        assert_eq!(state.records().bodies.len(), count);
        design.ir.design.features[0].suppressed = Some(Dimension::Literal(true));
        let mut suppressed = Vec::new();
        crate::test_support::with_decode_context(|ctx| {
            super::super::current_base(ctx, &design.ir, &design.scope, &mut suppressed)
        })
        .unwrap();
        assert!(suppressed.is_empty());
    }
}

#[test]
fn a_current_constructive_feature_does_not_get_a_base_feature_alias() {
    let design = design(&["extrude"], "extrude", Vec::new());
    let mut out = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::current_base(ctx, &design.ir, &design.scope, &mut out)
    })
    .unwrap();
    assert!(out.is_empty());
}

#[test]
fn a_current_linked_feature_has_an_explicit_after_state() {
    use cadmpeg_ir::design::feature::{Link, StoredOrigin};
    let mut design = design(&["paste"], "paste", vec![body("1", None)]);
    design.ir.design.features[0].definition.operation = FeatureOperation::Stored {
        bodies: Some(vec![design.ir.geometry.bodies[0].id.clone()]),
        tessellations: Vec::new(),
        origin: StoredOrigin::Linked(Box::new(Link {
            source: None,
            document: None,
            transform: None,
            scale: None,
            associative: None,
            state: None,
            native_ref: None,
        })),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    let mut out = Vec::new();
    crate::test_support::with_decode_context(|ctx| {
        super::super::current_base(ctx, &design.ir, &design.scope, &mut out)
    })
    .unwrap();
    let [after] = out.as_slice() else {
        panic!("one state")
    };
    assert_eq!(after.of, Evaluated::State(design.scope.at.clone()));
    let content = after.content.as_ref().unwrap();
    assert_eq!(content.base, StateBase::Current(design.scope.at.clone()));
    assert_eq!(content.delta, StateDelta::default());
}

/// A member scope reads the histories of the member's own document, not of
/// the document whose xref table holds the member's `File` definition.
#[test]
fn a_member_scope_reads_the_histories_of_its_own_document() {
    assert_eq!(
        crate::design_v11::states::history_prefix("f3d:model:component#root"),
        ""
    );
    assert_eq!(
        crate::design_v11::states::history_prefix("f3d:xref:product-definition#part.f3d"),
        "part.f3d@"
    );
    assert_eq!(
        crate::design_v11::states::history_prefix(
            "f3d:outer.f3d@xref:product-definition#inner.f3d"
        ),
        "inner.f3d@"
    );
    assert_eq!(
        crate::design_v11::states::history_prefix("f3d:outer.f3d@model:component#part"),
        "outer.f3d@"
    );
}
