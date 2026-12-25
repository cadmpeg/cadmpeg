// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves of patterns of a component occurrence.

use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::ComponentPattern;
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::selection::{PickContext, PickTarget, Picks, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::CadIr;

/// Largest distance in millimetres of an occurrence from its place.
const EPS_PLACE_MM: f64 = 1e-6;

/// The one component pattern of `ir`.
fn pattern(ir: &CadIr) -> &ComponentPattern {
    let mut patterns = ir.design.features.iter().filter_map(|feature| {
        assert!(
            !matches!(feature.definition.operation, FeatureOperation::Pattern(_)),
            "no pattern of features, faces or bodies"
        );
        match &feature.definition.operation {
            FeatureOperation::ComponentPattern(pattern) => Some(pattern.as_ref()),
            _ => None,
        }
    });
    let pattern = patterns.next().expect("a component pattern");
    assert!(patterns.next().is_none(), "one component pattern");
    pattern
}

/// Asserts that the occurrence `id` stands at `x` and `y`, in millimetres.
#[track_caller]
fn assert_place(ir: &CadIr, id: &OccurrenceId, [x, y]: [f64; 2]) {
    let occurrence = ir
        .model
        .occurrences
        .iter()
        .find(|occurrence| &occurrence.id == id)
        .expect("an occurrence of the model");
    let rows = occurrence.transform.expect("a placement").rows();
    assert!(
        (rows[0][3] - x).abs() <= EPS_PLACE_MM && (rows[1][3] - y).abs() <= EPS_PLACE_MM,
        "{rows:?} is not at {x}, {y}"
    );
}

/// The seed of `pattern`, which its own item places before the pattern.
#[track_caller]
fn seed<'a>(ir: &CadIr, pattern: &'a ComponentPattern) -> &'a OccurrenceId {
    let Picks::Named(picks) = &pattern.seeds.picks else {
        panic!("named seeds");
    };
    let [seed] = picks.as_slice() else {
        panic!("one seed");
    };
    assert_eq!(seed.target, PickTarget::Component);
    let Some(PickContext::Occurrence(path)) = &seed.context else {
        panic!("an occurrence path");
    };
    let Some(StepRef::Occurrence(seed)) = path.0.last().map(|step| &step.occurrence) else {
        panic!("a local occurrence");
    };
    assert!(
        ir.design.features.iter().any(|feature| matches!(
            &feature.definition.operation,
            FeatureOperation::Place(place) if place.occurrence == *seed
        )),
        "the seed has its own creating item"
    );
    seed
}

#[test]
fn a_rectangular_component_pattern_names_the_occurrence_at_each_grid_position() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/component_pattern_zero_spacing.f3d"
    ));
    let ir = result.ir();
    let pattern = pattern(ir);
    assert!(matches!(pattern.layout, PatternLayout::Linear(_)));
    assert_place(ir, seed(ir, pattern), [50.0, 0.0]);
    let mut indices = pattern
        .instances
        .iter()
        .map(|instance| {
            let [u, v] = instance.index.0[..] else {
                panic!("two directions");
            };
            let [occurrence] = instance.occurrences.as_slice() else {
                panic!("one seed");
            };
            // The copies along direction two have no distance.
            assert_place(ir, occurrence, [50.0 + 20.0 * f64::from(u), 0.0]);
            (u, v)
        })
        .collect::<Vec<_>>();
    indices.sort_unstable();
    assert_eq!(
        indices,
        [
            (0, 1),
            (0, 2),
            (1, 0),
            (1, 1),
            (1, 2),
            (2, 0),
            (2, 1),
            (2, 2)
        ]
    );
}

#[test]
fn a_circular_component_pattern_names_the_occurrence_at_each_step() {
    let result = super::corpus_decode(include_bytes!(
        "../../../../corpus/f3d/component_pattern_circular.f3d"
    ));
    let ir = result.ir();
    let pattern = pattern(ir);
    assert!(matches!(pattern.layout, PatternLayout::Circular(_)));
    assert_place(ir, seed(ir, pattern), [50.0, 0.0]);
    assert_eq!(pattern.instances.len(), 3);
    for (instance, (step, place)) in
        pattern
            .instances
            .iter()
            .zip([(1, [0.0, 50.0]), (2, [-50.0, 0.0]), (3, [0.0, -50.0])])
    {
        assert_eq!(instance.index.0, [step]);
        let [occurrence] = instance.occurrences.as_slice() else {
            panic!("one seed");
        };
        assert_place(ir, occurrence, place);
    }
}
