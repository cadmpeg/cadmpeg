// SPDX-License-Identifier: Apache-2.0
//! Primitive colliders decode in the coordinates of the definition that
//! holds them and survive a write.

use cadmpeg_ir::physics::{ColliderShape, PhysicsTarget};

use crate::test_support::{decode, encode};

/// Relative agreement of a written value with its source.
const TOLERANCE: f64 = 1e-9;

const LINK: &str = r#"#usda 1.0
(
    kilogramsPerUnit = 1
    metersPerUnit = 0.01
    upAxis = "Z"
)

def Xform "Robot"
{
    def Material "Rubber" (
        prepend apiSchemas = ["PhysicsMaterialAPI"]
    )
    {
        float physics:staticFriction = 0.9
    }

    def Xform "Link" (
        prepend apiSchemas = ["PhysicsRigidBodyAPI"]
    )
    {
        double3 xformOp:translate = (0, 0, 5)
        uniform token[] xformOpOrder = ["xformOp:translate"]

        def Cube "Body"
        {
            double size = 2
        }

        def Capsule "Shin" (
            prepend apiSchemas = ["PhysicsCollisionAPI", "MaterialBindingAPI"]
        )
        {
            uniform token axis = "X"
            double height = 4
            double radius = 0.5
            uniform token purpose = "guide"
            rel material:binding:physics = </Robot/Rubber>
            double3 xformOp:translate = (1, 2, 3)
            uniform token[] xformOpOrder = ["xformOp:translate"]
        }

        def Sphere "Foot" (
            prepend apiSchemas = ["PhysicsCollisionAPI"]
        )
        {
            double radius = 1.5
            uniform token purpose = "guide"
            bool physics:collisionEnabled = 0
        }

        def Cube "Plate" (
            prepend apiSchemas = ["PhysicsCollisionAPI"]
        )
        {
            double size = 1
            uniform token purpose = "guide"
            quatd xformOp:orient = (0.7071067811865476, 0, 0, 0.7071067811865476)
            double3 xformOp:scale = (2, 3, 4)
            uniform token[] xformOpOrder = ["xformOp:orient", "xformOp:scale"]
        }
    }
}
"#;

fn close(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= TOLERANCE * expected.abs().max(1.0)
}

fn point(point: cadmpeg_ir::units::FinitePoint3) -> [f64; 3] {
    let point = point.get();
    [point.x, point.y, point.z]
}

fn agree(found: &ColliderShape, expected: &ColliderShape) -> bool {
    let points = |left: [f64; 3], right: [f64; 3]| {
        left.into_iter()
            .zip(right)
            .all(|(left, right)| close(left, right))
    };
    match (found, expected) {
        (
            ColliderShape::Capsule { start, end, radius },
            ColliderShape::Capsule {
                start: other_start,
                end: other_end,
                radius: other_radius,
            },
        ) => {
            points(point(*start), point(*other_start))
                && points(point(*end), point(*other_end))
                && close(radius.get(), other_radius.get())
        }
        (
            ColliderShape::Sphere { center, radius },
            ColliderShape::Sphere {
                center: other_center,
                radius: other_radius,
            },
        ) => {
            points(point(*center), point(*other_center)) && close(radius.get(), other_radius.get())
        }
        (
            ColliderShape::Cuboid { placement, size },
            ColliderShape::Cuboid {
                placement: other_placement,
                size: other_size,
            },
        ) => {
            placement
                .affine_rows()
                .into_iter()
                .flatten()
                .zip(other_placement.affine_rows().into_iter().flatten())
                .all(|(left, right)| close(left, right))
                && size
                    .iter()
                    .zip(other_size)
                    .all(|(left, right)| close(left.get(), right.get()))
        }
        _ => false,
    }
}

/// Each guide capsule, sphere, and cube with `PhysicsCollisionAPI` is a
/// primitive collider of the definition of the prim that holds it, in
/// millimetres. The cube with no collision schema stays geometry.
#[test]
fn guide_collision_primitives_decode_as_primitive_colliders() {
    let result = decode(LINK);
    let ir = result.ir();
    let link = crate::ids::definition("/Robot/Link");
    let colliders: Vec<_> = ir
        .model
        .colliders
        .iter()
        .filter(|collider| collider.shape.is_primitive())
        .collect();
    assert_eq!(colliders.len(), 3, "{:#?}", ir.model.colliders);
    for collider in &colliders {
        assert!(
            matches!(&collider.target.entity, PhysicsTarget::Definition { definition } if *definition == link),
            "{collider:?}"
        );
    }
    let shin = colliders
        .iter()
        .find(|collider| matches!(collider.shape, ColliderShape::Capsule { .. }))
        .expect("the capsule");
    let ColliderShape::Capsule { start, end, radius } = &shin.shape else {
        panic!("the capsule collider has a capsule shape: {shin:?}");
    };
    assert_eq!(point(*start), [-10.0, 20.0, 30.0]);
    assert_eq!(point(*end), [30.0, 20.0, 30.0]);
    assert_eq!(radius.get(), 5.0);
    assert!(shin.material.is_some());
    let foot = colliders
        .iter()
        .find(|collider| matches!(collider.shape, ColliderShape::Sphere { .. }))
        .expect("the sphere");
    assert!(!foot.enabled);
    let plate = colliders
        .iter()
        .find(|collider| matches!(collider.shape, ColliderShape::Cuboid { .. }))
        .expect("the box");
    let ColliderShape::Cuboid { placement, size } = &plate.shape else {
        panic!("the box collider has a cuboid shape: {plate:?}");
    };
    assert!(placement.is_proper_rigid());
    assert!(size
        .iter()
        .zip([20.0, 30.0, 40.0])
        .all(|(found, expected)| close(found.get(), expected)));
    // The quarter turn about z takes the box's x axis to the link's y axis.
    let rows = placement.affine_rows();
    assert!(close(rows[1][0], 1.0), "{rows:?}");
    assert_eq!(ir.geometry.bodies.len(), 1, "{:#?}", ir.geometry.bodies);
    let report = cadmpeg_ir::validate::validate_neutral(ir).expect("validate");
    assert_eq!(report.error_count(), 0, "{:#?}", report.findings);
}

