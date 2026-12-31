// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::construction::FrameAxis;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::assembly::RigidGroup;
use cadmpeg_ir::design::ops::shared::{
    Cam, CamFollower, Coupling, DriveAxis, Joint, JointConnector, JointKind, JointMotion,
    JointOffset,
};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, Selection};
use cadmpeg_ir::ids::{
    BodyId, MassPropertiesId, OccurrenceId, PhysicalMaterialId, ProductDefinitionId, TessellationId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::{ColliderShape, MassProperties, PhysicalMaterial, PhysicsTarget};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::queries::joint_trees::joint_trees;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, NonNegativeReal, PositiveReal};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::Density;
use cadmpeg_test_support::assembly::{part_definition, translation, two_cubes};
use cadmpeg_test_support::design::{bare_feature, feature_id};
use cadmpeg_test_support::model::{quarter_turn_z, scale_xyz};

mod mates;
mod robot;

/// The mass of the 10 mm cube at 1000 kg/m³, in kilograms.
const CUBE_MASS: f64 = 1e-3;

fn occurrence(key: &str) -> OccurrenceId {
    OccurrenceId::mint(format!("test:model:occurrence#{key}")).unwrap()
}

fn definition(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("test:model:product_definition#{key}")).unwrap()
}

/// Two parts, `cube` and `spare`, of one 10 mm cube each, with the occurrences
/// that `rows` give: the owner, `""` for the root, the key, the prototype, and
/// the placement. An owner that is not a part is a subassembly.
fn assembly(rows: &[(&str, &str, &str, Transform)]) -> CadIr {
    let mut ir = two_cubes();
    let bodies: Vec<_> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    let root = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.is_root())
        .unwrap();
    root.bodies.clear();
    let root = root.id.clone();
    for (body, key) in bodies.into_iter().zip(["cube", "spare"]) {
        let id = definition(key);
        let part = part_definition(id.as_str(), vec![body]);
        ir.model.product_definitions.push(part);
    }
    for (owner, key, prototype, place) in rows {
        let owner = if owner.is_empty() {
            root.clone()
        } else {
            definition(owner)
        };
        for id in [&owner, &definition(prototype)] {
            if ir
                .model
                .product_definitions
                .iter()
                .all(|held| held.id != *id)
            {
                let part = part_definition(id.as_str(), Vec::new());
                ir.model.product_definitions.push(part);
            }
        }
        let holder = ir.model.product_definitions.iter_mut();
        let holder = holder.into_iter().find(|held| held.id == owner).unwrap();
        holder.occurrences.push(occurrence(key));
        ir.model.occurrences.push(Occurrence::new(
            occurrence(key),
            definition(prototype),
            Some(*place),
        ));
    }
    ir.finalize();
    ir
}

/// Two cubes 30 mm apart in the root definition.
fn pair() -> CadIr {
    assembly(&[
        ("", "a", "cube", translation(1.0, 2.0, 3.0)),
        ("", "b", "spare", translation(31.0, 2.0, 3.0)),
    ])
}

fn ground(ir: &mut CadIr, scope: &str, key: &str) {
    let scope = owner(ir, scope);
    let scope = ir.scope_entry(&scope);
    scope
        .occurrences
        .entry(occurrence(key))
        .or_default()
        .grounded = Some(true);
}

fn owner(ir: &CadIr, key: &str) -> ProductDefinitionId {
    if key.is_empty() {
        ir.model
            .product_definitions
            .iter()
            .find(|held| held.is_root())
            .unwrap()
            .id
            .clone()
    } else {
        definition(key)
    }
}

/// Adds a relation to the design of `scope`, `""` for the root.
fn relate(ir: &mut CadIr, scope: &str, key: &str, operation: FeatureOperation) {
    let scope = owner(ir, scope);
    let group = ContainerId::mint(format!("test:design:container#{key}")).unwrap();
    ir.add_scope_group(
        &scope,
        group,
        vec![bare_feature(feature_id(key), operation)],
    );
    ir.finalize();
}

fn hinge(ir: &mut CadIr, scope: &str, key: &str, sides: [&[&str]; 2]) {
    let connector = |side: &[&str]| {
        let path = (!side.is_empty()).then(|| side.iter().map(|step| occurrence(step)).collect());
        JointConnector::on_component(path, Anchor::Current, Transform::identity())
    };
    let joint = Joint::new(
        sides.map(connector),
        JointKind::Motion {
            motion: JointMotion::Revolute { axis: FrameAxis::Z },
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        },
    );
    relate(ir, scope, key, FeatureOperation::Joint(Box::new(joint)));
}

