// SPDX-License-Identifier: Apache-2.0
//! Revit element/type parameters, categories, graphic styles, project info,
//! display units, keynotes, phase filters, export settings, and extensible
//! storage.

pub(crate) mod builtins;
pub(crate) mod emit;
pub(crate) mod extensible_storage;
pub(crate) mod units;

#[cfg(test)]
mod tests;

use crate::model::{
    CategoryEntry, ElementParamRaw, ElementSummary, ExportSettingEntry, GStyleEntry,
    KeynoteTableEntry, ParamBindingEntry, ParamDefEntry, ParamKind, PhaseFilterEntry,
    ProjectInfoEntry, RvtModel,
};
use crate::reader::{EsCatalog, ObjectGraph};
use crate::value::{format_guid, FieldValue};

/// Unpacks a Windows `COLORREF` (`0x00BBGGRR`) integer into `[r, g, b]`.
pub(crate) fn colorref_to_rgb(val: u64) -> Option<[u8; 3]> {
    let v = u32::try_from(val).ok()?;
    Some([
        u8::try_from(v & 0xff).ok()?,
        u8::try_from((v >> 8) & 0xff).ok()?,
        u8::try_from((v >> 16) & 0xff).ok()?,
    ])
}

/// Captures element-level parameters, type links, default category, and
/// Extensible Storage entities from every decoded element record regardless of
/// which module owns its class handler.
pub(crate) fn capture_element_data(
    elem: &mut ElementSummary,
    graph: &ObjectGraph,
    es_catalog: &EsCatalog,
    model: &mut RvtModel,
) {
    if elem.name.is_none() {
        if let Some(root) = graph.root() {
            if let Some(sym_ptr) = root.field("m_symbolInfo").and_then(FieldValue::as_ptr) {
                if !sym_ptr.is_null() {
                    if let Some(sym_idx) = graph.follow(0, sym_ptr) {
                        if let Some(sym_name) = graph
                            .objects
                            .get(sym_idx)
                            .and_then(|o| o.field("m_name"))
                            .and_then(FieldValue::as_str)
                            .filter(|s| !s.is_empty())
                        {
                            elem.name = Some(sym_name.to_owned());
                        }
                    }
                }
            }
        }
    }
    if elem.category_id.is_none() {
        elem.category_id = builtins::class_default_category(&elem.class_name);
    }
    if let Some(root) = graph.root() {
        if elem.type_id.is_none() {
            for field in [
                "m_masterSymbolId",
                "m_WallAttributesId",
                "m_floorAttributesId",
                "m_ceilingAttributesId",
                "m_roofAttributesId",
                "m_stairsAttrId",
                "m_stairsRailingAttrId",
                "m_attrId",
            ] {
                if let Some(id) = root
                    .field(field)
                    .and_then(FieldValue::as_elem_id)
                    .filter(|&v| v > 0)
                    .and_then(|v| u64::try_from(v).ok())
                {
                    elem.type_id = Some(id);
                    break;
                }
            }
        }
        if elem.created_phase_id.is_none() {
            elem.created_phase_id = root
                .field("m_createdPhaseId")
                .and_then(FieldValue::as_elem_id)
                .filter(|&v| v > 0)
                .and_then(|v| u64::try_from(v).ok());
        }
        if elem.demolished_phase_id.is_none() {
            elem.demolished_phase_id = root
                .field("m_demolishedPhaseId")
                .and_then(FieldValue::as_elem_id)
                .filter(|&v| v > 0)
                .and_then(|v| u64::try_from(v).ok());
        }
    }

    // Collect typed parameter sets and FamilyParams owned by this element.
    let mut params = Vec::new();
    capture_typed_param_sets(graph, &mut params);
    capture_family_params(elem, graph, &mut params);
    if !params.is_empty() {
        model.element_params.insert(elem.id, params);
    }

    // Capture add-in Extensible Storage entities attached to any element.
    extensible_storage::capture_element_es(elem, graph, es_catalog, model);
}

