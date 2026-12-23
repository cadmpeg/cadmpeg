// SPDX-License-Identifier: Apache-2.0

use crate::test_support::coedges_of;
use crate::test_support::decode;
use crate::test_support::decoded_with;
use cadmpeg_test_support::EditableDecodeResult;

use super::card;
use super::curve_entity;
use super::encode_file;
use super::ensure_version_support;
use super::face_loop_order;
use super::face_outer_loop;
use super::generated_global;
use super::generated_minimum_resolution;
use super::generation_timestamp;
use super::hyperbola_point;
use super::isoparametric_flag;
use super::number;
use super::oriented_curve_entity;
use super::orthonormal_pair;
use super::records::TopologyIndex;
use super::surface_entities;
use super::validate_arc_sweep;
use super::CurveSpan;
use super::RevolutionSweep;
use super::WRITER_ENDPOINT_RELATIVE_TOLERANCE;
use super::WRITER_NATIVE_FILE_NAME;
use super::WRITER_SENDER_PRODUCT;
use super::WRITER_UNITS_NAME;
use crate::entities::curve_conversion::ANGULAR_TOLERANCE;
use cadmpeg_core::CodecError;

use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::{CurveId, EdgeId, PointId, VertexId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::topology::Loop;
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::topology::{Edge, PcurveUse, Point, Vertex};
use cadmpeg_ir::CadIr;
use std::f64::consts::TAU;
use std::time::UNIX_EPOCH;

#[test]
fn generated_card_sequence_exhaustion_is_not_implemented() {
    let error = card(b"", b'D', 10_000_000).expect_err("seven-digit sequence field");
    assert!(matches!(error, CodecError::NotImplemented(_)));
}

use crate::loss::IgesLossCode;
use crate::test_support::plan_at;
use crate::test_support::test_cards::fixed_ascii_with_global;
use crate::test_support::test_curves_and_surfaces::point_file_with_global;
use crate::test_support::test_drawing_and_trimming::trimmed_plane_with_inner_loop_file;
use crate::test_support::test_solids_and_structure::parametrically_bounded_plane_file;
use crate::test_support::test_surface_fixtures::trimmed_plane_file;
use crate::writer::Entity;
use crate::IgesVersion;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Coedge, Face};

/// `ir` written, with the losses of the write and the document that reads
/// back with no loss.
fn written_and_read(ir: &CadIr) -> (Vec<LossNote>, CadIr) {
    let (losses, bytes) = written(ir, IgesVersion::V5_3);
    (losses, decoded_with(&bytes, &[]))
}

mod body_placement;

macro_rules! test_ctx {
    ($ctx:ident) => {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let $ctx = cadmpeg_core::decode::DecodeContext::new(
            &arena,
            &cadmpeg_core::decode::DecodePolicy::default(),
            cadmpeg_core::decode::DecodeDepth::Design,
        );
    };
}

/// Synthesizes `ir` in one encode session under the desktop limits.
fn synthesize(ir: &CadIr, version: IgesVersion) -> Result<super::Synthesis, super::Unwritten> {
    crate::test_support::with_desktop_context(|ctx| {
        super::synthesize(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            ir,
            version,
        )
    })
}

/// The file synthesized from `ir` with its losses and native dispositions,
/// under desktop limits.
pub(super) fn synthesis_and_dispositions(
    ir: &CadIr,
    version: IgesVersion,
) -> Result<
    (
        super::Synthesis,
        cadmpeg_ir::codec::write::NativeDispositions,
    ),
    cadmpeg_core::CodecError,
> {
    crate::test_support::with_desktop_context(|ctx| {
        super::target::synthesis_and_dispositions(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            ir,
            version,
        )
    })
}

/// The losses of the plan that writes `ir` at `version`, and the written bytes.
#[track_caller]
pub(super) fn written(ir: &CadIr, version: IgesVersion) -> (Vec<LossNote>, Vec<u8>) {
    let plan = plan_at(version, ir, None).expect("the document is written");
    let losses = plan.report().losses.clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("the file is written");
    (losses, bytes)
}

/// The report and the bytes of the write of `ir` at `version`, without source
/// bytes.
#[track_caller]
pub(super) fn write_at(ir: &CadIr, version: IgesVersion) -> (ExportReport, Vec<u8>) {
    let plan = plan_at(version, ir, None).expect("the document is writable");
    let mut written = Vec::new();
    let report = plan.write_to(&mut written).expect("the file is written");
    (report, written)
}

/// Asserts that `decoded` reports no loss and that its neutral model is valid.
#[track_caller]
pub(super) fn assert_lossless_and_valid(decoded: &DecodeResult) {
    assert!(
        decoded.report().losses.is_empty(),
        "{:#?}",
        decoded.report().losses
    );
    let validation =
        cadmpeg_ir::validate_neutral(decoded.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

/// The coedges of the loops of `face`, in loop order.
#[track_caller]
fn face_coedges<'a>(read: &'a CadIr, face: &Face) -> Vec<&'a Coedge> {
    face.loops
        .stated()
        .flat_map(|loop_id| {
            let loop_ = read
                .geometry
                .loops
                .iter()
                .find(|loop_| loop_.id == *loop_id)
                .expect("the face loop reads back");
            coedges_of(read, loop_)
        })
        .collect()
}

/// The points of `support` at `steps` equal steps of each parameter curve of
/// `coedges`, and the parameters of the two ends of each curve.
#[track_caller]
fn pcurve_samples(
    read: &CadIr,
    support: &SolvedSurfaceGeometry,
    coedges: &[&Coedge],
    steps: u32,
) -> (Vec<Point3>, Vec<[f64; 2]>) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .expect("an evaluation context");
    let mut points = Vec::new();
    let mut ends = Vec::new();
    for pcurve_use in coedges.iter().flat_map(|coedge| &coedge.pcurves) {
        let pcurve = read
            .geometry
            .pcurves
            .iter()
            .find(|pcurve| pcurve.id == pcurve_use.pcurve)
            .expect("the parameter curve reads back");
        let [start, end] = pcurve
            .parameter_range()
            .expect("a bounded parameter curve")
            .get();
        for step in 0..=steps {
            let parameter = (f64::from(step) / f64::from(steps)).mul_add(end - start, start);
            let uv = cadmpeg_ir::eval::decode::pcurve_uv(&ctx, &pcurve.geometry, parameter)
                .expect("a parameter point")
                .get();
            if step == 0 || step == steps {
                ends.push([uv.u, uv.v]);
            }
            points.push(
                cadmpeg_ir::eval::decode::surface_point_solved(&ctx, support, uv.u, uv.v)
                    .expect("a point on the support")
                    .get(),
            );
        }
    }
    (points, ends)
}

