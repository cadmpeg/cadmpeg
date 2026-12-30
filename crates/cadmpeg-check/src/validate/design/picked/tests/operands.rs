// SPDX-License-Identifier: Apache-2.0
//! The operand rules on the fixture cube: piece picks, mate connectors,
//! federation seeds, and break-corner edges.

use crate::validate::design::fixture::occurrence_path;
use cadmpeg_ir::test_support::unsolved_construction;
use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;

use cadmpeg_ir::design::configuration::{Arrangement, FeatureStateOverride, Overrides};
use cadmpeg_ir::test_support::design::{feature, id};

use super::{body, bottom, current, edge, face, positive, ruled, sheet, turn_body, with};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::{AssemblyContext, ContextEffect};
use cadmpeg_ir::design::ops::body::{
    BodyMate, Kept, Split, SplitMode, SplitTool, TransformBodies, TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::shared::{JointConnector, JointKind};
use cadmpeg_ir::design::ops::sheet_metal::{CornerBreak, SheetMetalKind};
use cadmpeg_ir::design::ops::surface::Knit;
use cadmpeg_ir::design::options::SheetOutput;
use cadmpeg_ir::design::refs::{ConfigurationRef, EntityRef};
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, MemberOrder, Members, OccurrencePath, PathStep, PickContext, PickTarget,
    Picked, Picks, Selection, StepRef,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::BodyId;

fn side(ir: &CadIr) -> usize {
    (bottom(ir) + 1) % ir.geometry.faces.len()
}

#[test]
fn a_split_piece_pick_lies_in_the_split_targets() {
    let split = |ir: &CadIr, piece: usize| {
        FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
            targets: Some(current(vec![face(ir, bottom(ir))])),
            tools: SplitTool::Plane(Box::new(unsolved_construction())),
            method: None,
            kept: Some(Kept::Pieces {
                keep: Some(Box::new(current(vec![face(ir, piece)]))),
                remove: None,
            }),
        })))
    };
    let rule = "design.piece-pick-outside-split-operands";
    let mut ir = cadmpeg_ir::test_support::design::document();
    with(&mut ir, |ir| split(ir, bottom(ir)));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| split(ir, side(ir)));
    assert_eq!(ruled(&ir, rule).len(), 1);
}

fn component(context: Option<PickContext>) -> Picked {
    Picked {
        context,
        ..Picked::new(PickTarget::Component)
    }
}

fn named<O: MemberOrder>(picks: Vec<Picked>) -> Selection<O> {
    Selection::new(Anchor::Current, Picks::Named(Members::new(picks).unwrap()))
}

fn under<O: MemberOrder>(
    path: &[&str],
    context: fn(OccurrencePath) -> PickContext,
) -> Selection<O> {
    named(vec![component(Some(context(occurrence_path(path))))])
}

#[test]
fn a_piece_pick_under_no_participant_is_reported_once() {
    let split = |piece: &[&str]| {
        FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
            targets: None,
            tools: SplitTool::Plane(Box::new(unsolved_construction())),
            method: None,
            kept: Some(Kept::Pieces {
                keep: None,
                remove: Some(Box::new(under(piece, PickContext::Occurrence))),
            }),
        })))
    };
    let participant = "design.piece-pick-targets-entity-no-participant";
    let operands = "design.piece-pick-outside-split-operands";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.assembly = Some(AssemblyContext {
        participants: BTreeMap::from([(
            Some(ContextEffect::Definitions),
            under(&["a"], PickContext::Occurrence),
        )]),
        ..AssemblyContext::new()
    });
    with(&mut ir, |_| split(&["a", "c"]));
    assert!(ruled(&ir, participant).is_empty());
    assert!(ruled(&ir, operands).is_empty());
    with(&mut ir, |_| split(&["b"]));
    assert_eq!(ruled(&ir, participant).len(), 1);
    assert!(ruled(&ir, operands).is_empty());
}

/// §5.8: an `InContext` piece pick runs from its assembly, and `own` places
/// the owner's definition there, so a participant's path from the owner lies
/// under `own`.
#[test]
fn an_in_context_piece_pick_is_read_through_its_own_place_in_the_assembly() {
    let in_context = |target| PickContext::InContext {
        assembly: DefinitionRef::new(id("definition", "assembly")),
        own: Some(OccurrencePath(vec![PathStep::new(StepRef::Occurrence(
            id("occurrence", "p"),
        ))])),
        target: Some(target),
    };
    let split = |piece: &[&str]| {
        FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
            targets: None,
            tools: SplitTool::Plane(Box::new(unsolved_construction())),
            method: None,
            kept: Some(Kept::Pieces {
                keep: Some(Box::new(under(piece, in_context))),
                remove: None,
            }),
        })))
    };
    let participant = "design.piece-pick-targets-entity-no-participant";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.assembly = Some(AssemblyContext {
        participants: BTreeMap::from([(
            Some(ContextEffect::Definitions),
            under(&["a"], PickContext::Occurrence),
        )]),
        ..AssemblyContext::new()
    });
    with(&mut ir, |_| split(&["p", "a", "c"]));
    assert!(ruled(&ir, participant).is_empty());
    with(&mut ir, |_| split(&["p", "b"]));
    assert_eq!(ruled(&ir, participant).len(), 1);
    with(&mut ir, |_| split(&["a", "c"]));
    assert_eq!(ruled(&ir, participant).len(), 1);
}

