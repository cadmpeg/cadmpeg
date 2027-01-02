// SPDX-License-Identifier: Apache-2.0
//! Codec-wide decode and inspection of code-built transmit files.

use std::collections::BTreeMap;
use std::io::Cursor;

use cadmpeg_core::decode::{u64_from_index, InspectOptions};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeError, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::ExportReport;

use crate::dialect::registry_ids::{XT_TRANSMIT_BINARY, XT_TRANSMIT_TEXT};
use crate::loss::XtLossCode;
use crate::test_support::{
    assembly_file, cube_file, cube_stream, text_file, transmit_file, wire_file,
};
use crate::XtCodec;
use cadmpeg_parasolid::test_support::transmit::{
    circle_wire_stream, finish_transmit_stream, general_acorn_and_wire_stream, ShellVertexCase,
    WireCircle, TRANSFERABLE_WIRE_TEXT,
};

fn decode(bytes: &[u8]) -> Result<DecodeResult, DecodeFailure> {
    XtCodec.decode(&mut Cursor::new(bytes), &DecodeOptions::default())
}

fn write(ir: &CadIr) -> Result<(Vec<u8>, ExportReport), EncodeError> {
    let plan = XtCodec.plan(
        EncodeInput::new(ir, None)
            .with_target(TargetRequest::Explicit(XT_TRANSMIT_BINARY.as_str())),
    )?;
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("the transmit file writes");
    Ok((bytes, report))
}

fn read(bytes: &[u8]) -> DecodeResult {
    decode(bytes).expect("the written transmit file decodes")
}

#[test]
fn a_binary_cube_file_decodes_to_one_closed_body() {
    let decoded = decode(&cube_file()).unwrap();
    let model = &decoded.ir().geometry;
    assert_eq!(model.bodies.len(), 1);
    assert_eq!(model.faces.len(), 6);
    assert_eq!(model.edges.len(), 12);
    assert_eq!(model.vertices.len(), 8);
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(source.format(), "xt");
    assert_eq!(source.dialect().unwrap().dialect(), &XT_TRANSMIT_BINARY);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::GeometryFramedWithoutCarriers.kind()));
}

#[test]
fn the_entity_limit_counts_the_geometry_of_a_transmit_file() {
    let decoded = decode(&cube_file()).unwrap();
    let mut options = DecodeOptions::default();
    options.policy.limits.max_entities = u64_from_index(decoded.ir().geometry.entity_count() - 1);
    assert!(matches!(
        XtCodec.decode(&mut Cursor::new(cube_file()), &options),
        Err(DecodeFailure::Codec(CodecError::ResourceLimit(_)))
    ));
}

#[test]
fn a_cr_lf_preamble_decodes_the_same_model() {
    let lf = decode(&cube_file()).unwrap();
    let crlf = decode(&transmit_file("binary", "\r\n", &cube_stream())).unwrap();
    assert_eq!(crlf.ir().geometry.faces.len(), lf.ir().geometry.faces.len());
    assert_eq!(crlf.ir().geometry.edges.len(), lf.ir().geometry.edges.len());
}

#[test]
fn a_noncanonical_preamble_line_is_charged_and_the_model_decodes() {
    let file = cube_file();
    let entry = b"GUISE=transmit;";
    let at = file
        .windows(entry.len())
        .position(|window| window == entry)
        .expect("the fixture preamble states GUISE");
    let mut edited = file[..at].to_vec();
    edited.extend_from_slice(b"GUISE transmit");
    edited.extend_from_slice(&file[at + entry.len()..]);
    let decoded = decode(&edited).expect("the edited file decodes");
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    let charged: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::HeaderMetadataNoncanonical.kind())
        .collect();
    assert_eq!(charged.len(), 1);
    assert!(charged[0]
        .message
        .starts_with(&format!("preamble line at byte {at} ")));
}

#[test]
fn an_undeclared_form_with_a_binary_stream_decodes_and_charges_the_assumption() {
    let decoded = decode(&transmit_file("other", "\n", &cube_stream())).unwrap();
    assert_eq!(decoded.ir().geometry.faces.len(), 6);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == XtLossCode::HeaderFormatUndeclared.kind()));
}

#[test]
fn a_stream_without_a_transmit_header_charges_its_unframed_nodes() {
    let mut stream = cube_stream();
    stream[..2].copy_from_slice(b"QS");
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == XtLossCode::TopologyNotTransferred.kind()
            && loss.message.contains("no transmit header")
    }));
}

#[test]
fn a_text_file_decodes_to_the_model_of_its_binary_encoding() {
    let text = decode(&text_file()).unwrap();
    let binary = decode(&wire_file()).unwrap();
    let source = text.ir().source.as_ref().unwrap();
    assert_eq!(source.dialect().unwrap().dialect(), &XT_TRANSMIT_TEXT);
    assert_eq!(text.ir().geometry.edges.len(), 1);
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&text.ir().geometry).unwrap(),
        cadmpeg_core::serde_erase::json::to_value(&binary.ir().geometry).unwrap()
    );
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&text.ir().model).unwrap(),
        cadmpeg_core::serde_erase::json::to_value(&binary.ir().model).unwrap()
    );
    assert!(text.report().losses.iter().all(|loss| {
        loss.code != XtLossCode::SourceTextStreamStopped.kind()
            && loss.code != XtLossCode::KernelTextReadingAssumed.kind()
    }));
}

