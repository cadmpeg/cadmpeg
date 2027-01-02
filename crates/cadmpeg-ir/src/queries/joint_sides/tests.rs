// SPDX-License-Identifier: Apache-2.0
use std::f64::consts::FRAC_PI_4;

use super::{stretched_frame, Attached, JointSides};
use crate::design::configuration::{DesignConfiguration, OccurrenceOverride, Overrides};
use crate::design::construction::FrameAxis;
use crate::design::ids::ConfigurationId;
use crate::design::ops::shared::DriveAxis;
use crate::design::scope::OccurrenceDesign;
use crate::design::selection::OccurrencePath;
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId, RigidBodyId};
use crate::math::portable::Portable;
use crate::math::Vector3;
use crate::physics::{PhysicsTarget, RigidBody};
use crate::products::{Occurrence, ProductDefinition, Storage};
use crate::scalar::FiniteVector3;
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

fn turn_z(angle: f64) -> Transform {
    let (sin, cos) = angle.portable_sin_cos();
    Transform::affine([
        [cos, -sin, 0.0, 0.0],
        [sin, cos, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

fn turn_y(angle: f64) -> Transform {
    let (sin, cos) = angle.portable_sin_cos();
    Transform::affine([
        [cos, 0.0, sin, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-sin, 0.0, cos, 0.0],
    ])
    .unwrap()
}

fn scale_diag(x: f64, y: f64, z: f64, origin: [f64; 3]) -> Transform {
    Transform::affine([
        [x, 0.0, 0.0, origin[0]],
        [0.0, y, 0.0, origin[1]],
        [0.0, 0.0, z, origin[2]],
    ])
    .unwrap()
}

#[test]
fn stretched_single_axis_frame_keeps_origin_stretched_axis_and_rotation_equivariance() {
    let stretch = scale_diag(2.0, 1.0, 1.0, [15.0, 20.0, 10.0]);
    // Local connector whose z axis is (1, 1, 0) / sqrt(2) at origin (5, 3, 2).
    let inv = std::f64::consts::FRAC_1_SQRT_2;
    let connector = Transform::affine([
        [0.0, inv, inv, 5.0],
        [0.0, -inv, inv, 3.0],
        [1.0, 0.0, 0.0, 2.0],
    ])
    .unwrap();
    let placed = stretch.compose(connector).unwrap();
    let turn = [DriveAxis::Rotation { axis: FrameAxis::Z }];
    let found = stretched_frame(placed, &turn).expect("single-axis stretched frame");
    assert!(found.is_proper_rigid());
    let origin = found.translation().get();
    assert!((origin - Vector3::new(25.0, 23.0, 12.0)).norm() < 1e-12);
    let [_, _, z] = found.linear_columns().map(FiniteVector3::get);
    let expected_z = Vector3::new(2.0, 1.0, 0.0).scale(1.0 / 5.0_f64.sqrt());
    assert!((z - expected_z).norm() < 1e-12, "{z:?}");

    // Rotating the connector about its main axis before stretching rotates the
    // resulting frame by the exact same angle about the stretched main axis.
    let phi = 0.55;
    let rotated = stretched_frame(placed.compose(turn_z(phi)).unwrap(), &turn).unwrap();
    let expected = found.compose(turn_z(phi)).unwrap();
    assert!(rotated.agrees_with(expected, 1e-12, 1e-12));

    // A connector rotated about z under scale (2, 1, 1) with main axis z keeps
    // its exact angle around z.
    let on_z = stretch.compose(turn_z(0.5)).unwrap();
    let found_z = stretched_frame(on_z, &turn).unwrap();
    let expected_z_frame = turn_z(0.5).with_translation(stretch.translation());
    assert!(found_z.agrees_with(expected_z_frame, 1e-12, 1e-12));
}

#[test]
fn stretched_frame_checks_free_axes_orthogonality_and_orientation() {
    let stretch = scale_diag(2.0, 1.0, 1.0, [0.0; 3]);
    let rot_z = stretch.compose(turn_z(FRAC_PI_4)).unwrap();
    let rot_y = stretch.compose(turn_y(FRAC_PI_4)).unwrap();

    let pin_slot = [
        DriveAxis::Translation { axis: FrameAxis::X },
        DriveAxis::Rotation { axis: FrameAxis::Z },
    ];
    let planar = [
        DriveAxis::Translation { axis: FrameAxis::X },
        DriveAxis::Translation { axis: FrameAxis::Y },
        DriveAxis::Rotation { axis: FrameAxis::Z },
    ];
    // Axis-aligned unequal scale leaves all axes orthogonal.
    assert!(stretched_frame(stretch, &pin_slot).is_some());
    assert!(stretched_frame(stretch, &planar).is_some());
    assert!(stretched_frame(stretch, &[]).is_some());
    // Rotating PinSlot (slide X, turn Z) about Z leaves X and Z perpendicular.
    let found_slot = stretched_frame(rot_z, &pin_slot).expect("perpendicular free axes");
    let [x, _, z] = found_slot.linear_columns().map(FiniteVector3::get);
    let expected_x = Vector3::new(2.0, 1.0, 0.0).scale(1.0 / 5.0_f64.sqrt());
    assert!((x - expected_x).norm() < 1e-12);
    assert!((z - Vector3::new(0.0, 0.0, 1.0)).norm() < 1e-12);
    // Rotating PinSlot about Y shears X and Z apart; Planar about Z shears X and Y.
    assert!(stretched_frame(rot_y, &pin_slot).is_none());
    assert!(stretched_frame(rot_z, &planar).is_none());
    assert!(stretched_frame(rot_z, &[]).is_none());
    // Mirrored and singular placements stay rejected.
    let mirrored = scale_diag(-2.0, 1.0, 1.0, [0.0; 3]);
    let singular = scale_diag(0.0, 1.0, 1.0, [0.0; 3]);
    let turn = [DriveAxis::Rotation { axis: FrameAxis::Z }];
    assert!(stretched_frame(mirrored, &turn).is_none());
    assert!(stretched_frame(singular, &turn).is_none());
}
