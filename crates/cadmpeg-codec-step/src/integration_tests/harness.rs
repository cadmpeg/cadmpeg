// SPDX-License-Identifier: Apache-2.0
//! Integration tests for AP242 electrical wire harness exchange (`#5573`):
//! reused connector definitions and occurrences, contact/pin association,
//! shared trunk and branch route geometry, supplied cut length separation,
//! edit/validation diagnostics, independent dimension comparison, AP242 Domain
//! Model XML schema declarations, Part 21 round-trips, loss policies, and
//! standalone AP242 edition validation.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::report::loss::LossKind;

use crate::harness::{
    canonicalize_record, compare_connectivity, compare_grouping, compare_harness,
    compare_physical_geometry, compare_wire_list, duplicate_connector_pin_id, harness_identity,
    mat4_translate, move_wire_branch_end, remove_connector_pin, reorder_connectors, resolved_wires,
    validate_harness, StepConnectorDefinition, StepConnectorOccurrence, StepContactDefinition,
    StepContactInstance, StepHarnessGroupKind, StepHarnessGrouping, StepHarnessRecord,
    StepHarnessWire, StepRouteNode, StepRouteNodeKind, StepRouteSegment, StepRouteSegmentRole,
    StepWireEndpoint,
};
use crate::harness_xml::{read_harness_xml, validate_harness_xml, write_harness_xml};
use crate::loss::StepLossCode;
use crate::native::HARNESS_ARENA;
use crate::reader::validation::ap242_rules::{
    validate_part21_bytes, RuleOutcome, ValidationRequest,
};
use crate::{Ap242XmlSchemaVersion, HarnessExportPolicy, StepCodec, StepSchema, StepWriteOptions};

fn wrap_step(schema: &str, data_lines: &[&str]) -> Vec<u8> {
    let mut out = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('AP242 electrical wire harness'),'2;1');\nFILE_NAME('harness.stp','1970-01-01T00:00:00',(''),(''),'cadmpeg','','');\nFILE_SCHEMA(('{schema}'));\nENDSEC;\nDATA;\n"
    );
    for line in data_lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out.into_bytes()
}

