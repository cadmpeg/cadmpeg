// SPDX-License-Identifier: Apache-2.0
//! Emits resolved Revit parameters, categories, graphic styles, project
//! information, display units, bindings, keynotes, phase filters, export
//! settings, and extensible storage records into CADIR.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::native::writer::CanonicalWriter;
use cadmpeg_ir::native::NativeRecord;
use cadmpeg_ir::presentation::PresentationLayer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use crate::ids::{self, DocKey};
use crate::loss::RvtLossCode;
use crate::model::{ElementParamRaw, ParamKind, RvtModel};
use crate::params::builtins::{
    self, param_group_label, BuiltInParamKind, COMPUTED_NOT_STORED_PARAMETERS,
};
use crate::params::extensible_storage;
use crate::params::units;
use crate::reader::EsCatalog;

type ParamRow<'a> = (
    u16,
    String,
    i64,
    &'static str,
    &'a str,
    Option<i64>,
    Option<AttributeValue>,
);

/// Collected native record arenas produced by the `params` and `looks` modules.
#[derive(Default)]
pub(crate) struct NativeArenas {
    pub(crate) categories: Vec<NativeRecord>,
    pub(crate) gstyles: Vec<NativeRecord>,
    pub(crate) param_defs: Vec<NativeRecord>,
    pub(crate) param_bindings: Vec<NativeRecord>,
    pub(crate) project_units: Vec<NativeRecord>,
    pub(crate) keynotes: Vec<NativeRecord>,
    pub(crate) phase_filters: Vec<NativeRecord>,
    pub(crate) export_settings: Vec<NativeRecord>,
    pub(crate) es_schemas: Vec<NativeRecord>,
    pub(crate) es_entities: Vec<NativeRecord>,
    pub(crate) materials: Vec<NativeRecord>,
    pub(crate) property_sets: Vec<NativeRecord>,
    pub(crate) appearance_assets: Vec<NativeRecord>,
    pub(crate) element_params: Vec<NativeRecord>,
    pub(crate) type_materials: Vec<NativeRecord>,
    pub(crate) fill_patterns: Vec<NativeRecord>,
    pub(crate) line_patterns: Vec<NativeRecord>,
}

/// Finalizes a [`CanonicalWriter`] into a [`NativeRecord`], emitting a loss
/// whenever finalization returns `None` or non-resource conversion fails.
pub(crate) fn finish_native_record(
    ctx: &DecodeContext<'_>,
    id_str: &str,
    rec: CanonicalWriter,
    loss_code: RvtLossCode,
    losses: &mut Vec<LossNote>,
) -> Result<Option<NativeRecord>, CodecError> {
    let Some((json, depth)) = rec.finish() else {
        losses.push(loss_code.note(format!("native record `{id_str}` could not be finalized")));
        return Ok(None);
    };
    match NativeRecord::from_canonical_flat(ctx, id_str, json, depth) {
        Ok(nr) => Ok(Some(nr)),
        Err(cadmpeg_ir::native::NativeConvertError::Resource(err)) => Err(err),
        Err(err) => {
            losses.push(loss_code.note(format!(
                "native record `{id_str}` could not be serialized: {err}"
            )));
            Ok(None)
        }
    }
}

/// Resolves parameter definitions, units, bindings, element target names, and
/// emits all `params` records into `ir`.
pub(crate) fn emit_params_ir(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    es_catalog: &EsCatalog,
    ir: &mut CadIr,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    emit_project_info(model, ir);
    emit_project_units(ctx, model, ir, arenas, losses)?;
    emit_computed_parameters_note(ir);
    emit_categories_and_gstyles(ctx, model, ir, arenas, losses)?;
    emit_param_defs_and_bindings(ctx, model, arenas, losses)?;
    emit_keynotes_phases_exports(ctx, model, ir, arenas, losses)?;
    emit_element_parameters(ctx, model, ir, arenas, losses)?;
    emit_type_materials_and_patterns(ctx, model, arenas, losses)?;

    let (es_schemas, es_entities) =
        extensible_storage::build_es_native_records(ctx, es_catalog, model, losses)?;
    arenas.es_schemas = es_schemas;
    arenas.es_entities = es_entities;

    Ok(())
}

