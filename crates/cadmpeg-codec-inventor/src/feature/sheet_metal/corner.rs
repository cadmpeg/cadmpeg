// SPDX-License-Identifier: Apache-2.0
//! Corner operands with explicit native construction controls.

use std::collections::{BTreeMap, HashSet};

use cadmpeg_core::{decode::unique_index, CodecError};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sheet_metal::{CornerRelief, CornerSeamForm};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Length, NonNegativeLength, PositiveLength};

use super::{operands, projection, SheetMetalProperty};
use crate::{
    feature::{
        length_reference,
        node::Node,
        operation::{
            operands::{EdgeRead, SeamRead},
            Operation, Operations,
        },
        resolve_property, FeatureInventory, HistoryItem, PmDcFeature, PmDcFeatureProperty,
        PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, ProjectionIndex,
    },
    loss::InventorLossCode,
    pmdc::PmDcReference,
};

#[derive(Debug, PartialEq)]
pub(crate) struct Operands {
    pub(crate) gap: Length,
    pub(crate) size: Length,
    pub(crate) jacobi_radius: Length,
    pub(crate) control: bool,
    pub(crate) option: bool,
    pub(crate) relief_form: (i16, u16),
    pub(crate) secondary_form: (i16, u16),
    pub(crate) corner_form: (i16, u16),
    pub(crate) raw_value: u32,
    pub(crate) selection_sources: Vec<u32>,
}

fn boolean(property: &PmDcFeatureProperty) -> Option<bool> {
    match property.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    }
}

fn enumeration(property: &PmDcFeatureProperty) -> Option<(i16, u16)> {
    match operands::sheet(property)? {
        SheetMetalProperty::Enumeration { type_value, value } => Some((*type_value, *value)),
        _ => None,
    }
}

pub(crate) fn read<'a>(
    source: &PmDcFeature,
    plate: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(PmDcReference) -> Option<Length>,
) -> Option<Operands> {
    let slots = source.properties.references();
    let plate_slots = plate.properties.references();
    if !matches!(slots.len(), 6 | 7)
        || plate_slots.len() < 13
        || source.identity.segment_token != plate.identity.segment_token
        || slots[5].index() != 0
        || (slots.len() == 7 && slots[1].index() != 0)
        || (slots.len() == 6
            && (!operands::same(slots[1], plate_slots[6])
                || !matches!(
                    property(slots[1])?.kind,
                    PmDcFeaturePropertyKind::SurfaceBody { .. }
                )))
        || ![(0, 9), (3, 12), (4, 0)]
            .into_iter()
            .all(|(a, b)| operands::same(slots[a], plate_slots[b]))
        || (slots.len() == 7
            && !matches!(
                property(slots[6])?.kind,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    ..
                }
            ))
        || !matches!(
            property(slots[2])?.kind,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FeatureDimensions,
                ..
            }
        )
        || !matches!(
            property(slots[4])?.kind,
            PmDcFeaturePropertyKind::ProfileSelection { .. }
        )
    {
        return None;
    }
    let SheetMetalProperty::Corner {
        control,
        gap,
        size,
        relief_form,
        corner_form,
        secondary_form,
        jacobi_radius,
        value,
        option,
    } = operands::sheet(property(slots[0])?)?
    else {
        return None;
    };
    let relief_form = enumeration(property(*relief_form)?)?;
    let secondary_form = enumeration(property(*secondary_form)?)?;
    let corner_form = enumeration(property(*corner_form)?)?;
    if !matches!(relief_form.0, 304 | 501)
        || !matches!(secondary_form.0, 304 | 501)
        || corner_form.0 != 8
    {
        return None;
    }
    Some(Operands {
        gap: length(*gap)?,
        size: length(*size)?,
        jacobi_radius: length(*jacobi_radius)?,
        control: boolean(property(*control)?)?,
        option: boolean(property(*option)?)?,
        relief_form,
        secondary_form,
        corner_form,
        raw_value: *value,
        selection_sources: operands::selection_sources(plate, property)?,
    })
}

