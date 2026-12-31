// SPDX-License-Identifier: Apache-2.0
//! A design saved as CADIR JSON, read back with its decode sidecar, edited,
//! and written as F3D: the output is the one the decode writes with the same
//! edit.

use std::io::Cursor;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::export::{ExportReport, WritePath};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::{CadIr, RetainedSourceRecord, SourceFidelity};
use cadmpeg_test_support::design::millimetres;

use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::{
    f3d_with_smbh_and_manifest_version, f3d_with_smbh_and_protein, with_manifest_version,
};
use crate::F3dCodec;

const SOURCE: &[u8] = include_bytes!("../../../../corpus/f3d/region_A.f3d");

fn decode(bytes: &[u8]) -> DecodeResult {
    F3dCodec
        .decode(&mut Cursor::new(bytes.to_vec()), &DecodeOptions::default())
        .expect("decode")
}

fn saved(ir: &CadIr) -> CadIr {
    CadIr::from_json(&ir.to_canonical_json().expect("CADIR JSON")).expect("read back")
}

fn write(ir: &CadIr, decoded: &DecodeResult) -> (Vec<u8>, ExportReport) {
    let plan = F3dCodec
        .plan(EncodeInput::new(ir, Some(decoded.source_fidelity())))
        .expect("plan");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write");
    (bytes, report)
}

fn parameter(ir: &CadIr, name: &str) -> ParameterId {
    cadmpeg_test_support::design::parameter_named(ir, name)
        .id
        .clone()
}

#[test]
fn a_complete_pipe_is_written_without_an_unread_operand() {
    use crate::test_support::pipe::{Config, Fixture, Layout, SectionFrame};
    for (thickness, complete) in [(0.15, true), (-0.15, false)] {
        let source = Fixture::new(Config {
            hollow: true,
            values: [1.0, 1.0, 0.6, thickness],
            section: Some(SectionFrame::of(0)),
            layout: Layout {
                timeline: Some(2),
                ..Layout::default()
            },
            ..Config::default()
        })
        .archive();
        let decoded = decode(&source);
        let [feature] = decoded.ir().design.features.as_slice() else {
            panic!("one design feature")
        };
        assert_eq!(feature.unstated.is_none(), complete);
        let (written, report) = write(decoded.ir(), &decoded);
        assert_eq!(
            !report
                .losses
                .iter()
                .any(|loss| loss.message.contains(feature.id.as_str())),
            complete
        );
        let again = decode(&written);
        assert_eq!(again.ir().design.features, decoded.ir().design.features);
    }
}

#[test]
fn a_saved_design_patches_from_one_read_of_the_archive() {
    let source = f3d_with_smbh_and_manifest_version(&synthetic_geometry_smbh(), "3-3-0-0");
    let decoded = decode(&source);
    let mut read = saved(decoded.ir());
    let at = read.geometry.points[0].position().get();
    read.geometry.points[0].set_position(
        FinitePoint3::new(Point3::new(at.x + 1.0, at.y, at.z)).expect("a finite point"),
    );
    let within = |max_input_bytes: u64| cadmpeg_core::decode::ResourceLimits {
        max_input_bytes,
        ..cadmpeg_core::decode::ResourceLimits::default()
    };
    let plan = F3dCodec
        .plan(
            EncodeInput::new(&read, Some(decoded.source_fidelity()))
                .with_limits(within(cadmpeg_core::decode::u64_from_index(source.len()))),
        )
        .expect("the write reads the archive once");
    assert!(
        matches!(plan.report().write_path(), WritePath::Patched { .. }),
        "{:?}",
        plan.report().losses
    );
}

#[test]
fn a_design_edit_with_no_byte_patch_is_named_and_synthesized() {
    let decoded = decode(SOURCE);
    let id = parameter(decoded.ir(), "d1");
    let mut read = saved(decoded.ir());
    read.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == id)
        .expect("design parameter")
        .comment = Some("edited".into());

    let (_, report) = write(&read, &decoded);
    let comment = format!("design.parameters[{id}].comment");
    let cause = report.synthesis_cause().map(ToString::to_string);
    assert!(
        cause.as_ref().is_some_and(|cause| cause.contains(&comment)),
        "{cause:?}"
    );
}

const CATALOG_ROW: &str = "f3d:manifest-3-2-0-0";

fn off_catalog_source() -> Vec<u8> {
    with_manifest_version(SOURCE, "3-3-0-0")
}

