// SPDX-License-Identifier: Apache-2.0
//! Breaches of the name, selection, and construction rules, each beside a
//! document that meets the rule.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::json;
use serde_json::Value;

use cadmpeg_ir::design::evaluation::{EvaluationStatus, StateContent, StateDelta};
use cadmpeg_ir::design::names::NameEntry;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::report::Severity;

use super::{
    assert_clean, assert_finding, construction, datum_pick, feature, findings, from, generated, id,
    input, input_anchor, key, length, named, named_cube, plane_datum, planes, principal, timeline,
};

#[track_caller]
fn assert_no_finding(ir: &CadIr, rule: &str) {
    let findings = findings(ir);
    assert!(
        !findings.iter().any(|finding| finding.rule.as_str() == rule),
        "a finding with rule {rule:?}: {findings:#?}"
    );
}

fn literal(value: f64) -> Value {
    json!({"kind": "literal", "value": value})
}

fn after_feature(name: &str) -> Value {
    json!({"kind": "after", "value": {"kind": "feature", "value": key("feature", name)}})
}

fn rolled_back(pick: &Value) -> CadIr {
    let a = feature(
        "a",
        json!({"kind": "unresolved", "value": {"family": "extrude", "native_options": {}, "source_settings": {}}}),
    );
    let b = feature(
        "b",
        plane_datum(construction(vec![input(
            "coincident",
            Some(named(
                json!({"kind": "pinned", "value": {"kind": "after", "value": {"kind": "container", "value": key("container", "body")}}}),
                vec![json!({"target": {"kind": "entity", "value": pick}})],
            )),
            None,
        )])),
    );
    let mut ir = CadIr::empty();
    ir.design.containers.push(from(json!({
        "kind": "ordered",
        "value": {
            "id": key("container", "body"),
            "kind": "body",
            "members": [{"kind": "feature", "value": key("feature", "a")}],
            "folders": [],
            "rollback": {"kind": "end"}
        }
    })));
    ir.design.containers.push(from(json!({
        "kind": "ordered",
        "value": {
            "id": key("container", "timeline"),
            "kind": "timeline",
            "members": [
                {"kind": "container", "value": key("container", "body")},
                {"kind": "feature", "value": key("feature", "b")}
            ],
            "folders": [],
            "rollback": {"kind": "end"}
        }
    })));
    ir.model.product_definitions.push(super::part());
    cadmpeg_ir::examples::add_document_root(&mut ir);
    ir.design.scopes.push(DesignScope {
        definition: id("product_definition", "part"),
        roots: vec![id("container", "timeline")],
        active_configuration: None,
        active_arrangements: BTreeSet::new(),
        occurrences: BTreeMap::new(),
        current: Vec::new(),
        unproduced: BTreeSet::default(),
        unstated: None,
    });
    ir.design.features = vec![a, b];
    let records = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let face = EntityRef::Face(records.faces[0].id.clone());
    ir.design
        .evaluations
        .push(cadmpeg_ir::design::evaluation::Evaluation {
            content: Some(StateContent {
                base: from(json!({"kind": "empty"})),
                delta: StateDelta {
                    records,
                    names: BTreeMap::from([(
                        face,
                        Some(NameEntry {
                            name: Some(generated("face", "a")),
                            ..NameEntry::new()
                        }),
                    )]),
                    ..StateDelta::default()
                },
            }),
            ..cadmpeg_ir::design::evaluation::Evaluation::new(
                id("evaluation", "after_a"),
                id("product_definition", "part"),
                from(json!({"kind": "state", "value": after_feature("a")})),
                EvaluationStatus::Current,
            )
        });
    ir
}

#[test]
fn a_pick_at_the_end_of_an_ordered_container_resolves_at_its_rollback() {
    let face_of = |feature: &str| json!({"kind": "generated", "value": {"kind": "face", "feature": key("feature", feature)}});
    assert_clean(&rolled_back(&face_of("a")));
    assert_finding(
        &rolled_back(&face_of("ghost")),
        Check::Design,
        Severity::Warning,
        "design.entity-pick-name-matches-no-entity",
    );
}

