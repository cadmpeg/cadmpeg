// SPDX-License-Identifier: Apache-2.0

mod family_assemblies;

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, InspectOptions};
use cadmpeg_ir::codec::{Codec, Confidence, DecodeOptions};

use crate::{test_support, SolidEdgeCodec};

const EPS_SPHERE_RADIUS_MM: f64 = 1.0e-12;
const EPS_RESOLUTION_MM: f64 = 1.0e-15;
/// The Parasolid modeller default linear precision (`parasolid.md` §4).
const MODELLER_DEFAULT_LINEAR_MM: f64 = 1.0e-5;
/// The Parasolid modeller angular precision (`parasolid.md` §4).
const MODELLER_ANGULAR_RADIANS: f64 = 1.0e-11;
const EPS_RING_VERTEX_MM: f64 = 1.0e-9;
/// The null real of the kernel's binary encoding.
const NULL_REAL: f64 = -3.14158e13;

fn detect(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let confidence = SolidEdgeCodec.detect(&ctx, root).unwrap();
    ctx.finish_session().unwrap();
    confidence
}

#[test]
fn family_directory_signature_detects_solid_edge() {
    let bytes = test_support::compound_with("FamilyInfo", "FOAPublishData", test_support::FAMILY);
    assert_eq!(detect(&bytes), Confidence::High);
}

#[test]
fn every_document_class_with_its_entries_is_detected() {
    for class in [
        test_support::PART,
        test_support::SHEET_METAL,
        test_support::ASSEMBLY,
    ] {
        let bytes = test_support::compound_with("PSMroots", "JSitesList", class);
        assert_eq!(detect(&bytes), Confidence::High, "{class:?}");
    }
}

#[test]
fn unlisted_root_class_is_rejected_with_solid_edge_entries() {
    for (first, second) in [("PSMroots", "JSitesList"), ("FamilyInfo", "FOAPublishData")] {
        let bytes = test_support::compound_with(first, second, test_support::OTHER);
        assert_eq!(detect(&bytes), Confidence::No, "{first}");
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
    assert_eq!(detect(&document), Confidence::No);
    assert_eq!(detect(&family), Confidence::No);
}

#[test]
fn entry_names_compare_without_regard_to_case_through_decode_and_inspect() {
    let bytes = test_support::compound_with("psmROOTS", "jsitesLIST", test_support::ASSEMBLY);
    assert_eq!(detect(&bytes), Confidence::High);
    let summary = SolidEdgeCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.entries.len(), 2);
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
}

