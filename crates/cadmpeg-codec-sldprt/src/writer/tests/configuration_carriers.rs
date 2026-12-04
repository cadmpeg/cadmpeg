// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use cadmpeg_ir::units::FinitePoint3;

use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::container;
use crate::test_support::appearance::sldprt_with_body_and_material;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::history::sldprt_with_body_and_history;
use crate::test_support::history::sldprt_with_body_and_resolved_features;
use crate::test_support::ir::translate_model_x;
use crate::test_support::native::sldprt_native;
use crate::test_support::native::update_sldprt_native;
use crate::test_support::parasolid::closed_cylinder_body;
use crate::test_support::parasolid::count_entity51_family;
use crate::test_support::parasolid::entity51;
use crate::test_support::parasolid::entity53_color;
use crate::test_support::parasolid::face_color_definition;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::owned_triangle_with_kind;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::sphere_patch_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::FACE_COLOR_DEFINITION_ID;
use crate::SldprtCodec;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};

const EPS_COORD: f64 = 1.0e-9;

const EPS_COLOR_COMPONENT: f64 = 1.0e-6;

fn strip_names(topology: &mut cadmpeg_ir::document::Topology) {
    topology.bodies.iter_mut().for_each(|body| body.name = None);
    topology.faces.iter_mut().for_each(|face| face.name = None);
}

fn unnamed_cube() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    strip_names(&mut ir.geometry);
    ir.geometry
        .edges
        .iter_mut()
        .for_each(|edge| edge.set_param_range(None));
    ir
}

/// A part with two configurations, each with its own partition, the second
/// active.
fn two_configuration_part() -> Vec<u8> {
    let mut source = outer_header();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Config 0" SourceIndex="0"/><Configuration Name="Config 1" SourceIndex="1"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks><swModel swConfigurationName="Config 1"/></swSolidWorks>"#,
    ));
    for index in 0..2 {
        source.extend(make_block(
            0x20,
            &format!("Contents/Config-{index}-Partition"),
            &parasolid_with_body("partition body", "SCH_SW_33103_11000", &triangle_body()),
        ));
    }
    source
}

/// Reconstruct the writer's configuration reading from the native records and design.
fn configuration_read(
    ir: &cadmpeg_ir::CadIr,
) -> Vec<crate::design_read::configurations::Configuration> {
    let native = crate::test_support::native::sldprt_native(ir);
    let mut configurations =
        crate::design_read::configurations::read(&native.feature_histories).unwrap();
    let active = ir.design.scopes[0].active_configuration.as_ref().unwrap();
    let current = configurations
        .iter_mut()
        .find(|configuration| &configuration.id == active)
        .unwrap();
    current.active = true;
    current.bodies = Some(
        ir.geometry
            .bodies
            .iter()
            .map(|body| body.id.clone())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap(),
    );
    configurations
}

#[test]
fn geometry_edit_replaces_each_generated_configuration_partition() {
    let source = two_configuration_part();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let point = decoded.ir().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            point.x,
            point.y,
            point.z + 1.0,
        ))
        .unwrap(),
    );
    let mut output = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut output,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&output);
    for index in 0..2 {
        let section = format!("Contents/Config-{index}-Partition");
        assert_eq!(
            scan.blocks
                .iter()
                .filter(|block| block.section.name() == Some(section.as_str()))
                .count(),
            1,
            "{section} must have one partition"
        );
    }
    let selected = container::select_active_parasolid_site(&scan).expect("unique active solid");
    assert_eq!(selected.name(), "Contents/Config-1-Partition");
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    let scope = &regenerated.ir().design.scopes[0];
    assert!(scope
        .active_configuration
        .as_ref()
        .is_some_and(|active| regenerated
            .ir()
            .design
            .configurations
            .iter()
            .any(|configuration| &configuration.id == active)));
}

