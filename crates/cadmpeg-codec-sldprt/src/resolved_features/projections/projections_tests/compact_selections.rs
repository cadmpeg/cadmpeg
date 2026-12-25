//! Compact selection projection tests.

use crate::records::{FeatureInputComponentPathEntry, FeatureInputLane};
use crate::test_support::history::bare_lane;

/// A path of four local ids, as an edge vector of `fillet` whose terminal
/// feature is `extrude`.
fn blend_edge_vector(
    ordinal: u32,
    path: [u32; 4],
    mark_reference: bool,
) -> crate::records::FeatureInputEdgeSelection {
    crate::records::FeatureInputEdgeSelection {
        id: format!("edge-{ordinal}"),
        parent: "lane".into(),
        ordinal,
        offset: u64::from(ordinal) * 100,
        object_name_ref: "name".into(),
        feature_ref: "synthetic:test:record#fillet".into(),
        local_edge_ids: path.to_vec(),
        components: path
            .iter()
            .map(|id| FeatureInputComponentPathEntry {
                instance: Some(0x8118),
                type_signature: [0; 12].into(),
                local_id: Some(*id),
            })
            .collect(),
        references: Vec::new(),
        producer_feature_refs: vec!["extrude".into()],
        terminal_feature_ref: Some("extrude".into()),
        mark_reference,
    }
}

/// A fillet over an extrusion, and the lane holding `vectors`.
fn blend_edge_fixture(vectors: Vec<crate::records::FeatureInputEdgeSelection>) -> FeatureInputLane {
    let mut lane = bare_lane("lane");
    lane.edge_selections = vectors;
    lane
}

/// The design's fillet, with edges that it names or leaves unread.
fn design_fillet(names: bool) -> cadmpeg_ir::design::feature::Feature {
    let picks = if names {
        cadmpeg_core::json!({"kind": "named", "value": [{"target": {"kind": "native", "value": {}}}]})
    } else {
        cadmpeg_core::json!({"kind": "unread"})
    };
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "synthetic:test:id#fillet", "native_ref": "synthetic:test:record#fillet",
        "definition": {"operation": {"kind": "fillet", "value": {
            "sets": [{"kind": "edges", "edges": {"at": {"kind": "input"}, "picks": picks},
                "section": {}, "hold": [null, null]}],
            "controls": {"corners": [], "limits": [], "transitions": []},
            "native_options": {}, "source_settings": {}}}}
    }))
    .unwrap()
}

fn operand_paths(lane: &FeatureInputLane) -> Vec<String> {
    let selections = lane.edge_selections.iter().collect::<Vec<_>>();
    let mut paths = Vec::new();
    for selection in super::super::operand_selections(&selections) {
        let path = crate::resolved_features::component_paths::compact_edge_path_value(selection);
        if !paths.contains(&path) {
            paths.push(path);
        }
    }
    paths
}

#[test]
fn a_blend_with_no_edge_outside_its_mark_record_blends_the_record_edges() {
    let lane = blend_edge_fixture(vec![
        blend_edge_vector(0, [1, 4, 2, 3], true),
        blend_edge_vector(1, [4, 2, 1, 0], true),
    ]);
    assert_eq!(operand_paths(&lane), ["1,4,2,3", "4,2,1,0"]);
}

#[test]
fn a_blend_naming_edges_by_paths_charges_the_unstated_generator() {
    let noted = |fillet| {
        let mut losses = Vec::new();
        super::super::note_blend_edge_generators(&[fillet], &[], &mut losses);
        losses
    };
    assert!(
        noted(design_fillet(false)).is_empty(),
        "an unresolved selection names no path"
    );
    let losses = noted(design_fillet(true));
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.blend-edge-generator-unstated"
    );
}

#[test]
fn blend_reason_summary_counts_duplicates_and_limits_items() {
    let reasons = (0..20)
        .flat_map(|at| [format!("reason {at}"), format!("reason {at}")])
        .collect::<Vec<_>>();
    let text = super::super::summarize_generator_reasons(&reasons);
    assert_eq!(text.matches("(2)").count(), 8);
    assert!(text.ends_with("12 more reason kinds"));
    let long = super::super::summarize_generator_reasons(&["x".repeat(10_000)]);
    assert!(long.len() < 200);
}
