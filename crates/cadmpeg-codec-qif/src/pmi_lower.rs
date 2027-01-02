// SPDX-License-Identifier: Apache-2.0
//! Lowering of ISO 23952 QIF semantic PMI (`DatumDefinitions`,
//! `DatumReferenceFrames`, `Features`, `Characteristics`) with `OtherUnits`
//! scoped overrides into neutral [`cadmpeg_ir::pmi::PmiAnnotation`] records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::NativeName;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiMagnitude, PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::CadIr;
use roxmltree::Node;

use crate::brep_lower::QifTopologyMap;
use crate::ids;
use crate::model::{
    QifCharacteristicDefinition, QifCharacteristicNominal, QifExchangeDocument, QifOtherUnit,
};
use crate::xml_util as xml;

/// Supplemental PMI fields extracted from QIF XML without altering the typed
/// native exchange arenas.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifPmiExtras {
    pub(crate) char_def_extras: BTreeMap<u64, QifCharDefExtra>,
    pub(crate) char_nom_extras: BTreeMap<u64, QifCharNomExtra>,
    pub(crate) drf_datum_modifiers: BTreeMap<(u64, u32), String>,
    pub(crate) nested_other_units: Vec<QifOtherUnit>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifCompositeSegment {
    pub(crate) tolerance_value: Option<f64>,
    pub(crate) datum_ref_frame_id: Option<u64>,
    pub(crate) material_condition: Option<String>,
    pub(crate) zone_shape: Option<String>,
    pub(crate) projected_zone_present: bool,
    pub(crate) projected_zone_length: Option<f64>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifCharDefExtra {
    pub(crate) unit_id: Option<u64>,
    pub(crate) unit_name: Option<String>,
    pub(crate) zone_shape: Option<String>,
    pub(crate) material_condition: Option<String>,
    pub(crate) plus_tolerance: Option<f64>,
    pub(crate) minus_tolerance: Option<f64>,
    pub(crate) min_value: Option<f64>,
    pub(crate) max_value: Option<f64>,
    pub(crate) datum_ref_frame_id: Option<u64>,
    pub(crate) projected_zone_present: bool,
    pub(crate) projected_zone_length: Option<f64>,
    pub(crate) composite_of_id: Option<u64>,
    pub(crate) composite_segments: Vec<QifCompositeSegment>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct QifCharNomExtra {
    pub(crate) unit_id: Option<u64>,
    pub(crate) unit_name: Option<String>,
    pub(crate) feature_nominal_ids: Vec<u64>,
    pub(crate) composite_of_id: Option<u64>,
}

/// Output of semantic PMI lowering.
#[derive(Debug, Default)]
pub(crate) struct PmiLowerResult {
    pub(crate) unlowered_reasons: Vec<String>,
}

pub(crate) fn parse_file_units_other_nested(node: Node<'_, '_>, extras: &mut QifPmiExtras) {
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() != "OtherUnits" {
            continue;
        }
        for sub in child.children().filter(Node::is_element) {
            if sub.tag_name().name() == "Units" {
                for unit in sub.children().filter(Node::is_element) {
                    push_other_unit(unit, extras);
                }
            }
        }
    }
}

fn push_other_unit(unit: Node<'_, '_>, extras: &mut QifPmiExtras) {
    let id = xml::parse_u64_attr(unit, "id").unwrap_or(0);
    let (si_unit_name, unit_name, conversion_factor) = xml::parse_unit_fields(unit);
    extras.nested_other_units.push(QifOtherUnit {
        id,
        kind: unit.tag_name().name().to_owned(),
        unit_name,
        si_unit_name,
        conversion_factor,
    });
}

pub(crate) fn parse_drf_extras(node: Node<'_, '_>, extras: &mut QifPmiExtras) {
    for drf in node.children().filter(Node::is_element) {
        if drf.tag_name().name() != "DatumReferenceFrame" {
            continue;
        }
        let Some(drf_id) = xml::parse_u64_attr(drf, "id") else {
            continue;
        };
        if let Some(dlist) = child_node(drf, "Datums") {
            for (idx, dnode) in dlist.children().filter(Node::is_element).enumerate() {
                let precedence = child_text_or_enum(dnode, "Precedence", "PrecedenceEnum")
                    .and_then(|s| match s.as_str() {
                        "PRIMARY" => Some(1),
                        "SECONDARY" => Some(2),
                        "TERTIARY" => Some(3),
                        other => other.parse::<u32>().ok(),
                    })
                    .or_else(|| u32::try_from(idx).ok().and_then(|v| v.checked_add(1)));
                let Some(precedence) = precedence else {
                    continue;
                };
                let mat = child_node(dnode, "SimpleDatum")
                    .and_then(|sd| {
                        child_text_or_enum(sd, "MaterialModifier", "MaterialModifierEnum")
                    })
                    .or_else(|| {
                        child_text_or_enum(dnode, "MaterialModifier", "MaterialModifierEnum")
                    });
                if let Some(mat) = mat {
                    extras.drf_datum_modifiers.insert((drf_id, precedence), mat);
                }
            }
        }
    }
}

pub(crate) fn parse_characteristics_extras(node: Node<'_, '_>, extras: &mut QifPmiExtras) {
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "CharacteristicDefinitions" => {
                for item in child.children().filter(Node::is_element) {
                    let Some(id) = xml::parse_u64_attr(item, "id") else {
                        continue;
                    };
                    let mut extra = QifCharDefExtra::default();
                    let unit_id = child_node(item, "UnitId")
                        .or_else(|| child_node(item, "Unit"))
                        .and_then(xml::parse_id_ref_child)
                        .or_else(|| xml::parse_u64_attr(item, "unitId"));
                    let tol_node = child_node(item, "ToleranceValue");
                    extra.unit_id =
                        unit_id.or_else(|| tol_node.and_then(|t| xml::parse_u64_attr(t, "unitId")));
                    extra.unit_name = child_node(item, "UnitName")
                        .and_then(xml::trimmed_text)
                        .or_else(|| {
                            tol_node.and_then(|t| {
                                t.attribute("linearUnit")
                                    .or_else(|| t.attribute("angularUnit"))
                                    .or_else(|| t.attribute("unit"))
                                    .map(|s| s.trim().to_owned())
                            })
                        })
                        .or_else(|| {
                            item.attribute("linearUnit")
                                .or_else(|| item.attribute("angularUnit"))
                                .or_else(|| item.attribute("unit"))
                                .map(|s| s.trim().to_owned())
                        });
                    extra.zone_shape = child_node(item, "ZoneShape").and_then(|z| {
                        z.children()
                            .find(Node::is_element)
                            .map(|e| {
                                xml::trimmed_text(e)
                                    .unwrap_or_else(|| e.tag_name().name().to_owned())
                            })
                            .or_else(|| xml::trimmed_text(z))
                    });
                    extra.material_condition =
                        child_text_or_enum(item, "MaterialCondition", "MaterialModifierEnum")
                            .or_else(|| {
                                child_text_or_enum(item, "MaterialModifier", "MaterialModifierEnum")
                            })
                            .or_else(|| {
                                child_node(item, "MaterialCondition").and_then(|n| {
                                    n.children()
                                        .find(Node::is_element)
                                        .and_then(xml::trimmed_text)
                                })
                            });
                    extra.datum_ref_frame_id =
                        child_node(item, "DatumReferenceFrameId").and_then(xml::parse_id_ref_child);
                    let (pz_present, pz_len) = parse_projected_zone(item);
                    extra.projected_zone_present = pz_present;
                    extra.projected_zone_length = pz_len;
                    extra.composite_of_id = parse_composite_of_id(item);
                    for sub in item.children().filter(Node::is_element) {
                        if matches!(
                            sub.tag_name().name(),
                            "CompositeSegment" | "LowerSegment" | "CompositeLowerSegment"
                        ) {
                            let (seg_pz_present, seg_pz_len) = parse_projected_zone(sub);
                            extra.composite_segments.push(QifCompositeSegment {
                                tolerance_value: child_finite(
                                    sub,
                                    &["ToleranceValue", "Tolerance"],
                                ),
                                datum_ref_frame_id: child_node(sub, "DatumReferenceFrameId")
                                    .and_then(xml::parse_id_ref_child),
                                material_condition: child_text_or_enum(
                                    sub,
                                    "MaterialCondition",
                                    "MaterialModifierEnum",
                                )
                                .or_else(|| {
                                    child_text_or_enum(
                                        sub,
                                        "MaterialModifier",
                                        "MaterialModifierEnum",
                                    )
                                }),
                                zone_shape: parse_zone_shape_child(sub),
                                projected_zone_present: seg_pz_present,
                                projected_zone_length: seg_pz_len,
                            });
                        }
                    }

                    if let Some(tol) = child_node(item, "Tolerance") {
                        extra.plus_tolerance =
                            child_finite(tol, &["PlusTolerance", "UpperTolerance", "Plus"]);
                        extra.minus_tolerance =
                            child_finite(tol, &["MinusTolerance", "LowerTolerance", "Minus"]);
                        extra.min_value = child_finite(tol, &["MinValue", "MinimumValue"]);
                        extra.max_value = child_finite(tol, &["MaxValue", "MaximumValue"]);
                    }
                    extra.plus_tolerance = extra.plus_tolerance.or_else(|| {
                        child_finite(item, &["PlusTolerance", "UpperTolerance", "Plus"])
                    });
                    extra.minus_tolerance = extra.minus_tolerance.or_else(|| {
                        child_finite(item, &["MinusTolerance", "LowerTolerance", "Minus"])
                    });
                    extra.min_value = extra
                        .min_value
                        .or_else(|| child_finite(item, &["MinValue", "MinimumValue"]));
                    extra.max_value = extra
                        .max_value
                        .or_else(|| child_finite(item, &["MaxValue", "MaximumValue"]));

                    extras.char_def_extras.insert(id, extra);
                }
            }
            "CharacteristicNominals" => {
                for item in child.children().filter(Node::is_element) {
                    let Some(id) = xml::parse_u64_attr(item, "id") else {
                        continue;
                    };
                    let val_node = child_node(item, "TargetValue")
                        .or_else(|| child_node(item, "NominalValue"));
                    let unit_id = child_node(item, "UnitId")
                        .or_else(|| child_node(item, "Unit"))
                        .and_then(xml::parse_id_ref_child)
                        .or_else(|| xml::parse_u64_attr(item, "unitId"))
                        .or_else(|| val_node.and_then(|v| xml::parse_u64_attr(v, "unitId")));
                    let unit_name = child_node(item, "UnitName")
                        .and_then(xml::trimmed_text)
                        .or_else(|| {
                            val_node.and_then(|v| {
                                v.attribute("linearUnit")
                                    .or_else(|| v.attribute("angularUnit"))
                                    .or_else(|| v.attribute("unit"))
                                    .map(|s| s.trim().to_owned())
                            })
                        });
                    let mut feature_nominal_ids = Vec::new();
                    if let Some(fnids) = child_node(item, "FeatureNominalIds") {
                        let mut ignored_cap = false;
                        xml::collect_id_list(fnids, &mut feature_nominal_ids, &mut ignored_cap);
                    } else if let Some(fnid) =
                        child_node(item, "FeatureNominalId").and_then(xml::parse_id_ref_child)
                    {
                        feature_nominal_ids.push(fnid);
                    }
                    let composite_of_id = parse_composite_of_id(item);
                    extras.char_nom_extras.insert(
                        id,
                        QifCharNomExtra {
                            unit_id,
                            unit_name,
                            feature_nominal_ids,
                            composite_of_id,
                        },
                    );
                }
            }
            _ => {}
        }
    }
}

