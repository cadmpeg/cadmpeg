// SPDX-License-Identifier: Apache-2.0
//! STEP writer presentation-layer tests.

use cadmpeg_ir::examples::unit_cube;

use crate::loss::StepLossCode;
use crate::test_support::exchange::{decode_source, written_step};
use crate::StepSchema;

/// STEP has no layer hierarchy: a sublayer is written as a top-level layer,
/// hidden where a layer above it is hidden, and the writer reports the
/// flattening.
#[test]
fn a_sublayer_of_a_hidden_layer_is_written_hidden() {
    use cadmpeg_ir::ids::LayerId;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let parent = LayerId::mint("test:model:layer#parent").expect("identity grammar");
    ir.model.presentation_layers.push(PresentationLayer {
        id: parent.clone(),
        name: "parent".into(),
        parent: None,
        description: None,
        visible: Some(false),
        items: std::collections::BTreeSet::new(),
        native_ref: None,
    });
    ir.model.presentation_layers.push(PresentationLayer {
        id: LayerId::mint("test:model:layer#child").expect("identity grammar"),
        name: "child".into(),
        parent: Some(parent),
        description: None,
        visible: None,
        items: std::collections::BTreeSet::from([PresentationItem::Body { body }.into()]),
        native_ref: None,
    });

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code == StepLossCode::LayerHierarchyFlattened.kind()));
    let decoded = decode_source(text);
    let child = decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "child")
        .expect("decoded sublayer");
    assert_eq!(child.visible, Some(false));
    assert_eq!(child.parent, None);
}
