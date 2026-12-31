// SPDX-License-Identifier: Apache-2.0

use super::{CadirRead, ReadFailure, ReadOptions};
use crate::examples::unit_cube;
use crate::report::strictness::Strictness;
use crate::report::Severity;
use crate::test_support::document_read::{codes, listed, points, read};
use crate::CadIr;
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use serde_json::Value;

mod stand_ins;

fn wire() -> (CadIr, Value) {
    let ir = unit_cube().unwrap();
    let value = json::to_value(&ir).unwrap();
    (ir, value)
}

#[test]
fn canonical_text_reads_with_an_empty_report() {
    let (ir, value) = wire();
    let read = read(value.to_string().as_bytes());
    assert_eq!(read.document, ir);
    assert!(read.report.is_empty(), "{:?}", read.report);
}

#[test]
fn an_unreadable_name_entry_leaves_the_other_names() {
    let (ir, mut value) = wire();
    let faces = &ir.geometry.faces;
    let entry = |id: &str, kind: &str| {
        json!([
            {"kind": "face", "value": id},
            {"native": {"codec": "test", "value": {"kind": kind, "value": "name"}}}
        ])
    };
    let names = vec![
        entry(faces[0].id.as_str(), "future"),
        entry(faces[1].id.as_str(), "text"),
    ];
    value["design"]["names"] = json!(names);
    let result = read(value.to_string().as_bytes());
    let written = json::to_value(&result.document).unwrap();
    assert_eq!(
        written["design"]["names"],
        json!([entry(faces[1].id.as_str(), "text")])
    );
    assert_eq!(codes(&result.report), ["decode/record.undecoded"]);
}

#[test]
fn a_partial_process_is_completed() {
    let (ir, mut value) = wire();
    value["process"] = json!({"setups": []});
    let read = read(value.to_string().as_bytes());
    assert_eq!(read.document, ir);
    let omitted = json::to_value(&ir.process)
        .unwrap()
        .as_object()
        .unwrap()
        .keys()
        .filter(|key| key.as_str() != "setups")
        .count();
    assert_eq!(
        codes(&read.report),
        vec!["read/spelling.normalized"; omitted]
    );
    let written = json::to_value(&read.document).unwrap();
    assert_eq!(written["process"], json::to_value(&ir.process).unwrap());
    assert_eq!(written["scope"]["process"], json!(true));
}

/// A root member the reader does not know is not stated (§3.3).
#[test]
fn a_removed_root_member_is_ignored_and_reported() {
    let (ir, mut value) = wire();
    value["future"] = json!({"setups": []});
    let read = read(value.to_string().as_bytes());
    assert_eq!(read.document, ir);
    assert_eq!(codes(&read.report), ["read/member.ignored"]);
    let written = json::to_value(&read.document).unwrap();
    assert!(written.get("future").is_none());
}

#[test]
fn a_removed_product_member_gives_the_definition_up() {
    let (_, mut value) = wire();
    let definition = &mut value["model"]["product_definitions"][0];
    definition["tessellations"] = json!([]);
    let read = read(value.to_string().as_bytes());
    assert_eq!(codes(&read.report), ["decode/record.undecoded"]);
    let written = json::to_value(&read.document).unwrap();
    let definition = &written["model"]["product_definitions"][0];
    assert_eq!(definition["unstated"], json!("members"));
    assert!(definition.get("tessellations").is_none());
}

#[test]
fn product_members_no_decoder_states_read_back() {
    let (_, mut value) = wire();
    let definition = &mut value["model"]["product_definitions"][0];
    let members = json!({
        "generated_from": {"configuration": {"kind": "named", "value": "base"}},
        "representations": [{"name": "light"}],
        "default_representation": {"kind": "full"},
        "active": false
    });
    for (key, member) in members.as_object().unwrap() {
        assert!(definition.get(key).is_none(), "{key}");
        definition[key] = member.clone();
    }
    let read = read(value.to_string().as_bytes());
    assert!(read.report.is_empty(), "{:?}", read.report);
    let written = json::to_value(&read.document).unwrap();
    assert_eq!(
        written["model"]["product_definitions"],
        value["model"]["product_definitions"]
    );
}

/// A list that names a body only a given-up stored state holds is given up
/// with it (§8.1).
#[test]
fn a_given_up_state_takes_the_list_that_names_its_body() {
    let mut ir = crate::test_support::design::document();
    let scope = ir.design.evaluations[0].scope.clone();
    let mut record = ir.geometry.bodies[0].clone();
    record.id = crate::ids::BodyId::mint("test:design:body#stored").unwrap();
    let delta = &mut ir.design.evaluations[0].content.as_mut().unwrap().delta;
    delta.records.bodies.push(record);
    ir.finalize();
    let mut value = json::to_value(&ir).unwrap();
    let definitions = value["model"]["product_definitions"]
        .as_array_mut()
        .unwrap();
    let at = definitions
        .iter()
        .position(|record| record["id"] == json!(scope.as_str()))
        .unwrap();
    let list = |body: &str| {
        json!([{"name": "shown", "content": {
            "kind": "listed", "bodies": [body], "features": [], "occurrences": []
        }}])
    };
    for (body, lost) in [
        ("test:design:body#stored", true),
        ("test:design:body#absent", false),
    ] {
        let mut value = value.clone();
        value["model"]["product_definitions"][at]["representations"] = list(body);
        value["design"]["evaluations"][0]["content"]["base"] = json!({"kind": "future"});
        let read = read(value.to_string().as_bytes());
        let definition = read
            .document
            .model
            .product_definitions
            .iter()
            .find(|definition| definition.id == scope)
            .unwrap();
        let shown = &definition.representations.as_ref().unwrap()[0];
        assert_eq!(shown.content.is_none(), lost, "{body}: {:?}", read.report);
        assert_eq!(definition.unstated.is_some(), lost, "{body}");
    }
}