#[test]
fn retained_utf16_document_envelope_uses_the_shared_recognizer_and_patcher() {
    let xml =
        r#"<swSolidWorks swVersion="34000"><swModel swConfigurationName="Old"/></swSolidWorks>"#;
    let mut payload = vec![0xff, 0xfe];
    for unit in xml.encode_utf16() {
        payload.extend_from_slice(&unit.to_le_bytes());
    }

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let read = |bytes: &[u8]| container::first_solidworks_envelope(&ctx, [bytes]).unwrap();
    assert!(read(&payload).is_some());
    let patched =
        with_ctx(|ctx| super::super::patch_active_configuration_xml(ctx, &payload, "New"))
            .unwrap()
            .unwrap()
            .expect("the UTF-16 envelope is recognized");
    let envelope = read(&patched).expect("the rewritten envelope remains recognizable");
    assert_eq!(envelope.sw_version.as_deref(), Some("34000"));
    assert_eq!(envelope.configuration_name.as_deref(), Some("New"));
}

#[test]
fn semantic_writer_round_trips_active_configuration() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Configuration Name="Default"/><Configuration Name="Manufacturing &amp; QA"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x43,
        "Contents/SolidWorks",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="34000"><swModel swName="Part" swConfigurationName="Default"/></swSolidWorks>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let configurations = &decoded.ir().design.configurations;
    assert_eq!(
        decoded.ir().design.scopes[0].active_configuration.as_ref(),
        Some(&configurations[0].id)
    );
    let configuration = configurations[1].id.clone();
    let scope = decoded.ir().design.scopes[0].definition.clone();
    decoded
        .ir_mut()
        .edit(&cadmpeg_ir::report::strictness::Strictness::default())
        .unwrap()
        .set_active_configuration(&scope, &configuration)
        .unwrap();
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert_eq!(
        regenerated.ir().design.scopes[0]
            .active_configuration
            .as_ref(),
        Some(&configuration)
    );
    assert_eq!(
        regenerated.ir().source.as_ref().unwrap().attributes["sw_configuration_name"],
        "Manufacturing & QA"
    );
}

#[test]
fn the_first_configuration_is_assumed_active_where_none_is() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(two_configuration_part()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut configurations = configuration_read(decoded.ir());
    configurations[1].active = false;
    let assumed = crate::writer::reduce::active_configuration(&mut configurations).unwrap();
    let first = &configurations[0];
    assert!(assumed.message.contains(first.id.as_str()));
    assert!(first.active);
}

#[test]
fn a_repeated_or_absent_configuration_source_index_is_assigned() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(two_configuration_part()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut configurations = configuration_read(decoded.ir());
    configurations[1].source_index = Some(0);
    let expected = format!("{} source index 0 repeats", configurations[1].id.as_str());
    let assigned = crate::writer::assign_configuration_indices(&mut configurations).unwrap();
    assert!(
        assigned.iter().any(|entry| entry.contains(&expected)),
        "{assigned:?}"
    );

    let mut configurations = configuration_read(decoded.ir());
    let vacated = configurations
        .iter()
        .position(|configuration| configuration.bodies.as_deref().is_some())
        .unwrap();
    let index = configurations[vacated].source_index.take();
    crate::writer::assign_configuration_indices(&mut configurations).unwrap();
    assert_eq!(configurations[vacated].source_index, index);
}