/// The position of each point of `ir`, in arena order.
fn positions(ir: &CadIr) -> Vec<[f64; 3]> {
    ir.geometry
        .points
        .iter()
        .map(|point| {
            let position = point.position().get();
            [position.x, position.y, position.z]
        })
        .collect()
}

mod cages;
mod closed_edge_range;
mod covered_uses;
mod design_content;
mod encode;
mod exact_equivalents;
mod extrusion_directrix;
mod native_omissions;
mod native_restatement;
mod open_shell_restatement;
mod ownership;
mod partial;
mod pcurve_orientation;
mod physical_dependence;
mod quarantine;
mod revolved_restatement;
mod roundtrip;

/// Asserts that the IGES 5.3 curve entity of `geometry` over `span` is not
/// implemented.
#[track_caller]
fn assert_curve_refused(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    span: Option<&CurveSpan>,
) {
    assert!(matches!(
        curve_entity(ctx, geometry, span, IgesVersion::V5_3),
        Err(CodecError::NotImplemented(_))
    ));
}

/// Asserts that the IGES 5.3 surface entities of `geometry` are not implemented.
#[track_caller]
fn assert_surface_refused(geometry: &SolvedSurfaceGeometry) {
    assert!(matches!(
        surface_entities(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            geometry,
            0,
            IgesVersion::V5_3
        ),
        Err(CodecError::NotImplemented(_))
    ));
}

fn accepts_procedural_reduction_loss(taxonomy: cadmpeg_ir::report::loss::LossTaxonomy) -> bool {
    taxonomy == cadmpeg_ir::report::loss::LossTaxonomy::ProceduralReduced
        || accepts_non_manifold_write_loss(taxonomy)
}

fn accepts_non_manifold_write_loss(taxonomy: cadmpeg_ir::report::loss::LossTaxonomy) -> bool {
    matches!(
        taxonomy,
        cadmpeg_ir::report::loss::LossTaxonomy::PassthroughRecordOmitted
            | cadmpeg_ir::report::loss::LossTaxonomy::MetadataNotTransferred
            | cadmpeg_ir::report::loss::LossTaxonomy::AttributesNotTransferred
    )
}

#[test]
fn completes_a_mixed_unclassified_plane_boundary_with_computed_parameter_curves() {
    let decoded = decode(trimmed_plane_with_inner_loop_file());
    let mut decoded = EditableDecodeResult::from(decoded);
    let model_only_loop_id = decoded.ir().geometry.faces[0]
        .loops
        .stated()
        .next()
        .expect("a decoded face states a loop")
        .clone();
    {
        let mut ir = decoded.ir_mut();
        for face in &mut ir.geometry.faces {
            let ids = face.loops.stated().cloned().collect::<Vec<_>>();
            face.loops = cadmpeg_ir::topology::FaceLoops::unspecified(ids);
        }
        let coedge_ids = ir
            .geometry
            .loops
            .iter()
            .find(|loop_| loop_.id == model_only_loop_id)
            .expect("the first face loop resolves")
            .coedges()
            .to_vec();
        for coedge_id in coedge_ids {
            ir.geometry
                .coedges
                .iter_mut()
                .find(|coedge| coedge.id == coedge_id)
                .expect("the loop coedge resolves")
                .pcurves
                .clear();
        }
        let used_pcurves = ir
            .geometry
            .coedges
            .iter()
            .flat_map(|coedge| coedge.pcurves.iter())
            .map(|pcurve| pcurve.pcurve.clone())
            .collect::<std::collections::BTreeSet<_>>();
        ir.geometry
            .pcurves
            .retain(|pcurve| used_pcurves.contains(&pcurve.id));
    }

    let plan =
        plan_at(IgesVersion::V5_3, decoded.ir(), None).expect("the representable part is written");
    let losses = &plan.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code.to_string() == "iges/writer.face-omitted"),
        "{losses:#?}"
    );
    let mut written = Vec::new();
    plan.write_to(&mut written).expect("the file is written");
    let read = decode(written);
    let geometry = &read.ir().geometry;
    assert_eq!(geometry.faces.len(), decoded.ir().geometry.faces.len());
    assert!(geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty()));
}

fn line_pcurve(id: &str, direction: [f64; 2]) -> Pcurve {
    Pcurve {
        id: id.try_into().expect("valid identity"),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(
                Point2::new(0.0, 0.0),
                Point2::new(direction[0], direction[1]),
            )
            .expect("valid LinePcurve fixture"),
        ),
        metadata: PcurveMetadata::general(None, None, None),
    }
}

/// A line along u placed by a quarter turn holds u constant, so it is
/// isoparametric as the line u = 0 is.
#[test]
fn a_placed_line_along_a_parameter_is_isoparametric() {
    let basis = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Line(
        cadmpeg_ir::geometry::pcurve::LinePcurve::try_new(
            cadmpeg_ir::math::Point2::new(0.0, 0.0),
            cadmpeg_ir::math::Point2::new(1.0, 0.0),
        )
        .expect("a line"),
    );
    let transform = cadmpeg_ir::transform::Transform2::affine([[0.0, -1.0, 0.0], [1.0, 0.0, 0.0]])
        .expect("a rigid motion");
    let placed = cadmpeg_ir::geometry::pcurve::PcurveGeometry::Transformed(
        cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(Box::new(basis), transform)
            .expect("a placed line"),
    );
    assert!(super::holds_one_parameter_constant(&placed));
}

