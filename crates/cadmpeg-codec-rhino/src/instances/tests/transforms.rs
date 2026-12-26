// SPDX-License-Identifier: Apache-2.0
use crate::chunks::ArchiveVersion;
use crate::loss::RhinoLossCode;
use crate::test_support::test_dump as bytes;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;
use std::io::Cursor;

pub(super) fn object(kind: i64, class: [u8; 16], id: [u8; 16], payload: &[u8]) -> Vec<u8> {
    let archive = ArchiveVersion::V8;
    let mut attributes = bytes::tagged_attributes(&[], 0);
    attributes[1..17].copy_from_slice(&id);
    let body = [
        bytes::short_chunk(archive, 0x8200_0071, kind),
        bytes::class_wrapper(archive, class, payload),
        bytes::crc_chunk(archive, 0x0200_8072, &attributes),
        bytes::short_chunk(archive, 0x8200_007f, 0),
    ]
    .concat();
    bytes::nested_crc_chunk(archive, 0x2000_8070, &body)
}

fn document(transforms: &[[[f64; 4]; 4]]) -> Vec<u8> {
    let archive = ArchiveVersion::V8;
    let definition = bytes::definition_record(
        archive,
        &bytes::v6_definition_payload(archive, [0x51; 16], &[[0x61; 16]], 1, false, false),
    );
    let mut objects = vec![object(
        1,
        bytes::POINT_CLASS,
        [0x61; 16],
        &bytes::point_payload([1.0, 2.0, 3.0]),
    )];
    for (index, rows) in transforms.iter().enumerate() {
        objects.push(object(
            0x1000,
            bytes::INSTANCE_REFERENCE_CLASS,
            [0x70 + u8::try_from(index).unwrap(); 16],
            &bytes::instance_reference_payload([0x51; 16], *rows),
        ));
    }
    bytes::minimal_document(
        "80",
        &[
            bytes::table(archive, 0x1000_0014, &[]),
            bytes::table(archive, 0x1000_0015, &[bytes::units_record(archive, 2)]),
            bytes::table(archive, 0x1000_0021, &[definition]),
            bytes::table(archive, 0x1000_0013, &objects),
        ],
    )
}

