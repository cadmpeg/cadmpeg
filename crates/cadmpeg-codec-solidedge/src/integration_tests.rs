// SPDX-License-Identifier: Apache-2.0

mod construction_curves;
mod construction_offsets;
mod part_copies;
mod reference_planes;
mod standalone_profiles;

mod edges;
mod embedded_documents;

mod body_targets;
mod family_assemblies;

use cadmpeg_test_support::bytes::put_u32;
use cadmpeg_test_support::detection::confidence;
use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};
use cadmpeg_parasolid::records::node_type;

use crate::{test_support, SolidEdgeCodec};

mod feature_timeline;

const EPS_SPHERE_RADIUS_MM: f64 = 1.0e-12;
const EPS_RESOLUTION_MM: f64 = 1.0e-15;
const EPS_RING_VERTEX_MM: f64 = 1.0e-9;
/// The Parasolid modeller default linear precision (`parasolid.md` §4).
const MODELLER_DEFAULT_LINEAR_MM: f64 = 1.0e-5;
/// The Parasolid modeller angular precision (`parasolid.md` §4).
const MODELLER_ANGULAR_RADIANS: f64 = 1.0e-11;
/// The null real of the kernel's binary encoding.
const NULL_REAL: f64 = -3.14158e13;

#[test]
fn family_directory_signature_detects_solid_edge() {
    let bytes = test_support::compound_with("FamilyInfo", "FOAPublishData", test_support::FAMILY);
    assert_eq!(confidence(&SolidEdgeCodec, &bytes), Confidence::High);
}

#[test]
fn every_document_class_with_its_entries_is_detected() {
    for class in [
        test_support::PART,
        test_support::SHEET_METAL,
        test_support::ASSEMBLY,
    ] {
        let bytes = test_support::compound_with("PSMroots", "JSitesList", class);
        assert_eq!(
            confidence(&SolidEdgeCodec, &bytes),
            Confidence::High,
            "{class:?}"
        );
    }
}

#[test]
fn unlisted_root_class_is_rejected_with_solid_edge_entries() {
    for (first, second) in [("PSMroots", "JSitesList"), ("FamilyInfo", "FOAPublishData")] {
        let bytes = test_support::compound_with(first, second, test_support::OTHER);
        assert_eq!(
            confidence(&SolidEdgeCodec, &bytes),
            Confidence::No,
            "{first}"
        );
        assert!(SolidEdgeCodec
            .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
            .is_err());
        assert!(SolidEdgeCodec
            .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
            .is_err());
    }
}

#[test]
fn root_class_of_the_other_form_is_rejected() {
    let document = test_support::compound_with("PSMroots", "JSitesList", test_support::FAMILY);
    let family = test_support::compound_with("FamilyInfo", "FOAPublishData", test_support::PART);
    assert_eq!(confidence(&SolidEdgeCodec, &document), Confidence::No);
    assert_eq!(confidence(&SolidEdgeCodec, &family), Confidence::No);
}

#[test]
fn entry_names_compare_without_regard_to_case_through_decode_and_inspect() {
    let bytes = test_support::compound_with("psmROOTS", "jsitesLIST", test_support::ASSEMBLY);
    assert_eq!(confidence(&SolidEdgeCodec, &bytes), Confidence::High);
    let summary = SolidEdgeCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.entries.len(), 2);
    test_support::decode(bytes);
}

#[test]
fn family_documents_decode_and_inspect() {
    let bytes = test_support::compound_with("FAMILYinfo", "foaPUBLISHdata", test_support::FAMILY);
    let summary = SolidEdgeCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.entries.len(), 2);
    let result = test_support::decode(bytes);
    assert!(result.ir().geometry.bodies.is_empty());
}

#[test]
fn incomplete_directory_signatures_are_rejected() {
    for pair in [
        ("JSitesList", "Payload"),
        ("PSMroots", "Payload"),
        ("JGlobal", "JSitesList"),
        ("PSMroots", "FamilyInfo"),
    ] {
        let bytes = test_support::compound_with(pair.0, pair.1, test_support::PART);
        assert_eq!(
            confidence(&SolidEdgeCodec, &bytes),
            Confidence::No,
            "{pair:?}"
        );
    }
}

#[test]
fn generic_compound_file_has_no_solid_edge_identity() {
    let bytes = cadmpeg_test_support::compound::compound_fixture();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    assert_eq!(SolidEdgeCodec.detect(&ctx, root).unwrap(), Confidence::No);
    ctx.finish_session().unwrap();
    assert!(SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .is_err());
}

#[test]
fn inspection_lists_compound_streams() {
    let bytes = test_support::compound();
    let summary = SolidEdgeCodec
        .inspect(&mut Cursor::new(bytes), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.entries.len(), 2);
}

#[test]
fn full_decode_reports_pending_bodies() {
    let bytes = test_support::compound();
    let result = test_support::decode(bytes);
    assert!(result.ir().geometry.bodies.is_empty());
    for code in [
        crate::loss::SolidEdgeLossCode::BodiesPending,
        crate::loss::SolidEdgeLossCode::AttributesPending,
    ] {
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.note("").code));
    }
}

#[test]
fn primary_partition_projects_an_exact_sphere_in_millimetres() {
    let bytes = test_support::with_partitions(&[test_support::sphere_partition()]);
    let result = test_support::decode(bytes);
    assert!(result.report().geometry_transferred());
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.regions.len(), 1);
    assert_eq!(ir.geometry.shells.len(), 1);
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Solid
    );
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
        cadmpeg_ir::geometry::SolvedSurfaceGeometry::Sphere(sphere),
    ) = &ir.geometry.surfaces[0].geometry
    else {
        panic!("sphere carrier");
    };
    assert!((sphere.radius().get() - 7.0).abs() < EPS_SPHERE_RADIUS_MM);
    assert_geometry_valid(ir);
}

#[test]
fn the_document_root_lists_the_bodies_of_every_partition() {
    let bytes = test_support::with_partitions(&[
        test_support::sphere_partition(),
        test_support::two_solid_regions_partition(),
    ]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    let [root] = ir.model.product_definitions.as_slice() else {
        panic!("one product definition");
    };
    assert!(root.is_root());
    let bodies: std::collections::BTreeSet<_> =
        ir.geometry.bodies.iter().map(|body| &body.id).collect();
    assert_eq!(root.bodies.len(), bodies.len());
    assert_eq!(
        root.bodies
            .iter()
            .collect::<std::collections::BTreeSet<_>>(),
        bodies
    );
    assert_geometry_valid(ir);
}

#[test]
fn one_body_with_two_solid_regions_stays_one_body() {
    let bytes = test_support::with_partitions(&[test_support::two_solid_regions_partition()]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 2);
    for region in &ir.geometry.regions {
        assert_eq!(region.body, ir.geometry.bodies[0].id);
        assert_eq!(region.stated_shells().count(), 1);
    }
    assert_ne!(ir.geometry.regions[0].id, ir.geometry.regions[1].id);
    assert_geometry_valid(ir);
}

/// The stored span of `field` in the first `kind` node of `partition`.
fn first_field_range(partition: &[u8], kind: u16, field: &str) -> std::ops::Range<usize> {
    cadmpeg_parasolid::records::PrimaryRecords::read(partition)
        .unwrap()
        .unwrap()
        .nodes()
        .find(|node| node.kind() == kind)
        .unwrap()
        .field_range(field)
        .unwrap()
}

/// The cavity solid whose face 7 states no orientation.
fn cavity_with_unoriented_face() -> Vec<u8> {
    let mut partition = test_support::solid_with_cavity_partition();
    let range = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap()
        .nodes()
        .find(|node| node.kind() == node_type::FACE && node.index() == 7)
        .unwrap()
        .field_range("sense")
        .unwrap();
    partition[range].copy_from_slice(b"?");
    partition
}

/// The sphere partition that names schema version `version`.
fn sphere_partition_of_schema(version: [u8; 5]) -> Vec<u8> {
    let mut partition = test_support::sphere_partition();
    let schema = partition
        .windows(13)
        .position(|window| window == b"SCH_999_13006")
        .unwrap();
    partition[schema + 8..schema + 13].copy_from_slice(&version);
    partition
}

fn decode_partition(partition: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    let bytes = test_support::with_partitions(&[partition]);
    test_support::decode(bytes)
}

fn charged(result: &cadmpeg_ir::codec::DecodeResult, code: crate::loss::SolidEdgeLossCode) -> bool {
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == code.note("").code)
}

