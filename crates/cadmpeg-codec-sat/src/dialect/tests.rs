// SPDX-License-Identifier: Apache-2.0
//! The registry is the oracle for the pinned ids, so the test reads it rather
//! than a second copy of the list.

use super::{RecordStreamStart, StreamEvidence};
use crate::loss::SatLossCode;
use crate::registry_ids::FORMAT;
use crate::test_support::test_streams::{
    acis_text_sphere_stream, binary_sphere_stream, text_sphere_stream, BinaryFixtureKind,
    UNVERIFIED_SAVE_FORMAT,
};
use crate::SatCodec;
use cadmpeg_asm::kernel_header::{BinaryHeader, KernelFamily, KernelHeader};
use cadmpeg_core::decode::InspectOptions;
use cadmpeg_core::dialect::{Admission, Grammar};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn enum_and_registry_rows_are_closed_bidirectionally() -> Result<(), Box<dyn std::error::Error>> {
    let reportable = [
        StreamEvidence::Binary {
            header: &header(KernelFamily::Asm, None),
            stream: Some(RecordStreamStart(0)),
        },
        StreamEvidence::Binary {
            header: &header(KernelFamily::Acis, None),
            stream: Some(RecordStreamStart(0)),
        },
        StreamEvidence::Text(None),
    ]
    .map(|evidence| evidence.dialect());
    cadmpeg_test_support::assert_dialect_rows_closed(&reportable, FORMAT)?;
    Ok(())
}

/// A `family` header declaring `save_format_version` and nothing else that
/// classification reads.
fn header(family: KernelFamily, save_format_version: Option<u32>) -> BinaryHeader {
    BinaryHeader {
        family,
        width: cadmpeg_asm::kernel_header::RefWidth::Four,
        metadata: KernelHeader {
            save_format_version,
            entity_count: None,
            flags: None,
            product_family: None,
            product_version: None,
            save_date: None,
            scale: None,
            linear: None,
            angular: None,
        },
    }
}

/// An ACIS-terminated text stream at `save_format_version`.
///
/// The product strings name ASM while the terminator names ACIS, which is the
/// asymmetry the gate must ignore: the branch comes from the terminator line.
fn acis_text(save_format_version: u32) -> Vec<u8> {
    format!(
        "{save_format_version} 0 1 0 \n\
         16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n\
         1 1e-06 1.0e-10 \n\
         body $-1 -1 $-1 $-1 $-1 $-1 #\n\
         End-of-ACIS-data \n"
    )
    .into_bytes()
}

/// One end-to-end case: real bytes, the row they must classify into, and
/// whether semantic decode is admitted.
struct Case {
    label: &'static str,
    bytes: Vec<u8>,
    id: &'static str,
    kernel_id: &'static str,
    kernel_admission: Admission,
}

fn cases() -> Vec<Case> {
    vec![
        Case {
            label: "asm text sphere",
            bytes: text_sphere_stream(1.0),
            id: "sat:text",
            kernel_id: "acis:text-asm",
            kernel_admission: Admission::Admitted,
        },
        Case {
            label: "asm binary sphere",
            bytes: binary_sphere_stream(BinaryFixtureKind::Asm),
            id: "sat:asm-binary",
            kernel_id: "acis:asm-binaryfile-8",
            kernel_admission: Admission::Admitted,
        },
        Case {
            label: "acis binary sphere at 218",
            bytes: binary_sphere_stream(BinaryFixtureKind::Acis),
            id: "sat:acis-binary",
            kernel_id: "acis:save-format-218",
            kernel_admission: Admission::Admitted,
        },
        Case {
            label: "acis text at 700",
            bytes: acis_text(700),
            id: "sat:text",
            kernel_id: "acis:text-acis",
            kernel_admission: Admission::Residual,
        },
        Case {
            label: "acis text sphere outside the verified band",
            bytes: acis_text_sphere_stream(UNVERIFIED_SAVE_FORMAT),
            id: "sat:text",
            kernel_id: "acis:text-acis",
            kernel_admission: Admission::Residual,
        },
        Case {
            label: "acis binary sphere outside the verified band",
            bytes: binary_sphere_stream(BinaryFixtureKind::AcisUnverifiedBand),
            id: "sat:acis-binary",
            kernel_id: "acis:save-format-binary-other",
            kernel_admission: Admission::Unverified {
                using: Grammar::of(&cadmpeg_asm::dialect::registry_ids::ACIS_SAVE_FORMAT_218),
            },
        },
        Case {
            label: "acis text at 218",
            bytes: acis_text(21_800),
            id: "sat:text",
            kernel_id: "acis:text-acis",
            kernel_admission: Admission::Admitted,
        },
    ]
}