/// A scope that breaks a rule of §2.1 is read and written as stated; the
/// breach is a part 10 finding (§3.3).
#[test]
fn a_scope_that_breaks_its_rules_is_read_as_written() {
    let (_, mut value) = wire();
    for scope in [
        json!({"model": false, "design": true, "process": false}),
        json!({"model": false, "design": false, "process": false}),
    ] {
        value["scope"] = scope.clone();
        let read = read(value.to_string().as_bytes());
        assert!(read.report.is_empty(), "{:?}", read.report);
        assert_eq!(json::to_value(read.document.scope()).unwrap(), scope);
        assert!(!read.document.scope_violations().is_empty());
        assert_eq!(json::to_value(&read.document).unwrap()["scope"], scope);
    }
}

#[test]
fn an_arena_out_of_order_is_sorted_and_the_strict_reader_refuses_it() {
    let (ir, mut value) = wire();
    points(&mut value).swap(0, 1);
    let text = value.to_string();
    let read = read(text.as_bytes());
    assert_eq!(read.document, ir);
    assert_eq!(codes(&read.report), ["read/spelling.normalized"]);
    assert!(CadIr::from_json(&text).is_err());

    let strict = ReadOptions {
        strictness: Strictness {
            floor: Some(Severity::Info),
            ..Strictness::default()
        },
        ..ReadOptions::default()
    };
    assert!(matches!(
        CadIr::read(text.as_bytes(), &strict),
        Err(ReadFailure::StrictRejected { entry: 0, .. })
    ));
}

#[test]
fn an_id_restated_with_one_value_is_read_once() {
    let (ir, mut value) = wire();
    let copy = points(&mut value)[0].clone();
    points(&mut value).insert(1, copy);
    let text = value.to_string();
    let read = read(text.as_bytes());
    assert_eq!(read.document, ir);
    assert_eq!(codes(&read.report), ["read/spelling.normalized"]);
    assert!(CadIr::from_json(&text).is_err());
}

#[test]
fn an_id_restated_with_different_values_keeps_no_copy() {
    let (ir, mut value) = wire();
    let mut copy = points(&mut value)[0].clone();
    copy["position"] = points(&mut value)[1]["position"].clone();
    points(&mut value).insert(1, copy);
    let read = read(value.to_string().as_bytes());
    assert_eq!(
        read.document.geometry.points.len(),
        ir.geometry.points.len() - 1
    );
    assert_eq!(codes(&read.report), ["read/record.repeated"]);
    assert_eq!(read.document.native_unknowns("cadir").unwrap().len(), 2);
}

/// §3.6: the arenas that a release added inside version 11.
#[test]
fn an_added_arena_is_omitted_while_empty_and_read_in_each_spelling() {
    let added = [
        ("model", "saved_views"),
        ("design", "welds"),
        ("design", "cable_routes"),
        ("design", "motion_studies"),
        ("design", "motion_traces"),
        ("design", "contact_sets"),
        ("design", "configuration_rules"),
    ];
    let (ir, mut value) = wire();
    for (home, arena) in added {
        assert!(value[home].get(arena).is_none(), "{home}.{arena}");
    }
    let omitted = read(value.to_string().as_bytes());
    assert_eq!(omitted.document, ir);
    assert!(omitted.report.is_empty(), "{:?}", omitted.report);
    for (home, arena) in added {
        value[home][arena] = json!([]);
    }
    let stated = read(value.to_string().as_bytes());
    assert_eq!(stated.document, ir);
    assert!(stated.report.is_empty(), "{:?}", stated.report);
}

#[test]
fn removed_view_presentations_are_ignored_with_a_report() {
    let (ir, mut value) = wire();
    value["model"]["view_presentations"] =
        json!([{"id": "test:model:view#1", "order": 0, "properties": {}}]);
    let result = read(value.to_string().as_bytes());
    assert_eq!(result.document, ir);
    assert_eq!(codes(&result.report), ["read/member.ignored"]);
    assert!(result.report[0].message.contains("view_presentations"));
}

#[test]
fn a_member_spelled_in_another_case_is_read_and_an_unknown_root_member_is_left_out() {
    let (ir, mut value) = wire();
    let point = points(&mut value)[0].as_object_mut().unwrap();
    let position = point.remove("position").unwrap();
    point.insert("Position".into(), position);
    let root = value.as_object_mut().unwrap();
    let fragment = root.remove("fragment").unwrap();
    root.insert("Fragment".into(), fragment);
    root.insert("extra".into(), json!(1));
    let read = read(value.to_string().as_bytes());
    assert_eq!(read.document, ir);
    let mut codes = codes(&read.report);
    codes.sort();
    assert_eq!(
        codes,
        [
            "read/member.ignored",
            "read/spelling.normalized",
            "read/spelling.normalized",
        ]
    );
}

