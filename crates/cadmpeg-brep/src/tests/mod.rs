// SPDX-License-Identifier: Apache-2.0
//! OCCT B-rep parser and geometry transfer unit tests.

mod nesting;
mod root_compat;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::SourceObjectAssociation;

use super::geometry_records::{
    normalize_periodic_knots, normalize_periodic_surface, read_curve, read_curve2d, read_surface,
};
use super::record_source::{BinaryCursor, RecordSource, TextLexer};
use super::topology_records::{
    read_edge_representation, read_shape_use, read_tshape, RecordLayout, TableRows,
};
use super::{
    detect_binary_header, parse_binary, parse_text, periodic_knot_padding, BinaryTopologyVersion,
    BrepLoss, TextCurve, TextCurve2d, TextEdgeRepresentation, TextOrientation, TextShapeKind,
    TextSurface, TextTShapeGeometry, TextTopologyVersion, TransferProfile,
};

const EPS_SAME_POINT: f64 = 1.0e-12;

fn with_default_context<R>(test: impl FnOnce(&DecodeContext<'_>) -> R) -> R {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    test(&ctx)
}

pub(crate) fn test_model_id(kind: &str, parent: &str, child: &str) -> String {
    format!(
        "brep:model:{kind}#{}:{}",
        parent.replace('#', ":"),
        child.replace('#', ":")
    )
}

fn test_association(object_id: &str) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("brep"),
        cadmpeg_core::text::NonBlankString::new(object_id.to_owned())
            .ok_or_else(|| CodecError::malformed("empty object_id"))?,
    ))
}

fn test_loss(loss: BrepLoss) -> cadmpeg_ir::report::loss::LossNote {
    let (code, msg) = match loss {
        BrepLoss::LocationIdentityBounded { message } => {
            ("topology.location-identity-bounded", message)
        }
        BrepLoss::RecordRepeated { message } => ("topology.record-repeated", message),
        BrepLoss::FaceSurfaceUnstated { message } => ("topology.face-surface-unstated", message),
        BrepLoss::NonBoundaryIncidenceRetained { message } => {
            ("topology.non-boundary-incidence-retained", message)
        }
        BrepLoss::FaceBoundaryUnstated { message } => ("topology.face-boundary-unstated", message),
        BrepLoss::ZeroAreaSeamFace { message } => ("topology.zero-area-seam-face", message),
        BrepLoss::PcurveLocationAmbiguous { message } => ("pcurve.location-ambiguous", message),
        BrepLoss::PcurveNotTransferred { message } => ("pcurve.not-transferred", message),
        BrepLoss::FreeVertexIncidenceRetained { message } => {
            ("topology.free-vertex-incidence-retained", message)
        }
        BrepLoss::WireOwnershipRetained { message } => {
            ("topology.wire-ownership-retained", message)
        }
    };
    cadmpeg_ir::report::loss::LossNote::new(
        cadmpeg_ir::report::loss::LossKind::Namespaced(
            cadmpeg_ir::report::loss::NamespacedLossKind::new(
                cadmpeg_ir::loss_namespace!("brep"),
                code,
                cadmpeg_ir::report::loss::LossTaxonomy::DecodeDiagnostic,
            ),
        ),
        msg,
    )
}

pub(crate) fn test_profile() -> TransferProfile<'static> {
    TransferProfile {
        model_id: test_model_id,
        association: test_association,
        empty_shell_message: "BRep shell has no faces and no wire edges",
        curve_nesting_label: "BRep curve transfer nesting",
        surface_nesting_label: "BRep surface transfer nesting",
        make_loss: &test_loss,
    }
}

fn test_parse_text(
    bytes: &[u8],
) -> Result<(super::ShapeSet, super::TextTopologyVersion), CodecError> {
    parse_text(bytes)
}

fn test_parse_binary_prefix(
    bytes: &[u8],
) -> Result<(super::ShapeSet, super::BinaryTopologyVersion), CodecError> {
    parse_binary(bytes)
}

#[test]
fn expands_occt_periodic_knots_and_cyclic_surface_poles() {
    let normalized = normalize_periodic_surface(
        [3, 1],
        [
            vec![0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0]
                .into_iter()
                .map(|value| FiniteReal::new(value).unwrap())
                .collect(),
            vec![0.0, 0.0, 1.0, 1.0]
                .into_iter()
                .map(|value| FiniteReal::new(value).unwrap())
                .collect(),
        ],
        [6, 2],
        (0..6)
            .flat_map(|u| {
                [
                    Point3::new(f64::from(u), 0.0, 0.0),
                    Point3::new(f64::from(u), 1.0, 0.0),
                ]
            })
            .map(|point| FinitePoint3::new(point).unwrap())
            .collect(),
        None,
        [true, false],
    )
    .expect("valid periodic surface");

    assert_eq!(normalized.u_count(), 7);
    assert_eq!(
        normalized.u_knots().as_slice(),
        [-0.5, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.5]
    );
    let poles = normalized.poles();
    assert_eq!(poles.len(), 14);
    assert_eq!(poles[12], poles[0]);
    assert_eq!(poles[13], poles[1]);
    let start = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &normalized,
        0.0,
        0.5,
    )
    .expect("periodic start point");
    let end = cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        &normalized,
        1.0,
        0.5,
    )
    .expect("periodic end point");
    assert!((start.x - end.x).abs() <= EPS_SAME_POINT);
    assert!((start.y - end.y).abs() <= EPS_SAME_POINT);
    assert!((start.z - end.z).abs() <= EPS_SAME_POINT);
}

fn text_brep(curves: &str, curve_count: usize, surfaces: &str, surface_count: usize) -> String {
    format!(
            "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves {curve_count}\n{curves}\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces {surface_count}\n{surfaces}\nTriangulations 0\nTShapes 0\n*"
        )
}

#[test]
fn binary_edge_continuity_retains_decimal_byte_spelling() {
    for (byte, spelling) in [(0, "0"), (2, "2")] {
        for kind in [3, 4] {
            let mut bytes = Vec::new();
            if kind == 3 {
                bytes.extend_from_slice(&1_i32.to_le_bytes());
                bytes.extend_from_slice(&2_i32.to_le_bytes());
            }
            bytes.push(byte);
            bytes.extend_from_slice(&1_i32.to_le_bytes());
            bytes.extend_from_slice(&0_i32.to_le_bytes());
            if kind == 3 {
                bytes.extend_from_slice(&0_f64.to_le_bytes());
                bytes.extend_from_slice(&1_f64.to_le_bytes());
            } else {
                bytes.extend_from_slice(&1_i32.to_le_bytes());
                bytes.extend_from_slice(&0_i32.to_le_bytes());
            }
            let mut cursor = BinaryCursor::new(&bytes);
            let record = read_edge_representation(
                kind,
                &mut cursor,
                &TableRows {
                    curve2ds: 2,
                    surfaces: 1,
                    ..TableRows::default()
                },
                RecordLayout::from(BinaryTopologyVersion::V1),
            )
            .unwrap();
            let (TextEdgeRepresentation::PcurvePair { continuity, .. }
            | TextEdgeRepresentation::Regularity { continuity, .. }) = record
            else {
                panic!("expected continuity representation");
            };
            assert_eq!(continuity, spelling);
            assert_eq!(cursor.remaining(), 0);
        }
    }
}

