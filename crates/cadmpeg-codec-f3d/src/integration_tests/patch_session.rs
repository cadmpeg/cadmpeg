// SPDX-License-Identifier: Apache-2.0
//! A patch write reads its retained archive in the one session of the encode.

use std::io::{Cursor, Read, Write};

use cadmpeg_core::decode::ResourceLimits;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{DecodeOptions, DecodeResult};
use cadmpeg_ir::report::export::WritePath;
use cadmpeg_ir::{CadIr, SourceFidelity};
use zip::CompressionMethod;

use crate::test_support::act_links::f3d_with_act_component_links;
use crate::test_support::assert_patch_declined;
use crate::test_support::native_fixture::update_f3d_native;
use crate::F3dCodec;

const UNREAD_MEMBER: &str = "FusionAssetName[Active]/Unread.dat";

fn decode_within(source: &[u8], limits: ResourceLimits) -> Option<DecodeResult> {
    let options = DecodeOptions {
        policy: cadmpeg_core::decode::DecodePolicy { limits },
        ..DecodeOptions::default()
    };
    crate::test_support::native_fixture::decode_full_with_options(source, &options).ok()
}

fn with_decompressed_total(ceiling: u64) -> ResourceLimits {
    ResourceLimits {
        max_decompressed_bytes_total: ceiling,
        ..ResourceLimits::default()
    }
}

fn renamed_link(decoded: DecodeResult) -> (CadIr, SourceFidelity) {
    let (mut ir, _, fidelity) = decoded.into_parts();
    update_f3d_native(&mut ir, |native| {
        let link = &mut native.act_component_links[0];
        link.references.tracked_entity = 5;
        link.references.instance_root = 71;
        link.references.components_root = 72;
        link.try_set_strings("0_5".into(), "Renamed!!".into())
            .unwrap();
    });
    (ir, fidelity)
}

fn least_decompressed_total(source: &[u8]) -> u64 {
    let (mut refused, mut admitted) = (0_u64, 1_u64 << 26);
    assert!(decode_within(source, with_decompressed_total(refused)).is_none());
    assert!(decode_within(source, with_decompressed_total(admitted)).is_some());
    while admitted - refused > 1 {
        let ceiling = refused + (admitted - refused) / 2;
        if decode_within(source, with_decompressed_total(ceiling)).is_some() {
            admitted = ceiling;
        } else {
            refused = ceiling;
        }
    }
    admitted
}

fn declared_member_total(archive: &[u8]) -> u64 {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    (0..archive.len())
        .map(|index| archive.by_index(index).unwrap().size())
        .sum()
}

#[test]
fn a_patch_reuses_the_deflated_members_read_by_its_baseline() {
    let source = deflated_source();
    let ceiling = least_decompressed_total(&source).max(declared_member_total(&source));
    let limits = with_decompressed_total(ceiling);
    let (ir, fidelity) = renamed_link(decode_within(&source, limits).unwrap());

    let plan = F3dCodec
        .plan(EncodeInput::new(&ir, Some(&fidelity)).with_limits(limits))
        .unwrap();

    assert!(matches!(
        plan.report().write_path(),
        WritePath::Patched { .. }
    ));
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let read = decode_within(&bytes, ResourceLimits::default()).unwrap();
    let written = crate::test_support::native_fixture::f3d_native(read.ir());
    assert_eq!(written.act_component_links[0].references.tracked_entity, 5);
}

#[test]
fn a_parameter_patch_reads_the_design_streams_once() {
    use super::configuration_wire::{fixture, length_override, own};

    let source = include_bytes!("../../../../corpus/f3d/region_A.f3d");
    let limits = with_decompressed_total(
        least_decompressed_total(source).max(declared_member_total(source)),
    );
    let width = fixture(false).1.width;
    let (mut ir, _, fidelity) = decode_within(source, limits).unwrap().into_parts();
    let edit = length_override(15.5);
    let parameter = (ir.design.parameters.iter_mut())
        .find(|parameter| parameter.id == width)
        .unwrap();
    parameter.definition =
        cadmpeg_ir::design::parameter::ParameterDefinition::Expression(edit.expression.unwrap());
    parameter.value = edit.value;

    let plan = F3dCodec
        .plan(EncodeInput::new(&ir, Some(&fidelity)).with_limits(limits))
        .unwrap();

    let path = plan.report().write_path().clone();
    assert!(matches!(path, WritePath::Patched { .. }), "{path:?}");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let read = decode_within(&bytes, ResourceLimits::default()).unwrap();
    assert_eq!(own(read.ir(), &width), ("15.5 mm".to_owned(), 15.5));
}