/// Constructs the canonical `#5573` harness fixture:
/// - One connector definition `CONN_2PIN` with contacts `1` and `2`.
/// - Two reused occurrences `J1` (`HARNESS/J1`) and `J2` (`HARNESS/J2`) with
///   distinct local coordinate frames.
/// - Shared `100 mm` trunk segment `T1` (`[0,0,0] -> [100,0,0]`).
/// - Straight `20 mm` branch segment `B1` (`[100,0,0] -> [120,0,0]`) on `W1`.
/// - `W1: J1.1 -> J2.2`, route `["T1", "B1"]` (`120 mm`), supplied cut length `130 mm`.
/// - `W2: J1.2 -> J2.1`, route `["T1"]` (`100 mm`).
/// - Groupings: bundle `BND_MAIN`, sleeve `SLV_TRUNK`, and clamp `CLP_MID`.
fn fixture_5573() -> StepHarnessRecord {
    let def_contacts = vec![
        StepContactDefinition {
            local_id: "1".to_owned(),
            label: "pin-1".to_owned(),
            local_position_mm: [0.0, -2.5, 0.0],
            cavity_index: Some(1),
        },
        StepContactDefinition {
            local_id: "2".to_owned(),
            label: "pin-2".to_owned(),
            local_position_mm: [0.0, 2.5, 0.0],
            cavity_index: Some(2),
        },
    ];
    let make_contacts = |prefix: &str| {
        vec![
            StepContactInstance {
                local_id: "1".to_owned(),
                definition_contact_id: Some("1".to_owned()),
                label: format!("{prefix}.1"),
                local_position_mm: [0.0, -2.5, 0.0],
            },
            StepContactInstance {
                local_id: "2".to_owned(),
                definition_contact_id: Some("2".to_owned()),
                label: format!("{prefix}.2"),
                local_position_mm: [0.0, 2.5, 0.0],
            },
        ]
    };
    let mut rec = StepHarnessRecord {
        id: harness_identity("main_harness"),
        scope: "main_harness".to_owned(),
        xml_schema_version: None,
        xml_namespace: None,
        connector_definitions: vec![StepConnectorDefinition {
            definition_id: "CONN_2PIN".to_owned(),
            name: "Two-Contact Connector".to_owned(),
            contacts: def_contacts,
        }],
        connector_occurrences: vec![
            StepConnectorOccurrence {
                occurrence_id: "J1".to_owned(),
                definition_id: "CONN_2PIN".to_owned(),
                occurrence_path: "HARNESS/J1".to_owned(),
                label: "J1".to_owned(),
                placement: mat4_translate(0.0, 0.0, 0.0),
                contacts: make_contacts("J1"),
            },
            StepConnectorOccurrence {
                occurrence_id: "J2".to_owned(),
                definition_id: "CONN_2PIN".to_owned(),
                occurrence_path: "HARNESS/J2".to_owned(),
                label: "J2".to_owned(),
                placement: mat4_translate(120.0, 0.0, 0.0),
                contacts: make_contacts("J2"),
            },
        ],
        route_nodes: vec![
            StepRouteNode {
                node_id: "N_J1".to_owned(),
                label: "J1 entry".to_owned(),
                position_mm: [0.0, 0.0, 0.0],
                node_kind: StepRouteNodeKind::Connector,
            },
            StepRouteNode {
                node_id: "N_BRANCH".to_owned(),
                label: "Trunk split".to_owned(),
                position_mm: [100.0, 0.0, 0.0],
                node_kind: StepRouteNodeKind::Branch,
            },
            StepRouteNode {
                node_id: "N_W1_END".to_owned(),
                label: "W1 branch end".to_owned(),
                position_mm: [120.0, 0.0, 0.0],
                node_kind: StepRouteNodeKind::End,
            },
        ],
        route_segments: vec![
            StepRouteSegment {
                segment_id: "T1".to_owned(),
                label: "Shared Trunk".to_owned(),
                start_node_id: Some("N_J1".to_owned()),
                end_node_id: Some("N_BRANCH".to_owned()),
                role: StepRouteSegmentRole::Trunk,
                polyline_mm: vec![[0.0, 0.0, 0.0], [100.0, 0.0, 0.0]],
            },
            StepRouteSegment {
                segment_id: "B1".to_owned(),
                label: "W1 Branch".to_owned(),
                start_node_id: Some("N_BRANCH".to_owned()),
                end_node_id: Some("N_W1_END".to_owned()),
                role: StepRouteSegmentRole::Branch,
                polyline_mm: vec![[100.0, 0.0, 0.0], [120.0, 0.0, 0.0]],
            },
        ],
        wires: vec![
            StepHarnessWire {
                wire_id: "W1".to_owned(),
                label: "Wire 1".to_owned(),
                from: StepWireEndpoint {
                    connector_occurrence_id: "J1".to_owned(),
                    contact_local_id: "1".to_owned(),
                },
                to: StepWireEndpoint {
                    connector_occurrence_id: "J2".to_owned(),
                    contact_local_id: "2".to_owned(),
                },
                route_segment_ids: vec!["T1".to_owned(), "B1".to_owned()],
                supplied_cut_length_mm: Some(130.0),
                signal_name: Some("SIG_A".to_owned()),
                gauge_mm2: Some(0.5),
                color: Some("RD".to_owned()),
            },
            StepHarnessWire {
                wire_id: "W2".to_owned(),
                label: "Wire 2".to_owned(),
                from: StepWireEndpoint {
                    connector_occurrence_id: "J1".to_owned(),
                    contact_local_id: "2".to_owned(),
                },
                to: StepWireEndpoint {
                    connector_occurrence_id: "J2".to_owned(),
                    contact_local_id: "1".to_owned(),
                },
                route_segment_ids: vec!["T1".to_owned()],
                supplied_cut_length_mm: None,
                signal_name: Some("SIG_B".to_owned()),
                gauge_mm2: Some(0.5),
                color: Some("BK".to_owned()),
            },
        ],
        groupings: vec![
            StepHarnessGrouping {
                group_id: "BND_MAIN".to_owned(),
                label: "Main Harness Bundle".to_owned(),
                kind: StepHarnessGroupKind::Bundle,
                member_segment_ids: vec!["T1".to_owned()],
                member_wire_ids: vec!["W1".to_owned(), "W2".to_owned()],
                member_occurrence_ids: vec!["J1".to_owned(), "J2".to_owned()],
            },
            StepHarnessGrouping {
                group_id: "SLV_TRUNK".to_owned(),
                label: "Braided Sleeve".to_owned(),
                kind: StepHarnessGroupKind::Sleeve,
                member_segment_ids: vec!["T1".to_owned()],
                member_wire_ids: Vec::new(),
                member_occurrence_ids: Vec::new(),
            },
            StepHarnessGrouping {
                group_id: "CLP_MID".to_owned(),
                label: "Mid-Trunk Clamp".to_owned(),
                kind: StepHarnessGroupKind::Clamp,
                member_segment_ids: vec!["T1".to_owned()],
                member_wire_ids: Vec::new(),
                member_occurrence_ids: Vec::new(),
            },
        ],
        diagnostics: Vec::new(),
    };
    rec.diagnostics = validate_harness(&rec);
    canonicalize_record(&mut rec);
    rec
}