#[test]
fn type_508_writes_the_stated_isoparametric_flag_else_derives_it() {
    let mut ir = CadIr::empty();
    ir.geometry
        .pcurves
        .push(line_pcurve("test:model:pcurve#constant-u", [0.0, 2.0]));
    ir.geometry
        .pcurves
        .push(line_pcurve("test:model:pcurve#diagonal", [1.0, 1.0]));
    let index = TopologyIndex::new(&ir);
    let uses = |id: &str, isoparametric| PcurveUse {
        pcurve: id.try_into().expect("valid identity"),
        isoparametric,
        parameter_range: None,
    };
    assert_eq!(
        isoparametric_flag(&uses("test:model:pcurve#diagonal", Some(true)), &index),
        1
    );
    assert_eq!(
        isoparametric_flag(&uses("test:model:pcurve#constant-u", Some(false)), &index),
        0
    );
    assert_eq!(
        isoparametric_flag(&uses("test:model:pcurve#constant-u", None), &index),
        1
    );
    assert_eq!(
        isoparametric_flag(&uses("test:model:pcurve#diagonal", None), &index),
        0
    );
}

#[test]
fn generation_timestamp_uses_utc_calendar_fields() {
    assert_eq!(
        generation_timestamp(UNIX_EPOCH, IgesVersion::V5_3).expect("Unix epoch is representable"),
        "19700101.000000"
    );
    assert_eq!(
        generation_timestamp(
            UNIX_EPOCH + std::time::Duration::from_secs(951_827_696),
            IgesVersion::V5_3,
        )
        .expect("leap-day timestamp is representable"),
        "20000229.123456"
    );
}

#[test]
fn generation_timestamp_uses_the_declared_version_width() {
    let instant = UNIX_EPOCH + std::time::Duration::from_secs(951_827_696);
    assert_eq!(
        generation_timestamp(instant, IgesVersion::V4_0)
            .expect("IGES 4.0 timestamp is representable"),
        "000229.123456"
    );
    assert_eq!(
        generation_timestamp(instant, IgesVersion::V5_0)
            .expect("IGES 5.0 timestamp is representable"),
        "000229.123456"
    );
}

/// A finite test value as the formatter's checked input.
fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).expect("a finite test value")
}

#[test]
fn number_preserves_distinct_finite_values() {
    for value in [
        6.123_233_995_736_766e-17,
        5.0e-13,
        9.999_999_999_999_998e-1,
        1.802_581_857_082_682,
        1.802_581_857_082_681_5,
    ] {
        let encoded = number(real(value));
        let decoded = encoded
            .replace('D', "E")
            .parse::<f64>()
            .expect("generated real must parse");
        assert_eq!(decoded.to_bits(), value.to_bits(), "{value}: {encoded}");
    }
}

#[test]
fn generated_resolution_covers_large_coordinate_endpoint_admission() {
    test_ctx!(ctx);
    let point_start = PointId::mint("test:model:point#start").expect("identity grammar");
    let point_end = PointId::mint("test:model:point#end").expect("identity grammar");
    let vertex_start = VertexId::mint("test:model:vertex#start").expect("identity grammar");
    let vertex_end = VertexId::mint("test:model:vertex#end").expect("identity grammar");
    let curve_id = CurveId::mint("test:model:curve#line").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.points.extend([
        Point::new(
            point_start.clone(),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(2_000_000.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
        Point::new(
            point_end.clone(),
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(2_000_001.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
    ]);
    ir.geometry.vertices.extend([
        Vertex {
            id: vertex_start.clone(),
            point: point_start,
            tolerance: None,
        },
        Vertex {
            id: vertex_end.clone(),
            point: point_end,
            tolerance: None,
        },
    ]);
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: curve_id.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(
            cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                Point3::new(2_000_000.0, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .expect("valid LineCurve fixture"),
        )),
        source_object: None,
    });
    ir.geometry.edges.push(Edge {
        id: EdgeId::mint("test:model:edge#line").expect("identity grammar"),
        carrier: cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some([0.0, 1.0]))
            .expect("valid edge carrier"),
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            vertex_start,
            vertex_end,
        )),
        tolerance: None,
    });

    let expected = 2_000_001.0 * WRITER_ENDPOINT_RELATIVE_TOLERANCE;
    assert!(
        (generated_minimum_resolution(&ctx, &TopologyIndex::new(&ir))
            .expect("compute the generated minimum resolution")
            - expected)
            .abs()
            <= f64::EPSILON * 64.0
    );
}

#[test]
fn generated_global_uses_fixed_profile_and_emitted_coordinate_bound() {
    let mut ir = CadIr::empty();
    ir.geometry.points.push(Point::new(
        PointId::mint("test:model:point#global-profile").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(123.0, -4.0, 5.0))
            .expect("a finite position is a point"),
        None,
    ));

    let plan = plan_at(IgesVersion::V5_3, &ir, None)
        .expect("NURBS curve has a supported semantic writer profile");
    let mut written = Vec::new();
    plan.write_to(&mut written)
        .expect("generated IGES bytes are writable");
    let scan = crate::card::scan(&written).expect("generated IGES cards scan");
    let (global, _) =
        crate::test_support::parse_global(&scan).expect("generated Global record parses");
    assert_eq!(global.sender_product(), Some(WRITER_SENDER_PRODUCT));
    assert_eq!(global.native_file_name(), Some(WRITER_NATIVE_FILE_NAME));
    assert_eq!(global.units_name(), Some(WRITER_UNITS_NAME));
    assert_eq!(
        global
            .declared_version()
            .and_then(crate::version::VersionFlag::verified_version),
        Some(IgesVersion::V5_3)
    );
    assert!(
        (global
            .length_context()
            .expect("generated Global resolves a millimetre length factor")
            .minimum_resolution_mm()
            - 0.01)
            .abs()
            <= f64::EPSILON * 64.0
    );

    let global_text = scan
        .section(crate::card::Section::Global)
        .map(|(_, line)| line)
        .flat_map(|line| line.payload.iter().take(72).copied())
        .collect::<Vec<_>>();
    let global_text = String::from_utf8(global_text)
        .expect("generated Global record is ASCII")
        .replace(' ', "");
    assert!(global_text.starts_with(
        "1H,,1H;,7Hcadmpeg,13Hgenerated.igs,7Hcadmpeg,3H0.1,32,38,6,308,17,0H,1.0,2,2HMM,1,1.0,15H"
    ));
    assert!(global_text.contains(",1.2300000000000000D2,"));
    assert!(global_text.contains(",6Hauthor,7Hcadmpeg,11,0,0H,0H;"));
}

