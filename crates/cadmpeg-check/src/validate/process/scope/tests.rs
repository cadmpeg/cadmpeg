// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use crate::validate::process::fixture::{assert_error, assert_finding, assert_no_process_finding};
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{NameEntry, NameKind, NameTable, TopoName};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::selection::{
    Anchor, Members, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::process::groups::ProcessOwner;
use cadmpeg_ir::process::operation::{GeometryRole, GeometrySource, ProcessGeometry};
use cadmpeg_ir::process::setup::Step;
use cadmpeg_ir::process::ProcessConstruction;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::test_support::process::{
    document, id, place_pin, width_through, workpiece_selection,
};
use cadmpeg_ir::units::FinitePoint3;

#[test]
fn every_setup_machines_a_design_scope() {
    let mut ir = document();
    ir.process.setups[0].scope = cadmpeg_ir::test_support::design::id("definition", "missing");
    assert_error(&ir, "process.setup-scope-names-no-definition-design");
}

#[test]
fn workpiece_indices_index_their_setups_workpieces() {
    let mut ir = document();
    ir.process.operations[2].geometry[0].source =
        GeometrySource::Selection(vec![workpiece_selection(Some(1))]);
    assert_error(&ir, "process.workpiece-indexes-none-workpieces-setup");

    let mut ir = document();
    ir.process.features[0].geometry = vec![ProcessGeometry {
        role: GeometryRole::Machine,
        source: GeometrySource::Selection(vec![workpiece_selection(Some(3))]),
        slot: None,
        combine: None,
    }];
    assert_error(&ir, "process.workpiece-indexes-none-workpieces-setup");
}

#[test]
fn a_list_holds_one_selection_of_unplaced_entities() {
    let mut ir = document();
    let geometry = &mut ir.process.operations[2].geometry;
    geometry[0].source = GeometrySource::Selection(vec![workpiece_selection(None)]);
    geometry.push(ProcessGeometry {
        role: GeometryRole::Exclude,
        source: GeometrySource::Selection(vec![workpiece_selection(None)]),
        slot: None,
        combine: None,
    });
    assert_no_process_finding(&ir);

    ir.process.operations[2].geometry[0].source =
        GeometrySource::Selection(vec![workpiece_selection(None), workpiece_selection(None)]);
    assert_error(&ir, "process.record-holds-several-workpiece-none");
}

#[test]
fn an_operation_holds_several_fixed_points() {
    let point = |x| ProcessConstruction {
        workpiece: None,
        construction: Construction::<kinds::Point> {
            inputs: Vec::new(),
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: FinitePoint3::new(Point3::new(x, 0.0, 0.0)),
            resolved_in: BTreeMap::new(),
        },
    };
    let mut ir = document();
    ir.process.operations[2].geometry.push(ProcessGeometry {
        role: GeometryRole::Machine,
        source: GeometrySource::Points(vec![point(1.0), point(2.0)]),
        slot: None,
        combine: None,
    });
    assert_no_process_finding(&ir);
}

#[test]
fn a_profile_plane_indexes_its_setup_workpiece() {
    let mut ir = document();
    ir.process.operations[2].geometry[0].source =
        GeometrySource::Profile(cadmpeg_ir::process::operation::ProfileGeometry {
            workpiece: Some(1),
            plane: cadmpeg_ir::design::construction::Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            },
            curves: Vec::new(),
        });
    assert_error(&ir, "process.workpiece-indexes-none-workpieces-setup");
}

#[test]
fn a_process_selection_is_anchored_current_or_pinned_in_the_scope() {
    let mut ir = document();
    ir.process.operations[2].geometry[0].source =
        GeometrySource::Selection(vec![workpiece_selection(Some(0))]);
    if let GeometrySource::Selection(selections) = &mut ir.process.operations[2].geometry[0].source
    {
        selections[0].selection.at = Anchor::Input;
    }
    assert_error(
        &ir,
        "process.selection-anchored-input-process-selection-anchored",
    );

    let mut ir = document();
    if let GeometrySource::Selection(selections) = &mut ir.process.operations[2].geometry[0].source
    {
        selections[0].selection.at =
            Anchor::Pinned(cadmpeg_ir::test_support::design::after("extrude"));
    }
    assert_no_process_finding(&ir);

    let mut ir = document();
    if let GeometrySource::Selection(selections) = &mut ir.process.operations[2].geometry[0].source
    {
        selections[0].selection.at = Anchor::Pinned(Position::After(Member::Feature(
            cadmpeg_ir::test_support::design::feature("missing"),
        )));
    }
    assert_error(&ir, "design.names-no-member-container-no-ordered");
}