fn fixture_5573_part21(reverse_connectors: bool) -> Vec<u8> {
    let mut lines = vec![
        "#1=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );",
        "#2=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('harness','3D') );",
        "#10=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:scope:scope=main_harness');",
        "#11=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cdef:id=CONN_2PIN;name=Two-Contact Connector');",
        "#12=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cdef_pin:def=CONN_2PIN;id=1;label=pin-1;pos=0,-2.5,0;cavity=1');",
        "#13=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cdef_pin:def=CONN_2PIN;id=2;label=pin-2;pos=0,2.5,0;cavity=2');",
    ];
    let j1 = [
        "#20=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc:id=J1;def=CONN_2PIN;path=HARNESS/J1;label=J1;m=1,0,0,0,0,1,0,0,0,0,1,0,0,0,0,1');",
        "#21=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc_pin:occ=J1;id=1;label=J1.1;def_pin=1;pos=0,-2.5,0');",
        "#22=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc_pin:occ=J1;id=2;label=J1.2;def_pin=2;pos=0,2.5,0');",
    ];
    let j2 = [
        "#30=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc:id=J2;def=CONN_2PIN;path=HARNESS/J2;label=J2;m=1,0,0,120,0,1,0,0,0,0,1,0,0,0,0,1');",
        "#31=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc_pin:occ=J2;id=1;label=J2.1;def_pin=1;pos=0,-2.5,0');",
        "#32=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc_pin:occ=J2;id=2;label=J2.2;def_pin=2;pos=0,2.5,0');",
    ];
    if reverse_connectors {
        lines.extend(j2);
        lines.extend(j1);
    } else {
        lines.extend(j1);
        lines.extend(j2);
    }
    lines.extend([
        "#40=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:rnode:id=N_J1;label=J1 entry;kind=connector;pos=0,0,0');",
        "#41=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:rnode:id=N_BRANCH;label=Trunk split;kind=branch;pos=100,0,0');",
        "#42=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:rnode:id=N_W1_END;label=W1 branch end;kind=end;pos=120,0,0');",
        "#50=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:rseg:id=T1;label=Shared Trunk;role=trunk;start=N_J1;end=N_BRANCH;pts=0,0,0|100,0,0');",
        "#51=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:rseg:id=B1;label=W1 Branch;role=branch;start=N_BRANCH;end=N_W1_END;pts=100,0,0|120,0,0');",
        "#60=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:wire:id=W1;label=Wire 1;from_occ=J1;from_pin=1;to_occ=J2;to_pin=2;segs=T1,B1;cut=130;sig=SIG_A;gauge=0.5;color=RD');",
        "#61=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:wire:id=W2;label=Wire 2;from_occ=J1;from_pin=2;to_occ=J2;to_pin=1;segs=T1;sig=SIG_B;gauge=0.5;color=BK');",
        "#70=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:group:id=BND_MAIN;label=Main Harness Bundle;kind=bundle;segs=T1;wires=W1,W2;occs=J1,J2');",
        "#71=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:group:id=SLV_TRUNK;label=Braided Sleeve;kind=sleeve;segs=T1;wires=;occs=');",
        "#72=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:group:id=CLP_MID;label=Mid-Trunk Clamp;kind=clamp;segs=T1;wires=;occs=');",
        "#90=REPRESENTATION('harness:main_harness',(#10,#11,#12,#13,#20,#21,#22,#30,#31,#32,#40,#41,#42,#50,#51,#60,#61,#70,#71,#72),#2);",
    ]);
    wrap_step(StepSchema::Ap242Edition3.file_schema(), &lines)
}