fn push_doc_attr(ir: &mut CadIr, key: &str, name: &str, values: Vec<Option<AttributeValue>>) {
    let id = ids::attribute_id(DocKey::Main, 0, key);
    let mut attr = SourceAttribute::new(id, AttributeTarget::Document.into(), name.to_owned());
    attr.values = values;
    ir.model.attributes.push(attr);
}

fn emit_project_info(model: &RvtModel, ir: &mut CadIr) {
    let Some(info) = &model.project_info else {
        return;
    };
    let pairs = [
        ("pi-number", "Project Number", info.number.as_deref()),
        ("pi-name", "Project Name", info.name.as_deref()),
        ("pi-status", "Project Status", info.status.as_deref()),
        ("pi-building", "Building Name", info.building.as_deref()),
        ("pi-author", "Author", info.author.as_deref()),
        (
            "pi-org-name",
            "Organization Name",
            info.organization_name.as_deref(),
        ),
        (
            "pi-org-desc",
            "Organization Description",
            info.organization_description.as_deref(),
        ),
        (
            "pi-issue-date",
            "Project Issue Date",
            info.issue_date.as_deref(),
        ),
    ];
    for (key, label, value) in pairs {
        if let Some(text) = value.filter(|s| !s.is_empty()) {
            push_doc_attr(
                ir,
                key,
                label,
                vec![Some(AttributeValue::String(text.to_owned()))],
            );
        }
    }
    for (param_id, text) in &info.extra_strings {
        let label = builtins::builtin_param(*param_id)
            .map(|b| b.name.to_owned())
            .or_else(|| {
                u64::try_from(*param_id)
                    .ok()
                    .and_then(|uid| model.param_defs.get(&uid))
                    .and_then(|d| d.name.clone())
            })
            .unwrap_or_else(|| format!("ProjectInfo:{param_id}"));
        push_doc_attr(
            ir,
            &format!("pi-x{param_id}"),
            &label,
            vec![Some(AttributeValue::String(text.clone()))],
        );
    }
}

fn emit_project_units(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    ir: &mut CadIr,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(pu) = &model.project_units else {
        return Ok(());
    };
    let root_id = ids::root_definition_id();
    if let Some(unit_sys) = units::unit_system_from_project_units(pu) {
        if let Some(root_def) = ir
            .model
            .product_definitions
            .iter_mut()
            .find(|d| d.id == root_id)
        {
            root_def.units = Some(unit_sys);
        }
    }
    if pu.legacy_entry_count.is_some() {
        losses.push(RvtLossCode::UnitsLegacyLayout.note(format!(
            "`UnitsElem` {} uses pre-2021 positional format array ({} entries)",
            pu.element_id,
            pu.legacy_entry_count.unwrap_or(0)
        )));
    }

    if let Some(spec) = pu
        .specs
        .iter()
        .find(|(k, _)| units::unversioned_forge_id(k) == "autodesk.spec.aec:length")
        .map(|(_, v)| v)
    {
        push_doc_attr(
            ir,
            "units-length",
            "rvt.project_units.length",
            vec![Some(AttributeValue::String(spec.unit.clone()))],
        );
    }

    let id = ids::attribute_id(DocKey::Main, pu.element_id, "units");
    let id_str = id.as_str().to_owned();
    let mut rec = CanonicalWriter::record(&id_str, 512);
    {
        let mut r = rec.root();
        if let Some(d) = pu.decimal_symbol {
            r.i64("decimal_symbol", d);
        }
        if let Some(a) = pu.digit_grouping_amount {
            r.i64("digit_grouping_amount", a);
        }
        if let Some(s) = pu.digit_grouping_symbol {
            r.i64("digit_grouping_symbol", s);
        }
        r.u64("element_id", pu.element_id);
        if let Some(n) = pu.legacy_entry_count {
            if let Ok(cnt) = u64::try_from(n) {
                r.u64("legacy_entry_count", cnt);
            }
        }
        if let Some(u) = pu.legacy_length_display_unit {
            r.i64("legacy_length_display_unit", u);
        }
        r.array("specs", |arr| {
            for (spec, disp) in &pu.specs {
                arr.object(|o| {
                    if let Some(acc) = disp.accuracy.filter(|v| v.is_finite()) {
                        o.f64("accuracy", acc);
                    }
                    if let Some(rm) = disp.rounding_method {
                        o.i64("rounding_method", rm);
                    }
                    o.str("spec", spec);
                    if !disp.symbol.is_empty() {
                        o.str("symbol", &disp.symbol);
                    }
                    o.str("unit", &disp.unit);
                });
            }
        });
        if let Some(sys) = pu.universal_system {
            r.i64("universal_system", sys);
        }
    }
    if let Some(nr) =
        finish_native_record(ctx, &id_str, rec, RvtLossCode::UnitsLegacyLayout, losses)?
    {
        arenas.project_units.push(nr);
    }
    Ok(())
}