#[test]
fn extreme_finite_instance_transforms_keep_native_occurrences_and_geometry() {
    for exponent in [-800, -600, 0, 600, 800] {
        let scale = 2.0_f64.powi(exponent);
        let rows = [
            [scale, 0.0, 0.0, 0.0],
            [0.0, scale, 0.0, 0.0],
            [0.0, 0.0, scale, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let source = document(&[rows]);
        let decoded = crate::RhinoCodec
            .decode(&mut Cursor::new(&source), &DecodeOptions::default())
            .unwrap();
        assert!(
            !decoded.report().losses.iter().any(|loss| [
                cadmpeg_ir::unknown::part::record_unreadable_kind(),
                RhinoLossCode::IntegrityFailure.kind()
            ]
            .contains(&loss.code)),
            "exponent {exponent}: {:?}",
            decoded.report().losses
        );
        let reread = CadIr::from_json(&json::to_string(decoded.ir()).unwrap()).unwrap();
        for ir in [decoded.ir(), &reread] {
            assert_eq!(ir.geometry.points.len(), 1, "exponent {exponent}");
            assert_eq!(
                ir.geometry.points[0].position().get(),
                Point3::new(scale, 2.0 * scale, 3.0 * scale)
            );
            let native = json::to_value(ir.native.namespace_any("rhino").unwrap()).unwrap();
            let occurrences = native["product_occurrences"].as_array().unwrap();
            assert_eq!(occurrences.len(), 1);
            assert_eq!(occurrences[0]["transform_units"], "millimeter");
            assert_eq!(occurrences[0]["transform"], json::to_value(rows).unwrap());
        }
    }
}

#[test]
fn invalid_instance_inverse_is_located_and_later_reference_survives() {
    for invalid in [
        [
            [0.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        [
            [f64::from_bits(1), 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        [
            [0.5, 0.0, 0.0, f64::MAX],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
    ] {
        let source = document(&[invalid, Transform::identity().rows()]);
        let scan = crate::container::scan_owned(source.clone()).unwrap();
        let offset = cadmpeg_core::decode::u64_from_index(scan.objects[1].range().start);
        let decoded = crate::RhinoCodec
            .decode(&mut Cursor::new(&source), &DecodeOptions::default())
            .unwrap();
        let losses: Vec<_> = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .collect();
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code,
            cadmpeg_ir::unknown::part::record_undecoded_kind()
        );
        assert_eq!(losses[0].provenance.as_ref().unwrap().offset, offset);
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::IntegrityFailure.kind()));
        let ir = CadIr::from_json(&json::to_string(decoded.ir()).unwrap()).unwrap();
        assert_eq!(ir.geometry.points.len(), 1);
        assert_eq!(
            ir.geometry.points[0].position().get(),
            Point3::new(1.0, 2.0, 3.0)
        );
        let native = json::to_value(ir.native.namespace_any("rhino").unwrap()).unwrap();
        assert_eq!(native["product_occurrences"].as_array().unwrap().len(), 1);
        assert_eq!(
            native["product_occurrences"][0]["source_uuid"],
            "71717171-7171-7171-7171-717171717171"
        );
    }
}

#[test]
fn source_instance_world_placement_is_applied_once() {
    let cases = [
        (Transform::identity().rows(), Point3::new(1.0, 2.0, 3.0)),
        (
            [
                [1.0, 0.0, 0.0, 10.0],
                [0.0, 1.0, 0.0, 20.0],
                [0.0, 0.0, 1.0, 30.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            Point3::new(11.0, 22.0, 33.0),
        ),
        (
            [
                [0.0, -1.0, 0.0, 10.0],
                [1.0, 0.0, 0.0, 20.0],
                [0.0, 0.0, 1.0, 30.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            Point3::new(8.0, 21.0, 33.0),
        ),
    ];
    for (rows, expected) in cases {
        let source = document(&[rows]);
        let decoded = crate::RhinoCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert!(!decoded.report().losses.iter().any(|loss| [
            RhinoLossCode::IntegrityFailure.kind(),
            cadmpeg_ir::unknown::part::record_unreadable_kind()
        ]
        .contains(&loss.code)));
        let reread = CadIr::from_json(&json::to_string(decoded.ir()).unwrap()).unwrap();
        for ir in [decoded.ir(), &reread] {
            assert_eq!(ir.geometry.bodies.len(), 1);
            assert_eq!(ir.geometry.points.len(), 1);
            let point = ir.geometry.points[0].position().get();
            let body = ir.geometry.bodies.first().unwrap();
            let world = body.transform.unwrap_or_default().apply_point(point);
            assert_eq!(
                world.map(cadmpeg_ir::units::FinitePoint3::get),
                Some(expected)
            );
        }
    }
}

/// A placed face has its pcurves on its edges, its normal out of its body, and
/// its loops counterclockwise about that normal.
#[test]
fn an_instance_of_a_capped_extrusion_keeps_its_pcurves_and_its_outside() {
    use super::support::{install_definitions, static_definition};
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::decode::{curve_point_solved, pcurve_uv, surface_point_solved};
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
    use cadmpeg_ir::math::{Point2, Vector3};
    use cadmpeg_ir::topology::Sense;

    const STEPS: u32 = 16;
    let archive = ArchiveVersion::V5;
    let member = [0x54; 16];
    let definition = [0x65; 16];
    for (name, linear) in [
        (
            "rigid",
            [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        ),
        (
            "mirror",
            [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        ),
        ("scale", [[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 2.0]]),
        (
            "sheared mirror",
            [[1.0, 0.5, 0.0], [0.0, 3.0, 0.25], [0.0, 0.0, -1.0]],
        ),
    ] {
        let [x, y, z] = linear;
        let rows = [
            [x[0], x[1], x[2], 5.0],
            [y[0], y[1], y[2], -7.0],
            [z[0], z[1], z[2], 11.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut scan = bytes::scan_with_objects(&[
            bytes::object_record_with_payload(
                archive,
                0x10,
                crate::test_support::test_archive::EXTRUSION_CLASS,
                &crate::extrusion::tests::capped_payload_with_up([0.0, 1.0, 0.0]),
            ),
            bytes::object_record_with_payload(
                archive,
                0x1000,
                bytes::INSTANCE_REFERENCE_CLASS,
                &bytes::instance_reference_payload(definition, rows),
            ),
        ]);
        bytes::set_identity(&mut scan, 0, member, "extrusion", None, true);
        bytes::set_identity(&mut scan, 1, [0x76; 16], "reference", None, true);
        install_definitions(&mut scan, vec![static_definition(definition, &[member])]);
        let result = crate::decode::decode_for_test(&scan);
        let geometry = &result.ir().geometry;

        let mut caps = Vec::new();
        for face in &geometry.faces {
            let surface = geometry
                .surfaces
                .iter()
                .find(|surface| surface.id == face.surface)
                .and_then(|surface| surface.geometry.solved())
                .expect("a solved cap");
            let SolvedSurfaceGeometry::Plane(plane) = surface else {
                panic!("{name}: a cap is a plane");
            };
            let side = match face.sense {
                Sense::Forward => 1.0,
                Sense::Reversed => -1.0,
            };
            caps.push((
                plane.origin().get(),
                plane.frame().axis().as_raw().scale(side),
            ));
            for coedge in &geometry.coedges {
                if !face.loops.stated().any(|id| *id == coedge.owner_loop) {
                    continue;
                }
                let use_ = &coedge.pcurves[0];
                let pcurve = geometry
                    .pcurves
                    .iter()
                    .find(|pcurve| pcurve.id == use_.pcurve)
                    .expect("a pcurve");
                let edge = geometry
                    .edges
                    .iter()
                    .find(|edge| edge.id == coedge.edge)
                    .expect("an edge");
                let curve = geometry
                    .curves
                    .iter()
                    .find(|curve| Some(&curve.id) == edge.curve())
                    .and_then(|curve| curve.geometry.solved())
                    .expect("a solved edge curve");
                let [start, end] = use_.parameter_range.map_or_else(
                    || pcurve.parameter_range().expect("a pcurve range").get(),
                    cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange::endpoints,
                );
                assert_eq!(
                    start < end,
                    coedge.sense == Sense::Forward,
                    "{name}: a use runs along its coedge"
                );
                let track: Vec<Point2> = (0..=STEPS)
                    .map(|step| {
                        let at = start + (end - start) * f64::from(step) / f64::from(STEPS);
                        let uv = pcurve_uv(EvaluationAdmission::Standard, &pcurve.geometry, at)
                            .expect("a pcurve point")
                            .get();
                        let on_surface = surface_point_solved(
                            EvaluationAdmission::Standard,
                            surface,
                            uv.u,
                            uv.v,
                        )
                        .expect("a surface point");
                        let on_curve = curve_point_solved(EvaluationAdmission::Standard, curve, at)
                            .expect("a curve point");
                        let gap = on_surface.distance(on_curve.get());
                        assert!(gap < 1.0e-12, "{name}: {gap} between a pcurve and its edge");
                        uv
                    })
                    .collect();
                let area: f64 = track
                    .windows(2)
                    .map(|pair| pair[0].u * pair[1].v - pair[1].u * pair[0].v)
                    .sum();
                assert!(area * side > 0.0, "{name}: a loop runs clockwise");
            }
        }
        let [(first, below), (second, above)] = caps[..] else {
            panic!("{name}: two caps");
        };
        let through: Vector3 = second.vector_from(first);
        assert!(
            through.dot(above) > 0.0 && through.dot(below) < 0.0,
            "{name}"
        );
    }
}