fn decode_harness(bytes: &[u8]) -> (StepHarnessRecord, Vec<LossKind>) {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode STEP harness fixture");
    let losses = decoded
        .report()
        .losses
        .iter()
        .map(|l| l.code.clone())
        .collect();
    let arena = decoded
        .ir()
        .native
        .namespace_any("step")
        .and_then(|ns| ns.arenas().get(HARNESS_ARENA))
        .expect("harness arena present");
    assert_eq!(arena.len(), 1, "expected exactly one harness record");
    let val = cadmpeg_core::serde_erase::json::to_value(&arena[0]).expect("serialize record");
    let rec: StepHarnessRecord =
        cadmpeg_core::serde_erase::json::from_value(val).expect("deserialize record");
    (rec, losses)
}

fn encode_roundtrip(
    source_bytes: &[u8],
    schema: StepSchema,
    policy: HarnessExportPolicy,
) -> Result<(Vec<u8>, Vec<LossKind>), String> {
    let codec = StepCodec::default();
    let decoded = codec
        .decode(&mut Cursor::new(source_bytes), &DecodeOptions::default())
        .expect("decode source");
    let writer_codec = StepCodec {
        options: StepWriteOptions {
            harness_policy: policy,
            ..StepWriteOptions::default()
        },
    };
    let descriptor = schema.descriptor();
    let req = TargetRequest::Explicit(descriptor.id.as_str());
    let plan = writer_codec
        .plan(EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity())).with_target(req))
        .map_err(|e| format!("{e}"))?;
    let mut out = Vec::new();
    let report = plan.write_to(&mut out).map_err(|e| format!("{e}"))?;
    let losses = report.losses.into_iter().map(|l| l.code).collect();
    Ok((out, losses))
}

fn assert_no_harness_losses(losses: &[LossKind], context: &str) {
    let harness: Vec<&LossKind> = losses
        .iter()
        .filter(|l| l.namespace() == "step" && l.local_code().starts_with("harness."))
        .collect();
    assert!(
        harness.is_empty(),
        "unexpected harness losses during {context}: {harness:?}"
    );
}

