// SPDX-License-Identifier: Apache-2.0

use super::{integer, pointer, real, sphere_partition};

/// The sphere partition whose body owns one attribute of the definition
/// named `definition`, with the character value `role`.
pub(crate) fn role_partition(definition: &str, role: &str) -> Vec<u8> {
    role_partition_with_identifier(definition, role, None)
}

/// [`role_partition`] whose attribute also holds a `REAL_VALUES` node of the
/// body identifier and the entry ordinal, when `identifier` is set.
pub(crate) fn role_partition_with_identifier(
    definition: &str,
    role: &str,
    identifier: Option<f64>,
) -> Vec<u8> {
    const KEY: u16 = 20;
    const DEFINITION: u16 = 21;
    const VALUES: u16 = 22;
    const ATTRIBUTE: u16 = 23;
    const IDENTIFIER: u16 = 24;
    const BODY: u16 = 2;
    let mut bytes = sphere_partition();
    bytes.truncate(bytes.len() - 4);
    for (kind, index, text) in [(79, KEY, definition), (84, VALUES, role)] {
        bytes.extend_from_slice(&u16::to_be_bytes(kind));
        integer(&mut bytes, u32::try_from(text.len()).unwrap());
        pointer(&mut bytes, index);
        bytes.extend_from_slice(text.as_bytes());
    }
    if let Some(identifier) = identifier {
        bytes.extend_from_slice(&83u16.to_be_bytes());
        integer(&mut bytes, 2);
        pointer(&mut bytes, IDENTIFIER);
        real(&mut bytes, identifier);
        real(&mut bytes, 1.0);
    }
    bytes.extend_from_slice(&80u16.to_be_bytes());
    integer(&mut bytes, 2);
    pointer(&mut bytes, DEFINITION);
    pointer(&mut bytes, 1);
    pointer(&mut bytes, KEY);
    integer(&mut bytes, 9);
    bytes.extend_from_slice(&[0; 8]);
    pointer(&mut bytes, 1);
    bytes.extend_from_slice(&[1; 14]);
    bytes.extend_from_slice(&[1, 2]);
    bytes.extend_from_slice(&81u16.to_be_bytes());
    integer(&mut bytes, if identifier.is_some() { 2 } else { 1 });
    pointer(&mut bytes, ATTRIBUTE);
    integer(&mut bytes, 7);
    pointer(&mut bytes, DEFINITION);
    pointer(&mut bytes, BODY);
    for _ in 0..4 {
        pointer(&mut bytes, 1);
    }
    if identifier.is_some() {
        pointer(&mut bytes, IDENTIFIER);
    }
    pointer(&mut bytes, VALUES);
    bytes.extend_from_slice(&[0, 1, 0, 1]);
    bytes
}

/// A `PartsLiteData` body entry (`solidedge.md` §13.2) with the given flag
/// word, entry kind, body identifier and body name.
pub(crate) fn body_entry(flags: u32, kind: u32, identifier: u32, name: &str) -> Vec<u8> {
    let feature: Vec<u16> = "Feature_1".encode_utf16().chain([0]).collect();
    let mut bytes = b"QQQQ".to_vec();
    for word in [
        8,
        flags,
        0,
        kind,
        identifier,
        1,
        u32::try_from(feature.len()).unwrap(),
    ] {
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    for unit in feature {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let units: Vec<u16> = name.encode_utf16().collect();
    bytes.extend([0; crate::layout::parts_lite_body_name::COUNT]);
    bytes.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}