#[test]
fn a_record_no_setup_uses_holds_no_selection() {
    let mut ir = document();
    ir.process.operations[2].features.clear();
    ir.process.features[0].geometry = vec![ProcessGeometry {
        role: GeometryRole::Machine,
        source: GeometrySource::Selection(vec![workpiece_selection(None)]),
        slot: None,
        combine: None,
    }];
    assert_error(&ir, "process.no-setup-uses-record-holds-no");
}

#[test]
fn the_setups_that_use_a_record_machine_one_scope() {
    let mut ir = document();
    let mut part = ir.model.product_definitions[0].clone();
    part.id = cadmpeg_ir::test_support::design::id("definition", "second");
    part.bodies.clear();
    ir.model.product_definitions.push(part);
    let mut scope = ir.design.scopes[0].clone();
    scope.definition = cadmpeg_ir::test_support::design::id("definition", "second");
    scope.roots.clear();
    scope.current.clear();
    scope.active_configuration = None;
    ir.design.scopes.push(scope);
    let mut setup = ir.process.setups[0].clone();
    setup.id = id("setup", "2");
    setup.scope = cadmpeg_ir::test_support::design::id("definition", "second");
    setup.steps.clear();
    ir.process.setups.push(setup);
    assert_error(&ir, "process.setups-use-record-machine-several-scopes");
}

#[test]
fn a_through_path_resolves_from_the_setups_scope() {
    let mut ir = document();
    place_pin(&mut ir);
    let reference = width_through;
    let through = |occurrence: &str| Some(Dimension::Parameter(reference(occurrence)));
    ir.process.operations[2].technology.stepdown = through("pin");
    assert_no_process_finding(&ir);

    ir.process.operations[2].technology.stepdown = through("missing");
    assert_error(&ir, "design.occurrence-path-names-occurrence-does-not");

    ir.process.operations[2].technology.stepdown = through("nested");
    assert_error(&ir, "design.occurrence-path-step-not-occurrence-previous");

    ir.process.operations[2].technology.stepdown = None;
    ir.process.parameters[0].owner = ProcessOwner::Tool(id("tool", "1"));
    ir.process.tools[0].nc.number = Some(Dimension::Parameter(reference("pin")));
    assert_no_process_finding(&ir);
    ir.process.tools[0].nc.number = Some(Dimension::Parameter(reference("nested")));
    assert_error(&ir, "design.occurrence-path-step-not-occurrence-previous");
}

/// A path step's `configuration` follows the `ConfigurationRef` rule for the
/// step's prototype (§5.8).
#[test]
fn a_path_steps_configuration_is_one_of_its_prototype() {
    use cadmpeg_ir::design::dimension::{ParamRef, ParameterRef};
    use cadmpeg_ir::design::refs::ConfigurationRef;
    let configured = |configuration: ConfigurationRef| {
        let mut reference = width_through("pin");
        if let ParamRef::Design(ParameterRef {
            through: Some(path),
            ..
        }) = &mut reference
        {
            path.0[0].configuration = Some(configuration);
        }
        let mut ir = document();
        place_pin(&mut ir);
        ir.process.operations[2].technology.stepdown = Some(Dimension::Parameter(reference));
        ir
    };
    let named = cadmpeg_core::text::NonBlankString::new("light").unwrap();
    assert_no_process_finding(&configured(ConfigurationRef::Named(named)));
    assert_error(
        &configured(ConfigurationRef::Local(
            cadmpeg_ir::test_support::design::id("configuration", "base"),
        )),
        "design.configuration-reference-names-no-configuration-prototype",
    );
}

fn face_of(feature: &str) -> TopoName {
    TopoName::Generated {
        kind: NameKind::Face,
        feature: cadmpeg_ir::test_support::design::feature(feature),
        role: None,
        generator: None,
        index: None,
    }
}

fn named(feature: &str, resolved: Option<Vec<EntityRef>>) -> Picked {
    Picked {
        target: PickTarget::Entity(face_of(feature)),
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved,
        resolution: None,
    }
}