/// Lowers QIF datums, DRFs, and characteristics into `ir.model.pmi`.
pub(crate) fn lower_pmi(
    exchange: &QifExchangeDocument,
    extras: &QifPmiExtras,
    topo_map: &QifTopologyMap,
    primary_mm_per_unit: f64,
    primary_rad_per_unit: Option<f64>,
    ir: &mut CadIr,
) -> PmiLowerResult {
    let mut result = PmiLowerResult::default();

    let mut other_units_by_id: BTreeMap<u64, &QifOtherUnit> = BTreeMap::new();
    for u in &exchange.context.other_units {
        if u.id > 0 {
            other_units_by_id.insert(u.id, u);
        }
    }
    for u in &extras.nested_other_units {
        if u.id > 0 {
            other_units_by_id.entry(u.id).or_insert(u);
        }
    }

    let feat_nom_by_id: BTreeMap<u64, &crate::model::QifFeatureNominal> = exchange
        .features
        .nominals
        .iter()
        .map(|f| (f.id, f))
        .collect();
    let feat_item_by_id: BTreeMap<u64, &crate::model::QifFeatureItem> =
        exchange.features.items.iter().map(|f| (f.id, f)).collect();

    // 1. Datums
    let mut datum_map: BTreeMap<u64, PmiId> = BTreeMap::new();
    for datum in &exchange.datums.definitions {
        let targets =
            resolve_feature_nominal_targets(&datum.feature_nominal_ids, &feat_nom_by_id, topo_map);
        let pmi_id = ids::pmi_datum(datum.id);
        let identification = datum.label.as_deref().and_then(NonBlankString::new);
        let mut ann = PmiAnnotation::new(
            pmi_id.clone(),
            targets,
            PmiDefinition::Datum { identification },
        );
        ann.name = datum.label.as_ref().map(|l| format!("Datum {l}"));
        ann.native_ref = Some(ids::native_record("datums", 0));
        ir.model.pmi.push(ann);
        datum_map.insert(datum.id, pmi_id);
    }

    // 2. Datum Reference Frames
    let mut drf_map: BTreeMap<u64, PmiId> = BTreeMap::new();
    for drf in &exchange.datums.reference_frames {
        if drf.datums.is_empty() {
            result.unlowered_reasons.push(format!(
                "DatumReferenceFrame id={} has no datum entries",
                drf.id
            ));
            continue;
        }
        let mut refs = Vec::new();
        let mut complete = true;
        for dref in &drf.datums {
            let Some(datum_pmi_id) = datum_map.get(&dref.datum_id) else {
                result.unlowered_reasons.push(format!(
                    "DatumReferenceFrame id={} references missing Datum id={}",
                    drf.id, dref.datum_id
                ));
                complete = false;
                continue;
            };
            let Some(precedence) = NonZeroU32::new(dref.precedence) else {
                complete = false;
                continue;
            };
            let mut modifiers = Vec::new();
            let raw_mat = dref.material_condition.as_deref().or_else(|| {
                extras
                    .drf_datum_modifiers
                    .get(&(drf.id, dref.precedence))
                    .map(String::as_str)
            });
            if let Some(m) = raw_mat.and_then(map_datum_modifier) {
                modifiers.push(m);
            }
            for extra_mod in &dref.modifiers {
                if let Some(m) = map_datum_modifier(extra_mod) {
                    modifiers.push(m);
                }
            }
            let mut datum_ref = DatumReference::new(datum_pmi_id.clone(), precedence);
            datum_ref.modifiers = modifiers;
            refs.push(datum_ref);
        }
        if !complete || refs.is_empty() {
            continue;
        }
        let pmi_id = ids::pmi_drf(drf.id);
        let mut ann = PmiAnnotation::new(
            pmi_id.clone(),
            Vec::new(),
            PmiDefinition::DatumSystem { references: refs },
        );
        ann.name.clone_from(&drf.name);
        ann.native_ref = Some(ids::native_record("datums", 0));
        ir.model.pmi.push(ann);
        drf_map.insert(drf.id, pmi_id);
    }

    // 3. Characteristics (link Items -> Nominals -> Definitions; also emit
    //    unreferenced nominals/definitions so partial QIF documents still lower).
    let char_def_by_id: BTreeMap<u64, &QifCharacteristicDefinition> = exchange
        .characteristics
        .definitions
        .iter()
        .map(|d| (d.id, d))
        .collect();
    let char_nom_by_id: BTreeMap<u64, &QifCharacteristicNominal> = exchange
        .characteristics
        .nominals
        .iter()
        .map(|n| (n.id, n))
        .collect();

    let mut covered_nominals: BTreeSet<u64> = BTreeSet::new();
    let mut covered_defs: BTreeSet<u64> = BTreeSet::new();
    let mut pending_composite_links: Vec<(PmiId, u64)> = Vec::new();
    let mut emitted_by_key: BTreeMap<u64, (PmiId, GeometricToleranceKind)> = BTreeMap::new();
    let mut emitted_by_def: BTreeMap<u64, (PmiId, GeometricToleranceKind)> = BTreeMap::new();
    let mut emitted_by_nom: BTreeMap<u64, (PmiId, GeometricToleranceKind)> = BTreeMap::new();

    for item in &exchange.characteristics.items {
        let nom = item
            .nominal_id
            .and_then(|id| char_nom_by_id.get(&id).copied());
        if let Some(n) = nom {
            covered_nominals.insert(n.id);
        }
        let def_id = item
            .definition_id
            .or_else(|| nom.and_then(|n| n.definition_id));
        let def = def_id.and_then(|id| char_def_by_id.get(&id).copied());
        if let Some(d) = def {
            covered_defs.insert(d.id);
        }
        let mut targets = resolve_feature_item_targets(
            &item.feature_item_ids,
            &feat_item_by_id,
            &feat_nom_by_id,
            topo_map,
        );
        if targets.is_empty() {
            if let Some(n) = nom {
                let mut fnids = n.feature_nominal_ids.clone();
                if fnids.is_empty() {
                    if let Some(ext) = extras.char_nom_extras.get(&n.id) {
                        fnids.extend_from_slice(&ext.feature_nominal_ids);
                    }
                }
                targets = resolve_feature_nominal_targets(&fnids, &feat_nom_by_id, topo_map);
            }
        }
        lower_characteristic_entry(
            &mut CharLowerCtx {
                extras,
                other_units_by_id: &other_units_by_id,
                drf_map: &drf_map,
                primary_mm_per_unit,
                primary_rad_per_unit,
                ir,
                result: &mut result,
                pending_composite_links: &mut pending_composite_links,
                emitted_by_key: &mut emitted_by_key,
                emitted_by_def: &mut emitted_by_def,
                emitted_by_nom: &mut emitted_by_nom,
            },
            CharEntry {
                key_id: item.id,
                kind_name: &item.kind,
                name: item.name.as_deref(),
                def,
                nom,
                targets,
            },
        );
    }

    for nom in &exchange.characteristics.nominals {
        if covered_nominals.contains(&nom.id) {
            continue;
        }
        let def = nom
            .definition_id
            .and_then(|id| char_def_by_id.get(&id).copied());
        if let Some(d) = def {
            covered_defs.insert(d.id);
        }
        let mut fnids = nom.feature_nominal_ids.clone();
        if fnids.is_empty() {
            if let Some(ext) = extras.char_nom_extras.get(&nom.id) {
                fnids.extend_from_slice(&ext.feature_nominal_ids);
            }
        }
        let targets = resolve_feature_nominal_targets(&fnids, &feat_nom_by_id, topo_map);
        lower_characteristic_entry(
            &mut CharLowerCtx {
                extras,
                other_units_by_id: &other_units_by_id,
                drf_map: &drf_map,
                primary_mm_per_unit,
                primary_rad_per_unit,
                ir,
                result: &mut result,
                pending_composite_links: &mut pending_composite_links,
                emitted_by_key: &mut emitted_by_key,
                emitted_by_def: &mut emitted_by_def,
                emitted_by_nom: &mut emitted_by_nom,
            },
            CharEntry {
                key_id: nom.id,
                kind_name: &nom.kind,
                name: nom.name.as_deref(),
                def,
                nom: Some(nom),
                targets,
            },
        );
    }

    for def in &exchange.characteristics.definitions {
        if covered_defs.contains(&def.id) {
            continue;
        }
        lower_characteristic_entry(
            &mut CharLowerCtx {
                extras,
                other_units_by_id: &other_units_by_id,
                drf_map: &drf_map,
                primary_mm_per_unit,
                primary_rad_per_unit,
                ir,
                result: &mut result,
                pending_composite_links: &mut pending_composite_links,
                emitted_by_key: &mut emitted_by_key,
                emitted_by_def: &mut emitted_by_def,
                emitted_by_nom: &mut emitted_by_nom,
            },
            CharEntry {
                key_id: def.id,
                kind_name: &def.kind,
                name: def.name.as_deref(),
                def: Some(def),
                nom: None,
                targets: Vec::new(),
            },
        );
    }

    wire_composite_links(
        &pending_composite_links,
        &emitted_by_key,
        &emitted_by_def,
        &emitted_by_nom,
        ir,
    );

    result
}