#[test]
fn generated_global_matches_the_4_0_and_5_0_field_contracts() {
    for (version, name, timestamp, tail) in [
        (IgesVersion::V4_0, "4.0", "260714.000000", ",6,0;"),
        (IgesVersion::V5_0, "5.0", "260714.000000", ",8,0,0H;"),
    ] {
        let global_bytes = generated_global(
            version,
            timestamp,
            real(0.001),
            real(1000.0),
            &crate::writer::source_global::GlobalRestatement::default(),
            &mut Vec::new(),
        );
        let fixture = fixed_ascii_with_global(&global_bytes);
        let scan = crate::card::scan(&fixture).expect("versioned generated Global cards scan");
        let (global, losses) =
            crate::test_support::parse_global(&scan).expect("versioned Global parses");
        assert_eq!(
            global
                .declared_version()
                .and_then(crate::version::VersionFlag::verified_version),
            Some(version)
        );
        assert_eq!(global.version_name(), name);
        assert!(losses.is_empty(), "{name}: {losses:#?}");

        let global_text = scan
            .section(crate::card::Section::Global)
            .map(|(_, line)| line)
            .flat_map(|line| line.payload.iter().take(72).copied())
            .collect::<Vec<_>>();
        let global_text = String::from_utf8(global_text)
            .expect("Global is ASCII")
            .replace(' ', "");
        assert!(
            global_text.contains(&format!(",{}H{timestamp}", timestamp.len())),
            "{name}: {global_text}"
        );
        assert!(
            global_text.trim_end().ends_with(tail),
            "{name}: {global_text}"
        );
    }
}

#[test]
fn encode_uses_neutral_linear_tolerance_as_global_floor() {
    let mut ir = CadIr::empty();
    ir.tolerances.linear =
        cadmpeg_ir::scalar::PositiveLength::new(2.5).expect("positive finite tolerance");
    ir.geometry.points.push(Point::new(
        PointId::mint("test:model:point#resolution-floor").expect("identity grammar"),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
            .expect("a finite position is a point"),
        None,
    ));

    let plan = plan_at(IgesVersion::V5_3, &ir, None).expect("neutral tolerance floor is writable");
    let mut written = Vec::new();
    let report = plan
        .write_to(&mut written)
        .expect("neutral tolerance floor output is writable");
    let scan = crate::card::scan(&written).expect("neutral tolerance floor output scans");
    let (global, _) =
        crate::test_support::parse_global(&scan).expect("neutral tolerance floor Global parses");

    assert_eq!(
        global
            .length_context()
            .expect("generated Global resolves a millimetre length factor")
            .minimum_resolution_mm(),
        2.5
    );
    assert!(report.losses.is_empty(), "{:#?}", report.losses);
}

#[test]
fn encode_reports_when_source_resolution_is_raised_for_geometry() {
    let global = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,11,0,0H,0H;";
    let decoded = decode(point_file_with_global(global));
    assert_eq!(decoded.ir().tolerances.linear.get(), 0.001);

    let plan = plan_at(IgesVersion::V5_3, decoded.ir(), None)
        .expect("source resolution witness is writable");
    let mut written = Vec::new();
    let report = plan
        .write_to(&mut written)
        .expect("source resolution witness output is writable");
    let scan = crate::card::scan(&written).expect("source resolution output scans");
    let (global, _) =
        crate::test_support::parse_global(&scan).expect("source resolution output Global parses");

    assert_eq!(
        global
            .length_context()
            .expect("generated Global resolves a millimetre length factor")
            .minimum_resolution_mm(),
        0.01
    );
    assert!(report
        .losses
        .iter()
        .any(|loss| { loss.code == IgesLossCode::WriterMinimumResolutionAdjusted.kind() }));
}

#[test]
fn target_profiles_cover_every_emitted_entity_form() {
    let emitted_forms = [
        (100, 0),
        (102, 0),
        (104, 0),
        (104, 2),
        (104, 3),
        (110, 0),
        (120, 0),
        (122, 0),
        (116, 0),
        (123, 0),
        (124, 0),
        (126, 0),
        (128, 0),
        (141, 0),
        (142, 0),
        (143, 0),
        (144, 0),
        (186, 0),
        (190, 1),
        (192, 1),
        (194, 1),
        (196, 1),
        (198, 1),
        (502, 1),
        (504, 1),
        (508, 1),
        (510, 1),
        (514, 1),
    ];
    let entity = |(type_code, form)| Entity {
        type_code,
        form,
        label: "TEST",
        status: super::EntityStatus::Independent,
        parameter_body: Vec::new(),
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    };
    for version in [IgesVersion::V5_1, IgesVersion::V5_2, IgesVersion::V5_3] {
        let entities = emitted_forms
            .iter()
            .copied()
            .map(entity)
            .collect::<Vec<_>>();
        assert!(ensure_version_support(&entities, version).is_ok());
    }

    let open_shell = entity((514, 2));
    for version in [IgesVersion::V5_1, IgesVersion::V5_2] {
        assert!(matches!(
            ensure_version_support(std::slice::from_ref(&open_shell), version),
            Err(CodecError::NotImplemented(_))
        ));
    }
    assert!(ensure_version_support(std::slice::from_ref(&open_shell), IgesVersion::V5_3).is_ok());
    for unsupported in [(514, 3), (999, 0)] {
        assert!(matches!(
            ensure_version_support(&[entity(unsupported)], IgesVersion::V5_3),
            Err(CodecError::NotImplemented(_))
        ));
    }

    for unsupported in [(123, 0), (141, 0), (143, 0), (186, 0), (190, 1), (502, 1)] {
        assert!(matches!(
            ensure_version_support(&[entity(unsupported)], IgesVersion::V4_0),
            Err(CodecError::NotImplemented(_))
        ));
    }
    for supported in [(108, 0), (120, 0), (122, 0), (141, 0), (143, 0)] {
        assert!(ensure_version_support(&[entity(supported)], IgesVersion::V5_0).is_ok());
    }
    assert!(ensure_version_support(&[entity((108, 0))], IgesVersion::V4_0).is_ok());
    assert!(ensure_version_support(&[entity((120, 0))], IgesVersion::V4_0).is_ok());
    assert!(ensure_version_support(&[entity((122, 0))], IgesVersion::V4_0).is_ok());
    assert!(ensure_version_support(&[entity((104, 1))], IgesVersion::V5_0).is_ok());
    for unsupported in [(104, 0), (123, 0), (186, 0), (190, 1)] {
        assert!(matches!(
            ensure_version_support(&[entity(unsupported)], IgesVersion::V5_0),
            Err(CodecError::NotImplemented(_))
        ));
    }
    let single_constituent = Entity {
        type_code: 102,
        form: 0,
        label: "TEST",
        status: super::EntityStatus::Independent,
        parameter_body: b"1,@R0@;".to_vec(),
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    };
    assert!(matches!(
        ensure_version_support(std::slice::from_ref(&single_constituent), IgesVersion::V4_0),
        Err(CodecError::NotImplemented(_))
    ));
    assert!(
        ensure_version_support(std::slice::from_ref(&single_constituent), IgesVersion::V5_0)
            .is_ok()
    );
}