fn emit_computed_parameters_note(ir: &mut CadIr) {
    let vals = COMPUTED_NOT_STORED_PARAMETERS
        .iter()
        .map(|s| Some(AttributeValue::String((*s).to_owned())))
        .collect();
    push_doc_attr(
        ir,
        "computed-params",
        "rvt.computed_not_stored_parameters",
        vals,
    );
}

fn emit_categories_and_gstyles(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    ir: &mut CadIr,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut emitted_cat_layers = std::collections::BTreeSet::new();

    for cat in model.categories.values() {
        let built_in_parent = cat
            .parent_category_id
            .and_then(builtins::builtin_category_name);
        if let Some(parent_id) = cat.parent_category_id {
            if emitted_cat_layers.insert(parent_id) {
                let name =
                    built_in_parent.map_or_else(|| format!("Category {parent_id}"), str::to_owned);
                ir.model.presentation_layers.push(PresentationLayer::new(
                    ids::category_layer_id(parent_id),
                    name,
                ));
            }
        }
        let id = ids::attribute_id(DocKey::Main, cat.id, "cat");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 160);
        {
            let mut r = rec.root();
            if let Some(ct) = cat.category_type {
                r.i64("category_type", ct);
            }
            r.u64("element_id", cat.id);
            if let Some(fl) = cat.flags {
                r.i64("flags", fl);
            }
            if !cat.gstyle_ids.is_empty() {
                r.array("gstyle_ids", |a| {
                    for gid in &cat.gstyle_ids {
                        a.u64(*gid);
                    }
                });
            }
            if let Some(name) = &cat.name {
                r.str("name", name);
            }
            if let Some(pid) = cat.parent_category_id {
                r.i64("parent_category_id", pid);
            }
            if let Some(pname) = built_in_parent {
                r.str("parent_category_name", pname);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::RecordMalformed, losses)?
        {
            arenas.categories.push(nr);
        }
    }

    for gs in model.gstyles.values() {
        if let Some(cid) = gs.category_id {
            if emitted_cat_layers.insert(cid) {
                let name = builtins::builtin_category_name(cid)
                    .map_or_else(|| format!("Category {cid}"), str::to_owned);
                ir.model
                    .presentation_layers
                    .push(PresentationLayer::new(ids::category_layer_id(cid), name));
            }
        }
        let id = ids::attribute_id(DocKey::Main, gs.id, "gstyle");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 192);
        {
            let mut r = rec.root();
            if let Some(cid) = gs.category_id {
                r.i64("category_id", cid);
                if let Some(cname) = builtins::builtin_category_name(cid) {
                    r.str("category_name", cname);
                }
            }
            if let Some(rgb) = gs.color_rgb {
                r.array("color_rgb", |a| {
                    a.u64(u64::from(rgb[0]));
                    a.u64(u64::from(rgb[1]));
                    a.u64(u64::from(rgb[2]));
                });
            }
            r.u64("element_id", gs.id);
            if let Some(t) = gs.gstyle_type {
                r.i64("gstyle_type", t);
            }
            if let Some(lpid) = gs.line_pattern_id {
                r.u64("line_pattern_id", lpid);
                if let Some(lp) = model
                    .line_patterns
                    .get(&lpid)
                    .and_then(|p| p.name.as_deref())
                {
                    r.str("line_pattern_name", lp);
                }
            }
            if let Some(mid) = gs.material_id {
                r.u64("material_id", mid);
                if let Some(mname) = model.materials.get(&mid).and_then(|m| m.name.as_deref()) {
                    r.str("material_name", mname);
                }
            }
            if let Some(pen) = gs.pen_number {
                r.i64("pen_number", pen);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::RecordMalformed, losses)?
        {
            arenas.gstyles.push(nr);
        }
    }
    Ok(())
}