#[test]
fn a_text_file_that_stops_before_its_terminator_charges_the_stop() {
    for (next_node, points) in [("29 12", 1), ("29 255", 0)] {
        let mut text = TRANSFERABLE_WIRE_TEXT.to_owned();
        text.truncate(text.find(next_node).unwrap());
        let decoded = decode(&transmit_file("text", "\n", text.as_bytes())).unwrap();
        assert_eq!(decoded.ir().geometry.points.len(), points);
        let charged = |code: XtLossCode| {
            decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == code.kind())
        };
        assert!(charged(XtLossCode::SourceTextStreamStopped));
        assert!(!charged(XtLossCode::GeometryFramedWithoutCarriers));
    }
}

#[test]
fn a_text_file_on_an_unestablished_base_charges_the_base() {
    let text = TRANSFERABLE_WIRE_TEXT.replacen("SCH_999_999_13006", "SCH_999_999_19008", 1);
    let decoded = decode(&transmit_file("text", "\n", text.as_bytes())).unwrap();
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == XtLossCode::KernelSchemaBaseUnestablished.kind()));
}

fn bare_header() -> Vec<u8> {
    let token = b"SCH_1_13006";
    let mut stream = b"B".to_vec();
    stream.extend_from_slice(&0_u32.to_le_bytes());
    stream.extend_from_slice(&u32::try_from(token.len()).unwrap().to_le_bytes());
    stream.extend_from_slice(token);
    stream.extend_from_slice(&0_u32.to_le_bytes());
    stream
}

#[test]
fn a_bare_binary_file_inspects_with_the_layers_and_schema_that_it_decodes_with() {
    let mut stream = bare_header();
    stream.extend_from_slice(&1_u16.to_le_bytes());
    stream.extend_from_slice(&1_i16.to_le_bytes());
    for format in ["binary", "other"] {
        let file = transmit_file(format, "\n", &stream);
        let summary = XtCodec
            .inspect(&mut Cursor::new(&file), &InspectOptions::default())
            .unwrap();
        let decoded = decode(&file).unwrap();
        let source = decoded.ir().source.as_ref().unwrap();
        assert_eq!(summary.dialects(), source.dialects());
        assert_eq!(
            summary.dialects().unwrap().primary().dialect(),
            &XT_TRANSMIT_BINARY
        );
        let entry = summary
            .entries
            .iter()
            .find(|entry| entry.name == "stream")
            .unwrap();
        assert_eq!(
            entry.attributes.get("parasolid_schema").map(String::as_str),
            Some("SCH_1_13006")
        );
    }
}

#[test]
fn a_binary_file_with_an_unframed_bare_stream_charges_the_conversion_at_its_node() {
    let mut stream = bare_header();
    let node = stream.len();
    stream.extend_from_slice(&29_u16.to_le_bytes());
    stream.extend_from_slice(&3_i16.to_le_bytes());
    let file = transmit_file("binary", "\n", &stream);
    let stream_start = file.len() - stream.len();
    let decoded = decode(&file).unwrap();
    assert!(decoded.ir().geometry.faces.is_empty());
    let losses = &decoded.report().losses;
    let unframed: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::SourceBareStreamUnframed.kind())
        .collect();
    assert_eq!(unframed.len(), 1);
    assert!(unframed[0]
        .message
        .contains(&format!("at file byte {}:", stream_start + node)));
    assert!(losses.iter().all(|loss| {
        loss.code != XtLossCode::TopologyNotTransferred.kind()
            && loss.code != XtLossCode::GeometryFramedWithoutCarriers.kind()
    }));
}

#[test]
fn a_text_file_inspects_as_the_text_dialect_with_its_schema() {
    let summary = XtCodec
        .inspect(&mut Cursor::new(text_file()), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.format(), "xt");
    assert_eq!(
        summary.dialects().unwrap().primary().dialect(),
        &XT_TRANSMIT_TEXT
    );
    let stream = summary
        .entries
        .iter()
        .find(|entry| entry.name == "stream")
        .unwrap();
    assert_eq!(
        stream
            .attributes
            .get("parasolid_schema")
            .map(String::as_str),
        Some("SCH_999_999_13006")
    );
}

#[test]
fn a_file_without_the_banner_is_another_format() {
    assert!(matches!(
        decode(b"PS\0\0"),
        Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
    ));
}

