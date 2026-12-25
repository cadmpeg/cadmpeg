// SPDX-License-Identifier: Apache-2.0
//! Attribute and entity records that the host codecs and this crate read alike.

/// The face identity family named by the test data.
const FACE_ID: &str = "FACE_ID_2001";

/// The descriptor of the non-pointer field `name`: `n_elements` values of type
/// `data_type`.
///
/// # Panics
///
/// Panics if `name` is longer than 255 bytes.
#[must_use]
pub fn field_descriptor(name: &str, n_elements: u16, data_type: u8) -> Vec<u8> {
    let mut bytes = vec![u8::try_from(name.len()).expect("name length")];
    bytes.extend(name.as_bytes());
    bytes.extend(0u16.to_be_bytes());
    bytes.extend((n_elements + 1).to_be_bytes());
    bytes.extend([1, data_type]);
    if n_elements == 1 {
        bytes.push(1);
    }
    bytes
}

/// Appends the class record and the field record of the attribute `family`.
pub fn append_definition(out: &mut Vec<u8>, family: &str, name_node: u16, definition: u16) {
    out.extend([0x00, 0x4f]);
    out.extend(
        u32::try_from(family.len())
            .expect("family length fits u32")
            .to_be_bytes(),
    );
    out.extend(name_node.to_be_bytes());
    out.extend(family.as_bytes());
    out.extend([0x00, 0x50]);
    let fields: &[u8] = if family == FACE_ID {
        &[9, 9, 1, 1]
    } else {
        &[9, 1]
    };
    out.extend(
        u32::try_from(fields.len())
            .expect("field count")
            .to_be_bytes(),
    );
    out.extend(definition.to_be_bytes());
    out.extend(1_u16.to_be_bytes());
    out.extend(name_node.to_be_bytes());
    out.extend(9000_u32.to_be_bytes());
    out.extend([0; 8]);
    out.extend(1_u16.to_be_bytes());
    out.extend([0; 14]);
    out.extend(fields);
}

/// Serialize one payload list at `list_node` and its instance on `face_attr`
/// at the node after it.
///
/// # Panics
///
/// Panics if `payload` states more values than a `u32` counts.
pub fn append_list_instance(out: &mut Vec<u8>, payload: &[u32], face_attr: u16, list_node: u16) {
    out.extend([0x00, 0x52]);
    out.extend(
        u32::try_from(payload.len())
            .expect("payload length fits u32")
            .to_be_bytes(),
    );
    out.extend(list_node.to_be_bytes());
    for value in payload {
        out.extend(value.to_be_bytes());
    }
    out.extend([0x00, 0x51]);
    out.extend(4_u32.to_be_bytes());
    out.extend((list_node + 1).to_be_bytes());
    out.extend(0_u16.to_be_bytes());
    out.extend((list_node + 2).to_be_bytes());
    out.extend(16_u16.to_be_bytes());
    out.extend(face_attr.to_be_bytes());
    for value in [1_u16, 1, 1, 1, 1, 1, list_node, 1] {
        out.extend(value.to_be_bytes());
    }
}
