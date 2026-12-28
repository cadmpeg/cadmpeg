// SPDX-License-Identifier: Apache-2.0
//! A part saved as CADIR JSON, read back with its decode sidecar, edited in
//! its `design` records, and written as SLDPRT: the output is the one the
//! decoded part writes with the same edit.

use crate::test_support::tessellation::sldprt_with_body_and_display_payload;
use std::io::Cursor;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, RetainedSourceRecord, SourceFidelity};
use cadmpeg_test_support::design::millimetres;

use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
use crate::test_support::native::sldprt_native;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::tessellation::display_list_payload;
use crate::SldprtCodec;

const EPS_COORD: f64 = 1.0e-9;

fn part() -> Vec<u8> {
    part_with_history(&triangle_body())
}

fn part_with_history(body: &[u8]) -> Vec<u8> {
    let mut bytes = sldprt_with_body(body);
    bytes.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    bytes.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="13100"><swModel swName="part" swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    native_envelope_fixture(&bytes)
}

fn decode(bytes: Vec<u8>) -> DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn saved(ir: &CadIr) -> CadIr {
    CadIr::from_json(&ir.to_canonical_json().expect("CADIR JSON")).expect("read back")
}

fn report(ir: &CadIr, fidelity: &SourceFidelity) -> (Vec<u8>, Vec<LossNote>, Vec<String>) {
    let plan = SldprtCodec
        .plan(EncodeInput::new(ir, Some(fidelity)))
        .expect("plan");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write");
    (bytes, report.losses, report.notes)
}

fn written(ir: &CadIr, decoded: &DecodeResult) -> Result<Vec<u8>, String> {
    let plan = SldprtCodec
        .plan(EncodeInput::new(ir, Some(decoded.source_fidelity())))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}

fn messages(losses: &[LossNote], code: &str) -> Vec<String> {
    losses
        .iter()
        .filter(|loss| loss.code.to_string() == code)
        .map(|loss| loss.message.clone())
        .collect()
}

fn set_depth(ir: &mut CadIr, id: &ParameterId) {
    cadmpeg_check::edit::Editor::new(ir, &cadmpeg_ir::report::strictness::Strictness::default())
        .expect("editor")
        .set_dimension(id, millimetres(20.0))
        .expect("edit");
}

fn depth(ir: &CadIr) -> ParameterId {
    ir.design
        .parameters
        .iter()
        .find(|parameter| parameter.name.as_ref().is_some_and(|name| *name == "Depth"))
        .expect("design parameter")
        .id
        .clone()
}

#[test]
fn a_saved_part_writes_an_edited_dimension_as_its_decode_does() {
    let decoded = decode(part());
    let id = depth(decoded.ir());
    let mut read = saved(decoded.ir());
    set_depth(&mut read, &id);
    let mut direct = decoded.ir().clone();
    set_depth(&mut direct, &id);

    let image_len = decoded
        .source_fidelity()
        .retained_record(crate::SOURCE_IMAGE_ID)
        .unwrap()
        .data()
        .unwrap()
        .len();
    let mut from_saved = Vec::new();
    SldprtCodec
        .plan(
            EncodeInput::new(&read, Some(decoded.source_fidelity())).with_limits(
                cadmpeg_core::decode::ResourceLimits {
                    max_input_bytes: cadmpeg_core::decode::u64_from_index(image_len),
                    ..cadmpeg_core::decode::ResourceLimits::desktop()
                },
            ),
        )
        .expect("the edited part writes within one image length")
        .write_to(&mut from_saved)
        .unwrap();
    assert_eq!(Ok(&from_saved), written(&direct, &decoded).as_ref());
    let feature = &sldprt_native(decode(from_saved).ir()).feature_histories[0].features[0];
    assert_eq!(feature.parameters["Depth"], "20mm");
}

fn source_entities(source: &[u8]) -> u64 {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    let root = ctx.open_input(source, "fixture input").unwrap();
    let mut decoded = crate::decode::decode_without_digests(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        root,
    )
    .unwrap();
    crate::decode::record_digests(&ctx, &mut decoded).unwrap();
    let Err(cadmpeg_core::CodecError::ResourceLimit(limit)) =
        ctx.charge_entities(u64::MAX, "measure fixture entities")
    else {
        panic!("the entity ceiling refuses the measurement charge")
    };
    limit.used
}

