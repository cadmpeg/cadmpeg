// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{
    Feature, FeatureDefinition, FeatureOperation, OperationFamily, TimelineMarker,
};
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::body::{DeleteBodies, Pattern, PatternInstances};
use cadmpeg_ir::design::ops::dressup::{ShellFeature, Thicken};
use cadmpeg_ir::design::ops::shared::PatternLayout;
use cadmpeg_ir::design::ops::sheet_metal::SheetMetal;
use cadmpeg_ir::design::ops::sketch::{Planar, Sketch, SketchEntity};
use cadmpeg_ir::design::ops::swept::Extrude;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{MemberOrder, Members, Selection};

use super::*;

fn id(name: &str) -> FeatureId {
    FeatureId::mint(format!("sldprt:model:feature#{name}")).unwrap()
}

fn step(name: &str, operation: FeatureOperation) -> Feature {
    Feature {
        suppressed: Some(Dimension::Literal(false)),
        ..Feature::new(id(name), FeatureDefinition::new(operation))
    }
}

fn unread<O: MemberOrder>() -> Selection<O> {
    Selection::new(Anchor::Input, Picks::Unread)
}

fn picked<O: MemberOrder>(targets: impl IntoIterator<Item = PickTarget>) -> Selection<O> {
    let picks = targets.into_iter().map(Picked::new).collect();
    Selection {
        picks: Picks::Named(Members::new(picks).unwrap()),
        ..unread()
    }
}

fn apply(op: BooleanOp) -> Boolean {
    Boolean::Apply {
        op,
        targets: Some(Targets::unread(Anchor::Input)),
    }
}

fn extrude(body: BodyForm, boolean: Boolean, profile: ProfileRef) -> FeatureOperation {
    FeatureOperation::Extrude(Box::new(Extrude::new(
        profile,
        SolidOutput {
            body: Some(body),
            boolean: Some(boolean),
            ..SolidOutput::new()
        },
    )))
}

fn base() -> Feature {
    let operation = extrude(BodyForm::Solid, Boolean::NewBody, unread());
    step("base", operation)
}

fn cut(name: &str) -> Feature {
    step(
        name,
        extrude(BodyForm::Solid, apply(BooleanOp::Cut), unread()),
    )
}

fn join(name: &str) -> Feature {
    let operation = extrude(BodyForm::Solid, apply(BooleanOp::Join), unread());
    step(name, operation)
}

fn hole() -> Feature {
    let mut operation: FeatureOperation = json::from_value(json!({
        "kind": "hole",
        "value": {
            "positions": {"kind": "placed", "value": []},
            "shape": {"kind": "bore"},
            "series": [],
            "native_options": {},
            "source_settings": {}
        }
    }))
    .unwrap();
    let FeatureOperation::Hole(op) = &mut operation else {
        panic!("a hole")
    };
    op.targets = Some(Targets::unread(Anchor::Input));
    step("hole", operation)
}

fn family(name: &str, family: OperationFamily) -> Feature {
    step(name, FeatureOperation::unresolved(family))
}

fn shell() -> Feature {
    let operation = FeatureOperation::Shell(Box::new(ShellFeature::new(unread())));
    step("shell", operation)
}

fn delete_bodies() -> Feature {
    let operation = FeatureOperation::DeleteBodies(Box::new(DeleteBodies::new(unread())));
    step("delete", operation)
}

fn pattern(name: &str, seeds: PatternSeeds) -> Feature {
    let layout = PatternLayout::Native(cadmpeg_core::nonblank_literal!("synthetic:pattern"));
    let operation = FeatureOperation::Pattern(Box::new(Pattern::new(
        seeds,
        layout,
        PatternInstances::Implicit(Vec::new()),
    )));
    step(name, operation)
}

fn pattern_of(name: &str, seeds: &[&str]) -> Feature {
    let features = picked(seeds.iter().map(|seed| PickTarget::FeatureResult(id(seed))));
    let method = None;
    pattern(name, PatternSeeds::Features { features, method })
}

