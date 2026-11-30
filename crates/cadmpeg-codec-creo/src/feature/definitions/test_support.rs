// SPDX-License-Identifier: Apache-2.0
//! Variable-table fixture construction from section coordinates.

use super::{
    FeatureSectionPoint, FeatureVariableRow, FeatureVariableTable, ScalarLane, VariableType,
};

pub(crate) fn with_points(
    mut table: FeatureVariableTable,
    points: Vec<FeatureSectionPoint>,
) -> FeatureVariableTable {
    append_points(&mut table, points);
    table
}

pub(crate) fn append_points(table: &mut FeatureVariableTable, points: Vec<FeatureSectionPoint>) {
    for point in points {
        for (variable_type, value) in [(VariableType::U, point.u), (VariableType::V, point.v)] {
            table.rows.push(FeatureVariableRow {
                variable_type,
                key: point.point_id,
                value: value.map_or(ScalarLane::Undefined, ScalarLane::Value),
                value_body: Vec::new(),
                guess: ScalarLane::Undefined,
                guess_body: Vec::new(),
                known: None,
                homogeneity: None,
                uvar_id: None,
                offset: 0,
            });
            table.declared_count += 1;
        }
    }
}

pub(crate) fn replace_points(table: &mut FeatureVariableTable, points: Vec<FeatureSectionPoint>) {
    let previous_count = table.rows.len();
    table
        .rows
        .retain(|row| !matches!(row.variable_type, VariableType::U | VariableType::V));
    table.declared_count -=
        u32::try_from(previous_count - table.rows.len()).expect("fixture value fits u32");
    append_points(table, points);
}

pub(crate) fn named_trim_tables(entity: u8, vertices: [u8; 2], incident: [u8; 2]) -> Vec<u8> {
    assert!(std::iter::once(entity)
        .chain(vertices)
        .chain(incident)
        .all(|value| value < 0x80));
    let mut payload = b"ent_tab\0\xf1\xf8\x01\xf7\x42\xfb\xe2\
        chains\0\xf8\x01\xf7\x42\xfb\xe2\
        bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x43\xfb\xe3\
        entry_ptr(entity_entry)\0\xe3xid\0\x00ent_mode\0\x00\
        start_vtx\0\xf6end_vtx\0\xf6center_vtx\0\xf6pers_attribs\0\x00\
        \xf2\xf7\x45\xe2\xf7\x44\x00\xe3"
        .to_vec();
    payload.extend_from_slice(&[entity, 0, vertices[0], vertices[1], 0xf6, 0]);
    payload.extend_from_slice(
        b"\xf4\x04\xf7\x42\xe2\
        vert_tab\0\xf1\xf8\x01\xf7\x46\xfb\xe2\
        chains\0\xf8\x01\xf7\x46\xfb\xe2\
        bucket_index\0\x00bucket_xar\0\xf8\x02\xf7\x47\xfb\xe3\xe0\x00\
        ent_ids\0\xf8\x02",
    );
    payload.extend_from_slice(&incident);
    payload.extend_from_slice(b"\xe0\x01vertex_id\0");
    payload.push(vertices[0]);
    payload.extend_from_slice(b"\xe0\x01attribs\0\x00\xf3\xf7\x46\xe2\x00\xf7\x48");
    payload.extend_from_slice(&incident);
    payload.extend_from_slice(&[vertices[1], 0]);
    payload.extend_from_slice(b"p_saved_result\0");
    payload
}
