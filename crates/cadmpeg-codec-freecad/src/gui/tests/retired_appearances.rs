// SPDX-License-Identifier: Apache-2.0

use crate::gui::plan::{AppearancePlan, Retired};
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId};
use std::collections::{BTreeMap, HashSet};

fn appearance_id(name: &str) -> AppearanceId {
    AppearanceId::mint(format!("fcstd:appearance:{name}")).expect("appearance identity")
}

fn binding(index: usize, appearance: &str) -> AppearanceBinding {
    AppearanceBinding {
        id: AppearanceBindingId::mint(format!("fcstd:appearance:binding#test:{index}"))
            .expect("binding identity"),
        target: AppearanceTarget::Body(BodyId::mint("fcstd:model:body#test:1").expect("body"))
            .into(),
        appearance: appearance_id(appearance),
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    }
}

fn appearance(name: &str) -> Appearance {
    Appearance {
        id: appearance_id(name),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: None,
        textures: Vec::new(),
        properties: BTreeMap::new(),
    }
}

fn plan_of(bindings: &[&str], appearances: &[&str]) -> AppearancePlan {
    AppearancePlan {
        bindings: bindings
            .iter()
            .enumerate()
            .map(|(index, name)| binding(index, name))
            .collect(),
        appearances: appearances.iter().map(|name| appearance(name)).collect(),
        ..AppearancePlan::default()
    }
}

enum Step {
    Retire(&'static str),
    Push(&'static str),
}

fn ids(plan: &AppearancePlan) -> (Vec<String>, Vec<String>, Vec<String>) {
    let mut removed: Vec<String> = plan
        .remove_appearances
        .iter()
        .map(|id| id.as_str().to_owned())
        .collect();
    removed.sort();
    (
        plan.bindings
            .iter()
            .map(|binding| format!("{} {}", binding.id.as_str(), binding.appearance.as_str()))
            .collect(),
        plan.appearances
            .iter()
            .map(|appearance| appearance.id.as_str().to_owned())
            .collect(),
        removed,
    )
}

/// Retiring an object appearance leaves the plan, and the live binding count at
/// every step, as removing its definition and bindings at that step does.
#[test]
fn retired_object_appearances_leave_the_plan_as_removal_at_each_step() {
    let bindings = [
        "object#A", "edge#A", "object#B", "object#A", "vertex#C", "object#C", "object#B",
    ];
    let appearances = ["object#A", "edge#A", "object#B", "vertex#C", "object#C"];
    let steps = [
        Step::Retire("object#A"),
        Step::Push("shape-material#A:1"),
        Step::Retire("object#B"),
        Step::Retire("object#A"),
        Step::Retire("object#Z"),
        Step::Push("shape-material#D:1"),
        Step::Push("shape-material#D:2"),
        Step::Retire("object#C"),
        Step::Push("shape-material#E:1"),
    ];
    let mut removed = plan_of(&bindings, &appearances);
    let mut deferred = plan_of(&bindings, &appearances);
    let mut retired = Retired::of(&deferred);
    let mut next = bindings.len();
    for step in &steps {
        match *step {
            Step::Retire(name) => {
                let id = appearance_id(name);
                removed.bindings.retain(|binding| binding.appearance != id);
                removed.appearances.retain(|appearance| appearance.id != id);
                removed.remove_appearances.insert(id.clone());
                retired.retire(id);
            }
            Step::Push(name) => {
                for plan in [&mut removed, &mut deferred] {
                    plan.bindings.push(binding(next, name));
                    plan.appearances.push(appearance(name));
                }
                next += 1;
            }
        }
        assert_eq!(retired.live_bindings(&deferred), removed.bindings.len());
    }
    retired.apply(&mut deferred);
    assert_eq!(ids(&deferred), ids(&removed));
    let left: HashSet<_> = deferred
        .bindings
        .iter()
        .map(|b| b.appearance.as_str())
        .collect();
    assert!(left.iter().all(|id| !id.contains("object#")), "{left:?}");
}
