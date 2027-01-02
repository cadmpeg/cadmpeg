// SPDX-License-Identifier: Apache-2.0
use super::compute_missing_normals;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::ShadedVertex;

#[test]
fn a_long_strip_takes_the_normal_of_its_one_triangle() {
    const LEN: usize = 1 << 20;
    let mut vertices = vec![
        ShadedVertex {
            position: Point3::new(0.0, 0.0, 0.0),
            normal: Vector3::new(0.0, 0.0, 0.0),
        };
        LEN
    ];
    vertices[LEN - 2].position = Point3::new(1.0, 0.0, 0.0);
    vertices[LEN - 1].position = Point3::new(0.0, 1.0, 0.0);
    assert_eq!(compute_missing_normals(&mut vertices), Some(LEN));
    // The winding of a strip turns with each triangle, and this one is odd.
    assert!(vertices
        .iter()
        .all(|vertex| vertex.normal == Vector3::new(0.0, 0.0, -1.0)));
}

#[test]
fn truncated_and_bogus_declared_lengths_are_rejected_without_panicking() {
    assert!(super::parse_info(&[]).is_err());
    assert!(super::parse_info(&[0x01, 0x00, 0x00, 0x01]).is_err());
    assert!(super::parse_level(&[]).is_err());

    let mut level = super::synthetic_level(&[super::SyntheticFace {
        face_num: 1,
        owner_id: Some(1),
        inherited: None,
        style_word: None,
        format: super::VERTEX_FORMAT_UV,
        overstate: false,
    }]);
    for end in 0..level.len() {
        // discarded-value: checking panic freedom across truncated prefixes
        let _ = super::parse_level(&level[..end]);
    }
    // Overwrite vertex_count in the first mesh header with u32::MAX (level header 4 + face header 4 + 4 + 60 + mesh header 8).
    let vertex_count_at = 4 + 4 + 4 + 60 + 8;
    level[vertex_count_at..vertex_count_at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(super::parse_level(&level).is_err());
}