#[test]
fn an_invalid_utf8_sequence_in_a_string_is_replaced() {
    let mut ir = unit_cube().unwrap();
    ir.model.product_definitions[0].part_number = Some("ab".into());
    let text = json::to_string(&ir).unwrap();
    let marker = "\"part_number\":\"ab\"";
    assert_eq!(text.matches(marker).count(), 1);
    let bytes = text
        .replace(marker, "\"part_number\":\"a\u{1}b\"")
        .into_bytes()
        .into_iter()
        .map(|byte| if byte == 1 { 0xFF } else { byte })
        .collect::<Vec<u8>>();
    let read = read(&bytes);
    assert_eq!(
        read.document.model.product_definitions[0]
            .part_number
            .as_deref(),
        Some("a\u{FFFD}b")
    );
    assert_eq!(codes(&read.report), ["read/value.normalized"]);
}

#[test]
fn a_record_its_type_refuses_is_given_up_and_the_rest_is_read() {
    let (ir, mut value) = wire();
    points(&mut value)[0]["position"] = json!("not a point");
    let read = read(value.to_string().as_bytes());
    assert_eq!(read.document.geometry.points[..], ir.geometry.points[1..]);
    assert_eq!(codes(&read.report), ["decode/record.unreadable"]);
    let reason = &read.report[0].message;
    assert!(reason.contains("invalid type"), "{reason}");
    assert!(!reason.contains(" at line "), "{reason}");
    assert_eq!(read.document.native_unknowns("cadir").unwrap().len(), 1);
}

#[test]
fn text_that_stops_being_json_keeps_every_record_read_before_it() {
    let ir = unit_cube().unwrap();
    let text = json::to_string(&ir).unwrap();
    let second = json::to_string(&ir.geometry.points[1]).unwrap();
    let cut = text.find(&second).unwrap() + second.len() / 2;
    let read = read(&text.as_bytes()[..cut]);
    assert_eq!(read.document.geometry.points[..], ir.geometry.points[..1]);
    assert!(codes(&read.report).contains(&"decode/record.unreadable".to_owned()));
    assert_eq!(read.document.native_unknowns("cadir").unwrap().len(), 1);
}

#[test]
fn another_version_other_units_and_no_object_refuse_the_read() {
    let (_, mut value) = wire();
    value["ir_version"] = json!("10");
    assert!(matches!(
        CadIr::read(value.to_string().as_bytes(), &ReadOptions::default()),
        Err(ReadFailure::Version(_))
    ));
    let (_, mut value) = wire();
    value.as_object_mut().unwrap().remove("units");
    assert!(matches!(
        CadIr::read(value.to_string().as_bytes(), &ReadOptions::default()),
        Err(ReadFailure::Units(_))
    ));
    assert!(matches!(
        CadIr::read(b"[]", &ReadOptions::default()),
        Err(ReadFailure::Malformed(_))
    ));
}

/// A given-up part retains the canonical JSON of its text in the read's
/// fidelity, under the id of its `unknowns` stub, and the stub links to the
/// document (§3.3).
#[test]
fn a_given_up_part_retains_the_canonical_json_of_its_text() {
    let (_, mut value) = wire();
    points(&mut value)[0]["position"] = json!("not a point");
    let record = points(&mut value)[0].clone();
    let read = read(json::to_string_pretty(&value).unwrap().as_bytes());
    let stubs = read.document.native_unknowns("cadir").unwrap();
    let [stub] = stubs.as_slice() else {
        panic!("one stub: {stubs:?}");
    };
    assert!(stub.links.is_empty());
    let retained = read.fidelity.retained_record(stub.id.as_str()).unwrap();
    let text = crate::hash::finite_json::to_canonical_json_string(&record).unwrap();
    assert_eq!(retained.data(), Some(text.as_bytes()));
}

