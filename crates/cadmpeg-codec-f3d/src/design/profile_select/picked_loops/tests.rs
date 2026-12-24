// SPDX-License-Identifier: Apache-2.0

use super::*;

fn curve(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap()
}

/// A loop of three curves, a loop that shares one of them, and a loop apart.
fn loops() -> Vec<Vec<SketchEntityUse>> {
    let loops = [["a", "b", "shared"], ["shared", "c", "d"], ["e", "f", "g"]];
    let uses = |names: [&str; 3]| {
        Vec::from(names.map(|name| SketchEntityUse {
            entity: curve(name),
            reversed: false,
        }))
    };
    Vec::from(loops.map(uses))
}

fn picked(names: &[&str], choose: impl Fn(&[u32]) -> Option<u32>) -> Option<Vec<u32>> {
    let curves: Vec<_> = names.iter().map(|name| curve(name)).collect();
    loops_of_curves(&loops(), &curves, choose)
}

#[test]
fn a_pick_names_each_loop_once_in_the_order_of_its_curves() {
    assert_eq!(picked(&["g", "a", "e", "b"], only_loop), Some(vec![2, 0]));
}

#[test]
fn a_curve_of_no_loop_or_of_two_loops_refuses_the_pick_of_one_loop_each() {
    assert_eq!(picked(&["a", "missing"], only_loop), None);
    assert_eq!(picked(&["a", "shared"], only_loop), None);
    assert_eq!(picked(&[], only_loop), None);
    let last = |using: &[u32]| using.last().copied();
    assert_eq!(picked(&["a", "shared"], last), Some(vec![0, 1]));
}