fn complete(ir: &mut CadIr, density: Option<f64>) -> Vec<LossNote> {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let density = density.map(|density| Density::new(density).unwrap());
    let losses = crate::complete(&ctx, ir, density).expect("complete");
    let errors = cadmpeg_check::validate::validate_neutral(ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.severity == cadmpeg_ir::report::Severity::Error)
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "{errors:#?}");
    losses
}

fn codes(losses: &[LossNote]) -> Vec<String> {
    let mut found: Vec<_> = losses
        .iter()
        .map(|loss| cadmpeg_ir::report::strictness::code_name(&loss.code))
        .collect();
    found.sort_unstable();
    found
}

fn on(key: &str) -> PhysicsTarget {
    PhysicsTarget::Occurrence {
        occurrence: occurrence(key),
    }
}

fn mass<'ir>(ir: &'ir CadIr, target: &PhysicsTarget) -> &'ir MassProperties {
    let mut records = ir.model.mass_properties.iter();
    records
        .find(|record| record.target.entity == *target)
        .unwrap_or_else(|| panic!("no mass of {target:?}"))
}

fn close(found: f64, expected: f64) -> bool {
    (found - expected).abs() <= 1e-9 * expected.abs().max(1e-3)
}

/// The parent, `""` for the world, and the child of each rigid joint.
fn rigid(ir: &CadIr) -> Vec<(String, String)> {
    let key = |id: &OccurrenceId| id.as_str().rsplit('#').next().unwrap().to_owned();
    let mut found: Vec<_> = joint_trees(ir)
        .iter()
        .flat_map(|tree| &tree.joints)
        .filter(|held| {
            matches!(
                &held.joint.kind,
                JointKind::Motion {
                    motion: JointMotion::Rigid,
                    ..
                }
            )
        })
        .map(|held| (held.parent.map(key).unwrap_or_default(), key(held.child)))
        .collect();
    found.sort();
    found
}

#[test]
fn each_part_takes_a_body_a_mass_and_a_collider() {
    let mut ir = pair();
    let losses = complete(&mut ir, None);
    assert_eq!(codes(&losses), ["mechanism/density.assumed"]);
    let bodies: Vec<_> = ir
        .model
        .rigid_bodies
        .iter()
        .map(|body| &body.target.entity)
        .collect();
    assert_eq!(bodies, [&on("a"), &on("b")]);
    assert_eq!(ir.model.colliders.len(), 2);
    assert!(ir
        .model
        .colliders
        .iter()
        .all(|collider| collider.shape == ColliderShape::ConvexHull && collider.enabled));
    assert_eq!(ir.model.physics_scenes.len(), 1);
    assert!(ir.model.articulations.is_empty());

    // A cube of side 10 mm: the center is at 5 mm on each axis of the part,
    // and each moment is m·(s² + s²)/12.
    let record = mass(&ir, &on("a"));
    assert!(close(record.mass.unwrap().get(), CUBE_MASS));
    let center = record.center_of_mass.unwrap().get();
    assert!([center.x, center.y, center.z]
        .into_iter()
        .all(|at| close(at, 5.0)));
    let inertia = record.inertia.as_ref().unwrap();
    let expected = CUBE_MASS * 200.0 / 12.0;
    assert!(inertia
        .moments
        .iter()
        .all(|moment| close(moment.get(), expected)));
}

#[test]
fn a_stated_density_is_not_reported_and_sets_the_mass() {
    let mut ir = pair();
    assert!(complete(&mut ir, Some(7850.0)).is_empty());
    assert!(close(
        mass(&ir, &on("b")).mass.unwrap().get(),
        CUBE_MASS * 7.85
    ));
}

#[test]
fn a_record_that_the_document_holds_stays_and_a_second_run_adds_nothing() {
    let mut ir = pair();
    let stated = MassProperties {
        mass: PositiveReal::new(4.0),
        ..MassProperties::new(
            MassPropertiesId::mint("test:model:mass#a").unwrap(),
            on("a").into(),
        )
    };
    ir.model.mass_properties.push(stated.clone());
    ground(&mut ir, "", "a");
    hinge(&mut ir, "", "hinge", [&["b"], &["a"]]);
    complete(&mut ir, None);
    // The record keeps its mass, and takes the center and the inertia of a
    // cube of that mass.
    let filled = mass(&ir, &on("a"));
    assert_eq!((&filled.id, filled.mass), (&stated.id, stated.mass));
    let center = filled.center_of_mass.unwrap().get();
    assert!(close(center.x, 5.0) && close(center.y, 5.0) && close(center.z, 5.0));
    assert!(moments(filled)
        .iter()
        .all(|moment| close(*moment, 4.0 * 200.0 / 12.0)));
    assert_eq!(ir.model.mass_properties.len(), 2);
    let once = ir.clone();
    complete(&mut ir, None);
    assert_eq!(ir, once);
}