/// A sidecar read with the document loses the annotations of each record
/// the read gives up and of each record it drops with one, keeps those of a
/// record the read keeps, and gains the retained text of each part the read
/// gives up (§3.3).
#[test]
fn a_given_up_record_takes_the_annotations_of_its_sidecar() {
    let (ir, mut value) = wire();
    let point = ir.geometry.points[0].id.as_str().to_owned();
    points(&mut value)[0]["position"] = json!("not a point");
    let read = read(value.to_string().as_bytes());
    let [entry] = read.report.as_slice() else {
        panic!("one entry: {:?}", read.report);
    };
    let dropped = listed(&entry.message, "dropped");
    let marked = listed(&entry.message, "marked");
    assert!(dropped.contains(&point.as_str()), "{}", entry.message);
    let [kept, ..] = marked.as_slice() else {
        panic!("a marked record: {}", entry.message);
    };
    let kept = (*kept).to_owned();
    let dropped: Vec<String> = dropped.into_iter().map(str::to_owned).collect();
    let stub = read.document.native_unknowns("cadir").unwrap()[0]
        .id
        .clone();
    let stream = crate::annotations::StreamHandle::new(crate::stream_name!("test:source"));
    let mut annotations = crate::AnnotationBuilder::new();
    for id in dropped.iter().chain([&kept]) {
        annotations.note(id, &stream, 0, None);
    }
    let mut sidecar =
        crate::SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(b"test source"));
    sidecar.annotations = annotations.build();

    let (document, report, fidelity) = read.with_sidecar(sidecar).unwrap();

    let keys: Vec<&str> = fidelity
        .annotations
        .provenance
        .keys()
        .map(crate::annotations::AnnotationKey::as_str)
        .collect();
    assert_eq!(keys, [kept.as_str()]);
    assert!(fidelity.retained_record(stub.as_str()).is_some());
    assert_eq!(report.len(), 1);
    assert!(document
        .geometry
        .points
        .iter()
        .all(|kept| kept.id.as_str() != point));
}

/// A sidecar read with the document loses the annotations of each record
/// of a stored state's delta that the read drops with a given-up record,
/// under the record's key in that state, and keeps those of the state
/// (§3.2, §3.3).
#[test]
fn a_given_up_record_takes_the_annotations_of_the_delta_records_it_drops() {
    let mut ir = crate::test_support::design::document();
    let face = ir.geometry.faces[0].clone();
    let shell = face.shell.clone();
    let own = crate::topology::Face {
        id: crate::ids::FaceId::mint("test:design:face#delta").unwrap(),
        ..face.clone()
    };
    let evaluation = ir.design.evaluations[0].id.clone();
    ir.design.evaluations[0]
        .content
        .as_mut()
        .expect("the fixture stores the state")
        .delta
        .records
        .faces = vec![face.clone(), own.clone()];
    ir.finalize();
    let mut value = json::to_value(&ir).unwrap();
    value["geometry"]["shells"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|record| record["id"] == json!(shell.as_str()))
        .expect("the face's shell")["region"] = json!([]);
    let read = read(value.to_string().as_bytes());
    assert!(
        codes(&read.report).contains(&"decode/record.unreadable".to_owned()),
        "{:?}",
        read.report
    );

    let qualified = [
        crate::annotations::AnnotationKey::in_delta(&evaluation, &face.id),
        crate::annotations::AnnotationKey::in_delta(&evaluation, &own.id),
    ];
    let stream = crate::annotations::StreamHandle::new(crate::stream_name!("test:source"));
    let mut annotations = crate::AnnotationBuilder::new();
    for key in qualified
        .iter()
        .cloned()
        .chain([crate::annotations::AnnotationKey::from(&evaluation)])
    {
        annotations.note(&key, &stream, 0, None);
    }
    let mut sidecar =
        crate::SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(b"test source"));
    sidecar.annotations = annotations.build();

    let (_, _, fidelity) = read.with_sidecar(sidecar).unwrap();

    let keys: Vec<&str> = fidelity
        .annotations
        .provenance
        .keys()
        .map(crate::annotations::AnnotationKey::as_str)
        .collect();
    assert_eq!(keys, [evaluation.as_str()]);
}

/// A release that stops on an error after it dropped records keeps the id
/// of each record it dropped, so a sidecar read with the document loses
/// their annotations (§3.3).
#[test]
fn a_release_that_stops_on_an_error_keeps_the_records_it_dropped() {
    use cadmpeg_core::text::NonBlankString;

    use crate::native::{NativeField, NativeRecord};

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut document = unit_cube().unwrap();
    let point = document.geometry.points.remove(0).id;
    let needing: Vec<crate::ids::VertexId> = document
        .geometry
        .vertices
        .iter()
        .filter(|vertex| vertex.point == point)
        .map(|vertex| vertex.id.clone())
        .collect();
    assert!(!needing.is_empty());
    let stub = NativeRecord::from_identity(
        crate::ids::Identity::new("cadir:record:unknown#0").unwrap(),
        [(
            "links".to_owned(),
            NativeField::TextList(vec![point.as_str().to_owned()]),
        )],
    );
    document
        .native
        .namespace_any_mut(cadmpeg_core::text::CodecId::new("cadir".to_owned()).unwrap())
        .arenas_mut()
        .insert(
            NonBlankString::new("unknowns").unwrap(),
            vec![stub.clone(), stub],
        );
    let mut reader = super::Reader {
        bytes: b"",
        ctx: &ctx,
        limits: cadmpeg_core::decode::ResourceLimits::default(),
        report: Vec::new(),
        parts: Vec::new(),
        part_entries: std::collections::BTreeMap::new(),
        lost: vec![super::Lost {
            id: Some(point.as_str().to_owned()),
            path: "geometry.points".to_owned(),
            spans: Vec::new(),
            entry: 0,
        }],
        stood_in: std::collections::BTreeSet::new(),
        removed: crate::annotations::Removed::default(),
        read_dropped: std::collections::BTreeSet::new(),
        stop: None,
        refusal: None,
    };

    reader.release_lost(&mut document).unwrap();

    let [entry] = reader.report.as_slice() else {
        panic!("one entry: {:?}", reader.report);
    };
    assert!(
        entry.message.contains("are not released"),
        "{}",
        entry.message
    );
    let removed = reader.removed.after(&document);
    for vertex in &needing {
        assert!(document
            .geometry
            .vertices
            .iter()
            .all(|kept| kept.id != *vertex));
        assert!(
            removed.names(&crate::annotations::AnnotationKey::from(vertex)),
            "{vertex}"
        );
    }
}