fn write_to(
    ir: &CadIr,
    fidelity: &SourceFidelity,
    request: TargetRequest<'_>,
) -> (Vec<u8>, ExportReport) {
    let plan = F3dCodec
        .plan(EncodeInput::new(ir, Some(fidelity)).with_target(request))
        .expect("plan");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write");
    (bytes, report)
}

fn undecodable(decoded: &DecodeResult) -> SourceFidelity {
    let mut fidelity = decoded.source_fidelity().clone();
    fidelity
        .remove_retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .expect("a retained archive");
    fidelity
        .insert_retained_record(
            cadmpeg_f3d_native::ids::file_source_image_id(),
            RetainedSourceRecord::whole("f3d", b"not an archive".to_vec()),
        )
        .expect("one retained archive");
    fidelity
}

fn d1(bytes: &[u8]) -> Option<ParameterValue> {
    decode(bytes)
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.name.as_ref().is_some_and(|name| *name == "d1"))
        .expect("d1 written")
        .value
        .clone()
}

fn with_d1_edited(decoded: &DecodeResult) -> CadIr {
    let id = parameter(decoded.ir(), "d1");
    let mut read = saved(decoded.ir());
    cadmpeg_check::edit::Editor::new(
        &mut read,
        &cadmpeg_ir::report::strictness::Strictness::default(),
    )
    .expect("editor")
    .set_dimension(&id, millimetres(3.0))
    .expect("edit");
    read
}

fn three_millimetres() -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(3.0).expect("finite"))
}

#[test]
fn a_retained_archive_that_does_not_decode_declines_the_patch() {
    let decoded = decode(SOURCE);
    let (bytes, report) = write_to(
        &with_d1_edited(&decoded),
        &undecodable(&decoded),
        TargetRequest::Unnamed,
    );
    assert!(
        matches!(
            report.synthesis_cause(),
            Some(cadmpeg_ir::report::export::SynthesisCause::PatchDeclined { .. })
        ),
        "{:#?}",
        report.write_path()
    );
    assert_eq!(d1(&bytes), Some(three_millimetres()));
}

#[test]
fn a_displaced_write_names_the_records_that_an_undecodable_archive_withholds() {
    let decoded = decode(&off_catalog_source());
    let read = saved(decoded.ir());
    let unread = |fidelity: &SourceFidelity| {
        let (_, report) = write_to(&read, fidelity, TargetRequest::Explicit(CATALOG_ROW));
        let code = crate::loss::F3dLossCode::WriterSourceRecordsUnread.kind();
        report
            .losses
            .iter()
            .filter(|loss| loss.code == code)
            .count()
    };
    assert_eq!(unread(&undecodable(&decoded)), 1);
    assert_eq!(unread(decoded.source_fidelity()), 0);
}

#[test]
fn an_edited_dimension_synthesizes_the_same_file_from_the_decode_and_from_cadir() {
    let decoded = decode(&off_catalog_source());
    let read = with_d1_edited(&decoded);
    let mut direct = decoded.ir().clone();
    direct.design = read.design.clone();
    let request = TargetRequest::Explicit(CATALOG_ROW);
    let (bytes, report) = write_to(&read, decoded.source_fidelity(), request);
    assert!(matches!(report.write_path(), WritePath::Synthesized { .. }));
    assert_eq!(
        bytes,
        write_to(&direct, decoded.source_fidelity(), request).0
    );
    assert_eq!(d1(&bytes), Some(three_millimetres()));
}

type Stated = Box<dyn Fn(&CadIr, &CadIr) -> bool>;

type Arm<'a> = (
    &'a str,
    &'a DecodeResult,
    Box<dyn Fn(&mut CadIr) + 'a>,
    Stated,
);