#[test]
fn generated_boundary_records_use_the_declared_dependent_status() {
    let regenerate = |bytes| {
        let decoded = decode(bytes);
        let (_, written) = write_at(decoded.ir(), IgesVersion::V5_3);
        decode(written)
    };
    let status = |ir: &CadIr, entity_type: i64| {
        ir.native
            .namespace_any("iges")
            .expect("generated document has the IGES namespace")
            .arenas()["entities"]
            .iter()
            .find(|entity| entity.field("entity_type") == Some(entity_type.into()))
            .map(|entity| {
                (
                    entity.field("subordinate_status"),
                    entity.field("use_flag"),
                    entity.field("hierarchy_status"),
                )
            })
            .expect("generated entity status exists")
    };

    assert_eq!(
        status(regenerate(parametrically_bounded_plane_file()).ir(), 141),
        (Some(1.into()), Some(0.into()), Some(0.into()))
    );
    assert_eq!(
        status(regenerate(trimmed_plane_file()).ir(), 142),
        (Some(1.into()), Some(0.into()), Some(0.into()))
    );
    assert_eq!(
        status(regenerate(parametrically_bounded_plane_file()).ir(), 126),
        (Some(1.into()), Some(5.into()), Some(0.into()))
    );
}

#[test]
fn analytic_surface_family_uses_pointer_defined_iges_carriers() {
    let cases = [
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("valid PlaneSurface fixture"),
            )),
            190,
        ),
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("valid CylinderSurface fixture"),
            )),
            192,
        ),
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                    1.0,
                    std::f64::consts::FRAC_PI_6,
                )
                .expect("valid ConeSurface fixture"),
            )),
            194,
        ),
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    1.0,
                )
                .expect("valid SphereSurface fixture"),
            )),
            196,
        ),
        (
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    2.0,
                    1.0,
                )
                .expect("valid TorusSurface fixture"),
            )),
            198,
        ),
    ];
    for (geometry, expected_type) in cases {
        let entities = surface_entities(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            geometry.solved().expect("solved carrier"),
            0,
            IgesVersion::V5_3,
        )
        .expect("analytic surface has a carrier");
        let surface = entities
            .last()
            .expect("analytic surface emits a surface entity");
        assert_eq!(surface.type_code, expected_type);
        assert_eq!(surface.form, 1);
    }
}

#[test]
fn cone_semi_angle_outside_iges_interval_is_not_implemented() {
    let cone = cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
        -0.5,
    )
    .expect("the IR admits a finite signed cone angle");
    assert_surface_refused(&SolvedSurfaceGeometry::Cone(cone));
}

#[test]
fn negative_sphere_radius_is_not_implemented() {
    let sphere = cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        -1.0,
    )
    .expect("the IR admits a negative nonzero sphere radius");
    assert_surface_refused(&SolvedSurfaceGeometry::Sphere(sphere));
}

#[test]
fn torus_radii_outside_iges_interval_are_not_implemented() {
    for minor_radius in [-1.0, 3.0] {
        let torus = cadmpeg_ir::geometry::analytic::TorusSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            minor_radius,
        )
        .expect("the IR admits any finite nonzero tube radius");
        assert_surface_refused(&SolvedSurfaceGeometry::Torus(torus));
    }
}

#[test]
fn reversed_hyperbola_uses_an_equivalent_reflected_conic_frame() {
    test_ctx!(ctx);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
        cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
            Point3::new(1.0, 2.0, 3.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
            3.0,
        )
        .expect("valid HyperbolaCurve fixture"),
    ));
    let range = [0.2, 1.1];
    let span = CurveSpan {
        range: cadmpeg_ir::units::FiniteVector::new(range).expect("finite test range"),
        start: cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            range[0],
        )
        .expect("start evaluates")
        .get(),
        end: cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &geometry,
            range[1],
        )
        .expect("end evaluates")
        .get(),
    };
    let entity = oriented_curve_entity(&ctx, &geometry, &span, Sense::Reversed, IgesVersion::V5_3)
        .expect("a bounded hyperbola can be reversed exactly");
    assert_eq!((entity.type_code, entity.form), (104, 2));
    assert_eq!(
        entity
            .transform
            .expect("hyperbola has a placement")
            .rows
            .map(|row| row.map(FiniteReal::get)),
        [
            [1.0, 0.0, 0.0, 1.0],
            [0.0, -1.0, 0.0, 2.0],
            [0.0, 0.0, -1.0, 3.0]
        ]
    );
    let start =
        hyperbola_point(real(2.0), real(3.0), -range[1]).expect("reflected start evaluates");
    let end = hyperbola_point(real(2.0), real(3.0), -range[0]).expect("reflected end evaluates");
    assert_eq!(
        String::from_utf8(entity.parameter_text()).expect("parameters are ASCII"),
        format!(
            "104,{},0,{},0,0,-1,0,{},{},{},{};",
            number(real(1.0 / 4.0)),
            number(real(-1.0 / 9.0)),
            number(start[0]),
            number(start[1]),
            number(end[0]),
            number(end[1])
        )
    );
}

