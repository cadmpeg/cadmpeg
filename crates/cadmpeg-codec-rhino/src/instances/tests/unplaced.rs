// SPDX-License-Identifier: Apache-2.0
//! Definitions that no reference names.

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{ProductDefinition, Storage};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::{BodyKind, EdgeCarrier};

use super::support::{install_definitions, static_definition};
use crate::chunks::ArchiveVersion;
use crate::instances::DefinitionKind;
use crate::loss::RhinoLossCode;
use crate::test_support::test_archive::segment_curve_payload;
use crate::test_support::test_dump::{
    circle_payload, instance_reference_payload, mesh_payload, object_record_with_payload,
    point_payload, scan_with_objects, set_identity, transform, ARC_CURVE_CLASS,
    INSTANCE_REFERENCE_CLASS, MESH_CLASS, NURBS_CURVE_CLASS, POINT_CLASS,
};
use crate::wire::Uuid;

const ARCHIVE: ArchiveVersion = ArchiveVersion::V5;
const DEFINITION: [u8; 16] = [0x61; 16];

fn point() -> Vec<u8> {
    object_record_with_payload(ARCHIVE, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0]))
}

fn line() -> Vec<u8> {
    let payload = segment_curve_payload(3, &[0.0, 0.0, 0.0, 2.0, 0.0, 0.0]);
    object_record_with_payload(ARCHIVE, 4, NURBS_CURVE_CLASS, &payload)
}

fn circle() -> Vec<u8> {
    object_record_with_payload(ARCHIVE, 4, ARC_CURVE_CLASS, &circle_payload())
}

fn mesh() -> Vec<u8> {
    object_record_with_payload(ARCHIVE, 0x20, MESH_CLASS, &mesh_payload())
}

fn reference(definition: [u8; 16]) -> Vec<u8> {
    object_record_with_payload(
        ARCHIVE,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(definition, transform(1.0, [10.0, 0.0, 0.0])),
    )
}

fn id(order: usize) -> [u8; 16] {
    [0x51 + u8::try_from(order).expect("few objects"); 16]
}

/// Decodes `objects`, whose UUIDs are [`id`] of their positions.
fn decode(
    objects: &[Vec<u8>],
    definitions: Vec<crate::instances::InstanceDefinition>,
) -> DecodeResult {
    let mut scan = scan_with_objects(objects);
    for order in 0..objects.len() {
        set_identity(
            &mut scan,
            order,
            id(order),
            &format!("object-{order}"),
            Some([10, 20, 30, 0]),
            true,
        );
    }
    install_definitions(&mut scan, definitions);
    let result = crate::decode::decode_for_test(&scan);
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .is_ok());
    result
}

fn unplaced(result: &DecodeResult) -> Vec<&ProductDefinition> {
    result
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| !definition.is_root())
        .collect()
}

fn retained(result: &DecodeResult) -> Vec<&str> {
    cadmpeg_test_support::losses::charged_kind(
        &result.report().losses,
        &RhinoLossCode::ObjectFamilyNotTransferred.kind(),
    )
}

