// SPDX-License-Identifier: Apache-2.0
//! Bodies whose container names an owner record of an owner roster.

use super::EditableDecodeResult;
use crate::loss::F3dLossCode;
use crate::test_support::body_map_fixture::f3d_with_breps_and_design;
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::roster_design::{
    second_container, RosterDesign, COMPONENT, COMPONENT_CONTEXT, LISTED, NAMES_OWNER,
    OTHER_COMPONENT, OTHER_CONTAINER, UNLISTED,
};
use crate::test_support::sketch_region_fixture::{triangle_bodies_smbh, TriangleBody, MODEL_BODY};
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;

const BLOB: &str = "BREP.snapshot.smbh";

fn decode(design: &RosterDesign, keys: &[i64]) -> EditableDecodeResult {
    let bodies = keys
        .iter()
        .map(|key| TriangleBody {
            key: *key,
            ..MODEL_BODY
        })
        .collect::<Vec<_>>();
    let (bulk, meta) = design.streams(BLOB);
    let smbh = triangle_bodies_smbh(&bodies);
    super::decode(f3d_with_breps_and_design(&[(BLOB, &smbh)], &bulk, &meta))
}

fn listed(result: &EditableDecodeResult) -> DesignBodyBinding {
    f3d_native(result.ir())
        .design_body_bindings
        .iter()
        .find(|binding| binding.entity_suffix == u64::from(LISTED))
        .unwrap()
        .clone()
}

fn component(binding: &DesignBodyBinding) -> Option<u64> {
    binding
        .component_owner
        .as_ref()
        .and_then(|owner| owner.component_for(binding.entity_suffix))
}

fn charges(result: &EditableDecodeResult, code: F3dLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.kind())
}

fn assert_valid_bindings(result: &EditableDecodeResult) {
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).expect("validate the native namespace")
    })
    .into_iter()
    .map(|finding| finding.message)
    .filter(|message| message.contains("body binding"))
    .collect::<Vec<_>>();
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn a_decoded_roster_owner_is_valid_and_keeps_every_body() {
    let result = decode(&RosterDesign::default(), &[0, 1]);
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    let binding = listed(&result);
    assert!(binding.body.is_some());
    assert_eq!(component(&binding), Some(u64::from(COMPONENT)));
    assert!(binding.state.component_owner.unwrap().roster.is_some());
    assert_valid_bindings(&result);
}

#[test]
fn a_removed_body_beside_a_roster_owner_is_no_current_body() {
    let result = decode(
        &RosterDesign {
            removes_unlisted: true,
            ..Default::default()
        },
        &[0, 1],
    );
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let binding = listed(&result);
    assert_eq!(
        binding.body.as_ref(),
        Some(&result.ir().geometry.bodies[0].id)
    );
    assert_eq!(component(&binding), Some(u64::from(COMPONENT)));
    assert_valid_bindings(&result);
}

#[test]
fn a_body_of_two_pairs_takes_a_roster_owner_only_where_both_give_that_component() {
    for (other, owner) in [
        (None, None),
        (Some(OTHER_COMPONENT), None),
        (Some(COMPONENT), Some(u64::from(COMPONENT))),
    ] {
        let mut containers = vec![NAMES_OWNER];
        containers.extend(other.map(|owner| second_container(OTHER_CONTAINER, UNLISTED, owner)));
        let design = RosterDesign {
            containers,
            selectors: [0, 0],
            ..Default::default()
        };
        let result = decode(&design, &[0]);
        let bindings = f3d_native(result.ir()).design_body_bindings.clone();
        assert_eq!(bindings.len(), 2);
        assert!(bindings[0].body.is_some());
        assert_eq!(bindings[0].body, bindings[1].body);
        let binding = listed(&result);
        assert_eq!(component(&binding), owner, "{other:?}");
        assert_eq!(binding.component_owner_unresolved, owner.is_none());
        assert_valid_bindings(&result);
    }
}

#[test]
fn a_decoded_roster_owner_is_assumed_only_where_its_product_definition_holds_the_body() {
    let context = COMPONENT_CONTEXT.to_owned().try_into().expect("GUID");
    let definition = crate::record_ids::neutral_component_id(&context);
    for naming_spaces in [true, false] {
        let design = RosterDesign {
            containers: vec![
                NAMES_OWNER,
                second_container(OTHER_CONTAINER, UNLISTED, COMPONENT),
            ],
            naming_spaces,
            ..Default::default()
        };
        let result = decode(&design, &[0, 1]);
        let body = listed(&result).state.body.unwrap();
        let held = result
            .ir()
            .model
            .product_definitions
            .iter()
            .any(|row| row.id == definition && row.bodies.contains(&body));
        assert_eq!(held, naming_spaces);
        assert_eq!(
            charges(&result, F3dLossCode::ComponentBodyOwnerRosterAssumed),
            naming_spaces
        );
        assert_eq!(
            charges(&result, F3dLossCode::ComponentBodyOwnerUnresolved),
            !naming_spaces
        );
        assert_valid_bindings(&result);
    }
}
