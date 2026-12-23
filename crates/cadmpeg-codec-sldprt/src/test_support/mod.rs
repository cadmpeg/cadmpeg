// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for crate tests.

use std::io::Write;

use cadmpeg_core::decode::{DecodePolicy, ResourceLimits};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::EncodeError;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_ir::{CadIr, SourceFidelity};

use crate::SldprtCodec;

/// An MFC `CString` of `text`: `ff fe ff`, the count of UTF-16 units as a u8, then the units.
pub(crate) fn cstring(text: &str) -> Vec<u8> {
    let units = text.encode_utf16().collect::<Vec<_>>();
    let mut bytes = vec![
        0xff,
        0xfe,
        0xff,
        u8::try_from(units.len()).expect("a short string"),
    ];
    bytes.extend(units.into_iter().flat_map(u16::to_le_bytes));
    bytes
}

/// An object-name record: `04 80` and [`cstring`] of `text`.
pub(crate) fn name_record(text: &str) -> Vec<u8> {
    [&[0x04, 0x80][..], &cstring(text)].concat()
}

/// Appends [`cstring`] of `text`.
pub(crate) fn put_cstring(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend(cstring(text));
}

/// Writes each little-endian f64 `value` of `fields` at `base + offset`.
pub(crate) fn put_f64_fields(bytes: &mut [u8], base: usize, fields: &[(usize, f64)]) {
    for &(offset, value) in fields {
        bytes[base + offset..base + offset + 8].copy_from_slice(&value.to_le_bytes());
    }
}

/// Appends a class declaration: `ff ff`, the u16 `schema`, the u16 length of
/// `class` and its bytes. Returns the declaration's offset.
pub(crate) fn put_class_declaration(bytes: &mut Vec<u8>, schema: u16, class: &str) -> usize {
    let offset = bytes.len();
    bytes.extend([0xff, 0xff]);
    bytes.extend(schema.to_le_bytes());
    bytes.extend(
        u16::try_from(class.len())
            .expect("a class name")
            .to_le_bytes(),
    );
    bytes.extend(class.as_bytes());
    offset
}

/// The desktop policy with the nesting limit `max_recursion_depth`.
pub(crate) fn recursion_depth_policy(max_recursion_depth: u64) -> DecodePolicy {
    DecodePolicy {
        limits: ResourceLimits {
            max_recursion_depth,
            ..ResourceLimits::desktop()
        },
    }
}

/// Plans a write that names no target, which inherits the dialect of a
/// same-format source, through the sealed encoder and writes its bytes.
pub(crate) fn plan_inherited_write(
    ir: &CadIr,
    fidelity: &SourceFidelity,
    writer: &mut dyn Write,
) -> Result<WritePath, cadmpeg_ir::codec::write::EncodeError> {
    let plan = SldprtCodec.plan(EncodeInput::new(ir, Some(fidelity)))?;
    Ok(plan.write_to(writer)?.write_path().clone())
}

/// Plans a write that names no target and whose patch path declines the
/// edited document:
/// the writer synthesizes it without its `SolidWorks` history (§3.4, Paths).
/// Checks that the output decodes, and returns the synthesis cause the
/// report states, which says why the patch declined.
pub(crate) fn plan_inherited_write_declined(ir: &CadIr, fidelity: &SourceFidelity) -> String {
    let mut output = Vec::new();
    let report = SldprtCodec
        .plan(EncodeInput::new(ir, Some(fidelity)))
        .unwrap()
        .write_to(&mut output)
        .unwrap();
    declined(&report, output)
}

fn declined(report: &cadmpeg_ir::report::export::ExportReport, output: Vec<u8>) -> String {
    assert!(
        matches!(report.write_path(), WritePath::Synthesized { .. }),
        "{:?}",
        report.write_path()
    );
    decode_bytes(output);
    let Some(cadmpeg_ir::report::export::SynthesisCause::PatchDeclined { reason }) =
        report.synthesis_cause()
    else {
        panic!("the write states no synthesis cause: {:?}", report.losses)
    };
    reason.clone()
}

/// The messages of a write's unwritten-attribute losses, by code.
#[derive(Debug, Default)]
pub(crate) struct UnwrittenLosses {
    /// `export:edit.dropped`: records kept as the source stored them.
    pub(crate) dropped: Vec<String>,
    /// `WriterAttributesOmitted`: attributes with no record.
    pub(crate) omitted: Vec<String>,
}