#[test]
fn family_documents_decode_and_inspect() {
    let bytes = test_support::compound_with("FAMILYinfo", "foaPUBLISHdata", test_support::FAMILY);
    let summary = SolidEdgeCodec
        .inspect(&mut Cursor::new(bytes.clone()), &InspectOptions::default())
        .unwrap();
    assert_eq!(summary.entries.len(), 2);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
        assert_eq!(detect(&bytes), Confidence::No, "{pair:?}");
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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

fn decode_partition(partition: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    let bytes = test_support::with_partitions(&[partition]);
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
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
    let mut partition = test_support::solid_with_cavity_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| {
            node.kind() == cadmpeg_parasolid::records::node_type::FACE && node.index() == 7
        })
        .unwrap()
        .field_range("sense")
        .unwrap();
    partition[range].copy_from_slice(b"?");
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
    let mut partition = test_support::solid_with_cavity_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| {
            node.kind() == cadmpeg_parasolid::records::node_type::FACE && node.index() == 7
        })
        .unwrap()
        .field_range("sense")
        .unwrap();
    partition[range].copy_from_slice(b"?");
    let bytes = test_support::with_partitions(&[partition]);

    let admitted = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let face = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::FACE)
        .unwrap();
    let surface = face.field_range("surface").unwrap();
    let sense_range = face.field_range("sense").unwrap();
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
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::BODY)
        .unwrap()
        .field_range("ref_instance")
        .unwrap();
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
        let result = decode(test_support::document(&streams));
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
fn unreadable_partition_preserves_another_partition() {
    let bytes =
        test_support::with_partitions(&[b"broken".to_vec(), test_support::sphere_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
fn a_partition_of_a_direct_schema_without_field_lists_frames_with_assumed_lists() {
    let mut partition = test_support::sphere_partition();
    let schema = partition
        .windows(13)
        .position(|window| window == b"SCH_999_13006")
        .unwrap();
    partition[schema + 8..schema + 13].copy_from_slice(b"12006");
    let bytes = test_support::with_partitions(&[partition, test_support::sphere_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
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
    let mut partition = test_support::sphere_partition();
    let schema = partition
        .windows(13)
        .position(|window| window == b"SCH_999_13006")
        .unwrap();
    partition[schema + 8..schema + 13].copy_from_slice(b"14006");
    let bytes = test_support::with_partitions(&[partition, test_support::sphere_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let header: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.message
                .contains("unsupported Parasolid partition header")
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.report().losses.iter().any(|loss| loss.code
        == crate::loss::SolidEdgeLossCode::PartitionIncomplete
            .note("")
            .code));
}

/// A fin names an edge node that the partition does not hold. The loop is
/// unreadable in a partition whose node framing ends at its terminator, and
/// undecoded in one whose framing stops before it: the node can lie past the
/// stop.
#[test]
fn a_loop_with_an_unresolved_edge_is_undecoded_after_an_early_stop() {
    let mut partition = test_support::cube_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::FIN)
        .unwrap()
        .field_range("edge")
        .unwrap();
    partition[range].copy_from_slice(&4000u16.to_be_bytes());
    let mut stopped = partition.clone();
    stopped.truncate(stopped.len() - 4);
    for (stream, expected) in [
        (
            partition,
            cadmpeg_ir::unknown::part::record_unreadable_kind(),
        ),
        (stopped, cadmpeg_ir::unknown::part::record_undecoded_kind()),
    ] {
        let result = decode_partition(stream);
        let loops: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.message
                    .contains("a loop does not read: unresolved edge")
            })
            .collect();
        assert!(!loops.is_empty(), "{:?}", result.report().losses);
        assert!(loops.iter().all(|loss| loss.code == expected), "{loops:?}");
    }
}

#[test]
fn carrier_reference_order_preserves_a_closed_cube() {
    let bytes = test_support::with_partitions(&[test_support::cube_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.vertices.len(), 8);
    assert_eq!(ir.geometry.coedges.len(), 24);
    assert_geometry_valid(ir);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code)));
}

#[test]
fn invalid_tolerance_keeps_body_geometry_with_a_loss() {
    let mut partition = test_support::cube_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::FACE)
        .unwrap()
        .field_range("tolerance")
        .unwrap();
    partition[range].copy_from_slice(&(-1.0f64).to_be_bytes());
    let bytes = test_support::with_partitions(&[partition]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::FACE)
        .unwrap()
        .field_range("surface")
        .unwrap();
    partition[range].copy_from_slice(&4000u16.to_be_bytes());
    let bytes = test_support::with_partitions(&[partition]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
fn edge_naming_a_fin_outside_any_loop_reads_through_its_radial_fin() {
    use cadmpeg_parasolid::records::node_type;
    let mut partition = test_support::cube_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let edge = records
        .nodes()
        .find(|node| node.kind() == node_type::EDGE)
        .unwrap();
    let named = edge.pointer("halfedge").unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == node_type::FIN && node.index() == named)
        .unwrap()
        .field_range("backward")
        .unwrap();
    partition[range].copy_from_slice(&1u16.to_be_bytes());
    let bytes = test_support::with_partitions(&[partition]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.faces.len(), 6);
    assert_eq!(ir.geometry.edges.len(), 12);
    assert_eq!(ir.geometry.coedges.len(), 24);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code)));
    assert_geometry_valid(ir);
}

