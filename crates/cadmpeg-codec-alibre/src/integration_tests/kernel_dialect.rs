// SPDX-License-Identifier: Apache-2.0
//! The ACIS save format of every committed Alibre file, and the evidence that
//! the record decoder reads each save format that the codec admits.
//!
//! Save format 33.0 is the only save format that a committed file declares. The
//! evidence for it is, per part: the record stream frames to its terminator;
//! every shell is closed; the part agrees with its STEP twin
//! (`step_twins.rs`) where it has one; and a part of simple shape has the volume
//! and area that its design values give. Two parts hold surface records that the
//! decoder retains verbatim; both are named below.

use std::collections::BTreeSet;
use std::path::Path;

use cadmpeg_asm::sab::{frame_solved, PartitionEnd};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::corpus::{corpus_files, decode_beside};
use super::*;
use crate::container::{AlibreContainer, SAB_STREAM};
use crate::decode::decode_kernel_stream;
use crate::dialect::kernel_stream;

const SAVE_FORMAT_33_PARTS: [&str; 28] = [
    "P01a.AD_PRT",
    "P03a.AD_PRT",
    "P04d.AD_PRT",
    "P04e.AD_PRT",
    "P10a.AD_PRT",
    "P10b.AD_PRT",
    "P16a.AD_PRT",
    "T01a.AD_PRT",
    "T02a.AD_PRT",
    "T03a.AD_PRT",
    "T03b.AD_PRT",
    "T04a.AD_PRT",
    "T04b.AD_PRT",
    "T05a.AD_PRT",
    "T05b.AD_PRT",
    "T05c.AD_PRT",
    "asm_box.AD_PRT",
    "asm_cylinder.AD_PRT",
    "box.AD_PRT",
    "box_hole.AD_PRT",
    "cone.AD_PRT",
    "cylinder.AD_PRT",
    "cylinder_fillet.AD_PRT",
    "loft.AD_PRT",
    "smp_box.AD_SMP",
    "varfillet_forward.AD_PRT",
    "varfillet_reversed.AD_PRT",
    "varfillet_revolve.AD_PRT",
];

const ASSEMBLIES: [&str; 16] = [
    "M01a.AD_ASM",
    "M02a.AD_ASM",
    "M02b.AD_ASM",
    "M03a.AD_ASM",
    "M03b.AD_ASM",
    "M04a.AD_ASM",
    "M04b.AD_ASM",
    "M05a.AD_ASM",
    "asm_nested.AD_ASM",
    "asm_repeat.AD_ASM",
    "asm_rotated.AD_ASM",
    "asm_two.AD_ASM",
    "sub3.AD_ASM",
    "top_flex.AD_ASM",
    "top_nested_hidden.AD_ASM",
    "top_two_subs.AD_ASM",
];

fn corpus_directory() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre")
}

fn file_names(extensions: &[&str]) -> BTreeSet<String> {
    corpus_files(&corpus_directory())
        .into_iter()
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| extensions.contains(&extension))
        })
        .map(|path| path.file_name().unwrap().to_str().unwrap().to_owned())
        .collect()
}