#[test]
fn part21_harness_round_trips_endpoints_shared_trunk_frames_and_cut_length() {
    let src = fixture_5573_part21(false);
    let (decoded, losses) = decode_harness(&src);
    assert_no_harness_losses(&losses, "initial decode");
    assert!(decoded.diagnostics.is_empty());

    // Two occurrences of one shared connector definition.
    assert_eq!(decoded.connector_definitions.len(), 1);
    assert_eq!(decoded.connector_definitions[0].definition_id, "CONN_2PIN");
    assert_eq!(decoded.connector_occurrences.len(), 2);
    assert_eq!(decoded.connector_occurrences[0].occurrence_id, "J1");
    assert_eq!(
        decoded.connector_occurrences[0].occurrence_path,
        "HARNESS/J1"
    );
    assert_eq!(decoded.connector_occurrences[0].placement[3], 0.0);
    assert_eq!(decoded.connector_occurrences[1].occurrence_id, "J2");
    assert_eq!(
        decoded.connector_occurrences[1].occurrence_path,
        "HARNESS/J2"
    );
    assert_eq!(decoded.connector_occurrences[1].placement[3], 120.0);

    // Endpoint pairs & shared segment identity.
    let w1 = decoded.wires.iter().find(|w| w.wire_id == "W1").unwrap();
    let w2 = decoded.wires.iter().find(|w| w.wire_id == "W2").unwrap();
    assert_eq!(w1.from.display(), "J1.1");
    assert_eq!(w1.to.display(), "J2.2");
    assert_eq!(w1.route_segment_ids, vec!["T1", "B1"]);
    assert_eq!(w2.from.display(), "J1.2");
    assert_eq!(w2.to.display(), "J2.1");
    assert_eq!(w2.route_segment_ids, vec!["T1"]);
    assert_eq!(w1.route_segment_ids[0], w2.route_segment_ids[0]);

    let summary = w1.length_summary(&decoded).expect("W1 length summary");
    assert!((summary.computed_route - 120.0).abs() < 1e-6);
    assert_eq!(summary.supplied_cut, Some(130.0));
    assert!((summary.slack.unwrap() - 10.0).abs() < 1e-6);

    // Deterministic Part 21 round-trip.
    let (out1, write_losses1) = encode_roundtrip(
        &src,
        StepSchema::Ap242Edition3,
        HarnessExportPolicy::RefuseLossy,
    )
    .expect("AP242 E3 lossless write");
    let (out2, _) = encode_roundtrip(
        &src,
        StepSchema::Ap242Edition3,
        HarnessExportPolicy::RefuseLossy,
    )
    .expect("repeat write");
    assert_no_harness_losses(&write_losses1, "AP242-E3 export");
    assert_eq!(out1, out2, "Part 21 harness output must be deterministic");

    let (redecoded, relosses) = decode_harness(&out1);
    assert_no_harness_losses(&relosses, "round-trip decode");
    let cmp = compare_harness(&decoded, &redecoded);
    assert!(cmp.physical_geometry.equal, "{:?}", cmp.physical_geometry);
    assert!(cmp.wire_list.equal, "{:?}", cmp.wire_list);
    assert!(cmp.connectivity.equal, "{:?}", cmp.connectivity);
    assert!(cmp.grouping.equal, "{:?}", cmp.grouping);
}

#[test]
fn reordering_connectors_leaves_both_wire_connections_intact() {
    let forward = fixture_5573_part21(false);
    let reversed = fixture_5573_part21(true);
    let (rec_fwd, _) = decode_harness(&forward);
    let (rec_rev, _) = decode_harness(&reversed);

    assert_eq!(
        rec_fwd, rec_rev,
        "Part 21 decode must be record-order invariant"
    );
    let reordered = reorder_connectors(&rec_fwd, &["J2", "J1"]);
    assert_eq!(reordered.connector_occurrences[0].occurrence_id, "J2");
    assert_eq!(reordered.connector_occurrences[1].occurrence_id, "J1");
    assert!(validate_harness(&reordered).is_empty());

    let cmp = compare_harness(&rec_fwd, &reordered);
    assert!(cmp.physical_geometry.equal);
    assert!(cmp.wire_list.equal);
    assert!(cmp.connectivity.equal);
    assert!(cmp.grouping.equal);
}

#[test]
fn moving_w1_branch_end_5mm_updates_route_to_125mm_while_preserving_130mm_cut_length() {
    let base = fixture_5573();
    let mut edited = base.clone();
    let new_len = move_wire_branch_end(&mut edited, "W1", 5.0).expect("move branch end");
    assert!((new_len - 125.0).abs() < 1e-6);

    let w1 = edited.wires.iter().find(|w| w.wire_id == "W1").unwrap();
    let summary = w1.length_summary(&edited).expect("W1 length summary");
    assert!((summary.computed_route - 125.0).abs() < 1e-6);
    assert_eq!(summary.supplied_cut, Some(130.0));
    assert!((summary.slack.unwrap() - 5.0).abs() < 1e-6);
    assert!(
        edited.diagnostics.is_empty(),
        "valid positive slack (130 >= 125) must not raise diagnostics: {:?}",
        edited.diagnostics
    );

    // Geometry changed, while wire list, connectivity, and grouping stayed equal.
    let cmp = compare_harness(&base, &edited);
    assert!(!cmp.physical_geometry.equal);
    assert!(cmp.wire_list.equal);
    assert!(cmp.connectivity.equal);
    assert!(cmp.grouping.equal);

    // Negative slack (route exceeds supplied cut length) triggers explicit diagnostic.
    let mut too_short = edited.clone();
    let short_len = move_wire_branch_end(&mut too_short, "W1", 10.0).expect("move branch end +10");
    assert!((short_len - 135.0).abs() < 1e-6);
    assert!(
        too_short.diagnostics.iter().any(
            |d| d.code == "harness.route-cut-length-diverged" && d.affected_path.contains("W1")
        ),
        "expected route-cut-length-diverged on W1, got {:?}",
        too_short.diagnostics
    );
}

