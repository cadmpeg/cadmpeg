// SPDX-License-Identifier: Apache-2.0
//! Fixed local occurrence frames with a nonempty instance name.

use super::{common, empty_attribute_frame, exact_component_occurrence, COMPONENT, OCCURRENCE};
use crate::records::feature::assembly_features::DesignComponentOccurrence;
use crate::test_support::indexed_header;
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:Design/BulkStream.dat";
const NAME: &str = "Bracket:Left";
const OWNER: u64 = 277;

/// A fixed frame with owner entity `OWNER` and a closing header after it.
fn fixed_frame(matrix: bool, empty_attributes: bool) -> Vec<u8> {
    if empty_attributes {
        let mut frame = empty_attribute_frame(matrix);
        let owner = if matrix { 351 } else { 223 };
        frame[owner..owner + 8].copy_from_slice(&OWNER.to_le_bytes());
        return frame;
    }
    let mut frame = common(if matrix { 357 } else { 229 }, if matrix { 2 } else { 1 });
    if matrix {
        for (i, value) in [
            1.0_f64, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 3.0, 0.0, 0.0, 1.0, 4.0, 0.0, 0.0, 0.0, 1.0,
        ]
        .into_iter()
        .enumerate()
        {
            frame[209 + i * 8..217 + i * 8].copy_from_slice(&value.to_le_bytes());
        }
        frame[346] = 1;
        frame[347..355].copy_from_slice(&OWNER.to_le_bytes());
    } else {
        frame[208] = 1;
        frame[218] = 1;
        frame[219..227].copy_from_slice(&OWNER.to_le_bytes());
    }
    indexed_header(&mut frame, *b"333", 21);
    frame
}

/// The offset of the instance-name length in `fixed_frame(matrix, empty_attributes)`.
fn name_at(matrix: bool, empty_attributes: bool) -> usize {
    209 + if matrix { 128 } else { 0 } + if empty_attributes { 4 } else { 0 }
}

/// Store `name` as the instance name at `at`, moving every later byte.
fn with_name(mut frame: Vec<u8>, at: usize, name: &str, stored_units: u32) -> Vec<u8> {
    frame[at..at + 4].copy_from_slice(&stored_units.to_le_bytes());
    let units = name
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<_>>();
    frame.splice(at + 4..at + 4, units);
    frame
}

#[test]
fn a_fixed_frame_reads_its_instance_name_and_moves_its_owner() {
    let units = NAME.encode_utf16().count();
    for matrix in [false, true] {
        for empty_attributes in [false, true] {
            let unnamed = fixed_frame(matrix, empty_attributes);
            let empty = exact_component_occurrence(&unnamed, 0, STREAM).expect("unnamed frame");
            assert_eq!(empty.instance_name(), None);
            let at = name_at(matrix, empty_attributes);
            let frame = with_name(unnamed, at, NAME, u32::try_from(units).unwrap());
            let record = exact_component_occurrence(&frame, 0, STREAM).expect("named frame");
            assert_eq!(record.instance_name(), Some(NAME));
            assert_eq!(record.component_guid.as_str(), COMPONENT);
            assert_eq!(record.occurrence_guid.as_str(), OCCURRENCE);
            assert_eq!(record.owner_entity, OWNER);
            assert_eq!(record.occurrence_ordinal(), empty.occurrence_ordinal());
            assert_eq!(record.transform(), empty.transform());
            let wire = json::to_value(&record).unwrap();
            let empty_wire = json::to_value(&empty).unwrap();
            assert_eq!(wire["instance_name"], NAME);
            assert_eq!(
                wire["owner_entity_offset"].as_u64().unwrap(),
                empty_wire["owner_entity_offset"].as_u64().unwrap()
                    + u64::try_from(2 * units).unwrap()
            );
            let decoded: DesignComponentOccurrence = json::from_value(wire.clone()).unwrap();
            assert_eq!(decoded, record);
            let mut renamed = wire.clone();
            renamed["instance_name"] = cadmpeg_core::json!("Bracket");
            assert!(json::from_value::<DesignComponentOccurrence>(renamed).is_err());
            let mut unnamed_wire = wire;
            unnamed_wire["instance_name"] = cadmpeg_core::json!(null);
            assert!(json::from_value::<DesignComponentOccurrence>(unnamed_wire).is_err());
        }
    }
}
