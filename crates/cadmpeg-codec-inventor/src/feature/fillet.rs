// SPDX-License-Identifier: Apache-2.0
//! Constant-radius fillet operands and refusal causes.

pub(super) mod variable;

use super::{
    PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily,
};
use crate::pmdc::PmDcReference;
use cadmpeg_ir::scalar::{Length, PositiveLength};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NativeReason {
    VariableSets,
    VariableSet,
    VariableControl,
    VariableControls,
    VariableEmptyEdge,
    StationCount,
    StationPoint,
    StationRadius,
    StationEdge,
    ChainOrder,
    Slots,
    Law,
    Slot(usize),
    Sets,
    Set,
    Selection,
    Continuity,
    Option,
    Edges,
    EmptyItems,
    Radius,
    Result,
}

impl NativeReason {
    pub(crate) fn note(self) -> cadmpeg_ir::report::loss::LossNote {
        let reason = match self {
            Self::VariableSets => {
                "slot 1 variable-radius set collection is unresolved or empty".into()
            }
            Self::VariableSet => "variable-radius set record is unresolved".into(),
            Self::VariableControl => "variable-radius set control is unresolved or true".into(),
            Self::VariableControls => {
                "variable-radius explicit-selection controls are unresolved".into()
            }
            Self::VariableEmptyEdge => "variable-radius set edge item selects no edge".into(),
            Self::StationRadius => {
                "variable-radius station radius is unresolved, negative, or zero at every station"
                    .into()
            }
            Self::StationEdge => {
                "variable-radius station names an edge item outside its set".into()
            }
            Self::StationCount => {
                "variable-radius station list count is invalid or has fewer than two stations"
                    .into()
            }
            Self::StationPoint => "variable-radius station point is unresolved".into(),
            Self::ChainOrder => {
                "variable-radius set has several edges without proven chain order".into()
            }
            Self::Slots => "property vector lacks the constant-radius operands".into(),
            Self::Law => "slot 11 has an unresolved fillet law".into(),
            Self::Slot(slot) => format!("slot {slot} has an auxiliary construction operand"),
            Self::Sets => "slot 0 edge-set collection is unresolved or empty".into(),
            Self::Set => "edge-set constant-radius record is unresolved".into(),
            Self::Selection => "edge-set selection descriptor is unresolved".into(),
            Self::Continuity => "edge-set continuity control is unresolved".into(),
            Self::Option => "edge-set fifth reference has an unresolved control".into(),
            Self::Edges => "edge-set collection or edge-item reference is unresolved".into(),
            Self::EmptyItems => "edge-item index-reference list is empty".into(),
            Self::Radius => "edge-set radius length is unresolved or nonpositive".into(),
            Self::Result => "result-body collection is unresolved".into(),
        };
        crate::loss::InventorLossCode::FeatureFilletOperandsNative
            .note(format!("Retained Inventor fillet natively: {reason}."))
    }
}

pub(crate) fn native_loss(
    reason: NativeReason,
    corner: bool,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (corner || reason != NativeReason::EmptyItems).then(|| reason.note())
}

/// The property-vector length of a segment-major-10 fillet.
const FORMLESS_SLOTS: usize = 10;

pub(crate) struct Operand<'a> {
    pub(crate) set: &'a PmDcFeatureProperty,
    pub(crate) collection: &'a PmDcFeatureProperty,
    pub(crate) direct: bool,
    pub(crate) radius: PositiveLength,
}