#[test]
fn each_patched_edit_writes_the_same_file_from_the_decode_and_from_cadir() {
    use super::configuration_wire as wire;

    let (configured, fixture) = wire::fixture(true);
    let width = &fixture.width;
    let parameter = |ir: &mut CadIr, edit: &dyn Fn(&mut DesignParameter)| {
        edit(
            ir.design
                .parameters
                .iter_mut()
                .find(|parameter| parameter.id == *width)
                .expect("the length parameter"),
        );
    };
    let (plain, _) = wire::fixture(false);
    let solid = decode(SOURCE);
    let carriers = decode(&f3d_with_smbh_and_protein(&synthetic_geometry_smbh()));
    let expression = wire::length_override(15.5)
        .expression
        .map(ParameterDefinition::Expression)
        .expect("an expression");
    let value = wire::length_override(15.5).value;
    let held = |id: &ParameterId, ir: &CadIr| {
        ir.design
            .parameters
            .iter()
            .find(|parameter| parameter.id == *id)
            .cloned()
            .expect("the length parameter")
    };
    let arms: Vec<Arm<'_>> = vec![
        (
            "parameter expression",
            &plain,
            Box::new(|ir| parameter(ir, &|own| own.definition = expression.clone())),
            Box::new({
                let id = width.clone();
                move |read, stated| held(&id, read).definition == held(&id, stated).definition
            }),
        ),
        (
            "cached value",
            &plain,
            Box::new(|ir| parameter(ir, &|own| own.value.clone_from(&value))),
            Box::new({
                let id = width.clone();
                move |read, stated| held(&id, read).value == held(&id, stated).value
            }),
        ),
        (
            "configuration cell",
            &configured,
            Box::new(|ir| {
                wire::named_mut(ir, "B")
                    .overrides
                    .parameters
                    .insert(width.clone(), wire::length_override(9.0));
            }),
            Box::new(|read, stated| {
                wire::named(read, "B").overrides == wire::named(stated, "B").overrides
            }),
        ),
        (
            "point",
            &carriers,
            Box::new(|ir| {
                let at = ir.geometry.points[0].position().get();
                ir.geometry.points[0].set_position(
                    FinitePoint3::new(Point3::new(at.x + 1.0, at.y, -0.0)).expect("finite"),
                );
            }),
            Box::new(|read, stated| read.geometry.points == stated.geometry.points),
        ),
        (
            "curve geometry",
            &solid,
            Box::new(|ir| {
                let line = ir
                    .geometry
                    .curves
                    .iter_mut()
                    .find_map(|curve| match &mut curve.geometry {
                        CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => Some(line),
                        _ => None,
                    })
                    .expect("a line");
                let origin = line.origin().get();
                *line = LineCurve::try_new(
                    Point3::new(origin.x, origin.y + 2.0, origin.z),
                    *line.direction().as_raw(),
                )
                .expect("a line");
            }),
            Box::new(|read, stated| read.geometry.curves == stated.geometry.curves),
        ),
        (
            "appearance",
            &carriers,
            Box::new(|ir| {
                ir.model.appearances[0].base_color =
                    Some(cadmpeg_ir::topology::Color::new(0.2, 0.3, 0.4, 1.0).expect("a color"));
            }),
            Box::new(|read, stated| read.model.appearances == stated.model.appearances),
        ),
    ];
    for (name, decoded, edit, stated) in arms {
        let mut direct = decoded.ir().clone();
        edit(&mut direct);
        let mut read = saved(decoded.ir());
        edit(&mut read);
        assert!(
            !stated(decoded.ir(), &direct),
            "{name}: the edit changes nothing"
        );
        let (from_decode, report) = write(&direct, decoded);
        let (from_saved, saved_report) = write(&read, decoded);
        let (from_edited, edited_report) = write(&saved(&direct), decoded);
        for report in [&report, &saved_report, &edited_report] {
            assert!(
                matches!(report.write_path(), WritePath::Patched { .. }),
                "{name}: {:?}",
                report.synthesis_cause().map(ToString::to_string)
            );
        }
        assert!(from_decode == from_saved, "{name}: the saved decode");
        assert!(from_decode == from_edited, "{name}: the saved edit");
        assert_eq!(report.losses, saved_report.losses, "{name}");
        assert_eq!(report.losses, edited_report.losses, "{name}");
        assert!(
            stated(decode(&from_saved).ir(), &direct),
            "{name} does not read back: {:#?}",
            report.losses
        );
    }
}

#[test]
fn an_active_row_edit_patches_the_same_file_and_is_named_once() {
    use super::configuration_wire as wire;

    let (decoded, _) = wire::fixture(true);
    let activate = |ir: &mut CadIr| {
        let row = wire::named(ir, "B").id.clone();
        for scope in &mut ir.design.scopes {
            scope.active_configuration = Some(row.clone());
        }
    };
    let mut direct = decoded.ir().clone();
    activate(&mut direct);
    let mut read = saved(decoded.ir());
    activate(&mut read);
    let (from_decode, report) = write(&direct, &decoded);
    let (from_saved, saved_report) = write(&read, &decoded);
    let (from_edited, edited_report) = write(&saved(&direct), &decoded);
    assert!(from_decode == from_saved, "the saved decode");
    assert!(from_decode == from_edited, "the saved edit");
    assert_eq!(report.losses, saved_report.losses);
    assert_eq!(report.losses, edited_report.losses);
    let named = report
        .losses
        .iter()
        .map(|loss| loss.message.matches(" active in place of ").count())
        .sum::<usize>();
    assert_eq!(named, 1, "{:#?}", report.losses);
}

