// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_ir::design::dimension::Dimension;

#[test]
fn a_member_scope_binding_selects_its_base_feature_history() {
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 5],
        },
        Stored {
            name: "BREP.y",
            states: &[3, 5],
        },
    ]);
    let tail = Tail {
        state: Some(5),
        previous: Some(3),
        flags: None,
        history: Some("f3d:member@Breps/BREP.y:asm-history#0"),
    };
    assert_eq!(bind(&histories, &tail, 5), bound(1, 5, Some(3)));
}

#[test]
fn a_member_history_binding_matches_an_encoded_blob_name() {
    let histories = histories(&[
        Stored {
            name: "BREP.x",
            states: &[1, 5],
        },
        Stored {
            name: "BREP.y z",
            states: &[3, 5],
        },
    ]);
    let tail = Tail {
        state: Some(5),
        previous: Some(3),
        flags: None,
        history: Some("f3d:member@Breps/BREP.y%20z:asm-history#0"),
    };
    assert_eq!(bind(&histories, &tail, 5), bound(1, 5, Some(3)));
}

#[test]
fn a_current_base_feature_has_an_explicit_after_state_without_copying_geometry() {
    use crate::design_v11::derived_context::{derived_origin, LinkSource};
    use cadmpeg_ir::design::feature::StoredOrigin;
    for (count, linked) in [(1, false), (9, false), (1, true)] {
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
        let origin = if linked {
            derived_origin(
                LinkSource::Document(design.scope.definition.clone()),
                None,
                None,
            )
        } else {
            StoredOrigin::Base {}
        };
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
            origin,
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
