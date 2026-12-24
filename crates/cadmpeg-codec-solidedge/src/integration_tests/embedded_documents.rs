// SPDX-License-Identifier: Apache-2.0
//! Bodies of an assembly and of the document that it embeds
//! (`docs/formats/solidedge.md` §9.17 and §10).

use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{ProductDefinition, Storage};

use super::*;
use crate::loss::SolidEdgeLossCode;
use test_support::{BodyCopySpec, OccurrenceSpec};

const EPS_POINT_MM: f64 = 1.0e-9;
const EMBEDDED_SITE: u32 = 60;

fn decode(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    SolidEdgeCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}

/// An occurrence turned by 90 degrees about z and moved by (1, 2, 3) m.
fn occurrence() -> OccurrenceSpec {
    OccurrenceSpec {
        rotation: [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
        translation: [1.0, 2.0, 3.0],
        ..OccurrenceSpec::at_identity(10, 50)
    }
}

fn copy() -> BodyCopySpec {
    BodyCopySpec {
        part: 20,
        reference: 21,
        node: 70,
        node_reference: 21,
    }
}

fn copied_body() -> Vec<u8> {
    test_support::role_partition_with_identifier(
        "MONIKER/BODY_ID_ATTRIB",
        "SE 9 Type94",
        Some(20.0),
    )
}

fn root(result: &cadmpeg_ir::codec::DecodeResult) -> &ProductDefinition {
    result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap()
}

fn assert_valid(result: &cadmpeg_ir::codec::DecodeResult) {
    let mut ir = result.ir().clone();
    ir.source = None;
    let report = cadmpeg_ir::validate::validate_neutral(&ir).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
}

#[test]
fn an_embedded_body_copy_is_an_instance_body_in_the_coordinates_of_its_document() {
    let result = decode(test_support::assembly_with_embedded_document(
        &occurrence(),
        EMBEDDED_SITE,
        &copy(),
        Some(copied_body()),
    ));
    let ir = result.ir();
    let [body] = &ir.geometry.bodies[..] else {
        panic!("one body: {:?}", ir.geometry.bodies);
    };
    let root = root(&result);
    assert!(root.bodies.is_empty());
    let [instance] = &root.instance_bodies[..] else {
        panic!("one instance entry: {:?}", root.instance_bodies);
    };
    assert_eq!(instance.bodies, std::slice::from_ref(&body.id));
    assert_eq!(
        instance.occurrence,
        OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(root.occurrences[0].clone()),
            configuration: None,
        }])
    );
    // The part point (10, 0, 0) mm is at (0, 10, 0) R + t in the assembly.
    let point = body
        .transform
        .unwrap()
        .apply_point(Point3::new(1000.0, 2010.0, 3000.0))
        .unwrap()
        .get();
    for (value, expected) in [(point.x, 10.0), (point.y, 0.0), (point.z, 0.0)] {
        assert!(
            (value - expected).abs() < EPS_POINT_MM,
            "{value} {expected}"
        );
    }
    assert!(charged(
        &result,
        SolidEdgeLossCode::AssemblyInstanceBodyAssumed
    ));
    assert!(!charged(
        &result,
        SolidEdgeLossCode::AssemblyEmbeddedBodyUnlinked
    ));
    assert!(!charged(&result, SolidEdgeLossCode::BodyRoleAssumed));
    assert!(!charged(&result, SolidEdgeLossCode::BodiesPending));
    assert_valid(&result);
}