#[test]
fn removing_or_duplicating_j2_pin_2_flags_w1_while_w2_stays_usable() {
    // Case 1: remove J2.2.
    let mut removed = fixture_5573();
    let count = remove_connector_pin(&mut removed, "J2", "2").expect("remove J2.2");
    assert_eq!(count, 1);
    let diags = &removed.diagnostics;
    assert!(
        diags
            .iter()
            .any(|d| d.code == "harness.unresolved-pin" && d.affected_path == "wire:W1:to:J2.2"),
        "expected unresolved W1->J2.2 diagnostic, got {diags:?}"
    );
    let usable = resolved_wires(&removed);
    assert_eq!(usable.len(), 1);
    assert_eq!(usable[0].wire_id, "W2");

    // Case 2: append duplicate local ID "2" on J2 (ambiguous J2.2).
    let mut dup_same = fixture_5573();
    duplicate_connector_pin_id(&mut dup_same, "J2", "2", "2").expect("dup J2.2");
    assert!(
        dup_same
            .diagnostics
            .iter()
            .any(|d| d.code == "harness.duplicate-pin-id" && d.affected_path == "wire:W1:to:J2.2"),
        "expected duplicate-pin-id on W1->J2.2, got {:?}",
        dup_same.diagnostics
    );
    let usable_dup = resolved_wires(&dup_same);
    assert_eq!(usable_dup.len(), 1);
    assert_eq!(usable_dup[0].wire_id, "W2");

    // Case 3: replace J2.2's local ID with duplicate "1" (J2.2 missing, J2.1 ambiguous).
    let mut replaced_dup = fixture_5573();
    duplicate_connector_pin_id(&mut replaced_dup, "J2", "2", "1").expect("replace J2.2 with 1");
    assert!(
        replaced_dup
            .diagnostics
            .iter()
            .any(|d| d.code == "harness.unresolved-pin" && d.affected_path == "wire:W1:to:J2.2"),
        "expected unresolved W1->J2.2, got {:?}",
        replaced_dup.diagnostics
    );
    assert!(
        replaced_dup
            .diagnostics
            .iter()
            .any(|d| d.code == "harness.duplicate-pin-id" && d.affected_path == "wire:W2:to:J2.1"),
        "expected duplicate W2->J2.1, got {:?}",
        replaced_dup.diagnostics
    );
}