#[test]
fn parses_joined_seam_pcurve_continuity_token() {
    let tokens = ["1", "2CN", "1", "0", "0", "10"];
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    let rows = TableRows {
        curve2ds: 2,
        surfaces: 1,
        ..TableRows::default()
    };
    let layout = RecordLayout::from(TextTopologyVersion::V1);
    let record =
        read_edge_representation(3, &mut cursor, &rows, layout).expect("joined pcurve continuity");
    let TextEdgeRepresentation::PcurvePair {
        curves, continuity, ..
    } = record
    else {
        panic!("expected pcurve pair");
    };
    assert_eq!(curves, [1, 2]);
    assert_eq!(continuity, "CN");
    assert!(cursor.is_empty());
}

#[test]
fn indirect_surface_frames_turn_the_neutral_normal_around() {
    let parse = |kind, tokens: &[&str]| {
        let text = format!("{kind} {}", tokens.join(" "));
        read_surface(&mut TextLexer::new(&text), 0, 1).expect("analytic surface")
    };
    let direct = ["0", "0", "0", "0", "0", "1", "1", "0", "0", "0", "1", "0"];
    let indirect = ["0", "0", "0", "0", "0", "1", "1", "0", "0", "0", "-1", "0"];
    assert!(!parse(1, &direct).normal_reversed());
    assert!(parse(1, &indirect).normal_reversed());
    let cylinder = |frame: &[&str]| {
        let mut tokens = frame.to_vec();
        tokens.push("2");
        parse(2, &tokens)
    };
    assert!(!cylinder(&direct).normal_reversed());
    let indirect_cylinder = cylinder(&indirect);
    assert!(indirect_cylinder.normal_reversed());
    let trimmed = crate::TextSurface::Trimmed {
        parameter_ranges: [[0.0, 1.0], [0.0, 1.0]]
            .map(|range| range.map(|value| FiniteReal::new(value).unwrap())),
        basis: super::NestedSurface::try_new(indirect_cylinder.clone()).unwrap(),
    };
    assert!(trimmed.normal_reversed());
    let offset = crate::TextSurface::Offset {
        distance: FiniteReal::ONE,
        basis: super::NestedSurface::try_new(cylinder(&direct)).unwrap(),
    };
    assert!(!offset.normal_reversed());
}

#[test]
fn retains_indirect_analytic_surface_parameter_frames() {
    let tokens = [
        "3", "0", "0", "0", "0", "0", "1", "1", "0", "0", "0", "-1", "0", "2", "0.5",
    ];
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    let cone = read_surface(&mut cursor, 0, 1).expect("indirect cone");
    assert!(matches!(
        cone,
        TextSurface::Cone {
            radius,
            half_angle,
            u_reversed: true,
            ..
        } if radius.get() == 2.0 && half_angle.get() == 0.5
    ));

    let tokens = [
        "4", "0", "0", "0", "0", "0", "1", "1", "0", "0", "0", "-1", "0", "2",
    ];
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    let sphere = read_surface(&mut cursor, 0, 1).expect("indirect sphere");
    assert!(matches!(
        sphere,
        TextSurface::Sphere {
            radius,
            u_reversed: true,
            ..
        } if radius.get() == 2.0
    ));

    let tokens = [
        "5", "0", "0", "0", "0", "0", "1", "1", "0", "0", "0", "-1", "0", "4", "1",
    ];
    let text = tokens.join(" ");
    let mut cursor = TextLexer::new(&text);
    let torus = read_surface(&mut cursor, 0, 1).expect("indirect torus");
    assert!(matches!(
        torus,
        TextSurface::Torus {
            major_radius,
            minor_radius,
            u_reversed: true,
            ..
        } if major_radius.get() == 4.0 && minor_radius.get() == 1.0
    ));
}

