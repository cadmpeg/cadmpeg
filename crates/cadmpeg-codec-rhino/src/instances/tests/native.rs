// SPDX-License-Identifier: Apache-2.0
//! Inserts of definitions that hold objects stated as native features.

use super::support::{install_definitions, static_definition};
use crate::chunks::ArchiveVersion;
use crate::container::Scan;
use crate::test_support::test_dump::{
    instance_reference_payload, object_record_with_payload, point_payload, polyedge_scan_objects,
    scan_with_objects, set_identity, set_test_units, transform, INSTANCE_REFERENCE_CLASS,
    POINT_CLASS,
};
use crate::test_support::{
    cage_payload, native_feature, native_features, native_option, option_points, text_option,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::BodyKind;

const ARCHIVE: ArchiveVersion = ArchiveVersion::V5;
const DEFINITION: [u8; 16] = [0x61; 16];
const SOLID: [u8; 16] = [0x51; 16];
const NATIVE: [u8; 16] = [0x52; 16];
const INSERT: [u8; 16] = [0x71; 16];

fn insert(translation: [f64; 3]) -> Vec<u8> {
    object_record_with_payload(
        ARCHIVE,
        0x1000,
        INSTANCE_REFERENCE_CLASS,
        &instance_reference_payload(DEFINITION, transform(1.0, translation)),
    )
}

fn cage_record() -> Vec<u8> {
    object_record_with_payload(
        ARCHIVE,
        0x2000_0000,
        crate::cage::CLASS.to_wire(),
        &cage_payload(),
    )
}

fn solid_record() -> Vec<u8> {
    object_record_with_payload(
        ARCHIVE,
        0x10,
        crate::test_support::test_archive::BREP_CLASS,
        &crate::test_support::test_archive::solid_flagged_brep_payload(1),
    )
}

/// A definition of the solid record, a record that states a native feature,
/// and one insert of both.
fn block(records: &[Vec<u8>]) -> Scan<'static> {
    let mut scan = scan_with_objects(records);
    set_identity(&mut scan, 0, SOLID, "solid", None, true);
    set_identity(&mut scan, 1, NATIVE, "native", None, true);
    set_identity(&mut scan, 2, INSERT, "insert", None, true);
    install_definitions(
        &mut scan,
        vec![static_definition(DEFINITION, &[SOLID, NATIVE])],
    );
    scan
}

#[test]
fn an_insert_of_a_solid_and_a_cage_states_both() {
    let records = [solid_record(), cage_record(), insert([10.0, 0.0, 0.0])];
    let result = crate::decode::decode_for_test(&block(&records));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let cage = native_feature(result.ir(), "nurbs_cage");
    let points = option_points(native_option(cage, "control_points"));
    assert_eq!(points[0], [10.0, 0.0, 0.0]);
    assert_eq!(points[7], [17.0, 0.0, 0.0]);
    // The same objects outside a block charge the same losses.
    let free = crate::decode::decode_for_test(&scan_with_objects(&[solid_record(), cage_record()]));
    assert_eq!(result.ir().geometry.bodies[0].kind, BodyKind::Solid);
    assert_eq!(
        result.ir().geometry.faces.len(),
        free.ir().geometry.faces.len()
    );
    let codes = |result: &cadmpeg_ir::codec::DecodeResult| {
        let mut codes = result
            .report()
            .losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        codes.dedup();
        codes
    };
    assert_eq!(codes(&result), codes(&free));
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).expect("rules");
    assert!(validation.is_ok(), "{validation:#?}");
}