fn picking(pick: Picked) -> CadIr {
    let mut ir = document();
    let face = EntityRef::Face(ir.geometry.faces[0].id.clone());
    ir.design.names = NameTable::from(BTreeMap::from([(
        face,
        NameEntry {
            name: Some(face_of("extrude")),
            native: None,
        },
    )]));
    let mut selection = workpiece_selection(Some(0));
    selection.selection = Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick]).unwrap()),
        native: None,
    };
    ir.process.operations[2].geometry[0].source = GeometrySource::Selection(vec![selection]);
    ir
}

#[test]
fn a_process_pick_resolves_in_the_current_geometry_of_its_setup_scope() {
    assert_no_process_finding(&picking(named("extrude", None)));
    assert_finding(
        &picking(named("fillet", None)),
        Severity::Warning,
        "design.entity-pick-name-matches-no-entity",
    );
    let elsewhere = EntityRef::Face(cadmpeg_ir::test_support::design::id("face", "elsewhere"));
    assert_error(
        &picking(named("extrude", Some(vec![elsewhere]))),
        "design.pick-resolved-entity-not-record-anchored",
    );
}

#[test]
fn resolved_process_faces_must_belong_to_the_selected_workpiece() {
    use crate::validate::process::fixture::process_findings;

    let mut ir = document();
    let first_body = ir.geometry.bodies[0].id.clone();
    let face = EntityRef::Face(ir.geometry.faces[0].id.clone());
    let mut other = ir.geometry.bodies[0].clone();
    other.id = cadmpeg_ir::test_support::design::id("body", "other");
    let other_body = other.id.clone();
    ir.geometry.bodies.push(other);
    ir.model.product_definitions[0]
        .bodies
        .push(other_body.clone());
    ir.design.scopes[0].current[0]
        .bodies
        .push(other_body.clone());
    let pick = |body| Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: Some(vec![EntityRef::Body(body)]),
        resolution: None,
    };
    let selection = |body| Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick(body)]).unwrap()),
        native: None,
    };
    ir.process.setups[0].workpieces[0].workpiece = selection(other_body);
    let mut selected = workpiece_selection(Some(0));
    selected.selection = Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![named("extrude", Some(vec![face]))]).unwrap()),
        native: None,
    };
    ir.process.operations[2].geometry[0].source = GeometrySource::Selection(vec![selected]);
    let outside = |ir: &CadIr| {
        process_findings(ir)
            .iter()
            .any(|finding| finding.rule.as_str() == "design.process-pick-outside-workpiece")
    };
    assert!(outside(&ir));
    let GeometrySource::Selection(selections) = &ir.process.operations[2].geometry[0].source else {
        panic!("unexpected branch")
    };
    let source = selections[0].selection.clone();
    ir.process.operations[2].geometry[0].source =
        GeometrySource::Profile(cadmpeg_ir::process::operation::ProfileGeometry {
            workpiece: Some(0),
            plane: cadmpeg_ir::design::construction::Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: None,
                resolved_in: BTreeMap::new(),
            },
            curves: vec![cadmpeg_ir::process::operation::ProfileCurve {
                geometry: None,
                source: Some(source),
            }],
        });
    assert!(outside(&ir));
    let pinned = Anchor::Pinned(cadmpeg_ir::test_support::design::after("extrude"));
    let GeometrySource::Profile(profile) = &mut ir.process.operations[2].geometry[0].source else {
        panic!("unexpected branch")
    };
    profile.curves[0].source.as_mut().unwrap().at = pinned.clone();
    assert!(outside(&ir));
    ir.process.setups[0].workpieces[0].workpiece.at = pinned;
    assert!(outside(&ir));
    ir.process.setups[0].workpieces[0].workpiece = selection(first_body);
    assert!(!outside(&ir));
    ir.process.setups[0].workpieces[0].workpiece.picks = Picks::Unread;
    assert!(!outside(&ir));
}