fn repacked(archive: &[u8], method: CompressionMethod) -> zip::ZipWriter<Cursor<Vec<u8>>> {
    let mut source = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = cadmpeg_container::member_options(method);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let mut payload = Vec::new();
        entry.read_to_end(&mut payload).unwrap();
        out.start_file(entry.name().unwrap(), options).unwrap();
        out.write_all(&payload).unwrap();
    }
    out
}

fn deflated_source() -> Vec<u8> {
    repacked(
        &f3d_with_act_component_links(&[(4, 0)]),
        CompressionMethod::Deflated,
    )
    .finish()
    .unwrap()
    .into_inner()
}

fn with_corrupt_unread_member(archive: &[u8]) -> Vec<u8> {
    let mut out = repacked(archive, CompressionMethod::Stored);
    let deflated = cadmpeg_container::member_options(CompressionMethod::Deflated);
    out.start_file(UNREAD_MEMBER, deflated).unwrap();
    out.write_all(&[0x5a; 4096]).unwrap();
    let mut bytes = out.finish().unwrap().into_inner();
    let name = UNREAD_MEMBER.as_bytes();
    for (signature, crc, name_length, name_start) in
        [(b"PK\x03\x04", 14, 26, 30), (b"PK\x01\x02", 16, 28, 46)]
    {
        let header = (0..bytes.len() - name_start)
            .find(|&offset| {
                let length = usize::from(u16::from_le_bytes([
                    bytes[offset + name_length],
                    bytes[offset + name_length + 1],
                ]));
                bytes[offset..offset + 4] == *signature
                    && bytes.get(offset + name_start..offset + name_start + length) == Some(name)
            })
            .unwrap();
        for byte in &mut bytes[header + crc..header + crc + 4] {
            *byte = !*byte;
        }
    }
    bytes
}

#[test]
fn a_member_that_does_not_inflate_declines_the_patch() {
    let source = with_corrupt_unread_member(&f3d_with_act_component_links(&[(4, 0)]));
    let (ir, fidelity) = renamed_link(decode_within(&source, ResourceLimits::default()).unwrap());

    assert_patch_declined(&ir, Some(&fidelity), &format!("ZIP entry {UNREAD_MEMBER}"));
}

fn with_unread_member(archive: &[u8], name: &str, size: usize) -> Vec<u8> {
    let mut out = repacked(archive, CompressionMethod::Stored);
    let deflated = cadmpeg_container::member_options(CompressionMethod::Deflated);
    out.start_file(name, deflated).unwrap();
    out.write_all(&vec![0x5a; size]).unwrap();
    out.finish().unwrap().into_inner()
}

fn largest_member(archive: &[u8]) -> u64 {
    let mut archive = zip::ZipArchive::new(Cursor::new(archive)).unwrap();
    (0..archive.len())
        .map(|index| archive.by_index(index).unwrap().size())
        .max()
        .unwrap()
}

#[track_caller]
fn planned_decline(ir: &CadIr, fidelity: &SourceFidelity, limits: ResourceLimits) -> String {
    let plan = F3dCodec
        .plan(EncodeInput::new(ir, Some(fidelity)).with_limits(limits))
        .unwrap();
    let Some(cadmpeg_ir::report::export::SynthesisCause::PatchDeclined { reason }) =
        plan.report().synthesis_cause()
    else {
        panic!("the patch declines: {:?}", plan.report().write_path());
    };
    reason.clone()
}

#[test]
fn a_member_past_the_per_expansion_allowance_declines_the_patch() {
    let base = f3d_with_act_component_links(&[(4, 0)]);
    let allowance = largest_member(&base);
    let source = with_unread_member(
        &base,
        UNREAD_MEMBER,
        usize::try_from(allowance).unwrap() + 1,
    );
    let limits = ResourceLimits {
        max_decompressed_bytes_per_expand: allowance,
        ..ResourceLimits::default()
    };
    let (ir, fidelity) = renamed_link(decode_within(&source, limits).unwrap());

    let reason = planned_decline(&ir, &fidelity, limits);
    assert!(
        reason.contains(&format!("ZIP entry {UNREAD_MEMBER} declares"))
            && reason.contains("-byte per-expansion allowance"),
        "{reason}"
    );
}

#[test]
fn an_unreadable_zip_directory_payload_declines_the_patch() {
    const DIRECTORY: &str = "FusionAssetName[Active]/Unread/";
    let base = f3d_with_act_component_links(&[(4, 0)]);
    let allowance = largest_member(&base);
    let source = with_unread_member(&base, DIRECTORY, usize::try_from(allowance).unwrap() + 1);
    let limits = ResourceLimits {
        max_decompressed_bytes_per_expand: allowance,
        ..ResourceLimits::default()
    };
    let (ir, fidelity) = renamed_link(decode_within(&source, limits).unwrap());
    let reason = planned_decline(&ir, &fidelity, limits);
    assert!(reason.contains(DIRECTORY), "{reason}");
}