#[test]
fn face_with_no_loop_on_a_plane_is_stated_partial() {
    let mut partition = test_support::disc_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::FACE)
        .unwrap()
        .field_range("loop")
        .unwrap();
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
        .map(|resolution| {
            let mut partition = test_support::sphere_partition();
            let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
                .unwrap()
                .unwrap();
            let range = records
                .nodes()
                .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::BODY)
                .unwrap()
                .field_range("res_linear")
                .unwrap();
            partition[range].copy_from_slice(&resolution.to_be_bytes());
            partition
        })
        .collect();
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::with_partitions(&partitions)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let range = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap()
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::BODY)
        .unwrap()
        .field_range("res_linear")
        .unwrap();
    partition[range].copy_from_slice(&resolution.to_be_bytes());
    partition
}

#[test]
fn an_invalid_body_resolution_leaves_the_largest_stored_resolution() {
    let partitions = [
        sphere_partition_with_resolution(1.0e-12),
        sphere_partition_with_resolution(0.0),
    ];
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::with_partitions(&partitions)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let mut partition = test_support::sphere_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let range = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::BODY)
        .unwrap()
        .field_range("res_linear")
        .unwrap();
    partition[range].copy_from_slice(&0.0f64.to_be_bytes());
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::with_partitions(&[partition])),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::with_partitions(&[
                sphere_partition_without_resolution(),
            ])),
            &DecodeOptions::default(),
        )
        .unwrap();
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
        let result = SolidEdgeCodec
            .decode(
                &mut Cursor::new(test_support::with_partitions(&partitions)),
                &DecodeOptions::default(),
            )
            .unwrap();
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert!((result.ir().tolerances.linear.get() - 1.0e-9).abs() < EPS_RESOLUTION_MM);
        assert_geometry_valid(result.ir());
    }
}

#[test]
fn vertexless_ring_edge_is_bounded_by_one_vertex_on_its_carrier() {
    let bytes = test_support::with_partitions(&[test_support::disc_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 1);
    assert_eq!(ir.geometry.vertices.len(), 1);
    assert_eq!(ir.geometry.points.len(), 1);
    let ends = ir.geometry.edges[0].ends.as_ref().expect("bounded ring");
    assert_eq!(ends.start, ends.end);
    assert_eq!(ends.start, ir.geometry.vertices[0].id);
    let position = ir.geometry.points[0].position().get();
    let radius_mm = 5.0;
    let distance = (position.x * position.x + position.y * position.y).sqrt();
    assert!((distance - radius_mm).abs() < EPS_RING_VERTEX_MM);
    assert!(position.z.abs() < EPS_RING_VERTEX_MM);
    let range = ir.geometry.edges[0]
        .carrier
        .param_range()
        .expect("ring range")
        .get();
    assert!((range[1] - range[0] - std::f64::consts::TAU).abs() < EPS_RING_VERTEX_MM);
    assert_geometry_valid(ir);
}

/// The plane and the cylinder solve to a circle, so no construction names the
/// cylinder, and no face uses it.
#[test]
fn a_support_that_only_a_solved_intersection_names_leaves_the_body_stated() {
    let bytes = test_support::with_partitions(&[test_support::intersection_ring_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 1);
    assert_eq!(ir.geometry.edges.len(), 1);
    assert!(ir.geometry.procedural_curves.is_empty());
    assert_eq!(ir.geometry.surfaces.len(), 1);
    assert_eq!(ir.geometry.surfaces[0].id, ir.geometry.faces[0].surface);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "curve.intersection-support-dropped")
            .count(),
        1
    );
    assert_geometry_valid(ir);
}

/// No chart solves the plane and the swept support, so the intersection curve
/// stays unknown. The swept support keeps its construction and section curve.
#[test]
fn an_unused_procedural_support_stays_with_its_construction() {
    let bytes =
        test_support::with_partitions(&[test_support::intersection_swept_support_partition()]);
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(ir.geometry.faces.len(), 1);
    let support = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id != ir.geometry.faces[0].surface)
        .expect("the swept support stays");
    let construction = support
        .geometry
        .procedural_construction()
        .expect("the support keeps its construction");
    assert!(ir
        .geometry
        .procedural_surfaces
        .iter()
        .any(|procedural| &procedural.id == construction));
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code())
        .collect();
    assert!(!losses.contains(&"curve.intersection-support-dropped"));
    assert!(!losses.contains(&"record.undecoded"));
    assert_geometry_valid(ir);
}