struct CharLowerCtx<'a> {
    extras: &'a QifPmiExtras,
    other_units_by_id: &'a BTreeMap<u64, &'a QifOtherUnit>,
    drf_map: &'a BTreeMap<u64, PmiId>,
    primary_mm_per_unit: f64,
    primary_rad_per_unit: Option<f64>,
    ir: &'a mut CadIr,
    result: &'a mut PmiLowerResult,
    pending_composite_links: &'a mut Vec<(PmiId, u64)>,
    emitted_by_key: &'a mut BTreeMap<u64, (PmiId, GeometricToleranceKind)>,
    emitted_by_def: &'a mut BTreeMap<u64, (PmiId, GeometricToleranceKind)>,
    emitted_by_nom: &'a mut BTreeMap<u64, (PmiId, GeometricToleranceKind)>,
}

struct CharEntry<'a> {
    key_id: u64,
    kind_name: &'a str,
    name: Option<&'a str>,
    def: Option<&'a QifCharacteristicDefinition>,
    nom: Option<&'a QifCharacteristicNominal>,
    targets: Vec<InstanceTarget<PmiTarget>>,
}

fn lower_characteristic_entry(ctx: &mut CharLowerCtx<'_>, entry: CharEntry<'_>) {
    let CharEntry {
        key_id,
        kind_name,
        name,
        def,
        nom,
        targets,
    } = entry;
    let extras = ctx.extras;
    let other_units_by_id = ctx.other_units_by_id;
    let drf_map = ctx.drf_map;
    let primary_mm_per_unit = ctx.primary_mm_per_unit;
    let primary_rad_per_unit = ctx.primary_rad_per_unit;
    let ir = &mut *ctx.ir;
    let result = &mut *ctx.result;
    let def_extra = def.and_then(|d| extras.char_def_extras.get(&d.id));
    let nom_extra = nom.and_then(|n| extras.char_nom_extras.get(&n.id));
    let effective_kind = def
        .map(|d| d.kind.as_str())
        .or_else(|| nom.map(|n| n.kind.as_str()))
        .unwrap_or(kind_name);

    let unit_id = def
        .and_then(|d| d.unit_id)
        .or_else(|| def_extra.and_then(|e| e.unit_id))
        .or_else(|| nom.and_then(|n| n.unit_id))
        .or_else(|| nom_extra.and_then(|e| e.unit_id));
    let unit_name = def
        .and_then(|d| d.unit_name.as_deref())
        .or_else(|| def_extra.and_then(|e| e.unit_name.as_deref()))
        .or_else(|| nom.and_then(|n| n.unit_name.as_deref()))
        .or_else(|| nom_extra.and_then(|e| e.unit_name.as_deref()));

    if let Some(geom_kind) = map_geometric_tolerance_kind(effective_kind) {
        let Some(tol_raw) = def.and_then(|d| d.tolerance_value) else {
            result.unlowered_reasons.push(format!(
                "Geometric characteristic `{effective_kind}` id={key_id} has no ToleranceValue"
            ));
            return;
        };
        let mm_scale =
            resolve_linear_mm(unit_id, unit_name, primary_mm_per_unit, other_units_by_id);
        let scaled_tol = tol_raw * mm_scale;
        let magnitude = PmiValue::new(scaled_tol, PmiQuantity::Length).and_then(PmiMagnitude::new);
        let Some(magnitude) = magnitude else {
            result.unlowered_reasons.push(format!(
                "Geometric characteristic `{effective_kind}` id={key_id} tolerance `{scaled_tol}` is invalid"
            ));
            return;
        };
        let drf_id = nom
            .and_then(|n| n.datum_reference_frame_id)
            .or_else(|| def.and_then(|d| d.datum_reference_frame_id))
            .or_else(|| def_extra.and_then(|e| e.datum_ref_frame_id));
        let datum_system = drf_id.and_then(|id| drf_map.get(&id).cloned());
        if drf_id.is_some() && datum_system.is_none() {
            result.unlowered_reasons.push(format!(
                "Geometric characteristic `{effective_kind}` id={key_id} references unlowered DRF id={}",
                drf_id.unwrap_or(0)
            ));
        }

        let mut modifiers = Vec::new();
        let mat_raw = def
            .and_then(|d| d.material_condition.as_deref())
            .or_else(|| def_extra.and_then(|e| e.material_condition.as_deref()));
        if let Some(m) = mat_raw.and_then(map_tolerance_modifier) {
            modifiers.push(m);
        }
        if let Some(extra) = def_extra {
            if extra.projected_zone_present {
                let length = extra
                    .projected_zone_length
                    .and_then(|v| PositiveLength::new(v * mm_scale));
                modifiers.retain(|m| !matches!(m, ToleranceModifier::ProjectedZone { .. }));
                modifiers.push(ToleranceModifier::ProjectedZone { length });
            }
        }

        let mut zones = Vec::new();
        let zone_raw = def
            .and_then(|d| d.zone_shape.as_deref())
            .or_else(|| def_extra.and_then(|e| e.zone_shape.as_deref()));
        if let Some(form) = zone_raw.and_then(map_zone_form) {
            zones.push(ToleranceZone::new(form));
        }

        let pmi_id = ids::pmi_characteristic(key_id);
        let mut ann = PmiAnnotation::new(
            pmi_id.clone(),
            targets.clone(),
            PmiDefinition::GeometricTolerance {
                tolerance: geom_kind.clone(),
                magnitude: Some(magnitude),
                defined_unit: None,
                defined_area_unit: None,
                defined_area_second_unit: None,
                datum_system,
                modifiers,
                displacement: None,
                maximum_upper: None,
                composite_of: None,
                zones,
            },
        );
        ann.name = name
            .or_else(|| nom.and_then(|n| n.name.as_deref()))
            .or_else(|| def.and_then(|d| d.name.as_deref()))
            .map(str::to_owned);
        ann.native_ref = Some(ids::native_record("characteristics", 0));
        ir.model.pmi.push(ann);

        ctx.emitted_by_key
            .entry(key_id)
            .or_insert_with(|| (pmi_id.clone(), geom_kind.clone()));
        if let Some(d) = def {
            ctx.emitted_by_def
                .entry(d.id)
                .or_insert_with(|| (pmi_id.clone(), geom_kind.clone()));
        }
        if let Some(n) = nom {
            ctx.emitted_by_nom
                .entry(n.id)
                .or_insert_with(|| (pmi_id.clone(), geom_kind.clone()));
        }
        if let Some(parent_ref) = nom_extra
            .and_then(|e| e.composite_of_id)
            .or_else(|| def_extra.and_then(|e| e.composite_of_id))
        {
            ctx.pending_composite_links
                .push((pmi_id.clone(), parent_ref));
        }

        if let Some(extra) = def_extra {
            for (seg_idx, seg) in extra.composite_segments.iter().enumerate() {
                let Some(seg_tol_raw) = seg.tolerance_value else {
                    continue;
                };
                let Some(seg_mag) = PmiValue::new(seg_tol_raw * mm_scale, PmiQuantity::Length)
                    .and_then(PmiMagnitude::new)
                else {
                    continue;
                };
                let Some(seg_idx_u64) = u64::try_from(seg_idx).ok() else {
                    continue;
                };
                let seg_drf = seg
                    .datum_ref_frame_id
                    .and_then(|id| drf_map.get(&id).cloned());
                let mut seg_modifiers = Vec::new();
                if let Some(m) = seg
                    .material_condition
                    .as_deref()
                    .and_then(map_tolerance_modifier)
                {
                    seg_modifiers.push(m);
                }
                if seg.projected_zone_present {
                    let length = seg
                        .projected_zone_length
                        .and_then(|v| PositiveLength::new(v * mm_scale));
                    seg_modifiers.retain(|m| !matches!(m, ToleranceModifier::ProjectedZone { .. }));
                    seg_modifiers.push(ToleranceModifier::ProjectedZone { length });
                }
                let mut seg_zones = Vec::new();
                if let Some(form) = seg.zone_shape.as_deref().and_then(map_zone_form) {
                    seg_zones.push(ToleranceZone::new(form));
                }
                let mut seg_ann = PmiAnnotation::new(
                    ids::pmi_composite_segment(key_id, seg_idx_u64),
                    targets.clone(),
                    PmiDefinition::GeometricTolerance {
                        tolerance: geom_kind.clone(),
                        magnitude: Some(seg_mag),
                        defined_unit: None,
                        defined_area_unit: None,
                        defined_area_second_unit: None,
                        datum_system: seg_drf,
                        modifiers: seg_modifiers,
                        displacement: None,
                        maximum_upper: None,
                        composite_of: Some(pmi_id.clone()),
                        zones: seg_zones,
                    },
                );
                seg_ann.native_ref = Some(ids::native_record("characteristics", 0));
                ir.model.pmi.push(seg_ann);
            }
        }
        return;
    }

    if let Some(dim_kind) = map_dimension_kind(effective_kind) {
        let is_angular = dim_kind.is_angular();
        let quantity = if is_angular {
            PmiQuantity::Angle
        } else {
            PmiQuantity::Length
        };
        let scale = if is_angular {
            resolve_angular_rad(
                unit_id,
                unit_name,
                primary_rad_per_unit.unwrap_or(1.0),
                other_units_by_id,
            )
        } else {
            resolve_linear_mm(unit_id, unit_name, primary_mm_per_unit, other_units_by_id)
        };
        let nom_scale = if is_angular {
            resolve_angular_rad(
                nom.and_then(|n| n.unit_id)
                    .or_else(|| nom_extra.and_then(|e| e.unit_id))
                    .or(unit_id),
                nom.and_then(|n| n.unit_name.as_deref())
                    .or_else(|| nom_extra.and_then(|e| e.unit_name.as_deref()))
                    .or(unit_name),
                primary_rad_per_unit.unwrap_or(1.0),
                other_units_by_id,
            )
        } else {
            resolve_linear_mm(
                nom.and_then(|n| n.unit_id)
                    .or_else(|| nom_extra.and_then(|e| e.unit_id))
                    .or(unit_id),
                nom.and_then(|n| n.unit_name.as_deref())
                    .or_else(|| nom_extra.and_then(|e| e.unit_name.as_deref()))
                    .or(unit_name),
                primary_mm_per_unit,
                other_units_by_id,
            )
        };

        let mut dim = PmiDimension::new(dim_kind);
        let nominal_mm = nom.and_then(|n| n.nominal_value).map(|v| v * nom_scale);
        if let Some(nv) = nominal_mm {
            if let Some(pmi_val) = PmiValue::new(nv, quantity) {
                dim.nominal = Some(Dimension::Literal(pmi_val));
            }
        }

        let tolerance = build_dimension_tolerance(nominal_mm, def, def_extra, scale);
        dim.tolerance = tolerance;

        if dim.nominal.is_none() && dim.tolerance.is_none() {
            result.unlowered_reasons.push(format!(
                "Dimensional characteristic `{effective_kind}` id={key_id} has neither nominal nor tolerance"
            ));
            return;
        }

        let pmi_id = ids::pmi_characteristic(key_id);
        let mut ann = PmiAnnotation::new(pmi_id, targets, PmiDefinition::Dimension(dim));
        ann.name = name
            .or_else(|| nom.and_then(|n| n.name.as_deref()))
            .or_else(|| def.and_then(|d| d.name.as_deref()))
            .map(str::to_owned);
        ann.native_ref = Some(ids::native_record("characteristics", 0));
        ir.model.pmi.push(ann);
        return;
    }

    result.unlowered_reasons.push(format!(
        "Characteristic `{effective_kind}` id={key_id} is not supported for neutral PMI lowering"
    ));
}