#[test]
fn orthonormal_pair_repairs_skew_within_the_frame_tolerance() {
    let frame = cadmpeg_ir::units::OrthonormalFrame3::new(
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 5.0e-10),
    )
    .expect("a skew within the frame tolerance is admitted");
    let (axis, reference) = orthonormal_pair(&frame);
    assert_eq!(axis, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(reference, Vector3::new(1.0, 0.0, 0.0));
}

#[test]
fn orthonormal_pair_normalizes_an_admitted_axis_off_unit_length() {
    // The frame admits an axis within 1e-9 of unit length; a Type 124 matrix
    // is read at 17 significant digits.
    let frame = cadmpeg_ir::units::OrthonormalFrame3::new(
        Vector3::new(0.0, 0.0, 1.0 + 5.0e-10),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("a length within the unit tolerance is admitted");
    let (axis, reference) = orthonormal_pair(&frame);
    assert_eq!(axis, Vector3::new(0.0, 0.0, 1.0));
    assert_eq!(reference, Vector3::new(1.0, 0.0, 0.0));
}

#[test]
fn generated_reals_round_trip_without_writer_quantization() {
    for value in [
        -std::f64::consts::PI,
        1.0,
        f64::MAX,
        1.234_567_890_123_456_7e50,
        f64::MIN_POSITIVE,
        f64::from_bits(1),
        1.0e-20,
        5.0e-13,
    ] {
        let encoded = number(real(value));
        assert!(encoded.contains('D'), "{value}: {encoded}");
        let decoded = encoded
            .replace('D', "E")
            .parse::<f64>()
            .expect("generated real must parse");
        assert_eq!(decoded.to_bits(), value.to_bits(), "{value}: {encoded}");
    }
    assert_eq!(number(real(0.0)), "0");
    assert_eq!(number(real(-0.0)), "0");
}

#[test]
fn generated_parameter_cards_preserve_field_boundaries() {
    let token = number(real(f64::MAX));
    let parameters = format!("128,{token},{token},{token},{token};");
    let fragments = crate::parameter::layout_parameter_cards(parameters.as_bytes())
        .expect("ordinary generated real tokens fit one card");
    assert!(fragments.len() > 1);
    assert!(fragments.iter().all(|fragment| fragment.len() <= 64));
    let compact = fragments
        .concat()
        .into_iter()
        .filter(|byte| *byte != b' ')
        .collect::<Vec<_>>();
    assert_eq!(compact, parameters.as_bytes());
}

#[test]
fn generated_parameter_field_wider_than_a_card_is_refused() {
    let parameters = format!("{};", "1".repeat(65));
    let error = crate::parameter::layout_parameter_cards(parameters.as_bytes())
        .expect_err("a field wider than the data area must fail");
    assert!(error.to_string().contains("field exceeds one card"));
}

#[test]
fn generated_parameter_layout_uses_its_own_input_allowance() {
    // Just over the 16 MiB retained allowance of a context with no input bytes.
    let payload_len = 16 * 1024 * 1024 + 1;
    let mut parameter_body = format!("{payload_len}H").into_bytes();
    parameter_body.extend(std::iter::repeat_n(b'A', payload_len));
    parameter_body.push(b';');
    let entity = super::Entity {
        type_code: 110,
        form: 0,
        label: "TEST",
        status: super::EntityStatus::Independent,
        parameter_body,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    };
    assert!(encode_file(
        &[entity],
        &std::collections::BTreeMap::new(),
        IgesVersion::V5_3,
        0.001,
        &crate::writer::source_global::GlobalRestatement::default(),
        &mut Vec::new(),
    )
    .is_ok());
}

#[test]
fn generated_full_circle_has_lexically_identical_endpoints() {
    test_ctx!(ctx);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    let entity = curve_entity(
        &ctx,
        geometry.solved().expect("solved carrier"),
        None,
        IgesVersion::V5_3,
    )
    .expect("full circle is writable");
    let parameters = String::from_utf8(entity.parameter_text()).expect("parameters are ASCII");
    let values = parameters
        .trim_end_matches(';')
        .split(',')
        .collect::<Vec<_>>();
    assert_eq!(&values[4..=5], &values[6..=7]);
}

#[test]
fn generated_circle_refuses_a_zero_length_edge_span() {
    test_ctx!(ctx);
    let geometry = CurveGeometry::Solved(SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            2.0,
        )
        .expect("valid CircleCurve fixture"),
    ));
    let span = CurveSpan {
        range: cadmpeg_ir::units::FiniteVector::new([0.5, 0.5]).expect("finite test range"),
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(0.0, 0.0, 0.0),
    };
    let Err(error) = curve_entity(
        &ctx,
        geometry.solved().expect("solved carrier"),
        Some(&span),
        IgesVersion::V5_3,
    ) else {
        panic!("zero-length span must not become a full revolution");
    };
    assert!(error.to_string().contains("non-zero ordered span"));
}

#[test]
fn generated_conic_sweep_uses_the_shared_angular_tolerance() {
    assert!(validate_arc_sweep([0.0, TAU + ANGULAR_TOLERANCE]).is_ok());
    assert!(validate_arc_sweep([0.0, TAU + ANGULAR_TOLERANCE * 1.01]).is_err());
}

