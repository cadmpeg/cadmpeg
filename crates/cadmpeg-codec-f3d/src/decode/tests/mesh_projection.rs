// SPDX-License-Identifier: Apache-2.0

use crate::loss::F3dLossCode;

#[test]
fn mesh_assignment_preserves_current_name_and_reports_unresolved_body() {
    use cadmpeg_ir::tessellation::Meshed;
    let mut losses = Vec::new();
    let (current, source) =
        super::super::mesh_assignment("f3d:mesh#1", Some("Gear"), true, &mut losses).unwrap();
    assert!(
        matches!(current, Meshed::Definition { name: Some(name), .. } if name.as_str() == "Gear")
    );
    assert!(source.is_none());
    assert!(losses.is_empty());
    let (unresolved, source) =
        super::super::mesh_assignment("f3d:mesh#2", Some("Old"), false, &mut losses).unwrap();
    assert!(matches!(unresolved, Meshed::Unresolved));
    assert_eq!(source.unwrap().object_id.as_str(), "f3d:mesh#2");
    assert_eq!(losses.len(), 1);
    assert_eq!(losses[0].code, F3dLossCode::MeshStateUnresolved.kind());
    assert!(losses[0].message.contains("f3d:mesh#2"));
}

#[test]
fn split_output_group_is_current_but_source_group_is_not() {
    let mut bytes = vec![0; 21];
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 128]);
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.push(0);
    let reference = |target: u32| {
        let mut result = [0; 11];
        result[0] = 1;
        result[1..5].copy_from_slice(&target.to_le_bytes());
        result
    };
    for target in [81, 82, 83, 84, 85] {
        bytes.extend_from_slice(&reference(target));
    }
    bytes.extend_from_slice(&0u32.to_le_bytes());
    bytes.extend_from_slice(&reference(81));
    bytes.push(0);
    assert!(super::super::mesh_group_is_output(&bytes, 82));
    assert!(!super::super::mesh_group_is_output(&bytes, 81));
    assert!(!super::super::mesh_group_is_output(
        &bytes[..bytes.len() - 1],
        82
    ));
    bytes[21..25].copy_from_slice(&0u32.to_le_bytes());
    assert!(!super::super::mesh_group_is_output(&bytes, 82));
}