fn targets(feature: &Feature) -> Option<&Targets> {
    let boolean = match &feature.definition.operation {
        FeatureOperation::Extrude(op) => &op.output.boolean,
        FeatureOperation::Hole(op) => return op.targets.as_ref(),
        FeatureOperation::Thicken(op) => &op.boolean,
        _ => return None,
    };
    match boolean {
        Some(Boolean::Apply { targets, .. }) => targets.as_ref(),
        _ => None,
    }
}

/// The steps of `features` whose target is each input body, by name, where
/// the file saves `saved` solids.
fn resolved(mut features: Vec<Feature>, saved: Option<usize>) -> Vec<String> {
    let mut inferred = Vec::new();
    let notes = project(&mut features, saved, &[], &[], &mut inferred);
    let resolved: Vec<_> = features
        .iter()
        .filter(|feature| targets(feature) == Some(&Targets::All))
        .map(|feature| feature.id.as_str())
        .collect();
    assert_eq!(notes.len(), resolved.len());
    assert_eq!(inferred.len(), resolved.len());
    for (id, field) in &inferred {
        let feature = features.iter().find(|feature| feature.id == *id).unwrap();
        let mut value = &json::to_value(feature).unwrap();
        for name in field.split('.') {
            value = value.get(name).unwrap_or_else(|| panic!("{field}"));
        }
        assert_eq!(*value, json::to_value(Targets::All).unwrap());
    }
    for (note, id) in notes.iter().zip(&resolved) {
        assert_eq!(note.code, SldprtLossCode::DesignBodyTargetAssumed.kind());
        assert!(note.message.starts_with(&format!("{id}: ")), "{note:?}");
    }
    resolved
        .iter()
        .map(|id| id.trim_start_matches("sldprt:model:feature#").to_owned())
        .collect()
}

fn effect(operation: FeatureOperation) -> BodyEffect {
    effects(&[step("step", operation)], |_, _| false)[0]
}

#[test]
fn one_saved_solid_resolves_each_step_after_the_base() {
    let steps = vec![base(), cut("cut"), hole()];
    assert_eq!(resolved(steps, Some(1)), ["cut", "hole"]);
}

#[test]
fn two_saved_solids_leave_the_targets_unread() {
    let steps = vec![base(), cut("cut"), hole()];
    assert!(resolved(steps, Some(2)).is_empty());
}

#[test]
fn incomplete_geometry_leaves_the_targets_unread() {
    let steps = vec![base(), cut("cut"), hole()];
    assert!(resolved(steps, None).is_empty());
}

#[test]
fn a_last_step_that_removes_bodies_leaves_the_targets_unread() {
    let steps = vec![base(), cut("cut"), hole(), delete_bodies()];
    assert!(resolved(steps, Some(1)).is_empty());
}

#[test]
fn a_suppressed_step_has_no_effect_and_an_unread_state_has_an_unknown_one() {
    let mut delete = delete_bodies();
    delete.suppressed = Some(Dimension::Literal(true));
    let steps = vec![base(), cut("cut"), delete.clone(), hole()];
    assert_eq!(resolved(steps, Some(1)), ["cut", "hole"]);
    delete.suppressed = None;
    let steps = vec![base(), cut("cut"), delete, hole()];
    assert_eq!(resolved(steps, Some(1)), ["hole"]);
}

#[test]
fn a_suppressed_cut_states_its_target() {
    let mut suppressed = cut("cut");
    suppressed.suppressed = Some(Dimension::Literal(true));
    let steps = vec![base(), suppressed, hole()];
    assert_eq!(resolved(steps, Some(1)), ["cut", "hole"]);
}

#[test]
fn fillets_and_shells_between_keep_the_proof() {
    let fillet = family("fillet", OperationFamily::Fillet);
    let steps = vec![base(), cut("cut"), fillet, shell(), hole()];
    assert_eq!(resolved(steps, Some(1)), ["cut", "hole"]);
}

#[test]
fn a_join_hides_the_count_before_it() {
    let steps = vec![base(), cut("cut"), join("join"), hole()];
    assert_eq!(resolved(steps, Some(1)), ["hole"]);
}

