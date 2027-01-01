// SPDX-License-Identifier: Apache-2.0
use super::{Attached, JointSides};
use crate::design::configuration::{DesignConfiguration, OccurrenceOverride, Overrides};
use crate::design::ids::ConfigurationId;
use crate::design::scope::OccurrenceDesign;
use crate::design::selection::OccurrencePath;
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId, RigidBodyId};
use crate::physics::{PhysicsTarget, RigidBody};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::transform::Transform;

fn occurrence(key: &str) -> OccurrenceId {
    OccurrenceId::try_from(format!("test:model:occurrence#{key}").as_str()).unwrap()
}

fn definition(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::try_from(format!("test:model:definition#{key}").as_str()).unwrap()
}

fn along_x(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

/// `top` places `arm` in `sub`, and `sub` once for each of `placed`. `arm`
/// places `tool`. Each occurrence is 10 mm along x from the one above it.
fn document(placed: &[&str]) -> CadIr {
    let mut ir = CadIr::empty();
    let mut place = |owner: &str, key: &str, prototype: &str| {
        let definitions = &mut ir.model.product_definitions;
        for id in [definition(owner), definition(prototype)] {
            if definitions.iter().all(|held| held.id != id) {
                definitions.push(ProductDefinition::new(id, Storage::Embedded));
            }
        }
        let owner = definitions
            .iter_mut()
            .find(|held| held.id == definition(owner));
        owner.unwrap().occurrences.push(occurrence(key));
        let placed = Occurrence::new(occurrence(key), definition(prototype), Some(along_x(10.0)));
        ir.model.occurrences.push(placed);
    };
    for key in placed {
        place("top", key, "sub");
    }
    place("sub", "arm", "arm-part");
    place("arm-part", "tool", "tool-part");
    ir
}

fn path(steps: &[&str]) -> OccurrencePath {
    steps.iter().map(|step| occurrence(step)).collect()
}

#[test]
fn no_path_is_the_world_or_the_component_that_places_the_owner() {
    let ir = document(&["sub"]);
    let sides = JointSides::new(&ir);
    let [top, sub] = ["top", "sub"].map(|key| {
        let mut definitions = ir.model.product_definitions.iter();
        &definitions
            .find(|held| held.id == definition(key))
            .unwrap()
            .id
    });
    assert_eq!(sides.attached(Some(top), None), Attached::World);
    assert_eq!(sides.attached(None, None), Attached::World);
    let placed = Attached::Component(&ir.model.occurrences[0].id);
    assert_eq!(sides.attached(Some(sub), None), placed);
}

#[test]
fn a_component_with_several_placements_is_no_side() {
    let ir = document(&["one", "two"]);
    let sides = JointSides::new(&ir);
    let arm = occurrence("arm");
    let attached = sides.attached(None, Some(&path(&["one", "arm"])));
    assert_eq!(attached, Attached::Repeated(&arm));
}

#[test]
fn a_suppressed_component_holds_nothing_inside_it() {
    let mut ir = document(&["sub"]);
    ir.model.occurrences[0].suppressed = Some(true);
    let sides = JointSides::new(&ir);
    let attached = sides.attached(None, Some(&path(&["sub", "arm"])));
    assert_eq!(attached, Attached::Absent);
}

#[test]
fn a_component_moves_with_the_rigid_body_or_the_inflexible_subassembly_around_it() {
    let mut ir = document(&["sub"]);
    let tool = path(&["sub", "arm", "tool"]);
    let holder = |ir: &CadIr| match JointSides::new(ir).attached(None, Some(&tool)) {
        Attached::Component(id) => id.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(holder(&ir), occurrence("tool"));

    let state = OccurrenceDesign {
        flexible: Some(false),
        ..OccurrenceDesign::default()
    };
    let scope = ir.scope_entry(&definition("top"));
    scope.occurrences.insert(occurrence("sub"), state);
    assert_eq!(holder(&ir), occurrence("sub"));

    ir.model.rigid_bodies.push(RigidBody::new(
        RigidBodyId::try_from("test:model:rigid-body#0").unwrap(),
        PhysicsTarget::Definition {
            definition: definition("arm-part"),
        }
        .into(),
        false,
        true,
        false,
    ));
    assert_eq!(holder(&ir), occurrence("arm"));

    // The frame of the side is in the coordinates of the holder: the tool is
    // 10 mm along x in the arm.
    let connector = crate::design::ops::shared::JointConnector::on_component(
        Some(tool),
        crate::design::selection::Anchor::Current,
        along_x(1.0),
    );
    let sides = JointSides::new(&ir);
    assert_eq!(sides.side(None, &connector).unwrap().frame, along_x(11.0));
}

#[test]
fn a_joint_reads_its_components_in_the_active_configuration() {
    let mut ir = document(&["sub"]);
    let arm = occurrence("arm");
    let to_arm = path(&["sub", "arm"]);
    let attached = |ir: &CadIr| {
        let sides = JointSides::new(ir);
        let place = sides.placement(Some(&arm));
        match sides.attached(None, Some(&to_arm)) {
            Attached::Component(id) => (Some(id.clone()), place),
            Attached::Absent => (None, place),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(attached(&ir), (Some(arm.clone()), Some(along_x(20.0))));

    let states = [
        (
            "moved",
            OccurrenceOverride {
                transform: Some(along_x(30.0)),
                ..OccurrenceOverride::default()
            },
        ),
        (
            "suppressed",
            OccurrenceOverride {
                suppressed: Some(true),
                ..OccurrenceOverride::default()
            },
        ),
    ];
    let [moved, suppressed] = states.map(|(key, state)| {
        let id = ConfigurationId::try_from(format!("test:model:configuration#{key}")).unwrap();
        let mut overrides = Overrides::default();
        overrides.occurrences.insert(arm.clone(), state);
        let configuration = DesignConfiguration::new(id.clone(), definition("top"), overrides);
        ir.design.configurations.push(configuration);
        id
    });
    ir.scope_entry(&definition("top")).active_configuration = Some(moved);
    assert_eq!(attached(&ir), (Some(arm.clone()), Some(along_x(40.0))));
    ir.scope_entry(&definition("top")).active_configuration = Some(suppressed);
    assert_eq!(attached(&ir), (None, None));
}