#[test]
fn void_region_that_owns_a_face_transfers_as_its_own_region() {
    let result = decode_partition(test_support::solid_with_cavity_partition());
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    // The solid region and the cavity region; the exterior void region owns
    // no face and transfers no region.
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 2);
    for region in &ir.geometry.regions {
        assert_eq!(region.body, ir.geometry.bodies[0].id);
        assert_eq!(region.stated_shells().count(), 1);
    }
    for shell in &ir.geometry.shells {
        assert!(ir
            .geometry
            .regions
            .iter()
            .any(|region| region.id == shell.region
                && region.stated_shells().any(|stated| stated == &shell.id)));
    }
    for face in &ir.geometry.faces {
        assert!(ir
            .geometry
            .shells
            .iter()
            .any(|shell| shell.id == face.shell));
    }
    assert!(!charged(
        &result,
        crate::loss::SolidEdgeLossCode::RegionFacesUntransferred
    ));
    assert_geometry_valid(ir);
}

#[test]
fn exterior_void_region_with_a_faceless_shell_transfers_no_region() {
    let result = decode_partition(test_support::solid_regions_with_void_shell_partition());
    let ir = result.ir();
    assert_eq!(ir.geometry.regions.len(), 2);
    assert_eq!(ir.geometry.shells.len(), 2);
    assert_eq!(ir.geometry.faces.len(), 2);
    assert!(!charged(
        &result,
        crate::loss::SolidEdgeLossCode::RegionFacesUntransferred
    ));
    assert_geometry_valid(ir);
}

#[test]
fn region_whose_faces_cannot_be_transferred_charges_a_loss() {
    let partition = cavity_with_unoriented_face();
    let result = decode_partition(partition);
    let ir = result.ir();
    assert_eq!(ir.geometry.faces.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind()));
    assert!(charged(
        &result,
        crate::loss::SolidEdgeLossCode::RegionFacesUntransferred
    ));
    assert_geometry_valid(ir);
}

#[test]
fn a_pinned_decode_refuses_a_face_that_states_no_orientation() {
    let partition = cavity_with_unoriented_face();
    let bytes = test_support::with_partitions(&[partition]);

    let admitted = test_support::decode(bytes.clone());
    let given_up = admitted
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .flat_map(|loss| loss.message.split_whitespace())
        .find(|token| token.starts_with("solidedge:brep:face#"))
        .expect("record.unreadable names the face")
        .to_owned();
    assert!(admitted
        .ir()
        .geometry
        .faces
        .iter()
        .all(|face| face.id.as_str() != given_up));

    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let failure = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect_err("a pinned decode refuses a given-up face");
    let cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection } = &failure else {
        panic!("expected a strict rejection, got {failure:?}");
    };
    assert_eq!(
        rejection.loss().code,
        cadmpeg_ir::unknown::part::record_unreadable_kind()
    );
    assert!(rejection
        .loss()
        .message
        .split_whitespace()
        .any(|token| token == given_up));
}

#[test]
fn a_face_that_states_no_orientation_drops_its_loops_and_coedges() {
    let mut partition = test_support::cube_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let face = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::FACE)
        .unwrap();
    let span = format!(
        " stream=\"solidedge:PARASOLID/STREAM0.P_B\" offset={} length={} given up: ",
        face.range().start,
        face.range().len()
    );
    let range = face.field_range("sense").unwrap();
    partition[range].copy_from_slice(b"?");
    let bytes = test_support::with_partitions(&[partition]);
    let result = test_support::decode(bytes);
    let charges: Vec<&str> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .map(|loss| loss.message.as_str())
        .collect();
    let [charge] = charges.as_slice() else {
        panic!("one record.unreadable: {charges:?}");
    };
    assert!(
        charge.starts_with("record solidedge:brep:face#"),
        "{charge}"
    );
    assert!(charge.contains(&span), "{charge}");
    let orientation: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains("states no orientation"))
        .collect();
    assert_eq!(orientation.len(), 1, "{orientation:?}");
    let dropped = charge
        .split_once("; dropped=[")
        .and_then(|(_, tail)| tail.split_once(']'))
        .map(|(list, _)| list.split(", ").collect::<Vec<_>>())
        .expect("the face's charge names the records dropped with it");
    for kind in ["solidedge:brep:loop#", "solidedge:brep:coedge#"] {
        assert!(dropped.iter().any(|id| id.starts_with(kind)), "{charge}");
    }
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 5);
    assert!(dropped.iter().all(|id| {
        geometry.loops.iter().all(|loop_| loop_.id.as_str() != *id)
            && geometry
                .coedges
                .iter()
                .all(|coedge| coedge.id.as_str() != *id)
    }));
}

fn surfaceless_face(sense: u8) -> cadmpeg_ir::codec::DecodeResult {
    let mut partition = test_support::sphere_partition();
    let surface = first_field_range(&partition, node_type::FACE, "surface");
    let sense_range = first_field_range(&partition, node_type::FACE, "sense");
    partition[surface].copy_from_slice(&1u16.to_be_bytes());
    partition[sense_range].copy_from_slice(&[sense]);
    decode_partition(partition)
}

#[test]
fn face_without_a_surface_keeps_its_stored_orientation() {
    for (sense, expected) in [
        (b'-', cadmpeg_ir::topology::Sense::Reversed),
        (b'+', cadmpeg_ir::topology::Sense::Forward),
    ] {
        let result = surfaceless_face(sense);
        let ir = result.ir();
        assert_eq!(ir.geometry.faces.len(), 1);
        assert_eq!(ir.geometry.faces[0].sense, expected);
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceUnresolved
        ));
        assert_geometry_valid(ir);
    }
}