fn capture_typed_param_sets(graph: &ObjectGraph, out: &mut Vec<ElementParamRaw>) {
    let Some(root) = graph.root() else {
        return;
    };
    let set_fields = [
        ("m_pParamValueSetDouble", "Double"),
        ("m_pParamValueSetInt", "Integer"),
        ("m_pParamValueSetAString", "String"),
        ("m_pParamValueSetElementId", "ElementId"),
    ];
    for (ptr_field, storage_type) in set_fields {
        let Some(ptr) = root.field(ptr_field).and_then(FieldValue::as_ptr) else {
            continue;
        };
        if ptr.is_null() {
            continue;
        }
        let Some(set_idx) = graph.follow(0, ptr) else {
            continue;
        };
        let Some(items) = graph.objects[set_idx]
            .field("m_paramSet")
            .and_then(FieldValue::as_array)
        else {
            continue;
        };
        for item in items {
            let Some(obj) = item.as_obj() else {
                continue;
            };
            let Some(pid) = obj.elem_id("m_paramId") else {
                continue;
            };
            let Some(raw_val) = obj.get("m_value") else {
                continue;
            };
            let mut p = ElementParamRaw {
                parameter_id: pid,
                storage_type: storage_type.to_owned(),
                from_family_slot: false,
                ..ElementParamRaw::default()
            };
            match storage_type {
                "Double" => p.double_value = raw_val.as_f64().filter(|v| v.is_finite()),
                "Integer" => p.int_value = raw_val.as_i64(),
                "String" => p.str_value = raw_val.as_str().map(str::to_owned),
                "ElementId" => p.elem_id_value = raw_val.as_elem_id(),
                _ => continue,
            }
            out.push(p);
        }
    }
}

fn capture_family_params(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    out: &mut Vec<ElementParamRaw>,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let slot_ptr_field = match elem.class_name.as_str() {
        "FamilyInstance" => "m_pInstParams",
        "FamilySymbol" => "m_pParams",
        _ => return,
    };
    let Some(ptr) = root.field(slot_ptr_field).and_then(FieldValue::as_ptr) else {
        return;
    };
    if ptr.is_null() {
        return;
    }
    let Some(fp_idx) = graph.follow(0, ptr) else {
        return;
    };
    if graph.objects[fp_idx].class_name.as_ref() != "FamilyParams" {
        return;
    }
    let Some(items) = graph.objects[fp_idx]
        .field("m_params")
        .and_then(FieldValue::as_array)
    else {
        return;
    };
    for item in items {
        let Some(obj) = item.as_obj() else {
            continue;
        };
        let Some(pid) = obj.elem_id("m_paramId") else {
            continue;
        };
        let bi_kind = (pid < 0).then(|| builtins::builtin_param(pid)).flatten();
        let storage = bi_kind.map_or_else(
            || "Unresolved".to_owned(),
            |b| b.kind.storage_type().to_owned(),
        );
        out.push(ElementParamRaw {
            parameter_id: pid,
            storage_type: storage,
            double_value: obj.f64_field("m_value").filter(|v| v.is_finite()),
            int_value: obj.i64_field("m_int"),
            str_value: obj.str_field("m_str").map(str::to_owned),
            elem_id_value: obj.elem_id("m_elemId"),
            from_family_slot: true,
        });
    }
}

/// Resolves storage types of family-parameter slots whose positive ids point
/// to definitions decoded later in the partition walk.
pub(crate) fn resolve_family_slots(model: &mut RvtModel) {
    let defs = &model.param_defs;
    for params in model.element_params.values_mut() {
        for p in params.iter_mut() {
            if !p.from_family_slot || p.storage_type != "Unresolved" {
                continue;
            }
            if let Ok(uid) = u64::try_from(p.parameter_id) {
                if let Some(def) = defs.get(&uid) {
                    if let Some(st) = &def.storage_kind {
                        p.storage_type = match st.as_str() {
                            "YesNo" => "Integer".to_owned(),
                            other => other.to_owned(),
                        };
                    }
                }
            }
        }
    }
}