fn build_dimension_tolerance(
    nominal_scaled: Option<f64>,
    def: Option<&QifCharacteristicDefinition>,
    def_extra: Option<&QifCharDefExtra>,
    scale: f64,
) -> Option<Tolerance> {
    if let (Some(plus), Some(minus)) = (
        def_extra.and_then(|e| e.plus_tolerance),
        def_extra.and_then(|e| e.minus_tolerance),
    ) {
        let upper = plus * scale;
        let lower = if minus > 0.0 {
            -minus * scale
        } else {
            minus * scale
        };
        let (lo, hi) = (FiniteReal::new(lower)?, FiniteReal::new(upper)?);
        let dev = Deviations {
            lower: lo,
            upper: hi,
        };
        return dev.is_ordered().then_some(Tolerance::Deviations(dev));
    }
    if let (Some(nom), Some(min_v), Some(max_v)) = (
        nominal_scaled,
        def_extra.and_then(|e| e.min_value),
        def_extra.and_then(|e| e.max_value),
    ) {
        let lo = FiniteReal::new(min_v * scale - nom)?;
        let hi = FiniteReal::new(max_v * scale - nom)?;
        let dev = Deviations {
            lower: lo,
            upper: hi,
        };
        return dev.is_ordered().then_some(Tolerance::Deviations(dev));
    }
    if let Some(tol_val) = def.and_then(|d| d.tolerance_value) {
        if tol_val > 0.0 {
            let half = (tol_val * scale) * 0.5;
            let lo = FiniteReal::new(-half)?;
            let hi = FiniteReal::new(half)?;
            return Some(Tolerance::Deviations(Deviations {
                lower: lo,
                upper: hi,
            }));
        }
    }
    None
}

