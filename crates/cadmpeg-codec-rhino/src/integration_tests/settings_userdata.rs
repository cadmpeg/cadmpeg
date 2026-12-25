// SPDX-License-Identifier: Apache-2.0
//! Render-settings class-userdata retention contracts.

use super::assert_retained_without_unit_binding;
use crate::chunks::ArchiveVersion;

fn render_settings_record(archive: ArchiveVersion) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(1);
    body.extend(1234_i32.to_le_bytes());
    body.extend(567_i32.to_le_bytes());
    body.extend(144.5_f64.to_le_bytes());
    body.extend(2_u32.to_le_bytes());
    body.extend([1, 2, 3, 4]);
    body.extend(2_i32.to_le_bytes());
    body.extend([5, 6, 7, 8]);
    body.extend([9, 10, 11, 12]);
    body.extend(crate::test_support::test_dump::utf16_bytes(
        "background.png",
    ));
    body.extend([1, 0, 1, 0, 1, 0, 1, 0, 1, 1, 0]);
    body.extend(3_i32.to_le_bytes());
    body.extend(2_i32.to_le_bytes());
    body.extend(2048_i32.to_le_bytes());
    body.extend(1024_i32.to_le_bytes());
    body.extend(1.25_f64.to_le_bytes());
    body.extend([0xaa, 0xbb]);
    let child = crate::test_support::test_dump::anonymous_chunk(archive, 0, &body);
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x2000_803d,
        &child,
        std::slice::from_ref(&(0..child.len())),
    )
}

#[test]
fn document_length_render_settings_are_retained_without_a_physical_binding() {
    for unit in [Some(0), Some(255), None] {
        let result = assert_retained_without_unit_binding(
            unit,
            &render_settings_record(ArchiveVersion::V8),
            "rhino:opaque:record#10000015-2000803d-",
            &crate::loss::RhinoLossCode::PresentationRecordDropped.kind(),
        );
        let namespace = result.ir().native.namespace_any("rhino").unwrap();
        assert!(namespace.arenas()["render_settings"].is_empty());
    }
}