fn emit_param_defs_and_bindings(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for def in model.param_defs.values() {
        let id = ids::attribute_id(DocKey::Main, def.id, "pdef");
        let id_str = id.as_str().to_owned();
        let group_label = param_group_label(def.group_id.as_deref(), def.group_elem_id);
        let mut rec = CanonicalWriter::record(&id_str, 256);
        {
            let mut r = rec.root();
            if !def.binding_ids.is_empty() {
                r.array("binding_ids", |a| {
                    for bid in &def.binding_ids {
                        a.u64(*bid);
                    }
                });
            }
            if let Some(desc) = &def.description {
                r.str("description", desc);
            }
            r.u64("element_id", def.id);
            if let Some(expr) = &def.expression {
                r.str("formula", expr);
            }
            r.str("group", group_label);
            if let Some(gid) = &def.group_id {
                r.str("group_id", gid);
            }
            if let Some(inst) = def.is_instance {
                r.bool("is_instance", inst);
            }
            r.str("kind", def.kind.as_str());
            if let Some(name) = &def.name {
                r.str("name", name);
            }
            if !def.owner_class.is_empty() {
                r.str("owner_class", &def.owner_class);
            }
            if let Some(rep) = def.is_reporting {
                r.bool("reporting", rep);
            }
            if let Some(guid) = &def.shared_guid {
                r.str("shared_guid", guid);
            }
            if let Some(spec) = &def.spec_type_id {
                r.str("spec_type_id", spec);
            }
            if let Some(st) = &def.storage_kind {
                r.str("storage_type", st);
            }
            if let Some(ut) = def.unit_type_legacy {
                r.i64("unit_type_legacy", ut);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::ParameterUnresolved, losses)?
        {
            arenas.param_defs.push(nr);
        }
    }

    for bind in model.param_bindings.values() {
        let verified_backlink = u64::try_from(bind.parameter_id)
            .ok()
            .and_then(|pid| model.param_defs.get(&pid))
            .is_some_and(|def| def.binding_ids.contains(&bind.binding_id));
        let id = ids::attribute_id(DocKey::Main, bind.binding_id, "pbind");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 160);
        {
            let mut r = rec.root();
            r.bool("backlink_verified", verified_backlink);
            r.u64("binding_id", bind.binding_id);
            r.i64("category_id", bind.category_id);
            if let Some(cname) = builtins::builtin_category_name(bind.category_id) {
                r.str("category_name", cname);
            }
            r.str(
                "level",
                match bind.elem_or_symbol {
                    1 => "instance",
                    2 => "type",
                    _ => "other",
                },
            );
            r.i64("parameter_id", bind.parameter_id);
            if let Some(pname) = u64::try_from(bind.parameter_id)
                .ok()
                .and_then(|pid| model.param_defs.get(&pid))
                .and_then(|d| d.name.as_deref())
            {
                r.str("parameter_name", pname);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::ParameterUnresolved, losses)?
        {
            arenas.param_bindings.push(nr);
        }
    }
    Ok(())
}

fn emit_keynotes_phases_exports(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    ir: &mut CadIr,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for kn in &model.keynotes {
        if let Some(name) = &kn.name {
            push_doc_attr(
                ir,
                &format!("kn-{}", kn.id),
                "rvt.keynote_table",
                vec![Some(AttributeValue::String(name.clone()))],
            );
        }
        let id = ids::attribute_id(DocKey::Main, kn.id, "keynote");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 192);
        {
            let mut r = rec.root();
            r.u64("element_id", kn.id);
            if let Some(b) = kn.is_built_in {
                r.bool("is_built_in", b);
            }
            if let Some(ok) = kn.last_read_succeeded {
                r.bool("last_read_succeeded", ok);
            }
            if let Some(n) = &kn.name {
                r.str("name", n);
            }
            if let Some(p) = &kn.path {
                r.str("path", p);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::RecordMalformed, losses)?
        {
            arenas.keynotes.push(nr);
        }
    }

    for pf in &model.phase_filters {
        let id = ids::attribute_id(DocKey::Main, pf.id, "phase-filter");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 160);
        {
            let mut r = rec.root();
            r.u64("element_id", pf.id);
            if let Some(d) = pf.is_default {
                r.bool("is_default", d);
            }
            if let Some(n) = &pf.name {
                r.str("name", n);
            }
            if !pf.status_presentations.is_empty() {
                r.array("status_presentations", |a| {
                    for s in &pf.status_presentations {
                        a.i64(*s);
                    }
                });
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::RecordMalformed, losses)?
        {
            arenas.phase_filters.push(nr);
        }
    }

    for ex in &model.export_settings {
        let id = ids::attribute_id(DocKey::Main, ex.id, "export");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 256);
        {
            let mut r = rec.root();
            r.str("class_name", &ex.class_name);
            r.u64("element_id", ex.id);
            if let Some(n) = &ex.name {
                r.str("name", n);
            }
            if !ex.entries.is_empty() {
                r.array("settings", |a| {
                    for (k, v) in &ex.entries {
                        a.object(|o| {
                            o.str("key", k);
                            o.str("value", v);
                        });
                    }
                });
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::RecordMalformed, losses)?
        {
            arenas.export_settings.push(nr);
        }
    }
    Ok(())
}

fn resolve_elem_ref_name(model: &RvtModel, target_id: i64) -> Option<String> {
    if target_id <= 0 {
        return None;
    }
    let uid = u64::try_from(target_id).ok()?;
    if let Some(name) = model.materials.get(&uid).and_then(|m| m.name.as_deref()) {
        return Some(name.to_owned());
    }
    if let Some(name) = model.levels.get(&uid).and_then(|l| l.name.as_deref()) {
        return Some(name.to_owned());
    }
    if let Some(name) = model.phases.get(&uid).and_then(|p| p.name.as_deref()) {
        return Some(name.to_owned());
    }
    if let Some(ty) = model.types.get(&uid) {
        if let Some(tname) = ty.name.as_deref() {
            if let Some(fname) = ty
                .family_id
                .and_then(|fid| model.families.get(&fid))
                .and_then(|f| f.name.as_deref())
            {
                return Some(format!("{fname}:{tname}"));
            }
            return Some(tname.to_owned());
        }
    }
    if let Some(name) = model.families.get(&uid).and_then(|f| f.name.as_deref()) {
        return Some(name.to_owned());
    }
    model.elements.get(&uid).and_then(|e| e.name.clone())
}

fn param_value_to_attr(
    model: &RvtModel,
    raw: &ElementParamRaw,
) -> (String, u16, &'static str, Option<AttributeValue>) {
    let bi = (raw.parameter_id < 0)
        .then(|| builtins::builtin_param(raw.parameter_id))
        .flatten();
    let def = u64::try_from(raw.parameter_id)
        .ok()
        .and_then(|uid| model.param_defs.get(&uid));

    let name = def
        .and_then(|d| d.name.clone())
        .or_else(|| bi.map(|b| b.name.to_owned()))
        .unwrap_or_else(|| format!("param:{}", raw.parameter_id));
    let order = bi.map_or(200, |b| b.order);

    let spec = def.and_then(|d| d.spec_type_id.as_deref());
    let is_bool = spec.is_some_and(|s| s.starts_with("autodesk.spec:spec.bool-"))
        || bi.is_some_and(|b| b.kind == BuiltInParamKind::Boolean)
        || def.is_some_and(|d| d.storage_kind.as_deref() == Some("YesNo"));

    let fallback_unit = bi.map(|b| match b.kind {
        BuiltInParamKind::Length => "mm",
        BuiltInParamKind::Angle => "rad",
        _ => "",
    });

    let mut unit_label: &'static str = "";
    let val = match raw.storage_type.as_str() {
        "String" => raw.str_value.clone().map(AttributeValue::String),
        "Integer" => raw.int_value.map(|n| {
            if is_bool {
                unit_label = "bool";
                AttributeValue::Boolean(n != 0)
            } else {
                AttributeValue::Integer(n)
            }
        }),
        "Double" => raw.double_value.and_then(|d| {
            let (conv, unit) = units::convert_double(d, spec, fallback_unit);
            unit_label = unit;
            match units::unit_quantity(unit) {
                Some(q) => AttributeValue::quantity(conv, q),
                None => AttributeValue::float(conv),
            }
        }),
        "ElementId" => raw.elem_id_value.map(|id| {
            if let Some(target_name) = resolve_elem_ref_name(model, id) {
                AttributeValue::Reference(target_name)
            } else if id == -1 {
                AttributeValue::EmptyReference
            } else {
                AttributeValue::Integer(id)
            }
        }),
        _ => None,
    };
    (name, order, unit_label, val)
}

fn emit_element_parameters(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    ir: &mut CadIr,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let emitted_defs: std::collections::BTreeSet<_> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| d.id.clone())
        .collect();
    let emitted_occs: std::collections::BTreeSet<_> =
        ir.model.occurrences.iter().map(|o| o.id.clone()).collect();

    for (&elem_id, own_params) in &model.element_params {
        let Some(elem) = model.elements.get(&elem_id) else {
            continue;
        };
        let is_type = elem.class_name == "FamilySymbol"
            || matches!(
                elem.class_name.as_str(),
                "BasicWallType"
                    | "FloorAttributes"
                    | "RoofAttributes"
                    | "CompoundCeilingType"
                    | "StairsAttributes"
                    | "StairsRunType"
                    | "StairsLandingType"
                    | "StairsSupportType"
                    | "StairsRailingAttr"
                    | "TopRailType"
                    | "HandRailType"
            );

        let target = if is_type {
            let did = ids::family_type_definition_id(DocKey::Main, elem_id);
            emitted_defs
                .contains(&did)
                .then_some(AttributeTarget::ProductDefinition(did))
        } else {
            let oid = ids::occurrence_id(DocKey::Main, elem_id, 0);
            if emitted_occs.contains(&oid) {
                Some(AttributeTarget::Occurrence(oid))
            } else {
                let did = ids::inplace_definition_id(DocKey::Main, elem_id);
                emitted_defs
                    .contains(&did)
                    .then_some(AttributeTarget::ProductDefinition(did))
            }
        };

        // Merge instance params with type defaults (skipping `m_instanceParam` on types).
        let mut merged: Vec<&ElementParamRaw> = own_params.iter().collect();
        if !is_type {
            if let Some(tid) = elem.type_id {
                if let Some(type_params) = model.element_params.get(&tid) {
                    for tp in type_params {
                        if merged.iter().any(|p| p.parameter_id == tp.parameter_id) {
                            continue;
                        }
                        let is_inst_def = u64::try_from(tp.parameter_id)
                            .ok()
                            .and_then(|uid| model.param_defs.get(&uid))
                            .is_some_and(|d| {
                                d.kind == ParamKind::Family && d.is_instance == Some(true)
                            });
                        if !is_inst_def {
                            merged.push(tp);
                        }
                    }
                }
            }
        }

        let mut rows: Vec<ParamRow<'_>> = merged
            .into_iter()
            .map(|p| {
                let (name, order, unit, val) = param_value_to_attr(model, p);
                (
                    order,
                    name,
                    p.parameter_id,
                    unit,
                    p.storage_type.as_str(),
                    p.elem_id_value,
                    val,
                )
            })
            .collect();
        rows.sort_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| a.1.cmp(&b.1))
                .then_with(|| a.2.cmp(&b.2))
        });

        let id = ids::attribute_id(DocKey::Main, elem_id, "eparams");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 512);
        {
            let mut r = rec.root();
            if let Some(cid) = elem.category_id {
                r.i64("category_id", cid);
            }
            r.str("class_name", &elem.class_name);
            r.u64("element_id", elem_id);
            r.bool("is_type", is_type);
            if let Some(name) = &elem.name {
                r.str("name", name);
            }
            r.array("params", |arr| {
                for (_, name, pid, unit, storage_type, raw_eid, val) in &rows {
                    let Some(v) = val else {
                        continue;
                    };
                    let group = (*pid < 0)
                        .then(|| builtins::builtin_param(*pid).map(|b| b.group))
                        .flatten()
                        .or_else(|| {
                            u64::try_from(*pid)
                                .ok()
                                .and_then(|uid| model.param_defs.get(&uid))
                                .map(|d| param_group_label(d.group_id.as_deref(), d.group_elem_id))
                        })
                        .unwrap_or("Other");
                    arr.object(|o| {
                        o.str("group", group);
                        o.str("name", name);
                        o.i64("parameter_id", *pid);
                        if let Some(eid) = raw_eid {
                            o.i64("ref_id", *eid);
                        }
                        o.str("storage_type", storage_type);
                        if !unit.is_empty() {
                            o.str("unit", unit);
                        }
                        match v {
                            AttributeValue::String(s) | AttributeValue::Reference(s) => {
                                o.str("value", s);
                            }
                            AttributeValue::Integer(n) => {
                                o.i64("value", *n);
                            }
                            AttributeValue::Boolean(b) => {
                                o.bool("value", *b);
                            }
                            AttributeValue::Float(f) => {
                                let fv = f.get();
                                if fv.is_finite() {
                                    o.f64("value", fv);
                                }
                            }
                            AttributeValue::Quantity { value, .. } => {
                                let fv = value.get();
                                if fv.is_finite() {
                                    o.f64("value", fv);
                                }
                            }
                            _ => {}
                        }
                    });
                }
            });
            if let Some(tid) = elem.type_id {
                r.u64("type_id", tid);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::ParameterUnresolved, losses)?
        {
            arenas.element_params.push(nr);
        }

        if let Some(target) = target {
            for (_, name, pid, _, _, _, val) in rows {
                if let Some(v) = val {
                    let aid = ids::attribute_id(DocKey::Main, elem_id, &format!("p{pid}"));
                    let mut attr = SourceAttribute::new(aid, target.clone().into(), name);
                    attr.values.push(Some(v));
                    ir.model.attributes.push(attr);
                }
            }
        }
    }
    Ok(())
}