#[test]
fn normalizes_rational_bezier_curve_to_nurbs() {
    let input = text_brep("6 1 2 0 0 0 1 5 0 0 2 10 0 0 1", 1, "", 0);
    let facts = test_parse_text(input.as_bytes())
        .expect("valid Bezier curve")
        .0;
    let TextCurve::Nurbs(curve) = &facts.curves[0] else {
        panic!("Bezier curve was not normalized to NURBS")
    };
    assert_eq!(curve.degree(), 2);
    assert_eq!(curve.knots().as_slice(), [0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
    assert_eq!(curve.pole_rows().weights(), Some(vec![1.0, 2.0, 1.0]));
}

#[test]
fn normalizes_bezier_surface_to_nurbs() {
    let input = text_brep("", 0, "8 0 0 1 1 0 0 0 0 1 0 1 0 0 1 1 0", 1);
    let facts = test_parse_text(input.as_bytes())
        .expect("valid Bezier surface")
        .0;
    let TextSurface::Nurbs(surface) = &facts.surfaces[0] else {
        panic!("Bezier surface was not normalized to NURBS")
    };
    assert_eq!((surface.u_degree(), surface.v_degree()), (1, 1));
    assert_eq!((surface.u_count(), surface.v_count()), (2, 2));
    assert_eq!(surface.u_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert_eq!(surface.v_knots().as_slice(), [0.0, 0.0, 1.0, 1.0]);
    assert!(surface.weights().is_none());
}

#[test]
fn rejects_invalid_recursive_curve_domains() {
    let reversed = text_brep("8 2 1 1 0 0 0 1 0 0", 1, "", 0);
    let error = test_parse_text(reversed.as_bytes()).expect_err("reversed trim must fail");
    assert!(error.to_string().contains("parameter range is reversed"));

    let zero_normal = text_brep("9 2 0 0 0 1 0 0 0 1 0 0", 1, "", 0);
    let error = test_parse_text(zero_normal.as_bytes()).expect_err("zero normal must fail");
    assert!(error.to_string().contains("direction is zero"));
}

#[test]
fn a_binary_record_refuses_a_reversed_range_and_a_zero_direction() {
    let record = |kind: u8, values: &[f64], basis: &[f64]| {
        let mut bytes = vec![kind];
        bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        bytes.push(1);
        bytes.extend(basis.iter().flat_map(|value| value.to_le_bytes()));
        bytes
    };
    let line = [0.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    let plane = [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
    let curve = |kind, values: &[f64]| {
        let bytes = record(kind, values, &line);
        read_curve(&mut BinaryCursor::new(&bytes), 0, 1)
            .map(drop)
            .map_err(|error| error.to_string())
    };
    let surface = |kind, values: &[f64], basis: &[f64]| {
        let bytes = record(kind, values, basis);
        read_surface(&mut BinaryCursor::new(&bytes), 0, 1)
            .map(drop)
            .map_err(|error| error.to_string())
    };
    let curve2d = |values: &[f64]| {
        let bytes = record(8, values, &[0.0, 0.0, 1.0, 0.0]);
        read_curve2d(&mut BinaryCursor::new(&bytes), 0, 1)
            .map(drop)
            .map_err(|error| error.to_string())
    };
    for (admitted, refused, reason) in [
        (
            curve(8, &[1.0, 2.0]),
            curve(8, &[2.0, 1.0]),
            "trimmed curve parameter range is reversed",
        ),
        (
            curve2d(&[1.0, 2.0]),
            curve2d(&[2.0, 1.0]),
            "trimmed 2D curve parameter range is reversed",
        ),
        (
            surface(10, &[0.0, 1.0, 1.0, 2.0], &plane),
            surface(10, &[0.0, 1.0, 2.0, 1.0], &plane),
            "trimmed surface parameter range is reversed",
        ),
        (
            curve(9, &[0.5, 0.0, 0.0, 1.0]),
            curve(9, &[0.5, 0.0, 0.0, 0.0]),
            "offset curve direction is zero",
        ),
        (
            surface(6, &[0.0, 0.0, 1.0], &line),
            surface(6, &[0.0, 0.0, 0.0], &line),
            "extrusion direction is zero",
        ),
        (
            surface(7, &[1.0, 0.0, 0.0, 0.0, 0.0, 1.0], &line),
            surface(7, &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0], &line),
            "revolution axis direction is zero",
        ),
    ] {
        assert_eq!(admitted, Ok(()), "{reason}");
        let error = refused.expect_err(reason);
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn a_binary_shape_of_version_1_states_no_checked_flag() {
    let mut bytes = vec![7];
    bytes.extend_from_slice(&[0; 32]);
    bytes.push(0);
    bytes.extend_from_slice(&[1; 7]);
    bytes.push(b'*');
    for (version, checked) in [
        (BinaryTopologyVersion::V1, false),
        (BinaryTopologyVersion::V2, true),
    ] {
        let shape = read_tshape(
            &mut BinaryCursor::new(&bytes),
            1,
            &TableRows::default(),
            RecordLayout::from(version),
        )
        .expect("a vertex");
        let expected = [true, true, checked, true, true, true, true];
        assert_eq!(shape.flags, expected, "{version:?}");
    }
}

#[test]
fn a_falling_edge_range_is_refused_in_both_forms() {
    let rows = TableRows {
        curves: 1,
        ..TableRows::default()
    };
    for (range, admitted) in [([0.0, 1.0], true), ([1.0, 1.0], true), ([1.0, 0.0], false)] {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1_i32.to_le_bytes());
        bytes.extend_from_slice(&0_i32.to_le_bytes());
        for value in range {
            bytes.extend_from_slice(&f64::to_le_bytes(value));
        }
        let binary = read_edge_representation(
            1,
            &mut BinaryCursor::new(&bytes),
            &rows,
            RecordLayout::from(BinaryTopologyVersion::V1),
        );
        let text = read_edge_representation(
            1,
            &mut TextLexer::new(&format!("1 0 {} {}", range[0], range[1])),
            &rows,
            RecordLayout::from(TextTopologyVersion::V1),
        );
        assert_eq!(binary.is_ok(), admitted, "{range:?}");
        assert_eq!(text.is_ok(), admitted, "{range:?}");
    }
}

#[test]
fn a_falling_range_on_a_parameter_curve_keeps_the_edge_in_both_forms() {
    let rows = TableRows {
        curve2ds: 1,
        surfaces: 1,
        ..TableRows::default()
    };
    let mut bytes = Vec::new();
    for index in [1_i32, 1, 0] {
        bytes.extend_from_slice(&index.to_le_bytes());
    }
    for value in [1.0_f64, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    let binary = read_edge_representation(
        2,
        &mut BinaryCursor::new(&bytes),
        &rows,
        RecordLayout::from(BinaryTopologyVersion::V1),
    )
    .expect("the binary form");
    let text = read_edge_representation(
        2,
        &mut TextLexer::new("1 1 0 1 0"),
        &rows,
        RecordLayout::from(TextTopologyVersion::V1),
    )
    .expect("the text form");
    assert_eq!(binary, text);
    assert_eq!(
        binary
            .parameter_range()
            .map(|range| range.map(FiniteReal::get)),
        Some([1.0, 0.0])
    );
}

#[test]
fn resolves_elementary_and_compound_locations_in_source_order() {
    let input = "CASCADE Topology V1, (c) Matra-Datavision\nLocations 3\n1 1 0 0 5 0 1 0 0 0 0 1 0\n2 1 2 0\n2 1 -1 2 1 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    let facts = test_parse_text(input.as_bytes()).expect("location table").0;
    assert_eq!(facts.locations.len(), 3);
    assert_eq!(facts.locations[0].transform.rows()[0][3], 5.0);
    assert_eq!(facts.locations[1].transform.rows()[0][3], 10.0);
    assert_eq!(facts.locations[2].transform.rows()[0][3], 5.0);
    assert_eq!(facts.locations[2].factors[0].power, -1);
}

#[test]
fn checked_location_rows_keep_signed_zero_and_source_refusals() {
    let text = "CASCADE Topology V1, (c) Matra-Datavision\nLocations 1\n1 1 -0 0 5 0 1 0 0 0 0 1 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    let facts = test_parse_text(text.as_bytes())
        .expect("finite text location")
        .0;
    assert_eq!(
        facts.locations[0].transform.affine_rows()[0][1].to_bits(),
        (-0.0_f64).to_bits()
    );
    let invalid = text.replace("1 -0 0 5", "1 NaN 0 5");
    let error = test_parse_text(invalid.as_bytes()).expect_err("non-finite text location");
    assert!(error
        .to_string()
        .contains("non-finite location transform value"));

    let binary = |first: f64| {
        let mut bytes = b"\nOpen CASCADE Topology V3 (c)\nLocations 1\n".to_vec();
        bytes.push(1);
        for value in [
            first, -0.0, 0.0, 5.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.extend_from_slice(b"Curve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n");
        bytes
    };
    let facts = test_parse_binary_prefix(&binary(1.0))
        .expect("finite binary location")
        .0;
    assert_eq!(
        facts.locations[0].transform.affine_rows()[0][1].to_bits(),
        (-0.0_f64).to_bits()
    );
    let error =
        test_parse_binary_prefix(&binary(f64::NAN)).expect_err("non-finite binary location");
    assert!(error
        .to_string()
        .contains("non-finite binary location transform"));
}

#[test]
fn parses_binary_locations_and_recursive_parameter_curves() {
    fn real(bytes: &mut Vec<u8>, value: f64) {
        bytes.extend_from_slice(&value.to_le_bytes());
    }

    let mut bytes = b"\nOpen CASCADE Topology V3 (c)\nLocations 1\n".to_vec();
    bytes.push(1);
    for value in [1.0, 0.0, 0.0, 5.0, 0.0, 1.0, 0.0, 6.0, 0.0, 0.0, 1.0, 7.0] {
        real(&mut bytes, value);
    }
    bytes.extend_from_slice(b"Curve2ds 2\n");
    bytes.push(1);
    for value in [0.0, 0.0, 1.0, 0.0] {
        real(&mut bytes, value);
    }
    bytes.push(8);
    real(&mut bytes, 0.0);
    real(&mut bytes, std::f64::consts::PI);
    bytes.push(2);
    for value in [0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 2.0] {
        real(&mut bytes, value);
    }
    bytes.extend_from_slice(b"Curves 2\n");
    bytes.push(1);
    for value in [0.0, 0.0, 0.0, 1.0, 0.0, 0.0] {
        real(&mut bytes, value);
    }
    bytes.push(9);
    for value in [0.5, 0.0, 0.0, 1.0] {
        real(&mut bytes, value);
    }
    bytes.push(1);
    for value in [1.0, 2.0, 3.0, 0.0, 1.0, 0.0] {
        real(&mut bytes, value);
    }
    bytes.extend_from_slice(b"Polygon3D 1\n");
    bytes.extend_from_slice(&2_i32.to_le_bytes());
    bytes.push(1);
    real(&mut bytes, 0.01);
    for value in [0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0] {
        real(&mut bytes, value);
    }
    bytes.extend_from_slice(b"PolygonOnTriangulations 1\n");
    bytes.extend_from_slice(&2_i32.to_le_bytes());
    bytes.extend_from_slice(&1_i32.to_le_bytes());
    bytes.extend_from_slice(&2_i32.to_le_bytes());
    real(&mut bytes, 0.02);
    bytes.push(0);
    bytes.extend_from_slice(b"Surfaces 2\n");
    bytes.push(1);
    for value in [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        real(&mut bytes, value);
    }
    bytes.push(11);
    real(&mut bytes, 0.25);
    bytes.push(4);
    for value in [
        0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 2.0,
    ] {
        real(&mut bytes, value);
    }
    bytes.extend_from_slice(b"Triangulations 1\n");
    bytes.extend_from_slice(&3_i32.to_le_bytes());
    bytes.extend_from_slice(&1_i32.to_le_bytes());
    bytes.push(1);
    real(&mut bytes, 0.03);
    for value in [
        0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0,
    ] {
        real(&mut bytes, value);
    }
    for node in [1_i32, 2, 3] {
        bytes.extend_from_slice(&node.to_le_bytes());
    }
    bytes.extend_from_slice(b"TShapes 0\n");

    let (facts, version) = test_parse_binary_prefix(&bytes).expect("binary prefix");
    assert_eq!(version.number(), 3);
    assert_eq!(facts.locations[0].transform.rows()[0][3], 5.0);
    assert!(matches!(facts.curve2ds[0], TextCurve2d::Line { .. }));
    assert!(matches!(facts.curve2ds[1], TextCurve2d::Trimmed { .. }));
    assert!(matches!(facts.curves[0], TextCurve::Line { .. }));
    assert!(matches!(facts.curves[1], TextCurve::Offset { .. }));
    assert_eq!(facts.polygons3d[0].nodes.len(), 2);
    assert_eq!(
        facts.polygons3d[0].parameters.as_deref(),
        Some(
            &[
                cadmpeg_ir::scalar::FiniteReal::ZERO,
                cadmpeg_ir::scalar::FiniteReal::ONE
            ][..]
        )
    );
    assert_eq!(facts.polygons_on_triangulations[0].nodes, [1, 2]);
    assert!(matches!(facts.surfaces[0], TextSurface::Plane { .. }));
    assert!(matches!(facts.surfaces[1], TextSurface::Offset { .. }));
    assert_eq!(facts.triangulations[0].triangles(), [[0, 1, 2]]);
    assert!(facts.tshapes.is_empty());
    assert!(facts.roots.is_empty());
}

#[test]
fn parses_analytic_spline_and_recursive_parameter_curves() {
    let input = "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 3\n1 0 0 1 0\n6 1 2 0 0 1 5 0 2 10 0 1\n8 0 6.28 9 2 2 0 0 1 0 0 1 3\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    let facts = test_parse_text(input.as_bytes()).expect("2D curve table").0;
    assert!(matches!(facts.curve2ds[0], TextCurve2d::Line { .. }));
    let TextCurve2d::Nurbs(nurbs) = &facts.curve2ds[1] else {
        panic!("expected normalized 2D Bezier")
    };
    assert_eq!(nurbs.degree, 2);
    assert_eq!(
        nurbs
            .knots
            .iter()
            .map(|value| value.get())
            .collect::<Vec<_>>(),
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]
    );
    assert_eq!(
        nurbs
            .weights
            .as_ref()
            .map(|values| values.iter().map(|value| value.get()).collect::<Vec<_>>()),
        Some(vec![1.0, 2.0, 1.0])
    );
    let TextCurve2d::Trimmed {
        parameter_range,
        basis,
    } = &facts.curve2ds[2]
    else {
        panic!("expected trimmed 2D curve")
    };
    assert_eq!(parameter_range.map(FiniteReal::get), [0.0, 314.0 / 50.0]);
    assert!(matches!(basis.curve(), TextCurve2d::Offset { .. }));
}

#[test]
fn expands_periodic_parameter_curve_knots_and_poles() {
    let input = "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 1\n7 1 1 6 6 2 0 0 1 1 0 1 1 1 1 0 1 1 -1 0 1 -1 -1 1 0 6 6.283185307179586 6\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    let facts = test_parse_text(input.as_bytes())
        .expect("periodic parameter curve")
        .0;
    let TextCurve2d::Nurbs(nurbs) = &facts.curve2ds[0] else {
        panic!("expected periodic NURBS")
    };

    assert_eq!(nurbs.control_points.len(), 7);
    assert_eq!(nurbs.weights.as_ref().map(Vec::len), Some(7));
    assert_eq!(nurbs.knots.len(), 14);
    assert_eq!(nurbs.control_points.first(), nurbs.control_points.last());
    assert_eq!(
        nurbs.weights.as_ref().map(|weights| weights[0].get()),
        Some(1.0)
    );
    assert_eq!(
        nurbs.weights.as_ref().map(|weights| weights[6].get()),
        Some(1.0)
    );
}

#[test]
fn parses_polygonal_carriers_and_version_three_normals() {
    let input = "CASCADE Topology V3, (c) Open Cascade\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 1\n2 1 0.1 0 0 0 1 0 0 0 1\nPolygonOnTriangulations 1\n2 1 2 p 0.2 1 0 1\nSurfaces 0\nTriangulations 1\n3 1 1 1 0.01 0 0 0 1 0 0 0 1 0 0 0 1 0 0 1 1 2 3 0 0 1 0 0 1 0 0 1\nTShapes 0\n*";
    let facts = test_parse_text(input.as_bytes())
        .expect("polygonal carriers")
        .0;
    assert_eq!(facts.polygons3d[0].nodes.len(), 2);
    assert_eq!(
        facts.polygons3d[0].parameters.as_deref(),
        Some(
            &[
                cadmpeg_ir::scalar::FiniteReal::ZERO,
                cadmpeg_ir::scalar::FiniteReal::ONE
            ][..]
        )
    );
    assert_eq!(facts.polygons_on_triangulations[0].nodes, [1, 2]);
    let triangulation = &facts.triangulations[0];
    assert_eq!(triangulation.nodes().len(), 3);
    assert_eq!(triangulation.triangles(), [[0, 1, 2]]);
    assert_eq!(triangulation.uv_nodes().map(<[_]>::len), Some(3));
    assert_eq!(triangulation.normals().map(<[_]>::len), Some(3));
}

#[test]
fn polygon_source_readers_refuse_nonfinite_nodes_and_parameters() {
    for (polygon_section, expected) in [
        (
            "Polygon3D 1\n1 0 0.1 NaN 0 0\nPolygonOnTriangulations 0",
            "non-finite 3D polygon node",
        ),
        (
            "Polygon3D 1\n1 1 0.1 0 0 0 NaN\nPolygonOnTriangulations 0",
            "non-finite 3D polygon parameter",
        ),
        (
            "Polygon3D 0\nPolygonOnTriangulations 1\n1 1 p 0.1 1 NaN",
            "non-finite polygon-on-triangulation parameter",
        ),
    ] {
        let input = format!(
                "CASCADE Topology V3, (c) Open Cascade\nLocations 0\nCurve2ds 0\nCurves 0\n{polygon_section}\nSurfaces 0\nTriangulations 0\nTShapes 0\n*"
            );
        let error = test_parse_text(input.as_bytes()).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn parses_subshape_first_topology_and_reverse_references() {
    let input = "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 1\n1 0 0 0 1 0 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 1\n1 0 0 0 0 0 1 1 0 0 0 1 0\nTriangulations 0\nTShapes 8\nVe 0.001 0 0 0 0 0 1001000 *\nVe 0.001 1 0 0 0 0 1001000 *\nEd 0.001 1 1 0 1 1 0 0 1 0 1001000 +8 0 +7 0 *\nWi 1001000 +6 0 *\nFa 0 0.001 1 0 1001000 +5 0 *\nSh 1001000 +4 0 *\nSo 1001000 +3 0 *\nCo 1001000 +2 0 *\n+1 0 *";
    let facts = test_parse_text(input.as_bytes()).expect("topology table").0;
    assert_eq!(facts.tshapes.len(), 8);
    assert_eq!(facts.tshapes[2].kind(), TextShapeKind::Edge);
    assert_eq!(facts.tshapes[2].children[0].shape, 1);
    assert_eq!(facts.tshapes[2].children[1].shape, 2);
    let TextTShapeGeometry::Edge {
        representations, ..
    } = &facts.tshapes[2].geometry
    else {
        panic!("expected edge geometry")
    };
    assert_eq!(
        representations[0]
            .parameter_range()
            .map(|range| range.map(FiniteReal::get)),
        Some([0.0, 1.0])
    );
    assert_eq!(facts.roots.len(), 1);
    assert_eq!(facts.roots[0].shape, 8);
}

#[test]
fn a_text_vertex_holds_its_admitted_point() {
    let table = |point: &str| {
        format!(
                "CASCADE Topology V1, (c) Matra-Datavision\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nVe 0.001 {point} 0 0 1001000 *\n+1 0 *"
            )
    };
    let facts = test_parse_text(table("1 -2.5 3").as_bytes())
        .expect("vertex table")
        .0;
    let TextTShapeGeometry::Vertex { point, .. } = facts.tshapes[0].geometry else {
        panic!("expected vertex geometry")
    };
    assert_eq!(point, Point3::new(1.0, -2.5, 3.0));
    let error = test_parse_text(table("1 inf 3").as_bytes()).expect_err("non-finite vertex");
    assert!(
        error
            .to_string()
            .contains("non-finite vertex point in text B-rep Curves table"),
        "{error}"
    );
}

#[test]
fn rejects_oversized_and_out_of_order_text_tables() {
    let oversized = b"CASCADE Topology V1, (c) Matra-Datavision\nLocations 1000001\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    assert!(test_parse_text(oversized)
        .expect_err("oversized table")
        .to_string()
        .contains("count exceeds remaining input"));

    let out_of_order = b"CASCADE Topology V1, (c) Matra-Datavision\nCurve2ds 0\nLocations 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 0\n*";
    assert!(test_parse_text(out_of_order)
        .expect_err("out-of-order table")
        .to_string()
        .contains("out of order"));
}

#[test]
fn text_header_is_recognized_in_the_prologue_once() {
    let header = "CASCADE Topology V1, (c) Matra-Datavision";
    let sections = "Locations 0\r\nCurve2ds 0\tCurves 0 Polygon3D 0 PolygonOnTriangulations 0 Surfaces 0 Triangulations 0 TShapes 0 *";
    let text = format!("DBRep_DrawableShape\n{header}\r\n{sections}");
    test_parse_text(text.as_bytes()).expect("mixed whitespace");
    let mixed = format!("CASCADE Topology V3, (c) Open Cascade\n{text}");
    assert!(test_parse_text(mixed.as_bytes())
        .unwrap_err()
        .to_string()
        .contains("multiple topology headers"));
    assert!(test_parse_text(format!("{text}\n{header}").as_bytes()).is_err());
}

#[test]
pub(crate) fn transfers_recursive_exact_parameter_curve_geometry() {
    let source = crate::TextCurve2d::Offset {
        distance: FiniteReal::new(0.25).unwrap(),
        basis: super::NestedCurve2d::try_new(crate::TextCurve2d::Trimmed {
            parameter_range: [
                FiniteReal::new(0.0).unwrap(),
                FiniteReal::new(std::f64::consts::PI).unwrap(),
            ],
            basis: super::NestedCurve2d::try_new(crate::TextCurve2d::Circle {
                center: cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    1.0, 2.0,
                ))
                .unwrap(),
                x_axis: cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    1.0, 0.0,
                ))
                .unwrap(),
                y_axis: cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                    0.0, 1.0,
                ))
                .unwrap(),
                radius: FiniteReal::new(3.0).unwrap(),
            })
            .expect("one inline basis is admitted"),
        })
        .expect("two inline bases are admitted"),
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("test decode context");
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Offset(offset_pcurve) =
        crate::topology_transfer::pcurve_geometry(&ctx, &source)
            .expect("recursive pcurve lanes pair")
            .expect("valid recursive pcurve")
    else {
        panic!("expected offset pcurve");
    };
    let distance = offset_pcurve.distance();
    let basis = offset_pcurve.basis();
    assert_eq!(distance.get(), 0.25);
    assert!(
        matches!(basis, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Trimmed(trimmed_pcurve)
        if {
            let basis = trimmed_pcurve.basis();
            matches!(basis, cadmpeg_ir::geometry::pcurve::PcurveGeometry::Circle(circle_pcurve)
                    if { circle_pcurve.radius().get() == 3.0 })
        })
    );
}

#[test]
fn transfers_zero_radius_brep_circles_as_degenerate_curves() {
    let center = cadmpeg_ir::math::Point3::new(1.0, 2.0, 3.0);
    let curve = crate::TextCurve::Circle {
        center: FinitePoint3::new(center).unwrap(),
        axis: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        ref_direction: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        radius: FiniteReal::ZERO,
    };
    let association = cadmpeg_ir::SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("fcstd"),
        cadmpeg_core::text::NonBlankString::new("object").expect("nonempty source identity"),
    );
    let mut transfer = crate::CurveTransfer::default();

    let index = with_default_context(|ctx| {
        crate::append_text_curve(
            ctx,
            &curve,
            cadmpeg_ir::ids::CurveId::mint("fcstd:test:curve#1").expect("identity grammar"),
            &association,
            &test_profile(),
            &mut transfer,
        )
    })
    .unwrap();
    let geometry = &transfer.curves[index].geometry;

    assert_eq!(
        geometry,
        &cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(center).unwrap()
        ))
    );
}

