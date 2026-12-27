// SPDX-License-Identifier: Apache-2.0
//! The links of a component pattern's chain layout: distinct pins on the
//! geometry of the pattern's seeds.

use crate::validate::design::fixture::occurrence_path;
use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;

use super::{
    assert_finding, assert_no_finding, entity, id, named, pick, unsolved_construction, with,
};
use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput, InputReference};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::NameKind;
use cadmpeg_ir::design::ops::assembly::ComponentPattern;
use cadmpeg_ir::design::ops::shared::{ChainLayout, ChainLink, ChainLinks, PatternLayout};
use cadmpeg_ir::design::selection::{DefinitionRef, PickContext, PickTarget, Picked};

fn under(mut picked: Picked, keys: &[&str]) -> Picked {
    picked.context = Some(PickContext::Occurrence(occurrence_path(keys)));
    picked
}

fn pin(path: &[&str]) -> Construction<kinds::Axis> {
    through(under(entity(NameKind::Edge, 1), path))
}

fn through(picked: Picked) -> Construction<kinds::Axis> {
    Construction {
        inputs: vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(named(vec![picked]))),
            value: None,
            reversed: None,
        }],
        ..unsolved_construction()
    }
}

fn chain(links: ChainLinks) -> FeatureOperation {
    FeatureOperation::ComponentPattern(Box::new(ComponentPattern {
        seeds: named(vec![under(pick(PickTarget::Component), &["a"])]),
        layout: PatternLayout::Chain(ChainLayout {
            path: named(Vec::new()),
            links,
        }),
        instances: Vec::new(),
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    }))
}

#[test]
fn chain_pins_are_two_axes_of_a_seed() {
    let one = "design.chain-link-pins-one-axis";
    let off = "design.chain-link-pin-off-seeds";
    let links = |pins| ChainLinks::Connected(vec![ChainLink { pins }]);
    let ir = with(chain(links([pin(&["a"]), pin(&["a", "c"])])));
    assert_no_finding(&ir, one);
    assert_no_finding(&ir, off);
    assert_finding(&with(chain(links([pin(&["a"]), pin(&["a"])]))), one);
    assert_finding(&with(chain(links([pin(&["a"]), pin(&["b"])]))), off);
    let native = |path: &[&str]| ChainLinks::Native {
        kind: NonBlankString::new("test:chain").unwrap(),
        picks: named(vec![under(pick(PickTarget::Component), path)]),
    };
    let off = "design.chain-native-picks-off-seeds";
    assert_no_finding(&with(chain(native(&["a", "c"]))), off);
    assert_finding(&with(chain(native(&["b"]))), off);
}

/// §5.8: an `InContext` target runs from the assembly, and `own` is the
/// owner's place in it, so a seed's path from the owner lies under `own`.
#[test]
fn an_in_context_pin_is_judged_through_its_own_place_in_the_assembly() {
    let off = "design.chain-link-pin-off-seeds";
    let in_context = |own: Option<&[&str]>, keys: &[&str]| {
        let mut picked = entity(NameKind::Edge, 1);
        picked.context = Some(PickContext::InContext {
            assembly: DefinitionRef {
                definition: id("definition", "assembly"),
                configuration: None,
            },
            own: own.map(occurrence_path),
            target: Some(occurrence_path(keys)),
        });
        through(picked)
    };
    let links = |second| {
        ChainLinks::Connected(vec![ChainLink {
            pins: [pin(&["a"]), second],
        }])
    };
    let placed: Option<&[&str]> = Some(&["p"]);
    assert_no_finding(
        &with(chain(links(in_context(placed, &["p", "a", "c"])))),
        off,
    );
    assert_finding(&with(chain(links(in_context(placed, &["p", "b"])))), off);
    assert_finding(&with(chain(links(in_context(placed, &["a", "c"])))), off);
    assert_no_finding(&with(chain(links(in_context(None, &["b"])))), off);
}
