// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use cadmpeg_ir::subd;
use cadmpeg_test_support::wire;

mod given_up;
mod native;
mod recovery;
mod support;
mod transforms;
mod units;
mod unplaced;

use support::{install_definitions, static_definition};

use super::{file_reference as parse_file_reference, parse_reference};
use crate::loss::Diagnostics;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::transform::Transform;

use crate::chunks::{ArchiveVersion, BoundedReader};
use crate::test_support::test_archive::segment_curve_payload;
use crate::test_support::test_dump::{
    anonymous_chunk, circle_payload, definition_record, document_with_definitions, file_reference,
    instance_reference_payload, mesh_payload, object_record_with_payload, point_payload,
    scan_with_objects, set_identity, set_test_units, transform, utf16_bytes, v5_definition_payload,
    v5_definition_payload_with_paths, v6_definition_payload, ARC_CURVE_CLASS,
    INSTANCE_REFERENCE_CLASS, MESH_CLASS, NURBS_CURVE_CLASS, POINT_CLASS, REV_SURFACE_CLASS,
    SUBD_CLASS,
};
use crate::wire::Uuid;
use cadmpeg_ir::geometry::SolvedCurveGeometry;

fn reference_bytes(transform: Transform) -> Vec<u8> {
    reference_matrix_bytes(transform.rows())
}