/// Whether the unchanged reading of the corner, control, relief, and secondary
/// forms is the most likely one, not a proven one.
fn assumed_treatment(values: &Operands) -> bool {
    !(values.corner_form == (8, 3)
        && matches!(
            (values.control, values.relief_form, values.secondary_form),
            (true, (304, 103), (304, 303))
                | (true, (501, 103), (501, 303))
                | (false, (501, 100), (501, 303))
        ))
}

fn unchanged(
    values: &Operands,
    source: u32,
    inventory: &super::super::edge_selection::EdgeInventory,
) -> bool {
    !values.selection_sources.is_empty()
        && values.option
        && values.raw_value == 0
        && matches!(values.corner_form, (8, 3 | 5))
        && inventory.generated_sources_complete
        && inventory
            .generated_sources
            .as_ref()
            .is_some_and(|names| !names.contains_key(&source))
}

/// The loss of an unchanged corner that has an assumed treatment form.
fn assumed_treatment_loss(values: &Operands, node: &Node) -> Option<LossNote> {
    assumed_treatment(values).then(|| {
        InventorLossCode::FeatureCornerTreatmentAssumed.note(format!(
            "Feature {} has corner form {}:{}, corner control {}, relief form {}:{}, and secondary form {}:{}; the reading assumes that the corner leaves the body unchanged.",
            node.id,
            values.corner_form.0,
            values.corner_form.1,
            values.control,
            values.relief_form.0,
            values.relief_form.1,
            values.secondary_form.0,
            values.secondary_form.1,
        ))
    })
}

/// The loss of an unchanged corner that selects more than one attachment edge.
fn unchanged_edges_loss(values: &Operands, node: &Node) -> Option<LossNote> {
    let count = values.selection_sources.len();
    (count > 1).then(|| {
        InventorLossCode::FeatureCornerUnchangedEdgesAssumed.note(format!(
            "Feature {} selects {count} attachment edges and no generated name has its source; the reading assumes that the corner leaves the body unchanged.",
            node.id
        ))
    })
}

fn active_main(node: &Node) -> bool {
    node.active() && !node.flat_pattern
}

fn result_shared(source: &PmDcFeature, plate: &PmDcFeature) -> bool {
    let slots = source.properties.references();
    let pair = match slots {
        [_, body, _, _, _, _] => (*body, 6),
        [_, _, _, _, _, _, collection] => (*collection, 15),
        _ => return false,
    };
    plate
        .properties
        .references()
        .get(pair.1)
        .is_some_and(|plate_result| operands::same(pair.0, *plate_result))
}

/// The property count of a separate Corner Seam.
const SEAM_SLOTS: usize = 20;

/// The seam form and relief of a separate Corner Seam, or why the record has
/// no seam reading.
fn seam_read(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Result<SeamRead, &'static str> {
    let token = source.identity.segment_token.as_str();
    let slots = source.properties.references();
    if slots.len() != SEAM_SLOTS {
        return Err("its property count is not 20");
    }
    let form = |at: usize| enumeration(resolve_property(token, slots.get(at)?.index(), index)?);
    let length = |at: usize| length_reference(token, slots.get(at)?.index(), index);
    let overlap = match form(0) {
        Some((8, 0 | 3)) => false,
        Some((8, 6)) => true,
        _ => return Err("its seam enumeration has no seam reading"),
    };
    let gap = length(3)
        .and_then(|value| NonNegativeLength::try_from(value).ok())
        .map(Dimension::Literal)
        .ok_or("its gap is not a stored nonnegative length")?;
    let size = || {
        length(12)
            .and_then(|value| PositiveLength::try_from(value).ok())
            .map(Dimension::Literal)
            .ok_or("its relief size is not a stored positive length")
    };
    let relief = match form(13) {
        Some((304 | 501, 100)) => Some(CornerRelief::Round {
            diameter: Some(size()?),
        }),
        Some((304 | 501, 101)) => Some(CornerRelief::Square {
            width: Some(size()?),
        }),
        Some((304 | 501, 102)) => Some(CornerRelief::Tear),
        Some((304 | 501, 103)) => Some(CornerRelief::TrimToBend),
        Some((304 | 501, _)) => None,
        _ => return Err("its relief shape is not a relief enumeration"),
    };
    Ok(SeamRead {
        form: if overlap {
            CornerSeamForm::Overlap {
                gap: Some(gap),
                over: None,
            }
        } else {
            CornerSeamForm::Butt { gap: Some(gap) }
        },
        relief,
    })
}

