// SPDX-License-Identifier: Apache-2.0
//! Stored profile normals that point against the sketch.

use cadmpeg_ir::ids::ProductDefinitionId;

use super::*;
use crate::design_v11::body::tests::scope_at;
use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::{
    DesignExtrudeCapSide, DesignExtrudeOpposedNormal,
};
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::recipes::DesignComponentNamingSpace;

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
    for extent in [
        DesignExtrudeExtent::OneSidedThroughAll,
        DesignExtrudeExtent::TwoSidedThroughAllDistance,
    ] {
        assert!(opposed(document(to(extent)), None).stated().noted(OPPOSED));
    }
    for extent in [
        DesignExtrudeExtent::SymmetricThroughAll,
        DesignExtrudeExtent::TwoSidedThroughAll,
        DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
        DesignExtrudeExtent::TwoSidedToTargetsOptionTwo,
        DesignExtrudeExtent::TwoSidedToFaces,
    ] {
        assert!(!opposed(document(to(extent)), None).stated().noted(OPPOSED));
    }
}

#[test]
fn the_walls_of_a_through_all_cut_state_its_direction() {
    use DesignExtrudeCapSide::{AgainstSketch, WithSketch};

    let form = Form {
        operation: DesignExtrudeOperation::Cut,
        ..to(DesignExtrudeExtent::OneSidedThroughAll)
    };
    for (side, turned) in [(AgainstSketch, true), (WithSketch, false)] {
        let stated = opposed(document(form), Some(side)).stated();
        assert_eq!(reversed(&stated), Some(turned));
        assert_eq!(limits(&stated), (&Limit::AtOrigin, &Limit::ThroughAll));
        assert_eq!(stated.noted(BY_CAPS), turned);
        assert!(!stated.noted(OPPOSED));
    }
    let undecided = opposed(document(form), None).stated();
    assert_eq!(reversed(&undecided), Some(false));
    assert!(undecided.noted(OPPOSED) && !undecided.noted(BY_CAPS));
    let mut losses = undecided.losses.iter();
    assert!(losses.all(|loss| !loss.message.contains("is opposite")));
    let [a, b] = ["a", "b"].map(|name| Some(component(name)));
    let elsewhere = owned_by(over_face(form, UP, false), a, b).stated();
    assert_eq!(reversed(&elsewhere), Some(false));
    assert!(elsewhere.noted(OPPOSED) && !elsewhere.noted(BY_CAPS));
}

#[test]
fn a_target_plane_states_the_direction_against_an_opposed_normal() {
    let form = to(DesignExtrudeExtent::OneSidedToFace);
    let ahead = over_face(form, UP, false).groups([end(1, 120, 121)]);
    let stated = opposed(ahead, None).stated();
    let target = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;
    assert_eq!(reversed(&stated), Some(false));
    assert!(!stated.noted(OPPOSED) && !stated.noted(target));
    let stated = opposed(document(form), None).stated();
    assert!(!stated.noted(OPPOSED) && stated.noted(target));
}

#[test]
fn an_offset_start_before_a_target_is_charged() {
    for (start, offset, charged) in [
        (DesignExtrudeStart::OffsetProfilePlane, 3.0, true),
        (DesignExtrudeStart::OffsetProfilePlane, 0.0, false),
        (DesignExtrudeStart::ProfilePlane, 0.0, false),
        (DesignExtrudeStart::FromFace, 3.0, true),
    ] {
        let form = Form {
            start,
            ..to(DesignExtrudeExtent::OneSidedToFace)
        };
        let document = over_face(form, UP, false).groups([end(1, 120, 121)]);
        let document = match start {
            DesignExtrudeStart::ProfilePlane => document,
            _ => length(document, "ProfileOffset", offset),
        };
        let stated = opposed(document, None).stated();
        assert_eq!(reversed(&stated), Some(false), "{start:?} {offset}");
        assert_eq!(stated.noted(OPPOSED), charged, "{start:?} {offset}");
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

fn owned(extrude: Option<DesignScopeOwner>, sketch: Option<DesignScopeOwner>) -> Document {
    let document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    owned_by(document, extrude, sketch)
}

fn owned_by(
    document: Document,
    extrude: Option<DesignScopeOwner>,
    sketch: Option<DesignScopeOwner>,
) -> Document {
    let mut document = opposed(document, Some(DesignExtrudeCapSide::AgainstSketch));
    let mut scope = scope_at(DesignScopePayload::Sketch(None), 50);
    scope.product_owner = sketch;
    document.records.design_parameter_scopes[0].product_owner = extrude;
    document.records.design_parameter_scopes.push(scope);
    document.records.design_sketch_placements[0].scope_record_index = Some(50);
    document
}

fn component(name: &str) -> DesignScopeOwner {
    let id = ProductDefinitionId::mint(format!("f3d:model:component#{name}")).unwrap();
    DesignScopeOwner::Component(id)
}

#[test]
fn caps_turn_the_direction_only_in_the_known_component_of_the_sketch() {
    let turned = |document: Document| {
        let stated = document.stated();
        let turned = reversed(&stated) == Some(true);
        assert_eq!(stated.noted(BY_CAPS), turned);
        assert_eq!(stated.noted(OPPOSED), !turned);
        turned
    };
    assert!(turned(owned(Some(component("a")), Some(component("a")))));
    assert!(!turned(owned(Some(component("a")), Some(component("b")))));
    for owner in [None, Some(component("a"))] {
        assert!(turned(owned(owner.clone(), None)));
        let mut several = owned(owner.clone(), None);
        several.records.design_component_naming_spaces = [4, 9].map(naming_space).to_vec();
        assert!(!turned(several));

        let mut registered = owned(owner, None);
        registered.records.design_component_naming_spaces = vec![naming_space(4)];
        registered.records.design_types = vec![
            cadmpeg_f3d_native::records::entity_header::SegmentType::try_new(
                "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
                crate::design::test_support::design_type(
                    "11111111-2222-3333-4444-555555555555",
                    Some("21F379C8-CAFD-4985-B461-767673A4C502"),
                    0,
                    "Component",
                    vec![9],
                ),
            )
            .unwrap(),
        ];
        assert!(!turned(registered));
    }
}

fn naming_space(component: u64) -> DesignComponentNamingSpace {
    DesignComponentNamingSpace {
        id: format!("{STREAM}:design-component-naming-space#{component}"),
        byte_offset: 0,
        component_record_index: component,
        context_uuid: format!("aaaaaaaa-bbbb-4ccc-8ddd-00000000000{component}")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: None,
    }
}
