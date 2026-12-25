// SPDX-License-Identifier: Apache-2.0
//! Shared STEP Part 21 exchange builders for crate tests.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{CadIr, DecodeFailure};

use crate::export::write_step;
use crate::{StepCodec, StepSchema, StepWriteOptions};

/// Write `ir` as `schema` under default options: the document and its report.
#[track_caller]
pub(crate) fn written_step(ir: &CadIr, schema: StepSchema) -> (String, ExportReport) {
    let mut output = Vec::new();
    let report = write_step(ir, &mut output, schema, &StepWriteOptions::default()).expect("write");
    (String::from_utf8(output).expect("utf8"), report)
}

/// Write `ir` as `schema`: the document and the losses of its report.
#[track_caller]
pub(crate) fn written_with_losses(ir: &CadIr, schema: StepSchema) -> (String, Vec<LossNote>) {
    let (output, report) = written_step(ir, schema);
    (output, report.losses)
}

/// Write `ir` as AP214: the document and the messages of its losses.
#[track_caller]
pub(crate) fn written_with_messages(ir: &CadIr) -> (String, Vec<String>) {
    let (output, losses) = written_with_losses(ir, StepSchema::Ap214);
    (
        output,
        losses.into_iter().map(|loss| loss.message).collect(),
    )
}

pub(crate) fn export(ir: &CadIr) -> String {
    written_step(ir, StepSchema::Ap214).0
}

/// Decode one complete exchange structure under default options.
#[track_caller]
pub(crate) fn decode_source(source: impl AsRef<[u8]>) -> DecodeResult {
    StepCodec::default()
        .decode(&mut Cursor::new(source.as_ref()), &DecodeOptions::default())
        .expect("decode STEP source")
}

pub(crate) fn decode_inline(records: &str) -> cadmpeg_ir::codec::DecodeResult {
    decode_inline_result(records).expect("decode inline STEP")
}

pub(crate) fn decode_inline_result(
    records: &str,
) -> Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure> {
    decode_inline_with_options(records, &DecodeOptions::default())
}

pub(crate) fn decode_inline_with_options(
    records: &str,
    options: &DecodeOptions,
) -> Result<cadmpeg_ir::codec::DecodeResult, DecodeFailure> {
    let source = format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('test'),'2;1');\nFILE_NAME('test','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');\nFILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n{records}\nENDSEC;\nEND-ISO-10303-21;\n"
    );
    StepCodec::default().decode(&mut Cursor::new(source), options)
}

pub(crate) const AP214_SHEET: &str = include_str!("../../tests/fixtures/ap214_sheet.p21");

/// Apply `replacements` in order to `base`, then insert `extra_records` just
/// before `ENDSEC;\nEND-ISO-10303-21;` when non-empty.
pub(crate) fn patch_p21(base: &str, replacements: &[(&str, &str)], extra_records: &str) -> String {
    let mut source = base.to_owned();
    for (from, to) in replacements {
        source = source.replace(from, to);
    }
    if !extra_records.is_empty() {
        source = source.replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            &format!("{extra_records}\nENDSEC;\nEND-ISO-10303-21;"),
        );
    }
    source
}

/// Patch `base` and decode the resulting STEP exchange under default options.
#[track_caller]
pub(crate) fn decode_patched(
    base: &str,
    replacements: &[(&str, &str)],
    extra_records: &str,
) -> DecodeResult {
    decode_source(patch_p21(base, replacements, extra_records))
}

/// Patch `ap214_sheet.p21` and decode the resulting STEP exchange.
#[track_caller]
pub(crate) fn decode_sheet(replacements: &[(&str, &str)]) -> DecodeResult {
    decode_patched(AP214_SHEET, replacements, "")
}

pub(crate) fn equivalent_seam_source() -> String {
    patch_p21(
        AP214_SHEET,
        &[(
            "#57=SURFACE_CURVE('',#16,(#56),.PCURVE_S1.);",
            "#57=SEAM_CURVE('',#16,(#56,#69),.PCURVE_S1.);",
        )],
        "#69=PCURVE('',#28,#70);\n#70=DEFINITIONAL_REPRESENTATION('',(#71),#50);\n#71=LINE('',#51,#53);",
    )
}

/// The text of `ir` written as `schema`, the export report, and the model that
/// the text decodes to.
#[track_caller]
pub(crate) fn written_and_decoded(ir: &CadIr, schema: StepSchema) -> (String, ExportReport, CadIr) {
    let (text, report) = written_step(ir, schema);
    let decoded = decode_source(&text).into_parts().0;
    (text, report, decoded)
}

/// The line and instance number of the first `entity` record of `source`, and
/// the first instance number above every one that `source` uses.
#[track_caller]
pub(crate) fn written_record<'a>(source: &'a str, entity: &str) -> (&'a str, u64, u64) {
    fn instance(line: &str) -> Option<u64> {
        let (id, _) = line.split_once('=')?;
        id.trim().strip_prefix('#')?.parse().ok()
    }
    let opening = format!("{entity}(");
    let line = source
        .lines()
        .find(|line| line.contains(&opening))
        .expect("a written record of the entity");
    let id = instance(line).expect("an instance number");
    let next_id = source
        .lines()
        .filter_map(instance)
        .max()
        .expect("written STEP entity")
        + 1;
    (line, id, next_id)
}