#[test]
fn transfers_occt_revolution_surface_parameter_order() {
    let surface = crate::TextSurface::Revolution {
        axis_origin: FinitePoint3::ZERO,
        axis_direction: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        directrix: super::NestedCurve::try_new(crate::TextCurve::Circle {
            center: FinitePoint3::new(cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0)).unwrap(),
            axis: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            ref_direction: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0))
                .unwrap(),
            radius: FiniteReal::ONE,
        })
        .expect("one inline directrix is admitted"),
    };
    let association = cadmpeg_ir::SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("fcstd"),
        cadmpeg_core::text::NonBlankString::new("fcstd:native:object#Surface")
            .expect("nonempty source identity"),
    );
    let mut curves = crate::CurveTransfer::default();
    let mut surfaces = crate::SurfaceTransfer::default();
    with_default_context(|ctx| {
        crate::append_text_surface(
            ctx,
            &surface,
            cadmpeg_ir::ids::SurfaceId::mint("fcstd:model:surface#revolution")
                .expect("identity grammar"),
            &association,
            &test_profile(),
            &mut curves,
            &mut surfaces,
        )
    })
    .unwrap();
    assert!(match surfaces.procedural[0].1.definition() {
        cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::Revolution(
            matched_payload,
        ) => matches!((matched_payload.transposed(),), (true,)),
        _ => false,
    });
}