impl UnwrittenLosses {
    pub(crate) fn of(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Self {
        let mut found = Self::default();
        for loss in losses {
            if loss.code.namespace() == "export" && loss.code.local_code() == "edit.dropped" {
                found.dropped.push(loss.message.clone());
            } else if loss.code == crate::loss::SldprtLossCode::WriterAttributesOmitted.kind() {
                found.omitted.push(loss.message.clone());
            }
        }
        found
    }

    /// One message of the code `held` selects states `reason` and names `id`
    /// as a whole token, and no message of the other code names it.
    pub(crate) fn assert_charged(&self, held: crate::writer::Held, reason: &str, id: &str) {
        let (charged, other) = match held {
            crate::writer::Held::Source => (&self.dropped, &self.omitted),
            crate::writer::Held::Nothing => (&self.omitted, &self.dropped),
        };
        let names = |message: &String| message.split([' ', ',']).any(|token| token == id);
        assert!(
            charged
                .iter()
                .any(|message| message.contains(reason) && names(message)),
            "{held:?} {reason} {id}: {self:?}"
        );
        assert!(!other.iter().any(names), "{held:?} {id}: {self:?}");
    }

    /// No message of either code names `id`.
    pub(crate) fn assert_uncharged(&self, id: &str) {
        let names = |message: &String| message.split([' ', ',']).any(|token| token == id);
        assert!(
            !self.dropped.iter().chain(&self.omitted).any(names),
            "{id}: {self:?}"
        );
    }
}

/// Plans and writes an inherited write. Returns its bytes and its
/// unwritten-attribute losses.
pub(crate) fn write_with_unwritten_attributes(
    ir: &CadIr,
    fidelity: &SourceFidelity,
) -> Result<(Vec<u8>, UnwrittenLosses), cadmpeg_ir::codec::write::EncodeError> {
    let plan = SldprtCodec.plan(EncodeInput::new(ir, Some(fidelity)))?;
    let losses = UnwrittenLosses::of(&plan.report().losses);
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)?;
    Ok((bytes, losses))
}

/// Supply an authored native envelope for semantic fixture assertions.
pub(crate) fn plan_fixture_with_native_envelope(
    input: EncodeInput<'_>,
    request: TargetRequest<'_>,
) -> Result<cadmpeg_ir::codec::write::ExportPlan, EncodeError> {
    let (ir, fidelity) = fixture_native_envelope_context(input).unwrap();
    SldprtCodec.plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(request))
}

fn fixture_native_envelope_context(
    input: EncodeInput<'_>,
) -> Result<(CadIr, SourceFidelity), CodecError> {
    let mut ir = input.ir.clone();
    if input.fidelity.is_none() {
        ir.set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "sldprt",
            &[],
        )?;
        ir.source = Some(cadmpeg_ir::document::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(crate::dialect::SldprtDialect::classify(None)),
            std::collections::BTreeMap::default(),
        ));
    }
    let fidelity = input.fidelity.cloned();
    let source = match fidelity
        .as_ref()
        .and_then(|fidelity| fidelity.retained_record(crate::SOURCE_IMAGE_ID))
    {
        Some(record) => record
            .data()
            .ok_or_else(|| {
                CodecError::NotImplemented(
                    "authored fixture requires available native envelope source bytes".into(),
                )
            })?
            .to_vec(),
        None => {
            assert!(
                input.fidelity.is_none()
                    || ir
                        .source
                        .as_ref()
                        .is_none_or(|source| source.format() != "sldprt"),
                "a missing native source image is a contract state, not an authored fixture"
            );
            let mut source = container::outer_header();
            source.extend(container::make_block(
                0,
                "FixtureEnvelopeTokenSource",
                b"authored envelope fixture",
            ));
            source
        }
    };
    let scan = container::scan(&source);
    let source = if crate::container::native_layout::source_envelope(&source, &scan.blocks, &[])?
        .is_some()
    {
        source
    } else {
        container::native_envelope_fixture(&source)
    };
    let mut fidelity = fidelity.unwrap_or_else(|| {
        SourceFidelity::new(cadmpeg_ir::hash::digest::Sha256Digest::digest(&source))
    });
    let _previous_image = fidelity.remove_retained_record(crate::SOURCE_IMAGE_ID);
    fidelity.insert_retained_record(
        crate::source_image_id(),
        cadmpeg_ir::RetainedSourceRecord::from_bytes(
            "fixture-native-envelope",
            0,
            cadmpeg_ir::source_fidelity::RetainedBytes::Inline {
                data: source.into(),
            },
        )
        .expect("authored source image extent"),
    )?;
    if ir
        .source
        .as_ref()
        .is_none_or(|source| source.format() != "sldprt")
    {
        ir.source = Some(cadmpeg_ir::document::SourceMeta::classified(
            cadmpeg_core::dialect::DialectLayers::of(crate::dialect::SldprtDialect::classify(None)),
            std::collections::BTreeMap::default(),
        ));
    }
    ir.state_root_definition(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        crate::decode::root_definition_id(),
        cadmpeg_ir::products::ExternalDocument::default(),
    )?;
    Ok((ir, fidelity))
}