#[test]
fn body_that_names_an_instance_keeps_its_coordinates_with_a_loss() {
    let plain = decode_partition(test_support::sphere_partition());
    assert!(!charged(
        &plain,
        crate::loss::SolidEdgeLossCode::BodyPlacementUnread
    ));
    assert!(plain.ir().geometry.bodies[0].transform.is_none());
    let mut partition = test_support::sphere_partition();
    let range = first_field_range(&partition, node_type::BODY, "ref_instance");
    partition[range].copy_from_slice(&9u16.to_be_bytes());
    let result = decode_partition(partition);
    assert!(charged(
        &result,
        crate::loss::SolidEdgeLossCode::BodyPlacementUnread
    ));
    assert!(result.ir().geometry.bodies[0].transform.is_none());
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_geometry_valid(result.ir());
}

#[test]
fn construction_role_string_on_a_body_charges_a_construction_loss() {
    use crate::loss::SolidEdgeLossCode::BodyConstruction;
    let role = |definition: &str, text: &str| {
        decode_partition(test_support::role_partition(definition, text))
    };
    let key = "MONIKER/BODY_ID_ATTRIB";
    let construction = role(key, "SE 7.0.0.1 Type96");
    assert!(charged(&construction, BodyConstruction));
    assert_eq!(construction.ir().geometry.bodies.len(), 1);
    assert_eq!(construction.ir().geometry.faces.len(), 1);
    assert!(construction.ir().geometry.bodies[0].visible.is_none());
    assert!(!charged(&role(key, "SE 7.0.0.1 Type86"), BodyConstruction));
    assert!(!charged(&role(key, "SE 7.0.0.1 Type"), BodyConstruction));
    assert!(!charged(&role(key, "Type96"), BodyConstruction));
    assert!(!charged(
        &role("SolidEdge/MNKR_ATTR_CID", "SE 7.0.0.1 Type96"),
        BodyConstruction
    ));
    assert!(!charged(
        &decode_partition(test_support::sphere_partition()),
        BodyConstruction
    ));
}

#[test]
fn display_state_of_a_body_comes_from_the_entry_of_its_identifier() {
    let entries = [
        test_support::body_entry(0x0030_0803, 2, 7, "Body_A"),
        test_support::body_entry(0x0030_0003, 2, 8, "Body_B"),
        test_support::body_entry(0x0030_0003, 1, 1, "Block_1"),
    ]
    .concat();
    let visible = |identifier: Option<f64>, entries: &[u8]| {
        let partition = test_support::role_partition_with_identifier(
            "MONIKER/BODY_ID_ATTRIB",
            "SE 7.0.0.1 Type96",
            identifier,
        );
        let mut streams = vec![("PARASOLID/STREAM0.P_B", partition)];
        if !entries.is_empty() {
            streams.push(("PartsLiteData", entries.to_vec()));
        }
        let result = test_support::decode(test_support::document(&streams));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        result.ir().geometry.bodies[0].visible
    };
    assert_eq!(visible(Some(7.0), &entries), Some(true));
    assert_eq!(visible(Some(8.0), &entries), Some(false));
    assert_eq!(visible(Some(1.0), &entries), Some(false));
    assert_eq!(visible(Some(103.0), &entries), None);
    assert_eq!(visible(Some(7.5), &entries), None);
    assert_eq!(visible(None, &entries), None);
    assert_eq!(visible(Some(7.0), &[]), None);
}

#[test]
fn an_older_entry_states_the_role_that_the_role_string_omits() {
    use crate::loss::SolidEdgeLossCode::{BodyConstruction, BodyDisplayAssumed, BodyRoleAssumed};
    let read = |kind: u32, identifier: u32| {
        let partition = test_support::role_partition_with_identifier(
            "MONIKER/BODY_ID_ATTRIB",
            "SE 7.0.0.1",
            Some(7.0),
        );
        test_support::decode(test_support::document(&[
            ("PARASOLID/STREAM0.P_B", partition),
            (
                "PartsLiteData",
                test_support::older_body_entry(0x0800, kind, identifier),
            ),
        ]))
    };
    let construction = read(2, 7);
    assert!(charged(&construction, BodyConstruction));
    assert!(charged(&construction, BodyRoleAssumed));
    assert!(charged(&construction, BodyDisplayAssumed));
    assert_eq!(construction.ir().geometry.bodies[0].visible, Some(true));
    let design = read(1, 7);
    assert!(!charged(&design, BodyConstruction));
    assert!(charged(&design, BodyRoleAssumed));
    let unrelated = read(2, 8);
    assert!(!charged(&unrelated, BodyConstruction));
    assert!(charged(&unrelated, BodyRoleAssumed));
    assert!(unrelated.ir().geometry.bodies[0].visible.is_none());
}

#[test]
fn unreadable_partition_preserves_another_partition() {
    let bytes =
        test_support::with_partitions(&[b"broken".to_vec(), test_support::sphere_partition()]);
    let result = test_support::decode(bytes);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let header: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains("Parasolid text header is incomplete"))
        .collect();
    assert_eq!(header.len(), 1, "one loss states the partition's defect");
    let given_up: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .collect();
    let [given_up] = given_up.as_slice() else {
        panic!("one given-up partition: {given_up:?}");
    };
    assert!(
        given_up
            .message
            .starts_with("part partition stream=\"solidedge:"),
        "{given_up:?}"
    );
    let stubs = result.ir().native_unknowns("solidedge").unwrap();
    let [stub] = stubs.as_slice() else {
        panic!("one stub: {stubs:?}");
    };
    assert!(given_up.message.contains(&format!("record={}", stub.id)));
    let (_, _, fidelity) = result.into_parts();
    let retained = fidelity.retained_record(stub.id.as_str()).unwrap();
    let mut stream = b"broken".to_vec();
    stream.resize(4096, 0);
    assert_eq!(retained.data(), Some(stream.as_slice()));
}

#[test]
fn a_partition_with_a_broken_sector_chain_leaves_a_stub_with_the_digest_of_its_sectors() {
    let broken = test_support::sphere_partition();
    let mut bytes =
        test_support::with_partitions(&[broken.clone(), test_support::sphere_partition()]);
    // The first partition runs from sector 2 to sector 9. The allocation table
    // is sector 18. Sector 4 now leads back to sector 3.
    put_u32(&mut bytes, 19 * 512 + 4 * 4, 3);
    let result = test_support::decode(bytes);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let given_up: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_unreadable_kind())
        .cloned()
        .collect();
    let [given_up] = given_up.as_slice() else {
        panic!("one given-up partition: {given_up:?}");
    };
    let stubs = result.ir().native_unknowns("solidedge").unwrap();
    let [stub] = stubs.as_slice() else {
        panic!("one stub: {stubs:?}");
    };
    assert!(given_up.message.contains(&format!("record={}", stub.id)));
    let (_, _, fidelity) = result.into_parts();
    let retained = fidelity.retained_record(stub.id.as_str()).unwrap();
    let mut stream = broken;
    stream.resize(4096, 0);
    assert_eq!(retained.data(), None);
    assert_eq!(
        retained.sha256(),
        cadmpeg_ir::hash::sha256_hex(&stream[..3 * 512])
    );
}

