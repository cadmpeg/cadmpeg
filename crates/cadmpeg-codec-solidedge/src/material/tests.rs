// SPDX-License-Identifier: Apache-2.0
//! The material and density of §2.3, from synthetic documents.

use std::io::Cursor;

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::physics::PhysicsTarget;

use super::{STREAM, UNIT_MASS, UNIT_VOLUME};
use crate::test_support::{document, role_partition, variable_table};
use crate::SolidEdgeCodec;

const ROLE: &str = "MONIKER/BODY_ID_ATTRIB";
const DESIGN: &str = "SE 7.0.0.1 Type86";
/// `cc024fca-6eb5-11ce-8aa2-08003601e988` in stored byte order.
const FORMAT: [u8; 16] = [
    0xca, 0x4f, 0x02, 0xcc, 0xb5, 0x6e, 0xce, 0x11, 0x8a, 0xa2, 0x08, 0x00, 0x36, 0x01, 0xe9, 0x88,
];
const DENSITY: f64 = 7850.0;

pub(crate) fn text(value: &str) -> Vec<u8> {
    let units: Vec<u16> = value.encode_utf16().chain([0]).collect();
    let mut bytes = 31_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    bytes.extend(units.into_iter().flat_map(u16::to_le_bytes));
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    bytes
}

fn real(value: f64) -> Vec<u8> {
    let mut bytes = 5_u32.to_le_bytes().to_vec();
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes
}

