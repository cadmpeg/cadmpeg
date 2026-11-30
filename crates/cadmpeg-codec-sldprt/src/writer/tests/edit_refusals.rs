// SPDX-License-Identifier: Apache-2.0
//! Edits of decoded parts that no path writes, and the lanes a write leaves as
//! stored.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_test_support::EditableDecodeResult;

use crate::test_support::native::update_sldprt_native;
use crate::test_support::nist::ftc_06;
use crate::SldprtCodec;

/// Writes through the sealed encoder: the export report and the bytes.
fn write(decoded: &EditableDecodeResult) -> (ExportReport, Vec<u8>) {
    let mut output = Vec::new();
    let report = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .unwrap()
        .write_to(&mut output)
        .unwrap();
    (report, output)
}

fn decode(bytes: Vec<u8>) -> DecodeResult {
    SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// The messages of the edits the output keeps as stored.
fn unwritten(report: &ExportReport) -> Vec<&str> {
    report
        .losses
        .iter()
        .filter(|loss| crate::test_support::is_edit_dropped(&loss.code))
        .map(|loss| loss.message.as_str())
        .collect()
}

fn move_point(decoded: &mut EditableDecodeResult) {
    let mut ir = decoded.ir_mut();
    let at = ir.geometry.points[0].position().get();
    ir.geometry.points[0]
        .set_position(FinitePoint3::new(Point3::new(at.x + 1.0, at.y, at.z)).unwrap());
}

/// States a scalar of a native lane that its payload does not hold, which the
/// semantic writer refuses.
fn misplace_scalar(decoded: &mut EditableDecodeResult) {
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        let scalar = native
            .feature_input_lanes
            .iter_mut()
            .find_map(|lane| lane.scalars.first_mut())
            .unwrap();
        scalar.offset += 1;
    });
}

/// A parameter added to a compound-file part is in no stored record: the
/// part is written as stored, and a loss names it.
#[test]
fn an_added_global_parameter_leaves_a_compound_file_part_as_stored() {
    let source = cadmpeg_test_support::compound::compound_fixture();
    let mut decoded = EditableDecodeResult::from(decode(source.clone()));
    let mut edited = cadmpeg_test_support::design::cube();
    let _: cadmpeg_ir::design::dimension::Dimension<cadmpeg_ir::scalar::Length> =
        cadmpeg_test_support::design::push_length(&mut edited, "None", "Edited", 1.0);
    let mut parameter = edited.design.parameters.remove(0);
    parameter.owner = None;
    parameter.scope = decoded.ir().model.product_definitions[0].id.clone();
    let id = parameter.id.clone();
    decoded.ir_mut().design.parameters.push(parameter);

    let (report, output) = write(&decoded);

    assert_eq!(output, source);
    assert!(
        unwritten(&report)
            .iter()
            .any(|message| message.contains(id.as_str())),
        "{:?}",
        report.losses
    );
}

/// An edit that the patch path cannot write, of a part whose synthesis
/// without its `SolidWorks` history lands on another dialect than the
/// source's, leaves the part as stored. The decoded source isolates the
/// edited record: one `export:edit.dropped` loss names it and why each path
/// declines it (§3.4, Paths item 4).
#[test]
fn an_edit_no_path_writes_leaves_the_part_as_stored() {
    let mut decoded = EditableDecodeResult::from(ftc_06().clone());
    let point = decoded.ir().geometry.points[0].id.as_str().to_owned();
    let source = decoded
        .source_fidelity()
        .retained_record(crate::SOURCE_IMAGE_ID)
        .and_then(|record| record.data())
        .unwrap()
        .to_vec();
    move_point(&mut decoded);
    misplace_scalar(&mut decoded);

    let (report, output) = write(&decoded);

    assert_eq!(output, source);
    let losses = unwritten(&report);
    assert!(
        losses.iter().any(|message| {
            message.contains(&format!("as stored ({})", crate::SOURCE_IMAGE_ID))
                && message.contains("scalar index does not match its native payload")
                && message.contains(&point)
        }),
        "{losses:?}"
    );
}