#[test]
fn an_unplaced_definition_owns_its_members_in_its_own_coordinates() {
    let members = [id(0), id(1), id(2), id(3)];
    let mut block = static_definition(DEFINITION, &members);
    block.name = "Block".to_owned();
    block.description = "two curves, a point, and a mesh".to_owned();
    let result = decode(&[line(), circle(), point(), mesh(), point()], vec![block]);

    let [definition] = unplaced(&result)[..] else {
        panic!("one block definition");
    };
    assert_eq!(definition.storage, Storage::Embedded);
    assert_eq!(definition.source_name.as_deref(), Some("Block"));
    assert_eq!(
        definition.description.as_deref(),
        Some("two curves, a point, and a mesh")
    );
    assert_eq!(
        definition
            .native_ref
            .as_ref()
            .map(cadmpeg_ir::ids::Identity::as_str),
        Some(crate::product::definition_id(Uuid::from_wire(DEFINITION)).as_str())
    );
    assert!(result.ir().model.occurrences.is_empty());

    let geometry = &result.ir().geometry;
    assert_eq!(definition.bodies.len(), 3);
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("the root");
    let [loose] = root.bodies.as_slice() else {
        panic!("the root owns the point outside the block");
    };
    assert!(!definition.bodies.contains(loose));
    assert!(geometry
        .bodies
        .iter()
        .all(|body| body.kind == BodyKind::Wire && body.color.is_some()));

    let ends: Vec<_> = geometry
        .edges
        .iter()
        .map(|edge| {
            (
                edge.ends.is_some(),
                matches!(edge.carrier, EdgeCarrier::Bounded(..)),
            )
        })
        .collect();
    assert_eq!(ends.len(), 2);
    assert!(ends.contains(&(true, true)), "the line has two vertices");
    assert!(ends.contains(&(false, false)), "the circle has none");
    let stored: Vec<_> = geometry
        .points
        .iter()
        .map(|point| point.position().get())
        .collect();
    for position in [
        Point3::new(0.0, 0.0, 0.0),
        Point3::new(2.0, 0.0, 0.0),
        Point3::new(1.0, 2.0, 3.0),
    ] {
        assert!(stored.contains(&position), "{position:?}");
    }
    let [mesh] = result.ir().model.tessellations.as_slice() else {
        panic!("one mesh");
    };
    assert!(matches!(
        &mesh.of,
        Meshed::Definition { definition: owner, .. } if *owner == definition.id
    ));
    assert!(retained(&result).is_empty());
}

#[test]
fn a_definition_that_a_reference_names_is_not_stated_apart() {
    let result = decode(
        &[line(), reference(DEFINITION)],
        vec![static_definition(DEFINITION, &[id(0)])],
    );
    assert!(unplaced(&result).is_empty());
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.ir().geometry.edges.is_empty());
}

#[test]
fn an_unplaced_definition_that_does_not_read_whole_is_retained_whole() {
    let other = [0x62; 16];
    let text = object_record_with_payload(ARCHIVE, 0x200, [0xab; 16], &[0]);
    let mut unset = static_definition(DEFINITION, &[id(0)]);
    unset.kind = DefinitionKind::Unset;
    let cases = [
        (
            vec![line(), text],
            vec![static_definition(DEFINITION, &[id(0), id(1)])],
            "has no reading as a body or a mesh",
        ),
        (
            vec![line(), reference(other), point()],
            vec![
                static_definition(DEFINITION, &[id(0), id(1)]),
                static_definition(other, &[id(2)]),
            ],
            "is an instance reference",
        ),
        (
            vec![line()],
            vec![static_definition(DEFINITION, &[id(0), [0x7f; 16]])],
            "is missing",
        ),
        (
            vec![line()],
            vec![static_definition(DEFINITION, &[id(0), id(0)])],
            "lists a member twice",
        ),
        (vec![line()], vec![unset], "its type is unset"),
    ];
    for (objects, definitions, reason) in cases {
        let result = decode(&objects, definitions);
        assert!(unplaced(&result).is_empty(), "{reason}");
        assert!(result.ir().geometry.bodies.is_empty(), "{reason}");
        assert!(result.ir().geometry.curves.is_empty(), "{reason}");
        assert!(!retained(&result).is_empty(), "{reason}");
        assert!(
            result.report().losses.iter().any(|loss| {
                loss.code == RhinoLossCode::ObjectDecodeDiagnostic.kind()
                    && loss.message.contains(reason)
            }),
            "{reason}: {:?}",
            result.report().losses
        );
    }
}

#[test]
fn one_member_belongs_to_one_unplaced_definition() {
    let other = [0x62; 16];
    let result = decode(
        &[line()],
        vec![
            static_definition(DEFINITION, &[id(0)]),
            static_definition(other, &[id(0)]),
        ],
    );
    assert_eq!(unplaced(&result).len(), 1);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.report().losses.iter().any(|loss| loss
        .message
        .contains("another unplaced definition holds its member")));
}

#[test]
fn a_reference_that_does_not_read_leaves_every_definition_undecided() {
    let broken = object_record_with_payload(ARCHIVE, 0x1000, INSTANCE_REFERENCE_CLASS, &[0x10]);
    let result = decode(
        &[line(), broken],
        vec![static_definition(DEFINITION, &[id(0)])],
    );
    assert!(unplaced(&result).is_empty());
    assert!(result.ir().geometry.curves.is_empty());
    assert!(!retained(&result).is_empty());
}