/// Each record that needs a given-up record is dropped, transitively, until
/// no record of the document names a dropped one; each record that holds
/// one as a member is kept with a mark; and the entry that gives the record
/// up names both (§3.3).
#[test]
fn a_record_that_needs_a_given_up_record_is_dropped_and_named() {
    let (ir, mut value) = wire();
    let point = ir.geometry.points[0].id.as_str().to_owned();
    let original = value.clone();
    points(&mut value)[0]["position"] = json!("not a point");
    let read = read(value.to_string().as_bytes());
    let [entry] = read.report.as_slice() else {
        panic!("one entry: {:?}", read.report);
    };
    let dropped = listed(&entry.message, "dropped");
    let marked = listed(&entry.message, "marked");
    assert!(dropped.contains(&point.as_str()), "{}", entry.message);
    assert!(!marked.is_empty(), "{}", entry.message);

    let names = |text: &str, id: &str| text.contains(&format!("\"{id}\""));
    let records = |document: &Value| -> Vec<Value> {
        let namespaces = document["native"]
            .as_object()
            .into_iter()
            .flat_map(|native| {
                native
                    .values()
                    .filter_map(Value::as_object)
                    .flat_map(|namespace| namespace.values())
            });
        ["geometry", "model", "design"]
            .into_iter()
            .filter_map(|home| document[home].as_object())
            .flat_map(|home| home.values())
            .chain(namespaces)
            .filter_map(Value::as_array)
            .flatten()
            .cloned()
            .collect()
    };
    let before = records(&original);
    let record = |id: &str| {
        before
            .iter()
            .find(|record| record["id"] == json!(id))
            .unwrap_or_else(|| panic!("{id} is a record of the document"))
            .to_string()
    };
    let text = json::to_string(&read.document).unwrap();
    for id in &dropped {
        assert!(!names(&text, id), "the document still names {id}");
    }
    assert!(
        dropped
            .iter()
            .any(|id| *id != point && !names(&record(id), &point)),
        "the drop reaches a record that does not name {point}: {}",
        entry.message
    );
    let after = records(&json::to_value(&read.document).unwrap());
    for id in &marked {
        let held = record(id);
        assert!(dropped.iter().any(|gone| names(&held, gone)), "{id}");
        let kept = after
            .iter()
            .find(|record| record["id"] == json!(id))
            .unwrap_or_else(|| panic!("{id} is kept"));
        assert_ne!(kept.to_string(), held, "{id} is kept with a mark");
    }
}

/// A native record holds no reference into the neutral model (§2): one
/// whose value states the id of a given-up record keeps its place, and the
/// entry that gives the record up does not name it.
#[test]
fn a_native_record_that_states_a_given_up_id_is_kept() {
    const ANNOTATION: &str = "test:native:annotation#1";
    let mut ir = unit_cube().unwrap();
    let point = ir.geometry.points[0].id.as_str().to_owned();
    let annotation = crate::native::NativeRecord::new(
        crate::ids::Identity::new(ANNOTATION).unwrap(),
        json!({"links": [point]}).as_object().cloned().unwrap(),
    )
    .unwrap();
    ir.native
        .namespace_any_mut(crate::codec_id!("test"))
        .arenas_mut()
        .insert(
            cadmpeg_core::nonblank_literal!("annotations"),
            vec![annotation],
        );
    let mut value = json::to_value(&ir).unwrap();
    let annotations = value["native"]["test"].clone();
    points(&mut value)[0]["position"] = json!("not a point");
    let read = read(value.to_string().as_bytes());
    let entry = read
        .report
        .iter()
        .find(|entry| entry.code == crate::unknown::part::record_unreadable_kind())
        .unwrap_or_else(|| panic!("{:?}", read.report));
    assert!(
        !listed(&entry.message, "dropped")
            .into_iter()
            .chain(listed(&entry.message, "marked"))
            .any(|id| id == ANNOTATION),
        "{}",
        entry.message
    );
    assert_eq!(
        json::to_value(&read.document.native).unwrap()["test"],
        annotations
    );
}

/// A label names nothing: a surface whose source object states the id of a
/// given-up point keeps its place, and so do the faces on it (§3.3).
#[test]
fn a_record_whose_label_states_a_given_up_id_is_kept() {
    const LOOSE: &str = "test:geometry:point#loose";
    let (ir, mut value) = wire();
    let mut loose = points(&mut value)[0].clone();
    loose["id"] = json!(LOOSE);
    loose["position"] = json!("not a point");
    points(&mut value).push(loose);
    value["geometry"]["surfaces"][0]["source_object"] =
        json!({"format": "test", "object_id": LOOSE, "instance_path": []});
    let read = read(value.to_string().as_bytes());
    let document = &read.document;
    assert!(document
        .geometry
        .points
        .iter()
        .all(|kept| kept.id.as_str() != LOOSE));
    assert_eq!(document.geometry.surfaces.len(), ir.geometry.surfaces.len());
    assert_eq!(document.geometry.faces.len(), ir.geometry.faces.len());
    assert_eq!(
        document.geometry.surfaces[0]
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some(LOOSE)
    );
}