#[test]
fn an_embedded_body_without_a_mutual_link_belongs_to_an_unplaced_definition() {
    let result = decode(test_support::assembly_with_embedded_document(
        &occurrence(),
        EMBEDDED_SITE,
        &BodyCopySpec {
            node_reference: 22,
            ..copy()
        },
        Some(copied_body()),
    ));
    let ir = result.ir();
    let body = &ir.geometry.bodies[0];
    assert_eq!(body.transform, None);
    assert!(root(&result).bodies.is_empty());
    assert!(root(&result).instance_bodies.is_empty());
    let owner = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.bodies.contains(&body.id))
        .unwrap();
    assert_eq!(owner.storage, Storage::Embedded);
    assert!(ir.design.scopes[0].unproduced.contains(&body.id));
    assert!(ir
        .model
        .occurrences
        .iter()
        .all(|occurrence| occurrence.prototype != owner.id));
    assert!(charged(
        &result,
        SolidEdgeLossCode::AssemblyEmbeddedBodyUnlinked
    ));
    assert!(!charged(
        &result,
        SolidEdgeLossCode::AssemblyInstanceBodyAssumed
    ));
    assert_valid(&result);
}

#[test]
fn an_assembly_with_an_occurrence_reports_no_missing_body() {
    let without_body =
        test_support::assembly_with_embedded_document(&occurrence(), EMBEDDED_SITE, &copy(), None);
    let without_document = test_support::assembly_document(
        &[10],
        &[occurrence()],
        &[test_support::SiteSpec {
            id: 50,
            links: Some(["C:\\A\\PART.PAR", "PART.PAR"]),
            long: [None, None],
        }],
    );
    for bytes in [without_body, without_document] {
        let result = decode(bytes);
        assert!(result.ir().geometry.bodies.is_empty());
        assert_eq!(root(&result).occurrences.len(), 1);
        assert!(!charged(&result, SolidEdgeLossCode::BodiesPending));
        assert_valid(&result);
    }
}

#[test]
fn embedded_partition_is_admitted_over_transmit_sharing_its_index_in_either_order() {
    use crate::loss::SolidEdgeLossCode::{PartitionOtherUnread, PrimaryStateAssumed};
    let transmit = plain_transmit(&copied_body());
    for partition_first in [true, false] {
        let mut files =
            test_support::assembly_with_embedded_files(&occurrence(), EMBEDDED_SITE, &copy(), None);
        let pb = (
            format!("JSite{EMBEDDED_SITE}/PARASOLID/STREAM0.P_B"),
            copied_body(),
        );
        let xb = (
            format!("JSite{EMBEDDED_SITE}/PARASOLID/STREAM0.X_B"),
            transmit.clone(),
        );
        if partition_first {
            files.push(pb);
            files.push(xb);
        } else {
            files.push(xb);
            files.push(pb);
        }
        let result = decode(test_support::document_of(&files));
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
                    && loss.message.contains("embedded kernel")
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
fn assembly_and_embedded_document_without_cluster_table_charge_once_per_document() {
    let base = test_support::assembly_with_embedded_files(
        &occurrence(),
        EMBEDDED_SITE,
        &copy(),
        Some(copied_body()),
    );
    let embedded_table = format!("JSite{EMBEDDED_SITE}/PSMclustertable");
    for (drop_root, drop_embedded, expected_losses) in
        [(true, false, 1), (false, true, 1), (true, true, 2)]
    {
        let files: Vec<_> = base
            .iter()
            .filter(|(path, _)| {
                let drop = (drop_root && path == "PSMclustertable")
                    || (drop_embedded && path == &embedded_table);
                !drop
            })
            .cloned()
            .collect();
        let result = decode(test_support::document_of(&files));
        assert_eq!(root(&result).occurrences.len(), 1);
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(root(&result).instance_bodies.len(), 1);
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| loss.code.local_code() == "container.cluster-table-assumed")
                .count(),
            expected_losses,
            "drop_root={drop_root} drop_embedded={drop_embedded}"
        );
        assert_valid(&result);
    }
}

#[test]
fn a_part_without_a_primary_partition_names_what_it_stores() {
    let result = decode(test_support::document(&[(
        "PARASOLID/SKETCH.P_B",
        test_support::sphere_partition(),
    )]));
    assert!(result.ir().geometry.bodies.is_empty());
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "body.decode-pending")
        .unwrap();
    assert!(loss.message.contains("PARASOLID/SKETCH.P_B"));
    assert!(loss.message.contains("0 body entry(ies)"));
}