#[test]
fn a_setup_wcs_pick_resolves_to_an_entity_of_the_selected_workpiece() {
    use crate::validate::process::fixture::process_findings;
    use cadmpeg_ir::design::construction::{Construction, ConstructionInput, InputReference};
    use cadmpeg_ir::process::stock::WcsOrientation;
    use cadmpeg_ir::process::ProcessConstruction;
    use cadmpeg_ir::test_support::process::constant;

    let mut ir = document();
    let first_body = ir.geometry.bodies[0].id.clone();
    let face = EntityRef::Face(ir.geometry.faces[0].id.clone());
    let mut other = ir.geometry.bodies[0].clone();
    other.id = cadmpeg_ir::test_support::design::id("body", "other");
    let other_body = other.id.clone();
    ir.geometry.bodies.push(other);
    ir.model.product_definitions[0]
        .bodies
        .push(other_body.clone());
    ir.design.scopes[0].current[0]
        .bodies
        .push(other_body.clone());
    let body = |id| Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: Some(vec![EntityRef::Body(id)]),
        resolution: None,
    };
    let bodies = |id| Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![body(id)]).unwrap()),
        native: None,
    };
    ir.process.setups[0].workpieces[0].workpiece = bodies(other_body.clone());
    let face_pick = named("extrude", Some(vec![face]));
    let frame = |workpiece| ProcessConstruction {
        workpiece,
        construction: Construction {
            inputs: vec![ConstructionInput {
                role: None,
                reference: Some(InputReference::Picks(Selection {
                    at: Anchor::Current,
                    picks: Picks::Named(Members::new(vec![face_pick.clone()]).unwrap()),
                    native: None,
                })),
                value: None,
                reversed: None,
            }],
            after: Vec::new(),
            solution: None,
            mode: None,
            resolved: None,
            resolved_in: BTreeMap::new(),
        },
    };
    ir.process.setups[0].wcs.orientation = Some(constant(WcsOrientation::Frame(frame(Some(0)))));
    let outside = |ir: &CadIr| {
        process_findings(ir)
            .iter()
            .any(|finding| finding.rule.as_str() == "design.process-pick-outside-workpiece")
    };
    assert!(outside(&ir));
    ir.process.setups[0].workpieces[0].workpiece.picks = Picks::Unread;
    assert!(!outside(&ir));
    ir.process.setups[0].workpieces[0].workpiece = bodies(first_body);
    assert!(!outside(&ir));
    ir.process.setups[0].wcs.orientation = Some(constant(WcsOrientation::Frame(frame(None))));
    ir.process.setups[0].workpieces[0].workpiece = bodies(other_body.clone());
    assert!(!outside(&ir));
}

#[test]
fn names_can_establish_that_a_pick_is_outside_the_workpiece() {
    use crate::validate::process::fixture::process_findings;

    let mut ir = picking(named("extrude", None));
    let mut other = ir.geometry.bodies[0].clone();
    other.id = cadmpeg_ir::test_support::design::id("body", "other");
    let other_body = other.id.clone();
    ir.geometry.bodies.push(other);
    ir.model.product_definitions[0]
        .bodies
        .push(other_body.clone());
    ir.design.scopes[0].current[0]
        .bodies
        .push(other_body.clone());
    let body_name = TopoName::Generated {
        kind: NameKind::Body,
        feature: cadmpeg_ir::test_support::design::feature("fillet"),
        role: None,
        generator: None,
        index: None,
    };
    ir.design.names = NameTable::from(BTreeMap::from([
        (
            EntityRef::Face(ir.geometry.faces[0].id.clone()),
            NameEntry {
                name: Some(face_of("extrude")),
                native: None,
            },
        ),
        (
            EntityRef::Body(other_body),
            NameEntry {
                name: Some(body_name.clone()),
                native: None,
            },
        ),
    ]));
    ir.process.setups[0].workpieces[0].workpiece = Selection {
        at: Anchor::Current,
        picks: Picks::Named(
            Members::new(vec![Picked {
                target: PickTarget::Entity(body_name),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            }])
            .unwrap(),
        ),
        native: None,
    };
    let findings = process_findings(&ir);
    assert!(
        findings
            .iter()
            .any(|finding| finding.rule.as_str() == "design.process-pick-outside-workpiece"),
        "{findings:?}"
    );
}

fn asserts_rule(ir: &CadIr, rule: &str) {
    let findings = crate::validate::process::fixture::process_findings(ir);
    assert!(
        findings.iter().any(|finding| finding.rule.as_str() == rule
            && finding.severity == cadmpeg_ir::report::Severity::Error),
        "{findings:#?}"
    );
}