#[test]
fn a_partition_of_a_direct_schema_without_field_lists_frames_with_assumed_lists() {
    let partition = sphere_partition_of_schema(*b"12006");
    let bytes = test_support::with_partitions(&[partition, test_support::sphere_partition()]);
    let result = test_support::decode(bytes.clone());
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_geometry_valid(result.ir());
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()),
        "{losses:?}"
    );
    let assumed: Vec<_> = losses
        .iter()
        .filter(|loss| {
            loss.code
                == crate::loss::SolidEdgeLossCode::KernelSchemaFieldsAssumed
                    .note("")
                    .code
        })
        .collect();
    let [assumed] = assumed.as_slice() else {
        panic!("one loss states the assumed field lists: {losses:?}");
    };
    assert!(assumed.message.contains("12006"), "{}", assumed.message);
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let pinned = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("a pinned decode admits assumed field lists");
    assert_eq!(pinned.ir().geometry.bodies.len(), 2);
}

#[test]
fn a_partition_of_an_undecoded_schema_version_gives_up_as_undecoded() {
    let partition = sphere_partition_of_schema(*b"14006");
    let bytes = test_support::with_partitions(&[partition, test_support::sphere_partition()]);
    let result = test_support::decode(bytes.clone());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let header: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .contains("unsupported Parasolid schema SCH_999_14006 in partition header")
        })
        .collect();
    let [given_up] = header.as_slice() else {
        panic!("one loss states the partition: {header:?}");
    };
    assert_eq!(
        given_up.code,
        cadmpeg_ir::unknown::part::record_undecoded_kind()
    );
    let mut options = DecodeOptions::default();
    options.strictness.pinned = true;
    let pinned = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("a pinned decode admits an undecoded partition");
    assert_eq!(pinned.ir().geometry.bodies.len(), 1);
}

#[test]
fn partition_indices_have_separate_identity_spaces() {
    let partition = test_support::sphere_partition();
    let bytes = test_support::with_partitions(&[partition.clone(), partition]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 2);
    assert_ne!(ir.geometry.bodies[0].id, ir.geometry.bodies[1].id);
    assert_geometry_valid(ir);
}

#[test]
fn missing_terminator_keeps_framed_body_nodes() {
    let mut partition = test_support::sphere_partition();
    partition.truncate(partition.len() - 4);
    let bytes = test_support::with_partitions(&[partition]);
    let result = test_support::decode(bytes);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::SolidEdgeLossCode::PartitionIncomplete
            .note("")
            .code));
}

#[test]
fn invalid_tolerance_keeps_body_geometry_with_a_loss() {
    let mut partition = test_support::cube_partition();
    let range = first_field_range(&partition, node_type::FACE, "tolerance");
    partition[range].copy_from_slice(&(-1.0f64).to_be_bytes());
    let bytes = test_support::with_partitions(&[partition]);
    let result = test_support::decode(bytes);
    assert_eq!(result.ir().geometry.faces.len(), 6);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::SolidEdgeLossCode::TopologyToleranceInvalid
            .note("")
            .code));
    assert_geometry_valid(result.ir());
}

#[test]
fn dangling_face_surface_keeps_the_other_faces() {
    let mut partition = test_support::cube_partition();
    let range = first_field_range(&partition, node_type::FACE, "surface");
    partition[range].copy_from_slice(&4000u16.to_be_bytes());
    let bytes = test_support::with_partitions(&[partition]);
    let result = test_support::decode(bytes);
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(
        ir.geometry
            .surfaces
            .iter()
            .filter(|surface| matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. }
                )
            ))
            .count(),
        1
    );
    let codes: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    assert!(codes.contains(
        &crate::loss::SolidEdgeLossCode::SurfaceUnresolved
            .note("")
            .code
    ));
    assert!(!codes.iter().any(cadmpeg_ir::unknown::part::gives_up));
    assert_geometry_valid(ir);
}

#[test]
fn face_with_no_loop_on_a_plane_is_stated_partial() {
    let mut partition = test_support::disc_partition();
    let range = first_field_range(&partition, node_type::FACE, "loop");
    partition[range].copy_from_slice(&1u16.to_be_bytes());
    let result = decode_partition(partition);
    let ir = result.ir();
    assert_eq!(ir.geometry.faces.len(), 1);
    let face = &ir.geometry.faces[0];
    assert!(face.loops.is_partial());
    assert_eq!(face.loops.stated().count(), 0);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::SolidEdgeLossCode::TopologyFaceBoundaryUnstated
            .note("")
            .code
        && loss.message.contains(face.id.as_str())));
    assert_geometry_valid(ir);
}

fn assert_geometry_valid(ir: &cadmpeg_ir::CadIr) {
    let mut geometry = ir.clone();
    geometry.source = None;
    assert!(cadmpeg_ir::validate::validate_neutral(&geometry)
        .unwrap()
        .is_ok());
}

#[test]
fn body_resolution_sets_document_linear_tolerance_in_millimetres() {
    let partitions: Vec<_> = [2.0e-8_f64, 4.0e-8]
        .into_iter()
        .map(sphere_partition_with_resolution)
        .collect();
    let result = test_support::decode(test_support::with_partitions(&partitions));
    let expected_mm = 4.0e-5;
    assert!((result.ir().tolerances.linear.get() - expected_mm).abs() < EPS_RESOLUTION_MM);
    assert_eq!(
        result.ir().tolerances.angular.get(),
        MODELLER_ANGULAR_RADIANS
    );
    assert_geometry_valid(result.ir());
}

/// A sphere partition whose BODY stores `resolution` metres as `res_linear`.
fn sphere_partition_with_resolution(resolution: f64) -> Vec<u8> {
    let mut partition = test_support::sphere_partition();
    let range = first_field_range(&partition, node_type::BODY, "res_linear");
    partition[range].copy_from_slice(&resolution.to_be_bytes());
    partition
}

#[test]
fn an_invalid_body_resolution_leaves_the_largest_stored_resolution() {
    let partitions = [
        sphere_partition_with_resolution(1.0e-12),
        sphere_partition_with_resolution(0.0),
    ];
    let result = test_support::decode(test_support::with_partitions(&partitions));
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert!((result.ir().tolerances.linear.get() - 1.0e-9).abs() < EPS_RESOLUTION_MM);
    assert_geometry_valid(result.ir());
}

#[test]
fn a_container_decode_states_the_modeller_precision() {
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::with_partitions(&[
                test_support::sphere_partition(),
            ])),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert!(result.ir().geometry.bodies.is_empty());
    assert_eq!(
        result.ir().tolerances.linear.get(),
        MODELLER_DEFAULT_LINEAR_MM
    );
    assert_eq!(
        result.ir().tolerances.angular.get(),
        MODELLER_ANGULAR_RADIANS
    );
}

#[test]
fn invalid_body_resolution_keeps_geometry_and_reports_a_loss() {
    let partition = sphere_partition_with_resolution(0.0);
    let result = test_support::decode(test_support::with_partitions(&[partition]));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().tolerances.linear.get(),
        MODELLER_DEFAULT_LINEAR_MM
    );
    let body = result.ir().geometry.bodies[0].id.as_str();
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::SolidEdgeLossCode::BodyResolutionInvalid
            .note("")
            .code
        && loss.message.contains(body)));
    assert_geometry_valid(result.ir());
}