#[test]
fn decode_admission_matches_the_stream_and_carries_the_recovery_mark() {
    // End to end on real bytes: the admission the decode reports, and the
    // recovery loss charged exactly with it.
    let recovery = SatLossCode::SourceDialectUnverified.kind();
    for case in cases() {
        let result = SatCodec
            .decode(
                &mut Cursor::new(case.bytes.clone()),
                &DecodeOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{}: {error}", case.label));
        let charged = result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == recovery);
        let matched = result
            .report()
            .dialects()
            .expect("SAT reports dialect layers")
            .primary();

        assert_eq!(matched.admission(), &Admission::Admitted, "{}", case.label);
        let kernel = result
            .report()
            .dialects()
            .as_ref()
            .expect("SAT reports dialect layers")
            .iter()
            .nth(1)
            .expect("SAT reports its ACIS layer");
        assert_eq!(kernel.admission(), &case.kernel_admission, "{}", case.label);
        assert_eq!(
            matches!(
                kernel.admission(),
                Admission::Unverified { .. } | Admission::Residual
            ),
            charged,
            "{}: admission and the recovery mark must agree",
            case.label
        );
    }
}

#[test]
fn decode_reports_exactly_one_primary_layer_match_and_mirrors_it_into_the_source() {
    for case in cases() {
        let result = SatCodec
            .decode(
                &mut Cursor::new(case.bytes.clone()),
                &DecodeOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{}: {error}", case.label));
        let dialects = result
            .report()
            .dialects()
            .expect("SAT reports dialect layers");

        assert_eq!(dialects.iter().count(), 2, "{}", case.label);
        let matched = dialects.primary();
        assert_eq!(matched.format(), FORMAT, "{}", case.label);
        assert_eq!(matched.dialect().as_str(), case.id, "{}", case.label);
        let kernel = dialects.iter().nth(1).expect("SAT reports its ACIS layer");
        assert_eq!(kernel.format(), "acis", "{}", case.label);
        assert_eq!(kernel.dialect().as_str(), case.kernel_id, "{}", case.label);

        // Identity survives refusal: the empty-IR result carries the same row.
        let source = result.ir().source.as_ref().expect("source metadata");
        assert_eq!(source.dialect(), Some(matched), "{}", case.label);
        assert!(
            !source.dialect().unwrap().declared().is_empty(),
            "{}: every stream declares at least its encoding",
            case.label
        );
    }
}

#[test]
fn inspect_and_decode_agree_on_the_row_and_the_admission() {
    for case in cases() {
        let summary = SatCodec
            .inspect(
                &mut Cursor::new(case.bytes.clone()),
                &InspectOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{}: {error}", case.label));
        let decoded = SatCodec
            .decode(
                &mut Cursor::new(case.bytes.clone()),
                &DecodeOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{}: {error}", case.label));

        assert_eq!(
            summary
                .dialects()
                .as_ref()
                .expect("SAT inspection reports dialect layers")
                .iter()
                .count(),
            2,
            "{}",
            case.label
        );
        assert_eq!(
            summary.dialects(),
            decoded.report().dialects(),
            "{}: inspect and decode read the same evidence",
            case.label
        );
    }
}