/// A record nested past the depth bound is given up without a reading of
/// its value, and each record that needs it is dropped (§2.5, §3.3).
#[test]
fn a_record_given_up_for_its_depth_drops_each_record_that_needs_it() {
    let (ir, mut value) = wire();
    let point = ir.geometry.points[0].id.as_str().to_owned();
    let mut position = json!(0);
    for _ in 0..140 {
        position = json!([position]);
    }
    points(&mut value)[0]["position"] = position;
    let read = read(value.to_string().as_bytes());
    let vertex = ir
        .geometry
        .vertices
        .iter()
        .find(|vertex| json::to_string(vertex).unwrap().contains(&point))
        .unwrap()
        .id
        .as_str();
    assert!(read
        .document
        .geometry
        .vertices
        .iter()
        .all(|kept| kept.id.as_str() != vertex));
    let entry = read
        .report
        .iter()
        .find(|entry| entry.message.contains("past the bound"))
        .unwrap_or_else(|| panic!("{:?}", read.report));
    assert!(
        listed(&entry.message, "dropped").contains(&vertex),
        "{}",
        entry.message
    );
}

/// A record that states a member twice with different values is given up,
/// and its part retains its text as stated, both values included (§3.3).
#[test]
fn a_record_that_states_a_member_twice_retains_both_values() {
    let ir = unit_cube().unwrap();
    let text = json::to_string(&ir).unwrap();
    let point = json::to_string(&ir.geometry.points[0]).unwrap();
    assert_eq!(text.matches(&point).count(), 1);
    let restated = format!("{},\"position\":[9.5,8.5,7.5]}}", &point[..point.len() - 1]);
    let read = read(text.replacen(&point, &restated, 1).as_bytes());
    assert!(read
        .document
        .geometry
        .points
        .iter()
        .all(|kept| kept.id != ir.geometry.points[0].id));
    assert!(
        read.fidelity
            .retained_records()
            .values()
            .any(|retained| retained.data() == Some(restated.as_bytes())),
        "{:?}",
        read.fidelity.retained_records()
    );
}

/// A record that holds an expression deeper than the bound of an expression
/// is stated in its stand-in with its text retained, and the rest of the
/// document is read (§2.5, §3.3).
#[test]
fn a_record_past_the_expression_bound_is_given_up() {
    use crate::design::parameter::{DesignParameter, ParameterDefinition};

    let shallow: crate::design::expr::Neutral =
        json::from_value(json!({"text": "1", "refs": [], "measures": []})).unwrap();
    let parameter = |id: &str| DesignParameter {
        kind: Some(crate::design::units::ValueKind::Text),
        ..DesignParameter::new(
            crate::design::ids::ParameterId::mint(id).unwrap(),
            crate::ids::ProductDefinitionId::mint("synthetic:test:product-definition#root")
                .unwrap(),
            ParameterDefinition::Expression(crate::design::expr::Expression::Neutral(
                shallow.clone(),
            )),
        )
    };
    let mut ir = unit_cube().unwrap();
    ir.design.parameters.extend([
        parameter("synthetic:test:parameter#a-deep"),
        parameter("synthetic:test:parameter#b-shallow"),
    ]);
    let mut value = json::to_value(&ir).unwrap();
    let mut deep = "1".to_owned();
    for _ in 0..=crate::bounds::MAX_EXPRESSION_DEPTH / 6 {
        deep = format!("sin(true or true and true == 1 + 1 * {deep})");
    }
    let text = &mut value["design"]["parameters"][0]["definition"]["value"]["value"]["text"];
    assert_eq!(text, &json!("1"));
    *text = json!(deep);
    let record = value["design"]["parameters"][0].clone();
    let read = read(value.to_string().as_bytes());

    assert_eq!(codes(&read.report), ["decode/record.undecoded"]);
    let mut expected = ir.design.parameters;
    expected[0].kind = Some(crate::design::units::ValueKind::Native(
        cadmpeg_core::text::NonBlankString::new("cadir:unread").unwrap(),
    ));
    expected[0].definition =
        ParameterDefinition::Expression(crate::design::expr::Expression::Source {
            dialect: crate::design::expr::ExpressionDialect::Native(
                cadmpeg_core::text::NonBlankString::new("synthetic").unwrap(),
            ),
            tokens: Vec::new(),
            unplaced: Vec::new(),
        });
    assert_eq!(read.document.design.parameters, expected);
    assert_eq!(read.document.geometry, ir.geometry);
    let stubs = read.document.native_unknowns("cadir").unwrap();
    let retained = read.fidelity.retained_record(stubs[0].id.as_str()).unwrap();
    let text = crate::hash::finite_json::to_canonical_json_string(&record).unwrap();
    assert_eq!(retained.data(), Some(text.as_bytes()));
}