fn reference_matrix_bytes(rows: [[f64; 4]; 4]) -> Vec<u8> {
    let mut bytes = vec![0x10];
    bytes.extend_from_slice(&[
        0x33, 0x22, 0x11, 0x00, 0x55, 0x44, 0x77, 0x66, 0x88, 0x99, 0xaa, 0xbb, 0xcc, 0xdd, 0xee,
        0xff,
    ]);
    for value in rows.into_iter().flatten() {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in [0.0_f64, 0.0, 0.0, 1.0, 1.0, 1.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

fn set_anonymous_minor(chunk: &mut [u8], minor: i32) {
    chunk[16..20].copy_from_slice(&minor.to_le_bytes());
}

fn append_crc_suffix(chunk: &mut Vec<u8>, suffix: &[u8]) {
    let crc_offset = chunk.len() - 4;
    chunk.splice(crc_offset..crc_offset, suffix.iter().copied());
    let length = i64::from_le_bytes(chunk[4..12].try_into().expect("chunk header"));
    chunk[4..12].copy_from_slice(
        &(length + i64::try_from(suffix.len()).expect("fixture value fits i64")).to_le_bytes(),
    );
    let crc = crc32fast::hash(&chunk[12..chunk.len() - 4]);
    let crc_offset = chunk.len() - 4;
    chunk[crc_offset..].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn a_transform_without_a_typed_reading_is_undecoded() {
    use cadmpeg_ir::unknown::part::Cause;
    let cause = |rows: [[f64; 4]; 4]| {
        let bytes = reference_matrix_bytes(rows);
        parse_reference(&bytes, 0..bytes.len())
            .expect_err("refused transform")
            .cause()
    };
    let mut singular = Transform::identity().rows();
    singular[2][2] = 0.0;
    assert_eq!(cause(singular), Cause::Undecoded);
    let mut projective = Transform::identity().rows();
    projective[3][0] = 1.0;
    assert_eq!(cause(projective), Cause::Undecoded);
    let mut nonfinite = Transform::identity().rows();
    nonfinite[1][2] = f64::NAN;
    assert_eq!(cause(nonfinite), Cause::Undecoded);

    let mut nil = reference_bytes(Transform::identity());
    nil[1..17].fill(0);
    assert_eq!(
        parse_reference(&nil, 0..nil.len())
            .expect_err("nil definition")
            .cause(),
        Cause::Unreadable
    );
}

#[test]
fn archives_before_50_store_the_packed_definition_with_the_fields_of_its_minor() {
    let member = [0x20; 16];
    for (version, archive) in [
        ("2", ArchiveVersion::V2),
        ("3", ArchiveVersion::V3),
        ("4", ArchiveVersion::V4),
    ] {
        for minor in 0..=6 {
            let id = [0x10 + minor; 16];
            let payload = v5_definition_payload_with_paths(
                archive,
                minor,
                id,
                &[member],
                true,
                "source.3dm",
                true,
            );
            let scan = crate::container::scan_owned(document_with_definitions(
                version,
                archive,
                &[definition_record(archive, &payload)],
                &[],
            ))
            .expect("a framed archive");
            let [definition] = scan.definitions.definitions.as_slice() else {
                panic!(
                    "archive {version} minor {minor}: {:?}",
                    scan.definitions.diagnostics
                );
            };
            assert_eq!(definition.id(), Uuid::from_wire(id));
            assert_eq!(definition.members, [Uuid::from_wire(member)]);
            assert_eq!(definition.kind, super::DefinitionKind::Linked);
            assert_eq!(definition.legacy_relative_path(), minor >= 3);
            let units = &definition.units;
            assert_eq!(units.unit, if minor >= 2 { 2 } else { 0 });
            assert_eq!(
                f64::from_bits(units.meters_per_unit_bits()),
                if minor >= 2 { 0.001 } else { 1.0 }
            );
            assert_eq!(definition.linked_depth, i32::from(minor >= 5));
            assert_eq!(definition.linked_appearance, 1);
        }
    }
}

#[test]
fn instance_definition_readers_follow_source_minor_boundaries() {
    let definition_id = [0x10; 16];
    let member_id = [0x20; 16];

    let mut v5_payload =
        v5_definition_payload(ArchiveVersion::V5, 7, definition_id, &[member_id], true);
    v5_payload.extend([0xde, 0xad, 0xbe, 0xef]);
    let v5_record = definition_record(ArchiveVersion::V5, &v5_payload);
    let scan = crate::container::scan_owned(document_with_definitions(
        "50",
        ArchiveVersion::V5,
        &[v5_record],
        &[],
    ))
    .expect("required invariant");
    assert_eq!(scan.definitions.definitions.len(), 1);
    assert!(scan.definitions.definitions[0].file_reference().is_some());

    let mut future_payload =
        v5_definition_payload(ArchiveVersion::V5, 6, definition_id, &[], false);
    future_payload[0] = 0x20;
    let future_record = definition_record(ArchiveVersion::V5, &future_payload);
    let scan = crate::container::scan_owned(document_with_definitions(
        "50",
        ArchiveVersion::V5,
        std::slice::from_ref(&future_record),
        &[],
    ))
    .expect("future instance-definition record");
    assert!(scan.definitions.definitions.is_empty());
    let retained = scan
        .opaque_records
        .iter()
        .find(|record| record.table_typecode & !crate::chunks::TCODE_CRC == 0x1000_0021)
        .expect("future instance-definition record is retained");
    assert_eq!(retained.record.typecode, 0x2000_8076);
    assert_eq!(
        &scan.data[retained.record.range.clone()],
        future_record.as_slice()
    );

    let mut v6_payload = v6_definition_payload(
        ArchiveVersion::V7,
        [0x30; 16],
        &[member_id],
        1,
        false,
        false,
    );
    set_anonymous_minor(&mut v6_payload, 9);
    append_crc_suffix(&mut v6_payload, &[0xca, 0xfe]);
    let v6_record = definition_record(ArchiveVersion::V7, &v6_payload);
    let scan = crate::container::scan_owned(document_with_definitions(
        "70",
        ArchiveVersion::V7,
        &[v6_record],
        &[],
    ))
    .expect("required invariant");
    assert_eq!(scan.definitions.definitions.len(), 1);
    assert_eq!(
        scan.definitions.definitions[0].members,
        vec![Uuid::from_wire(member_id)]
    );

    let mut reference = file_reference(ArchiveVersion::V6, "/full/source.3dm", "source.3dm");
    set_anonymous_minor(&mut reference, 9);
    append_crc_suffix(&mut reference, &[0xa5, 0x5a]);
    let mut reader = BoundedReader::new(&reference, 0, reference.len()).expect("chunk bounds");
    let parsed = parse_file_reference(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &reference,
        &mut reader,
        ArchiveVersion::V6,
        &mut Diagnostics::new(),
    )
    .expect("future file-reference suffix is bounded");
    assert_eq!(parsed.full_path, "/full/source.3dm");
    assert_eq!(reader.remaining(), 0);
}

#[test]
pub(crate) fn static_instance_suppresses_member_and_two_references_expand_with_distinct_ids() {
    let archive = ArchiveVersion::V5;
    let member_id = [0x51; 16];
    let definition_id = [0x61; 16];
    let first_reference_id = [0x71; 16];
    let second_reference_id = [0x72; 16];
    let member =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]));
    let first = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(definition_id, transform(1.0, [10.0, 0.0, 0.0])),
    );
    let second = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(definition_id, transform(1.0, [20.0, 0.0, 0.0])),
    );
    let mut scan = scan_with_objects(&[member, first, second]);
    set_identity(&mut scan, 0, member_id, "member", None, true);
    set_identity(&mut scan, 1, first_reference_id, "first", None, true);
    set_identity(&mut scan, 2, second_reference_id, "second", None, true);
    install_definitions(
        &mut scan,
        vec![static_definition(definition_id, &[member_id])],
    );

    let result = crate::decode::decode_for_test(&scan);
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(result.ir().geometry.points.len(), 2);
    assert!(result
        .ir()
        .geometry
        .bodies
        .iter()
        .all(|body| body.transform.is_none()));
    assert_eq!(
        result
            .ir()
            .geometry
            .points
            .iter()
            .map(|point| point.position().get())
            .collect::<Vec<_>>(),
        vec![Point3::new(11.0, 2.0, 3.0), Point3::new(21.0, 2.0, 3.0)]
    );
    let body_ids = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.to_string())
        .collect::<Vec<_>>();
    assert_ne!(body_ids[0], body_ids[1]);
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[0]
            .links
            .iter()
            .map(cadmpeg_ir::ids::Identity::as_str)
            .collect::<Vec<_>>(),
        body_ids
    );
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[1]
            .links
            .len(),
        1
    );
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[2]
            .links
            .len(),
        1
    );
    let native = result
        .ir()
        .native
        .namespace_any("rhino")
        .expect("required invariant");
    assert_eq!(native.arenas()["product_definitions"].len(), 1);
    assert_eq!(native.arenas()["product_occurrences"].len(), 2);
    assert_eq!(
        native.arenas()["product_occurrences"][0].fields().unwrap()["definition_uuid"],
        Uuid::from_wire(definition_id).to_string()
    );
    assert_eq!(
        native.arenas()["product_occurrences"][0].fields().unwrap()["transform_units"],
        "millimeter"
    );
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::RhinoLossCode::ObjectRecordCensus.kind()
        && loss.message.contains("decoded 3/3 Rhino object records")));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