#[test]
fn an_assembly_places_its_body_once_per_instance() {
    let decoded = decode(&assembly_file()).unwrap();
    let model = &decoded.ir().model;
    let definitions: BTreeMap<&str, Vec<&str>> = model
        .product_definitions
        .iter()
        .map(|row| {
            (
                row.id.as_str(),
                row.bodies
                    .iter()
                    .map(cadmpeg_ir::ids::BodyId::as_str)
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        definitions,
        BTreeMap::from([
            ("xt:s0:part#20", vec![]),
            ("xt:s0:part#2", vec!["xt:s0:body#2"]),
            ("xt:s0:part#root", vec![])
        ])
    );
    let occurrences: BTreeMap<&str, [[f64; 4]; 3]> = model
        .occurrences
        .iter()
        .map(|row| (row.id.as_str(), row.transform.unwrap().affine_rows()))
        .collect();
    assert_eq!(
        occurrences,
        BTreeMap::from([
            (
                "xt:s0:root#20",
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0]
                ]
            ),
            (
                "xt:s0:instance#21",
                [
                    [0.0, -1.0, 0.0, 500.0],
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, -250.0]
                ]
            ),
            (
                "xt:s0:instance#23",
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 1.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0]
                ]
            ),
        ])
    );
    let losses = &decoded.report().losses;
    assert!(losses.iter().all(|loss| {
        loss.code != XtLossCode::AssemblyInstanceUnplaced.kind()
            && !(loss.code == XtLossCode::GeometryFamilyNotTransferred.kind()
                && (loss.message.contains("ASSEMBLY") || loss.message.contains("INSTANCE")))
    }));
    let report = cadmpeg_check::validate::validate_neutral(decoded.ir()).unwrap();
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.check == cadmpeg_ir::report::check::Check::NativeLinks));
}

fn wire_ends(model: &cadmpeg_ir::brep::Topology) -> [[f64; 3]; 2] {
    let [edge] = model.edges.as_slice() else {
        panic!("{} edges", model.edges.len());
    };
    assert!(edge.curve().is_some());
    let position = |id: Option<&cadmpeg_ir::ids::VertexId>| {
        let vertex = model.vertices.iter().find(|row| Some(&row.id) == id);
        let point = &vertex.unwrap().point;
        let point = model.points.iter().find(|row| row.id == *point);
        let point = point.unwrap().position().get();
        [point.x, point.y, point.z]
    };
    [position(edge.start()), position(edge.end())]
}

fn circle_wire(circle: WireCircle) -> DecodeResult {
    let stream = finish_transmit_stream(circle_wire_stream(circle));
    decode(&transmit_file("binary", "\n", &stream)).unwrap()
}

#[test]
fn a_wire_arc_runs_along_its_curve_under_each_stored_sense() {
    let [at_opening, at_fin] = [[10.0, 0.0, 0.0], [0.0, 10.0, 0.0]];
    for (curve, fin, expected) in [
        (b'+', b'+', [at_opening, at_fin]),
        (b'-', b'+', [at_fin, at_opening]),
        (b'+', b'-', [at_fin, at_opening]),
        (b'-', b'-', [at_opening, at_fin]),
    ] {
        let decoded = circle_wire(WireCircle {
            curve,
            fin,
            ring: false,
        });
        let ends = wire_ends(&decoded.ir().geometry);
        assert_eq!(ends, expected, "curve {curve}, fin {fin}");
    }
}

const POSITION_TOLERANCE: f64 = 1.0e-9;

#[track_caller]
fn assert_one_polyline<'a>(
    curves: impl Iterator<Item = &'a cadmpeg_ir::geometry::Curve>,
    samples: &[(f64, cadmpeg_ir::math::Point3)],
) {
    let polylines: Vec<_> = curves
        .filter_map(|curve| match &curve.geometry {
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Polyline(polyline),
            ) => Some(polyline),
            _ => None,
        })
        .collect();
    let [polyline] = polylines.as_slice() else {
        panic!("one polyline curve");
    };
    assert_eq!(polyline.point_count(), samples.len());
    for (index, (parameter, position)) in samples.iter().enumerate() {
        let point = polyline.point_at(index).unwrap().get();
        assert_eq!(
            polyline.parameter_at(index).unwrap().get().to_bits(),
            parameter.to_bits()
        );
        assert!((point.x - position.x).abs() <= POSITION_TOLERANCE);
        assert!((point.y - position.y).abs() <= POSITION_TOLERANCE);
        assert!((point.z - position.z).abs() <= POSITION_TOLERANCE);
    }
}

#[test]
fn a_polyline_edge_curve_decodes_to_its_written_samples() {
    let (stream, written) = cadmpeg_parasolid::test_support::polyline::polyline_cube_stream(1.5)
        .expect("the polyline fixture");
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let model = &decoded.ir().geometry;
    assert_eq!(model.edges.len(), 12);
    let samples: Vec<_> = written
        .iter()
        .map(|sample| (sample.parameter, sample.point))
        .collect();
    assert_one_polyline(model.curves.iter(), &samples);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == XtLossCode::GeometryCarrierAssumed.kind()));
}

fn written_file(ir: &cadmpeg_ir::document::CadIr) -> Vec<u8> {
    let writable =
        cadmpeg_parasolid::xt::encode::writable_model(ir).expect("the model is writable");
    let stream = cadmpeg_parasolid::xt::encode::write_transmit_stream(
        &writable.ir,
        &cadmpeg_parasolid::test_support::mesh::profile(),
    )
    .unwrap();
    transmit_file("binary", "\n", &stream)
}