#[test]
fn independent_comparisons_isolate_geometry_wire_list_connectivity_and_grouping() {
    let base = fixture_5573();

    // Geometry-only edit.
    let mut geom = base.clone();
    move_wire_branch_end(&mut geom, "W1", 5.0).unwrap();
    assert!(!compare_physical_geometry(&base, &geom).equal);
    assert!(compare_wire_list(&base, &geom).equal);
    assert!(compare_connectivity(&base, &geom).equal);
    assert!(compare_grouping(&base, &geom).equal);

    // Wire-list-only edit (color / cut length).
    let mut wlist = base.clone();
    wlist.wires[0].color = Some("BU".to_owned());
    assert!(compare_physical_geometry(&base, &wlist).equal);
    assert!(!compare_wire_list(&base, &wlist).equal);
    assert!(compare_connectivity(&base, &wlist).equal);
    assert!(compare_grouping(&base, &wlist).equal);

    // Connectivity-only edit (swap W1/W2 destinations).
    let mut conn = base.clone();
    let w1_to = conn.wires[0].to.clone();
    let w2_to = conn.wires[1].to.clone();
    conn.wires[0].to = w2_to;
    conn.wires[1].to = w1_to;
    assert!(compare_physical_geometry(&base, &conn).equal);
    assert!(compare_wire_list(&base, &conn).equal);
    assert!(!compare_connectivity(&base, &conn).equal);
    assert!(compare_grouping(&base, &conn).equal);

    // Grouping-only edit.
    let mut grp = base.clone();
    grp.groupings.push(StepHarnessGrouping {
        group_id: "PRT_B1".to_owned(),
        label: "Branch Protection".to_owned(),
        kind: StepHarnessGroupKind::Protection,
        member_segment_ids: vec!["B1".to_owned()],
        member_wire_ids: vec!["W1".to_owned()],
        member_occurrence_ids: Vec::new(),
    });
    assert!(compare_physical_geometry(&base, &grp).equal);
    assert!(compare_wire_list(&base, &grp).equal);
    assert!(compare_connectivity(&base, &grp).equal);
    assert!(!compare_grouping(&base, &grp).equal);
}

#[test]
fn ap242_xml_profile_declares_schema_version_and_round_trips_separately_from_part21() {
    let base = fixture_5573();
    for version in [
        Ap242XmlSchemaVersion::DomainModelEd1,
        Ap242XmlSchemaVersion::DomainModelEd3,
        Ap242XmlSchemaVersion::DomainModelEd4,
        Ap242XmlSchemaVersion::DomainModelEd5,
    ] {
        let xml_bytes = write_harness_xml(&base, version).expect("write harness XML");
        let xml_text = std::str::from_utf8(&xml_bytes).expect("utf-8 XML");
        assert!(xml_text.contains(version.namespace()));
        assert!(xml_text.contains(&format!(
            "<SchemaVersion>{}</SchemaVersion>",
            version.version_id()
        )));

        let round_tripped = read_harness_xml(&xml_bytes).expect("read harness XML");
        assert_eq!(
            round_tripped.xml_schema_version.as_deref(),
            Some(version.version_id())
        );
        assert_eq!(
            round_tripped.xml_namespace.as_deref(),
            Some(version.namespace())
        );
        let cmp = compare_harness(&base, &round_tripped);
        assert!(cmp.physical_geometry.equal);
        assert!(cmp.wire_list.equal);
        assert!(cmp.connectivity.equal);
        assert!(cmp.grouping.equal);

        // Matching expected schema passes validation; mismatched fails.
        assert!(validate_harness_xml(&xml_bytes, Some(version)).is_empty());
        let other = if version == Ap242XmlSchemaVersion::DomainModelEd5 {
            Ap242XmlSchemaVersion::DomainModelEd1
        } else {
            Ap242XmlSchemaVersion::DomainModelEd5
        };
        let mismatch = validate_harness_xml(&xml_bytes, Some(other));
        assert!(
            mismatch.iter().any(|d| d.code == "harness.schema-mismatch"),
            "expected schema mismatch for {version:?} vs {other:?}: {mismatch:?}"
        );
    }

    // BO-Model schema is rejected for electrical harness Domain Model XML.
    assert!(write_harness_xml(&base, Ap242XmlSchemaVersion::BoModelEd2).is_err());

    let mut unwritable = fixture_5573();
    unwritable.scope.push('\u{1}');
    assert!(write_harness_xml(&unwritable, Ap242XmlSchemaVersion::DomainModelEd5).is_err());

    // Header SchemaVersion contradicting namespace is rejected.
    let ed5 = write_harness_xml(&base, Ap242XmlSchemaVersion::DomainModelEd5).unwrap();
    let tampered = String::from_utf8(ed5)
        .unwrap()
        .replace("10303-4442-ed-5", "10303-4442-ed-1");
    assert!(read_harness_xml(tampered.as_bytes()).is_err());
}