#[test]
fn empty_and_repeated_configuration_names_are_replaced() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(two_configuration_part()),
            &DecodeOptions::default(),
        )
        .unwrap();
    let assigned = |name: &str| {
        let mut configurations = configuration_read(decoded.ir());
        configurations[0].name = Some(name.to_owned());
        crate::writer::assign_configuration_indices(&mut configurations)
            .unwrap()
            .join("; ")
    };
    assert!(assigned("").contains(r#"name "" written as "Configuration 1""#));
    assert!(assigned("Config 1").contains(r#"name "Config 1" written as "Config 1 (2)""#));
}

#[test]
fn encoder_bakes_rigid_body_transform() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::transform::Transform;

    let mut ir = unnamed_cube();
    let original_point = ir.geometry.points[0].position().get();
    let original_normal = ir
        .geometry
        .surfaces
        .iter()
        .find_map(|surface| match surface.geometry {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
                if {
                    let normal = *plane_surface.frame().axis().as_raw();
                    normal.x == 1.0
                } =>
            {
                let normal = *plane_surface.frame().axis().as_raw();
                Some(normal)
            }
            _ => None,
        })
        .unwrap();
    ir.geometry.bodies[0].transform = Some(
        Transform::affine([
            [0.0, -1.0, 0.0, 10.0],
            [1.0, 0.0, 0.0, 20.0],
            [0.0, 0.0, 1.0, 30.0],
        ])
        .expect("affine transform"),
    );
    let expected_point = Point3::new(
        -original_point.y + 10.0,
        original_point.x + 20.0,
        original_point.z + 30.0,
    );
    let expected_normal = Vector3::new(-original_normal.y, original_normal.x, original_normal.z);

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(&ir, None),
        TargetRequest::Unnamed,
    )
    .and_then(|plan| plan.write_to(&mut encoded))
    .unwrap();
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(decoded.ir().geometry.points.iter().any(|point| {
        (point.position().get().x - expected_point.x).abs() < EPS_COORD
            && (point.position().get().y - expected_point.y).abs() < EPS_COORD
            && (point.position().get().z - expected_point.z).abs() < EPS_COORD
    }));
    assert!(decoded.ir().geometry.surfaces.iter().any(|surface| {
        matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface))
        if {
            let normal = plane_surface.frame().axis().as_raw();
            *normal == expected_normal
        })
    }));
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.transform.is_none()));
}

#[test]
fn semantic_writer_regenerates_modified_planar_brep() {
    let source = sldprt_with_body(&triangle_body());
    let mut cur = Cursor::new(source);
    let result = SldprtCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();
    let mut result = EditableDecodeResult::from(result);
    let moved = result.ir_mut().geometry.points[0].position().get();
    result.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x + 1.0,
            moved.y,
            moved.z,
        ))
        .expect("a finite position is a point"),
    );
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        result.ir(),
        result.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let mut regenerated = Cursor::new(encoded);
    let decoded = SldprtCodec
        .decode(&mut regenerated, &DecodeOptions::default())
        .unwrap();
    assert!(decoded
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.position().get().x == 1.0));
}

#[test]
fn semantic_writer_uses_schema_specific_face_families() {
    let solid = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut solid = EditableDecodeResult::from(solid);
    let moved = solid.ir_mut().geometry.points[0].position().get();
    solid.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let mut solid_bytes = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        solid.ir(),
        solid.source_fidelity(),
        &mut solid_bytes,
    )
    .unwrap();
    let solid_scan = crate::test_support::container::scan(&solid_bytes);
    let solid_payload = &solid_scan.blocks[0].payload;
    assert!(count_entity51_family(solid_payload, 2, 0x0013) >= 1);
    assert!(count_entity51_family(solid_payload, 1, 0x0015) >= 1);

    let sheet_body = owned_triangle_with_kind(0, 701, 0.0, 3);
    let sheet = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&sheet_body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut sheet = EditableDecodeResult::from(sheet);
    let moved = sheet.ir_mut().geometry.points[0].position().get();
    sheet.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let mut sheet_bytes = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        sheet.ir(),
        sheet.source_fidelity(),
        &mut sheet_bytes,
    )
    .unwrap();
    let sheet_scan = crate::test_support::container::scan(&sheet_bytes);
    let sheet_payload = &sheet_scan.blocks[0].payload;
    assert!(count_entity51_family(sheet_payload, 2, 0x0015) >= 1);
    assert!(count_entity51_family(sheet_payload, 1, 0x001f) >= 1);
}