#[test]
fn revolution_sweep_within_the_angular_tolerance_states_a_full_turn() {
    let start = 0.25_f64;
    let increasing = |terminate: f64| {
        IncreasingParameterInterval::new([start, terminate]).expect("increasing angular interval")
    };
    let inside = RevolutionSweep::classify(increasing(start + TAU + ANGULAR_TOLERANCE / 2.0))
        .expect("a sweep within the angular tolerance of a full turn is a full turn");
    assert!(matches!(inside, RevolutionSweep::Full));
    assert_eq!(inside.terminate_angle(start), start + TAU);

    let partial = RevolutionSweep::classify(increasing(start + TAU / 4.0)).expect("partial sweep");
    assert!(matches!(partial, RevolutionSweep::Partial(_)));
    assert_eq!(partial.terminate_angle(start), start + TAU / 4.0);

    let Err(error) = RevolutionSweep::classify(increasing(start + TAU + 2.0 * ANGULAR_TOLERANCE))
    else {
        panic!("a sweep beyond the angular tolerance of a full turn must be refused");
    };
    assert!(matches!(error, CodecError::InvalidInput(_)));
    let text = error.to_string();
    assert!(text.contains("angular_interval"));
    assert!(text.contains("outside (0, ") && text.contains(" + ") && text.ends_with(']'));
}

#[test]
fn revolution_sweep_that_overflows_between_finite_endpoints_is_refused() {
    let interval = IncreasingParameterInterval::new([-f64::MAX, f64::MAX])
        .expect("finite strictly increasing endpoints");
    let Err(error) = RevolutionSweep::classify(interval) else {
        panic!("a sweep that overflows must be refused");
    };
    assert!(matches!(error, CodecError::InvalidInput(_)));
    let text = error.to_string();
    assert!(text.contains("angular_interval"));
    assert!(text.contains("sweep overflows"));
    assert!(!text.contains("not finite"));
}

#[test]
fn face_loop_order_places_the_explicit_outer_loop_first() {
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId, SurfaceId};
    use cadmpeg_ir::topology::Face;

    let face_id = FaceId::mint("test:model:face#face").expect("valid identity");
    let inner_id = LoopId::mint("test:model:loop#inner").expect("valid identity");
    let outer_id = LoopId::mint("test:model:loop#outer").expect("valid identity");
    let face = Face {
        id: face_id.clone(),
        shell: ShellId::mint("test:model:shell#shell").expect("valid identity"),
        surface: SurfaceId::mint("test:model:surface#surface").expect("valid identity"),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::classified(
            outer_id.clone(),
            vec![inner_id.clone()],
        ),
        name: None,
        color: None,
        tolerance: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry.loops = vec![
        Loop {
            id: inner_id,
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![cadmpeg_ir::ids::CoedgeId::mint("test:model:coedge#dummy")
                        .expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        },
        Loop {
            id: outer_id.clone(),
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![cadmpeg_ir::ids::CoedgeId::mint("test:model:coedge#dummy")
                        .expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        },
    ];

    let ordered =
        face_loop_order(&TopologyIndex::new(&ir), &face).expect("both face loops resolve");
    assert_eq!(ordered[0].id, outer_id);
}

#[test]
fn face_loop_order_does_not_promote_an_unclassified_loop() {
    use cadmpeg_ir::ids::{FaceId, LoopId, ShellId, SurfaceId};
    use cadmpeg_ir::topology::Face;

    let face_id = FaceId::mint("test:model:face#face").expect("valid identity");
    let inner_id = LoopId::mint("test:model:loop#inner").expect("valid identity");
    let unclassified_id = LoopId::mint("test:model:loop#unclassified").expect("valid identity");
    let face = Face {
        id: face_id.clone(),
        shell: ShellId::mint("test:model:shell#shell").expect("valid identity"),
        surface: SurfaceId::mint("test:model:surface#surface").expect("valid identity"),
        sense: Sense::Forward,
        loops: cadmpeg_ir::topology::FaceLoops::unspecified(vec![
            unclassified_id.clone(),
            inner_id.clone(),
        ]),
        name: None,
        color: None,
        tolerance: None,
    };
    let mut ir = CadIr::empty();
    ir.geometry.loops = vec![
        Loop {
            id: inner_id,
            face: face_id.clone(),
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![cadmpeg_ir::ids::CoedgeId::mint("test:model:coedge#dummy")
                        .expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        },
        Loop {
            id: unclassified_id.clone(),
            face: face_id,
            boundary: cadmpeg_ir::topology::LoopBoundary::Ring(
                cadmpeg_ir::topology::LoopRing::new(
                    vec![cadmpeg_ir::ids::CoedgeId::mint("test:model:coedge#dummy")
                        .expect("identity grammar")],
                    Vec::new(),
                )
                .expect("valid loop ring"),
            ),
        },
    ];

    let ordered =
        face_loop_order(&TopologyIndex::new(&ir), &face).expect("both face loops resolve");
    assert_eq!(ordered[0].id, unclassified_id);
    assert!(face_outer_loop(&face, &ordered).is_none());
}

#[test]
fn conic_coefficients_preserve_extreme_finite_radii() {
    for radius in [1e-308, 1e-200, 1.0, 1e200, 1e308] {
        let [a, c, f] = super::conic_coefficients(radius, radius)
            .expect("scaled circle coefficients remain representable")
            .map(FiniteReal::get);
        assert!(a.is_finite() && a > 0.0 && c == a && f.is_finite() && f < 0.0);
        let recovered = (-f).sqrt() / a.sqrt();
        assert!((recovered / radius - 1.0).abs() <= 16.0 * f64::EPSILON);
    }
    assert_eq!(
        super::conic_coefficients(2.0, 1.0)
            .expect("ordinary ellipse coefficients remain representable")
            .map(FiniteReal::get),
        [0.25, 1.0, -1.0]
    );
    assert!(super::conic_coefficients(1e-200, 1e200).is_err());
}

#[test]
fn unrepresentable_conic_coefficients_are_not_implemented() {
    test_ctx!(ctx);
    let ellipse = cadmpeg_ir::geometry::analytic::EllipseCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1e200,
        1e-200,
    )
    .expect("the IR admits finite ordered positive ellipse radii");
    assert_curve_refused(&ctx, &SolvedCurveGeometry::Ellipse(ellipse), None);
}

#[test]
fn negative_nurbs_weights_are_not_implemented() {
    test_ctx!(ctx);
    let curve = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
        Some(vec![1.0, -1.0]),
        false,
    )
    .expect("the IR admits finite nonzero signed NURBS weights");
    assert_curve_refused(
        &ctx,
        &SolvedCurveGeometry::Nurbs(curve),
        Some(&CurveSpan {
            range: cadmpeg_ir::units::FiniteVector::new([0.0, 1.0]).expect("finite test range"),
            start: Point3::new(0.0, 0.0, 0.0),
            end: Point3::new(1.0, 0.0, 0.0),
        }),
    );

    let axis =
        || cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
    let surface = cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
        axis(),
        axis(),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            Some(vec![vec![1.0, 1.0], vec![1.0, -1.0]]),
        ),
        false,
    )
    .expect("the IR admits finite nonzero signed NURBS weights");
    assert_surface_refused(&SolvedSurfaceGeometry::Nurbs(surface));
}