fn plane_b_with(extra: Value) -> CadIr {
    let mut features = planes();
    features[1] = feature(
        "b",
        plane_datum(construction(vec![
            input(
                "offset",
                Some(named(input_anchor(), vec![datum_pick("a")])),
                Some(length(10.0)),
            ),
            extra,
        ])),
    );
    timeline(features)
}

#[test]
fn reversed_occurs_on_a_coincident_input_only_where_its_subject_is_a_line() {
    let mut whole = input(
        "coincident",
        Some(named(input_anchor(), vec![principal("xy_plane")])),
        None,
    );
    whole["reversed"] = json!(true);
    let mut features = planes();
    features[1] = feature("b", plane_datum(construction(vec![whole])));
    assert_finding(
        &timeline(features),
        Check::Design,
        Severity::Error,
        "design.input-states-reversed",
    );

    let mut axis = input(
        "coincident",
        Some(named(input_anchor(), vec![principal("x_axis")])),
        None,
    );
    axis["role"]["subject"] = json!("x_axis");
    axis["reversed"] = json!(true);
    assert_clean(&plane_b_with(axis));
}

#[test]
fn reversed_does_not_occur_on_a_native_relation() {
    let attach = |reversed: Option<bool>| {
        let mut input = json!({"role": {"subject": "whole", "relation": {"kind": "native", "value": "cad:attach"}}});
        input["reference"] =
            json!({"kind": "picks", "value": named(input_anchor(), vec![principal("x_axis")])});
        if let Some(reversed) = reversed {
            input["reversed"] = json!(reversed);
        }
        timeline(vec![feature("a", plane_datum(construction(vec![input])))])
    };
    assert_clean(&attach(None));
    assert_finding(
        &attach(Some(true)),
        Check::Design,
        Severity::Error,
        "design.input-states-reversed",
    );
}

#[test]
fn coordinates_on_an_axis_subject_are_components() {
    let coordinates = |kind: &str| {
        let mut input = input("coordinates", None, None);
        input["role"]["subject"] = json!("x_axis");
        input["value"] = json!({"kind": kind, "value": {"x": literal(1.0), "y": literal(0.0), "z": literal(0.0)}});
        timeline(vec![feature("a", plane_datum(construction(vec![input])))])
    };
    assert_clean(&coordinates("components"));
    assert_finding(
        &coordinates("position"),
        Check::Design,
        Severity::Error,
        "design.input-construction-value-does-not-take",
    );
}

#[test]
fn a_parameter_ratio_is_on_an_at_parameter_input_that_picks_one_edge() {
    let at_parameter = |reference: Value| {
        plane_b_with(input(
            "at_parameter",
            Some(reference),
            Some(json!({"kind": "parameter_ratio", "value": literal(0.5)})),
        ))
    };
    let edge = json!({"target": {"kind": "entity", "value": generated("edge", "a")}});
    assert_clean(&at_parameter(named(input_anchor(), vec![edge])));
    let rule = json!({"at": input_anchor(), "picks": {"kind": "rule", "value": {
        "terms": [{"rule": {"kind": "of", "value": {"kind": "edge"}}, "seeds": [datum_pick("a")]}],
        "excluded": []
    }}});
    assert_finding(
        &at_parameter(rule),
        Check::Design,
        Severity::Error,
        "design.parameterratio-value-not-atparameter-input-picks",
    );
}

fn ratio_on(pick: Value) -> CadIr {
    ratio_after(Vec::new(), pick)
}