pub(crate) fn nested_instance_composes_parent_child_and_records_outer_to_inner_path() {
    let archive = ArchiveVersion::V5;
    let member_id = [0x52; 16];
    let nested_reference_id = [0x73; 16];
    let world_reference_id = [0x74; 16];
    let inner_definition_id = [0x62; 16];
    let outer_definition_id = [0x63; 16];
    let curve = object_record_with_payload(
        archive,
        4,
        NURBS_CURVE_CLASS,
        &segment_curve_payload(3, &[1.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
    );
    let nested = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(inner_definition_id, transform(2.0, [0.0, 0.0, 0.0])),
    );
    let world = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(outer_definition_id, transform(1.0, [10.0, 0.0, 0.0])),
    );
    let mut scan = scan_with_objects(&[curve, nested, world]);
    set_identity(&mut scan, 0, member_id, "curve", None, true);
    set_identity(
        &mut scan,
        1,
        nested_reference_id,
        &Uuid::from_wire(nested_reference_id).to_string(),
        None,
        true,
    );
    set_identity(
        &mut scan,
        2,
        world_reference_id,
        &Uuid::from_wire(world_reference_id).to_string(),
        Some([255, 0, 0, 0]),
        false,
    );
    install_definitions(
        &mut scan,
        vec![
            static_definition(inner_definition_id, &[member_id]),
            static_definition(outer_definition_id, &[nested_reference_id]),
        ],
    );

    let result = crate::decode::decode_for_test(&scan);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    let curve = &result.ir().geometry.curves[0];
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = curve.geometry.solved() else {
        panic!("expected transformed NURBS");
    };
    assert_eq!(nurbs.control_points()[0].x, 12.0);
    assert_eq!(nurbs.control_points()[1].x, 14.0);
    assert_eq!(
        curve
            .source_object
            .as_ref()
            .expect("required invariant")
            .instance_path,
        vec![
            Uuid::from_wire(world_reference_id).to_string(),
            Uuid::from_wire(nested_reference_id).to_string()
        ]
    );
    assert!(curve.id.to_string().contains(&format!(
        "{}.{}",
        Uuid::from_wire(world_reference_id),
        Uuid::from_wire(nested_reference_id)
    )));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
pub(crate) fn references_with_nil_and_duplicate_ids_have_distinct_path_segments() {
    let archive = ArchiveVersion::V5;
    let member_id = [0x53; 16];
    let definition_id = [0x64; 16];
    let duplicate_reference_id = [0x75; 16];
    let curve = object_record_with_payload(
        archive,
        4,
        NURBS_CURVE_CLASS,
        &segment_curve_payload(3, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
    );
    let reference = || {
        object_record_with_payload(
            archive,
            0x1000,
            INSTANCE_REFERENCE_CLASS,
            &instance_reference_payload(definition_id, transform(1.0, [0.0, 0.0, 0.0])),
        )
    };
    let mut scan = scan_with_objects(&[curve, reference(), reference(), reference(), reference()]);
    set_identity(&mut scan, 0, member_id, "member", None, true);
    set_identity(&mut scan, 1, [0; 16], "nil-first", None, true);
    set_identity(&mut scan, 2, [0; 16], "nil-second", None, true);
    set_identity(
        &mut scan,
        3,
        duplicate_reference_id,
        "duplicate-first",
        None,
        true,
    );
    set_identity(
        &mut scan,
        4,
        duplicate_reference_id,
        "duplicate-second",
        None,
        true,
    );
    install_definitions(
        &mut scan,
        vec![static_definition(definition_id, &[member_id])],
    );

    let result = crate::decode::decode_for_test(&scan);
    assert_eq!(result.ir().geometry.curves.len(), 4);
    let ids = result
        .ir()
        .geometry
        .curves
        .iter()
        .map(|curve| curve.id.to_string())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(ids.len(), 4);
    let paths = result
        .ir()
        .geometry
        .curves
        .iter()
        .map(|curve| {
            curve
                .source_object
                .as_ref()
                .expect("required invariant")
                .instance_path
                .clone()
        })
        .collect::<std::collections::BTreeSet<_>>();
    let keys = [
        "nil-first",
        "nil-second",
        "duplicate-first",
        "duplicate-second",
    ];
    assert_eq!(paths, keys.map(|key| vec![key.to_owned()]).into());
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[0]
            .links
            .len(),
        4
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
pub(crate) fn instance_bakes_mesh_subd_and_normals_without_changing_subd_metadata() {
    let archive = ArchiveVersion::V5;
    let mesh_id = [0x54; 16];
    let subd_id = [0x55; 16];
    let definition_id = [0x65; 16];
    let reference_id = [0x76; 16];
    let mesh = object_record_with_payload(archive, 0x20, MESH_CLASS, &mesh_payload());
    let subd = object_record_with_payload(
        archive,
        0x0004_0000,
        SUBD_CLASS,
        &crate::subd::tests::quad_payload(archive),
    );
    let rows = [
        [2.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 0.5, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let reference = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(definition_id, rows),
    );
    let mut scan = scan_with_objects(&[mesh, subd, reference]);
    set_identity(&mut scan, 0, mesh_id, "mesh", None, true);
    set_identity(&mut scan, 1, subd_id, "subd", None, true);
    set_identity(&mut scan, 2, reference_id, "reference", None, true);
    install_definitions(
        &mut scan,
        vec![static_definition(definition_id, &[mesh_id, subd_id])],
    );

    let result = crate::decode::decode_for_test(&scan);
    let mesh = &result.ir().model.tessellations[0];
    assert_eq!(mesh.vertices()[0].x, 5.0);
    assert_eq!(mesh.vertices()[1].x, 7.0);
    assert_eq!(
        mesh.vertex_normals()[0],
        cadmpeg_ir::math::Vector3::new(0.242_535_625_036_332_97, 0.0, 0.970_142_500_145_331_9)
    );
    let subd = &result.ir().geometry.subds[0];
    assert_eq!(
        wire::field::<Vec<subd::SubdVertex>>(&(subd.cage), "vertices")[2]
            .point()
            .x,
        7.0
    );
    assert_eq!(
        wire::field::<[f64; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(subd.cage), "edges")[0]),
            "sharpness"
        ),
        [0.0, 0.0]
    );
    assert_eq!(
        wire::field::<[f64; 2]>(
            &(wire::field::<Vec<subd::SubdEdge>>(&(subd.cage), "edges")[0]),
            "sector_coefficients"
        ),
        [0.125, 0.875]
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn a_mirrored_instance_keeps_each_triangle_on_the_side_of_its_normals() {
    let archive = ArchiveVersion::V5;
    let mesh_id = [0x54; 16];
    let definition_id = [0x65; 16];
    let mirrored = [
        [-1.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    let mut scan = scan_with_objects(&[
        object_record_with_payload(archive, 0x20, MESH_CLASS, &mesh_payload()),
        object_record_with_payload(
            archive,
            0x1000,
            INSTANCE_REFERENCE_CLASS,
            &instance_reference_payload(definition_id, mirrored),
        ),
    ]);
    set_identity(&mut scan, 0, mesh_id, "mesh", None, true);
    set_identity(&mut scan, 1, [0x76; 16], "reference", None, true);
    install_definitions(
        &mut scan,
        vec![static_definition(definition_id, &[mesh_id])],
    );

    let result = crate::decode::decode_for_test(&scan);
    let mesh = &result.ir().model.tessellations[0];
    let vertices = mesh.vertices();
    let corner = |at| vertices[usize::try_from(at).expect("a vertex index")].get();
    let [first, second, third] = mesh.triangles()[0].map(corner);
    let outside = second.vector_from(first).cross(third.vector_from(first));
    assert_eq!(second.vector_from(first).norm(), 1.0);
    for normal in mesh.vertex_normals() {
        assert!(outside.dot(normal.get()) > 0.0);
    }
}

#[test]
fn a_mirrored_instance_keeps_the_front_of_each_subd_face() {
    let archive = ArchiveVersion::V5;
    let subd_id = [0x55; 16];
    let definition_id = [0x65; 16];
    let front = |mirror: f64| {
        let rows = [
            [mirror, 0.0, 0.0, 5.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut scan = scan_with_objects(&[
            object_record_with_payload(
                archive,
                0x0004_0000,
                SUBD_CLASS,
                &crate::subd::tests::quad_payload(archive),
            ),
            object_record_with_payload(
                archive,
                0x1000,
                INSTANCE_REFERENCE_CLASS,
                &instance_reference_payload(definition_id, rows),
            ),
        ]);
        set_identity(&mut scan, 0, subd_id, "subd", None, true);
        set_identity(&mut scan, 1, [0x76; 16], "reference", None, true);
        install_definitions(
            &mut scan,
            vec![static_definition(definition_id, &[subd_id])],
        );
        let result = crate::decode::decode_for_test(&scan);
        let cage = &result.ir().geometry.subds[0].cage;
        let point = |at| {
            cage.vertices()[usize::try_from(at).expect("an index")]
                .point()
                .get()
        };
        let corners = cage.faces()[0]
            .edge_uses()
            .map(|used| {
                let edge = &cage.edges()[usize::try_from(used.edge).expect("an index")];
                point(edge.vertices()[usize::from(used.reversed)])
            })
            .collect::<Vec<_>>();
        corners[1]
            .vector_from(corners[0])
            .cross(corners[2].vector_from(corners[0]))
            .unit()
            .expect("a face with an area")
    };
    let [kept, mirrored] = [front(1.0), front(-1.0)];
    assert_eq!(
        [mirrored.x, mirrored.y, mirrored.z],
        [-kept.x, kept.y, kept.z]
    );
}

#[test]
fn failed_instance_expansion_retains_inflated_member_mesh_budget() {
    let archive = ArchiveVersion::V5;
    let mesh_id = [0x54; 16];
    let missing_id = [0x99; 16];
    let definition_id = [0x65; 16];
    let reference_id = [0x76; 16];
    let mesh = object_record_with_payload(
        archive,
        0x20,
        MESH_CLASS,
        &crate::test_support::test_archive::mesh_payload(3, 0, false, false),
    );
    let reference = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(definition_id, transform(1.0, [0.0, 0.0, 0.0])),
    );
    let mut scan = scan_with_objects(&[mesh, reference]);
    set_identity(&mut scan, 0, mesh_id, "mesh", None, true);
    set_identity(&mut scan, 1, reference_id, "reference", None, true);
    install_definitions(
        &mut scan,
        vec![static_definition(definition_id, &[mesh_id, missing_id])],
    );

    crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("test transaction");
        context.decode_geometry().expect("geometry decode");
        assert!(context.mesh_budget_used() > 0);
        let result =
            crate::decode::seal_for_test(context.commit().expect("test decode commit"), false);
        assert!(result.ir().model.tessellations.is_empty());
        assert!(result.ir().geometry.bodies.is_empty());
    });
}

fn decode_single_instance(
    member: Vec<u8>,
    name: &str,
    [member_id, definition_id, reference_id]: [[u8; 16]; 3],
    rows: [[f64; 4]; 4],
) -> cadmpeg_ir::codec::DecodeResult {
    let reference = object_record_with_payload(
        ArchiveVersion::V5,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(definition_id, rows),
    );
    let mut scan = scan_with_objects(&[member, reference]);
    set_identity(&mut scan, 0, member_id, name, None, true);
    set_identity(&mut scan, 1, reference_id, "reference", None, true);
    install_definitions(
        &mut scan,
        vec![static_definition(definition_id, &[member_id])],
    );
    crate::decode::decode_for_test(&scan)
}

#[test]
pub(crate) fn nonuniform_instance_converts_analytic_circle_to_exact_nurbs() {
    let archive = ArchiveVersion::V5;
    let member_id = [0x56; 16];
    let definition_id = [0x66; 16];
    let reference_id = [0x77; 16];
    let circle = object_record_with_payload(archive, 4, ARC_CURVE_CLASS, &circle_payload());
    let result = decode_single_instance(
        circle,
        "circle",
        [member_id, definition_id, reference_id],
        transform(2.0, [0.0, 0.0, 0.0]),
    );
    let Some(SolvedCurveGeometry::Nurbs(nurbs)) = result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("nonuniform circle must become NURBS");
    };
    assert_eq!(nurbs.degree(), 2);
    assert_eq!(nurbs.control_points()[0].x, 2.0);
    assert_eq!(nurbs.control_points()[2].y, 1.0);
    assert_eq!(
        nurbs.weights().expect("required invariant")[1].get(),
        std::f64::consts::FRAC_1_SQRT_2
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
pub(crate) fn transformed_procedural_instance_keeps_solved_carriers_without_dangling_references() {
    let archive = ArchiveVersion::V5;
    let member_id = [0x57; 16];
    let definition_id = [0x67; 16];
    let reference_id = [0x78; 16];
    let revolution = object_record_with_payload(
        archive,
        8,
        REV_SURFACE_CLASS,
        &crate::surfaces::tests::valid_revolution_payload(0x20),
    );
    let result = decode_single_instance(
        revolution,
        "revolution",
        [member_id, definition_id, reference_id],
        transform(2.0, [3.0, 0.0, 0.0]),
    );
    assert!(!result.ir().geometry.surfaces.is_empty());
    assert!(result.ir().geometry.procedural_surfaces.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("exact solved carrier retained")));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn branching_instance_member_limit_retains_the_wide_reference() {
    let archive = ArchiveVersion::V5;
    let first_member_id = [0x31; 16];
    let second_member_id = [0x32; 16];
    let wide_definition = [0x41; 16];
    let narrow_definition = [0x42; 16];
    let first_member =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([1.0, 0.0, 0.0]));
    let second_member =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([2.0, 0.0, 0.0]));
    let wide_reference = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(wide_definition, transform(1.0, [0.0, 0.0, 0.0])),
    );
    let narrow_reference = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(narrow_definition, transform(1.0, [10.0, 0.0, 0.0])),
    );
    let mut scan = scan_with_objects(&[
        first_member,
        second_member,
        wide_reference,
        narrow_reference,
    ]);
    for (source_order, id) in [first_member_id, second_member_id, [0x51; 16], [0x52; 16]]
        .into_iter()
        .enumerate()
    {
        set_identity(
            &mut scan,
            source_order,
            id,
            &format!("budget-{source_order}"),
            None,
            true,
        );
    }
    install_definitions(
        &mut scan,
        vec![
            static_definition(wide_definition, &[first_member_id, second_member_id]),
            static_definition(narrow_definition, &[second_member_id]),
        ],
    );
    let result = decode_under_limits(
        &scan,
        [16, 1, 128],
        "the wide reference exceeding one member is retained",
    );
    assert_eq!(
        result.ir().geometry.points.len(),
        1,
        "{:?}",
        result.ir().geometry.points
    );
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("instance member budget exceeded (MAX_INSTANCE_MEMBERS)")));
}