#[test]
fn a_grounded_part_is_fixed_to_the_world_where_it_stands() {
    let mut ir = pair();
    ground(&mut ir, "", "a");
    hinge(&mut ir, "", "hinge", [&["b"], &["a"]]);
    complete(&mut ir, None);
    assert_eq!(rigid(&ir), [(String::new(), "a".to_owned())]);
    let trees = joint_trees(&ir);
    let fixed = trees[0].joints[0];
    let (_, frame) = fixed.joint.connectors[1 - fixed.child_side]
        .component_frame()
        .unwrap();
    assert_eq!(frame, translation(1.0, 2.0, 3.0));
    let [articulation] = ir.model.articulations.as_slice() else {
        panic!("one articulation");
    };
    assert_eq!(articulation.root.entity, on("a"));
    assert_eq!(articulation.joint.as_ref(), Some(&fixed.feature.id));
}

#[test]
fn grounded_parts_that_joints_connect_have_one_base() {
    let mut ir = assembly(&[
        ("", "a", "cube", translation(1.0, 2.0, 3.0)),
        ("", "b", "spare", translation(31.0, 2.0, 3.0)),
        ("", "c", "spare", translation(61.0, 2.0, 3.0)),
        ("", "d", "spare", translation(91.0, 2.0, 3.0)),
    ]);
    for key in ["a", "c", "d"] {
        ground(&mut ir, "", key);
    }
    hinge(&mut ir, "", "first", [&["a"], &["b"]]);
    hinge(&mut ir, "", "second", [&["b"], &["c"]]);
    complete(&mut ir, None);
    let fixed = [("", "a"), ("", "d"), ("a", "c")];
    let fixed = fixed.map(|(first, second)| (first.to_owned(), second.to_owned()));
    assert_eq!(rigid(&ir), fixed);
    assert_eq!(ir.model.articulations.len(), 2);
}

#[test]
fn a_coupling_puts_the_joints_that_it_couples_in_one_articulation() {
    let gear = Coupling::Gear {
        ratio: FiniteReal::new(-2.0).map(Dimension::Literal),
        radii: [None, None],
    };
    let about = DriveAxis::Rotation { axis: FrameAxis::Z };
    let cam = Coupling::Cam(Box::new(Cam::new(CamFollower::Unread, about, false)));
    for coupling in [gear, cam] {
        couple_two_mechanisms(coupling);
    }
}

fn couple_two_mechanisms(coupling: Coupling) {
    let mut ir = assembly(&[
        ("", "a", "cube", translation(1.0, 2.0, 3.0)),
        ("", "b", "spare", translation(31.0, 2.0, 3.0)),
        ("", "c", "cube", translation(61.0, 2.0, 3.0)),
        ("", "d", "spare", translation(91.0, 2.0, 3.0)),
    ]);
    for key in ["a", "c"] {
        ground(&mut ir, "", key);
    }
    hinge(&mut ir, "", "first", [&["a"], &["b"]]);
    hinge(&mut ir, "", "second", [&["c"], &["d"]]);
    let gear = Joint::new(
        [(); 2]
            .map(|()| JointConnector::on_component(None, Anchor::Current, Transform::identity())),
        JointKind::Coupling {
            coupling,
            joints: OrderedSelection::named(
                Anchor::Current,
                ["first", "second"]
                    .map(|key| Picked::new(PickTarget::Feature(feature_id(key))))
                    .to_vec(),
            )
            .ok(),
        },
    );
    relate(&mut ir, "", "gear", FeatureOperation::Joint(Box::new(gear)));
    complete(&mut ir, None);
    let fixed = [("", "a"), ("a", "c")];
    let fixed = fixed.map(|(first, second)| (first.to_owned(), second.to_owned()));
    assert_eq!(rigid(&ir), fixed);
    assert_eq!(ir.model.articulations.len(), 1);
}