fn ratio_after(between: Vec<cadmpeg_ir::design::feature::Feature>, pick: Value) -> CadIr {
    let mut axis = plane_datum(construction(vec![input(
        "coincident",
        Some(named(input_anchor(), vec![principal("x_axis")])),
        None,
    )]));
    axis["value"]["element"]["kind"] = json!("axis");
    let mut features = vec![feature("a", axis)];
    features.extend(between);
    features.push(feature(
        "b",
        plane_datum(construction(vec![input(
            "at_parameter",
            Some(named(input_anchor(), vec![pick])),
            Some(json!({"kind": "parameter_ratio", "value": literal(0.5)})),
        )])),
    ));
    timeline(features)
}

fn ratio_on_sketch_entity(curve: &Value) -> CadIr {
    let mut ir = ratio_after(
        vec![feature(
            "s",
            json!({"kind": "sketch", "value": key("sketch", "s")}),
        )],
        json!({"target": {"kind": "sketch_entity", "value": key("sketch_entity", "e")}}),
    );
    ir.design.sketches.push(from(json!({
        "id": key("sketch", "s"),
        "owner": key("feature", "s"),
        "plane": {"kind": "block"},
        "solve": {"status": "current"},
        "loops": [],
        "native_options": {},
        "source_settings": {}
    })));
    ir.design.sketch_entities.push(from(json!({
        "id": key("sketch_entity", "e"),
        "sketch": key("sketch", "s"),
        "definition": {"kind": "free", "value": curve},
        "roles": [],
        "native_options": {},
        "source_settings": {}
    })));
    ir
}

const RATIO_REFUSED: &str = "design.parameterratio-value-not-atparameter-input-picks";

#[test]
fn a_parameter_ratio_does_not_pick_a_sketch_point() {
    assert_finding(
        &ratio_on_sketch_entity(&json!({"kind": "point", "value": {"u": 0.0, "v": 0.0}})),
        Check::Design,
        Severity::Error,
        RATIO_REFUSED,
    );
}

#[test]
fn a_parameter_ratio_picks_a_sketch_curve_or_an_edge() {
    assert_clean(&ratio_on_sketch_entity(
        &json!({"kind": "ellipse", "value": {
            "center": {"u": 0.0, "v": 0.0},
            "major": [1.0, 0.0],
            "radii": [2.0, 1.0]
        }}),
    ));
    assert_clean(&ratio_on(
        json!({"target": {"kind": "entity", "value": generated("edge", "a")}}),
    ));
}

const RATIO_SPELLED: &str = "design.parameter-ratio-on-line-or-circle";

#[test]
fn a_parameter_ratio_of_a_line_circle_or_arc_is_a_ratio() {
    for curve in [
        json!({"kind": "line", "value": {"start": {"u": 0.0, "v": 0.0}, "end": {"u": 1.0, "v": 0.0}}}),
        json!({"kind": "circle", "value": {"center": {"u": 0.0, "v": 0.0}, "radius": 1.0}}),
        json!({"kind": "arc", "value": {
            "center": {"u": 0.0, "v": 0.0},
            "radius": 1.0,
            "start": 0.0,
            "end": 1.0
        }}),
    ] {
        assert_finding(
            &ratio_on_sketch_entity(&curve),
            Check::Design,
            Severity::Error,
            RATIO_SPELLED,
        );
    }
}

#[test]
fn a_parameter_ratio_is_no_literal_end() {
    let edge = json!({"target": {"kind": "entity", "value": generated("edge", "a")}});
    for end in [0.0, 1.0] {
        let ir = plane_b_with(input(
            "at_parameter",
            Some(named(input_anchor(), vec![edge.clone()])),
            Some(json!({"kind": "parameter_ratio", "value": literal(end)})),
        ));
        assert_finding(
            &ir,
            Check::Design,
            Severity::Error,
            "design.parameter-ratio-literal-at-curve-end",
        );
    }
}