#[test]
fn semantic_writer_preserves_outer_header() {
    let mut source = sldprt_with_body(&triangle_body());
    source[..4].copy_from_slice(&0x1234_5678u32.to_le_bytes());
    source[4..8].copy_from_slice(&7u32.to_be_bytes());
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();

    assert_eq!(
        u32::from_le_bytes(encoded[..4].try_into().unwrap()),
        0x1234_5678
    );
    assert_eq!(u32::from_be_bytes(encoded[4..8].try_into().unwrap()), 7);
}

#[test]
fn semantic_writer_regenerates_modified_analytic_breps() {
    for body in [closed_cylinder_body(), sphere_patch_body()] {
        let source = sldprt_with_body(&body);
        let mut cur = Cursor::new(source);
        let result = SldprtCodec
            .decode(&mut cur, &DecodeOptions::default())
            .unwrap();
        let mut result = EditableDecodeResult::from(result);
        translate_model_x(&mut result.ir_mut(), 1.0);

        let mut encoded = Vec::new();
        crate::test_support::plan_fixture_write_with_native_envelope(
            result.ir(),
            result.source_fidelity(),
            &mut encoded,
        )
        .unwrap();
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap();

        assert_eq!(
            decoded.ir().geometry.faces.len(),
            result.ir().geometry.faces.len()
        );
        assert_eq!(
            decoded.ir().geometry.curves.len(),
            result.ir().geometry.curves.len()
        );
        assert_eq!(
            decoded
                .ir()
                .geometry
                .surfaces
                .iter()
                .map(|surface| &surface.geometry)
                .collect::<Vec<_>>(),
            result
                .ir()
                .geometry
                .surfaces
                .iter()
                .map(|surface| &surface.geometry)
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn semantic_writer_preserves_sheet_body_classification() {
    let body = owned_triangle_with_kind(0, 701, 0.0, 3);
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let validation = cadmpeg_ir::validate::validate_neutral(decoded.ir(), Vec::new())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert_eq!(regenerated.ir().geometry.bodies.len(), 1);
    assert_eq!(
        regenerated.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
    assert_eq!(regenerated.ir().geometry.faces.len(), 1);
    assert_eq!(
        regenerated
            .ir()
            .source
            .as_ref()
            .and_then(|source| source.attributes.get("parasolid_schema"))
            .map(String::as_str),
        Some("SCH_SW_32001_11000")
    );
}

#[test]
fn semantic_writer_omits_a_body_whose_face_names_a_missing_surface() {
    let mut ir = crate::test_support::ir::source_less_cube();
    ir.geometry.faces[0].surface =
        cadmpeg_ir::ids::SurfaceId::mint("test:model:entity#missing").expect("identity grammar");
    let report = SldprtCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .report()
        .clone();
    assert!(report.losses.iter().any(|loss| {
        loss.code.local_code() == "writer.bodies-omitted"
            && loss
                .message
                .contains("missing surface test:model:entity#missing")
    }));
}

#[test]
pub(crate) fn semantic_writer_omits_subds_and_names_them() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let cage = cadmpeg_test_support::cages::push_cage_body(&mut decoded.ir_mut(), "sldprt");

    let mut bytes = Vec::new();
    let report = SldprtCodec
        .plan(EncodeInput::new(
            decoded.ir(),
            Some(decoded.source_fidelity()),
        ))
        .and_then(|plan| plan.write_to(&mut bytes))
        .unwrap();
    assert!(report.losses.iter().any(|loss| {
        loss.code.local_code() == "writer.subd-omitted" && loss.message.contains(cage.subd.as_str())
    }));
    cadmpeg_test_support::cages::assert_cage_body_dropped(&report, &cage, "bodies", 1);
    let written = SldprtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(written.ir().geometry.bodies.len(), 1);
}

#[test]
fn semantic_writer_rejects_unsupported_conic_curves() {
    let axis = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0);
    let major_direction = cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0);
    for geometry in [
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
            cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                axis,
                major_direction,
                1.0,
            )
            .unwrap(),
        )),
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
            cadmpeg_ir::geometry::analytic::HyperbolaCurve::try_new(
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                axis,
                major_direction,
                2.0,
                1.0,
            )
            .unwrap(),
        )),
    ] {
        assert!(matches!(
            crate::writer::curve_values(&geometry, 0.001),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ));
    }
}