/// A write the history writer declines is synthesized without the `sldprt`
/// namespace. Each arena of the namespace is declared dropped, so one
/// `export:native.records-omitted` loss per arena names its records, and no
/// loss names an `unknowns` stub (§3.4, Rule W3).
#[test]
fn a_declined_history_write_charges_each_native_arena_by_id() {
    let mut decoded = EditableDecodeResult::from(ftc_06().clone());
    misplace_scalar(&mut decoded);
    let mut output = Vec::new();
    let report = SldprtCodec
        .plan(
            EncodeInput::new(decoded.ir(), Some(decoded.source_fidelity()))
                .with_target(TargetRequest::Explicit("sldprt:unknown")),
        )
        .unwrap()
        .write_to(&mut output)
        .unwrap();

    let omitted = report
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "native.records-omitted")
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    let namespace = decoded.ir().native.namespace("sldprt").unwrap();
    let mut charged_arenas = 0;
    for (arena, records) in namespace.arenas() {
        let ids = records
            .iter()
            .map(cadmpeg_ir::NativeRecord::id)
            .collect::<Vec<_>>();
        let naming = omitted
            .iter()
            .filter(|message| ids.iter().any(|id| names(message, id)))
            .collect::<Vec<_>>();
        if arena.as_str() == "unknowns" || ids.is_empty() {
            assert!(naming.is_empty(), "{arena}: {naming:?}");
            continue;
        }
        charged_arenas += 1;
        assert_eq!(naming.len(), 1, "{arena}: {omitted:?}");
        let message = naming[0];
        assert!(
            message.contains(&format!("of `sldprt` arena `{arena}`"))
                && message.contains("because a synthesized SolidWorks part holds no record")
                && ids.iter().all(|id| names(message, id)),
            "{message}"
        );
    }
    assert!(charged_arenas > 0, "{omitted:?}");
}

/// Whether `message` names `id` as a whole token (§3.2).
fn names(message: &str, id: &str) -> bool {
    message
        .split(|character: char| character.is_whitespace() || matches!(character, ',' | ';'))
        .any(|token| token == id)
}

/// A compound-file part with no decode baseline is written into a native
/// envelope, which holds none of the part's compound-file streams: the write
/// names the stream.
#[test]
fn a_compound_file_part_read_as_edited_is_written_into_a_native_envelope() {
    let source = cadmpeg_test_support::compound::compound_fixture();
    let mut decoded = EditableDecodeResult::from(decode(source));
    decoded.source_fidelity_mut().content_digest = None;

    let (report, output) = write(&decoded);

    assert!(
        !crate::test_support::container::is_compound_file(&output),
        "{:?}",
        report.losses
    );
    assert!(unwritten(&report).is_empty(), "{:?}", report.losses);
    assert!(
        report.losses.iter().any(|loss| {
            loss.code.local_code() == "native.records-omitted"
                && loss.message.contains("sldprt:file:compound-stream#")
        }),
        "{:?}",
        report.losses
    );
}

/// A configuration's `Config-N` object lane and its
/// `Config-N-ResolvedFeatures` lane are each written to the stream they were
/// read from.
#[test]
fn an_edit_writes_each_configuration_lane_to_its_own_stream() {
    use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
    use crate::test_support::history::resolved_features_payload;
    use crate::test_support::parasolid::triangle_body;

    let mut objects = Vec::new();
    for class in ["sgSketch", "sgEntHandle"] {
        objects.extend_from_slice(&[0xff, 0xff, 0x01, 0x00]);
        objects.extend_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
        objects.extend_from_slice(class.as_bytes());
    }
    let resolved = resolved_features_payload(&[0]);
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(0x20, "Contents/Config-0", &objects));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved,
    ));
    let mut decoded = EditableDecodeResult::from(decode(native_envelope_fixture(&source)));
    assert_eq!(
        crate::test_support::native::sldprt_native(decoded.ir())
            .feature_input_lanes
            .len(),
        2
    );
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "D1",
        50.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );

    let mut output = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut output,
    )
    .unwrap();

    let scan = crate::test_support::container::scan(&output);
    let payload = |name: &str| {
        scan.sections()
            .find(|section| section.name() == Some(name))
            .map(|section| section.payload().to_vec())
            .unwrap()
    };
    assert_eq!(payload("Contents/Config-0"), objects);
    assert_eq!(
        payload("Contents/Config-0-ResolvedFeatures").len(),
        resolved.len()
    );
}

/// A lane the caller did not edit is written as stored, even where the
/// writer, binding the lane alone, would derive other scalar owners than the
/// decoder did. A lane whose records differ from the stored lane is checked
/// against its bytes.
#[test]
fn an_unedited_lane_is_written_as_stored() {
    use crate::test_support::container::{make_block, native_envelope_fixture, sldprt_with_body};
    use crate::test_support::history::resolved_features_payload;
    use crate::test_support::native::sldprt_native;
    use crate::test_support::parasolid::triangle_body;

    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss-Extrude1" Type="BossExtrude"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload(&[0]),
    ));
    let decoded = decode(native_envelope_fixture(&source));
    let native = sldprt_native(decoded.ir());
    let decoded_lane = native.feature_input_lanes[0].clone();
    // The decoder's owner of the scalar differs from the one the writer
    // derives from the lane alone.
    let mut lane = decoded_lane.clone();
    lane.scalars[0].feature_ref = Some("sldprt:test:other-owner".into());

    let written = crate::writer::lane_payload(
        &lane,
        Some(&lane),
        &native.feature_histories,
        &[],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap();
    assert_eq!(written, lane.native_payload.to_vec());

    let error = crate::writer::lane_payload(
        &lane,
        Some(&decoded_lane),
        &native.feature_histories,
        &[],
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("edited named scalars"),
        "{error}"
    );
}