/// A vertexless edge with no carrier is given up with its node's span in the
/// partition stream, from the start of the node sequence after any text
/// header, and drops its loop, coedge, and face.
#[test]
fn a_vertexless_edge_with_no_carrier_is_given_up_at_its_node() {
    let partition = test_support::uncarried_ring_partition();
    let records = cadmpeg_parasolid::records::PrimaryRecords::read(&partition)
        .unwrap()
        .unwrap();
    let edge = records
        .nodes()
        .find(|node| node.kind() == cadmpeg_parasolid::records::node_type::EDGE)
        .unwrap()
        .range();
    let header = b"**END_OF_HEADER\n".to_vec();
    for prefix in [Vec::new(), header] {
        let mut stream = prefix.clone();
        stream.extend_from_slice(&partition);
        let result = decode_partition(stream);
        let geometry = &result.ir().geometry;
        assert!(geometry.edges.is_empty());
        assert!(geometry.faces.is_empty());
        assert!(geometry.loops.is_empty());
        assert!(geometry.coedges.is_empty());
        let charges: Vec<_> = result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
            .collect();
        let [charge] = charges.as_slice() else {
            panic!("one record.undecoded: {charges:?}");
        };
        let offset = prefix.len() + edge.start;
        let span = format!(
            " stream=\"solidedge:PARASOLID/STREAM0.P_B\" offset={offset} length={} given up: \
             a vertexless edge has no carrier: ",
            edge.len()
        );
        assert!(
            charge.message.starts_with("record solidedge:brep:edge#"),
            "{charge:?}"
        );
        assert!(charge.message.contains(&span), "{charge:?}");
        assert_eq!(
            charge
                .provenance
                .as_ref()
                .map(|provenance| provenance.offset),
            Some(u64::try_from(offset).unwrap())
        );
        let dropped = charge
            .message
            .split_once("; dropped=[")
            .and_then(|(_, tail)| tail.split_once(']'))
            .map(|(list, _)| list.split(", ").collect::<Vec<_>>())
            .unwrap();
        for kind in [
            "solidedge:brep:coedge#",
            "solidedge:brep:face#",
            "solidedge:brep:loop#",
        ] {
            assert!(dropped.iter().any(|id| id.starts_with(kind)), "{charge:?}");
        }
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
    let result = SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::with_cluster(&cluster)),
            &DecodeOptions::default(),
        )
        .unwrap();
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
    let result = SolidEdgeCodec
        .decode(
            &mut Cursor::new(test_support::compound()),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(result.ir().model.product_definitions[0].units.is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "units.unread"));
}

fn decode(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

fn loss_codes(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

#[test]
fn full_decode_states_the_feature_order_as_one_timeline() {
    use cadmpeg_ir::design::container::{Container, OrderedKind};
    use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
    use cadmpeg_ir::design::refs::Member;
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMRevolvedProtrusionFunction"),
        Feature::Group,
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMMysteryFunction"),
        Feature::Part("JMRoundFunction"),
    ]));
    let design = &result.ir().design;
    assert_eq!(design.containers.len(), 1);
    let Container::Ordered { kind, members, .. } = &design.containers[0] else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(kind, &OrderedKind::Timeline);
    let ordered: Vec<&FeatureOperation> = members
        .iter()
        .map(|member| {
            let Member::Feature(id) = member else {
                panic!("a timeline member is a feature");
            };
            &design
                .features
                .iter()
                .find(|feature| &feature.id == id)
                .unwrap()
                .definition
                .operation
        })
        .collect();
    let family = FeatureOperation::unresolved;
    assert_eq!(ordered.len(), 6);
    assert_eq!(*ordered[0], family(OperationFamily::Extrude));
    assert_eq!(*ordered[1], family(OperationFamily::Revolve));
    assert_eq!(*ordered[2], family(OperationFamily::Pattern));
    assert_eq!(*ordered[3], family(OperationFamily::Extrude));
    assert!(matches!(
        ordered[4],
        FeatureOperation::Native { kind, .. } if kind.as_str() == "solidedge:JMMysteryFunction"
    ));
    assert_eq!(*ordered[5], family(OperationFamily::Fillet));
    assert_eq!(design.scopes.len(), 1);
    assert_eq!(
        design.scopes[0].definition,
        result.ir().model.product_definitions[0].id
    );
    assert_eq!(
        &design.scopes[0].roots,
        &[design.containers[0].id().clone()]
    );
    let codes = loss_codes(&result);
    for code in [
        "feature.operands-pending",
        "feature.suppression-unread",
        "feature.kind-unknown",
        "body.decode-pending",
    ] {
        assert_eq!(
            codes.iter().filter(|found| *found == code).count(),
            1,
            "{code}"
        );
    }
    assert!(!codes.iter().any(|code| code == "feature.storage-unread"));
    assert!(!codes.iter().any(|code| code == "feature.rollback-unread"));
}