fn edge_ranges(
    model: &cadmpeg_ir::brep::Topology,
) -> Vec<(
    cadmpeg_ir::math::Point3,
    cadmpeg_ir::math::Point3,
    Option<[f64; 2]>,
)> {
    let position = |vertex: &cadmpeg_ir::ids::VertexId| {
        let vertex = model.vertices.iter().find(|v| &v.id == vertex).unwrap();
        model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    model
        .edges
        .iter()
        .map(|edge| {
            (
                position(edge.start().unwrap()),
                position(edge.end().unwrap()),
                edge.param_range()
                    .map(cadmpeg_ir::scalar::FiniteVector::get),
            )
        })
        .collect()
}

fn holds_edge(
    read: &[(
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Point3,
        Option<[f64; 2]>,
    )],
    written: &(
        cadmpeg_ir::math::Point3,
        cadmpeg_ir::math::Point3,
        Option<[f64; 2]>,
    ),
) -> bool {
    read.iter().any(|(start, end, range)| {
        cadmpeg_ir::math::Point3::distance(*start, written.0) <= POSITION_TOLERANCE
            && cadmpeg_ir::math::Point3::distance(*end, written.1) <= POSITION_TOLERANCE
            && match (range, written.2) {
                (Some(range), Some(expected)) => range
                    .iter()
                    .zip(expected)
                    .all(|(value, expected)| (value - expected).abs() <= POSITION_TOLERANCE),
                (None, None) => true,
                _ => false,
            }
    })
}

#[test]
fn a_written_face_tolerance_decodes_unchanged() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    for face in &mut ir.geometry.faces {
        face.tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.025);
    }
    let decoded = decode(&written_file(&ir)).unwrap();
    let faces = &decoded.ir().geometry.faces;
    assert_eq!(faces.len(), 6);
    assert!(faces.iter().all(|face| face
        .tolerance
        .is_some_and(|tolerance| (tolerance.get() - 0.025).abs() <= POSITION_TOLERANCE)));
}

#[test]
fn written_line_edge_ranges_decode_unchanged() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let written = edge_ranges(&ir.geometry);
    assert!(written.iter().all(|(_, _, range)| range.is_some()));
    let decoded = decode(&written_file(&ir)).unwrap();
    let read = edge_ranges(&decoded.ir().geometry);
    assert_eq!(read.len(), written.len());
    assert!(written.iter().all(|edge| holds_edge(&read, edge)));
}

#[test]
fn an_intersection_edge_range_within_the_cache_fit_decodes_unchanged() {
    let mut ir = cadmpeg_parasolid::test_support::intersection::intersection_cube(1.0, 0.5)
        .expect("the intersection fixture");
    let range = [0.000_1, 0.01];
    ir.geometry.edges[0].set_param_range(Some(
        cadmpeg_ir::scalar::ParameterInterval::new(range).unwrap(),
    ));
    let written = edge_ranges(&ir.geometry);
    let decoded = decode(&written_file(&ir)).unwrap();
    let model = &decoded.ir().geometry;
    let read = edge_ranges(model);
    assert!(holds_edge(&read, &written[0]));
    assert!(model.procedural_curves.iter().any(|procedural| procedural
        .cache_fit_tolerance()
        .is_some_and(|tolerance| (tolerance.get() - 0.5).abs() <= POSITION_TOLERANCE)));
}

#[test]
fn a_blend_supported_edge_range_past_the_cache_decodes_on_a_curve_that_spans_it() {
    let mut ir = cadmpeg_parasolid::test_support::intersection::intersection_on_blend(
        0.25,
        Some(1),
        cadmpeg_ir::geometry::blends::BlendCrossSection::Circular,
    )
    .expect("the blend fixture");
    let range = [0.0, 0.0101];
    ir.geometry.edges[0].set_param_range(Some(
        cadmpeg_ir::scalar::ParameterInterval::new(range).unwrap(),
    ));
    let written = edge_ranges(&ir.geometry);
    let decoded = decode(&written_file(&ir)).unwrap();
    let model = &decoded.ir().geometry;
    let read = edge_ranges(model);
    let edge = read
        .iter()
        .position(|edge| holds_edge(std::slice::from_ref(edge), &written[0]))
        .expect("the edge with its stated range");
    let carrier = model.edges[edge].carrier.curve().expect("the edge curve");
    let curve = model
        .curves
        .iter()
        .find(|curve| curve.id == *carrier)
        .expect("the curve record");
    let Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(cache)) = curve.geometry.solved()
    else {
        panic!("a solved B-curve")
    };
    let domain = cadmpeg_ir::geometry::nurbs::nurbs_curve_parameter_domain(cache)
        .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints)
        .expect("a knot domain");
    assert!(domain[0] <= range[0] && range[1] <= domain[1]);
}

#[test]
fn written_support_lanes_decode_as_the_intersection_pcurves() {
    let mut ir = cadmpeg_parasolid::test_support::intersection::intersection_cube(1.0, 0.5)
        .expect("the intersection fixture");
    let lanes =
        cadmpeg_parasolid::test_support::intersection::with_plane_lanes(&mut ir, [true, true])
            .expect("the plane lanes");
    let decoded = decode(&written_file(&ir)).unwrap();
    let [procedural] = &decoded.ir().geometry.procedural_curves[..] else {
        panic!("one intersection construction")
    };
    let cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition::Intersection {
        context,
        ..
    } = procedural.definition()
    else {
        panic!("an intersection")
    };
    for (side, lane) in context.sides().iter().zip(&lanes) {
        let Some(cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs }) =
            side.pcurve.as_ref().map(|pcurve| &pcurve.geometry)
        else {
            panic!("a support lane")
        };
        let read = nurbs.control_points();
        assert_eq!(read.len(), lane.len());
        for (read, written) in read.iter().zip(lane) {
            assert!((read.u - written.u).abs() <= POSITION_TOLERANCE);
            assert!((read.v - written.v).abs() <= POSITION_TOLERANCE);
        }
    }
}