fn body_selection(body: cadmpeg_ir::ids::BodyId) -> SetSelection {
    Selection {
        at: Anchor::Current,
        picks: Picks::Named(
            Members::new(vec![Picked {
                target: PickTarget::Native { within: None },
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: Some(vec![EntityRef::Body(body)]),
                resolution: None,
            }])
            .unwrap(),
        ),
        native: None,
    }
}

fn shared_feature(first: impl Fn(&CadIr) -> cadmpeg_ir::ids::BodyId, second_body: bool) -> CadIr {
    let mut ir = document();
    let first_body = ir.geometry.bodies[0].id.clone();
    if second_body {
        let mut other = ir.geometry.bodies[0].clone();
        other.id = cadmpeg_ir::test_support::design::id("body", "other");
        let other_body = other.id.clone();
        ir.geometry.bodies.push(other);
        ir.model.product_definitions[0]
            .bodies
            .push(other_body.clone());
        ir.design.scopes[0].current[0].bodies.push(other_body);
    }
    ir.process.features[0].geometry = vec![ProcessGeometry {
        role: GeometryRole::Machine,
        source: GeometrySource::Selection(vec![workpiece_selection(Some(0))]),
        slot: None,
        combine: None,
    }];
    let mut operation = ir.process.operations[2].clone();
    operation.id = id("operation", "second");
    operation.geometry.clear();
    operation.heights.clear();
    operation.groups.clear();
    operation.tooling = None;
    ir.process.operations.push(operation);
    let mut setup = ir.process.setups[0].clone();
    setup.id = id("setup", "2");
    setup.steps = vec![Step::Operation(id("operation", "second"))];
    setup.machine = None;
    ir.process.setups[0].workpieces[0].workpiece = body_selection(first(&ir));
    setup.workpieces[0].workpiece = body_selection(first_body);
    ir.process.setups.push(setup);
    ir
}

#[test]
fn setups_that_share_a_machining_feature_list_the_same_workpiece() {
    let same = shared_feature(|ir| ir.geometry.bodies[0].id.clone(), true);
    assert_no_process_finding(&same);

    let mut different = shared_feature(|ir| ir.geometry.bodies[1].id.clone(), true);
    asserts_rule(&different, "process.setups-list-different-workpieces");
    different.process.setups[1].workpieces[0].workpiece = unread_selection();
    assert_no_process_finding(&different);
}

fn unread_selection() -> SetSelection {
    Selection {
        at: Anchor::Current,
        picks: Picks::Unread,
        native: None,
    }
}

#[test]
fn a_name_that_matches_inside_and_outside_reports_the_outside_body() {
    use crate::validate::process::fixture::process_findings;

    let mut ir = document();
    let first_body = ir.geometry.bodies[0].id.clone();
    let mut other = ir.geometry.bodies[0].clone();
    other.id = cadmpeg_ir::test_support::design::id("body", "other");
    let other_body = other.id.clone();
    ir.geometry.bodies.push(other);
    ir.model.product_definitions[0]
        .bodies
        .push(other_body.clone());
    ir.design.scopes[0].current[0]
        .bodies
        .push(other_body.clone());
    let body_name = TopoName::Generated {
        kind: NameKind::Body,
        feature: cadmpeg_ir::test_support::design::feature("extrude"),
        role: None,
        generator: None,
        index: None,
    };
    ir.design.names = NameTable::from(BTreeMap::from([
        (
            EntityRef::Body(first_body.clone()),
            NameEntry {
                name: Some(body_name.clone()),
                native: None,
            },
        ),
        (
            EntityRef::Body(other_body.clone()),
            NameEntry {
                name: Some(body_name.clone()),
                native: None,
            },
        ),
    ]));
    ir.process.setups[0].workpieces[0].workpiece = body_selection(first_body);
    let mut selected = workpiece_selection(Some(0));
    selected.selection = Selection {
        at: Anchor::Current,
        picks: Picks::Named(
            Members::new(vec![Picked {
                target: PickTarget::Entity(body_name),
                context: None,
                native: None,
                domain: None,
                witness: None,
                resolved: None,
                resolution: None,
            }])
            .unwrap(),
        ),
        native: None,
    };
    ir.process.operations[2].geometry[0].source = GeometrySource::Selection(vec![selected]);
    let findings = process_findings(&ir);
    assert!(
        findings.iter().any(|finding| {
            finding.rule.as_str() == "design.process-pick-outside-workpiece"
                && finding.message.contains(other_body.as_str())
        }),
        "{findings:#?}"
    );
}