#[test]
fn invalid_instance_families_are_atomic_and_later_reference_recovers() {
    let archive = ArchiveVersion::V5;
    let nested_b_id = [0x81; 16];
    let nested_a_id = [0x82; 16];
    let ambiguous_member_id = [0x83; 16];
    let valid_member_id = [0x84; 16];
    let unknown_member_id = [0x85; 16];
    let definition_a = [0x91; 16];
    let definition_b = [0x92; 16];
    let missing_member_definition = [0x93; 16];
    let duplicate_member_definition = [0x94; 16];
    let ambiguous_member_definition = [0x95; 16];
    let external_definition = [0x96; 16];
    let valid_definition = [0x97; 16];
    let unknown_definition = [0x98; 16];
    let missing_definition = [0x99; 16];

    let reference_object = |definition, rows| {
        object_record_with_payload(
            archive,
            0x1000,
            INSTANCE_REFERENCE_CLASS,
            &instance_reference_payload(definition, rows),
        )
    };
    let nested_b = reference_object(definition_b, transform(1.0, [0.0, 0.0, 0.0]));
    let nested_a = reference_object(definition_a, transform(1.0, [0.0, 0.0, 0.0]));
    let ambiguous_first =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([1.0, 0.0, 0.0]));
    let ambiguous_second =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([2.0, 0.0, 0.0]));
    let valid_member =
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([3.0, 0.0, 0.0]));
    let unknown_member = object_record_with_payload(archive, 8, REV_SURFACE_CLASS, &[0]);
    let world_cycle = reference_object(definition_a, transform(1.0, [0.0, 0.0, 0.0]));
    let missing_definition_reference =
        reference_object(missing_definition, transform(1.0, [0.0, 0.0, 0.0]));
    let missing_member_reference =
        reference_object(missing_member_definition, transform(1.0, [0.0, 0.0, 0.0]));
    let duplicate_member_reference =
        reference_object(duplicate_member_definition, transform(1.0, [0.0, 0.0, 0.0]));
    let ambiguous_member_reference =
        reference_object(ambiguous_member_definition, transform(1.0, [0.0, 0.0, 0.0]));
    let external_reference = reference_object(external_definition, transform(1.0, [0.0, 0.0, 0.0]));
    let mut singular = transform(1.0, [0.0, 0.0, 0.0]);
    singular[2][2] = 0.0;
    let singular_reference = reference_object(valid_definition, singular);
    let mut nonfinite = transform(1.0, [0.0, 0.0, 0.0]);
    nonfinite[0][0] = f64::NAN;
    let nonfinite_reference = reference_object(valid_definition, nonfinite);
    let unknown_reference = reference_object(unknown_definition, transform(1.0, [0.0, 0.0, 0.0]));
    let valid_reference = reference_object(valid_definition, transform(1.0, [30.0, 0.0, 0.0]));

    let mut scan = scan_with_objects(&[
        nested_b,
        nested_a,
        ambiguous_first,
        ambiguous_second,
        valid_member,
        unknown_member,
        world_cycle,
        missing_definition_reference,
        missing_member_reference,
        duplicate_member_reference,
        ambiguous_member_reference,
        external_reference,
        singular_reference,
        nonfinite_reference,
        unknown_reference,
        valid_reference,
    ]);
    let identities = [
        nested_b_id,
        nested_a_id,
        ambiguous_member_id,
        ambiguous_member_id,
        valid_member_id,
        unknown_member_id,
        [0xa0; 16],
        [0xa1; 16],
        [0xa2; 16],
        [0xa3; 16],
        [0xa4; 16],
        [0xa5; 16],
        [0xa6; 16],
        [0xa7; 16],
        [0xa8; 16],
        [0xa9; 16],
    ];
    for (source_order, id) in identities.into_iter().enumerate() {
        set_identity(
            &mut scan,
            source_order,
            id,
            &format!("object-{source_order}"),
            None,
            true,
        );
    }
    let missing_member_id = [0xff; 16];
    let mut external = static_definition(external_definition, &[]);
    external.kind = crate::instances::DefinitionKind::Linked;
    install_definitions(
        &mut scan,
        vec![
            static_definition(definition_a, &[nested_b_id]),
            static_definition(definition_b, &[nested_a_id]),
            static_definition(missing_member_definition, &[missing_member_id]),
            static_definition(
                duplicate_member_definition,
                &[valid_member_id, valid_member_id],
            ),
            static_definition(ambiguous_member_definition, &[ambiguous_member_id]),
            external,
            static_definition(valid_definition, &[valid_member_id]),
            static_definition(unknown_definition, &[unknown_member_id]),
        ],
    );

    let result = crate::decode::decode_for_test(&scan);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.points.len(), 1);
    assert!(result.ir().geometry.surfaces.is_empty());
    assert!(result.ir().geometry.bodies[0].transform.is_none());
    assert_eq!(
        result.ir().geometry.points[0].position().get(),
        Point3::new(33.0, 0.0, 0.0)
    );
    for unknown in &result
        .ir()
        .native_unknowns("rhino")
        .expect("required invariant")[6..15]
    {
        assert!(unknown.links.is_empty());
    }
    assert_eq!(
        result
            .ir()
            .native_unknowns("rhino")
            .expect("required invariant")[15]
            .links
            .len(),
        1
    );
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == crate::loss::RhinoLossCode::ObjectDecodeDiagnostic.kind()
            && loss
                .message
                .contains("f9cfb638-b9d4-4340-87e3-c56e7865d96a:")
            && loss.message.contains("decode warnings")
    }));
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn standard_unit_detail_keeps_its_unread_scale_and_name_without_a_loss() {
    let archive = ArchiveVersion::V5;
    let mut body = 2_u32.to_le_bytes().to_vec();
    body.extend(0.5_f64.to_le_bytes());
    body.extend(utf16_bytes("retained name"));
    let data = anonymous_chunk(archive, 0, &body);
    let mut reader = BoundedReader::new(&data, 0, data.len()).expect("bounded units");
    let mut warnings = Diagnostics::new();
    let units = super::unit_detail(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &mut reader,
        archive,
        &mut warnings,
    )
    .expect("unit evidence");
    assert_eq!(units.unit, 2);
    assert_eq!(f64::from_bits(units.meters_per_unit_bits()), 0.5);
    assert_eq!(units.custom_name, "retained name");
    assert!(warnings.is_empty());
}