#[test]
fn semantic_writer_omits_bodies_on_cones_compact_records_cannot_hold() {
    let cube = crate::test_support::ir::source_less_cube();
    let origin = cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0);
    let axis = cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0);
    let reference = cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0);
    let cases = [
        (
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    origin,
                    axis,
                    reference,
                    2.0,
                    0.5,
                    std::f64::consts::FRAC_PI_4,
                )
                .unwrap(),
            )),
            "elliptical cone ratio 0.5",
        ),
        (
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::try_new(
                    origin,
                    axis,
                    reference,
                    2.0,
                    1.0,
                    -std::f64::consts::FRAC_PI_4,
                )
                .unwrap(),
            )),
            "cone half-angle -0.7853981633974483",
        ),
    ];

    for (geometry, expected) in cases {
        let mut ir = cube.clone();
        let surface_id = ir.geometry.surfaces[0].id.as_str().to_owned();
        ir.geometry.surfaces[0].geometry = geometry;

        let face = ir
            .geometry
            .faces
            .iter()
            .find(|face| face.surface.as_str() == surface_id)
            .unwrap()
            .id
            .as_str()
            .to_owned();
        let report = SldprtCodec
            .plan(EncodeInput::new(&ir, None))
            .unwrap()
            .report()
            .clone();
        assert!(
            report.losses.iter().any(|loss| {
                loss.code.local_code() == "writer.bodies-omitted"
                    && loss.message.contains(&format!("face {face} ({expected})"))
            }),
            "{:#?}",
            report.losses
        );
    }
}

#[test]
fn semantic_writer_converts_millimetres_to_native_metres() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&triangle_body())),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(50.8, moved.y, moved.z))
            .expect("a finite position is a point"),
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(regenerated
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| (point.position().get().x - 50.8).abs() < 1e-5));
}

#[test]
fn semantic_writer_preserves_multiple_body_ownership() {
    let mut body = Vec::new();
    body.extend(entity51(2, 500, 0x0017, &[700, 0, 0, 0, 0, 0]));
    body.extend(entity51(2, 501, 0x0017, &[701, 0, 0, 0, 0, 0]));
    body.extend(owned_triangle(0, 700, 0.0));
    body.extend(owned_triangle(200, 701, 0.0));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
            .unwrap(),
    );

    assert_eq!(regenerated.ir().geometry.bodies.len(), 2);
    assert_eq!(regenerated.ir().geometry.regions.len(), 2);
    assert_eq!(regenerated.ir().geometry.shells.len(), 2);
    assert!(regenerated
        .ir()
        .geometry
        .shells
        .iter()
        .all(|shell| regenerated
            .ir()
            .geometry
            .stated_shell_faces(&shell.id)
            .count()
            == 1));
    assert!(regenerated.ir().geometry.regions.iter().all(|region| {
        regenerated.source_fidelity().annotations.provenance[region.id.as_str()]
            .tag
            .as_deref()
            == Some("00_51_region")
    }));
    assert!(regenerated.ir().geometry.shells.iter().all(|shell| {
        regenerated.source_fidelity().annotations.provenance[shell.id.as_str()]
            .tag
            .as_deref()
            == Some("00_51_shell")
    }));
}