#[test]
fn a_grounded_member_holds_its_rigid_group() {
    let mut ir = pair();
    ground(&mut ir, "", "b");
    group(&mut ir, &[&["a"], &["b"]]);
    complete(&mut ir, None);
    assert_eq!(
        rigid(&ir),
        [
            (String::new(), "b".to_owned()),
            ("b".to_owned(), "a".to_owned())
        ]
    );
}

#[test]
fn an_articulation_without_a_grounded_part_is_free() {
    let mut ir = pair();
    hinge(&mut ir, "", "hinge", [&["b"], &["a"]]);
    complete(&mut ir, None);
    assert!(rigid(&ir).is_empty());
    assert_eq!(ir.model.articulations.len(), 1);
    assert_eq!(ir.model.articulations[0].joint, None);
}

#[test]
fn a_base_that_a_hinge_holds_to_the_world_is_the_root_without_that_joint() {
    let mut ir = pair();
    hinge(&mut ir, "", "first", [&[], &["a"]]);
    hinge(&mut ir, "", "second", [&["a"], &["b"]]);
    complete(&mut ir, None);
    let [articulation] = ir.model.articulations.as_slice() else {
        panic!("one articulation");
    };
    assert_eq!(articulation.root.entity, on("a"));
    assert_eq!(articulation.joint, None);
}

