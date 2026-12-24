// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of operand-list Combines that pin the created-body and
//! consumed-body lists.

use cadmpeg_core::serde_erase::json;
use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::assembly_fixture::{f3d_without_brep, f3z_archive, XREF_ROLE};
use crate::test_support::body_map_fixture::f3d_with_empty_model_maps;
use crate::test_support::history_stream::DesignScale;
use crate::test_support::native_fixture::{decode_full, f3d_native};
use crate::F3dCodec;

/// The native operation of the one Combine scope of a corpus file and the
/// decode loss codes.
fn combine_operation(bytes: &[u8]) -> (Value, Vec<String>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect::<Vec<_>>();
    let ir = json::to_value(result.ir()).expect("serialize the IR");
    let mut combines = ir["native"]["f3d"]["design_parameter_scopes"]
        .as_array()
        .expect("scope list")
        .iter()
        .filter(|scope| scope["kind"] == "Combine");
    let combine = combines.next().expect("one Combine scope").clone();
    assert!(combines.next().is_none(), "one Combine scope");
    for code in [
        "feature.combine-operand-list-refused",
        "feature.combine-prologue-assumed",
        "feature.combine-tool-consumption-assumed",
    ] {
        assert!(!codes.iter().any(|seen| seen == code), "{code}: {codes:?}");
    }
    let operation = combine["combine_operation"].clone();
    assert_eq!(operation["form"], "operand_lists", "{operation}");
    (operation, codes)
}

