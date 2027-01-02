// SPDX-License-Identifier: Apache-2.0
//! Bodies that a paste copies from another component.

use super::*;
use crate::design_v11::body::tests::datum_contexts::{body_context, with_body_contexts};
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, placed_at, whole, with_part, PART_UUID, ROOT_UUID,
};
use crate::design_v11::extrude::tests::profile_place::{place, raised};
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_ir::design::selection::PickContext;

const SOURCE: u32 = 41;
const UNPLACED: F3dLossCode = F3dLossCode::FeatureOccurrencePathUnresolved;

/// The places of the source body: the occurrence of the part at `own`, raised by
/// `z` centimetres at the pick, and the root component.
fn places(group_record_index: u32, own: &str, z: f64) -> DesignInputPlaces {
    DesignInputPlaces {
        input: SOURCE,
        context_id: body_context(ROOT_UUID).try_into().unwrap(),
        selects_elsewhere: false,
        places: DesignProfilePlaces {
            group_record_index,
            own: place(&[own], z),
            source: place(&[], 0.0),
        },
    }
}

/// A paste in the part that copies the body [`SOURCE`] of the root component.
fn copy(stored: Vec<DesignInputPlaces>, occurrences: &[&str]) -> Document {
    let mut document = base(&[51], &[u64::from(SOURCE)]);
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.product_owner = Some(owner(PART_UUID));
    scope.input_places = stored;
    with_body_contexts(with_part(document, true, occurrences))
}

fn context(stated: &Stated) -> Option<PickContext> {
    let FeatureOperation::Extract(extract) = &stated.operation else {
        panic!("expected an extract")
    };
    let [pick] = picks(&extract.source) else {
        panic!("expected one source")
    };
    pick.context.clone()
}

/// Whether the loss of an earlier place at the pick is charged.
fn has_moved(stated: &Stated) -> bool {
    let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
    let mut losses = stated.losses.iter().filter(|loss| loss.code == omitted);
    losses.any(|loss| loss.message.contains("at the pick"))
}

fn from_root(own: &str) -> PickContext {
    PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at(own)),
        target: None,
    }
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn a_copied_body_states_the_component_that_its_locators_name() {
    let stated = copy(vec![places(60, "2", 0.0)], &["1", "2"]).stated();
    assert_eq!(context(&stated), Some(from_root("2")));
    assert!(!stated.noted(UNPLACED) && !has_moved(&stated));
    let stated = copy(Vec::new(), &["1"]).stated();
    assert_eq!(context(&stated), None);
    assert!(!stated.noted(UNPLACED));
}

#[test]
fn a_copied_body_without_one_place_states_no_component_and_is_charged() {
    for stored in [
        vec![places(60, "9", 0.0)],
        vec![places(60, "1", 0.0), places(61, "2", 0.0)],
    ] {
        let stated = copy(stored, &["1", "2"]).stated();
        assert_eq!(context(&stated), None);
        assert!(stated.noted(UNPLACED) && !has_moved(&stated));
    }
}

#[test]
fn a_copied_body_whose_component_moved_since_the_pick_is_charged() {
    for (picked, z, placed, moved) in [
        (1.0, 10.0, true, false),
        (1.0, 30.0, true, true),
        (0.0, 30.0, false, true),
    ] {
        let mut document = copy(vec![places(60, "1", picked)], &["1"]);
        document.occurrences[0].transform = raised(z);
        let stated = document.stated();
        assert_eq!(context(&stated), placed.then(|| from_root("1")), "{z}");
        assert_eq!(has_moved(&stated), moved, "{picked} {z}");
        assert!(!stated.noted(UNPLACED), "{picked} {z}");
    }
}