/// Handles `ParamElemExternal`, `ParamElemFamily`, `ParamElemGlobal`,
/// `ParamElemProject`, `ParamElemCategory`, `ParamElemRefTableEntry`, and
/// `ParamElemElectricalLoadClassification`.
pub(crate) fn handle_param_elem(elem: &ElementSummary, graph: &ObjectGraph, model: &mut RvtModel) {
    let Some(root) = graph.root() else {
        return;
    };
    let def_obj = root
        .field("m_pParamDef")
        .and_then(FieldValue::as_ptr)
        .and_then(|ptr| graph.follow(0, ptr))
        .and_then(|idx| graph.objects.get(idx));

    let def_fields = def_obj.map_or(&root.fields, |o| &o.fields);
    let def_class = def_obj.map_or("", |o| o.class_name.as_ref());

    let storage_kind = match def_class {
        "ParamDefString" => Some("String".to_owned()),
        "ParamDefValue" => Some("Double".to_owned()),
        "ParamDefInt" => Some("Integer".to_owned()),
        "ParamDefYesNo" => Some("YesNo".to_owned()),
        "ParamDefMaterialBrowse" | "ParamDefFamType" => Some("ElementId".to_owned()),
        _ => None,
    };

    let name = def_fields
        .str_field("m_caption")
        .or_else(|| def_fields.str_field("m_name"))
        .or_else(|| root.field("m_internalName").and_then(FieldValue::as_str))
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let group_id = def_fields
        .get("m_groupTypeId")
        .and_then(|v| v.get("m_typeId"))
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let group_elem_id = def_fields
        .get("m_groupElemId")
        .and_then(FieldValue::as_elem_id);

    let spec_type_id = def_fields
        .get("m_specTypeId")
        .and_then(|v| v.get("m_typeId"))
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| match def_class {
            "ParamDefString" => Some("autodesk.spec:spec.string-2.0.0".to_owned()),
            "ParamDefInt" => Some("autodesk.spec:spec.int64-2.0.0".to_owned()),
            "ParamDefYesNo" => Some("autodesk.spec:spec.bool-1.0.0".to_owned()),
            "ParamDefMaterialBrowse" => Some("autodesk.spec.aec:material-1.0.0".to_owned()),
            _ => None,
        });
    let unit_type_legacy = def_fields.i64_field("m_unitType");

    let shared_guid = root
        .field("m_externalParamKey")
        .and_then(|v| v.get("m_guidValue"))
        .and_then(FieldValue::as_guid_deep)
        .map(format_guid);

    let binding_ids = root
        .field("m_bindingIds")
        .and_then(FieldValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(FieldValue::as_elem_id)
                .filter_map(|v| u64::try_from(v).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let kind = match elem.class_name.as_str() {
        "ParamElemExternal" => ParamKind::Shared,
        "ParamElemFamily" => ParamKind::Family,
        "ParamElemGlobal" => ParamKind::Global,
        "ParamElemProject" => ParamKind::Project,
        _ => ParamKind::Other,
    };

    let expression = root
        .field("m_oExpression")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    model.param_defs.insert(
        elem.id,
        ParamDefEntry {
            id: elem.id,
            owner_class: elem.class_name.clone(),
            kind,
            name,
            storage_kind,
            group_id,
            group_elem_id,
            spec_type_id,
            unit_type_legacy,
            shared_guid,
            binding_ids,
            description: root
                .field("m_description")
                .and_then(FieldValue::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            is_instance: root.field("m_instanceParam").and_then(FieldValue::as_bool),
            is_reporting: root.field("m_reporting").and_then(FieldValue::as_bool),
            expression,
        },
    );
}

/// Handles a `ParamBinding` record linking a project/shared parameter to a
/// built-in category at instance (`1`) or type (`2`) level.
pub(crate) fn handle_param_binding(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let Some(parameter_id) = root.field("m_paramId").and_then(FieldValue::as_elem_id) else {
        return;
    };
    let Some(category_id) = root.field("m_categoryId").and_then(FieldValue::as_elem_id) else {
        return;
    };
    let elem_or_symbol = root
        .field("m_elemOrSymbol")
        .and_then(FieldValue::as_i64)
        .unwrap_or(0);
    model.param_bindings.insert(
        elem.id,
        ParamBindingEntry {
            binding_id: elem.id,
            parameter_id,
            category_id,
            elem_or_symbol,
        },
    );
}

/// Handles a `ProjectInfo` record.
pub(crate) fn handle_project_info(
    _elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let mut info = ProjectInfoEntry::default();
    for obj in &graph.objects {
        if obj.class_name.as_ref() != "ParamValueSetAString" {
            continue;
        }
        let Some(items) = obj.fields.array_field("m_paramSet") else {
            continue;
        };
        for item in items {
            let Some(row) = item.as_obj() else {
                continue;
            };
            let Some(pid) = row.elem_id("m_paramId") else {
                continue;
            };
            let Some(text) = row.str_field("m_value").filter(|s| !s.is_empty()) else {
                continue;
            };
            match pid {
                -1_006_316 => info.number = Some(text.to_owned()),
                -1_006_317 => info.name = Some(text.to_owned()),
                -1_006_320 => info.status = Some(text.to_owned()),
                -1_006_321 => info.issue_date = Some(text.to_owned()),
                -1_019_005 => info.author = Some(text.to_owned()),
                -1_019_006 => info.building = Some(text.to_owned()),
                -1_019_007 => info.organization_description = Some(text.to_owned()),
                -1_019_008 => info.organization_name = Some(text.to_owned()),
                _ => {
                    info.extra_strings.push((pid, text.to_owned()));
                }
            }
        }
    }
    model.project_info = Some(info);
}

/// Handles a `CategoryElem` record.
pub(crate) fn handle_category_elem(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let cat_obj = root
        .field("m_pCategory")
        .and_then(FieldValue::as_ptr)
        .and_then(|ptr| graph.follow(0, ptr))
        .and_then(|idx| graph.objects.get(idx))
        .map(|o| &o.fields);
    let gstyle_ids = root
        .field("m_gstyleIds")
        .and_then(FieldValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(FieldValue::as_elem_id)
                .filter(|&v| v > 0)
                .filter_map(|v| u64::try_from(v).ok())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let entry = CategoryEntry {
        id: elem.id,
        name: cat_obj
            .and_then(|c| c.str_field("m_name"))
            .filter(|s| !s.is_empty())
            .map(str::to_owned),
        parent_category_id: cat_obj
            .and_then(|c| c.elem_id("m_parentCategoryId"))
            .filter(|&v| v != -1),
        category_type: cat_obj.and_then(|c| c.i64_field("m_categoryType")),
        flags: cat_obj.and_then(|c| c.i64_field("m_flags")),
        gstyle_ids,
    };
    model.categories.insert(elem.id, entry);
}

/// Handles a `GStyleElem` record.
pub(crate) fn handle_gstyle_elem(elem: &ElementSummary, graph: &ObjectGraph, model: &mut RvtModel) {
    let Some(root) = graph.root() else {
        return;
    };
    let gs_obj = root
        .field("m_pGStyle")
        .and_then(FieldValue::as_ptr)
        .and_then(|ptr| graph.follow(0, ptr))
        .and_then(|idx| graph.objects.get(idx))
        .map(|o| &o.fields);
    let entry = GStyleEntry {
        id: elem.id,
        category_id: root
            .field("m_categoryId")
            .and_then(FieldValue::as_elem_id)
            .filter(|&v| v != -1),
        gstyle_type: root.field("m_gstyleType").and_then(FieldValue::as_i64),
        pen_number: gs_obj.and_then(|g| g.i64_field("m_penNumber")),
        color_rgb: gs_obj
            .and_then(|g| g.get("m_color"))
            .and_then(FieldValue::as_u64)
            .and_then(colorref_to_rgb),
        line_pattern_id: gs_obj
            .and_then(|g| g.elem_id("m_linePatternId"))
            .filter(|&v| v > 0)
            .and_then(|v| u64::try_from(v).ok()),
        material_id: gs_obj
            .and_then(|g| g.elem_id("m_materialElemId"))
            .filter(|&v| v > 0)
            .and_then(|v| u64::try_from(v).ok()),
    };
    model.gstyles.insert(elem.id, entry);
}

/// Handles a `KeynoteTable` record.
pub(crate) fn handle_keynote_table(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = root
        .field("m_name")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let is_built_in = root.field("m_isBuiltIn").and_then(FieldValue::as_bool);
    let last_read_succeeded = root
        .field("m_lastReadSucceeded")
        .and_then(FieldValue::as_bool);
    let mut path = root
        .field("m_file")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    if path.is_none() {
        for obj in &graph.objects {
            if obj.class_name.as_ref() != "ExternalResourceReferenceCell" {
                continue;
            }
            if let Some(refs) = obj
                .field("m_externalResourceReferences")
                .and_then(FieldValue::as_array)
            {
                for r in refs {
                    if let Some(dp) = r
                        .get("second")
                        .and_then(|s| s.get("m_displayPath"))
                        .and_then(FieldValue::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        path = Some(dp.to_owned());
                        break;
                    }
                }
            }
        }
    }
    model.keynotes.push(KeynoteTableEntry {
        id: elem.id,
        name,
        is_built_in,
        last_read_succeeded,
        path,
    });
}

/// Handles a `PhaseFilterElem` record (phase overrides kept as data).
pub(crate) fn handle_phase_filter(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = root
        .field("m_name")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let is_default = root.field("m_bDefault").and_then(FieldValue::as_bool);
    let status_presentations = root
        .field("m_phaseStatusPresentation")
        .and_then(FieldValue::as_array)
        .map(|arr| arr.iter().filter_map(FieldValue::as_i64).collect())
        .unwrap_or_default();
    model.phase_filters.push(PhaseFilterEntry {
        id: elem.id,
        name,
        is_default,
        status_presentations,
    });
}

/// Handles `DataStorage` elements (whose ES entities are captured via
/// [`capture_element_data`]).
pub(crate) fn handle_data_storage(
    _elem: &ElementSummary,
    _graph: &ObjectGraph,
    _model: &mut RvtModel,
) {
}

/// Handles export-setting records (`ExportDWGSettings`, `ExportDGNSettings`,
/// `Dwg2dExportUserSettingsData`, `STEPExportSettings`, `gbXMLParamElem`).
pub(crate) fn handle_export_settings(
    elem: &ElementSummary,
    graph: &ObjectGraph,
    model: &mut RvtModel,
) {
    let Some(root) = graph.root() else {
        return;
    };
    let name = root
        .field("m_name")
        .and_then(FieldValue::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let mut entries = Vec::new();
    for (k, v) in root.fields.iter() {
        if k == "m_name" || k.starts_with("m_p") || k == "m_constrInfo" || k == "m_docAccess" {
            continue;
        }
        let val_str = match v {
            FieldValue::Bool(b) => Some(b.to_string()),
            FieldValue::I16(_) | FieldValue::I32(_) | FieldValue::U32(_) | FieldValue::I64(_) => {
                v.as_i64().map(|n| n.to_string())
            }
            FieldValue::F32(_) | FieldValue::F64(_) => {
                v.as_f64().filter(|f| f.is_finite()).map(|f| f.to_string())
            }
            FieldValue::Str(s) if !s.is_empty() => Some(s.to_string()),
            _ => None,
        };
        if let Some(vs) = val_str {
            entries.push((k.to_owned(), vs));
        }
    }
    model.export_settings.push(ExportSettingEntry {
        id: elem.id,
        class_name: elem.class_name.clone(),
        name,
        entries,
    });
}
