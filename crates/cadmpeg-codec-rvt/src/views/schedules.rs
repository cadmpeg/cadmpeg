// SPDX-License-Identifier: Apache-2.0
//! Reader for `DBViewSchedule` (`ScheduleSchema`, `ScheduleData`).

use crate::reader::ObjectGraph;
use crate::value::{FieldValue, ObjData};

use super::helpers::{elem_id_u64, nonempty_text, obj_id_i64, text_of};
use super::types::{ScheduleCell, ScheduleField, ScheduleFilter, ScheduleRecord, ScheduleSort};

// resource-cap: MAX_SCHEDULE_ROWS = 2
const MAX_SCHEDULE_ROWS: usize = 2048;
// resource-cap: MAX_SCHEDULE_CELLS_TOTAL = 2
const MAX_SCHEDULE_CELLS_TOTAL: usize = 32_768;

/// Extracts a `DBViewSchedule` schema and stored table cells (if present).
pub(super) fn parse_schedule(graph: &ObjectGraph) -> Option<ScheduleRecord> {
    let root = graph.root()?;
    let rf = &root.fields;

    let mut schema_indices: Vec<usize> = graph
        .objects_of_class("ScheduleSchema")
        .map(|(idx, _)| idx)
        .collect();
    let schema_idx = schema_indices
        .iter()
        .copied()
        .find(|&idx| graph.objects[idx].fields.bool_field("m_isEmbedded") != Some(true))
        .or_else(|| schema_indices.drain(..).next())?;
    let sf = &graph.objects[schema_idx].fields;

    let field_ids = sf.array_field("m_fieldIds").unwrap_or(&[]);
    let field_ptrs = sf.array_field("m_pFields").unwrap_or(&[]);
    let headers = sf.array_field("m_headerSet").unwrap_or(&[]);

    let mut fields = Vec::with_capacity(field_ptrs.len().min(field_ids.len()));
    for (fid_val, fptr_val) in field_ids.iter().zip(field_ptrs.iter()) {
        let Some(fid) = fid_val.as_elem_id() else {
            continue;
        };
        let Some(ptr) = fptr_val.as_ptr() else {
            continue;
        };
        let Some(fidx) = graph.follow(schema_idx, ptr) else {
            continue;
        };
        fields.push(parse_field(fid, fidx, graph, headers));
    }

    let mut filters = Vec::new();
    if let Some(arr) = sf.array_field("m_filterArr") {
        for item in arr {
            if let Some(ptr) = item.as_ptr() {
                if let Some(fidx) = graph.follow(schema_idx, ptr) {
                    if let Some(filter) = parse_filter(&graph.objects[fidx].fields) {
                        filters.push(filter);
                    }
                }
            }
        }
    }

    let mut sorts = Vec::new();
    if let Some(arr) = sf.array_field("m_sortFieldArr") {
        for item in arr {
            if let Some(ptr) = item.as_ptr() {
                if let Some(sidx) = graph.follow(schema_idx, ptr) {
                    if let Some(sort) = parse_sort(&graph.objects[sidx].fields) {
                        sorts.push(sort);
                    }
                }
            }
        }
    }

    let (rows, rows_truncated) = parse_rows(graph);

    let mut flags = 0_u8;
    if sf.bool_field("m_bRefTable").unwrap_or(false) {
        flags |= ScheduleRecord::FLAG_KEY_SCHEDULE;
    }
    if sf.bool_field("m_bMaterialSchedule").unwrap_or(false) {
        flags |= ScheduleRecord::FLAG_MATERIAL_TAKEOFF;
    }
    if sf.bool_field("m_bIncludeLinkedFiles").unwrap_or(false) {
        flags |= ScheduleRecord::FLAG_INCLUDES_LINKED_FILES;
    }
    if sf.bool_field("m_bFilterBySheet").unwrap_or(false) {
        flags |= ScheduleRecord::FLAG_FILTER_BY_SHEET;
    }
    Some(ScheduleRecord {
        name: nonempty_text(rf, "m_viewName").unwrap_or_default(),
        category_id: obj_id_i64(sf, "m_categoryId"),
        itemized: sf.bool_field("m_bInstanceSchedule"),
        flags,
        fields,
        filters,
        sorts,
        rows,
        rows_truncated,
    })
}