fn part_names() -> BTreeSet<String> {
    SAVE_FORMAT_33_PARTS
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

#[test]
fn the_corpus_declares_save_format_33_and_no_other() {
    assert_eq!(file_names(&["AD_PRT", "AD_SMP"]), part_names());
    assert_eq!(
        file_names(&["AD_ASM"]),
        ASSEMBLIES.iter().map(|name| (*name).to_owned()).collect()
    );
    for name in part_names() {
        let bytes = std::fs::read(corpus_directory().join(&name)).unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let sab = container.stream(&ctx, SAB_STREAM).unwrap();
        let kernel = kernel_stream(sab.window()).unwrap();
        assert_eq!(
            kernel.header.metadata.save_format_version,
            Some(3300),
            "{name}"
        );
    }
}

#[test]
fn save_format_33_is_admitted_for_every_part_and_member() {
    let directory = corpus_directory();
    for name in part_names()
        .into_iter()
        .chain(ASSEMBLIES.iter().map(|name| (*name).to_owned()))
    {
        let bytes = std::fs::read(directory.join(&name)).unwrap();
        let result = decode_beside(&bytes, &directory);
        let kinds = loss_kinds(&result);
        for code in [
            AlibreLossCode::SourceDialectUnverified,
            AlibreLossCode::AssemblyMemberDialectUnverified,
        ] {
            assert!(!kinds.contains(&code.kind()), "{name}: {code:?}");
        }
        if name.ends_with("AD_ASM") {
            continue;
        }
        let layers = result.ir().source.as_ref().unwrap().dialects().unwrap();
        let kernel = layers
            .iter()
            .find(|layer| layer.format() == "acis")
            .unwrap_or_else(|| panic!("{name}: no kernel layer"));
        assert_eq!(kernel.dialect().as_str(), "acis:save-format-33", "{name}");
        assert_eq!(kernel.admission(), &Admission::Admitted, "{name}");
    }
}

#[test]
fn every_part_frames_to_its_terminator_and_closes_its_shells() {
    let directory = corpus_directory();
    for name in part_names() {
        let bytes = std::fs::read(directory.join(&name)).unwrap();
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let container = AlibreContainer::open(&ctx, root).unwrap();
        let sab = container.stream(&ctx, SAB_STREAM).unwrap();
        let kernel = kernel_stream(sab.window()).unwrap();
        let solved = frame_solved(&ctx, sab.window(), kernel.records_at, &kernel.header).unwrap();
        assert_eq!(solved.end, PartitionEnd::Closed, "{name}: terminator");
        let (brep, _, _) = decode_kernel_stream(&ctx, sab.window(), &kernel).unwrap();
        assert!(brep.unknowns.is_empty(), "{name}: retained records");
        assert!(brep.withheld.is_empty(), "{name}: withheld records");
        assert_eq!(brep.stats.missing_face_surfaces(), 0, "{name}");
        let result = decode(&bytes);
        let body = measured_body(result.ir());
        assert!(!body.shells().is_empty(), "{name}");
        for shell in body.shells() {
            assert!(shell.closed(), "{name}: open shell");
            assert_eq!(*shell.open_edge_count(), 0, "{name}");
        }
    }
}

#[test]
fn decode_kernel_stream_reports_unread_tail_loss_on_truncated_sab() {
    let mut bytes = Vec::from(cadmpeg_asm::acis_header::MAGIC.as_slice());
    for value in [21_800_u32, 0, 2, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in ["ACIS", "218.0 synthetic", "Synthetic"] {
        bytes.push(0x07);
        bytes.push(u8::try_from(value.len()).expect("short string"));
        bytes.extend_from_slice(value.as_bytes());
    }
    for value in [10.0_f64, 1.0e-6, 1.0e-10] {
        bytes.push(0x06);
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(b"\x0d\x04body\x0c");
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    bytes.push(0x11);
    bytes.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
    let kernel = kernel_stream(&bytes).expect("kernel header");
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let (_, _, unread_tail) = decode_kernel_stream(&ctx, &bytes, &kernel).unwrap();
    assert!(
        unread_tail.is_some_and(|msg| msg.contains("truncated")),
        "expected unread tail loss mentioning truncation"
    );
}

fn measured_value(quantity: Option<&Quantity<cadmpeg_measure::value::Scalar>>) -> (f64, f64) {
    match quantity.expect("a stated quantity") {
        Quantity::Measured(measured) => {
            (measured.value().value.get(), measured.numeric_error().get())
        }
        Quantity::Unavailable(unavailable) => panic!("unavailable: {unavailable:?}"),
    }
}

#[test]
fn simple_parts_have_the_volume_and_area_of_their_design_values() {
    let box_volume = 2.0 * BOX_HALF_X * 2.0 * BOX_HALF_Y * BOX_HEIGHT;
    let box_area = 2.0
        * (2.0 * BOX_HALF_X * 2.0 * BOX_HALF_Y
            + 2.0 * BOX_HALF_X * BOX_HEIGHT
            + 2.0 * BOX_HALF_Y * BOX_HEIGHT);
    let cylinder_volume = PI * CYLINDER_RADIUS * CYLINDER_RADIUS * CYLINDER_HEIGHT;
    let cylinder_area = 2.0 * PI * CYLINDER_RADIUS * (CYLINDER_RADIUS + CYLINDER_HEIGHT);
    let directory = corpus_directory();
    for (name, volume, area) in [
        ("box.AD_PRT", box_volume, box_area),
        ("asm_box.AD_PRT", box_volume, box_area),
        ("P01a.AD_PRT", box_volume, box_area),
        ("cylinder.AD_PRT", cylinder_volume, cylinder_area),
        ("asm_cylinder.AD_PRT", cylinder_volume, cylinder_area),
    ] {
        let bytes = std::fs::read(directory.join(name)).unwrap();
        let body = measured_body(decode(&bytes).ir());
        let (actual, error) = measured_value(body.volume().as_ref());
        assert!(
            (actual - volume).abs() <= error + MEASURE_RELATIVE_FLOOR * volume,
            "{name}: volume {actual} versus {volume}"
        );
        let (actual, error) = measured_value(body.area().as_ref());
        assert!(
            (actual - area).abs() <= error + MEASURE_RELATIVE_FLOOR * area,
            "{name}: area {actual} versus {area}"
        );
    }
}