/// A write puts each primitive collider under its target's prim as a guide
/// prim with `PhysicsCollisionAPI`, and a read of the written layer gives
/// the same shapes.
#[test]
fn primitive_colliders_survive_a_write() {
    let first = decode(LINK);
    let (text, report) = encode(first.ir());
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("primitive colliders")),
        "{:#?}",
        report.losses
    );
    for line in [
        "def Capsule \"Collider",
        "def Sphere \"Collider",
        "def Cube \"Collider",
        "uniform token purpose = \"guide\"",
        "bool physics:collisionEnabled = 0",
    ] {
        assert!(text.contains(line), "{line}\n{text}");
    }
    let capsule = text
        .split("def Capsule")
        .nth(1)
        .unwrap_or_else(|| panic!("no capsule\n{text}"));
    assert!(
        capsule.contains("\"PhysicsCollisionAPI\", \"MaterialBindingAPI\"")
            && capsule.contains("rel material:binding:physics = </"),
        "{text}"
    );
    let second = decode(&text);
    let shapes = |ir: &cadmpeg_ir::CadIr| -> Vec<ColliderShape> {
        ir.model
            .colliders
            .iter()
            .filter(|collider| collider.shape.is_primitive())
            .map(|collider| collider.shape.clone())
            .collect()
    };
    let (before, after) = (shapes(first.ir()), shapes(second.ir()));
    assert_eq!(before.len(), after.len(), "{text}");
    for shape in &before {
        assert!(
            after.iter().any(|other| agree(other, shape)),
            "{shape:?} was not read back\n{text}"
        );
    }
}

/// A primitive collider of a body has no prim to hold it and is reported.
#[test]
fn a_primitive_collider_of_a_body_is_reported() {
    let mut ir = decode(LINK).ir().clone();
    let body = ir.geometry.bodies[0].id.clone();
    for collider in &mut ir.model.colliders {
        if collider.shape.is_primitive() {
            collider.target = PhysicsTarget::Body { body: body.clone() }.into();
        }
    }
    let (text, report) = encode(&ir);
    assert!(!text.contains("def Capsule"), "{text}");
    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.message.starts_with("3 primitive colliders")),
        "{:#?}",
        report.losses
    );
}

/// A primitive collider in a group that folds a `BrepArray` with its
/// fallback mesh is a primitive collider only: it is no fallback of the
/// B-rep and gives the body no collider.
#[test]
fn a_primitive_collider_beside_a_folded_brep_is_one_collider() {
    let (written, _) = encode(decode(LINK).ir());
    let head = written
        .find("def Xform \"Body\"")
        .unwrap_or_else(|| panic!("no folded body\n{written}"));
    let open = head + written[head..].find("{\n").expect("the body's braces") + 2;
    let mut text = written.clone();
    text.insert_str(
        open,
        "def Sphere \"Guard\" (\n    prepend apiSchemas = [\"PhysicsCollisionAPI\"]\n)\n{\n    double radius = 0.01\n    uniform token purpose = \"guide\"\n}\n",
    );
    let result = decode(&text);
    let ir = result.ir();
    let shapes: Vec<_> = ir
        .model
        .colliders
        .iter()
        .map(|collider| &collider.shape)
        .collect();
    assert_eq!(shapes.len(), 4, "{shapes:#?}\n{text}");
    assert!(
        shapes.iter().all(|shape| shape.is_primitive()),
        "{shapes:#?}"
    );
}

/// A guide sphere with body schemas besides its collision schema is
/// geometry: its rigid body and mass properties are read.
#[test]
fn a_guide_shape_with_body_schemas_is_read_as_geometry() {
    let layer = "#usda 1.0\ndef Xform \"Robot\"\n{\n    def Sphere \"Ball\" (\n        prepend apiSchemas = [\"PhysicsCollisionAPI\", \"PhysicsRigidBodyAPI\", \"PhysicsMassAPI\"]\n    )\n    {\n        uniform token purpose = \"guide\"\n        float physics:mass = 2\n        bool physics:kinematicEnabled = 1\n    }\n}\n";
    let result = decode(layer);
    let model = &result.ir().model;
    assert!(
        model
            .colliders
            .iter()
            .all(|collider| !collider.shape.is_primitive()),
        "{:#?}",
        model.colliders
    );
    assert_eq!(model.colliders.len(), 1, "{:#?}", model.colliders);
    assert!(
        matches!(model.rigid_bodies.as_slice(), [body] if body.kinematic),
        "{:#?}",
        model.rigid_bodies
    );
    assert!(
        matches!(model.mass_properties.as_slice(), [mass] if mass.mass.map(cadmpeg_ir::scalar::PositiveReal::get) == Some(2.0)),
        "{:#?}",
        model.mass_properties
    );
}