/// The distance that 1e-6 radian makes on the swept sheet, and rounding.
const ON_EDGE: f64 = 1.1e-5;

#[test]
fn the_edges_of_a_revolution_stay_on_its_written_spline() {
    use cadmpeg_test_support::swept::RevolvedSheet;

    for sheet in [RevolvedSheet::CYLINDER, RevolvedSheet::CONE] {
        let decoded = decode(&written_file(&writer::with_tolerant_edges(sheet.model()))).unwrap();
        let gap = sheet.boundary_gap(decoded.ir());
        assert!(gap < ON_EDGE, "{sheet:?}: {gap}");
    }
}

#[test]
fn a_spun_profile_is_copied_only_where_an_edge_uses_the_curve() {
    use cadmpeg_ir::geometry::analytic::CircleCurve;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::surface_payloads::AxisRevolutionSurfaceConstruction;
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::IncreasingParameterInterval;
    use std::f64::consts::FRAC_PI_2;

    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let own = CurveId::mint("test:model:curve#own-profile").unwrap();
    let circle = CircleCurve::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        5.0,
    )
    .unwrap();
    ir.geometry.curves.push(Curve {
        parameter_range: IncreasingParameterInterval::new([-FRAC_PI_2, FRAC_PI_2]),
        ..Curve::new(
            own.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)),
        )
    });
    ir.geometry.curves[0].parameter_range = IncreasingParameterInterval::new([0.25, 0.75]);
    let edge_curve = ir.geometry.curves[0].id.clone();
    for (index, profile) in [own, edge_curve].into_iter().enumerate() {
        let construction = ProceduralSurfaceId::mint(format!("test:model:spin#{index}")).unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::AxisRevolution(
                AxisRevolutionSurfaceConstruction::try_new(
                    profile,
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                )
                .unwrap(),
            ),
            None,
        ));
        ir.geometry.surfaces[index].geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
    }
    let stream = cadmpeg_parasolid::xt::encode::write_transmit_stream(
        &ir,
        &cadmpeg_parasolid::test_support::mesh::profile(),
    )
    .unwrap();

    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let model = &decoded.ir().geometry;
    let profiles = model
        .procedural_surfaces
        .iter()
        .filter_map(|surface| match surface.definition() {
            ProceduralSurfaceDefinition::AxisRevolution(spin) => Some(spin.directrix().clone()),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(profiles.len(), 2);
    for profile in &profiles {
        let curve = model
            .curves
            .iter()
            .find(|curve| &curve.id == profile)
            .unwrap();
        assert!(curve.parameter_range.is_some());
    }
    let unused = model
        .curves
        .iter()
        .map(|curve| curve.id.clone())
        .filter(|id| !model.edges.iter().any(|edge| edge.curve() == Some(id)))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(unused, profiles);
}

#[test]
fn acorn_shell_vertex_keeps_only_shell_owned_vertices() {
    let file = transmit_file(
        "binary",
        "\n",
        &finish_transmit_stream(general_acorn_and_wire_stream(
            ShellVertexCase::SharedBodyList,
        )),
    );
    let decoded = decode(&file).expect("general body with shell-owned free vertices decodes");
    let model = &decoded.ir().geometry;
    assert_eq!(model.bodies.len(), 1);
    assert_eq!(
        model.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::General
    );
    assert_eq!(model.shells.len(), 3);
    assert_eq!(model.vertices.len(), 4);
    assert_eq!(model.edges.len(), 1);
    let shell0_free = model.shells[0].free_vertices().collect::<Vec<_>>();
    let shell1_free = model.shells[1].free_vertices().collect::<Vec<_>>();
    assert_eq!(shell0_free.len(), 1);
    assert_eq!(shell1_free.len(), 1);
    assert_ne!(shell0_free[0], shell1_free[0]);
    assert_eq!(model.shells[2].free_vertices().count(), 0);
    assert_eq!(
        model.shells[2].wire_edges().collect::<Vec<_>>(),
        [&model.edges[0].id]
    );
    for (vertex_id, expected) in [
        (shell0_free[0], cadmpeg_ir::math::Point3::new(0.0, 3.0, 0.0)),
        (shell1_free[0], cadmpeg_ir::math::Point3::new(0.0, 4.0, 0.0)),
    ] {
        let vertex = model
            .vertices
            .iter()
            .find(|vertex| &vertex.id == vertex_id)
            .expect("free vertex");
        let point = model
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("free vertex point");
        assert!(point.position().get().distance(expected) < 1.0e-9);
    }
    let validation =
        cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate neutral");
    assert!(
        validation.is_ok(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
}

#[test]
fn free_vertex_referenced_by_edge_is_still_refused() {
    for case in [
        ShellVertexCase::ShellOwnedEdgeVertex,
        ShellVertexCase::BodyOwnedEdgeVertex,
    ] {
        let file = transmit_file(
            "binary",
            "\n",
            &finish_transmit_stream(general_acorn_and_wire_stream(case)),
        );
        let decoded = decode(&file).expect("decode returns IR for validation");
        let validation =
            cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate neutral");
        assert!(
            !validation.is_ok()
                && validation.findings.iter().any(|finding| {
                    finding
                        .message
                        .contains("free vertex is also referenced by an edge")
                }),
            "case {case:?}: {:?}",
            validation.findings
        );
    }
}

#[test]
fn null_owner_free_vertex_chain_is_kept() {
    let file = transmit_file(
        "binary",
        "\n",
        &finish_transmit_stream(general_acorn_and_wire_stream(
            ShellVertexCase::NullOwnerChain,
        )),
    );
    let decoded = decode(&file).expect("null-owner free vertex chain decodes");
    let model = &decoded.ir().geometry;
    assert_eq!(model.shells.len(), 2);
    assert_eq!(model.shells[0].free_vertices().count(), 2);
    assert_eq!(model.shells[1].wire_edges().count(), 1);
    let validation =
        cadmpeg_check::validate::validate_neutral(decoded.ir()).expect("validate neutral");
    assert!(
        validation.is_ok(),
        "unexpected validation findings: {:?}",
        validation.findings
    );
}

mod computed_ranges;
mod fin_curve_direction;
mod mesh_body;
mod ring_trims;
mod unresolved_carriers;
mod writer;

#[test]
fn a_rejected_intersection_construction_charges_a_loss_that_counts_it() {
    use cadmpeg_parasolid::test_support::fixed_record::put_ref;
    use cadmpeg_parasolid::test_support::fixed_streams::two_support_charted_intersection_curve_stream;

    let mut stream = two_support_charted_intersection_curve_stream();
    let construction = cadmpeg_core::bytes::find(&stream, &[0, 38, 0, 12]).unwrap();
    put_ref(&mut stream, construction + 19, 998);
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == XtLossCode::GeometryCarrierNotTransferred.kind()
            && loss.message.contains("1 with missing support")
    }));
}