#[test]
fn an_endless_line_takes_no_ratio() {
    const ENDLESS: &str = "design.ratio-on-endless-line";
    assert_finding(
        &ratio_on(datum_pick("a")),
        Check::Design,
        Severity::Error,
        ENDLESS,
    );
    assert_finding(
        &ratio_on(principal("y_axis")),
        Check::Design,
        Severity::Error,
        ENDLESS,
    );
    assert_finding(
        &ratio_on_sketch_entity(&json!({"kind": "infinite_line", "value": {
            "through": {"u": 0.0, "v": 0.0},
            "direction": [1.0, 0.0]
        }})),
        Check::Design,
        Severity::Error,
        ENDLESS,
    );
    let ratio = plane_b_with(input(
        "midway",
        Some(named(input_anchor(), vec![principal("z_axis")])),
        Some(json!({"kind": "ratio", "value": literal(0.5)})),
    ));
    assert_finding(&ratio, Check::Design, Severity::Error, ENDLESS);
}

fn patterned(run: &Value, instance: &[i32]) -> CadIr {
    patterned_in(
        &json!({"kind": "linear", "value": {"first": {
            "direction": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {"x": 1.0, "y": 0.0, "z": 0.0}},
            "run": run
        }}}),
        instance,
    )
}

fn path_patterned(run: &Value, instance: &[i32]) -> CadIr {
    patterned_in(
        &json!({"kind": "path", "value": {
            "path": {"at": input_anchor(), "picks": {"kind": "unread"}},
            "run": run
        }}),
        instance,
    )
}

fn patterned_in(layout: &Value, instance: &[i32]) -> CadIr {
    let mut ir = named_cube();
    ir.design.features.push(feature(
        "p",
        json!({"kind": "pattern", "value": {
            "seeds": {"kind": "features", "features": {"at": input_anchor(), "picks": {"kind": "unread"}}},
            "layout": layout,
            "instances": {"kind": "implicit", "value": []},
            "native_options": {},
            "source_settings": {}
        }}),
    ));
    let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
        &mut ir.design.containers[0]
    else {
        panic!("unexpected branch")
    };
    members.push(from(
        json!({"kind": "feature", "value": key("feature", "p")}),
    ));
    ir.design.scopes[0].current[0].at = from(after_feature("p"));
    let mut entries = ir.design.names.entries().clone();
    let entry = entries.values_mut().next().unwrap();
    entry.name = Some(from(json!({"kind": "instance", "value": {
        "feature": key("feature", "p"),
        "instance": instance,
        "of": generated("face", "a")
    }})));
    ir.design.names = entries.into();
    ir
}

#[test]
fn a_linear_instance_index_lies_in_its_run() {
    let run = |sides: Option<&str>, seed: Option<u32>| {
        let mut run = json!({
            "spacing": {"kind": "pitch", "value": {"count": {"kind": "literal", "value": 2}, "pitch": literal(1.0)}},
            "increments": []
        });
        if let Some(sides) = sides {
            run["sides"] = json!({"kind": sides});
        }
        if let Some(seed) = seed {
            run["seed"] = json!({"kind": "literal", "value": seed});
        }
        run
    };
    let refused = "design.instance-name-feature-names-no-implicit";
    assert_clean(&patterned(&run(None, None), &[1]));
    assert_finding(
        &patterned(&run(None, None), &[99]),
        Check::Design,
        Severity::Error,
        refused,
    );
    assert_no_finding(&patterned(&run(None, None), &[-1]), refused);
    assert_no_finding(&patterned(&run(None, None), &[-5]), refused);
    assert_finding(
        &patterned(&run(None, Some(3)), &[2]),
        Check::Design,
        Severity::Error,
        refused,
    );
    let mut parameter_seed = run(None, None);
    parameter_seed["seed"] = json!({"kind": "parameter", "value": "test:design:parameter#n"});
    assert_finding(
        &patterned(&parameter_seed, &[2]),
        Check::Design,
        Severity::Error,
        refused,
    );
    assert_finding(
        &patterned(&run(Some("one"), None), &[-1]),
        Check::Design,
        Severity::Error,
        refused,
    );
    assert_no_finding(&patterned(&run(Some("one"), Some(1)), &[-1]), refused);
    assert_finding(
        &patterned(&run(Some("one"), Some(1)), &[1]),
        Check::Design,
        Severity::Error,
        refused,
    );
}