#[test]
fn the_components_of_a_subassembly_that_no_relation_names_are_one_part() {
    let mut ir = assembly(&[
        ("", "sub", "sub", quarter_turn_z(5.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    complete(&mut ir, None);
    assert_eq!(ir.model.rigid_bodies.len(), 1);
    // Two cubes with centers 30 mm apart along x: the parallel axis theorem
    // adds m·15² twice about y and z.
    let record = mass(&ir, &on("sub"));
    assert!(close(record.mass.unwrap().get(), 2.0 * CUBE_MASS));
    let center = record.center_of_mass.unwrap().get();
    assert!(close(center.x, 20.0) && close(center.y, 5.0) && close(center.z, 5.0));
    let own = 2.0 * CUBE_MASS * 200.0 / 12.0;
    let moments = record.inertia.as_ref().unwrap().moments;
    for (found, expected) in moments.iter().zip([own, own + 0.45, own + 0.45]) {
        assert!(close(found.get(), expected), "{moments:?}");
    }
}

#[test]
fn a_grounded_component_of_a_subassembly_is_fixed_unless_the_subassembly_moves() {
    let rows = [
        ("", "sub", "sub", translation(5.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(1.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ];
    let mut still = assembly(&rows);
    ground(&mut still, "sub", "a");
    hinge(&mut still, "", "hinge", [&["sub", "b"], &["sub", "a"]]);
    let mut moving = still.clone();
    complete(&mut still, None);
    assert_eq!(rigid(&still), [(String::new(), "a".to_owned())]);

    let root = owner(&moving, "");
    let scope = moving.scope_entry(&root);
    scope
        .occurrences
        .entry(occurrence("sub"))
        .or_default()
        .grounded = Some(false);
    complete(&mut moving, None);
    assert!(rigid(&moving).is_empty());
}

/// A rigid group of the components that `paths` name in the root definition.
fn group(ir: &mut CadIr, paths: &[&[&str]]) {
    let members = paths
        .iter()
        .map(|path| path.iter().map(|step| occurrence(step)).collect());
    let group = RigidGroup {
        members: members.collect(),
        ..RigidGroup::new()
    };
    relate(
        ir,
        "",
        "group",
        FeatureOperation::RigidGroup(Box::new(group)),
    );
}

#[test]
fn a_rigid_group_holds_its_components_together() {
    let mut ir = assembly(&[
        ("", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(20.0, 0.0, 0.0)),
        ("", "c", "spare", translation(40.0, 0.0, 0.0)),
    ]);
    group(&mut ir, &[&["a"], &["b"], &["c"]]);
    complete(&mut ir, None);
    let pair = |second: &str| ("a".to_owned(), second.to_owned());
    assert_eq!(rigid(&ir), [pair("b"), pair("c")]);
}

#[test]
fn a_rigid_group_with_the_definition_itself_grounds_its_components() {
    let mut ir = pair();
    group(&mut ir, &[&[], &["a"]]);
    complete(&mut ir, None);
    assert_eq!(rigid(&ir), [(String::new(), "a".to_owned())]);
}

#[test]
fn a_joint_that_the_source_suppresses_moves_no_part() {
    let mut ir = pair();
    hinge(&mut ir, "", "hinge", [&["b"], &["a"]]);
    let id = feature_id("hinge");
    let feature = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == id);
    feature.unwrap().suppressed = Some(Dimension::Literal(true));
    complete(&mut ir, None);
    assert!(ir.model.articulations.is_empty());
}

#[test]
fn a_joint_that_a_parameter_suppresses_moves_no_part() {
    let mut ir = pair();
    hinge(&mut ir, "", "hinge", [&["b"], &["a"]]);
    cadmpeg_ir::test_support::suppress_by_parameter(&mut ir, &feature_id("hinge"));
    complete(&mut ir, None);
    assert!(ir.model.articulations.is_empty());
}

/// The keys of the occurrences that move as rigid bodies.
fn rigid_bodies(ir: &CadIr) -> Vec<&str> {
    let bodies = ir.model.rigid_bodies.iter();
    bodies
        .map(|body| match &body.target.entity {
            PhysicsTarget::Occurrence { occurrence } => {
                occurrence.as_str().rsplit('#').next().unwrap()
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

fn moments(record: &MassProperties) -> [f64; 3] {
    let inertia = record.inertia.as_ref().expect("an inertia");
    inertia.moments.map(NonNegativeReal::get)
}

/// Adds a mass record of `target` that `state` fills.
fn state(ir: &mut CadIr, target: PhysicsTarget, state: impl Fn(&mut MassProperties)) {
    let key = ir.model.mass_properties.len();
    let id = MassPropertiesId::mint(format!("test:model:mass#{key}")).unwrap();
    let mut record = MassProperties::new(id, target.into());
    state(&mut record);
    ir.model.mass_properties.push(record);
}

fn of(key: &str) -> PhysicsTarget {
    PhysicsTarget::Definition {
        definition: definition(key),
    }
}

#[test]
fn a_component_with_a_jointed_component_inside_it_moves_apart_from_it() {
    let mut ir = assembly(&[
        ("", "outer", "cube", translation(0.0, 0.0, 0.0)),
        ("cube", "inner", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    ground(&mut ir, "", "outer");
    hinge(&mut ir, "", "hinge", [&["outer"], &["outer", "inner"]]);
    assert!(complete(&mut ir, Some(1000.0)).is_empty());
    assert_eq!(rigid_bodies(&ir), ["inner", "outer"]);
    for key in ["inner", "outer"] {
        let record = mass(&ir, &on(key));
        assert!(close(record.mass.unwrap().get(), CUBE_MASS));
    }
    let trees = joint_trees(&ir);
    assert_eq!(trees.len(), 1);
    assert_eq!(trees[0].joints.len(), 2);
}

#[test]
fn a_component_inside_an_inflexible_subassembly_moves_with_it() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
        ("", "c", "spare", translation(60.0, 0.0, 0.0)),
    ]);
    hinge(&mut ir, "", "outer", [&["sub", "b"], &["c"]]);
    hinge(&mut ir, "", "inner", [&["sub", "a"], &["sub", "b"]]);
    let root = owner(&ir, "");
    let scope = ir.scope_entry(&root);
    scope
        .occurrences
        .entry(occurrence("sub"))
        .or_default()
        .flexible = Some(false);
    complete(&mut ir, None);
    assert_eq!(rigid_bodies(&ir), ["c", "sub"]);
    let trees = joint_trees(&ir);
    assert_eq!((trees.len(), trees[0].joints.len()), (1, 1));
}

#[test]
fn a_joint_that_names_the_definition_that_owns_it_is_on_the_component_that_places_it() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(60.0, 0.0, 0.0)),
    ]);
    hinge(&mut ir, "sub", "inner", [&[], &["a"]]);
    let mut moving = ir.clone();
    complete(&mut ir, None);
    // Nothing states how the subassembly is held: it stays in place.
    assert_eq!(rigid(&ir), [(String::new(), "sub".to_owned())]);

    hinge(&mut moving, "", "outer", [&["b"], &["sub"]]);
    ground(&mut moving, "", "b");
    complete(&mut moving, None);
    assert_eq!(rigid(&moving), [(String::new(), "b".to_owned())]);
    assert_eq!(joint_trees(&moving)[0].joints.len(), 3);
}

#[test]
fn a_component_without_geometry_keeps_its_ground_and_is_reported() {
    let mut ir = assembly(&[
        ("", "empty", "none", translation(0.0, 0.0, 0.0)),
        ("", "a", "cube", translation(0.0, 0.0, 0.0)),
    ]);
    ground(&mut ir, "", "empty");
    hinge(&mut ir, "", "hinge", [&["empty"], &["a"]]);
    let losses = complete(&mut ir, Some(1000.0));
    assert_eq!(codes(&losses), ["mechanism/mass.unmeasured"]);
    assert_eq!(rigid(&ir), [(String::new(), "empty".to_owned())]);
    assert_eq!(rigid_bodies(&ir), ["a", "empty"]);
}

#[test]
fn a_rigid_joint_without_frames_holds_its_components_together() {
    let mut ir = pair();
    let entity = |key: &str| {
        let path = [occurrence(key)].into_iter().collect();
        JointConnector::Entity(Selection::one(Anchor::Current, Picked::component(path)))
    };
    let joint = Joint::new(
        [entity("a"), entity("b")],
        JointKind::Motion {
            motion: JointMotion::Rigid,
            axes: None,
            offset: JointOffset::new(),
            limits: Vec::new(),
            drives: Vec::new(),
        },
    );
    relate(
        &mut ir,
        "",
        "lock",
        FeatureOperation::Joint(Box::new(joint)),
    );
    complete(&mut ir, None);
    assert_eq!(rigid(&ir), [("a".to_owned(), "b".to_owned())]);
}

#[test]
fn a_mass_that_the_source_states_of_a_definition_or_a_body_is_the_mass_of_its_part() {
    let mut ir = pair();
    state(&mut ir, of("cube"), |record| {
        record.mass = PositiveReal::new(4.0);
    });
    let body = ir.model.product_definitions.iter();
    let body = body.filter(|held| held.id == definition("spare"));
    let body = body.map(|held| held.bodies[0].clone()).next().unwrap();
    state(&mut ir, PhysicsTarget::Body { body }, |record| {
        record.mass = PositiveReal::new(3.0);
    });
    assert!(complete(&mut ir, None).is_empty());
    for (key, expected) in [("a", 4.0), ("b", 3.0)] {
        let record = mass(&ir, &on(key));
        assert!(close(record.mass.unwrap().get(), expected));
        assert!(moments(record)
            .iter()
            .all(|moment| close(*moment, expected * 200.0 / 12.0)));
    }
}

#[test]
fn a_mass_stated_inside_a_part_replaces_the_measured_one_of_what_it_holds() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    // The center of `a` is stated at its corner.
    state(&mut ir, on("a"), |record| {
        record.mass = PositiveReal::new(3.0 * CUBE_MASS);
        record.center_of_mass = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0));
    });
    complete(&mut ir, Some(1000.0));
    let record = mass(&ir, &on("sub"));
    assert!(close(record.mass.unwrap().get(), 4.0 * CUBE_MASS));
    let center = record.center_of_mass.unwrap().get();
    assert!(close(center.x, 35.0 / 4.0) && close(center.y, 5.0 / 4.0));
}

#[test]
fn a_density_holds_for_what_is_inside_its_target_without_a_nearer_one() {
    let dense = |factor: f64| PositiveReal::new(factor * 1e-6);
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    state(&mut ir, on("sub"), |record| record.density = dense(2.0));
    state(&mut ir, of("cube"), |record| record.density = dense(5.0));
    assert!(complete(&mut ir, None).is_empty());
    let record = mass(&ir, &on("sub"));
    assert!(close(record.mass.unwrap().get(), 7.0 * CUBE_MASS));
}

#[test]
fn a_collider_takes_a_material_that_states_a_contact_property() {
    let mut ir = pair();
    let bodies: Vec<_> = ir.geometry.bodies.iter().map(|b| b.id.clone()).collect();
    for (body, key, friction) in [
        (&bodies[0], "steel", None),
        (&bodies[1], "rubber", NonNegativeReal::new(0.9)),
    ] {
        let id = PhysicalMaterialId::mint(format!("test:model:material#{key}")).unwrap();
        ir.model.physical_materials.push(PhysicalMaterial {
            density: PositiveReal::new(2e-6),
            dynamic_friction: friction,
            ..PhysicalMaterial::new(id.clone())
        });
        let target = PhysicsTarget::Body { body: body.clone() };
        state(&mut ir, target, |record| record.material = Some(id.clone()));
    }
    complete(&mut ir, None);
    let taken = |body: &BodyId| {
        let target = PhysicsTarget::Body { body: body.clone() };
        let mut colliders = ir.model.colliders.iter();
        let collider = colliders.find(|collider| collider.target.entity == target);
        let material = collider.expect("a collider").material.as_ref();
        material.map(|material| material.as_str().to_owned())
    };
    assert_eq!(taken(&bodies[0]), None);
    assert_eq!(
        taken(&bodies[1]).as_deref(),
        Some("test:model:material#rubber")
    );
    for part in ["a", "b"] {
        assert!(close(
            mass(&ir, &on(part)).mass.unwrap().get(),
            2.0 * CUBE_MASS
        ));
    }
}

#[test]
fn a_scaled_component_has_the_mass_of_its_scaled_volume() {
    let place = translation(7.0, 0.0, 0.0);
    let place = place.compose(scale_xyz(2.0, 2.0, 2.0)).unwrap();
    let mut ir = assembly(&[("", "a", "cube", place)]);
    complete(&mut ir, None);
    let record = mass(&ir, &on("a"));
    assert!(close(record.mass.unwrap().get(), 8.0 * CUBE_MASS));
    // The center is in the coordinates of the part, before its scale.
    assert!(close(record.center_of_mass.unwrap().get().x, 5.0));
    let expected = 32.0 * CUBE_MASS * 200.0 / 12.0;
    assert!(moments(record)
        .iter()
        .all(|moment| close(*moment, expected)));
}

#[test]
fn a_sheet_body_adds_no_mass_and_a_part_of_sheets_alone_is_reported() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    let parts = ir.model.product_definitions.iter();
    let spare = parts.filter(|held| held.id == definition("spare"));
    let spare = spare.map(|held| held.bodies[0].clone()).next().unwrap();
    let mut bodies = ir.geometry.bodies.iter_mut();
    bodies.find(|body| body.id == spare).unwrap().kind = BodyKind::Sheet;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    crate::complete(&ctx, &mut ir, None).unwrap();
    let record = mass(&ir, &on("sub"));
    assert!(close(record.mass.unwrap().get(), CUBE_MASS));

    let mut only = assembly(&[("", "b", "spare", translation(0.0, 0.0, 0.0))]);
    let spare = |body: &&mut cadmpeg_ir::topology::Body| body.id == spare;
    only.geometry.bodies.iter_mut().find(spare).unwrap().kind = BodyKind::Sheet;
    let losses = crate::complete(&ctx, &mut only, None).unwrap();
    assert_eq!(codes(&losses), ["mechanism/mass.unmeasured"]);
    assert!(only.model.mass_properties.is_empty());
}

#[test]
fn a_mirrored_component_is_reported_where_it_is_grounded() {
    let mut ir = assembly(&[("", "a", "cube", scale_xyz(-1.0, 1.0, 1.0))]);
    ground(&mut ir, "", "a");
    let losses = complete(&mut ir, Some(1000.0));
    assert_eq!(codes(&losses), ["mechanism/placement.not-rigid"]);
    assert!(rigid(&ir).is_empty());
}

#[test]
fn a_mesh_that_is_no_body_is_reported() {
    let mut ir = pair();
    let rows = TessellationMesh::List {
        vertices: vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        triangles: vec![[0, 1, 2]],
    };
    let id = TessellationId::mint("test:model:mesh#0").unwrap();
    let mut mesh = Tessellation::new(id, rows, Vec::new()).unwrap();
    mesh.of = Meshed::definition(owner(&ir, ""));
    ir.model.tessellations.push(mesh);
    let losses = complete(&mut ir, Some(1000.0));
    assert_eq!(codes(&losses), ["mechanism/mesh.without-body"]);
}

#[test]
fn the_fixed_world_collides_with_its_own_faces() {
    let mut ir = assembly(&[("", "a", "cube", translation(0.0, 0.0, 0.0))]);
    let spare = ir.model.product_definitions.iter();
    let spare = spare.filter(|held| held.id == definition("spare"));
    let spare = spare.map(|held| held.bodies[0].clone()).next().unwrap();
    ir.model
        .product_definitions
        .retain(|held| held.id != definition("spare"));
    let mut parts = ir.model.product_definitions.iter_mut();
    parts
        .find(|held| held.is_root())
        .unwrap()
        .bodies
        .push(spare.clone());
    complete(&mut ir, None);
    assert_eq!(rigid_bodies(&ir), ["a"]);
    for collider in &ir.model.colliders {
        let world = collider.target.entity
            == PhysicsTarget::Body {
                body: spare.clone(),
            };
        let expected = if world {
            ColliderShape::Exact
        } else {
            ColliderShape::ConvexHull
        };
        assert_eq!(collider.shape, expected);
    }
}

#[test]
fn a_joint_of_a_component_with_two_placements_is_reported() {
    let mut ir = assembly(&[
        ("", "one", "sub", translation(0.0, 0.0, 0.0)),
        ("", "two", "sub", translation(90.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    hinge(&mut ir, "sub", "hinge", [&["a"], &["b"]]);
    assert_eq!(
        codes(&complete(&mut ir, Some(1.0))),
        ["mechanism/component.repeated"]
    );
    assert_eq!(rigid_bodies(&ir), ["one", "two"]);
    assert!(ir.model.articulations.is_empty());
    assert!(close(
        mass(&ir, &on("two")).mass.unwrap().get(),
        2.0 * CUBE_MASS * 1e-3
    ));
}

#[test]
fn the_origin_of_a_component_with_two_placements_is_on_neither() {
    let mut ir = assembly(&[
        ("", "one", "sub", translation(0.0, 0.0, 0.0)),
        ("", "two", "sub", translation(90.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
    ]);
    hinge(&mut ir, "sub", "hinge", [&[], &["a"]]);
    assert_eq!(
        codes(&complete(&mut ir, Some(1000.0))),
        ["mechanism/component.repeated"]
    );
    assert!(rigid(&ir).is_empty());
}

#[test]
fn a_grounded_subassembly_holds_what_no_joint_inside_it_names() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
        ("sub", "c", "spare", translation(60.0, 0.0, 0.0)),
    ]);
    hinge(&mut ir, "sub", "hinge", [&["a"], &["b"]]);
    ground(&mut ir, "", "sub");
    complete(&mut ir, Some(1000.0));
    assert_eq!(rigid_bodies(&ir), ["a", "b", "sub"]);
    assert_eq!(rigid(&ir), [(String::new(), "sub".to_owned())]);
    // The cube of `c` alone.
    assert!(close(mass(&ir, &on("sub")).mass.unwrap().get(), CUBE_MASS));
}

#[test]
fn a_joint_that_states_no_motion_is_reported() {
    let mut ir = pair();
    let side = |key| {
        JointConnector::on_component(
            Some([occurrence(key)].into_iter().collect()),
            Anchor::Current,
            Transform::identity(),
        )
    };
    let joint = Joint::new([side("a"), side("b")], JointKind::Concentric);
    relate(
        &mut ir,
        "",
        "mate",
        FeatureOperation::Joint(Box::new(joint)),
    );
    assert_eq!(
        codes(&complete(&mut ir, Some(1000.0))),
        ["mechanism/joint.without-motion"]
    );
}

#[test]
fn a_joint_that_no_tree_can_take_is_reported() {
    let slot = |sides: [&'static str; 2]| {
        let mut ir = pair();
        ground(&mut ir, "", "a");
        hinge(&mut ir, "", "slot", [&[sides[0]], &[sides[1]]]);
        let FeatureOperation::Joint(joint) = &mut ir.design.features[0].definition.operation else {
            panic!("a joint");
        };
        let JointKind::Motion { motion, .. } = &mut joint.kind else {
            panic!("a motion");
        };
        *motion = JointMotion::PinSlot {
            axis: FrameAxis::Z,
            slide: FrameAxis::X,
        };
        codes(&complete(&mut ir, Some(1000.0)))
    };
    assert!(slot(["a", "b"]).is_empty());
    assert_eq!(slot(["b", "a"]), ["mechanism/joint.outside-tree"]);
}

#[test]
fn a_stated_mass_of_parts_that_move_apart_is_reported() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("sub", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    state(&mut ir, on("sub"), |record| {
        record.mass = PositiveReal::new(4.0);
    });
    hinge(&mut ir, "sub", "hinge", [&["a"], &["b"]]);
    assert_eq!(
        codes(&complete(&mut ir, Some(1000.0))),
        ["mechanism/mass.of-several-parts"]
    );
}

#[test]
fn a_second_run_adds_the_joints_of_what_changed() {
    let mut ir = pair();
    ground(&mut ir, "", "a");
    complete(&mut ir, None);
    ground(&mut ir, "", "b");
    complete(&mut ir, None);
    let fixed = ["a", "b"].map(|key| (String::new(), key.to_owned()));
    assert_eq!(rigid(&ir), fixed);
}