#[test]
fn transfers_a_signed_cone_half_angle_without_moving_the_frame() {
    let surface = crate::TextSurface::Cone {
        origin: FinitePoint3::ZERO,
        axis: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)).unwrap(),
        ref_direction: FiniteVector3::new(cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)).unwrap(),
        radius: FiniteReal::new(5.0).unwrap(),
        half_angle: FiniteReal::new(-0.715_584_993_317_674_8).unwrap(),
        u_reversed: false,
    };
    let association = cadmpeg_ir::SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("fcstd"),
        cadmpeg_core::text::NonBlankString::new("fcstd:native:object#Surface")
            .expect("nonempty source identity"),
    );
    let mut curves = crate::CurveTransfer::default();
    let mut surfaces = crate::SurfaceTransfer::default();
    let index = with_default_context(|ctx| {
        crate::append_text_surface(
            ctx,
            &surface,
            cadmpeg_ir::ids::SurfaceId::mint("fcstd:model:surface#cone").expect("identity grammar"),
            &association,
            &test_profile(),
            &mut curves,
            &mut surfaces,
        )
    })
    .expect("a signed half angle is a b-rep cone the reader admits");
    let geometry = &surfaces.surfaces[index].geometry;
    assert!(matches!(
        geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone))
        if {
            let axis = *cone.frame().axis().as_raw();
            cone.half_angle().get() == -0.715_584_993_317_674_8
                && cone.radius().get() == 5.0
                && (axis.x, axis.y, axis.z) == (0.0, 0.0, -1.0)
        }
    ));
}