fn resolve_linear_mm(
    unit_id: Option<u64>,
    unit_name: Option<&str>,
    primary_mm_per_unit: f64,
    other_units_by_id: &BTreeMap<u64, &QifOtherUnit>,
) -> f64 {
    if let Some(uid) = unit_id {
        if let Some(unit) = other_units_by_id.get(&uid) {
            if let Some(mm) = xml::resolve_linear_mm_per_unit(
                unit.si_unit_name.as_deref(),
                unit.unit_name.as_deref(),
                unit.conversion_factor,
            ) {
                return mm;
            }
        }
    }
    if let Some(name) = unit_name {
        if let Some(mm) = xml::resolve_linear_mm_per_unit(None, Some(name), None) {
            return mm;
        }
    }
    primary_mm_per_unit
}

fn resolve_angular_rad(
    unit_id: Option<u64>,
    unit_name: Option<&str>,
    primary_rad_per_unit: f64,
    other_units_by_id: &BTreeMap<u64, &QifOtherUnit>,
) -> f64 {
    if let Some(uid) = unit_id {
        if let Some(unit) = other_units_by_id.get(&uid) {
            if let Some(rad) = xml::resolve_angular_rad_per_unit(
                unit.si_unit_name.as_deref(),
                unit.unit_name.as_deref(),
                unit.conversion_factor,
            ) {
                return rad;
            }
        }
    }
    if let Some(name) = unit_name {
        if let Some(rad) = xml::resolve_angular_rad_per_unit(None, Some(name), None) {
            return rad;
        }
    }
    primary_rad_per_unit
}