pub(crate) fn plan_fixture_write_with_native_envelope(
    ir: &CadIr,
    fidelity: &SourceFidelity,
    writer: &mut dyn Write,
) -> Result<WritePath, EncodeError> {
    let plan = plan_fixture_with_native_envelope(
        EncodeInput::new(ir, Some(fidelity)),
        TargetRequest::Unnamed,
    )?;
    Ok(plan.write_to(writer)?.write_path().clone())
}

/// Decodes `source`, applies `edit` to its native records, and asserts that
/// native validation and the declined patch both state `reason`.
#[track_caller]
pub(crate) fn assert_edit_declined(
    source: Vec<u8>,
    edit: impl FnOnce(&mut crate::native::SldprtNative),
    reason: &str,
) {
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    native::update_sldprt_native(&mut decoded.ir_mut(), edit);
    assert!(crate::resolved_features::validate::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&SldprtCodec),
        decoded.ir()
    )
    .unwrap()
    .iter()
    .any(|finding| finding.message.contains(reason)));
    let error = plan_inherited_write_declined(decoded.ir(), decoded.source_fidelity());
    assert!(error.contains(reason), "{error}");
}

#[track_caller]
pub(crate) fn decode_bytes(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    SldprtCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// Whether `kind` is `export:edit.dropped`, of any entity kind.
pub(crate) fn is_edit_dropped(kind: &cadmpeg_ir::report::loss::LossKind) -> bool {
    kind.local_code() == "edit.dropped"
}

/// Sets the parameter `name` of `ir` to `value` in `unit` through the design
/// editor.
pub(crate) fn set_dimension(ir: &mut CadIr, name: &str, value: f64, unit: UnitSymbol) {
    let parameter = design::parameter(ir, name).id.clone();
    set_parameter(ir, &parameter, value, unit);
}

/// Sets `parameter` of `ir` to `value` in `unit` through the design editor.
#[track_caller]
pub(crate) fn set_parameter(
    ir: &mut CadIr,
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    value: f64,
    unit: UnitSymbol,
) {
    ir.edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .unwrap()
        .set_dimension(
            parameter,
            cadmpeg_ir::design::edit::Literal::Number {
                value: cadmpeg_ir::scalar::FiniteReal::new(value).expect("a finite value"),
                unit: Unit(vec![UnitFactor {
                    symbol: unit,
                    power: std::num::NonZeroI8::new(1).expect("one"),
                }]),
            },
        )
        .unwrap();
}

/// Sets the dimension `name` to `millimetres` and writes the document back.
#[track_caller]
pub(crate) fn write_with_dimension(
    decoded: &mut cadmpeg_test_support::EditableDecodeResult,
    name: &str,
    millimetres: f64,
) -> cadmpeg_ir::codec::DecodeResult {
    set_dimension(&mut decoded.ir_mut(), name, millimetres, UnitSymbol::Mm);
    write_patched(decoded.ir(), decoded.source_fidelity())
}

/// Moves the first point of the document to `moved` of its position and returns
/// the document written with an authored native envelope.
#[track_caller]
pub(crate) fn write_with_moved_point(
    decoded: &mut cadmpeg_test_support::EditableDecodeResult,
    moved: impl FnOnce(cadmpeg_ir::math::Point3) -> cadmpeg_ir::math::Point3,
) -> Vec<u8> {
    {
        let mut ir = decoded.ir_mut();
        let position = moved(ir.geometry.points[0].position().get());
        ir.geometry.points[0].set_position(
            cadmpeg_ir::units::FinitePoint3::new(position).expect("a finite position is a point"),
        );
    }
    let mut encoded = Vec::new();
    plan_fixture_write_with_native_envelope(decoded.ir(), decoded.source_fidelity(), &mut encoded)
        .unwrap();
    encoded
}

/// Writes with an authored native envelope a document whose edits the stored
/// records carry. Checks that the document read from its CADIR makes the same
/// part, and returns that part decoded.
pub(crate) fn write_patched(
    ir: &CadIr,
    fidelity: &SourceFidelity,
) -> cadmpeg_ir::codec::DecodeResult {
    let write = |ir: &CadIr| {
        let mut output = Vec::new();
        let report = plan_fixture_with_native_envelope(
            EncodeInput::new(ir, Some(fidelity)),
            TargetRequest::Unnamed,
        )
        .unwrap()
        .write_to(&mut output)
        .unwrap();
        assert!(
            matches!(report.write_path(), WritePath::Patched { .. })
                && !report.losses.iter().any(|loss| is_edit_dropped(&loss.code)),
            "{report:?}"
        );
        output
    };
    let output = write(ir);
    assert_eq!(write(&cadir::round_trip(ir)), output);
    decode_bytes(output)
}

/// Runs the semantic writer over an authored native envelope under `limits`
/// and returns what it reports.
pub(crate) fn write_in_native_envelope(
    ir: &CadIr,
    fidelity: &SourceFidelity,
    limits: cadmpeg_core::decode::ResourceLimits,
    writer: &mut dyn Write,
) -> Result<crate::writer::SemanticOutput, CodecError> {
    let (ir, fidelity) = fixture_native_envelope_context(EncodeInput::new(ir, Some(fidelity)))?;
    let records = crate::source_records(&ir, &fidelity)?;
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy { limits };
    let ctx = cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &policy,
        cadmpeg_core::decode::DecodeDepth::Design,
    );
    write_records(&ir, &fidelity, &records, &ctx, writer)
}