#[test]
fn custom_unit_detail_nan_scale_anchors_error_at_meters_per_unit_field() {
    let archive = ArchiveVersion::V5;
    let mut body = 11_u32.to_le_bytes().to_vec();
    let meters_in_body = body.len();
    body.extend(f64::NAN.to_le_bytes());
    body.extend(utf16_bytes("custom"));
    let data = anonymous_chunk(archive, 0, &body);
    let expected_offset = 12 + 8 + meters_in_body;
    let mut reader = BoundedReader::new(&data, 0, data.len()).expect("bounded units");
    let mut warnings = Diagnostics::new();
    let error = super::unit_detail(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &mut reader,
        archive,
        &mut warnings,
    )
    .expect_err("NaN custom unit scale");
    assert!(
        matches!(
            error,
            crate::chunks::FramingError::Structural { offset, .. } if offset == expected_offset
        ),
        "expected offset {expected_offset}, got {error:?}"
    );
}

#[track_caller]
fn decode_under_limits(
    scan: &crate::container::Scan<'_>,
    limits: [usize; 3],
    expectation: &str,
) -> cadmpeg_ir::codec::DecodeResult {
    crate::decode::with_expand(scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            scan,
            expand,
        )
        .expect("transaction");
        context.set_expansion_limits(limits);
        context.decode_geometry().expect(expectation);
        assert_eq!(expand.ctx().resource_refusal(), None);
        crate::decode::seal_for_test(context.commit().expect("test decode commit"), false)
    })
}

