// SPDX-License-Identifier: Apache-2.0
//! A design saved as CADIR JSON, read back with its decode sidecar, edited,
//! and written as F3D: the output is the one the decode writes with the same
//! edit.

use std::io::Cursor;
use std::num::NonZeroI8;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::edit::Literal;
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterValue};
use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::export::{ExportReport, WritePath};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::{CadIr, RetainedSourceRecord, SourceFidelity};

use crate::test_support::smbh_geometry_fixture::{
    synthetic_geometry_smbh, synthetic_geometry_with_history_smbh,
};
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
    let read = CadIr::from_json(&ir.to_canonical_json().expect("CADIR JSON")).expect("read back");
    assert!(!read.model.omitted_arenas_held());
    read
}

fn write(ir: &CadIr, decoded: &DecodeResult) -> (Vec<u8>, ExportReport) {
    let plan = F3dCodec
        .plan(EncodeInput::new(ir, Some(decoded.source_fidelity())))
        .expect("plan");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write");
    (bytes, report)
}

fn millimetres(value: f64) -> Literal {
    Literal::Number {
        value: FiniteReal::new(value).expect("finite"),
        unit: Unit(vec![UnitFactor {
            symbol: UnitSymbol::Mm,
            power: NonZeroI8::new(1).expect("power"),
        }]),
    }
}

fn parameter(ir: &CadIr, name: &str) -> ParameterId {
    ir.design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|candidate| *candidate == name)
        })
        .expect("design parameter")
        .id
        .clone()
}

#[test]
fn a_saved_design_writes_an_edited_dimension_as_its_decode_does() {
    let decoded = decode(SOURCE);
    let id = parameter(decoded.ir(), "d1");
    let mut read = saved(decoded.ir());
    read.edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .expect("editor")
        .set_dimension(&id, millimetres(3.0))
        .expect("edit");
    let mut direct = decoded.ir().clone();
    direct
        .edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .expect("editor")
        .set_dimension(&id, millimetres(3.0))
        .expect("edit");

    let (from_saved, report) = write(&read, &decoded);
    let (from_decode, direct_report) = write(&direct, &decoded);
    assert_eq!(from_saved, from_decode);
    assert_eq!(report.losses, direct_report.losses);
    let written = decode(&from_saved);
    let d1 = written
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.name.as_ref().is_some_and(|name| *name == "d1"))
        .expect("d1 written");
    assert_eq!(
        d1.value,
        Some(ParameterValue::Number(
            FiniteReal::new(3.0).expect("finite")
        ))
    );
}

/// The unread operand of a marked feature is a loss of the written file. A
/// Pipe whose records are all read has none.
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
fn a_saved_design_patches_an_edited_point() {
    let source = f3d_with_smbh_and_manifest_version(&synthetic_geometry_smbh(), "3-3-0-0");
    let decoded = decode(&source);
    let moved = |ir: &mut CadIr| {
        let at = ir.geometry.points[0].position().get();
        ir.geometry.points[0].set_position(
            FinitePoint3::new(Point3::new(at.x + 1.0, at.y, at.z)).expect("a finite point"),
        );
    };
    let mut read = saved(decoded.ir());
    moved(&mut read);
    let mut direct = decoded.ir().clone();
    moved(&mut direct);

    let (from_saved, report) = write(&read, &decoded);
    assert!(
        matches!(report.write_path(), WritePath::Patched { .. }),
        "{:?}",
        report.losses
    );
    assert_eq!(from_saved, write(&direct, &decoded).0);
    assert_eq!(
        decode(&from_saved).ir().geometry.points,
        read.geometry.points
    );
}

/// The patch of a geometry edit reads the archive once, so an input ceiling
/// that admits one decode of it admits the write.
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
        .plan(EncodeInput {
            limits: within(cadmpeg_core::decode::u64_from_index(source.len())),
            ..EncodeInput::new(&read, Some(decoded.source_fidelity()))
        })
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

/// The only catalog row. `SOURCE` is of this dialect, so a write to it
/// replays its retained archive.
const CATALOG_ROW: &str = "f3d:manifest-3-2-0-0";

/// `SOURCE` stated in a dialect outside the catalog, so a write to the
/// catalog row synthesizes the file.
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

/// The fidelity of `decoded` with a retained archive that does not decode.
fn undecodable(decoded: &DecodeResult) -> SourceFidelity {
    let mut fidelity = decoded.source_fidelity().clone();
    fidelity
        .remove_retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .expect("a retained archive");
    fidelity
        .insert_retained_record(
            crate::ids::file_source_image_id(),
            RetainedSourceRecord::whole("f3d", b"not an archive".to_vec()),
        )
        .expect("one retained archive");
    fidelity
}

/// The value of `d1` in the file `bytes`.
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

/// `decoded`, saved and read back, with `d1` set to 3 mm.
fn with_d1_edited(decoded: &DecodeResult) -> CadIr {
    let id = parameter(decoded.ir(), "d1");
    let mut read = saved(decoded.ir());
    read.edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .expect("editor")
        .set_dimension(&id, millimetres(3.0))
        .expect("edit");
    read
}

fn three_millimetres() -> ParameterValue {
    ParameterValue::Number(FiniteReal::new(3.0).expect("finite"))
}

/// A saved design whose retained archive does not decode is written from its
/// `design` records, and the synthesis cause states the decode failure.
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

/// An edited design written to a catalog row other than its source's dialect
/// is generated from the same `design` records on both routes.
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

/// A saved design written to a catalog row other than its source's dialect
/// is generated as its decode is.
#[test]
fn a_saved_design_synthesizes_as_its_decode_does() {
    let decoded = decode(&f3d_with_smbh_and_manifest_version(
        &synthetic_geometry_with_history_smbh(),
        "3-3-0-0",
    ));
    let synthesized = |ir: &CadIr| {
        let plan = F3dCodec
            .plan(
                EncodeInput::new(ir, Some(decoded.source_fidelity()))
                    .with_target(TargetRequest::Explicit("f3d:manifest-3-2-0-0")),
            )
            .expect("plan");
        assert!(matches!(
            plan.report().write_path(),
            WritePath::Synthesized { .. }
        ));
        let mut bytes = Vec::new();
        let report = plan.write_to(&mut bytes).expect("write");
        (bytes, report.losses, report.notes)
    };
    assert_eq!(synthesized(&saved(decoded.ir())), synthesized(decoded.ir()));
}

/// Whether a document, the first, states the edit of the second.
type Stated = Box<dyn Fn(&CadIr, &CadIr) -> bool>;

/// An edit's name, the decode it edits, the edit, and what it states.
type Arm<'a> = (
    &'a str,
    &'a DecodeResult,
    Box<dyn Fn(&mut CadIr) + 'a>,
    Stated,
);

/// Each edit that the patch writes gives the same file from the decode, from
/// its CADIR JSON, and from the CADIR JSON of the edited decode, and the file
/// reads back with the edit.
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
                // CADIR JSON holds the negative zero as zero.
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
