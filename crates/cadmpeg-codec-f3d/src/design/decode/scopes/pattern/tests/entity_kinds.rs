#[test]
fn rectangular_pattern_spacing_direction_admits_each_entity_kind() {
    for entity_kind in [7_u32, 8, 10] {
        let mut bytes = super::spacing_direction_frame();
        bytes[89..93].copy_from_slice(&entity_kind.to_le_bytes());
        let parse = |bytes: &[u8]| {
            super::super::exact_rectangular_pattern_direction(bytes, 0, 221, 20, 23, 10)
        };
        let direction = parse(&bytes).expect("spacing direction");
        assert_eq!(direction.entity_kind, entity_kind);
        assert_eq!(direction.selection_record_index, 23);
        assert_eq!(
            direction.direction().unwrap().as_raw(),
            &cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0)
        );
        let mut flag = bytes.clone();
        flag[93] = 1;
        assert!(parse(&flag).is_none());
        let mut other_kind = bytes;
        other_kind[89..93].copy_from_slice(&9u32.to_le_bytes());
        assert!(parse(&other_kind).is_none());
    }
}