#[test]
fn a_piece_pick_is_judged_by_its_occurrences_against_every_participant() {
    let split = |piece: Selection<_>| {
        FeatureOperation::Split(Box::new(Split::new(SplitMode::ByTools {
            targets: None,
            tools: SplitTool::Plane(Box::new(unsolved_construction())),
            method: None,
            kept: Some(Kept::Pieces {
                keep: Some(Box::new(piece)),
                remove: None,
            }),
        })))
    };
    let participants = |extra: Vec<Picked>| {
        let mut picks = vec![component(Some(PickContext::Occurrence(occurrence_path(
            &["a"],
        ))))];
        picks.extend(extra);
        Some(AssemblyContext {
            participants: BTreeMap::from([(Some(ContextEffect::Definitions), named(picks))]),
            ..AssemblyContext::new()
        })
    };
    let rule = "design.piece-pick-targets-entity-no-participant";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[0].definition.assembly = participants(Vec::new());
    let mut variant = occurrence_path(&["a", "c"]);
    let large = NonBlankString::new("large").unwrap();
    variant.0[0].configuration = Some(ConfigurationRef::Named(large));
    let variant = component(Some(PickContext::Occurrence(variant)));
    with(&mut ir, |_| split(named(vec![variant])));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |_| split(under(&["b"], PickContext::Occurrence)));
    assert_eq!(ruled(&ir, rule).len(), 1);
    let definition = PickContext::Definition(DefinitionRef::new(id("definition", "part")));
    for unrooted in [Some(definition), None] {
        ir.design.features[0].definition.assembly = participants(vec![component(unrooted)]);
        assert!(ruled(&ir, rule).is_empty());
    }
}

#[test]
fn a_constrained_mate_first_connector_picks_a_moved_body() {
    let transform = |ir: &CadIr, moved: EntityRef, kind: JointKind| {
        let connector = || JointConnector::Entity(current(vec![face(ir, bottom(ir))]));
        FeatureOperation::TransformBodies(Box::new(TransformBodies::new(
            current(vec![moved]),
            Transformation {
                steps: vec![TransformStep::Constrained {
                    mates: vec![BodyMate::new([connector(), connector()], kind)],
                }],
                ..Transformation::new()
            },
        )))
    };
    let rule = "design.constrained-mate-connector-off-moved-body";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let mut other = ir.geometry.bodies[0].clone();
    other.id = BodyId::try_from(format!("{}-other", other.id.as_str())).unwrap();
    let moved = EntityRef::Body(other.id.clone());
    ir.design.scopes[0].current[0].bodies.push(other.id.clone());
    let part = ir.model.product_definitions.last_mut().unwrap();
    part.bodies.push(other.id.clone());
    ir.geometry.bodies.push(other);
    let coincident = || JointKind::Coincident { offset: None };
    with(&mut ir, |ir| transform(ir, body(ir), coincident()));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| transform(ir, moved.clone(), coincident()));
    assert_eq!(ruled(&ir, rule).len(), 1);
    let native = JointKind::Native(NonBlankString::new("test:mate").unwrap());
    with(&mut ir, |ir| transform(ir, moved.clone(), native));
    assert!(ruled(&ir, rule).is_empty());
}

#[test]
fn a_federation_seed_is_an_element_of_the_knit() {
    let knit = |ir: &CadIr, seed: usize| {
        FeatureOperation::Knit(Box::new(Knit {
            federation: Some(current(vec![face(ir, seed)])),
            ..Knit::new(current(vec![face(ir, bottom(ir))]), SheetOutput::new())
        }))
    };
    let rule = "design.federation-seed-outside-knit-elements";
    let mut ir = cadmpeg_ir::test_support::design::document();
    with(&mut ir, |ir| knit(ir, bottom(ir)));
    assert!(ruled(&ir, rule).is_empty());
    with(&mut ir, |ir| knit(ir, side(ir)));
    assert_eq!(ruled(&ir, rule).len(), 1);
}