/// The sphere partition under an embedded schema whose BODY declaration
/// deletes `res_linear`.
fn sphere_partition_without_resolution() -> Vec<u8> {
    let base = test_support::sphere_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&base)
        .unwrap()
        .unwrap();
    let description = b": TRANSMIT FILE (partition)";
    let schema = b"SCH_999_999_13006";
    let mut bytes = b"PS".to_vec();
    bytes.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(description);
    bytes.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(schema);
    bytes.extend_from_slice(&250u16.to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes());
    let mut declared = std::collections::BTreeSet::new();
    let mut end = 0;
    for node in records.nodes() {
        let range = node.range();
        bytes.extend_from_slice(&base[range.start..range.start + 2]);
        let is_body = node.kind() == cadmpeg_parasolid::records::node_type::BODY;
        if declared.insert(node.kind()) {
            if is_body {
                bytes.push(22);
                bytes.extend_from_slice(&[b'C'; 8]);
                bytes.push(b'D');
                bytes.extend_from_slice(&[b'C'; 14]);
                bytes.push(b'Z');
            } else {
                bytes.push(255);
            }
        }
        if is_body {
            let resolution = node.field_range("res_linear").unwrap();
            bytes.extend_from_slice(&base[range.start + 2..resolution.start]);
            bytes.extend_from_slice(&base[resolution.end..range.end]);
        } else {
            bytes.extend_from_slice(&base[range.start + 2..range.end]);
        }
        end = range.end;
    }
    bytes.extend_from_slice(&base[end..]);
    bytes
}

#[test]
fn a_body_without_a_stored_resolution_keeps_geometry_and_reports_a_loss() {
    let result = test_support::decode(test_support::with_partitions(&[
        sphere_partition_without_resolution(),
    ]));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().tolerances.linear.get(),
        MODELLER_DEFAULT_LINEAR_MM
    );
    let body = result.ir().geometry.bodies[0].id.as_str();
    let unread = crate::loss::SolidEdgeLossCode::BodyResolutionUnread
        .note("")
        .code;
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == unread && loss.message.contains(body)),
        "{:?}",
        result.report().losses
    );
    assert_geometry_valid(result.ir());
}

#[test]
fn empty_partition_preserves_stated_body_resolution() {
    let mut partition = test_support::sphere_partition();
    let (resolution, first_node) = {
        let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
            .unwrap()
            .unwrap();
        let body = records
            .nodes()
            .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::BODY)
            .unwrap();
        (body.field_range("res_linear").unwrap(), body.range().start)
    };
    let mut empty = partition[..first_node].to_vec();
    empty.extend_from_slice(&[0, 1, 0, 1]);
    partition[resolution].copy_from_slice(&1.0e-12_f64.to_be_bytes());
    for partitions in [[partition.clone(), empty.clone()], [empty, partition]] {
        let result = test_support::decode(test_support::with_partitions(&partitions));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert!((result.ir().tolerances.linear.get() - 1.0e-9).abs() < EPS_RESOLUTION_MM);
        assert_geometry_valid(result.ir());
    }
}

/// A swept ring face whose edge has neither a vertex nor a carrier is
/// dropped with its loop; its surface leaves with it, and the charge names
/// the surface's procedural construction among the records dropped.
#[test]
fn a_dropped_swept_face_names_the_construction_of_its_surface() {
    let kept = decode_partition(test_support::swept_ring_partition(NULL_REAL));
    let [construction] = kept.ir().geometry.procedural_surfaces.as_slice() else {
        panic!("the swept surface has one construction");
    };
    let result = decode_partition(test_support::uncarried_swept_ring_partition(NULL_REAL));
    let geometry = &result.ir().geometry;
    assert!(geometry.faces.is_empty());
    assert!(geometry.procedural_surfaces.is_empty());
    let id = construction.id.as_str();
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                && loss
                    .message
                    .split_once("; dropped=[")
                    .and_then(|(_, tail)| tail.split_once(']'))
                    .is_some_and(|(list, _)| list.split(", ").any(|named| named == id))
        }),
        "{:#?}",
        result.report().losses
    );
}

fn swept_ring_direction(scale: f64) -> f64 {
    let bytes = test_support::with_partitions(&[test_support::swept_ring_partition(scale)]);
    let result = test_support::decode(bytes);
    let geometry = &result.ir().geometry;
    let surface = geometry
        .surfaces
        .iter()
        .find(|candidate| candidate.id == geometry.faces[0].surface)
        .unwrap();
    let cadmpeg_ir::geometry::SurfaceGeometry::Procedural { construction, .. } = &surface.geometry
    else {
        panic!("a swept surface is a procedural surface");
    };
    let procedural = geometry
        .procedural_surfaces
        .iter()
        .find(|candidate| &candidate.id == construction)
        .unwrap();
    let cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition::LinearSweep(sweep) =
        procedural.definition()
    else {
        panic!("a swept surface is a linear sweep");
    };
    let direction = sweep.direction().get();
    assert!(direction.x.abs() < EPS_RING_VERTEX_MM && direction.y.abs() < EPS_RING_VERTEX_MM);
    assert_eq!(Some(sweep.directrix()), geometry.edges[0].carrier.curve());
    assert_eq!(geometry.curves.len(), 1);
    assert_geometry_valid(result.ir());
    direction.z
}

fn patch_swept_surface(
    mut partition: Vec<u8>,
    edit: impl FnOnce(&mut [u8], std::ops::Range<usize>, usize),
) -> Vec<u8> {
    let (section, sweep) = {
        let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
            .unwrap()
            .unwrap();
        let swept = records
            .nodes()
            .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::SWEPT_SURF)
            .unwrap();
        (
            swept.field_range("section").unwrap(),
            swept.field_range("sweep").unwrap().start,
        )
    };
    edit(&mut partition, section, sweep);
    partition
}

#[test]
fn swept_surface_with_a_stated_scale_sweeps_at_unit_parameter_speed_and_charges_assumption() {
    for scale in [0.01, -0.5] {
        assert!((swept_ring_direction(scale) - 1.0).abs() < EPS_RING_VERTEX_MM);
        let result = decode_partition(test_support::swept_ring_partition(scale));
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceSweptScaleAssumed
        ));
        assert!(!charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceUnsupported
        ));
    }
}

#[test]
fn swept_surface_with_a_null_scale_sweeps_at_unit_parameter_speed() {
    assert!((swept_ring_direction(NULL_REAL) - 1.0).abs() < EPS_RING_VERTEX_MM);
    let result = decode_partition(test_support::swept_ring_partition(NULL_REAL));
    assert!(!charged(
        &result,
        crate::loss::SolidEdgeLossCode::SurfaceSweptScaleAssumed
    ));
    assert!(!charged(
        &result,
        crate::loss::SolidEdgeLossCode::SurfaceUnsupported
    ));
}

#[test]
fn swept_surface_with_non_finite_scale_charges_scale_loss() {
    for scale in [f64::NAN, f64::INFINITY] {
        let result = decode_partition(test_support::swept_ring_partition(scale));
        assert!(result.ir().geometry.procedural_surfaces.is_empty());
        assert!(matches!(
            result.ir().geometry.surfaces[0].geometry.solved(),
            Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. })
        ));
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceSweptScaleUnsupported
        ));
        assert!(!charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceUnsupported
        ));
    }
}