#[test]
fn full_decode_of_a_document_without_features_states_no_design() {
    let result = decode(test_support::feature_document(&[]));
    assert!(result.ir().design.scopes.is_empty());
    assert!(result.ir().design.features.is_empty());
    let codes = loss_codes(&result);
    assert!(!codes.iter().any(|code| code.starts_with("feature.")));
}

#[test]
fn full_decode_reports_a_psm_stream_that_does_not_parse() {
    let mut streams = vec![
        ("PSMcluster0", vec![0_u8; 40]),
        ("PSMspacemap/0x00000000", b"nope".to_vec()),
        ("PSMtypetable", vec![1_u8; 10]),
    ];
    let result = decode(test_support::document(&streams));
    assert!(loss_codes(&result).contains(&"feature.storage-unread".to_owned()));
    assert!(result.ir().design.features.is_empty());
    // A document with no type table runs no feature read.
    streams.pop();
    let result = decode(test_support::document(&streams));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code.starts_with("feature.")));
}

#[test]
fn full_decode_reports_the_opaque_navigator_tail() {
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "FeatureNavigatorObject",
    ];
    for tail in [0, 32] {
        let mut objects: Vec<_> = (1..=3)
            .map(|id| test_support::Object {
                id,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            })
            .collect();
        objects.push(test_support::Object {
            id: 10,
            form: 1,
            flags: 0,
            body: test_support::part_body("JMHoleFunction"),
        });
        let mut body = test_support::navigator_body([1, 2, 3], &[10]);
        body.extend(&[0x5a; 32][..tail]);
        objects.push(test_support::Object {
            id: 5000,
            form: 2,
            flags: 0,
            body,
        });
        let (cluster, map) = test_support::cluster_and_map(&objects);
        let streams = [
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMtypetable", test_support::type_table(&classes, &[])),
        ];
        let result = decode(test_support::document(&streams));
        assert_eq!(result.ir().design.features.len(), 1);
        assert_eq!(
            loss_codes(&result).contains(&"feature.navigator-tail-unread".to_owned()),
            tail == 32
        );
    }
}

#[test]
fn full_decode_reports_features_without_a_navigator() {
    let classes = ["ReferencePlaneObject", "CLSID_JMPart"];
    let objects = [
        test_support::Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        test_support::Object {
            id: 2,
            form: 1,
            flags: 0,
            body: test_support::part_body("JMHoleFunction"),
        },
    ];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let streams = [
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", test_support::type_table(&classes, &[])),
    ];
    let result = decode(test_support::document(&streams));
    assert!(loss_codes(&result).contains(&"feature.navigator-absent".to_owned()));
    // The same cluster with no feature class, as an assembly states it, adds
    // no loss.
    let objects = [test_support::Object {
        id: 1,
        form: 0,
        flags: 0,
        body: vec![0; 8],
    }];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let streams = [
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", test_support::type_table(&classes[..1], &[])),
    ];
    let result = decode(test_support::document(&streams));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code.starts_with("feature.")));
}

