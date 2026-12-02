// SPDX-License-Identifier: Apache-2.0
//! Reads of the wire form of a decoded design.

use std::collections::BTreeSet;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::CadIr;
use serde_json::Value;

/// The wire form of `ir`.
pub(crate) fn wire(ir: &CadIr) -> Value {
    json::to_value(ir).expect("serialize the IR")
}

/// The records of a wire list.
pub(crate) fn rows(list: &Value) -> &[Value] {
    list.as_array().map_or(&[], Vec::as_slice)
}

/// The one design feature named `name`.
pub(crate) fn feature<'a>(ir: &'a Value, name: &str) -> &'a Value {
    let mut named = rows(&ir["design"]["features"])
        .iter()
        .filter(|feature| feature["name"] == name);
    let feature = named.next().unwrap_or_else(|| panic!("feature {name}"));
    assert!(named.next().is_none(), "one feature named {name}");
    feature
}

/// The value of the operation of `feature`, which is of kind `kind`.
pub(crate) fn operation<'a>(feature: &'a Value, kind: &str) -> &'a Value {
    let operation = &feature["definition"]["operation"];
    assert_eq!(operation["kind"], kind, "{feature}");
    &operation["value"]
}

/// The value of a dimension: a literal, or a parameter with its sign.
pub(crate) fn scalar(ir: &Value, dimension: &Value) -> f64 {
    let parameter = || {
        let record = rows(&ir["design"]["parameters"])
            .iter()
            .find(|parameter| parameter["id"] == dimension["value"])
            .unwrap_or_else(|| panic!("the parameter of {dimension}"));
        record["value"]["value"].as_f64().expect("parameter value")
    };
    match dimension["kind"].as_str() {
        Some("literal") => dimension["value"].as_f64().expect("literal value"),
        Some("parameter") => parameter(),
        Some("negated") => -parameter(),
        other => panic!("dimension of kind {other:?}"),
    }
}

/// The picks that a selection names.
pub(crate) fn picks(selection: &Value) -> &[Value] {
    assert_eq!(selection["picks"]["kind"], "named", "{selection}");
    rows(&selection["picks"]["value"])
}

/// The native records of each pick that a selection names.
pub(crate) fn pick_records(selection: &Value) -> Vec<Vec<u64>> {
    picks(selection)
        .iter()
        .map(|pick| {
            rows(&pick["native"]["value"]["value"])
                .iter()
                .map(|record| record.as_u64().expect("record"))
                .collect()
        })
        .collect()
}

/// The history graph that binds scope records to their body states.
pub(crate) fn history_graph(
    native: &crate::native::F3dNative,
) -> crate::design::feature_project::scope_order::ScopeHistoryGraph<'_> {
    crate::design::feature_project::scope_order::ScopeHistoryGraph::new(
        &native.design_parameter_scopes,
        &native.design_body_bindings,
        &native.design_body_recipe_operands,
        crate::history::edge_recipe_scope::Sources {
            operands: &native.design_edge_operands,
            recipes: &native.construction_recipes,
            tags: &native.persistent_subentity_tags,
        },
        &native.design_component_naming_spaces,
        &native.asm_histories,
    )
}

/// The full history records of a source, before the decode discards geometry.
pub(crate) fn source_histories(bytes: &[u8]) -> Vec<crate::history_records::AsmHistory> {
    crate::test_support::zip_fixture::with_scan(bytes, |scan| {
        crate::test_support::with_decode_context(|ctx| {
            let mut remaining = u64::MAX;
            crate::container::history_breps(scan)
                .map(|brep| {
                    let width = brep
                        .kernel
                        .as_ref()
                        .and_then(crate::container::KernelFraming::asm_header)
                        .map_or(cadmpeg_asm::kernel_header::RefWidth::Eight, |header| {
                            header.width
                        });
                    crate::history::decode(
                        ctx,
                        scan.entry_bytes(&brep.name).unwrap(),
                        &brep.name,
                        width,
                        &mut remaining,
                        &cadmpeg_core::decode::WorkBudget::new(
                            crate::history::binding::MAX_HISTORY_BINDING_WORK,
                        ),
                    )
                    .unwrap()
                    .expect("history")
                })
                .collect()
        })
    })
}