fn resolve_feature_nominal_targets(
    feature_nominal_ids: &[u64],
    feat_nom_by_id: &BTreeMap<u64, &crate::model::QifFeatureNominal>,
    topo_map: &QifTopologyMap,
) -> Vec<InstanceTarget<PmiTarget>> {
    let mut targets = Vec::new();
    let mut seen_faces = BTreeSet::new();
    let mut seen_edges = BTreeSet::new();
    let mut seen_vertices = BTreeSet::new();
    let mut seen_bodies = BTreeSet::new();

    for fnid in feature_nominal_ids {
        let Some(fnom) = feat_nom_by_id.get(fnid) else {
            continue;
        };
        for &eid in &fnom.entity_internal_ids {
            if let Some(face) = topo_map.faces.get(&eid) {
                if seen_faces.insert(eid) {
                    targets.push(InstanceTarget::new(PmiTarget::Face { face: face.clone() }));
                }
            } else if let Some(edge) = topo_map.edges.get(&eid) {
                if seen_edges.insert(eid) {
                    targets.push(InstanceTarget::new(PmiTarget::Edge { edge: edge.clone() }));
                }
            } else if let Some(vertex) = topo_map.vertices.get(&eid) {
                if seen_vertices.insert(eid) {
                    targets.push(InstanceTarget::new(PmiTarget::Vertex {
                        vertex: vertex.clone(),
                    }));
                }
            } else if let Some(body) = topo_map.bodies.get(&eid) {
                if seen_bodies.insert(eid) {
                    targets.push(InstanceTarget::new(PmiTarget::Body { body: body.clone() }));
                }
            }
        }
    }
    targets
}