#[test]
fn swept_surface_with_unsupported_section_charges_section_loss() {
    for target in [1u16, 2u16] {
        let bytes = patch_swept_surface(
            test_support::swept_ring_partition(NULL_REAL),
            |partition, section, _| {
                partition[section].copy_from_slice(&target.to_be_bytes());
            },
        );
        let result = decode_partition(bytes);
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert!(result.ir().geometry.procedural_surfaces.is_empty());
        assert!(matches!(
            result.ir().geometry.surfaces[0].geometry.solved(),
            Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. })
        ));
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceSweptSectionUnsupported
        ));
        assert!(!charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceUnsupported
        ));
    }
}

#[test]
fn swept_surface_with_degenerate_or_non_unit_sweep_charges_vector_loss() {
    for vector in [[0.0_f64, 0.0, 0.0], [0.0, 0.0, 2.0]] {
        let bytes = patch_swept_surface(
            test_support::swept_ring_partition(NULL_REAL),
            |partition, _, start| {
                for (slot, value) in vector.into_iter().enumerate() {
                    let offset = start + slot * 8;
                    partition[offset..offset + 8].copy_from_slice(&value.to_be_bytes());
                }
            },
        );
        let result = decode_partition(bytes);
        assert!(result.ir().geometry.procedural_surfaces.is_empty());
        assert!(matches!(
            result.ir().geometry.surfaces[0].geometry.solved(),
            Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. })
        ));
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceSweptVectorUnsupported
        ));
        assert!(!charged(
            &result,
            crate::loss::SolidEdgeLossCode::SurfaceUnsupported
        ));
    }
}

#[test]
fn full_decode_states_the_document_unit_system() {
    use cadmpeg_ir::design::units::UnitSymbol;
    use test_support::RecordValue;

    let cluster = test_support::property_set(
        2,
        &[
            ("DefaultDistancePrimary", RecordValue::Word(2, 64)),
            ("DefaultAnglePrimary", RecordValue::Word(2, 357)),
        ],
    );
    let result = test_support::decode(test_support::with_cluster(&cluster));
    let definitions = &result.ir().model.product_definitions;
    assert_eq!(definitions.len(), 1);
    let units = definitions[0].units.as_ref().unwrap();
    assert_eq!(
        (units.length, units.angle),
        (UnitSymbol::In, Some(UnitSymbol::Deg))
    );
}

#[test]
fn full_decode_without_cluster_reports_unread_units() {
    let result = test_support::decode(test_support::compound());
    assert!(result.ir().model.product_definitions[0].units.is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "units.unread"));
}

#[test]
fn unknown_body_roles_keep_design_geometry_and_name_the_assumption() {
    for number in [5, 87, 94, 106] {
        let result = decode_partition(test_support::role_partition(
            "MONIKER/BODY_ID_ATTRIB",
            &format!("SE 7.0.0.1 Type{number}"),
        ));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert!(charged(
            &result,
            crate::loss::SolidEdgeLossCode::BodyRoleAssumed
        ));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code.local_code() == "body.role-assumed"
                && loss.message.contains(&number.to_string())));
    }
}

#[test]
fn empty_display_stream_reports_unread_state() {
    let result = test_support::decode(test_support::document(&[
        ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
        ("PartsLiteData", Vec::new()),
    ]));
    assert!(charged(
        &result,
        crate::loss::SolidEdgeLossCode::BodyDisplayUnread
    ));
}

mod drawings;

mod torus_sheet;

mod unlisted_features;

#[test]
fn geometry_depth_decode_states_no_design_records() {
    use cadmpeg_core::decode::DecodeDepth;
    use test_support::Feature;

    let bytes = test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMRevolvedProtrusionFunction"),
    ]);
    let options = DecodeOptions {
        demand: DecodeDepth::Geometry.into(),
        ..DecodeOptions::default()
    };
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &options)
        .unwrap();
    let ir = result.ir();
    assert!(ir.design.scopes.is_empty());
    assert!(ir.design.containers.is_empty());
    assert!(ir.design.features.is_empty());
    assert!(ir.design.sheet_metal_rules.is_empty());
    assert!(ir.scope_violations().is_empty());
}

mod flange_options;

#[test]
fn shell_wire_members_keep_curves_and_millimetre_points() {
    let result = decode_partition(test_support::wire_members_partition(false));
    let ir = result.ir();
    let shell = &ir.geometry.shells[0];
    assert!(shell.unstated.is_none());
    assert_eq!(
        shell.wire_edges().collect::<Vec<_>>(),
        [&ir.geometry.edges[0].id]
    );
    assert_eq!(
        shell.free_vertices().collect::<Vec<_>>(),
        [&ir.geometry.vertices[2].id]
    );
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    assert_eq!(ir.geometry.vertices.len(), 3);
    assert_eq!(ir.geometry.points.len(), 3);
    assert!(ir.geometry.edges[0].carrier.curve().is_some());
    assert!(matches!(
        &ir.geometry.curves[0].geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Line(_)
        )
    ));
    for (point, expected) in ir.geometry.points.iter().zip([
        cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(2.0, 0.0, 0.0),
        cadmpeg_ir::math::Point3::new(0.0, 3.0, 0.0),
    ]) {
        assert!(point.position().get().distance(expected) < 1.0e-9);
    }
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "topology.wire-unsupported"));
    assert_geometry_valid(ir);
}

#[test]
fn broken_shell_edge_chain_keeps_read_members_and_marks_partial() {
    let result = decode_partition(test_support::wire_members_partition(true));
    assert!(charged(
        &result,
        crate::loss::SolidEdgeLossCode::ChainTruncated
    ));
    assert_eq!(
        result.ir().geometry.shells[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(result.ir().geometry.shells[0].wire_edges().count(), 1);
    assert_geometry_valid(result.ir());
}

#[test]
fn acorn_shell_vertex_keeps_only_shell_owned_vertices() {
    let result = decode_partition(test_support::general_acorn_and_wire_partition(
        test_support::AcornVertexCase::SharedBodyList,
    ));
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::General
    );
    assert_eq!(ir.geometry.shells.len(), 3);
    assert_eq!(ir.geometry.vertices.len(), 4);
    assert_eq!(ir.geometry.edges.len(), 1);
    assert_eq!(
        ir.geometry.shells[0].free_vertices().collect::<Vec<_>>(),
        [&ir.geometry.vertices[0].id]
    );
    assert_eq!(
        ir.geometry.shells[1].free_vertices().collect::<Vec<_>>(),
        [&ir.geometry.vertices[1].id]
    );
    assert_eq!(ir.geometry.shells[2].free_vertices().count(), 0);
    assert_eq!(
        ir.geometry.shells[2].wire_edges().collect::<Vec<_>>(),
        [&ir.geometry.edges[0].id]
    );
    for (vertex, expected) in [
        (
            &ir.geometry.vertices[0],
            cadmpeg_ir::math::Point3::new(0.0, 3.0, 0.0),
        ),
        (
            &ir.geometry.vertices[1],
            cadmpeg_ir::math::Point3::new(0.0, 4.0, 0.0),
        ),
    ] {
        let point = ir
            .geometry
            .points
            .iter()
            .find(|point| point.id == vertex.point)
            .expect("free vertex point");
        assert!(point.position().get().distance(expected) < 1.0e-9);
    }
    assert!(ir
        .geometry
        .shells
        .iter()
        .all(|shell| shell.unstated.is_none()));
    assert_geometry_valid(ir);
}

#[test]
fn free_vertex_referenced_by_edge_is_still_refused() {
    for case in [
        test_support::AcornVertexCase::ShellOwnedEdgeVertex,
        test_support::AcornVertexCase::BodyOwnedEdgeVertex,
    ] {
        let result = decode_partition(test_support::general_acorn_and_wire_partition(case));
        assert!(result.ir().geometry.bodies.is_empty());
        assert!(result.report().losses.iter().any(|loss| {
            loss.code.local_code() == "record.undecoded"
                && loss
                    .message
                    .contains("not implemented yet: free vertex is also referenced by an edge")
        }));
    }
}

#[test]
fn a_part_without_body_storage_decodes_with_an_explicit_absence_message() {
    let bytes = test_support::document(&[]);
    let result = test_support::decode(bytes);
    assert!(result.ir().geometry.bodies.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "body.decode-pending"
            && loss
                .message
                .contains("stores no primary body partition stream")));
}

