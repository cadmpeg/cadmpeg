// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::assembly::RigidGroup;
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind, JointMotion, JointOffset};
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::ids::{MassPropertiesId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::physics::{ColliderShape, MassProperties, PhysicsTarget};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::queries::joint_trees::joint_trees;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_measure::Density;
use cadmpeg_test_support::assembly::{part_definition, translation, two_cubes};
use cadmpeg_test_support::design::{bare_feature, feature_id};
use cadmpeg_test_support::model::quarter_turn_z;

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
        crate::parts::root(ir).unwrap().clone()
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
        let path = side.iter().map(|step| occurrence(step)).collect();
        JointConnector::on_component(Some(path), Anchor::Current, Transform::identity())
    };
    let joint = Joint::new(
        sides.map(connector),
        JointKind::Motion {
            motion: JointMotion::Revolute {
                axis: cadmpeg_ir::design::construction::FrameAxis::Z,
            },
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
    assert_eq!(mass(&ir, &on("a")), &stated);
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
fn an_articulation_without_a_grounded_part_is_free() {
    let mut ir = pair();
    hinge(&mut ir, "", "hinge", [&["b"], &["a"]]);
    complete(&mut ir, None);
    assert!(rigid(&ir).is_empty());
    assert_eq!(ir.model.articulations.len(), 1);
    assert_eq!(ir.model.articulations[0].joint, None);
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
fn a_joint_inside_a_jointed_component_is_reported() {
    let mut ir = assembly(&[
        ("", "sub", "sub", translation(0.0, 0.0, 0.0)),
        ("sub", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(30.0, 0.0, 0.0)),
    ]);
    hinge(&mut ir, "", "outer", [&["sub"], &["b"]]);
    hinge(&mut ir, "", "inner", [&["sub", "a"], &["b"]]);
    assert_eq!(
        codes(&complete(&mut ir, Some(1.0))),
        ["mechanism/component.nested"]
    );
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
}