#[test]
fn empty_nurbs_surface_domain_is_not_implemented() {
    let axis =
        || cadmpeg_ir::geometry::nurbs::NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 0.0, 0.0], false);
    let surface = cadmpeg_ir::geometry::nurbs::NurbsSurface::from_lanes(
        axis(),
        axis(),
        cadmpeg_ir::geometry::nurbs::NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .expect("the IR admits a nondecreasing knot vector with an empty active domain");
    assert_surface_refused(&SolvedSurfaceGeometry::Nurbs(surface));
}

#[test]
fn numerical_ranges_hyperbola_endpoint_scales_finite_products() {
    let expected = (720.0 + 1e-10_f64.ln()).exp() * 0.5;
    for parameter in [-720.0_f64, 720.0] {
        let point = hyperbola_point(real(1e-10), real(1e-10), parameter)
            .expect("a hyperbola endpoint at parameter magnitude 720 stays finite")
            .map(FiniteReal::get);
        assert!((point[0] / expected - 1.).abs() < 1024.0 * f64::EPSILON);
        assert_eq!(point[1], point[0] * parameter.signum());
    }
    assert!(hyperbola_point(real(1.), real(1.), 2000.).is_err());
}

#[test]
fn hyperbola_endpoint_overflow_is_not_implemented() {
    test_ctx!(ctx);
    let hyperbola = cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
    )
    .expect("the IR admits finite positive hyperbola radii");
    let span = CurveSpan {
        range: cadmpeg_ir::units::FiniteVector::new([0.0, 2000.0]).expect("finite test range"),
        start: Point3::new(1.0, 0.0, 0.0),
        end: Point3::new(1.0, 0.0, 0.0),
    };
    assert_curve_refused(
        &ctx,
        &SolvedCurveGeometry::Hyperbola(hyperbola),
        Some(&span),
    );
}

#[test]
fn parabola_endpoint_overflow_is_not_implemented() {
    test_ctx!(ctx);
    let parabola = cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        f64::MAX,
    )
    .expect("the IR admits a finite positive focal distance");
    let span = CurveSpan {
        range: cadmpeg_ir::units::FiniteVector::new([0.0, 2.0]).expect("finite test range"),
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(0.0, 0.0, 0.0),
    };
    assert_curve_refused(&ctx, &SolvedCurveGeometry::Parabola(parabola), Some(&span));
}

#[test]
fn zero_conic_parameter_span_is_not_implemented() {
    test_ctx!(ctx);
    let parabola = cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
    )
    .expect("valid parabola");
    let hyperbola = cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        1.0,
    )
    .expect("valid hyperbola");
    let span = CurveSpan {
        range: cadmpeg_ir::units::FiniteVector::new([1.0, 1.0]).expect("finite test range"),
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(0.0, 0.0, 0.0),
    };
    for geometry in [
        SolvedCurveGeometry::Parabola(parabola),
        SolvedCurveGeometry::Hyperbola(hyperbola),
    ] {
        assert_curve_refused(&ctx, &geometry, Some(&span));
    }
}

#[test]
fn decreasing_polyline_parameters_are_not_implemented() {
    use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples, PolylineVertex};
    test_ctx!(ctx);

    let vertices = vec![
        PolylineVertex {
            parameter: 1.0,
            point: Point3::new(0.0, 0.0, 0.0),
        },
        PolylineVertex {
            parameter: 0.0,
            point: Point3::new(1.0, 0.0, 0.0),
        },
    ]
    .try_into()
    .expect("nonempty polyline samples");
    let polyline = PolylineCurve::new(PolylineSamples::Parameterized { vertices }, 0.0)
        .expect("the IR admits finite strictly decreasing polyline parameters");
    assert_curve_refused(
        &ctx,
        &SolvedCurveGeometry::Polyline(polyline),
        Some(&CurveSpan {
            range: cadmpeg_ir::units::FiniteVector::new([0.0, 1.0]).expect("finite test range"),
            start: Point3::new(0.0, 0.0, 0.0),
            end: Point3::new(1.0, 0.0, 0.0),
        }),
    );
}

/// The Type 104 parabola coefficient `-4f` of a finite focal distance
/// between a quarter and a half of the largest finite `f64` is not finite,
/// while the endpoints `(-2ft, ft^2)` are. It is refused, where it was
/// written as `-inf`, which is no IGES real.
#[test]
fn parabola_coefficient_that_overflows_is_not_implemented() {
    test_ctx!(ctx);
    let parabola = cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0e307,
    )
    .expect("the IR admits a finite positive focal distance");
    let span = CurveSpan {
        range: cadmpeg_ir::units::FiniteVector::new([0.0, 1.0e-160]).expect("finite test range"),
        start: Point3::new(0.0, 0.0, 0.0),
        end: Point3::new(0.0, 0.0, 0.0),
    };
    let written = curve_entity(
        &ctx,
        &SolvedCurveGeometry::Parabola(parabola),
        Some(&span),
        IgesVersion::V5_3,
    );
    let Err(CodecError::NotImplemented(message)) = written else {
        panic!(
            "{:?}",
            written.map(|entity| String::from_utf8_lossy(&entity.parameter_body).into_owned())
        );
    };
    assert!(message.contains("parabola"), "{message}");
}