#[test]
fn instance_reference_limit_retains_the_reference() {
    let archive = ArchiveVersion::V5;
    let reference = object_record_with_payload(
        archive,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload([0x41; 16], transform(1.0, [0.0; 3])),
    );
    let scan = scan_with_objects(&[reference]);
    let result = decode_under_limits(
        &scan,
        [0, 16, 128],
        "a zero reference limit retains the reference",
    );
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("instance reference budget exceeded (MAX_INSTANCE_REFERENCES)")));
}

#[test]
fn instance_copy_element_limit_retains_references_and_stays_exhausted() {
    let archive = ArchiveVersion::V5;
    let small_definition = [0x43; 16];
    let large_definition = [0x44; 16];
    let small_member_id = [0x33; 16];
    let large_member_ids: Vec<[u8; 16]> = (0..64_u8)
        .map(|index| [index, 0x34, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x34])
        .collect();
    let point =
        |x| object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([x, 0.0, 0.0]));
    let reference = |definition, x| {
        object_record_with_payload(
            archive,
            0x1000,
            INSTANCE_REFERENCE_CLASS,
            &instance_reference_payload(definition, transform(1.0, [x, 0.0, 0.0])),
        )
    };
    let mut objects = vec![
        reference(small_definition, 10.0),
        reference(large_definition, 20.0),
        reference(small_definition, 30.0),
        point(1.0),
    ];
    let mut identities = vec![[0x53; 16], [0x54; 16], [0x55; 16], small_member_id];
    for &id in &large_member_ids {
        objects.push(point(2.0));
        identities.push(id);
    }
    let mut scan = scan_with_objects(&objects);
    set_test_units(&mut scan, 1.0);
    for (source_order, id) in identities.into_iter().enumerate() {
        set_identity(
            &mut scan,
            source_order,
            id,
            &format!("copy-{source_order}"),
            None,
            true,
        );
    }
    install_definitions(
        &mut scan,
        vec![
            static_definition(small_definition, &[small_member_id]),
            static_definition(large_definition, &large_member_ids),
        ],
    );
    crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("transaction");
        context.set_copy_element_limit(100);
        context
            .decode_geometry()
            .expect("references over the copy element limit are retained");
        assert_eq!(expand.ctx().resource_refusal(), None);
        let result =
            crate::decode::seal_for_test(context.commit().expect("test decode commit"), false);
        let points = &result.ir().geometry.points;
        assert_eq!(points.len(), 1, "{points:?}");
        assert_eq!(points[0].position().get(), Point3::new(11.0, 0.0, 0.0));
        assert!(result.report().losses.iter().any(|loss| {
            loss.message.contains("2 decode warnings")
                && loss.message.contains("MAX_INSTANCE_COPY_ELEMENTS")
        }));
    });
}