fn unix_xmt_preamble(format: &str, filename: &str, newline: &str) -> Vec<u8> {
    let pad = |head: &str| format!("{head}{}", "*".repeat(80 - head.len()));
    let mut out = Vec::new();
    for line in [
        pad("**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"),
        pad("**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789"),
        format!("**PART1;MC=x86_64;OS=Linux;FORMAT={format};GUISE=transmit;FILE={filename};"),
        "**PART2;SCH=SCH_999_13006;USFLD_SIZE=0;".to_owned(),
        "**PART3;".to_owned(),
        pad("**END_OF_HEADER"),
    ] {
        out.extend_from_slice(line.as_bytes());
        out.extend_from_slice(newline.as_bytes());
    }
    out
}

#[test]
fn non_transmit_journal_and_schema_guises_report_source_guise_loss() {
    let pad = |head: &str| format!("{head}{}", "*".repeat(80 - head.len()));
    let preamble = |format: &str, guise: &str| {
        let mut out = Vec::new();
        for line in [
            pad("**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"),
            pad("**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789"),
            format!("**PART1;MC=x86_64;OS=Linux;FORMAT={format};GUISE={guise};"),
            "**PART2;SCH=SCH_999_13006;USFLD_SIZE=0;".to_owned(),
            "**PART3;".to_owned(),
            pad("**END_OF_HEADER"),
        ] {
            out.extend_from_slice(line.as_bytes());
            out.push(b'\n');
        }
        out
    };

    let mut journal = preamble("text", "journal");
    journal.extend_from_slice(
        b": JOURNAL FILE created by modeller version 1\n<STAMOD %1 3 \"kid\" 0\n",
    );
    let decoded = decode(&journal).expect("journal decodes as non-transmit");
    assert!(!decoded.report().geometry_transferred());
    let losses = &decoded.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code == XtLossCode::SourceNonTransmitGuise.kind()
            && loss.message.contains("GUISE=journal")
    }));
    assert!(losses
        .iter()
        .all(|loss| loss.code != XtLossCode::SourceTextStreamStopped.kind()));

    let mut schema = preamble("binary", "schema");
    schema.extend_from_slice(b"B\x00\x00\x00\x00");
    let decoded = decode(&schema).expect("schema decodes as non-transmit");
    assert!(!decoded.report().geometry_transferred());
    let losses = &decoded.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code == XtLossCode::SourceNonTransmitGuise.kind()
            && loss.message.contains("GUISE=schema")
    }));
    assert!(losses
        .iter()
        .all(|loss| loss.code != XtLossCode::GeometryFramedWithoutCarriers.kind()));
}