#[test]
fn full_decode_states_folder_members_as_features_and_reports_the_folder() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Other("CLSID_JMFeatureGroup"),
        Feature::Part("JMCutoutFunction"),
    ]));
    assert_eq!(result.ir().design.features.len(), 2);
    let codes = loss_codes(&result);
    assert!(codes.iter().any(|code| code == "feature.folder-unread"));
    assert!(!codes.iter().any(|code| code == "feature.kind-unknown"));
}

/// The timeline container and the suppressed state of its features.
fn timeline_of(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> (&cadmpeg_ir::design::container::Container, Vec<Option<bool>>) {
    use cadmpeg_ir::design::dimension::Dimension;
    let design = &result.ir().design;
    let suppressed = design
        .features
        .iter()
        .map(|feature| match &feature.suppressed {
            Some(Dimension::Literal(value)) => Some(*value),
            _ => None,
        })
        .collect();
    (&design.containers[0], suppressed)
}

#[test]
fn full_decode_states_suppression_from_the_part_state_word() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::PartState("JMProtrusionFunction", 0x10),
        Feature::PartState("JMCutoutFunction", 0x00),
        Feature::PartState("JMHoleFunction", 0x02),
    ]));
    let (_, suppressed) = timeline_of(&result);
    assert_eq!(suppressed, vec![Some(true), Some(false), Some(false)]);
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.suppression-unread"));
}

#[test]
fn full_decode_states_group_suppression_from_the_group_state_word() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::GroupState(1),
        Feature::GroupState(0),
        Feature::PartState("JMHoleFunction", 0x10),
    ]));
    let (_, suppressed) = timeline_of(&result);
    assert_eq!(suppressed, vec![Some(true), Some(false), Some(true)]);
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.suppression-unread"));
}

#[test]
fn full_decode_names_a_folder_from_the_names_stream() {
    use cadmpeg_ir::design::container::Container;
    use test_support::Feature;

    // The folder is object 11.
    let features = [
        Feature::Part("JMProtrusionFunction"),
        Feature::Folder(&[12, 13]),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ];
    let result = decode(test_support::feature_document_named(
        &features,
        None,
        &[(10, "Protrusion 1"), (11, "Housing"), (12, "Cut 1")],
    ));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders.len(), 1);
    assert_eq!(folders[0].name.as_deref(), Some("Housing"));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.folder-name-unread"));
    // A names stream with no record of the folder leaves it unnamed.
    let result = decode(test_support::feature_document_named(
        &features,
        None,
        &[(10, "Protrusion 1")],
    ));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders[0].name, None);
    assert_eq!(
        loss_codes(&result)
            .iter()
            .filter(|code| *code == "feature.folder-name-unread")
            .count(),
        1
    );
}

#[test]
fn full_decode_reports_one_suppression_note_for_unreadable_states() {
    use test_support::Feature;

    let result = decode(test_support::feature_document(&[
        Feature::Group,
        Feature::Group,
    ]));
    let (_, suppressed) = timeline_of(&result);
    assert_eq!(suppressed, vec![None, None]);
    let codes = loss_codes(&result);
    assert_eq!(
        codes
            .iter()
            .filter(|code| *code == "feature.suppression-unread")
            .count(),
        1
    );
}