fn resolve_feature_item_targets(
    feature_item_ids: &[u64],
    feat_item_by_id: &BTreeMap<u64, &crate::model::QifFeatureItem>,
    feat_nom_by_id: &BTreeMap<u64, &crate::model::QifFeatureNominal>,
    topo_map: &QifTopologyMap,
) -> Vec<InstanceTarget<PmiTarget>> {
    let mut nom_ids = Vec::new();
    let mut direct_entities = Vec::new();
    for fiid in feature_item_ids {
        let Some(fitem) = feat_item_by_id.get(fiid) else {
            continue;
        };
        if let Some(nid) = fitem.nominal_id {
            nom_ids.push(nid);
        }
        direct_entities.extend_from_slice(&fitem.entity_internal_ids);
    }
    let mut targets = resolve_feature_nominal_targets(&nom_ids, feat_nom_by_id, topo_map);
    if targets.is_empty() && !direct_entities.is_empty() {
        for eid in direct_entities {
            if let Some(face) = topo_map.faces.get(&eid) {
                targets.push(InstanceTarget::new(PmiTarget::Face { face: face.clone() }));
            } else if let Some(edge) = topo_map.edges.get(&eid) {
                targets.push(InstanceTarget::new(PmiTarget::Edge { edge: edge.clone() }));
            } else if let Some(vertex) = topo_map.vertices.get(&eid) {
                targets.push(InstanceTarget::new(PmiTarget::Vertex {
                    vertex: vertex.clone(),
                }));
            } else if let Some(body) = topo_map.bodies.get(&eid) {
                targets.push(InstanceTarget::new(PmiTarget::Body { body: body.clone() }));
            }
        }
    }
    targets
}

fn strip_characteristic_suffix(raw: &str) -> String {
    let trimmed = raw.trim();
    let mut stem = trimmed;
    for suffix in [
        "CharacteristicDefinition",
        "CharacteristicNominal",
        "CharacteristicItem",
        "CharacteristicMeasurement",
        "Characteristic",
    ] {
        if let Some(stripped) = stem.strip_suffix(suffix) {
            stem = stripped;
            break;
        }
    }
    let lower = stem.to_ascii_lowercase();
    lower.strip_suffix("tolerance").unwrap_or(&lower).to_owned()
}

fn map_geometric_tolerance_kind(raw: &str) -> Option<GeometricToleranceKind> {
    match strip_characteristic_suffix(raw).as_str() {
        "straightness" => Some(GeometricToleranceKind::Straightness),
        "flatness" => Some(GeometricToleranceKind::Flatness),
        "circularity" | "roundness" => Some(GeometricToleranceKind::Roundness),
        "cylindricity" => Some(GeometricToleranceKind::Cylindricity),
        "coaxiality" => Some(GeometricToleranceKind::Coaxiality),
        "lineprofile" | "profileofaline" | "profileline" => {
            Some(GeometricToleranceKind::LineProfile)
        }
        "surfaceprofile" | "profileofasurface" | "profilesurface" => {
            Some(GeometricToleranceKind::SurfaceProfile)
        }
        "angularity" => Some(GeometricToleranceKind::Angularity),
        "perpendicularity" => Some(GeometricToleranceKind::Perpendicularity),
        "parallelism" => Some(GeometricToleranceKind::Parallelism),
        "position" | "trueposition" | "positional" => Some(GeometricToleranceKind::Position),
        "concentricity" => Some(GeometricToleranceKind::Concentricity),
        "symmetry" => Some(GeometricToleranceKind::Symmetry),
        "circularrunout" | "runout" | "runoutcircular" => {
            Some(GeometricToleranceKind::CircularRunout)
        }
        "totalrunout" | "runouttotal" => Some(GeometricToleranceKind::TotalRunout),
        _ => None,
    }
}

fn map_dimension_kind(raw: &str) -> Option<PmiDimensionKind> {
    match strip_characteristic_suffix(raw).as_str() {
        "diameter" => Some(PmiDimensionKind::Diameter),
        "radius" => Some(PmiDimensionKind::Radius),
        "distancebetween" | "distancefrom" | "linear" | "lineardimension" | "length" => {
            Some(PmiDimensionKind::Linear)
        }
        "anglebetween" | "angular" | "angulardimension" | "angle" => {
            Some(PmiDimensionKind::Angular)
        }
        "width" | "thickness" | "height" | "depth" | "size" => Some(PmiDimensionKind::Size),
        "sphericaldiameter" => Some(PmiDimensionKind::SphericalDiameter),
        "sphericalradius" => Some(PmiDimensionKind::SphericalRadius),
        _ => None,
    }
}

fn map_datum_modifier(raw: &str) -> Option<DatumModifier> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "" | "NONE" | "RFS" | "REGARDLESS" => None,
        "MMC" | "MAX" | "MAXIMUM" | "MAXIMUM_MATERIAL" => {
            Some(DatumModifier::MaximumMaterialRequirement)
        }
        "LMC" | "MIN" | "LEAST" | "LEAST_MATERIAL" => Some(DatumModifier::LeastMaterialRequirement),
        "BASIC" => Some(DatumModifier::Basic),
        "FREE_STATE" | "FREESTATE" => Some(DatumModifier::FreeState),
        "TRANSLATION" => Some(DatumModifier::Translation),
        "ORIENTATION" => Some(DatumModifier::Orientation),
        _ => NonBlankString::new(raw).map(|text| {
            DatumModifier::Native(NativeName::text(cadmpeg_ir::codec_id!("qif"), text))
        }),
    }
}