#[test]
fn nested_instance_copy_limit_stops_exponential_expansion() {
    const LEVELS: u8 = 16;
    let archive = ArchiveVersion::V5;
    let point_id = [0xf0; 16];
    let reference = |definition| {
        object_record_with_payload(
            archive,
            0x1000,
            INSTANCE_REFERENCE_CLASS,
            &instance_reference_payload(definition, transform(1.0, [1.0, 0.0, 0.0])),
        )
    };
    let mut objects = vec![
        object_record_with_payload(archive, 1, POINT_CLASS, &point_payload([0.0; 3])),
        reference([1; 16]),
    ];
    let mut identities = vec![point_id, [0x7f; 16]];
    let mut definitions = Vec::new();
    for level in 1..=LEVELS {
        let child = [level + 1; 16];
        let pair = [[0x80 | level; 16], [0xc0 | level; 16]];
        for id in pair {
            objects.push(reference(child));
            identities.push(id);
        }
        definitions.push(static_definition([level; 16], &pair));
    }
    definitions.push(static_definition([LEVELS + 1; 16], &[point_id]));
    let mut scan = scan_with_objects(&objects);
    set_test_units(&mut scan, 1.0);
    for (source_order, id) in identities.into_iter().enumerate() {
        set_identity(&mut scan, source_order, id, "nested", None, true);
    }
    install_definitions(&mut scan, definitions);
    crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("transaction");
        context.set_copy_element_limit(1 << 12);
        context
            .decode_geometry()
            .expect("the exponential reference is retained at the copy limit");
        assert_eq!(expand.ctx().resource_refusal(), None);
        let result =
            crate::decode::seal_for_test(context.commit().expect("test decode commit"), false);
        assert!(result.ir().geometry.points.is_empty());
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("MAX_INSTANCE_COPY_ELEMENTS")));
    });
}