fn records(list: &Value) -> Vec<u64> {
    list.as_array()
        .map(|entries| entries.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default()
}

fn tool_nodes(operation: &Value) -> Vec<u64> {
    operation["tools"]
        .as_array()
        .expect("tool list")
        .iter()
        .map(|tool| {
            tool["body_node"]["record_index"]
                .as_u64()
                .expect("tool browser node")
        })
        .collect()
}

#[test]
fn a_kept_tool_is_neither_created_nor_consumed() {
    let (operation, _) = combine_operation(include_bytes!(
        "../../../../corpus/f3d/combine_keep_tools.f3d"
    ));
    assert_eq!(operation["operation"], "join");
    assert_eq!(operation["keep_tools"], true);
    assert!(records(&operation["created_body_nodes"]).is_empty());
    assert!(records(&operation["consumed_body_nodes"]).is_empty());
}

#[test]
fn an_intersect_of_two_lumps_creates_one_body_and_consumes_its_tool() {
    let (operation, _) = combine_operation(include_bytes!(
        "../../../../corpus/f3d/combine_intersect_two_lumps.f3d"
    ));
    assert_eq!(operation["operation"], "intersect");
    assert_eq!(operation["keep_tools"], false);
    assert_eq!(records(&operation["created_body_nodes"]).len(), 1);
    assert_eq!(
        records(&operation["consumed_body_nodes"]),
        tool_nodes(&operation)
    );
}

#[test]
fn a_cut_that_splits_its_target_reads_the_operand_list_prologue() {
    let (operation, _) = combine_operation(include_bytes!(
        "../../../../corpus/f3d/combine_cut_split.f3d"
    ));
    assert_eq!(operation["operation"], "cut");
    assert_eq!(operation["keep_tools"], false);
    assert_eq!(records(&operation["created_body_nodes"]).len(), 1);
    assert_eq!(
        records(&operation["consumed_body_nodes"]),
        tool_nodes(&operation)
    );
}

#[test]
fn a_new_component_result_is_a_created_body_and_a_companion_consumes_the_tool() {
    let (operation, codes) = combine_operation(include_bytes!(
        "../../../../corpus/f3d/combine_new_component.f3d"
    ));
    assert_eq!(operation["operation"], "join");
    assert_eq!(operation["keep_tools"], false);
    let created = records(&operation["created_body_nodes"]);
    assert_eq!(created.len(), 1);
    assert_eq!(operation["destination"]["kind"], "new_component");
    assert_eq!(
        operation["destination"]["browser_node_record_index"].as_u64(),
        created.first().copied()
    );
    assert!(records(&operation["consumed_body_nodes"]).is_empty());
    assert!(codes
        .iter()
        .any(|code| code == "feature.combine-component-destination-assumed"));
}

#[test]
fn a_companion_consumes_the_tool_from_another_component() {
    let (operation, codes) = combine_operation(include_bytes!(
        "../../../../corpus/f3d/combine_cross_component.f3d"
    ));
    // The blob of the consumed tool decodes and gives no current body.
    assert!(codes
        .iter()
        .any(|code| code == "design.history-only-body-omitted"));
    assert!(!codes
        .iter()
        .any(|code| code == "geometry.brep-blob-undecoded"));
    assert_eq!(operation["operation"], "join");
    assert_eq!(operation["keep_tools"], false);
    assert!(records(&operation["created_body_nodes"]).is_empty());
    let tools = tool_nodes(&operation);
    assert_eq!(tools.len(), 2);
    assert_eq!(records(&operation["consumed_body_nodes"]), tools[1..]);
}

#[test]
fn a_tool_of_another_component_is_valid_beside_a_document_that_keeps_its_history_rows() {
    let part = include_bytes!("../../../../corpus/f3d/combine_cross_component.f3d");
    // Every body of this member is consumed: its body maps name none, and its
    // BREP stream holds a history.
    let consumed = f3d_with_empty_model_maps(
        &DesignScale {
            states: 4,
            bodies: 4,
            faces_per_body: 1,
            updates_per_state: 1,
        }
        .history_smbh(),
        &[],
    );
    let root = f3d_without_brep(
        "assembly-design",
        "root.f3d",
        &[("part.f3d", XREF_ROLE), ("consumed.f3d", XREF_ROLE)],
    );
    let archive = f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", &root),
            ("part.f3d", part),
            ("consumed.f3d", &consumed),
        ],
    );
    let decoded = decode_full(&archive);
    let ir = decoded.ir();
    let native = f3d_native(ir);
    let scope_of = |finalized: bool| {
        native
            .asm_histories
            .iter()
            .filter(|history| {
                crate::history::projection_was_finalized(std::slice::from_ref(*history))
                    == finalized
            })
            .map(|history| crate::ids::document_prefix(&history.id))
            .collect::<std::collections::BTreeSet<_>>()
    };
    let tool = native
        .design_body_recipe_operands
        .iter()
        .find(|operand| operand.component_body.is_some())
        .expect("a tool of another component");
    let document = crate::ids::document_prefix(&tool.id);
    assert!(scope_of(true).contains(document));
    assert!(!scope_of(false).is_empty() && !scope_of(false).contains(document));
    let findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, ir).expect("validate the native namespace")
    });
    let invalid = findings
        .iter()
        .filter(|finding| {
            [
                "Fusion Design body recipe operand has an invalid nested frame",
                "Fusion native namespace does not match the expected arena shape",
            ]
            .iter()
            .any(|message| finding.message.starts_with(message))
        })
        .collect::<Vec<_>>();
    assert!(invalid.is_empty(), "{invalid:#?}");
}

#[test]
fn a_tool_of_another_component_is_the_body_of_that_component() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/combine_cross_component.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let ir = json::to_value(result.ir()).expect("serialize the IR");
    let combine = ir["design"]["features"]
        .as_array()
        .expect("feature list")
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .find(|operation| operation["kind"] == "combine")
        .expect("Combine feature");
    let bodies = |selection: &Value| {
        selection["picks"]["value"]
            .as_array()
            .expect("named picks")
            .iter()
            .map(|pick| pick["resolved"][0]["value"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    let body = |source: &str, slot: u32| Some(format!("f3d:brep/{source}.smbh/brep:entity#{slot}"));
    let owner = "c548ae2f-94c4-48bb-82e7-5f304c03ef04";
    let other = "446a790a-1e84-41f0-a934-69a400866998";
    assert_eq!(bodies(&combine["value"]["target"]), [body(owner, 1)]);
    assert_eq!(
        bodies(&combine["value"]["tools"]),
        [body(other, 1), body(owner, 2)]
    );
}