fn rollback_of(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> Option<cadmpeg_ir::design::container::Rollback> {
    use cadmpeg_ir::design::container::Container;
    let (Container::Ordered { rollback, .. }, _) = timeline_of(result) else {
        panic!("the timeline is an ordered container");
    };
    rollback.clone()
}

#[test]
fn full_decode_states_rollback_from_the_navigator_last_feature() {
    use cadmpeg_ir::design::container::{Container, Rollback};
    use test_support::Feature;

    let features = [
        Feature::Part("JMProtrusionFunction"),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ];
    // The middle feature is the last built one: the final feature is rolled
    // back.
    let result = decode(test_support::feature_document_last(&features, Some(11)));
    let (Container::Ordered { members, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(
        rollback_of(&result),
        Some(Rollback::Before(members[2].clone()))
    );
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.rollback-unread"));
    // The final feature is the last built one: nothing is rolled back.
    let result = decode(test_support::feature_document_last(&features, Some(12)));
    assert_eq!(rollback_of(&result), Some(Rollback::End));
    assert!(!loss_codes(&result)
        .iter()
        .any(|code| code == "feature.rollback-unread"));
    // An identifier that no listed feature carries states no rollback and a loss.
    let result = decode(test_support::feature_document_last(&features, Some(99)));
    assert_eq!(rollback_of(&result), None);
    assert_eq!(
        loss_codes(&result)
            .iter()
            .filter(|code| *code == "feature.rollback-unread")
            .count(),
        1
    );
}

#[test]
fn full_decode_states_a_folder_over_consecutive_features() {
    use cadmpeg_ir::design::container::Container;
    use test_support::Feature;

    // Object identifiers are 10 + the listed position: the folder is 11, its
    // members 12 and 13 are timeline features 1 and 2.
    let result = decode(test_support::feature_document(&[
        Feature::Part("JMProtrusionFunction"),
        Feature::Folder(&[12, 13]),
        Feature::Part("JMCutoutFunction"),
        Feature::Part("JMHoleFunction"),
    ]));
    let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
        panic!("the timeline is an ordered container");
    };
    assert_eq!(folders.len(), 1);
    assert_eq!((folders[0].first, folders[0].last), (1, 2));
    assert_eq!(folders[0].name, None);
    let codes = loss_codes(&result);
    assert_eq!(
        codes
            .iter()
            .filter(|code| *code == "feature.folder-name-unread")
            .count(),
        1
    );
    assert!(!codes.iter().any(|code| code == "feature.folder-unread"));
}

#[test]
fn full_decode_reports_a_folder_that_is_not_a_run_of_features() {
    use cadmpeg_ir::design::container::Container;
    use test_support::Feature;

    let cases: [&[Feature<'_>]; 2] = [
        // Members 10 and 13 are timeline features 0 and 2.
        &[
            Feature::Part("JMProtrusionFunction"),
            Feature::Folder(&[10, 13]),
            Feature::Part("JMCutoutFunction"),
            Feature::Part("JMHoleFunction"),
        ],
        // The pair marker is 2.
        &[
            Feature::FolderBadMarker(&[11]),
            Feature::Part("JMCutoutFunction"),
        ],
    ];
    for features in cases {
        let result = decode(test_support::feature_document(features));
        let (Container::Ordered { folders, .. }, _) = timeline_of(&result) else {
            panic!("the timeline is an ordered container");
        };
        assert!(folders.is_empty());
        let codes = loss_codes(&result);
        assert_eq!(
            codes
                .iter()
                .filter(|code| *code == "feature.folder-unread")
                .count(),
            1
        );
    }
}

#[test]
fn full_decode_reports_each_unreadable_feature_when_none_decode() {
    let objects = [test_support::Object {
        id: 5,
        form: 0,
        flags: 0,
        body: test_support::navigator_body([1, 2, 3], &[44, 45]),
    }];
    let (cluster, map) = test_support::cluster_and_map(&objects);
    let result = decode(test_support::document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMtypetable", test_support::type_table(&["Nav"], &[])),
    ]));
    assert!(result.ir().design.features.is_empty());
    assert_eq!(
        loss_codes(&result)
            .iter()
            .filter(|code| *code == "feature.storage-unread")
            .count(),
        3
    );
}

#[test]
fn only_folder_navigator_reports_no_feature() {
    let result = decode(test_support::feature_document(&[
        test_support::Feature::Other("CLSID_JMFeatureGroup"),
    ]));
    assert!(result.ir().design.features.is_empty());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "feature.storage-unread"
            && loss.message.contains("state no feature")));
}

#[test]
fn unknown_body_roles_keep_design_geometry_and_name_the_assumption() {
    for number in [5, 87, 106] {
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
    let result = decode(test_support::document(&[
        ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
        ("PartsLiteData", Vec::new()),
    ]));
    assert!(charged(
        &result,
        crate::loss::SolidEdgeLossCode::BodyDisplayUnread
    ));
}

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