/// Runs the semantic writer over `records`, and over the source image they
/// hold.
pub(crate) fn write_records(
    ir: &CadIr,
    fidelity: &SourceFidelity,
    records: &[crate::SourceRecord<'_>],
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    writer: &mut dyn Write,
) -> Result<crate::writer::SemanticOutput, CodecError> {
    let input = records
        .iter()
        .find(|record| record.id.as_str() == crate::SOURCE_IMAGE_ID)
        .and_then(|record| record.data)
        .map(crate::writer::SourceInput::new);
    let image = input.as_ref().map(|input| input.image(ctx)).transpose()?;
    let patch = match image {
        Some(image) => crate::writer::patch::patch(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            ir,
            image,
        )?,
        None => crate::writer::patch::unpatched(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
            ir,
            records.is_empty(),
        )?,
    };
    crate::writer::write_semantic_with_records(
        patch,
        (&fidelity.annotations, &fidelity.codec_digests),
        records,
        ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::SldprtCodec),
        image,
        writer,
    )
}

pub(crate) fn make_source_image_unavailable(fidelity: &mut SourceFidelity) {
    make_retained_record_unavailable(fidelity, crate::SOURCE_IMAGE_ID);
}

/// Replace retained record `id` by its digest: the fidelity names the record
/// and holds none of its bytes.
pub(crate) fn make_retained_record_unavailable(fidelity: &mut SourceFidelity, id: &str) {
    let unavailable = {
        let record = fidelity
            .retained_record(id)
            .expect("decode retains the record");
        let digest = cadmpeg_ir::hash::digest::Sha256Digest::try_from(record.sha256().as_str())
            .expect("decoded record digest");
        cadmpeg_ir::RetainedSourceRecord::from_bytes(
            record.stream().to_owned(),
            record.offset(),
            cadmpeg_ir::source_fidelity::RetainedBytes::Digest {
                byte_len: record.byte_len(),
                sha256: digest,
            },
        )
        .expect("record extent")
    };
    fidelity
        .remove_retained_record(id)
        .expect("decode retains the record");
    fidelity
        .insert_retained_record(
            id.to_owned().try_into().expect("record identity"),
            unavailable,
        )
        .expect("record identity is unique");
}

pub(crate) mod allocation;
pub(crate) mod appearance;
pub(crate) mod cadir;
pub(crate) mod carchive;
pub(crate) mod container;
pub(crate) mod datums;
pub(crate) mod design;
pub(crate) mod end_spec;
pub(crate) mod history;
pub(crate) mod hops;
pub(crate) mod ir;
pub(crate) mod mirror;
pub(crate) mod native;
pub(crate) mod nist;
pub(crate) mod parasolid;
pub(crate) mod plane_records;
pub(crate) mod pmi;
pub(crate) mod records;
pub(crate) mod sketch_records;
pub(crate) mod sweeps;
pub(crate) mod swift;
pub(crate) mod tessellation;

/// The machine-local digest of `ir` without `scope`, by which a test compares
/// two decodes of one part; see [`cadmpeg_ir::hash::document_local_sha256`].
pub(crate) fn document_local_sha256(ir: &CadIr) -> Result<String, CodecError> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)?;
    let digest = cadmpeg_ir::hash::document_local_sha256(
        &ctx,
        ir,
        ir.source.as_ref(),
        "sldprt",
        "sldprt:file:source-image#0",
    )?;
    ctx.finish_session()?;
    Ok(digest)
}