fn emit_type_materials_and_patterns(
    ctx: &DecodeContext<'_>,
    model: &RvtModel,
    arenas: &mut NativeArenas,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mat_name = |id: u64| model.materials.get(&id).and_then(|m| m.name.as_deref());

    for tm in model.type_materials.values() {
        let id = ids::attribute_id(DocKey::Main, tm.type_id, "tmat");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 256);
        {
            let mut r = rec.root();
            r.str("class_name", &tm.class_name);
            r.u64("element_id", tm.type_id);
            if !tm.geom_tag_materials.is_empty() {
                r.array("geom_tag_materials", |arr| {
                    for (tag, mid) in &tm.geom_tag_materials {
                        arr.object(|o| {
                            if let Some(m) = mid {
                                o.u64("material_id", *m);
                                if let Some(n) = mat_name(*m) {
                                    o.str("material_name", n);
                                }
                            }
                            o.i64("tag", *tag);
                        });
                    }
                });
            }
            if !tm.layers.is_empty() {
                r.array("layers", |arr| {
                    for layer in &tm.layers {
                        arr.object(|o| {
                            if let Some(f) = layer.function {
                                o.i64("function", f);
                            }
                            if let Some(m) = layer.material_id {
                                o.u64("material_id", m);
                                if let Some(n) = mat_name(m) {
                                    o.str("material_name", n);
                                }
                            }
                            if layer.width_mm.is_finite() {
                                o.f64("width_mm", layer.width_mm);
                            }
                        });
                    }
                });
            }
            if !tm.part_material_ids.is_empty() {
                r.array("part_material_ids", |arr| {
                    for mid in &tm.part_material_ids {
                        arr.object(|o| {
                            if let Some(m) = mid {
                                o.u64("material_id", *m);
                                if let Some(n) = mat_name(*m) {
                                    o.str("material_name", n);
                                }
                            }
                        });
                    }
                });
            }
            if let Some(m) = tm.primary_material_id {
                r.u64("primary_material_id", m);
                if let Some(n) = mat_name(m) {
                    r.str("primary_material_name", n);
                }
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::MaterialUnreadable, losses)?
        {
            arenas.type_materials.push(nr);
        }
    }

    for fp in model.fill_patterns.values() {
        let id = ids::attribute_id(DocKey::Main, fp.id, "fpat");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 160);
        {
            let mut r = rec.root();
            r.u64("element_id", fp.id);
            if let Ok(cnt) = u64::try_from(fp.grid_count) {
                r.u64("grid_count", cnt);
            }
            if let Some(n) = &fp.name {
                r.str("name", n);
            }
            if let Some(o) = fp.orientation {
                r.i64("orientation", o);
            }
            if let Some(s) = fp.scale.filter(|v| v.is_finite()) {
                r.f64("scale", s);
            }
            if let Some(t) = fp.target {
                r.i64("target", t);
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::MaterialUnreadable, losses)?
        {
            arenas.fill_patterns.push(nr);
        }
    }

    for lp in model.line_patterns.values() {
        let id = ids::attribute_id(DocKey::Main, lp.id, "lpat");
        let id_str = id.as_str().to_owned();
        let mut rec = CanonicalWriter::record(&id_str, 192);
        {
            let mut r = rec.root();
            r.u64("element_id", lp.id);
            if let Some(n) = &lp.name {
                r.str("name", n);
            }
            if !lp.segments.is_empty() {
                r.array("segments", |arr| {
                    for (kind, len_mm) in &lp.segments {
                        arr.object(|o| {
                            o.i64("kind", *kind);
                            if len_mm.is_finite() {
                                o.f64("length_mm", *len_mm);
                            }
                        });
                    }
                });
            }
        }
        if let Some(nr) =
            finish_native_record(ctx, &id_str, rec, RvtLossCode::MaterialUnreadable, losses)?
        {
            arenas.line_patterns.push(nr);
        }
    }

    Ok(())
}