#[test]
fn a_pattern_has_the_effect_of_its_seeds() {
    let steps = vec![base(), cut("cut"), pattern_of("pattern", &["cut"]), hole()];
    assert_eq!(resolved(steps, Some(1)), ["cut", "hole"]);
    let nested = vec![
        base(),
        cut("cut"),
        pattern_of("pattern", &["cut"]),
        pattern_of("mirror", &["pattern"]),
        hole(),
    ];
    assert_eq!(resolved(nested, Some(1)), ["cut", "hole"]);
    for seeds in [&["cut", "join"][..], &["base"], &["later"]] {
        let steps = vec![
            base(),
            cut("cut"),
            join("join"),
            cut("next"),
            pattern_of("pattern", seeds),
            hole(),
        ];
        assert_eq!(resolved(steps, Some(1)), ["hole"], "{seeds:?}");
    }
}

#[test]
fn a_pattern_of_bodies_or_unread_seeds_has_an_unknown_effect() {
    let join = None;
    let bodies = unread();
    let copied = pattern("pattern", PatternSeeds::Bodies { bodies, join });
    let features = unread();
    let method = None;
    let seedless = pattern("pattern", PatternSeeds::Features { features, method });
    for pattern in [copied, seedless] {
        assert_eq!(effect(pattern.definition.operation), BodyEffect::Unknown);
    }
}

#[test]
fn a_surface_body_is_no_solid() {
    let sheet = extrude(BodyForm::Sheet, Boolean::NewBody, unread());
    assert_eq!(effect(sheet), BodyEffect::None);
}

#[test]
fn each_family_has_the_effect_of_all_its_operations() {
    for (family, expected) in [
        (OperationFamily::Sketch, BodyEffect::None),
        (OperationFamily::Datum, BodyEffect::None),
        (OperationFamily::Curve, BodyEffect::None),
        (OperationFamily::Chamfer, BodyEffect::InPlace),
        (OperationFamily::Draft, BodyEffect::InPlace),
        (OperationFamily::MoveFaces, BodyEffect::InPlace),
        (OperationFamily::Shell, BodyEffect::MaySplit),
        (OperationFamily::Hole, BodyEffect::MaySplit),
        (OperationFamily::Combine, BodyEffect::MayMergeOrRemove),
        (OperationFamily::Split, BodyEffect::Unknown),
        (OperationFamily::Knit, BodyEffect::Unknown),
        (OperationFamily::SheetMetal, BodyEffect::Unknown),
        (OperationFamily::Extrude, BodyEffect::Unknown),
    ] {
        let operation = FeatureOperation::unresolved(family);
        assert_eq!(effect(operation), expected, "{family:?}");
    }
}

#[test]
fn a_native_step_has_no_effect_only_with_a_marker() {
    for (marker, expected) in [
        (Some(TimelineMarker::ReferenceImage), BodyEffect::None),
        (None, BodyEffect::Unknown),
    ] {
        let operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("sldprt:synthetic"),
            marker,
            geometry: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        };
        assert_eq!(effect(operation), expected);
    }
}

#[test]
fn sheet_metal_steps_on_existing_walls_keep_the_solid() {
    for (kind, expected) in [
        (
            SheetMetalKind::FlatPattern { fixed: None },
            BodyEffect::None,
        ),
        (SheetMetalKind::Refold { bends: None }, BodyEffect::InPlace),
        (
            SheetMetalKind::Wall {
                profile: unread(),
                thickness: None,
                side: None,
                rule: None,
            },
            BodyEffect::Unknown,
        ),
    ] {
        let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal::new(kind)));
        assert_eq!(effect(operation), expected);
    }
}

fn sketch() -> Sketch {
    json::from_value(json!({
        "id": "sldprt:model:sketch#profile",
        "owner": "sldprt:model:feature#sketch",
        "plane": {"kind": "block"},
        "solve": {"status": "current"},
        "loops": [],
        "native_options": {},
        "source_settings": {}
    }))
    .unwrap()
}

fn circle(name: &str, u: f64) -> SketchEntity<Planar> {
    json::from_value(json!({
        "id": format!("sldprt:model:sketch-entity#{name}"),
        "sketch": "sldprt:model:sketch#profile",
        "definition": {"kind": "free", "value": {
            "kind": "circle",
            "value": {"center": {"u": u, "v": 0.0}, "radius": 1.0}
        }},
        "roles": [],
        "native_options": {},
        "source_settings": {}
    }))
    .unwrap()
}