/// §6.5 `Composite`: each stage applies to every instance the earlier stages
/// produced, so a `Mirror` or `Scale` stage's coordinate 0 is the instance it
/// starts from, and a `Scale` stage after the first has its slice, 0 to
/// count − 1, as its coordinate.
#[test]
fn a_composite_mirror_or_scale_stage_counts_its_coordinate_from_zero() {
    let linear = json!({"kind": "linear", "value": {"first": {
        "direction": {"inputs": [], "after": [], "resolved_in": {}, "resolved": {"x": 1.0, "y": 0.0, "z": 0.0}},
        "run": {
            "spacing": {"kind": "pitch", "value": {"count": {"kind": "literal", "value": 2}, "pitch": literal(1.0)}},
            "increments": []
        }
    }}});
    let scale = json!({"kind": "scale", "value": {
        "factor": literal(2.0),
        "count": {"kind": "literal", "value": 2},
        "center": {"kind": "centroid"}
    }});
    let mirror = json!({"kind": "mirror", "value": {
        "plane": {"inputs": [], "after": [], "resolved_in": {}}
    }});
    let refused = "design.instance-name-feature-names-no-implicit";
    for stage in [scale, mirror] {
        let composite = json!({"kind": "composite", "value": [linear.clone(), stage]});
        assert_no_finding(&patterned_in(&composite, &[1, 0]), refused);
        assert_no_finding(&patterned_in(&composite, &[0, 1]), refused);
        assert_finding(
            &patterned_in(&composite, &[1, 2]),
            Check::Design,
            Severity::Error,
            refused,
        );
    }
}

#[test]
fn a_path_run_with_unread_sides_bounds_at_last() {
    let run = |seed: Value| {
        let mut run = json!({
            "spacing": {"kind": "pitch", "value": {"count": {"kind": "literal", "value": 2}, "pitch": literal(1.0)}},
            "increments": []
        });
        if !seed.is_null() {
            run["seed"] = seed;
        }
        run
    };
    let refused = "design.instance-name-feature-names-no-implicit";
    let parameter = run(json!({"kind": "parameter", "value": "test:design:parameter#n"}));
    assert_no_finding(&path_patterned(&parameter, &[-5]), refused);
    assert_no_finding(&path_patterned(&parameter, &[1]), refused);
    assert_finding(
        &path_patterned(&parameter, &[2]),
        Check::Design,
        Severity::Error,
        refused,
    );
    let seeded = run(json!({"kind": "literal", "value": 1}));
    assert_no_finding(&path_patterned(&seeded, &[1]), refused);
    assert_no_finding(&path_patterned(&seeded, &[-5]), refused);
    assert_finding(
        &path_patterned(&seeded, &[2]),
        Check::Design,
        Severity::Error,
        refused,
    );
    let unseeded = run(Value::Null);
    assert_no_finding(&path_patterned(&unseeded, &[1]), refused);
    assert_finding(
        &path_patterned(&unseeded, &[2]),
        Check::Design,
        Severity::Error,
        refused,
    );
}

#[test]
fn a_pick_states_resolved_only_where_its_anchored_state_is_stored() {
    const UNSTORED: &str = "design.resolved-without-stored-state";
    let resolved = |resolved: Option<Value>| {
        let mut pick = datum_pick("a");
        if let Some(resolved) = resolved {
            pick["resolved"] = resolved;
        }
        plane_b_with(input(
            "offset",
            Some(named(input_anchor(), vec![pick])),
            Some(length(1.0)),
        ))
    };
    assert_no_finding(&resolved(None), UNSTORED);
    assert_finding(
        &resolved(Some(
            json!([{"kind": "face", "value": "test:model:face#gone"}]),
        )),
        Check::Design,
        Severity::Error,
        UNSTORED,
    );
}