fn parse_field(
    id: i64,
    field_idx: usize,
    graph: &ObjectGraph,
    headers: &[FieldValue],
) -> ScheduleField {
    let f = &graph.objects[field_idx].fields;
    let heading = nonempty_text(f, "m_columnHeading").unwrap_or_default();
    let mut groups = Vec::new();
    if let Some(hids) = f.array_field("m_headerIds") {
        for hid_val in hids {
            let Some(hid) = hid_val.as_elem_id() else {
                continue;
            };
            for h in headers {
                let Some(ho) = h.as_obj() else {
                    continue;
                };
                if ho.elem_id("m_id") == Some(hid) {
                    if let Some(cap) = ho.get("m_caption").and_then(text_of) {
                        groups.push(cap.to_owned());
                    }
                    break;
                }
            }
        }
    }
    ScheduleField {
        id,
        heading,
        param_id: obj_id_i64(f, "m_paramElemId"),
        hidden: f.bool_field("m_hidden").unwrap_or(false),
    }
}

fn parse_filter(f: &ObjData) -> Option<ScheduleFilter> {
    let field_id = f.elem_id("m_fieldId")?;
    let filter_type = f.i64_field("m_filterType")?;
    let value_summary = match f.get("m_value").and_then(FieldValue::as_obj) {
        Some(v) => match v.i64_field("m_storageType") {
            Some(1) => v
                .i64_field("m_int")
                .map_or_else(String::new, |n| n.to_string()),
            Some(2) => v
                .f64_field("m_dbl")
                .map_or_else(String::new, |n| format!("{n}")),
            Some(3) => v
                .get("m_str")
                .and_then(text_of)
                .unwrap_or_default()
                .to_owned(),
            Some(4) => v
                .get("m_elemId")
                .and_then(elem_id_u64)
                .map_or_else(String::new, |e| format!("e{e}")),
            _ => String::new(),
        },
        None => String::new(),
    };
    Some(ScheduleFilter {
        field_id,
        filter_type,
        value_summary,
    })
}

fn parse_sort(f: &ObjData) -> Option<ScheduleSort> {
    let field_id = f.elem_id("m_fieldId")?;
    Some(ScheduleSort {
        field_id,
        descending: f.i64_field("m_sortOrder").unwrap_or(0) != 0,
    })
}

fn parse_rows(graph: &ObjectGraph) -> (Vec<Vec<ScheduleCell>>, bool) {
    let Some((data_idx, data_obj)) = graph.objects_of_class("ScheduleData").next() else {
        return (Vec::new(), false);
    };
    let Some(sections) = data_obj.fields.array_field("m_SectionData") else {
        return (Vec::new(), false);
    };
    let mut body_idx = None;
    for item in sections {
        let Some(ptr) = item.as_ptr() else {
            continue;
        };
        let Some(sidx) = graph.follow(data_idx, ptr) else {
            continue;
        };
        if graph.objects[sidx].fields.i64_field("m_index") == Some(1) {
            body_idx = Some(sidx);
            break;
        }
    }
    let Some(body_idx) = body_idx else {
        return (Vec::new(), false);
    };
    let Some(row_ptrs) = graph.objects[body_idx].fields.array_field("m_tableCells") else {
        return (Vec::new(), false);
    };
    let mut rows = Vec::new();
    let mut total_cells = 0_usize;
    let mut truncated = false;
    for rptr_val in row_ptrs {
        if rows.len() >= MAX_SCHEDULE_ROWS || total_cells >= MAX_SCHEDULE_CELLS_TOTAL {
            truncated = true;
            break;
        }
        let Some(rptr) = rptr_val.as_ptr() else {
            continue;
        };
        let Some(ridx) = graph.follow(body_idx, rptr) else {
            continue;
        };
        let Some(cell_ptrs) = graph.objects[ridx].fields.array_field("m_arrCells") else {
            continue;
        };
        let mut row = Vec::with_capacity(cell_ptrs.len().min(64));
        for cptr_val in cell_ptrs {
            if total_cells >= MAX_SCHEDULE_CELLS_TOTAL {
                truncated = true;
                break;
            }
            let Some(cptr) = cptr_val.as_ptr() else {
                continue;
            };
            let Some(cidx) = graph.follow(ridx, cptr) else {
                continue;
            };
            let cf = &graph.objects[cidx].fields;
            let text = || nonempty_text(cf, "m_text").unwrap_or_default();
            let cell = match cf.i64_field("m_cellType").unwrap_or(3) {
                0 => ScheduleCell::Text(text()),
                2 => ScheduleCell::Editable,
                3 => ScheduleCell::Blank,
                6 => ScheduleCell::Computed(text()),
                other => ScheduleCell::Other(other),
            };
            row.push(cell);
            total_cells += 1;
        }
        rows.push(row);
    }
    (rows, truncated)
}