#[test]
fn the_native_patch_and_history_comparison_share_the_partition() {
    use cadmpeg_core::decode::{u64_from_index, ResourceLimits};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::report::export::WritePath;
    use cadmpeg_ir::scalar::FinitePoint3;

    let mut body = triangle_body();
    body.extend(cadmpeg_parasolid::test_support::parasolid::edge_use(
        40, 999,
    ));
    let source = part_with_history(&body);
    let decoded = decode(source.clone());
    let mut ir = decoded.ir().clone();
    let point = &mut ir.geometry.points[1];
    let id = point.id.clone();
    let at = point.position().get();
    let moved = FinitePoint3::new(Point3::new(at.x + 500.0, at.y, at.z)).unwrap();
    point.set_position(moved);
    let limits = ResourceLimits {
        max_input_bytes: u64_from_index(source.len()),
        max_entities: source_entities(&source),
        ..ResourceLimits::desktop()
    };
    let plan = SldprtCodec
        .plan(EncodeInput::new(&ir, Some(decoded.source_fidelity())).with_limits(limits))
        .expect("one partition decode fits");
    assert!(matches!(
        plan.report().write_path(),
        WritePath::Patched { .. }
    ));
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let regenerated = decode(bytes);
    assert!(regenerated.ir().geometry.points.iter().any(|point| {
        point.id == id && (point.position().get().x - moved.get().x).abs() < EPS_COORD
    }));
}

#[test]
fn a_saved_part_writes_an_edited_suppression_as_its_decode_does() {
    let decoded = decode(part());
    let id: FeatureId = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .expect("design feature")
        .id
        .clone();
    let suppress = |ir: &mut CadIr| {
        ir.design
            .features
            .iter_mut()
            .find(|feature| feature.id == id)
            .expect("design feature")
            .suppressed = Some(Dimension::Literal(true));
    };
    let mut read = saved(decoded.ir());
    suppress(&mut read);
    let mut direct = decoded.ir().clone();
    suppress(&mut direct);

    assert_eq!(written(&read, &decoded), written(&direct, &decoded));
}

#[test]
fn a_design_edit_the_history_cannot_state_is_left_out_and_named() {
    let decoded = decode(part());
    let id = depth(decoded.ir());
    let mut read = saved(decoded.ir());
    set_depth(&mut read, &id);
    read.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == id)
        .expect("design parameter")
        .comment = Some("edited".into());
    let mut direct = decoded.ir().clone();
    set_depth(&mut direct, &id);

    let (bytes, losses, _) = report(&read, decoded.source_fidelity());
    assert_eq!(Ok(&bytes), written(&direct, &decoded).as_ref());
    let unwritten = messages(&losses, "export/edit.dropped");
    let path = format!("design.parameters[{id}].comment");
    assert!(
        unwritten.iter().any(|message| message.contains(&path)),
        "{losses:?}"
    );
}

#[test]
fn an_edited_saved_compound_file_part_keeps_its_stored_part() {
    let source = cadmpeg_test_support::compound::compound_fixture();
    let decoded = decode(source.clone());
    let mut parameter = saved(decode(part()).ir()).design.parameters.remove(0);
    parameter.comment = Some("edited".into());
    let id = parameter.id.clone();
    let mut read = saved(decoded.ir());
    read.design.parameters.push(parameter);

    let (bytes, losses, _) = report(&read, decoded.source_fidelity());
    assert_eq!(bytes, source);
    let unwritten = messages(&losses, "export/edit.dropped");
    let path = format!("design.parameters[{id}]");
    assert!(
        unwritten.iter().any(|message| message.contains(&path)),
        "{losses:?}"
    );
}

fn undecodable() -> Vec<u8> {
    let mut payload = display_list_payload();
    let marker = b"uoTempFaceTessData_c";
    let header = payload
        .windows(marker.len())
        .position(|bytes| bytes == marker)
        .expect("face tessellation class")
        + marker.len();
    payload[header..header + 4].copy_from_slice(&2_u32.to_le_bytes());
    sldprt_with_body_and_display_payload(&triangle_body(), &payload)
}

#[test]
fn a_saved_part_whose_source_does_not_decode_is_written_as_stored() {
    let decoded = decode(part());
    let stored = undecodable();
    let mut fidelity = decoded.source_fidelity().clone();
    fidelity
        .remove_retained_record(crate::SOURCE_IMAGE_ID)
        .expect("the decode retains the source image");
    fidelity
        .insert_retained_record(
            crate::source_image_id(),
            RetainedSourceRecord::whole("sldprt", stored.clone()),
        )
        .expect("one source image");
    let mut read = saved(decoded.ir());
    set_depth(&mut read, &depth(decoded.ir()));

    let (bytes, losses, _) = report(&read, &fidelity);
    assert_eq!(bytes, stored);
    assert!(
        messages(&losses, "export/edit.dropped")
            .iter()
            .any(|message| message.contains(crate::SOURCE_IMAGE_ID)),
        "{losses:?}"
    );
}

#[test]
fn a_saved_part_synthesizes_as_its_decode_does() {
    let decoded = decode(part());
    let synthesized = |ir: &CadIr| {
        let plan = SldprtCodec
            .plan(
                EncodeInput::new(ir, Some(decoded.source_fidelity()))
                    .with_target(TargetRequest::Explicit("sldprt:unknown")),
            )
            .expect("plan");
        let mut bytes = Vec::new();
        let report = plan.write_to(&mut bytes).expect("write");
        (bytes, report.losses, report.notes)
    };
    assert_eq!(synthesized(&saved(decoded.ir())), synthesized(decoded.ir()));
}