#[test]
fn xmt_bin_companion_stream_detects_inspects_decodes_and_writes_like_x_b() {
    use cadmpeg_core::container::ContainerRole;
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::codec::Confidence;

    let mut xmt_bin = unix_xmt_preamble("binary", "cube.xmt_bin", "\n");
    xmt_bin.extend_from_slice(&cube_stream());

    assert_eq!(crate::detect::confidence(&xmt_bin), Confidence::High);

    let summary = XtCodec
        .inspect(&mut Cursor::new(&xmt_bin), &InspectOptions::default())
        .expect("xmt_bin inspects");
    assert_eq!(
        summary.dialects().unwrap().primary().dialect(),
        &XT_TRANSMIT_BINARY
    );
    assert_eq!(summary.entries.len(), 2);
    assert_eq!(
        summary.entries[0]
            .attributes
            .get("preamble.1.FILE")
            .map(String::as_str),
        Some("cube.xmt_bin")
    );
    assert_eq!(summary.entries[1].role, ContainerRole::ParasolidStream);

    let decoded = decode(&xmt_bin).expect("xmt_bin decodes");
    let baseline = decode(&cube_file()).expect("x_b decodes");
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(source.format(), "xt");
    assert_eq!(source.dialect().unwrap().dialect(), &XT_TRANSMIT_BINARY);
    assert_eq!(
        source.attributes.get("preamble.1.FILE").map(String::as_str),
        Some("cube.xmt_bin")
    );
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&decoded.ir().geometry).unwrap(),
        cadmpeg_core::serde_erase::json::to_value(&baseline.ir().geometry).unwrap()
    );

    let plan = XtCodec
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Unnamed))
        .expect("default xt target writes neutral-binary transmit stream");
    let mut written = Vec::new();
    plan.write_to(&mut written).expect("write succeeds");
    assert_eq!(crate::detect::confidence(&written), Confidence::High);
    let round_tripped = decode(&written).expect("written binary stream decodes");
    assert_eq!(round_tripped.ir().geometry.bodies.len(), 1);
    assert_eq!(round_tripped.ir().geometry.faces.len(), 6);
    assert_eq!(round_tripped.ir().geometry.edges.len(), 12);
    assert_eq!(round_tripped.ir().geometry.vertices.len(), 8);
}

#[test]
fn xmt_txt_companion_stream_detects_inspects_and_decodes_like_x_t() {
    use cadmpeg_core::container::ContainerRole;
    use cadmpeg_ir::codec::Confidence;
    use cadmpeg_parasolid::test_support::transmit::wrap_text_lines;

    let mut xmt_txt = unix_xmt_preamble("text", "wire.xmt_txt", "\n");
    xmt_txt.extend_from_slice(&wrap_text_lines(TRANSFERABLE_WIRE_TEXT, 80, "\n"));

    assert_eq!(crate::detect::confidence(&xmt_txt), Confidence::High);

    let summary = XtCodec
        .inspect(&mut Cursor::new(&xmt_txt), &InspectOptions::default())
        .expect("xmt_txt inspects");
    assert_eq!(
        summary.dialects().unwrap().primary().dialect(),
        &XT_TRANSMIT_TEXT
    );
    assert_eq!(summary.entries.len(), 2);
    assert_eq!(
        summary.entries[0]
            .attributes
            .get("preamble.1.FILE")
            .map(String::as_str),
        Some("wire.xmt_txt")
    );
    assert_eq!(summary.entries[1].role, ContainerRole::BrepText);

    let decoded = decode(&xmt_txt).expect("xmt_txt decodes");
    let baseline = decode(&text_file()).expect("x_t decodes");
    let source = decoded.ir().source.as_ref().unwrap();
    assert_eq!(source.format(), "xt");
    assert_eq!(source.dialect().unwrap().dialect(), &XT_TRANSMIT_TEXT);
    assert_eq!(
        source.attributes.get("preamble.1.FILE").map(String::as_str),
        Some("wire.xmt_txt")
    );
    assert_eq!(
        cadmpeg_core::serde_erase::json::to_value(&decoded.ir().geometry).unwrap(),
        cadmpeg_core::serde_erase::json::to_value(&baseline.ir().geometry).unwrap()
    );
}

#[test]
fn wire_only_closed_circle_reports_geometry_transferred() {
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

    let mut nodes = XtNodes::new();
    nodes.circle(4, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0], 0.01);
    let mut stream = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        stream.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(text);
    }
    stream.extend_from_slice(&nodes.stream_body());
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let model = &decoded.ir().geometry;
    assert!(
        model.faces.is_empty() && model.surfaces.is_empty() && model.points.is_empty(),
        "expected curve-only fixture with no faces, surfaces, or points"
    );
    assert!(!model.curves.is_empty());
    assert!(decoded.report().geometry_transferred());
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != XtLossCode::GeometryFramedWithoutCarriers.kind()));
}

#[test]
fn spindle_torus_face_states_its_sheet() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10);
    nodes.torus(4, [0.0; 3], [0.0, 0.0, 1.0], 0.003, 0.005, [1.0, 0.0, 0.0]);
    nodes.face(10, 3, 11, 4, true, (1, 1), 1);
    nodes.loop_(11, 12, 10, 1);
    nodes.fin(12, 11, 12, 12, 13, 1, 1, true).byte_at(22, b'?');
    nodes.vertex(13, 12, 14).point(14, [0.008, 0.0, 0.0]);
    let mut stream = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        stream.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(text);
    }
    stream.extend_from_slice(&nodes.stream_body());
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let [construction] = decoded.ir().geometry.procedural_surfaces.as_slice() else {
        panic!(
            "expected one degenerate torus construction, got {:?}",
            decoded.ir().geometry.procedural_surfaces
        );
    };
    assert!(matches!(
        construction.definition(),
        ProceduralSurfaceDefinition::DegenerateTorus { select_outer: true }
    ));
}