fn input<O: MemberOrder>(mut selection: Selection<O>) -> Selection<O> {
    selection.at = Anchor::Input;
    selection
}

#[test]
fn a_break_corner_edge_is_no_shorter_than_the_sheet() {
    let rule = "design.break-corner-edge-shorter-than-sheet";
    let mut ir = cadmpeg_ir::test_support::design::document();
    let corner = sheet(SheetMetalKind::BreakCorner {
        corners: input(current(vec![edge(&ir, 0)])),
        size: Some(positive(0.5)),
        shape: CornerBreak::Chamfer,
    });
    ir.design.features[1].definition.operation = corner;
    for (thickness, found) in [(0.1, 0), (100.0, 1)] {
        with(&mut ir, |_| {
            sheet(SheetMetalKind::Wall {
                profile: current(Vec::new()),
                thickness: Some(positive(thickness)),
                side: None,
                rule: None,
            })
        });
        assert_eq!(ruled(&ir, rule).len(), found, "thickness {thickness}");
    }
    with(&mut ir, |_| {
        FeatureOperation::unresolved(cadmpeg_ir::design::feature::OperationFamily::Extrude)
    });
    assert!(ruled(&ir, rule).is_empty());
}

#[test]
fn a_break_corner_reads_the_sheet_of_its_state_configuration() {
    let rule = "design.break-corner-edge-shorter-than-sheet";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[1].definition.operation = sheet(SheetMetalKind::BreakCorner {
        corners: input(current(vec![edge(&ir, 0)])),
        size: Some(positive(0.5)),
        shape: CornerBreak::Chamfer,
    });
    let wall = |thickness| {
        sheet(SheetMetalKind::Wall {
            profile: current(Vec::new()),
            thickness: Some(positive(thickness)),
            side: None,
            rule: None,
        })
    };
    with(&mut ir, |_| wall(0.1));
    assert!(ruled(&ir, rule).is_empty());
    let mut thick = ir.design.features[0].definition.clone();
    thick.operation = wall(100.0);
    ir.design.configurations[0].overrides.features.insert(
        cadmpeg_ir::test_support::design::feature("extrude"),
        cadmpeg_ir::design::configuration::FeatureStateOverride {
            definition: Some(thick),
            ..cadmpeg_ir::design::configuration::FeatureStateOverride::new()
        },
    );
    assert_eq!(ruled(&ir, rule).len(), 1);
}

#[test]
fn a_break_corner_reads_the_sheet_of_an_arrangement() {
    let rule = "design.break-corner-edge-shorter-than-sheet";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[1].definition.operation = sheet(SheetMetalKind::BreakCorner {
        corners: input(current(vec![edge(&ir, 0)])),
        size: Some(positive(0.5)),
        shape: CornerBreak::Chamfer,
    });
    let wall = |thickness| {
        sheet(SheetMetalKind::Wall {
            profile: current(Vec::new()),
            thickness: Some(positive(thickness)),
            side: None,
            rule: None,
        })
    };
    with(&mut ir, |_| wall(0.1));
    assert!(ruled(&ir, rule).is_empty());
    let mut thick = ir.design.features[0].definition.clone();
    thick.operation = wall(100.0);
    let mut overrides = Overrides::default();
    overrides.features.insert(
        feature("extrude"),
        FeatureStateOverride {
            definition: Some(thick),
            ..FeatureStateOverride::new()
        },
    );
    ir.design.arrangements.push(Arrangement::new(
        id("arrangement", "display"),
        id("definition", "part"),
        overrides,
    ));
    assert_eq!(ruled(&ir, rule).len(), 1);
    ir.design.arrangements[0].overrides.features.insert(
        ir.design.features[1].id.clone(),
        FeatureStateOverride {
            suppressed: Some(true),
            ..FeatureStateOverride::new()
        },
    );
    assert!(ruled(&ir, rule).is_empty());
}

#[test]
fn a_break_corner_edge_of_a_placed_body_is_no_shorter_than_the_sheet() {
    let rule = "design.break-corner-edge-shorter-than-sheet";
    let mut ir = cadmpeg_ir::test_support::design::document();
    ir.design.features[1].definition.operation = sheet(SheetMetalKind::BreakCorner {
        corners: input(current(vec![edge(&ir, 0)])),
        size: Some(positive(0.5)),
        shape: CornerBreak::Chamfer,
    });
    turn_body(&mut ir);
    for (thickness, found) in [(0.1, 0), (100.0, 1)] {
        with(&mut ir, |_| {
            sheet(SheetMetalKind::Wall {
                profile: current(Vec::new()),
                thickness: Some(positive(thickness)),
                side: None,
                rule: None,
            })
        });
        assert_eq!(ruled(&ir, rule).len(), found, "thickness {thickness}");
    }
}