/// A base of one region is one solid whatever the later steps do; a base of
/// two regions is two solids, which a later join can merge.
#[test]
fn the_regions_of_the_base_profile_count_its_solids() {
    let sketches = [sketch()];
    let profile = || {
        let sketch = SketchId::mint("sldprt:model:sketch#profile").unwrap();
        picked([PickTarget::Sketch(sketch)])
    };
    for (circles, expected) in [
        (vec![circle("a", 0.0)], Some(&Targets::All)),
        (vec![circle("a", 0.0), circle("b", 5.0)], None),
    ] {
        let base = extrude(BodyForm::Solid, Boolean::NewBody, profile());
        let mut steps = vec![step("base", base), join("join")];
        let notes = project(&mut steps, Some(1), &sketches, &circles, &mut Vec::new());
        assert_eq!(notes.len(), usize::from(expected.is_some()));
        let all = targets(&steps[1]).filter(|targets| **targets == Targets::All);
        assert_eq!(all, expected);
    }
}

/// A thicken with `merge` joins the one solid that stands before it.
#[test]
fn a_merged_thicken_states_its_target() {
    let sketch_id = SketchId::mint("sldprt:model:sketch#profile").unwrap();
    let profile = picked([PickTarget::Sketch(sketch_id)]);
    let base = step("base", extrude(BodyForm::Solid, Boolean::NewBody, profile));
    let thicken = FeatureOperation::Thicken(Box::new(Thicken {
        boolean: Some(apply(BooleanOp::Join)),
        ..Thicken::new(unread())
    }));
    let mut steps = vec![base, step("thicken", thicken)];
    let circles = [circle("a", 0.0)];
    let notes = project(&mut steps, Some(1), &[sketch()], &circles, &mut Vec::new());
    assert_eq!(notes.len(), 1);
    assert_eq!(targets(&steps[1]), Some(&Targets::All));
}

/// A base of one region proves the count from the front, but the end of the
/// program is not fixed where the number of saved solids is unread.
#[test]
fn a_base_of_one_region_leaves_the_target_unread_without_a_saved_count() {
    let sketch_id = SketchId::mint("sldprt:model:sketch#profile").unwrap();
    let profile = picked([PickTarget::Sketch(sketch_id)]);
    let base = step("base", extrude(BodyForm::Solid, Boolean::NewBody, profile));
    for (saved, expected) in [(Some(1), 1), (None, 0)] {
        let mut steps = vec![base.clone(), cut("cut")];
        let notes = project(
            &mut steps,
            saved,
            &[sketch()],
            &[circle("a", 0.0)],
            &mut Vec::new(),
        );
        assert_eq!(notes.len(), expected);
        assert_eq!(targets(&steps[1]) == Some(&Targets::All), saved.is_some());
    }
}

#[test]
fn an_absent_or_resolved_target_stays() {
    let mut absent = None;
    assert!(!resolve(&mut absent));
    assert_eq!(absent, None);
    let named = PickTarget::FeatureResult(id("base"));
    let mut stated = Some(Targets::Selected(picked([named])));
    let before = stated.clone();
    assert!(!resolve(&mut stated));
    assert_eq!(stated, before);
}

#[test]
fn a_native_single_pick_resolves_but_two_picks_stay_unread() {
    for count in [1, 2] {
        let mut native = Picked::new(PickTarget::Native { within: None });
        let picks = (0..count)
            .map(|key| {
                native.native = Some(super::super::names::native(&[key]));
                native.clone()
            })
            .collect();
        let mut targets = Some(Targets::Selected(Selection {
            picks: Picks::Named(Members::new(picks).unwrap()),
            ..unread()
        }));
        let before = targets.clone();
        assert_eq!(resolve(&mut targets), count == 1);
        let expected = if count == 1 {
            Some(Targets::All)
        } else {
            before
        };
        assert_eq!(targets, expected);
    }
}