#[test]
fn source_image_compaction_omits_redundant_arenas_and_provenance() {
    let source = crate::test_support::zip_fixture::f3d_with_smbh(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
    );
    let decoded = F3dCodec
        .decode(
            &mut std::io::Cursor::new(&source),
            &DecodeOptions::default(),
        )
        .expect("compacted decode");
    let (ir, _, fidelity) = decoded.into_parts();
    assert!(
        fidelity
            .retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
            .is_some(),
        "source image must be retained"
    );
    let namespace = ir
        .native
        .namespace_any("f3d")
        .expect("f3d native namespace");
    for arena in namespace.arenas().keys() {
        assert!(
            !cadmpeg_f3d_native::native::F3dNative::is_never_linked_source_backed(arena.as_str()),
            "redundant source-backed arena `{arena}` should be omitted"
        );
    }
    let full = crate::test_support::native_fixture::decode_full(&source);
    let full_ns = full
        .ir()
        .native
        .namespace_any("f3d")
        .expect("full f3d native");
    assert!(
        full_ns.arenas().contains_key("asm_history_records"),
        "full decode retains asm_history_records"
    );
    for rec in &full_ns.arenas()["asm_history_records"] {
        assert!(
            !fidelity.annotations.provenance.contains_key(rec.id()),
            "omitted record `{}` must have no provenance entry",
            rec.id()
        );
    }
    let neutral = cadmpeg_check::validate::validate_neutral(&ir).expect("validate neutral");
    assert!(neutral.is_ok(), "{neutral:#?}");
    crate::test_support::with_decode_context(|ctx| {
        let findings = crate::validate::validate_native_with_source(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &ir,
            Some(&fidelity),
        )
        .expect("validate native");
        assert!(
            findings
                .iter()
                .all(|f| f.severity != cadmpeg_ir::report::Severity::Error),
            "{findings:#?}"
        );
    });
}