#[test]
fn semantic_writer_regenerates_modified_nurbs_carriers() {
    use cadmpeg_ir::geometry::{
        CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
    };

    let body = crate::test_support::parasolid::nurbs_triangle_body();
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let (expected_curve, expected_surface) = {
        let mut ir_edit = decoded.ir_mut();
        let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) =
            &mut ir_edit.geometry.curves[0].geometry
        else {
            panic!("expected NURBS curve");
        };
        curve
            .try_map_control_points(|index, point| {
                let mut point = point.get();
                if index == 1 {
                    point.y += 250.0;
                }
                FinitePoint3::new(point).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        let expected_curve = curve.clone();
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)) =
            &mut ir_edit.geometry.surfaces[0].geometry
        else {
            panic!("expected NURBS surface");
        };
        let target = surface.v_count() + 1;
        surface
            .try_map_control_points(|index, pole| {
                let mut pole = pole.get();
                if index == target {
                    pole.z += 500.0;
                }
                FinitePoint3::new(pole).ok_or_else(|| {
                    cadmpeg_ir::geometry::nurbs::NurbsError::Structure(
                        "control_points contains a non-finite point".into(),
                    )
                })
            })
            .unwrap();
        let expected_surface = surface.clone();
        (expected_curve, expected_surface)
    };

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(regenerated.ir().geometry.curves.iter().any(
        |curve| matches!(&curve.geometry, CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(value)) if value == &expected_curve)
    ), "curves: {:?}; expected: {expected_curve:?}; losses: {:?}", regenerated.ir().geometry.curves, regenerated.report().losses);
    assert!(regenerated.ir().geometry.surfaces.iter().any(
        |surface| matches!(&surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(value)) if value == &expected_surface)
    ));
}

#[test]
fn semantic_writer_preserves_unbound_material_definition() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_material(
                &triangle_body(),
                "Steel",
                [32, 64, 128],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );
    let validation = cadmpeg_ir::validate::validate_neutral(decoded.ir(), Vec::new())
        .expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();

    assert!(regenerated.ir().geometry.bodies[0].name.is_none());
    assert!(regenerated.ir().geometry.bodies[0].color.is_none());
    let appearance = regenerated
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.name.as_deref() == Some("Steel"))
        .unwrap();
    let color = appearance.base_color.unwrap();
    assert!((color.r() - 32.0 / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.g() - 64.0 / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.b() - 128.0 / 255.0).abs() < EPS_COLOR_COMPONENT);
}

#[test]
fn semantic_writer_keeps_retained_materials_when_a_name_outgrows_its_field() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_material(
                &triangle_body(),
                "Steel",
                [32, 64, 128],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.ir_mut().model.appearances[0].name = Some("M".repeat(256));
    decoded.ir_mut().geometry.bodies[0].name = Some("M".repeat(256));
    decoded.ir_mut().geometry.bodies[0].color = Some(
        cadmpeg_ir::topology::Color::new(32.0 / 255.0, 64.0 / 255.0, 128.0 / 255.0, 1.0)
            .expect("valid color"),
    );
    let (_, losses) = crate::test_support::write_with_unwritten_attributes(
        decoded.ir(),
        decoded.source_fidelity(),
    )
    .unwrap();
    assert!(
        losses
            .dropped
            .iter()
            .any(|message| message.contains("keeps the retained SWObjects materials")),
        "{losses:?}"
    );
}

#[test]
fn semantic_writer_preserves_face_appearance() {
    use cadmpeg_ir::appearance::AppearanceTarget;

    let mut body = Vec::new();
    body.extend(face_color_definition());
    body.extend(entity51(2, 500, 0x0017, &[700, 0, 0, 0, 0, 0]));
    body.extend(entity51(
        1,
        700,
        FACE_COLOR_DEFINITION_ID,
        &[0, 0, 0, 0, 0, 900],
    ));
    body.extend(entity53_color(900, [0.25, 0.5, 0.75]));
    body.extend(owned_triangle(0, 700, 0.0));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body(&body)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let moved = decoded.ir_mut().geometry.points[0].position().get();
    decoded.ir_mut().geometry.points[0].set_position(
        FinitePoint3::new(cadmpeg_ir::math::Point3::new(
            moved.x,
            moved.y,
            moved.z + 1.0,
        ))
        .expect("a finite position is a point"),
    );

    let mut encoded = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut encoded,
    )
    .unwrap();
    let regenerated = SldprtCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .unwrap();
    let binding = regenerated
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| matches!(&binding.target.entity, AppearanceTarget::Face(_)))
        .expect("face binding");
    let color = regenerated
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .and_then(|appearance| appearance.base_color)
        .unwrap();
    assert_eq!([color.r(), color.g(), color.b()], [0.25, 0.5, 0.75]);
}