#[test]
fn instance_local_depth_limit_retains_the_reference() {
    let archive = ArchiveVersion::V5;
    let definitions: Vec<_> = (1u8..=65)
        .map(|index| {
            let members = if index == 65 {
                Vec::new()
            } else {
                vec![[index + 1; 16]]
            };
            static_definition([index; 16], &members)
        })
        .collect();
    let objects: Vec<_> = (1u8..=65)
        .map(|index| {
            object_record_with_payload(
                archive,
                0x1000,
                INSTANCE_REFERENCE_CLASS,
                &instance_reference_payload([index; 16], transform(1.0, [0.0; 3])),
            )
        })
        .collect();
    let mut scan = scan_with_objects(&objects);
    set_test_units(&mut scan, 1.0);
    for index in 1u8..=65 {
        set_identity(
            &mut scan,
            usize::from(index - 1),
            [index; 16],
            "reference",
            None,
            true,
        );
    }
    install_definitions(&mut scan, definitions);
    crate::decode::with_expand(&scan, |expand| {
        let mut context = crate::decode::DecodeContext::new(
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            expand,
        )
        .expect("transaction");
        context
            .decode_geometry()
            .expect("65 reference levels exceeding the local cap are retained");
        assert_eq!(expand.ctx().resource_refusal(), None);
        let result =
            crate::decode::seal_for_test(context.commit().expect("test decode commit"), false);
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("instance nesting exceeds 64 levels")));
    });
}