/// Whether `edges` names two edges of features that precede the seam in the
/// history.
fn seam_edges(
    edges: &EdgeRead,
    seam: u64,
    ordinals: &BTreeMap<cadmpeg_ir::design::ids::FeatureId, u64>,
) -> Result<(), &'static str> {
    let EdgeRead::Generated { edges, .. } = edges else {
        return Err("its selected edges are unresolved");
    };
    if edges.len() != 2 {
        return Err("it does not select exactly two edges");
    }
    if edges.iter().any(|edge| {
        ordinals
            .get(&edge.feature)
            .is_none_or(|ordinal| *ordinal >= seam)
    }) {
        return Err("a selected edge is not from a preceding feature");
    }
    Ok(())
}

/// Project unchanged corners and retain effectful corner controls.
pub(in crate::feature) fn project(
    projected: &mut [HistoryItem<'_>],
    operations: &mut Operations,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
    losses: &mut Vec<LossNote>,
    options: &mut BTreeMap<
        cadmpeg_ir::design::ids::FeatureId,
        cadmpeg_ir::design::options::NativeOptions,
    >,
) -> Result<usize, CodecError> {
    let mut added = 0;
    let sketches: HashSet<_> = index.sketches.keys().copied().collect();
    let owners: BTreeMap<_, _> =
        unique_index(inventory.sheet_metal_flanges.iter().filter_map(|flange| {
            let token = flange.identity.segment_token.as_str();
            let members =
                projection::members(flange, &inventory.features, &inventory.labels, |ordinal| {
                    sketches.contains(&(token, ordinal))
                })?;
            Some(((token, members.corner), (flange, members)))
        }))
        .into_iter()
        .collect();
    for ((token, corner), owner) in owners {
        let Some((flange, members)) = owner else {
            continue;
        };
        let source = |record| {
            inventory.features.iter().find(|source| {
                source.identity.segment_token.as_str() == token
                    && source.identity.record_ordinal == record
            })
        };
        let Some(((source, plate), bend_record)) = source(corner)
            .zip(source(members.plate))
            .zip(source(members.bend))
        else {
            continue;
        };
        let Some(values) = read(
            source,
            plate,
            |reference| resolve_property(token, reference.index(), index),
            |reference| length_reference(token, reference.index(), index),
        ) else {
            continue;
        };
        let plate_id = crate::feature::history_feature_id(&plate.identity)?;
        let result_shared = result_shared(source, plate);
        let plate_active = projected
            .iter()
            .any(|item| item.record == members.plate && item.neutral && active_main(&item.node));
        let bend = projected
            .iter()
            .find(|item| {
                item.record == members.bend
                    && item.neutral
                    && plate_active
                    && active_main(&item.node)
            })
            .filter(|item| {
                matches!(item.operation(operations), Some(Operation::Bend(bend))
                    if bend.plate == plate_id && attachment_count(&bend.attachment) == Some(values.selection_sources.len()))
            })
            .map(|item| (item.node.id.clone(), item.node.ordinal));
        let dependencies = [
            ("corner_plate_feature", members.plate),
            ("corner_bend_feature", members.bend),
        ]
        .into_iter()
        .filter_map(|(name, record)| {
            let item = projected.iter().find(|item| item.record == record)?;
            Some((name, item.node.id.to_string(), item.node.ordinal))
        })
        .collect::<Vec<_>>();
        let Some(item) = projected
            .iter_mut()
            .find(|item| item.record == corner && !item.neutral)
        else {
            continue;
        };
        let mut facts = cadmpeg_ir::design::options::NativeOptions::new();
        for (key, value) in [
            ("corner_owning_flange", flange.id()),
            ("corner_plate", plate.id()),
            ("corner_bend", bend_record.id()),
            (
                "corner_attachment_edge_sources",
                values
                    .selection_sources
                    .iter()
                    .map(u32::to_string)
                    .collect::<Vec<_>>()
                    .join(","),
            ),
            ("corner_gap_mm", values.gap.get().to_string()),
            ("corner_size_mm", values.size.get().to_string()),
            (
                "corner_jacobi_radius_mm",
                values.jacobi_radius.get().to_string(),
            ),
            (
                "corner_relief_form",
                format!("{}:{}", values.relief_form.0, values.relief_form.1),
            ),
            (
                "corner_secondary_form",
                format!("{}:{}", values.secondary_form.0, values.secondary_form.1),
            ),
            (
                "corner_form",
                format!("{}:{}", values.corner_form.0, values.corner_form.1),
            ),
            ("corner_control", values.control.to_string()),
            ("corner_option", values.option.to_string()),
            ("corner_raw_value", values.raw_value.to_string()),
        ] {
            option(&mut facts, key, value)?;
        }
        for (key, value, ordinal) in dependencies {
            if ordinal < item.node.ordinal {
                option(&mut facts, key, value)?;
            }
        }
        for (key, slot) in [
            ("corner_control_record", 0),
            ("corner_result_body", 1),
            ("corner_feature_dimensions", 2),
            ("corner_attachment_selections", 3),
            ("corner_profile_selection", 4),
        ] {
            if let Some(property) =
                resolve_property(token, source.properties.references()[slot].index(), index)
            {
                option(&mut facts, key, property.id())?;
            }
        }
        if let Some(property) = source
            .properties
            .references()
            .get(6)
            .and_then(|reference| resolve_property(token, reference.index(), index))
        {
            option(&mut facts, "corner_result_collection", property.id())?;
        }
        if let Some(sources) = &inventory.edge_inputs.generated_sources {
            let names = sources.get(&source.header.source_index);
            option(
                &mut facts,
                "corner_generated_names_complete",
                inventory.edge_inputs.generated_sources_complete.to_string(),
            )?;
            option(
                &mut facts,
                "corner_generated_face_name_records",
                names.map_or(0, |names| names.face_revisions).to_string(),
            )?;
            option(
                &mut facts,
                "corner_generated_edge_name_records",
                names.map_or(0, |names| names.edge_revisions).to_string(),
            )?;
        }
        options.insert(item.node.id.clone(), facts);
        if let Some((bend, _)) =
            bend.filter(|(_, ordinal)| *ordinal < item.node.ordinal && active_main(&item.node))
        {
            if result_shared
                && unchanged(&values, source.header.source_index, &inventory.edge_inputs)
            {
                let operation = Operation::Corner { bend: bend.clone() };
                operations.insert(source.id(), operation);
                item.neutral = true;
                added += 1;
                losses.extend(assumed_treatment_loss(&values, &item.node));
                losses.extend(unchanged_edges_loss(&values, &item.node));
            }
        }
        if !item.neutral {
            losses.push(InventorLossCode::FeatureDesignOperationNative.note(format!(
                "Feature {} has unstated native operation parameters.",
                item.node.id
            )));
        }
    }
    let ordinals: BTreeMap<_, _> = projected
        .iter()
        .map(|item| (item.node.id.clone(), item.node.ordinal))
        .collect();
    for item in projected.iter_mut().filter(|item| !item.neutral) {
        if !matches!(&item.node.kind, crate::feature::node::NodeKind::Feature(kind)
            if kind == "SheetMetalCornerSeam")
        {
            continue;
        }
        let source = inventory
            .features
            .iter()
            .find(|source| source.id() == item.node.record);
        let property = |slot: usize| {
            let source = source?;
            let reference = source.properties.references().get(slot)?;
            resolve_property(
                source.identity.segment_token.as_str(),
                reference.index(),
                index,
            )
        };
        let form = property(0).and_then(enumeration);
        if form == Some((8, 6)) {
            losses.push(
                InventorLossCode::FeatureCornerSeamGapMeasureAssumed.note(format!(
                    "Feature {} uses maximum-gap measurement for the overlap seam reading.",
                    item.node.id
                )),
            );
        }
        let edges = property(5).map_or_else(
            || EdgeRead::Native(item.node.record.clone()),
            |property| crate::feature::edge_selection::resolve(property, index),
        );
        let seam = source
            .ok_or("its source record is absent")
            .and_then(|source| {
                seam_edges(&edges, item.node.ordinal, &ordinals)?;
                seam_read(source, index)
            });
        let mut unstated = Vec::new();
        match &seam {
            Ok(seam) => {
                if form == Some((8, 0)) {
                    losses.push(
                        InventorLossCode::FeatureCornerSeamGapMeasureAssumed.note(format!(
                            "Feature {} states a face/edge gap distance, which the reading takes as the distance between the seam end faces.",
                            item.node.id
                        )),
                    );
                }
                losses.push(InventorLossCode::FeatureCornerSeamPairingAssumed.note(format!(
                    "Feature {} selects two edges, which the reading takes as the two walls of one corner.",
                    item.node.id
                )));
                if matches!(seam.form, CornerSeamForm::Overlap { .. }) {
                    unstated.push("the overlapping wall".to_owned());
                }
                if let (None, Some((type_value, value))) =
                    (&seam.relief, property(13).and_then(enumeration))
                {
                    unstated.push(format!("the relief shape {type_value}:{value}"));
                }
            }
            Err(reason) => losses.push(InventorLossCode::FeatureCornerSeamNative.note(format!(
                "Feature {} retains its corner seam as a native sheet-metal operation: {reason}.",
                item.node.id
            ))),
        }
        operations.insert(
            item.node.record.clone(),
            Operation::CornerSeam {
                edges,
                seam: seam.ok().map(Box::new),
            },
        );
        item.neutral = true;
        added += 1;
        let unstated = if unstated.is_empty() {
            String::new()
        } else {
            format!(" It does not state {}.", unstated.join(" and "))
        };
        losses.push(
            InventorLossCode::FeatureCornerSeamControlsAssumed.note(format!(
                "Feature {} retains unresolved corner controls in its source record.{unstated}",
                item.node.id
            )),
        );
    }
    Ok(added)
}

/// Preserve a source spelling, including an empty value, on the design feature.
fn option(
    options: &mut cadmpeg_ir::design::options::NativeOptions,
    name: &str,
    value: String,
) -> Result<(), CodecError> {
    use cadmpeg_ir::design::names::CodecName;
    use cadmpeg_ir::design::options::{BlankText, NativeOption};
    let key = CodecName::new(&cadmpeg_core::codec_id!("inventor"), name)
        .ok_or_else(|| CodecError::malformed("Inventor corner option name is invalid"))?;
    let option = match cadmpeg_core::text::NonBlankString::new(value.clone()) {
        Some(value) => NativeOption::Text(Dimension::Literal(value)),
        None => NativeOption::Blank(
            BlankText::new(value)
                .ok_or_else(|| CodecError::malformed("Inventor corner option text is invalid"))?,
        ),
    };
    options.insert(key, option);
    Ok(())
}

fn attachment_count(attachment: &EdgeRead) -> Option<usize> {
    match attachment {
        EdgeRead::Generated { edges, .. } => Some(edges.len()),
        EdgeRead::Historical { edges, .. } => Some(edges.len()),
        EdgeRead::Native(_) => None,
    }
}

#[cfg(test)]
mod tests;