fn map_tolerance_modifier(raw: &str) -> Option<ToleranceModifier> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "" | "NONE" | "RFS" | "REGARDLESS" => None,
        "MMC" | "MAX" | "MAXIMUM" | "MAXIMUM_MATERIAL" => {
            Some(ToleranceModifier::MaximumMaterialRequirement)
        }
        "LMC" | "MIN" | "LEAST" | "LEAST_MATERIAL" => {
            Some(ToleranceModifier::LeastMaterialRequirement)
        }
        "FREE_STATE" | "FREESTATE" => Some(ToleranceModifier::FreeState),
        "TANGENT_PLANE" | "TANGENTPLANE" => Some(ToleranceModifier::TangentPlane),
        "COMMON_ZONE" | "COMMONZONE" => Some(ToleranceModifier::CommonZone),
        "STATISTICAL" => Some(ToleranceModifier::StatisticalTolerance),
        "ALL_AROUND" | "ALLAROUND" => Some(ToleranceModifier::AllAround),
        "CONTINUOUS_FEATURES" | "CF" => Some(ToleranceModifier::ContinuousFeatures),
        "UNITED_FEATURE" | "UF" => Some(ToleranceModifier::UnitedFeature),
        "SEPARATE_REQUIREMENT" | "SEP_REQT" => Some(ToleranceModifier::SeparateRequirement),
        "EACH_ELEMENT" | "EACHELEMENT" => Some(ToleranceModifier::EachElement),
        "EACH_RADIAL_ELEMENT" => Some(ToleranceModifier::EachRadialElement),
        "RECIPROCITY" | "RECIPROCITY_REQUIREMENT" => {
            Some(ToleranceModifier::ReciprocityRequirement)
        }
        "ANY_CROSS_SECTION" | "ACS" => Some(ToleranceModifier::AnyCrossSection),
        "PROJECTED" | "PROJECTED_ZONE" | "PROJECTEDTOLERANCEZONE" | "P" => {
            Some(ToleranceModifier::ProjectedZone { length: None })
        }
        _ => NonBlankString::new(raw).map(|text| {
            ToleranceModifier::Native(NativeName::text(cadmpeg_ir::codec_id!("qif"), text))
        }),
    }
}

fn map_zone_form(raw: &str) -> Option<ToleranceZoneForm> {
    let upper = raw.trim().to_ascii_uppercase();
    if upper.contains("SPHER") {
        Some(ToleranceZoneForm::Spherical)
    } else if upper.contains("CYLIND") || upper.contains("CIRCUL") || upper.contains("DIAMET") {
        Some(ToleranceZoneForm::CylindricalOrCircular)
    } else {
        None
    }
}

fn child_node<'a, 'input>(node: Node<'a, 'input>, local: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|c| c.is_element() && c.tag_name().name() == local)
}

fn child_text_or_enum(node: Node<'_, '_>, container: &str, enum_tag: &str) -> Option<String> {
    let found = child_node(node, container)?;
    child_node(found, enum_tag)
        .and_then(xml::trimmed_text)
        .or_else(|| xml::trimmed_text(found))
}

fn child_finite(node: Node<'_, '_>, names: &[&str]) -> Option<f64> {
    for name in names {
        if let Some(val) = child_node(node, name)
            .and_then(xml::trimmed_text)
            .and_then(|s| xml::parse_finite_f64(&s))
        {
            return Some(val);
        }
    }
    None
}

fn parse_zone_shape_child(node: Node<'_, '_>) -> Option<String> {
    child_node(node, "ZoneShape").and_then(|z| {
        z.children()
            .find(Node::is_element)
            .map(|e| xml::trimmed_text(e).unwrap_or_else(|| e.tag_name().name().to_owned()))
            .or_else(|| xml::trimmed_text(z))
    })
}

fn parse_projected_zone(node: Node<'_, '_>) -> (bool, Option<f64>) {
    if let Some(pz) =
        child_node(node, "ProjectedToleranceZone").or_else(|| child_node(node, "ProjectedZone"))
    {
        let length = child_finite(pz, &["Length", "Height", "Value", "ProjectedLength"])
            .or_else(|| xml::trimmed_text(pz).and_then(|s| xml::parse_finite_f64(&s)))
            .or_else(|| {
                pz.attribute("length")
                    .or_else(|| pz.attribute("projectedLength"))
                    .and_then(xml::parse_finite_f64)
            })
            .filter(|&v| v > 0.0);
        return (true, length);
    }
    if let Some(attr) = node
        .attribute("projectedLength")
        .and_then(xml::parse_finite_f64)
        .filter(|&v| v > 0.0)
    {
        return (true, Some(attr));
    }
    (false, None)
}

fn parse_composite_of_id(node: Node<'_, '_>) -> Option<u64> {
    child_node(node, "CompositeOf")
        .or_else(|| child_node(node, "CompositeParentId"))
        .or_else(|| child_node(node, "UpperSegmentId"))
        .and_then(xml::parse_id_ref_child)
}

fn wire_composite_links(
    pending: &[(PmiId, u64)],
    by_key: &BTreeMap<u64, (PmiId, GeometricToleranceKind)>,
    by_def: &BTreeMap<u64, (PmiId, GeometricToleranceKind)>,
    by_nom: &BTreeMap<u64, (PmiId, GeometricToleranceKind)>,
    ir: &mut CadIr,
) {
    if pending.is_empty() {
        return;
    }
    let mut index_by_id: BTreeMap<PmiId, usize> = BTreeMap::new();
    let mut parent_map: BTreeMap<PmiId, PmiId> = BTreeMap::new();
    for (idx, ann) in ir.model.pmi.iter().enumerate() {
        index_by_id.insert(ann.id.clone(), idx);
        if let PmiDefinition::GeometricTolerance {
            composite_of: Some(parent),
            ..
        } = &ann.definition
        {
            parent_map.insert(ann.id.clone(), parent.clone());
        }
    }
    for (child_id, parent_ref) in pending {
        let Some((parent_id, parent_kind)) = by_key
            .get(parent_ref)
            .or_else(|| by_def.get(parent_ref))
            .or_else(|| by_nom.get(parent_ref))
        else {
            continue;
        };
        if child_id == parent_id || creates_composite_cycle(&parent_map, child_id, parent_id) {
            continue;
        }
        let Some(&idx) = index_by_id.get(child_id) else {
            continue;
        };
        if let Some(PmiDefinition::GeometricTolerance {
            tolerance,
            composite_of,
            ..
        }) = ir.model.pmi.get_mut(idx).map(|a| &mut a.definition)
        {
            if tolerance == parent_kind && composite_of.is_none() {
                *composite_of = Some(parent_id.clone());
                parent_map.insert(child_id.clone(), parent_id.clone());
            }
        }
    }
}

fn creates_composite_cycle(
    parent_map: &BTreeMap<PmiId, PmiId>,
    child_id: &PmiId,
    candidate_parent: &PmiId,
) -> bool {
    let mut cursor = Some(candidate_parent);
    let mut visited = BTreeSet::new();
    while let Some(node) = cursor {
        if node == child_id {
            return true;
        }
        if !visited.insert(node.clone()) {
            return true;
        }
        cursor = parent_map.get(node);
    }
    false
}