#[test]
fn semantic_writer_derives_resolved_feature_section_names() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(sldprt_with_body_and_resolved_features(
                &triangle_body(),
                &[0],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    decoded.source_fidelity_mut().annotations = cadmpeg_ir::Annotations::default();
    update_sldprt_native(&mut decoded.ir_mut(), |native| {
        native.feature_input_lanes[0].sketch_entities[0]
            .reclassify(crate::records::SketchInputKind::from_native_code(9));
    });

    let mut written = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        decoded.ir(),
        decoded.source_fidelity(),
        &mut written,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&written);
    assert!(scan
        .blocks
        .iter()
        .any(|block| { block.section.name() == Some("Contents/Config-0-ResolvedFeatures") }));

    let (mut unscoped, _, fidelity) = decoded.into_parts();
    update_sldprt_native(&mut unscoped, |native| {
        native.feature_input_lanes[0].configuration = None;
    });
    let mut written = Vec::new();
    crate::test_support::plan_fixture_write_with_native_envelope(
        &unscoped,
        &fidelity,
        &mut written,
    )
    .unwrap();
    let scan = crate::test_support::container::scan(&written);
    assert!(scan
        .blocks
        .iter()
        .any(|block| block.section.name() == Some("Contents/ResolvedFeatures")));
}

#[test]
fn semantic_writer_preserves_idless_feature_tree_nodes() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Root" Type="Folder" id="1"><Folder Name="Group"><Sketch Name="Profile" Type="Sketch" id="2"/></Folder></Feature></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &(source),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let native = &sldprt_native(decoded.ir()).feature_histories[0].features;
    assert_eq!(
        native[1].tree_parent_record_id(),
        Some(native[0].id.as_str())
    );
    assert_eq!(
        native[2].tree_parent_record_id(),
        Some(native[1].id.as_str())
    );
    let profile_ref = native[2].id.clone();
    {
        let mut ir = decoded.ir_mut();
        let profile = ir
            .design
            .features
            .iter_mut()
            .find(|feature| {
                feature
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(profile_ref.as_str())
            })
            .expect("profile is stated in the design");
        profile.name = Some("Edited Profile".into());
    }

    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let native = &sldprt_native(regenerated.ir()).feature_histories[0].features;
    assert_eq!(native.len(), 3);
    assert_eq!(native[0].xml_tag, "Feature");
    assert_eq!(native[1].xml_tag, "Folder");
    assert_eq!(native[2].xml_tag, "Sketch");
    assert_eq!(
        native[1].tree_parent_record_id(),
        Some(native[0].id.as_str())
    );
    assert_eq!(
        native[2].tree_parent_record_id(),
        Some(native[1].id.as_str())
    );
    assert_eq!(native[2].name, "Edited Profile");
}

#[test]
fn semantic_writer_applies_design_parameter_edits() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &sldprt_with_body_and_history(&triangle_body()),
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        20.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    assert_eq!(
        sldprt_native(regenerated.ir()).feature_histories[0].features[0].parameters["Depth"],
        "20mm"
    );
    let parameter = regenerated
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.name.as_ref().is_some_and(|name| name == "Depth"))
        .expect("the regenerated design states the edited parameter");
    assert!(matches!(&parameter.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value)) if value.get() == 20.0));
}