#[test]
fn a_construction_partition_supplies_construction_bodies() {
    use crate::loss::SolidEdgeLossCode::{BodiesPending, BodyConstruction, PrimaryStateAssumed};
    let key = "MONIKER/BODY_ID_ATTRIB";
    let streams = [
        test_support::sphere_partition(),
        test_support::role_partition(key, "SE 7.0.0.1 Type86"),
        test_support::role_partition(key, "SE 7.0.0.1 Type96"),
    ];
    for partition in streams {
        let result = test_support::decode(test_support::document(&[(
            "PARASOLID/CNSTRCT0.P_B",
            partition,
        )]));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert!(!charged(&result, BodiesPending));
        assert!(!charged(&result, PrimaryStateAssumed));
        let notes = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == BodyConstruction.note("").code)
            .count();
        assert_eq!(notes, 1);
        assert_geometry_valid(result.ir());
    }
}

#[test]
fn an_older_entry_states_the_construction_role_in_a_construction_partition() {
    use crate::loss::SolidEdgeLossCode::BodyConstruction;
    let notes = |kind: u32| {
        let partition = test_support::role_partition_with_identifier(
            "MONIKER/BODY_ID_ATTRIB",
            "SE 7.0.0.1",
            Some(7.0),
        );
        let result = test_support::decode(test_support::document(&[
            ("PARASOLID/CNSTRCT0.P_B", partition),
            (
                "PartsLiteData",
                test_support::older_body_entry(0x0800, kind, 7),
            ),
        ]));
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == BodyConstruction.note("").code)
            .map(|loss| loss.message.contains("without the construction role"))
            .collect::<Vec<_>>()
    };
    // The entry states the role of the only body, so the partition needs no note.
    assert_eq!(notes(2), [false]);
    assert_eq!(notes(1), [true]);
}

/// The `body.construction` messages of a decode, and the node and partition of
/// each body that the body identifiers state.
fn construction_notes(result: &cadmpeg_ir::codec::DecodeResult) -> (Vec<String>, Vec<(u64, u64)>) {
    use crate::loss::SolidEdgeLossCode::BodyConstruction;
    let mut messages: Vec<String> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == BodyConstruction.note("").code)
        .map(|loss| loss.message.clone())
        .collect();
    messages.sort();
    let mut bodies: Vec<(u64, u64)> = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| {
            let (_, key) = body.id.as_str().rsplit_once('#').unwrap();
            let key: u64 = key.parse().unwrap();
            (key & u64::from(u32::MAX), key >> 32)
        })
        .collect();
    bodies.sort_unstable();
    (messages, bodies)
}

fn roleless_note(node: u64, partition: u64) -> String {
    format!(
        "the body of node {node} of partition {partition} is a construction body: its \
         construction partition holds it without the construction role"
    )
}

#[test]
fn each_body_of_a_construction_partition_is_named() {
    let result = test_support::decode(test_support::document(&[(
        "PARASOLID/CNSTRCT0.P_B",
        test_support::two_sphere_bodies_partition(),
    )]));
    let (messages, bodies) = construction_notes(&result);
    let nodes: Vec<u64> = bodies.iter().map(|body| body.0).collect();
    assert_eq!(nodes, [2, 32]);
    let partition = bodies[0].1;
    assert_eq!(bodies[1].1, partition);
    let mut expected = [roleless_note(2, partition), roleless_note(32, partition)];
    expected.sort();
    assert_eq!(messages, expected);
    assert_geometry_valid(result.ir());
}

#[test]
fn equal_nodes_of_two_construction_partitions_are_named_apart() {
    let result = test_support::decode(test_support::document(&[
        ("PARASOLID/CNSTRCT0.P_B", test_support::sphere_partition()),
        ("PARASOLID/CNSTRCT1.P_B", test_support::sphere_partition()),
    ]));
    let (messages, bodies) = construction_notes(&result);
    assert_eq!(bodies.len(), 2);
    assert_eq!((bodies[0].0, bodies[1].0), (2, 2));
    assert_ne!(bodies[0].1, bodies[1].1);
    let mut expected = [roleless_note(2, bodies[0].1), roleless_note(2, bodies[1].1)];
    expected.sort();
    assert_eq!(messages, expected);
}

#[test]
fn a_stated_construction_role_names_the_body_and_its_partition() {
    let result = test_support::decode(test_support::document(&[(
        "PARASOLID/CNSTRCT0.P_B",
        test_support::role_partition("MONIKER/BODY_ID_ATTRIB", "SE 7.0.0.1 Type96"),
    )]));
    let (messages, bodies) = construction_notes(&result);
    assert_eq!(bodies.len(), 1);
    assert_eq!(
        messages,
        [format!(
            "the body of node 2 of partition {} is a construction body, not design geometry",
            bodies[0].1
        )]
    );
}

#[test]
fn a_construction_partition_does_not_change_the_design_partition() {
    use crate::loss::SolidEdgeLossCode::{BodyConstruction, PrimaryStateAssumed};
    let result = test_support::decode(test_support::document(&[
        ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
        ("PARASOLID/CNSTRCT0.P_B", test_support::sphere_partition()),
    ]));
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert!(charged(&result, PrimaryStateAssumed));
    assert!(charged(&result, BodyConstruction));
    assert_geometry_valid(result.ir());
}