/// Re-read sketches and their profiles from the retained records of a document.
pub(crate) fn source_sketches(
    native: &crate::native::F3dNative,
    tolerance: f64,
) -> crate::design::sketches::Sketches {
    crate::test_support::with_decode_context(|ctx| {
        let scopes = &native.design_parameter_scopes;
        let timelines = &native.design_feature_timelines;
        let features = crate::design::features::read(
            scopes,
            &crate::design::features::ordinals(scopes, timelines),
            &native.design_sketch_placements,
            &mut Vec::new(),
        );
        let foot = BTreeSet::new();
        let mut sketches = crate::design::sketches::read(
            ctx,
            &crate::design::sketches::Sources {
                features: &features,
                placements: &native.design_sketch_placements,
                foot_origin: &foot,
                points: &native.sketch_points,
                curves: &native.sketch_curve_identities,
                texts: &native.sketch_texts,
                surfaces: &native.sketch_surfaces,
                relations: &native.sketch_relations,
                parameters: &native.design_parameters,
                owners: &native.design_parameter_owners,
                companions: &native.design_parameter_companions,
                pairs: &native.design_dimension_locus_pairs,
                null_pairs: &native.design_dimension_null_locus_pairs,
                groups: &native.design_dimension_locus_groups,
                annotation_frames: &native.design_dimension_annotation_frames,
                presentation_frames: &native.design_dimension_presentation_frames,
                recipe_records: &native.design_dimension_recipe_records,
                linear_tolerance: tolerance,
            },
            &mut Vec::new(),
        )
        .unwrap();
        crate::design::sketch_project::close_profiles(
            ctx,
            &mut sketches.planar,
            &sketches.entities,
            tolerance,
        )
        .unwrap();
        sketches
    })
}

/// The solid and sheet bodies of the document in the state after `feature`:
/// the current bodies, or those of the state's evaluation.
pub(crate) fn bodies_after(ir: &Value, feature: &Value) -> BTreeSet<String> {
    let evaluation = rows(&ir["design"]["evaluations"]).iter().find(|row| {
        row["of"]["value"]["kind"] == "after"
            && row["of"]["value"]["value"]["value"] == feature["id"]
    });
    match evaluation {
        Some(evaluation) => evaluation_bodies(ir, evaluation),
        None => {
            let stated = rows(&ir["design"]["scopes"])
                .iter()
                .flat_map(|scope| rows(&scope["current"]))
                .any(|current| current["at"]["value"]["value"] == feature["id"]);
            assert!(stated, "the design states the bodies after {feature}");
            current_bodies(ir)
        }
    }
}

fn current_bodies(ir: &Value) -> BTreeSet<String> {
    rows(&ir["geometry"]["bodies"])
        .iter()
        .map(record_id)
        .collect()
}

fn evaluation_bodies(ir: &Value, evaluation: &Value) -> BTreeSet<String> {
    let content = &evaluation["content"];
    let mut bodies = match content["base"]["kind"].as_str() {
        Some("evaluation") => {
            let base = rows(&ir["design"]["evaluations"])
                .iter()
                .find(|row| row["id"] == content["base"]["value"])
                .expect("the base evaluation");
            evaluation_bodies(ir, base)
        }
        Some("current") => current_bodies(ir),
        other => panic!("evaluation base {other:?}"),
    };
    let delta = &content["delta"];
    for removed in rows(&delta["removed"]) {
        if removed["kind"] == "body" {
            bodies.remove(removed["value"].as_str().expect("body id"));
        }
    }
    bodies.extend(rows(&delta["records"]["bodies"]).iter().map(record_id));
    bodies
}

fn record_id(record: &Value) -> String {
    record["id"].as_str().expect("record id").to_owned()
}
