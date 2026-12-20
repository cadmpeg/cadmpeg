// SPDX-License-Identifier: Apache-2.0
//! The design records that each output of an encode set holds (§3.4).

use std::collections::{BTreeMap, BTreeSet};

use super::{definition_id, ids_of, two_file_document, two_names, unheld, PlannedDocuments};
use crate::codec::write::{EncodeInput, Encoder, Outputs};
use crate::design::configuration::{Arrangement, DesignConfiguration, Overrides, Publication};
use crate::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use crate::design::evaluation::{Evaluation, EvaluationStatus};
use crate::design::feature::{Feature, FeatureOperation, OperationFamily};
use crate::design::ops::sheet_metal::{BendSpec, SheetMetalRule};
use crate::design::ops::sketch::{
    EntityDefinition, Operand, Planar, PlanarCurve, Sketch, SketchConstraint, SketchEntity,
    SketchPlane, SketchRelation, SketchSolve, Spatial, SpatialCurve, SpatialSketch,
};
use crate::design::parameter::{DesignParameter, ParameterOwner};
use crate::design::program::{ParameterProgram, ProgramBody};
use crate::design::refs::{Evaluated, Member, Position};
use crate::design::scope::DesignScope;
use crate::design::spreadsheet::Spreadsheet;
use crate::design::units::{Quantity, ValueKind};
use crate::document::{ArenaHome, ArenaName};
use crate::validate::design::fixture::{id, parameter, unresolved};
use crate::CadIr;

const SOLVE: SketchSolve = SketchSolve {
    state: None,
    status: EvaluationStatus::Current,
};

/// The scope of the definition `key`, whose root container holds `members`.
pub(super) fn add_scope(ir: &mut CadIr, key: &str, members: Vec<Member>) {
    ir.design.scopes.push(DesignScope {
        definition: definition_id(key),
        roots: vec![id("container", key)],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::new(),
        unstated: None,
    });
    ir.design.containers.push(Container::Ordered {
        name: None,
        id: id("container", key),
        kind: OrderedKind::Timeline,
        members,
        folders: Vec::new(),
        rollback: Some(Rollback::End),
        placement: None,
    });
}

fn operation(key: &str, operation: FeatureOperation) -> Feature {
    let mut feature = unresolved(key, OperationFamily::Extrude);
    feature.definition.operation = operation;
    feature
}

pub(super) fn feature(key: &str) -> Member {
    Member::Feature(id("feature", key))
}

/// The sketch `key` of the feature `owner`.
fn sketch(key: &str, owner: &str) -> Sketch {
    Sketch {
        loops: Vec::new(),
        id: id("sketch", key),
        owner: id("feature", owner),
        name: None,
        plane: SketchPlane::Block,
        origin: None,
        solve: SOLVE,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    }
}