#[test]
fn numerical_seventh_periodic_knots_keep_finite_exterior_knots() {
    let (knots, padding) = normalize_periodic_knots(
        vec![-1e308, -9e307, 9e307, 1e308]
            .into_iter()
            .map(|value| FiniteReal::new(value).unwrap())
            .collect(),
        1,
        true,
    )
    .unwrap();
    assert_eq!(padding, 1);
    assert!((knots[0].get() / 1e308 + 1.1).abs() <= 4.0 * f64::EPSILON);
    assert!((knots[5].get() / 1e308 - 1.1).abs() <= 4.0 * f64::EPSILON);
    assert!(normalize_periodic_knots(
        vec![-1e308, 0.0, 1e308]
            .into_iter()
            .map(|value| FiniteReal::new(value).unwrap())
            .collect(),
        1,
        true
    )
    .is_err());
}

#[test]
fn sketch_bspline_brep_periodic_count_relation() {
    let curve = "7 0 1 2 4 5 -10 -10 0 10 -10 0 10 10 0 -10 10 0 0 1 1 1 2 1 3 1 4 1";
    let input = text_brep(curve, 1, "", 0);
    let facts = test_parse_text(input.as_bytes()).unwrap().0;
    let TextCurve::Nurbs(curve) = &facts.curves[0] else {
        panic!("periodic B-spline curve");
    };
    assert_eq!(curve.degree(), 2);
    assert!(curve.periodic());
    assert_eq!(curve.control_points().len(), 6);
    assert_eq!(
        curve.knots().as_slice(),
        [-2.0, -1.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );
    assert!(test_parse_text(input.replace("2 1 3 1 4 1", "2 2 3 1 4 1").as_bytes()).is_err());
}

fn binary_bspline_curve_bytes(degree: u16, poles: &[[f64; 3]], knots: &[(f64, i32)]) -> Vec<u8> {
    let mut bytes = vec![7_u8, 0_u8, 0_u8];
    bytes.extend_from_slice(&degree.to_le_bytes());
    bytes.extend_from_slice(&i32::try_from(poles.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(&i32::try_from(knots.len()).unwrap().to_le_bytes());
    for pole in poles {
        for coord in pole {
            bytes.extend_from_slice(&coord.to_le_bytes());
        }
    }
    for (knot, mult) in knots {
        bytes.extend_from_slice(&knot.to_le_bytes());
        bytes.extend_from_slice(&mult.to_le_bytes());
    }
    bytes
}

#[test]
fn binary_bspline_refuses_knot_multiplicity_above_degree_plus_one() {
    let bytes = binary_bspline_curve_bytes(
        2,
        &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        &[(0.0, 4), (1.0, 2)],
    );
    let mut cursor = BinaryCursor::new(&bytes);
    let error = read_curve(&mut cursor, 0, 1).expect_err("multiplicity 4 exceeds degree + 1");
    assert!(matches!(error, CodecError::Malformed(_)), "{error:?}");
}

#[test]
fn text_and_binary_bspline_treat_degree_70_alike() {
    use std::fmt::Write;
    let poles = (0..71)
        .map(|i| [f64::from(i), 0.0, 0.0])
        .collect::<Vec<_>>();
    let bin = binary_bspline_curve_bytes(70, &poles, &[(0.0, 71), (1.0, 71)]);
    let mut text = String::from("7 0 0 70 71 2");
    for pole in &poles {
        write!(text, " {} {} {}", pole[0], pole[1], pole[2]).unwrap();
    }
    text.push_str(" 0 71 1 71");
    let text_res = read_curve(&mut TextLexer::new(&text), 0, 1);
    let bin_res = read_curve(&mut BinaryCursor::new(&bin), 0, 1);
    assert_eq!(
        text_res.is_ok(),
        bin_res.is_ok(),
        "text={text_res:?}, bin={bin_res:?}"
    );
}

#[test]
fn binary_pcurve_with_surplus_knots_drops_only_the_pcurve() {
    let mut bytes = vec![7_u8, 0_u8, 0_u8];
    bytes.extend_from_slice(&1_u16.to_le_bytes());
    bytes.extend_from_slice(&2_i32.to_le_bytes());
    let knot_count = 600_000_i32;
    bytes.extend_from_slice(&knot_count.to_le_bytes());
    for coord in [0.0_f64, 0.0, 1.0, 0.0] {
        bytes.extend_from_slice(&coord.to_le_bytes());
    }
    for i in 0..knot_count {
        bytes.extend_from_slice(&f64::from(i).to_le_bytes());
        bytes.extend_from_slice(&2_i32.to_le_bytes());
    }
    let mut cursor = BinaryCursor::new(&bytes);
    let result = read_curve2d(&mut cursor, 0, 1);
    assert!(
        result.is_ok(),
        "binary pcurve should read like text: {result:?}"
    );
}

#[test]
fn topology_version_try_from_enforces_form_range() {
    use crate::{BinaryTopologyVersion, TextTopologyVersion};
    assert_eq!(
        TextTopologyVersion::try_from(0),
        Err("text topology_version must be in 1..=3".to_owned())
    );
    assert_eq!(
        TextTopologyVersion::try_from(1),
        Ok(TextTopologyVersion::V1)
    );
    assert_eq!(
        TextTopologyVersion::try_from(3),
        Ok(TextTopologyVersion::V3)
    );
    assert_eq!(
        TextTopologyVersion::try_from(4),
        Err("text topology_version must be in 1..=3".to_owned())
    );
    assert_eq!(
        BinaryTopologyVersion::try_from(0),
        Err("binary topology_version must be in 1..=4".to_owned())
    );
    assert_eq!(
        BinaryTopologyVersion::try_from(1),
        Ok(BinaryTopologyVersion::V1)
    );
    assert_eq!(
        BinaryTopologyVersion::try_from(4),
        Ok(BinaryTopologyVersion::V4)
    );
    assert_eq!(
        BinaryTopologyVersion::try_from(5),
        Err("binary topology_version must be in 1..=4".to_owned())
    );
}

#[test]
fn text_surface_kind_300_is_not_implemented_like_kind_200() {
    let res_200 = read_surface(&mut TextLexer::new("200"), 0, 1);
    let res_300 = read_surface(&mut TextLexer::new("300"), 0, 1);
    assert!(
        matches!(res_200, Err(CodecError::NotImplemented(_))),
        "{res_200:?}"
    );
    assert!(
        matches!(res_300, Err(CodecError::NotImplemented(_))),
        "{res_300:?}"
    );
}

#[test]
fn periodic_knot_padding_checks_multiplicity_and_endpoints() {
    let knots = |values: &[f64]| {
        values
            .iter()
            .map(|&v| FiniteReal::new(v).expect("finite knot"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        periodic_knot_padding(&knots(&[0.0, 1.0, 2.0]), 3).expect("valid periodic knots"),
        3
    );
    assert_eq!(
        periodic_knot_padding(&knots(&[0.0, 0.0, 1.0, 2.0, 2.0]), 3).expect("valid periodic knots"),
        2
    );
    assert!(matches!(
        periodic_knot_padding(&[], 3),
        Err(CodecError::Malformed(_))
    ));
    assert!(matches!(
        periodic_knot_padding(&knots(&[0.0, 0.0, 1.0, 1.0]), 1),
        Err(CodecError::Malformed(_))
    ));
    assert!(matches!(
        periodic_knot_padding(&knots(&[0.0, 0.0, 1.0, 2.0]), 3),
        Err(CodecError::Malformed(_))
    ));
    assert!(matches!(
        periodic_knot_padding(&knots(&[1.0, 1.0]), 3),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn detect_binary_header_handles_trailing_and_boundary_edges() {
    assert_eq!(detect_binary_header(b"\n\n"), None);
    assert_eq!(detect_binary_header(b"  \r\n\t"), None);
    assert_eq!(detect_binary_header(b"Open CASCADE Topology V4"), Some(4));
    assert_eq!(
        detect_binary_header(b"\n  Open CASCADE Topology V1 (comment)"),
        Some(1)
    );
    assert_eq!(
        detect_binary_header(b"Open CASCADE Topology V4\r\n"),
        Some(4)
    );
    assert_eq!(detect_binary_header(b"Open CASCADE Topology V4X"), None);
    assert_eq!(detect_binary_header(b"Open CASCADE Topology V0"), None);
    assert_eq!(detect_binary_header(b"Open CASCADE Topology V5"), None);
    assert_eq!(detect_binary_header(b"Open CASCADE Topology V/"), None);
}

#[test]
fn read_shape_use_rejects_zero_and_out_of_range_offsets() {
    struct StubSource {
        oriented: Option<(TextOrientation, usize)>,
        location: usize,
    }

    impl StubSource {
        fn unexpected() -> CodecError {
            CodecError::Malformed("unexpected stub call".into())
        }
    }

    impl RecordSource for StubSource {
        const FORM: &'static str = "stub";

        fn elements(&mut self, _: &str, _: usize, _: usize) -> Result<usize, CodecError> {
            Err(Self::unexpected())
        }
        fn bounded(&self, _: &str, _: usize, _: usize) -> Result<(), CodecError> {
            Err(Self::unexpected())
        }
        fn real(&mut self, _: &str) -> Result<FiniteReal, CodecError> {
            Err(Self::unexpected())
        }
        fn flag(&mut self, _: &str) -> Result<bool, CodecError> {
            Err(Self::unexpected())
        }
        fn code(&mut self, _: &str) -> Result<u8, CodecError> {
            Err(Self::unexpected())
        }
        fn optional_index(&mut self, _: &str, _: usize) -> Result<usize, CodecError> {
            Ok(self.location)
        }
        fn degree(&mut self, _: &str) -> Result<u32, CodecError> {
            Err(Self::unexpected())
        }
        fn knot(&mut self) -> Result<(FiniteReal, usize), CodecError> {
            Err(Self::unexpected())
        }
        fn location_power(&mut self) -> Result<i64, CodecError> {
            Err(Self::unexpected())
        }
        fn normal(&mut self, _: &str) -> Result<FiniteVector3, CodecError> {
            Err(Self::unexpected())
        }
        fn polygon_marker(&mut self) -> Result<(), CodecError> {
            Err(Self::unexpected())
        }
        fn shape_kind(&mut self) -> Result<TextShapeKind, CodecError> {
            Err(Self::unexpected())
        }
        fn point_representation(&mut self) -> Result<Option<(u8, FiniteReal)>, CodecError> {
            Err(Self::unexpected())
        }
        fn continuity(&mut self) -> Result<String, CodecError> {
            Err(Self::unexpected())
        }
        fn seam_curve(&mut self, _: &str, _: usize) -> Result<(usize, String), CodecError> {
            Err(Self::unexpected())
        }
        fn face_triangulation(&mut self) -> Result<bool, CodecError> {
            Err(Self::unexpected())
        }
        fn shape_flags(&mut self) -> Result<[bool; 7], CodecError> {
            Err(Self::unexpected())
        }
        fn oriented_shape(
            &mut self,
            _: usize,
        ) -> Result<Option<(TextOrientation, usize)>, CodecError> {
            Ok(self.oriented)
        }
    }

    let max_rows = TableRows {
        tshapes: usize::MAX,
        ..TableRows::default()
    };
    let mut zero_offset = StubSource {
        oriented: Some((TextOrientation::Forward, 0)),
        location: 0,
    };
    assert!(matches!(
        read_shape_use(&mut zero_offset, &max_rows),
        Err(CodecError::Malformed(_))
    ));

    let mut max_first = StubSource {
        oriented: Some((TextOrientation::Reversed, 1)),
        location: 0,
    };
    assert_eq!(
        read_shape_use(&mut max_first, &max_rows)
            .expect("valid offset at usize::MAX")
            .expect("present")
            .shape,
        usize::MAX
    );

    let small_rows = TableRows {
        tshapes: 3,
        ..TableRows::default()
    };
    let mut too_large = StubSource {
        oriented: Some((TextOrientation::Forward, 4)),
        location: 0,
    };
    assert!(matches!(
        read_shape_use(&mut too_large, &small_rows),
        Err(CodecError::Malformed(_))
    ));

    let mut first = StubSource {
        oriented: Some((TextOrientation::Forward, 3)),
        location: 0,
    };
    assert_eq!(
        read_shape_use(&mut first, &small_rows)
            .expect("valid first shape")
            .expect("present")
            .shape,
        1
    );

    let mut end = StubSource {
        oriented: None,
        location: 0,
    };
    assert_eq!(read_shape_use(&mut end, &small_rows).expect("end"), None);
}

#[test]
fn plain_decimal_fast_path_is_bit_equal_and_falls_back_cleanly() {
    use crate::record_source::{parse_plain_decimal, RecordSource, TextLexer};

    let fast_cases = [
        "0",
        "-0",
        "0.000000000000000",
        "0.00000000000000000",
        "-0.00000000000000000",
        "1.000000000000000",
        "1.00000000000000000",
        "-1.00000000000000000",
        "0.000000100000000",
        "0.00000000000000022",
        "-0.00000000000000022",
        "0.199999999999989",
        "0.200000000000003",
        "123456789012345",
        "123456789012345.00000000000000000",
        "10.050000000000000",
        "0.0000000000000000000001",
        "1.00000000000000000000000000",
        "000010.000000000000000",
        "0.",
        "-0.",
        ".5",
        "-.5",
    ];
    for text in fast_cases {
        let expected: f64 = text.parse().expect("valid reference float");
        let (actual, len) = parse_plain_decimal(text.as_bytes())
            .unwrap_or_else(|| panic!("expected fast path for {text:?}"));
        assert_eq!(len, text.len(), "consumed length for {text:?}");
        assert_eq!(
            actual.to_bits(),
            expected.to_bits(),
            "bit mismatch for {text:?}: {actual:?} vs {expected:?}"
        );

        let with_tail = format!("{text}\trest");
        let mut lexer = TextLexer::new(&with_tail);
        let read = lexer.real("value").expect("lexer real").get();
        assert_eq!(
            read.to_bits(),
            expected.to_bits(),
            "lexer mismatch for {text:?}"
        );
        assert!(!lexer.is_empty());
    }

    let fallback_cases = [
        "",
        ".",
        "-.",
        "+1.0",
        "1.2e3",
        "1.2E-3",
        "inf",
        "-inf",
        "nan",
        "1.2.3",
        "-29.99999999999965183",
        "1234567890123456",
        "10000000000000000.0",
        "0.00000000000000000000001",
        "1.5\u{00a0}",
    ];
    for text in fallback_cases {
        assert_eq!(
            parse_plain_decimal(text.as_bytes()),
            None,
            "expected fallback for {text:?}"
        );
    }

    let mut lexer = TextLexer::new("-29.99999999999965183 0.00000000000000000");
    assert_eq!(
        lexer.real("a").expect("fallback finite").get().to_bits(),
        "-29.99999999999965183"
            .parse::<f64>()
            .expect("valid reference float")
            .to_bits()
    );
    assert_eq!(
        lexer.real("b").expect("fast zero").get().to_bits(),
        0.0_f64.to_bits()
    );
}