#[test]
fn a_pick_resolution_enforces_alias_and_unresolved_invariants() {
    let mut alias_pick = datum_pick("a");
    alias_pick["resolution"] = json!({"kind": "alias"});
    let no_resolved = plane_b_with(input(
        "offset",
        Some(named(input_anchor(), vec![alias_pick])),
        Some(length(1.0)),
    ));
    assert_finding(
        &no_resolved,
        Check::Design,
        Severity::Error,
        "design.alias-pick-without-resolved",
    );

    let mut both = datum_pick("a");
    both["resolved"] = json!([{"kind": "face", "value": "test:model:face#f0"}]);
    both["resolution"] = json!({"kind": "unresolved", "reason": "not_found"});
    assert_finding(
        &plane_b_with(input(
            "offset",
            Some(named(input_anchor(), vec![both])),
            Some(length(1.0)),
        )),
        Check::Design,
        Severity::Error,
        "design.unresolved-pick-with-resolved",
    );

    let mut empty_candidates = datum_pick("a");
    empty_candidates["resolution"] =
        json!({"kind": "unresolved", "reason": "multiple_candidates", "candidates": []});
    assert_finding(
        &plane_b_with(input(
            "offset",
            Some(named(input_anchor(), vec![empty_candidates])),
            Some(length(1.0)),
        )),
        Check::Design,
        Severity::Error,
        "design.unresolved-pick-empty-candidates",
    );

    let mut unstored_candidates = datum_pick("a");
    unstored_candidates["resolution"] = json!({
        "kind": "unresolved",
        "reason": "multiple_candidates",
        "candidates": [{"kind": "face", "value": "test:model:face#gone"}]
    });
    assert_finding(
        &plane_b_with(input(
            "offset",
            Some(named(input_anchor(), vec![unstored_candidates])),
            Some(length(1.0)),
        )),
        Check::Design,
        Severity::Error,
        "design.candidates-without-stored-state",
    );

    let mut stored = plane_b_with(input("offset", None, Some(length(1.0))));
    let records = cadmpeg_ir::examples::unit_cube().unwrap().geometry;
    let face = EntityRef::Face(records.faces[0].id.clone());
    stored
        .design
        .evaluations
        .push(cadmpeg_ir::design::evaluation::Evaluation {
            content: Some(StateContent {
                base: from(json!({"kind": "empty"})),
                delta: StateDelta {
                    records,
                    ..StateDelta::default()
                },
            }),
            ..cadmpeg_ir::design::evaluation::Evaluation::new(
                id("evaluation", "after_a"),
                stored.design.scopes[0].definition.clone(),
                from(json!({"kind": "state", "value": after_feature("a")})),
                EvaluationStatus::Current,
            )
        });
    let canonical = json!({
        "target": {"kind": "feature", "value": key("feature", "a")},
        "resolved": [face]
    });
    let alias = json!({
        "target": {"kind": "feature", "value": key("feature", "other")},
        "resolved": [face],
        "resolution": {"kind": "alias"}
    });
    let with_fillet_order = |picks: Vec<Value>| {
        let mut ir = stored.clone();
        ir.design.features[1] = feature(
            "b",
            json!({
                "kind": "fillet",
                "value": {
                    "sets": [{
                        "kind": "edges",
                        "edges": {"at": input_anchor(), "picks": {"kind": "named", "value": picks}},
                        "section": {},
                        "hold": [null, null]
                    }],
                    "controls": {"corners": [], "limits": [], "transitions": []},
                    "native_options": {},
                    "source_settings": {}
                }
            }),
        );
        ir
    };
    assert_no_finding(
        &with_fillet_order(vec![canonical.clone(), alias.clone()]),
        "design.alias-pick-without-target",
    );
    assert_finding(
        &with_fillet_order(vec![alias, canonical]),
        Check::Design,
        Severity::Error,
        "design.alias-pick-without-target",
    );
}