/// One feature of the definition `key` with a planar sketch, one with a
/// spatial sketch, and one with a sheet in a container of its own.
fn add_features(ir: &mut CadIr, key: &str) {
    let name = |of: &str| format!("{key}-{of}");
    let [planar, spatial, sheet] = ["planar", "spatial", "sheet"].map(name);
    add_scope(
        ir,
        key,
        vec![
            feature(&planar),
            feature(&spatial),
            Member::Container(id("container", &sheet)),
        ],
    );
    let design = &mut ir.design;
    design.containers.push(Container::Unordered {
        name: None,
        id: id("container", &sheet),
        kind: UnorderedKind::Group,
        members: [feature(&sheet)].into(),
    });
    design.features.extend([
        operation(&planar, FeatureOperation::Sketch(id("sketch", key))),
        operation(
            &spatial,
            FeatureOperation::SpatialSketch(id("spatial-sketch", key)),
        ),
        operation(
            &sheet,
            FeatureOperation::Spreadsheet(id("spreadsheet", key)),
        ),
    ]);
    design.spreadsheets.push(
        Spreadsheet::new(
            id("spreadsheet", key),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            None,
        )
        .unwrap(),
    );
    design.sketches.push(sketch(key, &planar));
    design.spatial_sketches.push(SpatialSketch {
        id: id("spatial-sketch", key),
        owner: id("feature", &spatial),
        name: None,
        solve: SOLVE,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    design.sketch_entities.push(SketchEntity::<Planar> {
        id: id("sketch-entity", key),
        sketch: id("sketch", key),
        definition: EntityDefinition::Free(PlanarCurve::Point(
            crate::units::FinitePoint2::new(crate::math::Point2::new(1.0, 2.0)).unwrap(),
        )),
        roles: Vec::new(),
        construction: None,
        centerline: None,
        native: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    design
        .spatial_sketch_entities
        .push(SketchEntity::<Spatial> {
            id: id("spatial-sketch-entity", key),
            sketch: id("spatial-sketch", key),
            definition: EntityDefinition::Free(SpatialCurve::Point(
                crate::units::FinitePoint3::ZERO,
            )),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
    design.sketch_constraints.push(SketchConstraint::<Planar> {
        id: id("sketch-constraint", key),
        sketch: id("sketch", key),
        relation: SketchRelation::Fixed {
            of: Operand::Entity(id("sketch-entity", key)),
        },
        name: None,
        active: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    design
        .spatial_sketch_constraints
        .push(SketchConstraint::<Spatial> {
            id: id("spatial-sketch-constraint", key),
            sketch: id("spatial-sketch", key),
            relation: SketchRelation::Fixed {
                of: Operand::Entity(id("spatial-sketch-entity", key)),
            },
            name: None,
            active: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
            native_ref: None,
        });
}

/// The records of the definition `key` that name their scope.
fn add_scoped(ir: &mut CadIr, key: &str) {
    let design = &mut ir.design;
    design.parameters.push(DesignParameter {
        scope: definition_id(key),
        owner: Some(ParameterOwner::Feature(id(
            "feature",
            &format!("{key}-planar"),
        ))),
        ..parameter(key, ValueKind::Quantity(Quantity::LENGTH))
    });
    design.sheet_metal_rules.push(SheetMetalRule {
        id: id("sheet-metal-rule", key),
        scope: definition_id(key),
        name: None,
        thickness: None,
        bend: BendSpec {
            radius: None,
            radius_side: None,
            relief: None,
        },
        allowance: None,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
        native_ref: None,
    });
    design.programs.push(ParameterProgram {
        id: id("program", key),
        scope: definition_id(key),
        owner: None,
        stage: None,
        name: None,
        body: ProgramBody::Neutral(Vec::new()),
    });
    design.configurations.push(DesignConfiguration {
        id: id("configuration", key),
        scope: definition_id(key),
        name: None,
        position: None,
        parent: None,
        comment: None,
        overrides: Overrides::default(),
        active_arrangements: BTreeSet::new(),
        materials: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    design.arrangements.push(Arrangement {
        id: id("arrangement", key),
        scope: definition_id(key),
        name: None,
        kind: None,
        configuration: None,
        overrides: Overrides::default(),
        appearances: Vec::new(),
        moves: Vec::new(),
        nested: Vec::new(),
        native_ref: None,
        unstated: None,
    });
    design.publications.push(Publication {
        id: id("publication", key),
        scope: definition_id(key),
        name: cadmpeg_core::nonblank_literal!("Entry"),
        target: None,
    });
    design.evaluations.push(Evaluation {
        id: id("evaluation", key),
        scope: definition_id(key),
        configuration: None,
        of: Evaluated::State(Position::Start(id("container", key))),
        status: EvaluationStatus::Stale,
        content: None,
        native_ref: None,
    });
}

/// The documents that the outputs of `ir` hold, root first, with the
/// `export:record.unheld` losses.
fn outputs(ir: &CadIr) -> (Vec<CadIr>, Vec<String>) {
    let names = two_names();
    let planned = PlannedDocuments::default();
    let plan = planned
        .plan(EncodeInput::new(ir, None).with_outputs(Outputs::Named(&names)))
        .unwrap();
    let lost = unheld(plan.report())
        .into_iter()
        .map(str::to_owned)
        .collect();
    (planned.0.into_inner().unwrap(), lost)
}

/// Each output holds the design records of its own scope, in every arena of
/// the design, and no output drops or cuts one.
#[test]
fn a_design_record_is_held_by_the_output_of_its_scope() {
    let mut ir = two_file_document();
    for key in ["root", "part"] {
        add_features(&mut ir, key);
        add_scoped(&mut ir, key);
    }
    let (documents, lost) = outputs(&ir);
    let held = |document: &CadIr, key: &str| {
        ArenaName::ALL
            .iter()
            .filter(|arena| arena.home() == ArenaHome::Design)
            .map(|arena| {
                let ids = ids_of(document, arena.as_str());
                (
                    arena.as_str(),
                    ids.iter().any(|id| id.contains(&format!("#{key}"))),
                )
            })
            .filter_map(|(arena, held)| held.then_some(arena))
            .collect::<Vec<_>>()
    };
    let every = ArenaName::ALL
        .iter()
        .filter(|arena| arena.home() == ArenaHome::Design)
        .map(|arena| arena.as_str())
        .collect::<Vec<_>>();
    let none: &[&str] = &[];
    assert_eq!(held(&documents[0], "root"), every);
    assert_eq!(held(&documents[0], "part"), none);
    assert_eq!(held(&documents[1], "root"), none);
    assert_eq!(held(&documents[1], "part"), every);
    assert_eq!(lost, Vec::<String>::new());
}

/// A history that lists features under two `File` definitions is not split:
/// the output of the scope's definition holds both features, and the output
/// of the definition that a feature is listed under holds neither.
#[test]
fn a_history_that_spans_two_files_is_held_whole_by_the_output_of_its_scope() {
    let mut ir = two_file_document();
    add_scope(&mut ir, "root", vec![feature("own"), feature("listed")]);
    ir.design.features.extend(
        [("own", "root"), ("listed", "part")].map(|(key, component)| Feature {
            component: Some(definition_id(component)),
            ..unresolved(key, OperationFamily::Extrude)
        }),
    );
    let (documents, lost) = outputs(&ir);
    let held = &documents[0].design;
    assert_eq!(
        held.features
            .iter()
            .map(|feature| (feature.id.as_str(), feature.component.clone()))
            .collect::<BTreeMap<_, _>>(),
        BTreeMap::from([
            ("test:design:feature#own", Some(definition_id("root"))),
            ("test:design:feature#listed", Some(definition_id("part"))),
        ])
    );
    let Container::Ordered { members, .. } = &held.containers[0] else {
        panic!("the history is ordered: {:?}", held.containers)
    };
    assert_eq!(members, &[feature("own"), feature("listed")]);
    assert!(documents[1].design.is_empty(), "{:?}", documents[1].design);
    assert_eq!(lost, Vec::<String>::new());
}

/// A stale state of the scope `scope`, after the feature `feature`.
pub(super) fn state_after(key: &str, scope: &str, after: &str) -> Evaluation {
    Evaluation {
        id: id("evaluation", key),
        scope: definition_id(scope),
        configuration: None,
        of: Evaluated::State(Position::After(feature(after))),
        status: EvaluationStatus::Stale,
        content: None,
        native_ref: None,
    }
}

/// A sketch feature that no container holds and its sketch.
fn add_unplaced_sketch(ir: &mut CadIr, key: &str) {
    ir.design
        .features
        .push(operation(key, FeatureOperation::Sketch(id("sketch", key))));
    ir.design.sketches.push(sketch(key, key));
}

/// A feature that no container holds, with its sketch, is of no scope: the
/// root output holds both, and another output only where a record it holds
/// names them.
#[test]
fn a_design_record_of_no_scope_is_held_by_the_root_output_and_where_it_is_named() {
    let mut ir = two_file_document();
    add_unplaced_sketch(&mut ir, "loose");
    add_unplaced_sketch(&mut ir, "shared");
    add_scope(&mut ir, "root", Vec::new());
    add_scope(&mut ir, "part", vec![feature("part")]);
    ir.design.features.push(operation(
        "part",
        FeatureOperation::Sketch(id("sketch", "shared")),
    ));
    let (documents, lost) = outputs(&ir);
    let held = |document: &CadIr| {
        ["design.features", "design.sketches"]
            .map(|arena| BTreeSet::from_iter(ids_of(document, arena)))
    };
    let ids = |kind: &str, keys: &[&str]| {
        keys.iter()
            .map(|key| format!("test:design:{kind}#{key}"))
            .collect::<BTreeSet<_>>()
    };
    assert_eq!(
        held(&documents[0]),
        [
            ids("feature", &["loose", "shared"]),
            ids("sketch", &["loose", "shared"]),
        ]
    );
    assert_eq!(
        held(&documents[1]),
        [
            ids("feature", &["part", "shared"]),
            ids("sketch", &["shared"]),
        ]
    );
    assert_eq!(lost, Vec::<String>::new());
}

/// A record of the root's scope that cannot stand without a record of the
/// part's scope is dropped, and a feature of no scope that names one is kept
/// with its operation unresolved; the report charges both.
#[test]
fn a_design_record_that_needs_one_of_another_scope_is_charged() {
    let mut ir = two_file_document();
    add_features(&mut ir, "part");
    add_scope(&mut ir, "root", Vec::new());
    ir.design
        .evaluations
        .push(state_after("rootdep", "root", "part-planar"));
    ir.design.features.push(operation(
        "asm",
        FeatureOperation::Sketch(id("sketch", "part")),
    ));
    let (documents, lost) = outputs(&ir);
    assert_eq!(
        ids_of(&documents[0], "design.features"),
        ["test:design:feature#asm"]
    );
    assert!(matches!(
        documents[0].design.features[0].definition.operation,
        FeatureOperation::Unresolved { .. }
    ));
    assert_eq!(
        ids_of(&documents[0], "design.evaluations"),
        Vec::<String>::new()
    );
    let [dropped, partial] = &lost[..] else {
        panic!("two record.unheld losses: {lost:?}")
    };
    assert!(
        dropped.ends_with(
            "(1): test:design:evaluation#rootdep from \"assembly.out\" needs \
             test:design:feature#part-planar of \"part.out\""
        ),
        "{dropped}"
    );
    assert!(
        partial.ends_with(
            "(1): test:design:feature#asm in \"assembly.out\" needs \
             test:design:sketch#part of \"part.out\""
        ),
        "{partial}"
    );
}