#[test]
fn an_insert_of_a_polyedge_keeps_the_other_members() {
    let polyedge = polyedge_scan_objects().pop().expect("polyedge record");
    let records = [
        object_record_with_payload(ARCHIVE, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
        polyedge,
        insert([10.0, 0.0, 0.0]),
    ];
    let result = crate::decode::decode_for_test(&block(&records));
    assert_eq!(
        result.ir().geometry.points[0].position().get(),
        Point3::new(11.0, 2.0, 3.0)
    );
    native_feature(result.ir(), "polyedge_reference");
}

#[test]
fn each_insert_of_a_cage_states_its_own_feature() {
    let records = [
        object_record_with_payload(ARCHIVE, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
        cage_record(),
        insert([10.0, 0.0, 0.0]),
        insert([20.0, 0.0, 0.0]),
    ];
    let mut scan = block(&records);
    set_identity(&mut scan, 3, [0x72; 16], "second", None, true);
    let result = crate::decode::decode_for_test(&scan);
    let cages = native_features(result.ir(), "nurbs_cage");
    let first = cages
        .iter()
        .map(|cage| option_points(native_option(cage, "control_points"))[0])
        .collect::<Vec<_>>();
    assert_eq!(first, [[10.0, 0.0, 0.0], [20.0, 0.0, 0.0]]);
    assert_ne!(cages[0].id, cages[1].id);
}

#[test]
fn an_insert_of_a_morph_control_is_marked_unstated() {
    let captives = 0_i32.to_le_bytes();
    let chunk = |major: i32, minor: i32, body: &[u8]| {
        let mut payload = major.to_le_bytes().to_vec();
        payload.extend(minor.to_le_bytes());
        payload.extend(body);
        crate::test_support::test_dump::crc_chunk(ARCHIVE, 0x4000_8000, &payload)
    };
    let identity = transform(1.0, [0.0; 3])
        .concat()
        .into_iter()
        .flat_map(f64::to_le_bytes)
        .collect::<Vec<_>>();
    let mut content = 3_i32.to_le_bytes().to_vec();
    content.extend(chunk(1, 0, &identity));
    content.extend(chunk(1, 0, &cage_payload()));
    content.extend(chunk(1, 0, &captives));
    content.extend(chunk(1, 0, &0_i32.to_le_bytes()));
    let records = [
        object_record_with_payload(ARCHIVE, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
        object_record_with_payload(
            ARCHIVE,
            0x20_0000,
            crate::morph::CLASS.to_wire(),
            &chunk(2, 0, &content),
        ),
        insert([10.0, 0.0, 0.0]),
    ];
    let result = crate::decode::decode_for_test(&block(&records));
    let morph = native_feature(result.ir(), "morph_control");
    assert!(morph.unstated.is_some());
    assert_eq!(native_option(morph, "variant"), Some(&text_option("cage")));
    assert_eq!(native_option(morph, "end.control_points"), None);
    assert_eq!(result.ir().geometry.points.len(), 1);
}

#[test]
fn a_cage_states_its_fields_and_is_counted_as_transferred() {
    for (unit, scale) in [(25.4, 25.4), (1000.0, 1000.0)] {
        let records = [cage_record()];
        let mut scan = scan_with_objects(&records);
        set_identity(&mut scan, 0, NATIVE, "cage", None, true);
        let crate::objects::ObjectRecord::Framed(object) = &mut scan.objects[0] else {
            panic!("test object is framed");
        };
        object.identity.name = "lattice".to_owned();
        set_test_units(&mut scan, unit);
        let result = crate::decode::decode_for_test(&scan);
        let cage = native_feature(result.ir(), "nurbs_cage");
        assert_eq!(cage.name.as_deref(), Some("lattice"));
        assert_eq!(
            option_points(native_option(cage, "control_points"))[7],
            [7.0 * scale, 0.0, 0.0]
        );
        assert!(cage.unstated.is_none());
        // The fixture's other charge names its nil record identity.
        assert!(result.report().losses.iter().all(|loss| {
            loss.code == crate::loss::RhinoLossCode::ObjectRecordCensus.kind()
                || loss.message.contains("nil object UUID")
        }));
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message == "decoded 1/1 Rhino object records"));
        let validation = cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone())
            .expect("rules");
        assert!(validation.is_ok(), "{validation:#?}");
    }
}

#[test]
fn a_rejected_insert_states_no_feature() {
    let records = [
        object_record_with_payload(ARCHIVE, 1, POINT_CLASS, &point_payload([1.0, 2.0, 3.0])),
        cage_record(),
        insert([10.0, 0.0, 0.0]),
    ];
    let mut scan = block(&records);
    // The cage decodes first; the second member names no object.
    install_definitions(
        &mut scan,
        vec![static_definition(DEFINITION, &[NATIVE, [0x59; 16]])],
    );
    let result = crate::decode::decode_for_test(&scan);
    assert!(native_features(result.ir(), "nurbs_cage").is_empty());
    let validation =
        cadmpeg_ir::validate_neutral(result.ir(), result.report().losses.clone()).expect("rules");
    assert!(validation.is_ok(), "{validation:#?}");
}