#[test]
fn semantic_writer_preserves_dimension_attributes() {
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="BossExtrude" id="7"><Dimension Name="Depth" Driven="true" EquationId="D1@Boss">12mm</Dimension></Extrusion></Keywords>"#,
    ));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = EditableDecodeResult::from(decoded);
    let native = sldprt_native(decoded.ir());
    let properties = &native.feature_histories[0].features[0].dimension_properties["Depth"];
    assert_eq!(properties["Driven"], "true");
    assert_eq!(properties["EquationId"], "D1@Boss");
    crate::test_support::set_dimension(
        &mut decoded.ir_mut(),
        "Depth",
        20.0,
        cadmpeg_ir::design::units::UnitSymbol::Mm,
    );
    let regenerated = crate::test_support::write_patched(decoded.ir(), decoded.source_fidelity());
    let feature = &sldprt_native(regenerated.ir()).feature_histories[0].features[0];
    assert_eq!(feature.parameters["Depth"], "20mm");
    assert_eq!(feature.dimension_properties["Depth"]["Driven"], "true");
    assert_eq!(
        feature.dimension_properties["Depth"]["EquationId"],
        "D1@Boss"
    );
}

#[test]
fn active_metadata_edit_does_not_patch_only_one_field_of_a_structured_manifest() {
    for payload in [
        br#"<swSolidWorks><swModel id="m" swConfigurationName="Old" swConfigurationId="0"/><swConfiguration swName="Old" swID="0" swModelRef="m" swMostRecentConfiguration="YES" swConfigurationNeedsUpdate="NO"/></swSolidWorks>"#.as_slice(),
        br#"<swSolidWorks><swModel swConfigurationName="First"/><swModel swConfigurationName="Second"/></swSolidWorks>"#.as_slice(),
    ] {
        assert!(
            with_ctx(|ctx| super::super::patch_active_configuration_xml(ctx, payload, "New"))
                .unwrap()
                .is_err()
        );
    }
}

/// The stale mark sets `swConfigurationNeedsUpdate="YES"` on each named
/// configuration row (§3.4, States) and keeps the other rows and the stored
/// encoding.
#[test]
fn the_stale_mark_sets_needs_update_on_the_named_configuration_rows() {
    let source = r#"<swSolidWorks><swModel swConfigurationName="A"/><swConfiguration swName="A" swConfigurationNeedsUpdate="NO"/><swConfiguration swName="B" swID="1"/><swConfiguration swName="C" swConfigurationNeedsUpdate="NO"/></swSolidWorks>"#;
    let expected = r#"<swSolidWorks><swModel swConfigurationName="A"/><swConfiguration swName="A" swConfigurationNeedsUpdate="YES"/><swConfiguration swName="B" swConfigurationNeedsUpdate="YES" swID="1"/><swConfiguration swName="C" swConfigurationNeedsUpdate="NO"/></swSolidWorks>"#;
    let names = std::collections::BTreeSet::from(["A".to_owned(), "B".to_owned()]);
    let utf16 = |text: &str| {
        let mut bytes = vec![0x85, 0xff, 0xfe];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    };
    for (payload, written) in [
        (source.as_bytes().to_vec(), expected.as_bytes().to_vec()),
        (utf16(source), utf16(expected)),
    ] {
        let (marked, rows) = with_ctx(|ctx| crate::writer::stale::mark(ctx, &payload, &names))
            .unwrap()
            .unwrap();
        assert_eq!(rows, ["A", "B"]);
        assert_eq!(marked, written);
    }
    assert!(
        with_ctx(|ctx| crate::writer::stale::mark(ctx, b"<swSolidWorks/>", &names))
            .unwrap()
            .is_none()
    );
}

/// Runs `run` in a decode session under the default policy.
fn with_ctx<T>(run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    run(&cadmpeg_core::decode::DecodeContext::new(
        &arena,
        &policy,
        cadmpeg_core::decode::DecodeDepth::Design,
    ))
}