fn unit_table_payload(unit_code: u16) -> Vec<u8> {
    use crate::layout::units_length_unit_block as block;
    let new_class = b"\xff\xff\x01\x00";
    let mut payload = b"\xff\xff\x01\x00\x0e\x00moUnitsTable_c".to_vec();
    payload.extend_from_slice(&16u16.to_le_bytes());
    let mut base = vec![0xaa; 32];
    for word in [8u32, 0, 1, 1] {
        base.extend_from_slice(&word.to_le_bytes());
    }
    base.extend(vec![0xbb; block::UNIT_CODE - 48]);
    let push_obj = |out: &mut Vec<u8>, class: &[u8], added: &[u8]| {
        out.extend_from_slice(new_class);
        out.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
        out.extend_from_slice(class);
        out.extend_from_slice(&base);
        out.extend_from_slice(added);
    };
    let mut code = unit_code.to_le_bytes().to_vec();
    code.extend_from_slice(&[0, 0]);
    push_obj(&mut payload, b"moLengthUserUnits_c", &code);
    push_obj(&mut payload, b"moAngleUserUnits_c", &[0, 0]);
    push_obj(&mut payload, b"moNumberUserUnits_c", &[]);
    payload.extend_from_slice(new_class);
    payload.extend_from_slice(&16u16.to_le_bytes());
    payload.extend_from_slice(b"moDensityUnits_c");
    payload
}

fn read_span_mm(bytes: &[u8]) -> (Option<cadmpeg_ir::design::units::UnitSymbol>, Option<f64>) {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let scan = crate::test_support::container::scan(bytes);
    let unit = crate::design_v11::length_unit(&scan);
    let mut given_up = Vec::new();
    let mut losses = Vec::new();
    let mut annotations = cadmpeg_ir::annotations::Annotations::default();
    let histories =
        crate::history::histories(&ctx, &scan, &mut annotations, &mut losses, &mut given_up)
            .expect("histories");
    let mut parameters =
        crate::history::parameters::project_parameters(&ctx, &histories).expect("parameters");
    crate::history::parameters::evaluate_parameters(&ctx, &histories, &mut parameters, unit)
        .expect("evaluate");
    let span = parameters
        .iter()
        .find(|parameter| parameter.name == "Span")
        .and_then(|parameter| match &parameter.value {
            Some(crate::design_read::parameters::ParameterValue::Length(value)) => {
                Some(value.get())
            }
            _ => None,
        });
    (unit, span)
}

#[test]
fn mixed_length_equation_uses_document_unit_in_reader_and_patch_writer() {
    use cadmpeg_ir::design::units::UnitSymbol;
    for (unit_code, expected_unit, expected_before, expected_after) in [
        (0u16, UnitSymbol::Mm, 12.0, 22.0),
        (3u16, UnitSymbol::In, 60.8, 70.8),
    ] {
        let mut bytes = sldprt_with_body(&triangle_body());
        bytes.extend(make_block(
            0x20,
            "Contents/Config-0",
            &unit_table_payload(unit_code),
        ));
        bytes.extend(make_block(
            0x42,
            "swXmlContents/KeyWords",
            br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth">10mm</Dimension><Dimension Name="Span">="Depth@Boss" + 2</Dimension></Extrusion></Keywords>"#,
        ));
        bytes.extend(make_block(
            0x43,
            "Contents/SolidWorks",
            br#"<?xml version="1.0"?><swSolidWorks swVersion="13100"><swModel swName="part" swConfigurationName="Default"/></swSolidWorks>"#,
        ));
        let source = native_envelope_fixture(&bytes);

        let (unit, read_span) = read_span_mm(&source);
        assert_eq!(unit, Some(expected_unit));
        let read_span = read_span
            .unwrap_or_else(|| panic!("unit_code={unit_code}: Span should have a length value"));
        assert!(
            (read_span - expected_before).abs() < 1e-9,
            "unit_code={unit_code}: read {read_span}, expected {expected_before}"
        );

        let decoded = decode(source);
        let mut edited = decoded.ir().clone();
        set_depth(&mut edited, &depth(decoded.ir()));
        let rewritten = written(&edited, &decoded).expect("patch write");
        let (after_unit, after_span) = read_span_mm(&rewritten);
        assert_eq!(after_unit, Some(expected_unit));
        let after_span = after_span.unwrap_or_else(|| {
            panic!("unit_code={unit_code}: rewritten Span should have a length value")
        });
        assert!(
            (after_span - expected_after).abs() < 1e-9,
            "unit_code={unit_code}: after patch {after_span}, expected {expected_after}"
        );
    }
}