#[test]
fn unsupported_output_targets_name_affected_wire_and_route_and_refuse_lossy() {
    let src = fixture_5573_part21(false);
    for target in [
        StepSchema::Ap203Edition1,
        StepSchema::Ap203Edition2,
        StepSchema::Ap214,
    ] {
        // BestEffort emits named loss notes referencing W1, W2, T1, B1.
        let (_, losses) = encode_roundtrip(&src, target, HarnessExportPolicy::BestEffort)
            .expect("BestEffort should succeed on older target");
        let schema_unavail = StepLossCode::HarnessSchemaUnavailable.kind();
        let mapping_unsup = StepLossCode::HarnessMappingUnsupported.kind();
        assert!(
            losses.contains(&schema_unavail),
            "expected harness.schema-unavailable for {target:?}, got {losses:?}"
        );
        assert!(
            losses.contains(&mapping_unsup),
            "expected harness.mapping-unsupported for {target:?}, got {losses:?}"
        );

        // RefuseLossy fails and names affected wire and route.
        let err = encode_roundtrip(&src, target, HarnessExportPolicy::RefuseLossy)
            .expect_err("RefuseLossy must reject unsupported target");
        assert!(err.contains("W1"), "error should name W1: {err}");
        assert!(err.contains("W2"), "error should name W2: {err}");
        assert!(err.contains("T1"), "error should name T1: {err}");
        assert!(err.contains("B1"), "error should name B1: {err}");
    }
}

#[test]
fn standalone_ap242_validation_checks_harness_without_source_sidecar() {
    let valid_bytes = fixture_5573_part21(false);
    let report = validate_part21_bytes(
        &valid_bytes,
        &ValidationRequest::new("synthetic_harness.stp", None),
    );
    assert_eq!(
        report.outcomes_for("AP242-E3::electrical_wire_harness"),
        vec![RuleOutcome::Pass],
        "expected Pass finding, got {:?}",
        report.findings_for("AP242-E3::electrical_wire_harness")
    );

    // Non-harness STEP exchange reports EmptyPopulation.
    let ir = unit_cube().expect("unit cube");
    let mut cube_bytes = Vec::new();
    crate::export::write_step(
        &ir,
        &mut cube_bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions::default(),
    )
    .expect("write cube");
    let cube_report =
        validate_part21_bytes(&cube_bytes, &ValidationRequest::new("unit_cube.stp", None));
    assert_eq!(
        cube_report.outcomes_for("AP242-E3::electrical_wire_harness"),
        vec![RuleOutcome::EmptyPopulation]
    );

    // Mutate Part 21 bytes to drop J2.2 contact and validate offline.
    let broken_text = String::from_utf8(valid_bytes)
        .unwrap()
        .replace(
            "#32=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc_pin:occ=J2;id=2;label=J2.2;def_pin=2;pos=0,2.5,0');",
            "#32=DESCRIPTIVE_REPRESENTATION_ITEM('cadmpeg_harness','cadmpeg.harness.v1:cocc_pin:occ=J2;id=3;label=J2.3;def_pin=3;pos=0,7.5,0');",
        );
    let broken_report = validate_part21_bytes(
        broken_text.as_bytes(),
        &ValidationRequest::new("broken_harness.stp", None),
    );
    assert!(broken_report.has_failure("AP242-E3::electrical_wire_harness"));
    let fails = broken_report.failures_for("AP242-E3::electrical_wire_harness");
    assert!(
        fails
            .iter()
            .any(|f| f.detail.contains("J2.2") && f.detail.contains("W1")),
        "expected failure naming W1 and J2.2, got {fails:?}"
    );
}

#[test]
fn a_non_finite_coordinate_leaves_its_point_out_of_the_export() {
    let mut record = fixture_5573();
    record.route_nodes[0].position_mm[0] = f64::NAN;
    let mut emitter = crate::writer::Emitter::for_schema(StepSchema::Ap242Edition3);
    crate::export::harness::emit_records(
        &mut emitter,
        std::slice::from_ref(&record),
        StepSchema::Ap242Edition3,
    );
    assert!(!emitter.drop_non_finite().is_empty());
    let mut data = Vec::new();
    emitter.write_data(&mut data).unwrap();
    assert!(!String::from_utf8(data).unwrap().contains("NaN.0"));
}
