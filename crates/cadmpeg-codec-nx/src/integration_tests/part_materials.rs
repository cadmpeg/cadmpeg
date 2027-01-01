// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the materials of a part.

use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::physics::PhysicsTarget;
use cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream;
use cadmpeg_test_support::losses::charged_kind;

use crate::layout::segment_stream_wrapper_c0_33 as wrapper;
use crate::loss::NxLossCode;
use crate::test_support::test_bytes::zlib_compress;
use crate::test_support::test_materials::{
    objects, section, Body, FIRST_SEGMENT, MATERIAL, SECOND_SEGMENT,
};
use crate::test_support::test_prt::ug_part_prt;
use crate::test_support::test_sections::segmented_payload;
use crate::test_support::{assert_valid_ir, decode_prt};

/// The segment of a body image with its own stream.
fn image() -> Vec<u8> {
    let stream = zlib_compress(&topology_partition_stream());
    let mut bytes = vec![0; wrapper::LEN];
    let length = u32::try_from(stream.len()).unwrap();
    for (at, word) in [
        (0, 0xc000_0000),
        (4, length),
        (wrapper::HEADER_CODE, wrapper::HEADER_CODE_VALUE),
    ] {
        bytes[at..at + 4].copy_from_slice(&word.to_le_bytes());
    }
    bytes[wrapper::VERSION..][..2].copy_from_slice(&wrapper::VERSION_VALUE.to_le_bytes());
    bytes.extend(stream);
    bytes
}

fn part(objects: &[Vec<u8>]) -> DecodeResult {
    decode_prt(ug_part_prt(segmented_payload(&[
        (1, 1, section(objects)),
        (u32::from(FIRST_SEGMENT), 16, image()),
        (u32::from(SECOND_SEGMENT), 16, image()),
    ])))
}

fn charges(result: &DecodeResult, code: NxLossCode) -> usize {
    charged_kind(&result.report().losses, &code.kind()).len()
}

#[test]
fn a_body_has_the_material_that_names_it() {
    for (bodies, count) in [(&[Body::Second][..], 1), (&[Body::First, Body::Second], 2)] {
        let result = part(&objects(bodies));
        let ir = result.ir();
        assert_valid_ir(ir);
        assert_eq!(ir.geometry.bodies.len(), 2, "{:?}", result.report().losses);
        let [material] = ir.model.physical_materials.as_slice() else {
            panic!("one material");
        };
        assert_eq!(material.name.as_deref(), Some("Alloy"));
        assert_eq!(material.density, None);
        let attributes = &ir.model.attributes;
        let library = attributes.iter().find(|found| found.name == "library");
        assert_eq!(
            library.unwrap().values,
            [Some(AttributeValue::String("steels.xml".to_owned()))]
        );
        let masses = &ir.model.mass_properties;
        assert_eq!(masses.len(), count);
        assert!(masses
            .iter()
            .all(|mass| mass.material.as_ref() == Some(&material.id)));
        let PhysicsTarget::Body { body } = &masses[count - 1].target.entity else {
            panic!("a body");
        };
        assert_eq!(body, &ir.geometry.bodies[1].id);
        assert_eq!(
            charges(&result, NxLossCode::MaterialValuesNotTransferred),
            1
        );
        assert_eq!(charges(&result, NxLossCode::MaterialBodyUnresolved), 0);
        assert_eq!(charges(&result, NxLossCode::MaterialNotTransferred), 0);
    }
}

#[test]
fn a_material_that_does_not_read_is_charged() {
    let mut objects = objects(&[Body::First]);
    objects[MATERIAL].truncate(20);
    let result = part(&objects);
    assert!(result.ir().model.physical_materials.is_empty());
    assert_eq!(charges(&result, NxLossCode::MaterialNotTransferred), 1);
}

#[test]
fn two_sections_with_materials_are_charged_and_give_none() {
    let section = section(&objects(&[Body::First]));
    let result = decode_prt(ug_part_prt(segmented_payload(&[
        (1, 1, section.clone()),
        (2, 1, section),
    ])));
    assert!(result.ir().model.physical_materials.is_empty());
    assert_eq!(charges(&result, NxLossCode::MaterialNotTransferred), 1);
}

#[test]
fn a_part_without_a_body_image_has_its_materials() {
    let payload = segmented_payload(&[(1, 1, section(&objects(&[Body::First])))]);
    let result = decode_prt(ug_part_prt(payload));
    assert_valid_ir(result.ir());
    let [material] = result.ir().model.physical_materials.as_slice() else {
        panic!("one material");
    };
    assert_eq!(material.name.as_deref(), Some("Alloy"));
    assert!(result.ir().model.mass_properties.is_empty());
    assert_eq!(charges(&result, NxLossCode::MaterialBodyUnresolved), 1);
}