pub(crate) fn property_set(properties: &[(u32, Vec<u8>)]) -> Vec<u8> {
    let mut entries = Vec::new();
    let mut values = Vec::new();
    let first = 8 + 8 * properties.len();
    for (id, value) in properties {
        entries.extend_from_slice(&id.to_le_bytes());
        entries.extend_from_slice(&u32::try_from(first + values.len()).unwrap().to_le_bytes());
        values.extend_from_slice(value);
    }
    let mut bytes = vec![0; 28];
    bytes[..2].copy_from_slice(&0xfffe_u16.to_le_bytes());
    bytes[24] = 1;
    bytes.extend_from_slice(&FORMAT);
    bytes.extend_from_slice(&48_u32.to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(first + values.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(&u32::try_from(properties.len()).unwrap().to_le_bytes());
    bytes.extend_from_slice(&entries);
    bytes.extend_from_slice(&values);
    bytes
}

fn table(density: f64) -> Vec<u8> {
    variable_table(2, &[(2, density), (3, 0.001)])
}

fn variable(name: &str, unit: u32, value: f64) -> Vec<u8> {
    let units: Vec<u16> = name.encode_utf16().collect();
    let mut bytes = vec![0; 4];
    for word in [17, u32::try_from(units.len()).unwrap()] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend(units.into_iter().flat_map(u16::to_le_bytes));
    bytes.extend_from_slice(&unit.to_le_bytes());
    bytes.extend_from_slice(&value.to_le_bytes());
    bytes
}

fn decode(streams: &[(&str, Vec<u8>)]) -> DecodeResult {
    SolidEdgeCodec
        .decode(
            &mut Cursor::new(document(streams)),
            &DecodeOptions::default(),
        )
        .unwrap()
}

fn material_losses(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .filter(|code| code.starts_with("material."))
        .collect()
}

fn assert_valid(result: &DecodeResult) {
    let errors: Vec<_> = cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= cadmpeg_ir::report::Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn assert_density(result: &DecodeResult, expected: f64) {
    let [properties] = result.ir().model.mass_properties.as_slice() else {
        panic!("expected one mass-properties record");
    };
    let density = properties.density.unwrap().get() * 1.0e9;
    assert!((density - expected).abs() <= 1.0e-9 * expected, "{density}");
}

#[test]
fn a_design_body_states_the_material_and_its_density() {
    let result = decode(&[
        (
            STREAM,
            property_set(&[
                (3, text("Synthetic Steel")),
                (20, text("Grey")),
                (27, real(2.0e11)),
                (31, real(0.0)),
            ]),
        ),
        ("CustomPropertyVariableInfo", table(DENSITY)),
        ("PARASOLID/STREAM0.P_B", role_partition(ROLE, DESIGN)),
    ]);
    assert_valid(&result);
    assert_density(&result, DENSITY);
    let ir = result.ir();
    let [material] = ir.model.physical_materials.as_slice() else {
        panic!("expected one material");
    };
    assert_eq!(material.name.as_deref(), Some("Synthetic Steel"));
    let properties = &ir.model.mass_properties[0];
    assert_eq!(properties.material.as_ref(), Some(&material.id));
    assert_eq!(
        properties.target.entity,
        PhysicsTarget::Body {
            body: ir.geometry.bodies[0].id.clone()
        }
    );
    let kept: Vec<_> = ir
        .model
        .attributes
        .iter()
        .filter(|attribute| {
            matches!(&attribute.target.entity, AttributeTarget::Record { id, .. }
                if id.as_str() == material.id.as_str())
        })
        .map(|attribute| (attribute.name.as_str(), attribute.values.clone()))
        .collect();
    assert!(kept.contains(&(
        "Face Style",
        vec![Some(AttributeValue::String("Grey".into()))]
    )));
    assert!(kept.contains(&("Modulus of Elasticity", vec![AttributeValue::float(2.0e11)])));
    assert!(kept.contains(&("Elongation", vec![AttributeValue::float(0.0)])));
    let untyped: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "material.property-untyped")
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(untyped.len(), 1);
    assert!(untyped[0].contains("Modulus of Elasticity"));
    assert!(!untyped[0].contains("Elongation"));
    assert_eq!(material_losses(&result), ["material.property-untyped"]);
}

#[test]
fn a_mass_and_volume_of_another_density_keep_the_table_density_with_a_loss() {
    let volume = 2.0e-6;
    for (mass, losses) in [
        (DENSITY * volume, &[][..]),
        (
            2.0 * DENSITY * volume,
            &["material.density-disagrees".to_owned()][..],
        ),
    ] {
        let mut parts = variable("Volume", UNIT_VOLUME, volume);
        parts.extend(variable("Mass", UNIT_MASS, mass));
        let result = decode(&[
            (STREAM, property_set(&[(3, text("Synthetic Steel"))])),
            ("CustomPropertyVariableInfo", table(DENSITY)),
            ("PartsLiteData", parts),
        ]);
        assert_density(&result, DENSITY);
        assert_eq!(material_losses(&result), losses);
    }
}

#[test]
fn a_named_material_without_a_density_adds_a_loss() {
    let set = || (STREAM, property_set(&[(3, text("Synthetic Steel"))]));
    let mut other_unit = table(DENSITY);
    other_unit[8 + 12] = 1;
    for streams in [
        vec![set()],
        vec![set(), ("CustomPropertyVariableInfo", table(0.0))],
        vec![set(), ("CustomPropertyVariableInfo", other_unit)],
    ] {
        let result = decode(&streams);
        assert_valid(&result);
        assert_eq!(material_losses(&result), ["material.density-unread"]);
        assert_eq!(result.ir().model.physical_materials.len(), 1);
        assert!(result.ir().model.mass_properties[0].density.is_none());
    }
}

#[test]
fn a_negative_density_without_a_material_name_adds_a_loss() {
    let result = decode(&[("CustomPropertyVariableInfo", table(-1.0))]);
    assert_valid(&result);
    assert_eq!(material_losses(&result), ["material.density-unread"]);
}

#[test]
fn a_property_set_that_does_not_read_keeps_the_density() {
    let good = property_set(&[(3, text("Synthetic Steel"))]);
    let mut other_format = good.clone();
    other_format[28] ^= 1;
    let mut long_count = good.clone();
    long_count[52..56].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut outside = good.clone();
    outside[60..64].copy_from_slice(&u32::MAX.to_le_bytes());
    for set in [
        other_format,
        long_count,
        outside,
        good[..40].to_vec(),
        property_set(&[(20, text("Grey"))]),
    ] {
        let result = decode(&[
            (STREAM, set),
            ("CustomPropertyVariableInfo", table(DENSITY)),
        ]);
        assert_eq!(material_losses(&result), ["material.record-unread"]);
        assert!(result.ir().model.physical_materials.is_empty());
        assert_density(&result, DENSITY);
    }
}

#[test]
fn duplicate_property_ids_do_not_emit_duplicate_attribute_ids() {
    let mut zero_sections = property_set(&[(3, text("Synthetic Steel"))]);
    zero_sections[24..28].copy_from_slice(&0_u32.to_le_bytes());
    let bad = decode(&[(STREAM, zero_sections)]);
    assert_eq!(material_losses(&bad), ["material.record-unread"]);
    assert!(bad.ir().model.physical_materials.is_empty());

    let result = decode(&[(
        STREAM,
        property_set(&[
            (3, text("Synthetic Steel")),
            (24, real(1.1e-5)),
            (24, real(2.2e-5)),
        ]),
    )]);
    assert_eq!(result.ir().model.physical_materials.len(), 1);
    assert_valid(&result);
    let mut ids = std::collections::BTreeSet::new();
    for attribute in &result.ir().model.attributes {
        assert!(
            ids.insert(attribute.id.clone()),
            "duplicate attribute id {}",
            attribute.id
        );
    }
}