fn point_id_corrupted(ir: &CadIr) -> Vec<u8> {
    let text = json::to_string(ir).unwrap();
    let point = json::to_string(&ir.geometry.points[0]).unwrap();
    assert_eq!(text.matches(&point).count(), 1);
    let id = ir.geometry.points[0].id.as_str();
    let stated = format!("\"id\":\"{id}\"");
    let corrupt = format!("\"id\":\"{}\u{1}\"", &id[..id.len() - 1]);
    let point_corrupt = point.replacen(&stated, &corrupt, 1);
    assert_ne!(point, point_corrupt);
    text.replacen(&point, &point_corrupt, 1)
        .into_bytes()
        .into_iter()
        .map(|byte| if byte == 1 { 0xFF } else { byte })
        .collect()
}

#[test]
fn an_id_with_an_invalid_utf8_sequence_is_given_up_and_the_rest_is_read() {
    let ir = unit_cube().unwrap();
    let read = read(&point_id_corrupted(&ir));
    assert_eq!(read.document.geometry.points[..], ir.geometry.points[1..]);
    assert_eq!(codes(&read.report), ["decode/record.unreadable"]);
    assert!(read.report[0].message.contains("geometry.points[0]"));
    assert_eq!(read.document.native_unknowns("cadir").unwrap().len(), 1);
}

#[test]
fn an_id_whose_format_is_no_codec_id_is_given_up_and_the_rest_is_read() {
    for format in ["Step", "st-ep", "st\u{e9}p"] {
        let (ir, mut value) = wire();
        let id = ir.geometry.points[0].id.as_str();
        let (_, rest) = id.split_once(':').unwrap();
        points(&mut value)[0]["id"] = json!(format!("{format}:{rest}"));
        let read = read(value.to_string().as_bytes());
        assert_eq!(
            read.document.geometry.points[..],
            ir.geometry.points[1..],
            "{format}"
        );
        assert_eq!(
            codes(&read.report),
            ["decode/record.unreadable"],
            "{format}"
        );
        assert_eq!(read.document.native_unknowns("cadir").unwrap().len(), 1);
    }
}

#[test]
fn an_omitted_collection_beside_an_unknown_member_is_given_up() {
    let (ir, mut value) = wire();
    let root = value.as_object_mut().unwrap();
    let geometry = root.remove("geometry").unwrap();
    root.insert("geom".into(), geometry);
    let read = read(value.to_string().as_bytes());
    assert!(read.document.geometry.points.is_empty());
    assert_eq!(read.document.model, ir.model);
    let mut codes = codes(&read.report);
    codes.sort();
    assert_eq!(codes, ["decode/record.unreadable", "read/member.ignored"]);
    assert!(read
        .report
        .iter()
        .all(|entry| !entry.message.contains("is read as empty")));
}

#[test]
fn a_member_in_another_case_beside_its_exact_name_is_one_member_stated_twice() {
    let (ir, mut value) = wire();
    let root = value.as_object_mut().unwrap();
    let fragment = root["fragment"].clone();
    root.insert("Fragment".into(), fragment);
    let read_one = read(value.to_string().as_bytes());
    assert_eq!(read_one.document, ir);
    assert_eq!(
        codes(&read_one.report),
        ["read/spelling.normalized", "read/spelling.normalized"]
    );

    let root = value.as_object_mut().unwrap();
    let other = !root["fragment"].as_bool().unwrap();
    root.insert("Fragment".into(), json!(other));
    let read_two = read(value.to_string().as_bytes());
    let mut codes_two = codes(&read_two.report);
    codes_two.sort();
    assert_eq!(
        codes_two,
        ["read/record.repeated", "read/spelling.normalized"]
    );

    let (ir, mut value) = wire();
    let point = points(&mut value)[0].as_object_mut().unwrap();
    point.insert("Position".into(), json!({"x": 9.0, "y": 9.0, "z": 9.0}));
    let read_record = read(value.to_string().as_bytes());
    assert_eq!(
        read_record.document.geometry.points[..],
        ir.geometry.points[1..]
    );
    assert!(codes(&read_record.report)
        .iter()
        .all(|code| code == "read/record.repeated"));
}

#[test]
fn a_key_restated_with_different_values_in_a_kept_record_is_given_up_as_parts() {
    let ir = unit_cube().unwrap();
    let text = json::to_string(&ir).unwrap();
    let definition = json::to_string(&ir.model.product_definitions[0]).unwrap();
    assert_eq!(text.matches(&definition).count(), 1);
    let restated = format!(
        "{},\"native_ref\":\"a\",\"native_ref\":\"b\"}}",
        &definition[..definition.len() - 1]
    );
    let read = read(text.replacen(&definition, &restated, 1).as_bytes());
    assert_eq!(read.document.geometry, ir.geometry);
    assert!(read.document.model.product_definitions[0]
        .native_ref
        .is_none());
    assert_eq!(codes(&read.report), ["read/record.repeated"]);
    assert_eq!(read.document.native_unknowns("cadir").unwrap().len(), 2);
}