pub(crate) fn operands<'a>(
    source: &PmDcFeature,
    corner: bool,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(PmDcReference) -> Option<Length>,
) -> Result<Vec<Operand<'a>>, NativeReason> {
    let slots = source.properties.references();
    let major = source.save_version_major();
    // Segment major version 10 stores ten slots and no fillet-form property:
    // its fillets are constant-radius. Segment major version 13 stores no
    // slot-15 result collection.
    let formless = major == super::FILLET_EDGE_SET_NO_CONTINUITY_MAJOR;
    let minimum = if formless {
        FORMLESS_SLOTS
    } else if crate::pmdc::class_offsets::stores_class_offsets(major) {
        15
    } else {
        16
    };
    if slots.len() < minimum || (formless && slots.len() != FORMLESS_SLOTS) {
        return Err(NativeReason::Slots);
    }
    if !formless
        && !matches!(
            property(slots[11]).map(|p| &p.kind),
            Some(PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Fillet,
                type_value: 2,
                value: 0,
            })
        )
    {
        return Err(NativeReason::Law);
    }
    let null_slots: &[usize] = if formless { &[1, 9] } else { &[1, 10] };
    for &slot in null_slots {
        if slots[slot].index() != 0 {
            return Err(NativeReason::Slot(slot));
        }
    }
    let Some(PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FilletEdgeSets,
        items,
    }) = property(slots[0]).map(|p| &p.kind)
    else {
        return Err(NativeReason::Sets);
    };
    if items.references().is_empty() {
        return Err(NativeReason::Sets);
    }
    let mut operands = Vec::new();
    for reference in items.references() {
        let set = property(*reference).ok_or(NativeReason::Set)?;
        let PmDcFeaturePropertyKind::FilletEdgeSet {
            edges,
            radius,
            selection,
            continuity,
            option,
        } = &set.kind
        else {
            return Err(NativeReason::Set);
        };
        let direct = match property(*selection).map(|p| &p.kind) {
            Some(PmDcFeaturePropertyKind::WideEnumeration {
                type_value: 4,
                value: 0,
            }) => true,
            Some(PmDcFeaturePropertyKind::WideEnumeration {
                type_value: 0x0002_0004,
                value: 0,
            }) => false,
            _ => return Err(NativeReason::Selection),
        };
        let continuity_admitted = ((corner || formless) && continuity.index() == 0)
            || matches!(
                property(*continuity).map(|p| &p.kind),
                Some(PmDcFeaturePropertyKind::Boolean { value: false, .. })
            );
        if !continuity_admitted {
            return Err(NativeReason::Continuity);
        }
        if let Some(option) = option.filter(|reference| reference.index() != 0) {
            if !matches!(
                property(option).map(|p| &p.kind),
                Some(PmDcFeaturePropertyKind::Boolean { value: false, .. })
            ) {
                return Err(NativeReason::Option);
            }
        }
        let collection = property(*edges).ok_or(NativeReason::Edges)?;
        let counts =
            super::edge_selection::count_items(collection, &property).ok_or(NativeReason::Edges)?;
        let radius = length(*radius)
            .and_then(|value| PositiveLength::new(value.get()))
            .ok_or(NativeReason::Radius)?;
        // An edge item that stores an empty index-reference list selects no
        // edge. An edge set whose items all store empty lists selects no edge
        // and adds no blend.
        if counts.listed == 0 {
            continue;
        }
        operands.push(Operand {
            set,
            collection,
            direct,
            radius,
        });
    }
    if operands.is_empty() {
        return Err(NativeReason::EmptyItems);
    }
    Ok(operands)
}

/// Number of edge sets of a fillet whose items all store empty index-reference lists.
pub(crate) fn empty_sets<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> usize {
    let Some(PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FilletEdgeSets,
        items,
    }) = source
        .properties
        .references()
        .first()
        .and_then(|slot| property(*slot))
        .map(|p| &p.kind)
    else {
        return 0;
    };
    items
        .references()
        .iter()
        .filter(|reference| {
            let Some(PmDcFeaturePropertyKind::FilletEdgeSet { edges, .. }) =
                property(**reference).map(|p| &p.kind)
            else {
                return false;
            };
            property(*edges).is_some_and(|collection| {
                super::edge_selection::all_items_empty(collection, &property)
            })
        })
        .count()
}

/// For each edge set of a fillet that lists at least one item, in operand
/// order, whether the set also stores items with empty index-reference lists.
pub(crate) fn listed_set_forms<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Vec<bool> {
    let Some(PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FilletEdgeSets,
        items,
    }) = source
        .properties
        .references()
        .first()
        .and_then(|slot| property(*slot))
        .map(|p| &p.kind)
    else {
        return Vec::new();
    };
    items
        .references()
        .iter()
        .filter_map(|reference| {
            let PmDcFeaturePropertyKind::FilletEdgeSet { edges, .. } =
                property(*reference).map(|p| &p.kind)?
            else {
                return None;
            };
            let counts = super::edge_selection::count_items(property(*edges)?, &property)?;
            (counts.listed > 0).then_some(counts.empty > 0)
        })
        .collect()
}

pub(crate) fn explicit_selection_controls<'a>(
    source: &PmDcFeature,
    corner: bool,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    let value = |slot: usize| {
        let reference = *source.properties.references().get(slot)?;
        if !reference.qualified() {
            return None;
        }
        let PmDcFeaturePropertyKind::Boolean { value, .. } = &property(reference)?.kind else {
            return None;
        };
        Some(*value)
    };
    let [Some(slot_2), Some(slot_3), Some(slot_4), Some(slot_5), Some(slot_8)] =
        [value(2), value(3), value(4), value(5), value(8)]
    else {
        return false;
    };
    let values = [slot_2, slot_3, slot_4, slot_5, slot_8];
    if corner {
        [[false, true, true, false, false]].contains(&values)
    } else {
        [
            [true, true, true, false, false],
            [true, true, true, true, false],
        ]
        .contains(&values)
    }
}

#[cfg(test)]
pub(crate) mod tests;
