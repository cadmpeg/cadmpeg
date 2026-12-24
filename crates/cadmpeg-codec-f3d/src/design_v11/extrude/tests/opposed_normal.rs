// SPDX-License-Identifier: Apache-2.0
//! Stored profile normals that point against the sketch.

use cadmpeg_ir::ids::ProductDefinitionId;

use super::*;
use crate::design_v11::body::tests::scope_at;
use crate::records::feature::extrude::opposed_normal::{
    DesignExtrudeCapSide, DesignExtrudeOpposedNormal,
};
use crate::records::feature::owner::DesignScopeOwner;

const BY_CAPS: F3dLossCode = F3dLossCode::FeatureExtrudeDirectionByCapsAssumed;
const OPPOSED: F3dLossCode = F3dLossCode::FeatureExtrudeOpposedNormalAssumed;

fn opposed(mut document: Document, caps: Option<DesignExtrudeCapSide>) -> Document {
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_opposed_normal = Some(DesignExtrudeOpposedNormal {
        normal: Vector3::new(0.0, 0.0, -1.0),
        normal_offset: 18,
        caps,
    });
    document
}

fn by(value: f64) -> Document {
    length(document(DISTANCE), "AlongDistance", value)
}

#[test]
fn caps_against_the_sketch_turn_the_direction_and_keep_the_distance() {
    for (value, turned, amount) in [(8.0, true, parameter(0)), (-8.0, false, negated(0))] {
        let stated = opposed(by(value), Some(DesignExtrudeCapSide::AgainstSketch)).stated();
        assert_eq!(reversed(&stated), Some(turned));
        assert_eq!(limits(&stated), (&Limit::AtOrigin, &Limit::Amount(amount)));
        assert!(stated.noted(BY_CAPS) && !stated.noted(OPPOSED));
    }
}

#[test]
fn caps_with_the_sketch_confirm_the_direction() {
    let stated = opposed(by(8.0), Some(DesignExtrudeCapSide::WithSketch)).stated();
    assert_eq!(reversed(&stated), Some(false));
    assert!(!stated.noted(BY_CAPS) && !stated.noted(OPPOSED));
}

#[test]
fn an_undecided_side_keeps_the_sketch_normal_and_is_charged() {
    let stated = opposed(by(8.0), None).stated();
    assert_eq!(reversed(&stated), Some(false));
    assert!(stated.noted(OPPOSED) && !stated.noted(BY_CAPS));
    let through_all = opposed(document(to(DesignExtrudeExtent::OneSidedThroughAll)), None);
    assert!(through_all.stated().noted(OPPOSED));
    for extent in [
        DesignExtrudeExtent::SymmetricThroughAll,
        DesignExtrudeExtent::TwoSidedThroughAll,
    ] {
        assert!(!opposed(document(to(extent)), None).stated().noted(OPPOSED));
    }
}

#[test]
fn an_offset_start_keeps_its_place_when_the_caps_turn_the_direction() {
    let form = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..DISTANCE
    };
    let document = length(
        length(document(form), "AlongDistance", 8.0),
        "ProfileOffset",
        3.0,
    );
    let stated = opposed(document, Some(DesignExtrudeCapSide::AgainstSketch)).stated();
    assert_eq!(reversed(&stated), Some(true));
    assert_eq!(
        extrude(&stated).origin,
        Some(ExtrudeOrigin::Offset(negated(1)))
    );
}

#[test]
fn a_sketch_of_another_component_says_nothing_about_the_stored_normal() {
    let document = over_face(DISTANCE, UP, false);
    let mut document = opposed(
        length(document, "AlongDistance", 8.0),
        Some(DesignExtrudeCapSide::AgainstSketch),
    );
    assert!(document.stated().noted(BY_CAPS));
    let mut sketch = scope_at(DesignScopePayload::Sketch(None), 50);
    let owner = ProductDefinitionId::mint("f3d:model:component#other").unwrap();
    sketch.product_owner = Some(DesignScopeOwner::Component(owner));
    document.records.design_parameter_scopes.push(sketch);
    document.records.design_sketch_placements[0].scope_record_index = Some(50);
    let stated = document.stated();
    assert_eq!(reversed(&stated), Some(false));
    assert!(!stated.noted(BY_CAPS) && !stated.noted(OPPOSED));
}