fn drawing(native: &str, assets: &[&str]) -> Value {
    json!({
        "id": "test:model:drawing#1",
        "definition": {"kind": "template", "fields": []},
        "assets": assets,
        "native_ref": native,
        "native_options": {},
        "source_settings": {}
    })
}

fn drawings(read: &CadirRead) -> Vec<(String, Option<String>, Vec<String>)> {
    read.document
        .model
        .drawings
        .iter()
        .map(|drawing| {
            let assets = drawing.assets.iter().map(ToString::to_string).collect();
            (
                drawing.id.to_string(),
                drawing.native_ref.as_ref().map(ToString::to_string),
                assets,
            )
        })
        .collect()
}

/// A drawing whose `native_ref` names a record the read gives up keeps the
/// drawing and states no native record (§3.3).
#[test]
fn a_drawing_whose_native_ref_is_given_up_keeps_the_drawing() {
    let (_, mut value) = wire();
    let point = points(&mut value)[0]["id"].as_str().unwrap().to_owned();
    value["model"]["drawings"] = json!([drawing(&point, &[])]);
    let kept = read(value.to_string().as_bytes());
    assert_eq!(
        drawings(&kept),
        [(
            "test:model:drawing#1".to_owned(),
            Some(point.clone()),
            Vec::new()
        )],
        "{:?}",
        kept.report
    );
    points(&mut value)[0]["position"] = json!("not a point");
    let read = read(value.to_string().as_bytes());
    assert_eq!(
        drawings(&read),
        [("test:model:drawing#1".to_owned(), None, Vec::new())],
        "{:?}",
        read.report
    );
}

/// A template whose assets name a record the read gives up keeps no link
/// to it (§3.3).
#[test]
fn a_drawing_keeps_no_asset_that_is_given_up() {
    let (_, mut value) = wire();
    let native = points(&mut value)[1]["id"].as_str().unwrap().to_owned();
    let asset = "test:model:asset#border";
    value["model"]["assets"] = json!([{
        "id": asset,
        "content": {"kind": "external", "uri": "border.svg"}
    }]);
    value["model"]["drawings"] = json!([drawing(&native, &[asset])]);
    let kept = read(value.to_string().as_bytes());
    assert_eq!(
        drawings(&kept),
        [(
            "test:model:drawing#1".to_owned(),
            Some(native.clone()),
            vec![asset.to_owned()]
        )],
        "{:?}",
        kept.report
    );
    value["model"]["assets"][0]["content"] = json!("no content");
    let read = read(value.to_string().as_bytes());
    assert_eq!(
        drawings(&read),
        [("test:model:drawing#1".to_owned(), Some(native), Vec::new())],
        "{:?}",
        read.report
    );
    assert!(read
        .document
        .model
        .drawings
        .iter()
        .any(|drawing| drawing.unstated == Some(crate::topology::Unstated::Members)));
}

#[test]
fn a_rewritten_document_damaged_twice_at_one_offset_keeps_both_stubs() {
    let (_, mut value) = wire();
    points(&mut value)[0]["position"] = json!("not a point");
    let first_text = value.to_string();
    let first = read(first_text.as_bytes());
    let first_stubs = first.document.native_unknowns("cadir").unwrap();
    assert_eq!(first_stubs.len(), 1);
    let first_offset = first_text
        .find("\"not a point\"")
        .expect("first damaged field present");
    // `"native"` sorts after `"geometry"`, so carrying the first stub forward
    // keeps `points[0]` at the exact same byte offset.
    value["native"] = json::to_value(&first.document.native).unwrap();
    points(&mut value)[0]["position"] = json!("not a point again");
    let second_text = value.to_string();
    assert_eq!(
        &first_text.as_bytes()[..first_offset],
        &second_text.as_bytes()[..first_offset]
    );
    let second = read(second_text.as_bytes());
    let second_stubs = second.document.native_unknowns("cadir").unwrap();
    assert_eq!(
        second_stubs.len(),
        2,
        "expected two stubs, got {:?}; report: {:?}",
        second_stubs,
        second.report
    );
}

#[test]
fn with_sidecar_keeps_the_text_of_a_newly_given_up_part() {
    let (_, mut value) = wire();
    points(&mut value)[0]["position"] = json!("not a point");
    let bytes = value.to_string();
    let read = read(bytes.as_bytes());
    let stubs = read.document.native_unknowns("cadir").unwrap();
    let [stub] = stubs.as_slice() else {
        panic!("one stub");
    };
    let read_text = read
        .fidelity
        .retained_record(stub.id.as_str())
        .unwrap()
        .data()
        .unwrap()
        .to_vec();
    let mut sidecar =
        crate::SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(bytes.as_bytes()));
    let stale = crate::source_fidelity::RetainedSourceRecord::whole(
        crate::stream_name!("stale"),
        b"old text".to_vec(),
    );
    sidecar
        .insert_retained_record(stub.id.clone(), stale)
        .unwrap();
    let (_, _, fidelity) = read.with_sidecar(sidecar).unwrap();
    let retained = fidelity
        .retained_record(stub.id.as_str())
        .unwrap()
        .data()
        .unwrap();
    assert_eq!(retained, read_text.as_slice());
}