#[test]
fn off_contract_support_pcurve_is_cleared_and_reported() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_parasolid::test_support::xt_nodes::XtNodes;

    let half = std::f64::consts::FRAC_1_SQRT_2;
    let [start, end] = [[0.0; 3], [0.01, 0.0, 0.0]];
    let mut nodes = XtNodes::new();
    nodes
        .body(2, 3, 3, 5)
        .region(5, 2, 3, (1, 1), b'S')
        .shell(3, 2, 5, 10)
        .face(10, 3, 20, 100, true, (1, 1), 1)
        .loop_(20, 30, 10, 1)
        .fin(30, 20, 31, 32, 50, 1, 40, true)
        .fin(31, 20, 32, 30, 51, 1, 41, true)
        .byte_at(18, 0)
        .byte_at(19, 70)
        .fin(32, 20, 30, 31, 52, 1, 42, true)
        .edge(40, 30, 76)
        .edge(41, 31, 80)
        .edge(42, 32, 77)
        .vertex(50, 30, 60)
        .vertex(51, 31, 61)
        .vertex(52, 32, 62)
        .point(60, start)
        .point(61, end)
        .point(62, [0.0, 0.01, 0.0])
        .line(76, [0.0, 0.01, 0.0], [0.0, -1.0, 0.0])
        .line(77, end, [-half, half, 0.0])
        .plane(100, [0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
        .plane(101, [0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0])
        .chart(81, (0.0, 1.0), 1e-9, &[start, [0.005, 0.0, 0.0001], end])
        .limit(82, b'L', start)
        .limit(83, b'L', end)
        .intersection(80, [100, 101], 81, (82, 83))
        .planar_nurbs_curve(71, 72, 1, &[[0.0, 0.0], [0.01, 0.0]], &[0.0, 1.0], &[2, 2])
        .sp_curve(70, 100, 71);
    let mut stream = b"PS".to_vec();
    for text in [&b": TRANSMIT FILE (partition)"[..], b"SCH_999_999_13006"] {
        stream.extend_from_slice(&u32::try_from(text.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(text);
    }
    stream.extend_from_slice(&nodes.stream_body());
    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let [curve] = decoded.ir().geometry.procedural_curves.as_slice() else {
        panic!(
            "expected one procedural curve, got {:?}",
            decoded.ir().geometry.procedural_curves
        );
    };
    let ProceduralCurveDefinition::Intersection { context, .. } = curve.definition() else {
        panic!("expected an intersection construction");
    };
    let [triangle, wall] = context.sides();
    assert!(triangle.pcurve.is_none());
    assert!(wall.pcurve.is_some());
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == XtLossCode::GeometryPcurveNotTransferred.kind()
            && loss.message.starts_with("1 intersection support pcurve(s)")
    }));
}

#[test]
fn a_hidden_body_without_a_name_is_reported_by_the_writer() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry.bodies[0].name = None;
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
    ir.model.product_definitions.clear();
    ir.model.occurrences.clear();
    let omits_names = |ir: &cadmpeg_ir::CadIr| {
        let (_, report) = write(ir).expect("the cube writes");
        report
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "writer.names-omitted")
    };
    assert!(!omits_names(&ir));
    ir.geometry.bodies[0].visible = Some(false);
    assert!(omits_names(&ir));
}

#[test]
fn neutral_binary_user_fields_report_user_fields_loss_once() {
    let mut stream = cadmpeg_parasolid::test_support::transmit::transmit_header_of(
        b": TRANSMIT FILE (partition) uf",
        b"SCH_999_13006",
        None,
    );
    let hlen = stream.len();
    stream[hlen - 4..hlen].copy_from_slice(&1_u32.to_be_bytes());
    stream.extend_from_slice(&29_u16.to_be_bytes());
    stream.extend_from_slice(&[0, 2]);
    stream.extend_from_slice(&7_u32.to_be_bytes());
    for _ in 0..4 {
        stream.extend_from_slice(&[0, 1]);
    }
    for value in [1.0_f64, 2.0, 3.0] {
        stream.extend_from_slice(&value.to_be_bytes());
    }
    stream.extend_from_slice(&[0, 0, 0, 9]);
    stream.extend_from_slice(&[0, 1, 0, 1]);

    let decoded = decode(&transmit_file("binary", "\n", &stream)).unwrap();
    let losses = &decoded.report().losses;
    let user_field_losses: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::SourceUserFieldsNotTransferred.kind())
        .collect();
    assert_eq!(user_field_losses.len(), 1, "losses: {losses:?}");
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != XtLossCode::SourceBareStreamUnframed.kind()),
        "losses: {losses:?}"
    );
}

#[test]
fn truncations_and_session_limits_never_panic() {
    use cadmpeg_core::decode::LimitScope;

    let stream = cadmpeg_parasolid::test_support::transmit::transmit_header_of(
        b": TRANSMIT FILE (partition) uf",
        b"SCH_999_13006",
        None,
    );
    let full = transmit_file("binary", "\n", &stream);
    for cut in [
        0_usize,
        1,
        8,
        32,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(&full);
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = XtCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = decode(slice);
    }

    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = XtCodec
        .decode(&mut Cursor::new(&full), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