fn plain_transmit(partition: &[u8]) -> Vec<u8> {
    let old_desc = b": TRANSMIT FILE (partition)";
    let new_desc = b": TRANSMIT FILE created by modeller version 999";
    let mut prefix = b"PS".to_vec();
    prefix.extend_from_slice(&u32::try_from(old_desc.len()).unwrap().to_be_bytes());
    prefix.extend_from_slice(old_desc);
    assert!(partition.starts_with(&prefix));
    let mut bytes = b"**PART1;\nFORMAT=binary;\nGUISE=transmit;\nKEY=STREAM0;\nFILE=STREAM0.X_B;\n**END_OF_HEADER****\nPS".to_vec();
    bytes.extend_from_slice(&u32::try_from(new_desc.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(new_desc);
    bytes.extend_from_slice(&partition[prefix.len()..]);
    bytes
}

#[test]
fn a_plain_transmit_supplies_body_role_name_and_display_state_without_delta_loss() {
    use crate::loss::SolidEdgeLossCode::{
        BodiesPending, BodyConstruction, BodyNameAssumed, PrimaryStateAssumed,
    };
    let design = plain_transmit(&test_support::role_partition_with_identifier(
        "MONIKER/BODY_ID_ATTRIB",
        "SE 1.0.0.1 Type86",
        Some(7.0),
    ));
    let result = test_support::decode(test_support::document(&[
        ("PARASOLID/STREAM0.X_B", design.clone()),
        (
            "PartsLiteData",
            test_support::body_entry(0x0030_0803, 1, 7, "Body_A"),
        ),
    ]));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].visible, Some(true));
    assert_eq!(
        result.ir().geometry.bodies[0].name.as_deref(),
        Some("Body_A")
    );
    assert!(!charged(&result, BodiesPending));
    assert!(!charged(&result, PrimaryStateAssumed));
    assert!(!charged(&result, BodyConstruction));
    assert!(charged(&result, BodyNameAssumed));
    assert_geometry_valid(result.ir());

    let construction = plain_transmit(&test_support::role_partition_with_identifier(
        "MONIKER/BODY_ID_ATTRIB",
        "SE 1.0.0.1 Type96",
        Some(8.0),
    ));
    let result = test_support::decode(test_support::document(&[(
        "PARASOLID/STREAM0.X_B",
        construction,
    )]));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(charged(&result, BodyConstruction));
    assert!(!charged(&result, PrimaryStateAssumed));
    assert_geometry_valid(result.ir());

    let with_delta = test_support::decode(test_support::document(&[
        ("PARASOLID/STREAM0.X_B", design),
        ("PARASOLID/STREAM0.D_B", Vec::new()),
    ]));
    assert_eq!(with_delta.ir().geometry.bodies.len(), 1);
    let delta_note = with_delta
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == PrimaryStateAssumed.note("").code)
        .expect("delta loss");
    assert!(
        delta_note
            .message
            .contains("primary transmit stream has an unexpected paired delta stream"),
        "{}",
        delta_note.message
    );
}

#[test]
fn partition_is_admitted_over_transmit_sharing_its_index_in_either_order() {
    use crate::loss::SolidEdgeLossCode::{PartitionOtherUnread, PrimaryStateAssumed};
    let transmit = plain_transmit(&test_support::sphere_partition());
    let orders = [
        vec![
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            ("PARASOLID/STREAM0.X_B", transmit.clone()),
        ],
        vec![
            ("PARASOLID/STREAM0.X_B", transmit),
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
        ],
    ];
    for streams in orders {
        let result = test_support::decode(test_support::document(&streams));
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        let unread: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == PartitionOtherUnread.note("").code)
            .collect();
        assert_eq!(unread.len(), 1);
        assert!(
            unread[0].message.contains("STREAM0.X_B"),
            "{}",
            unread[0].message
        );
        assert!(
            !unread[0].message.contains("STREAM0.P_B"),
            "{}",
            unread[0].message
        );
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == PrimaryStateAssumed.note("").code
                    && loss.message.contains("STREAM0.P_B")
                    && loss.message.contains("STREAM0.X_B")
                    && loss
                        .message
                        .contains("assumed to hold the current body state")
            }),
            "{:?}",
            result.report().losses
        );
    }
}

#[test]
fn sole_roleless_body_targets_all_while_multibody_roleless_stays_construction() {
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::options::Targets;
    use test_support::{
        cluster_and_map, document, navigator_body, part_body, part_body_with_profile,
        profile_group, type_table, Member2d, Object, ProfileFrame, DRESSUP_CLASSES,
    };

    let xy = ProfileFrame {
        origin: [0.0, 0.0, 0.0],
        normal: [0.0, 0.0, 1.0],
        x_axis: [1.0, 0.0, 0.0],
    };
    let mut protrusion = part_body("JMProtrusionFunction");
    protrusion[0..4].copy_from_slice(&0_u32.to_le_bytes());
    let mut hole = part_body_with_profile("JMHoleFunction", 68, 101);
    hole[0..4].copy_from_slice(&0_u32.to_le_bytes());
    let end = hole.len() - 72;
    hole.resize(end + 272, 0);
    hole[end + 96..end + 100].copy_from_slice(&400_u32.to_le_bytes());
    hole[end + 208..end + 212].copy_from_slice(&401_u32.to_le_bytes());
    hole[end + 236..end + 240].copy_from_slice(&402_u32.to_le_bytes());
    let mut prop = vec![0_u8; 72];
    prop[4..12].copy_from_slice(&0.010_f64.to_le_bytes());
    let mut objects = vec![
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 3,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 9,
            form: 1,
            flags: 0,
            body: protrusion,
        },
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: hole,
        },
        Object {
            id: 400,
            form: 18,
            flags: 0,
            body: prop,
        },
        Object {
            id: 401,
            form: 14,
            flags: 0,
            body: 16.0_f64.to_le_bytes().to_vec(),
        },
        Object {
            id: 402,
            form: 14,
            flags: 0,
            body: 1.0_f64.to_le_bytes().to_vec(),
        },
        Object {
            id: 5000,
            form: 4,
            flags: 0,
            body: navigator_body([1, 2, 3], &[9, 10]),
        },
    ];
    objects.extend(profile_group(
        100,
        &xy,
        1,
        200,
        &[Member2d::Hole([0.0, 0.0])],
    ));
    let (cluster, map) = cluster_and_map(&objects);
    let types = type_table(&DRESSUP_CLASSES, &[]);
    let sole = test_support::decode(document(&[
        ("PSMcluster0", cluster.clone()),
        ("PSMspacemap/0x00000000", map.clone()),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", types.clone()),
        ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
    ]));
    assert_eq!(sole.ir().geometry.bodies.len(), 1);
    let hole_op = sole
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Hole(hole) => Some(hole),
            _ => None,
        })
        .expect("expected hole feature");
    assert_eq!(hole_op.targets, Some(Targets::All));
    assert!(sole.report().losses.iter().any(|loss| {
        loss.code.local_code() == "body.role-assumed" && loss.message.contains("sole-body checks")
    }));

    let multi = test_support::decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", test_support::cluster_table(&[0])),
        ("PSMtypetable", types),
        (
            "PARASOLID/STREAM0.P_B",
            test_support::two_sphere_bodies_partition(),
        ),
    ]));
    assert_eq!(multi.ir().geometry.bodies.len(), 2);
    let multi_hole = multi
        .ir()
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Hole(hole) => Some(hole),
            _ => None,
        })
        .expect("expected hole feature in multi-body partition");
    assert_ne!(multi_hole.targets, Some(Targets::All));
    assert!(multi.report().losses.iter().any(|loss| {
        loss.code.local_code() == "body.role-assumed"
            && loss.message.contains("treated as a construction body")
    }));
}