#[test]
fn compacted_saved_cadir_round_trips_neutral_edit_and_restores_native_arenas() {
    let source = crate::test_support::zip_fixture::f3d_with_smbh(
        &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
    );
    let decoded = F3dCodec
        .decode(
            &mut std::io::Cursor::new(&source),
            &DecodeOptions::default(),
        )
        .expect("compacted decode");
    let (ir, report, fidelity) = decoded.into_parts();
    let ir_json = ir.to_canonical_json().expect("serialize ir");
    let mut sidecar_bytes = Vec::new();
    cadmpeg_ir::source_fidelity::DecodeSidecar::write_bound(
        &mut sidecar_bytes,
        &cadmpeg_ir::hash::digest::Sha256Digest::digest(ir_json.as_bytes()),
        &report,
        &fidelity,
        &fidelity.annotations,
    )
    .expect("serialize sidecar");
    let mut restored_ir = CadIr::from_json(&ir_json).expect("deserialize ir");
    let (restored_sidecar, _) = cadmpeg_ir::source_fidelity::DecodeSidecar::read(
        std::str::from_utf8(&sidecar_bytes).expect("utf8 sidecar"),
    )
    .expect("deserialize sidecar");
    let restored_fidelity = restored_sidecar.fidelity.expect("sidecar fidelity");

    let image = cadmpeg_ir::codec::write::EncodeInput::new(&restored_ir, Some(&restored_fidelity))
        .kept_image(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
        .expect("the sidecar keeps the source image");
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let target_restored = crate::test_support::with_decode_context(|ctx| {
        crate::writer::target::with_source_native(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            &restored_ir,
            Some(&crate::writer::KeptArchive::new(image, &arena)),
            &mut Vec::new(),
        )
    })
    .expect("restore source-image native")
    .expect("compacted ir should be restored");
    let full = crate::test_support::native_fixture::decode_full(&source);
    let restored_native = crate::test_support::native_fixture::f3d_native(&target_restored);
    let full_native = crate::test_support::native_fixture::f3d_native(full.ir());
    assert_eq!(
        restored_native.edge_continuities,
        full_native.edge_continuities
    );
    assert_eq!(restored_native.edge_ownerships, full_native.edge_ownerships);
    assert_eq!(
        restored_native.vertex_ownerships,
        full_native.vertex_ownerships
    );
    assert_eq!(restored_native.face_sidedness, full_native.face_sidedness);
    assert_eq!(
        restored_native.body_native_keys,
        full_native.body_native_keys
    );

    let orig = restored_ir.geometry.points[0].position().get();
    restored_ir.geometry.points[0].set_position(
        cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            orig.x + 1.0,
            orig.y,
            orig.z,
        ))
        .expect("finite point"),
    );
    let mut patched = Vec::new();
    let write_report = F3dCodec
        .plan(cadmpeg_ir::codec::write::EncodeInput::new(
            &restored_ir,
            Some(&restored_fidelity),
        ))
        .and_then(|plan| plan.write_to(&mut patched))
        .expect("patch compacted saved document");
    assert!(
        matches!(write_report.write_path(), WritePath::Patched { .. }),
        "{:?}",
        write_report.write_path()
    );
    let redecoded = crate::test_support::native_fixture::decode_full(&patched);
    assert_eq!(
        redecoded.ir().geometry.points[0].position().get(),
        restored_ir.geometry.points[0].position().get()
    );
    let redecoded_native = crate::test_support::native_fixture::f3d_native(redecoded.ir());
    assert_eq!(
        redecoded_native.edge_continuities,
        full_native.edge_continuities
    );
    assert_eq!(
        redecoded_native.edge_ownerships,
        full_native.edge_ownerships
    );
    assert_eq!(
        redecoded_native.vertex_ownerships,
        full_native.vertex_ownerships
    );
    assert_eq!(redecoded_native.face_sidedness, full_native.face_sidedness);
    assert_eq!(
        redecoded_native.body_native_keys,
        full_native.body_native_keys
    );
    assert!(cadmpeg_check::validate::validate_neutral(redecoded.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn verify_probe_displaced_writes() {
    let hist = |smbh: &[u8]| f3d_with_smbh_and_manifest_version(smbh, "3-3-0-0");
    for (name, source) in [
        ("region", off_catalog_source()),
        ("geometry only", hist(&synthetic_geometry_smbh())),
        (
            "history",
            hist(
                &crate::test_support::smbh_geometry_fixture::synthetic_geometry_with_history_smbh(),
            ),
        ),
        (
            "good history",
            hist(&crate::test_support::history_stream::one_edge_update_smbh(
                |_| {},
            )),
        ),
    ] {
        let decoded = decode(&source);
        let read = saved(decoded.ir());
        let mut without = decoded.source_fidelity().clone();
        without
            .remove_retained_record(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID)
            .expect("a retained archive");
        for (state, fidelity) in [
            ("intact", decoded.source_fidelity().clone()),
            ("undecodable", undecodable(&decoded)),
            ("absent", without),
        ] {
            let (bytes, report) = write_to(&read, &fidelity, TargetRequest::Explicit(CATALOG_ROW));
            let arena = cadmpeg_core::decode::DecodeArena::new();
            let image = EncodeInput::new(&read, Some(&fidelity))
                .kept_image(cadmpeg_f3d_native::ids::FILE_SOURCE_IMAGE_ID);
            let restored = crate::test_support::with_decode_context(|ctx| {
                crate::writer::target::with_source_native(
                    ctx,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                    &read,
                    image
                        .map(|image| crate::writer::KeptArchive::new(image, &arena))
                        .as_ref(),
                    &mut Vec::new(),
                )
            })
            .expect("restore");
            let native =
                crate::test_support::native_fixture::f3d_native(restored.as_ref().unwrap_or(&read));
            eprintln!(
                "PROBE {name} / {state}: {} bytes, links {}, timestamps {}, histories {}",
                bytes.len(),
                native.sketch_curve_links.len(),
                native.creation_timestamps.len(),
                native.asm_histories.len(),
            );
            for loss in report
                .losses
                .iter()
                .filter(|loss| loss.code.to_string().contains("source-records"))
            {
                eprintln!(
                    "PROBE     {} {:?} {}",
                    loss.code, loss.severity, loss.message
                );
            }
        }
    }
}
