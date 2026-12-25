// SPDX-License-Identifier: Apache-2.0
//! Attached-plate dimensions and retained construction controls.

use cadmpeg_ir::scalar::{Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::units::UnitVector3;

use super::refusal::{require, PlateRefusal, Refuse};
use super::{style::Style, Attachment, SheetMetalProperty};
use crate::feature::edge_selection::{collection_items, historical};
use crate::feature::operation::operands::{BendControls, BendRelief, PlateSide};
use crate::feature::{
    PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily,
};
use crate::pmdc::PmDcReference;

const EPS_PLATE_DIRECTION: f64 = 1.0e-10;
const EPS_ATTACHMENT_DIRECTION: f64 = 1.0e-10;
/// Smallest V component of an oblique second attachment direction; a smaller
/// component leaves the plate plane parallel to the attached face.
const EPS_OBLIQUE_SECOND_DIRECTION: f64 = 1.0e-6;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlateOperands {
    pub(crate) thickness: PositiveLength,
    pub(crate) side: PlateSide,
    pub(crate) inside_radius: PositiveLength,
    pub(crate) relief: BendRelief,
    pub(crate) transition: NonNegativeLength,
}

/// The property layout of an attached plate.
///
/// The form fixes the plate property count, the slot that holds the result,
/// and the paired bend layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlateForm {
    /// 15 properties; slot 6 holds the result surface body.
    Body,
    /// 17 properties; slot 15 holds the result object collection and slot 16
    /// the part operation.
    Collection,
}

impl PlateForm {
    /// The form with `count` plate properties.
    pub(crate) const fn of_count(count: usize) -> Option<Self> {
        match count {
            15 => Some(Self::Body),
            17 => Some(Self::Collection),
            _ => None,
        }
    }

    /// The form of an attached plate record.
    pub(crate) fn of(source: &PmDcFeature) -> Option<Self> {
        Self::of_count(source.properties.references().len())
    }

    /// The plate slot that holds the result.
    pub(crate) const fn result_slot(self) -> usize {
        match self {
            Self::Body => 6,
            Self::Collection => 15,
        }
    }

    /// The paired bend slot that holds the result.
    pub(crate) const fn bend_result_slot(self) -> usize {
        match self {
            Self::Body => 5,
            Self::Collection => 9,
        }
    }

    /// The paired bend property count.
    pub(crate) const fn bend_count(self) -> usize {
        match self {
            Self::Body => 9,
            Self::Collection => 11,
        }
    }
}

pub(crate) fn same(a: PmDcReference, b: PmDcReference) -> bool {
    a.index() == b.index()
}

pub(crate) fn sheet(property: &PmDcFeatureProperty) -> Option<&SheetMetalProperty> {
    match &property.kind {
        PmDcFeaturePropertyKind::SheetMetal { definition } => Some(definition),
        _ => None,
    }
}

pub(crate) fn boolean(property: &PmDcFeatureProperty) -> Option<bool> {
    match property.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    }
}

pub(crate) fn enumeration(property: &PmDcFeatureProperty) -> Option<(i16, u16)> {
    match sheet(property)? {
        SheetMetalProperty::Enumeration { type_value, value } => Some((*type_value, *value)),
        _ => None,
    }
}

/// Whether the record is the plate profile selection with value 0.
fn profile_selection(property: Option<&PmDcFeatureProperty>) -> bool {
    property.is_some_and(|selection| {
        selection.identity.type_id.as_str()
            == crate::pmdc::type_id_string(crate::feature::PLATE_PROFILE_SELECTION_TYPE)
            && matches!(
                selection.kind,
                PmDcFeaturePropertyKind::ProfileSelection { value: 0, .. }
            )
    })
}

fn empty_edge_collection(property: Option<&PmDcFeatureProperty>) -> bool {
    matches!(
        property.map(|p| &p.kind),
        Some(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::EdgeCollection,
            items,
        }) if items.references().is_empty()
    )
}

pub(crate) fn feature_dimensions(property: Option<&PmDcFeatureProperty>) -> bool {
    matches!(
        property.map(|p| &p.kind),
        Some(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FeatureDimensions,
            ..
        })
    )
}

/// Whether the record is the plate scalar 0.
fn plate_control(property: Option<&PmDcFeatureProperty>) -> bool {
    matches!(
        property.and_then(sheet),
        Some(SheetMetalProperty::PlateControl { value: 0 })
    )
}

/// The side of the sketch plane on which slot 2 of a plate puts the sheet.
pub(crate) fn plate_side(property: &PmDcFeatureProperty) -> Option<PlateSide> {
    match property.kind {
        PmDcFeaturePropertyKind::Boolean { value: false, .. }
        | PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PlateSide,
            type_value: 2,
            value: 0,
        } => Some(PlateSide::Forward),
        PmDcFeaturePropertyKind::Boolean { value: true, .. }
        | PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PlateSide,
            type_value: 2,
            value: 1,
        } => Some(PlateSide::Reverse),
        _ => None,
    }
}

/// Whether the record is the part-operation enumeration `(5, value)`.
pub(crate) fn part_operation(property: Option<&PmDcFeatureProperty>, value: u16) -> bool {
    matches!(
        property.map(|p| &p.kind),
        Some(PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PartOperation,
            type_value: 5,
            value: stored,
        }) if *stored == value
    )
}

/// The records that a plate with an attachment control states in one way.
pub(crate) struct Controls<'a> {
    pub(crate) attachment: &'a Attachment,
    pub(crate) relief: BendRelief,
    pub(crate) transition: NonNegativeLength,
}

/// Admits slots 0, 4, 7 to 11 and 13 of a plate with an attachment control.
/// `open` takes the control out of the slot-4 record, and `second_mode` is the
/// value of its second mode.
pub(crate) fn controls<'a>(
    slots: &[PmDcReference],
    style: &Style,
    open: impl FnOnce(&'a SheetMetalProperty) -> Option<&'a Attachment>,
    second_mode: u16,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(PmDcReference) -> Option<Length>,
) -> Result<Controls<'a>, PlateRefusal> {
    require(
        profile_selection(property(slots[0])),
        PlateRefusal::ProfileSelection,
    )?;
    require(
        empty_edge_collection(property(slots[7])),
        PlateRefusal::EdgeCollection,
    )?;
    require(
        property(slots[9]).is_some_and(|p| corner(p, property, length)),
        PlateRefusal::CornerControl,
    )?;
    require(
        feature_dimensions(property(slots[8])),
        PlateRefusal::FeatureDimensions,
    )?;
    require(
        plate_control(property(slots[13])),
        PlateRefusal::PlateControl,
    )?;
    let attachment = property(slots[4])
        .and_then(sheet)
        .and_then(open)
        .refuse(PlateRefusal::AttachmentControl)?;
    require(
        [
            attachment.control,
            attachment.first_option,
            attachment.second_option,
        ]
        .iter()
        .all(|&reference| property(reference).and_then(boolean) == Some(false)),
        PlateRefusal::AttachmentBoolean,
    )?;
    require(
        property(attachment.first_mode).and_then(enumeration) == Some((9, 1))
            && property(attachment.second_mode).and_then(enumeration) == Some((9, second_mode)),
        PlateRefusal::AttachmentMode,
    )?;
    require(
        attachment.states.as_ref() == [1, 1, 1],
        PlateRefusal::AttachmentStates,
    )?;
    if let Some(extension) = attachment.extension {
        require(
            extension_repeats(property(extension), slots[4], attachment),
            PlateRefusal::AttachmentExtension,
        )?;
    }
    let lengths = [attachment.relief_width, attachment.minimum_remnant];
    Ok(Controls {
        attachment,
        relief: relief(property(slots[10]), style, lengths, property, length)?,
        transition: transition(property(slots[11]), style, property, length)?,
    })
}

pub(crate) fn plate<'a>(
    source: &PmDcFeature,
    style: Option<&Style>,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(PmDcReference) -> Option<Length>,
    direction: impl Fn(PmDcReference) -> Option<UnitVector3>,
    normal: UnitVector3,
    u_axis: UnitVector3,
) -> Result<PlateOperands, PlateRefusal> {
    let style = style.refuse(PlateRefusal::Style)?;
    let slots = source.properties.references();
    let form = PlateForm::of(source).refuse(PlateRefusal::PropertyCount)?;
    require(
        style.save_version_major == source.save_version_major,
        PlateRefusal::StyleVersion,
    )?;
    let reserved: &[usize] = match form {
        PlateForm::Body => &[5, 14],
        PlateForm::Collection => &[5, 6, 14],
    };
    require(
        reserved.iter().all(|&slot| slots[slot].index() == 0),
        PlateRefusal::ReservedSlot,
    )?;
    match form {
        PlateForm::Body => require(
            matches!(
                property(slots[6]).map(|p| &p.kind),
                Some(PmDcFeaturePropertyKind::SurfaceBody { .. })
            ),
            PlateRefusal::ResultBody,
        )?,
        PlateForm::Collection => require(
            part_operation(property(slots[16]), 3),
            PlateRefusal::PartOperation,
        )?,
    }
    let Controls {
        attachment,
        relief,
        transition,
    } = controls(
        slots,
        style,
        |record| match record {
            SheetMetalProperty::Attachment(attachment) => Some(attachment),
            _ => None,
        },
        1,
        &property,
        &length,
    )?;
    let plate_direction = direction(slots[1]).refuse(PlateRefusal::Direction)?;
    let first_direction = direction(attachment.directions[0]).refuse(PlateRefusal::Direction)?;
    let second_direction = direction(attachment.directions[1]).refuse(PlateRefusal::Direction)?;
    let v_axis = UnitVector3::normalized(normal.as_raw().cross(*u_axis.as_raw()))
        .refuse(PlateRefusal::SecondDirection)?;
    require(
        plate_direction.as_raw().dot(*first_direction.as_raw()) <= -1.0 + EPS_PLATE_DIRECTION,
        PlateRefusal::PlateDirection,
    )?;
    let along_u = first_direction.as_raw().dot(*u_axis.as_raw());
    let along_v_axis = first_direction.as_raw().dot(*v_axis.as_raw());
    let first_along_u = along_u.abs() >= 1.0 - EPS_ATTACHMENT_DIRECTION;
    let first_along_v = along_v_axis.abs() >= 1.0 - EPS_ATTACHMENT_DIRECTION;
    require(first_along_u || first_along_v, PlateRefusal::FirstDirection)?;
    // The second direction is perpendicular to the first direction. When the
    // first direction follows U, the second direction has a positive component
    // along V (or is antiparallel to V when the first direction reverses U).
    // When the first direction follows V, the second direction has a positive
    // component along `normal x first_direction` (in the sketch plane, orthogonal
    // to the bend line).
    let along_v = second_direction.as_raw().dot(*v_axis.as_raw());
    let first_reversed = along_u < 0.0;
    let along_in_plane = second_direction
        .as_raw()
        .dot(normal.as_raw().cross(*first_direction.as_raw()));
    require(
        second_direction
            .as_raw()
            .dot(*first_direction.as_raw())
            .abs()
            <= EPS_ATTACHMENT_DIRECTION
            && if first_along_u {
                along_v >= EPS_OBLIQUE_SECOND_DIRECTION
                    || (first_reversed && along_v <= -1.0 + EPS_ATTACHMENT_DIRECTION)
            } else {
                along_in_plane >= EPS_OBLIQUE_SECOND_DIRECTION
            },
        PlateRefusal::SecondDirection,
    )?;
    require(
        same(attachment.thickness, slots[3]),
        PlateRefusal::ThicknessReference,
    )?;
    Ok(PlateOperands {
        thickness: length(attachment.thickness)
            .and_then(|v| PositiveLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
        side: property(slots[2])
            .and_then(plate_side)
            .filter(|side| *side == PlateSide::Forward)
            .refuse(PlateRefusal::Side)?,
        inside_radius: length(attachment.radius)
            .and_then(|v| PositiveLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
        relief,
        transition,
    })
}

/// Whether an attachment extension is the state-10 record that names the
/// record of `attachment` and repeats its lengths and options.
fn extension_repeats(
    extension: Option<&PmDcFeatureProperty>,
    record: PmDcReference,
    attachment: &Attachment,
) -> bool {
    let Some(SheetMetalProperty::AttachmentState {
        state: 10,
        thickness,
        radius,
        attachment: named,
        relief_width,
        minimum_remnant,
        options,
    }) = extension.and_then(sheet)
    else {
        return false;
    };
    [
        (*named, record),
        (*thickness, attachment.thickness),
        (*radius, attachment.radius),
        (*relief_width, attachment.relief_width),
        (*minimum_remnant, attachment.minimum_remnant),
        (options[0], attachment.first_option),
        (options[1], attachment.second_option),
    ]
    .iter()
    .all(|&(stated, own)| same(stated, own))
}

/// The bend relief of a plate: a relief record whose width and minimum
/// remnant repeat the attachment references `[width, minimum_remnant]`, or whose
/// seam gap takes the place of the width there, and
/// whose form has the enumeration type of the document-style bend-relief form.
/// A different value is admitted; `relief_form_losses` charges the assumption.
fn relief<'a>(
    source: Option<&PmDcFeatureProperty>,
    style: &Style,
    attachment: [PmDcReference; 2],
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(PmDcReference) -> Option<Length>,
) -> Result<BendRelief, PlateRefusal> {
    let Some(SheetMetalProperty::Relief {
        control,
        width,
        depth,
        form,
        minimum_remnant,
        seam_gap,
    }) = source.and_then(sheet)
    else {
        return Err(PlateRefusal::Relief);
    };
    let style_relief = property(style.bend_relief_form).and_then(enumeration);
    require(
        property(*control).and_then(boolean).is_some()
            && (same(*width, attachment[0]) || same(*seam_gap, attachment[0]))
            && same(*minimum_remnant, attachment[1])
            && property(*form).and_then(enumeration).is_some()
            && property(*form)
                .and_then(enumeration)
                .zip(style_relief)
                .is_some_and(|(local, style)| local.0 == style.0),
        PlateRefusal::Relief,
    )?;
    Ok(BendRelief {
        width: length(*width)
            .and_then(|v| PositiveLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
        depth: length(*depth)
            .and_then(|v| PositiveLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
        minimum_remnant: length(*minimum_remnant)
            .and_then(|v| NonNegativeLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
        seam_gap: length(*seam_gap)
            .and_then(|v| NonNegativeLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
    })
}

/// The transition of a plate: a transition record with a true control and
/// the document-style transition form.
fn transition<'a>(
    source: Option<&PmDcFeatureProperty>,
    style: &Style,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(PmDcReference) -> Option<Length>,
) -> Result<NonNegativeLength, PlateRefusal> {
    let Some(SheetMetalProperty::Transition {
        form,
        control,
        radius,
    }) = source.and_then(sheet)
    else {
        return Err(PlateRefusal::Transition);
    };
    let style_transition = property(style.transition_form).and_then(enumeration);
    require(
        property(*control).and_then(boolean).is_some()
            && property(*form).and_then(enumeration).is_some()
            && property(*form).and_then(enumeration) == style_transition,
        PlateRefusal::Transition,
    )?;
    length(*radius)
        .and_then(|v| NonNegativeLength::try_from(v).ok())
        .refuse(PlateRefusal::Length)
}

fn corner<'a>(
    source: &PmDcFeatureProperty,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(PmDcReference) -> Option<Length>,
) -> bool {
    let Some(SheetMetalProperty::Corner {
        control,
        gap,
        size,
        relief_form,
        corner_form,
        secondary_form,
        jacobi_radius,
        value: 0,
        option,
    }) = sheet(source)
    else {
        return false;
    };
    // The corner child feature owns these values; the plate only requires the
    // shared control to be well formed.
    [*control, *option]
        .iter()
        .all(|reference| property(*reference).and_then(boolean).is_some())
        && [*relief_form, *corner_form, *secondary_form]
            .iter()
            .all(|reference| property(*reference).and_then(enumeration).is_some())
        && [*gap, *size, *jacobi_radius]
            .iter()
            .all(|reference| length(*reference).is_some_and(|value| value.get() >= 0.0))
}

/// The attachment control that `plate` and `bend` share, where the plate
/// stores no attachment selection and the bend joins its wall to the sheet:
/// plate slots 5 and 9 to 14, and slot 6 of the 17-property form, are null, and
/// the bend repeats the edge collection, thickness, attachment control, and
/// result of the plate and the radius of that control.
pub(crate) fn unattached_bend<'a>(
    plate: &PmDcFeature,
    bend: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<&'a PmDcFeatureProperty> {
    let form = PlateForm::of(plate)?;
    let p = plate.properties.references();
    let b = bend.properties.references();
    let shared = [
        (7, 0),
        (3, 2),
        (4, 3),
        (form.result_slot(), form.bend_result_slot()),
    ];
    if b.len() != form.bend_count()
        || plate.identity.segment_token != bend.identity.segment_token
        || p[JOINED_EDGE_SLOT].index() != 0
        || (form == PlateForm::Collection && p[6].index() != 0)
        || p[9..=14].iter().any(|slot| slot.index() != 0)
        || !shared
            .iter()
            .all(|&(left, right)| p[left].index() != 0 && same(p[left], b[right]))
        || !matches!(
            &property(b[0])?.kind,
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::EdgeCollection,
                items,
            } if items.references().is_empty()
        )
    {
        return None;
    }
    let attachment = property(b[3])?;
    match sheet(attachment)? {
        SheetMetalProperty::Attachment(Attachment { radius, .. }) if same(*radius, b[1]) => {
            Some(attachment)
        }
        _ => None,
    }
}

/// The relief and transition records of a bend whose plate has none. Their
/// width and minimum remnant repeat the attachment control of the bend.
pub(crate) fn bend_controls<'a>(
    bend: &PmDcFeature,
    style: Option<&Style>,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: impl Fn(PmDcReference) -> Option<Length>,
) -> Option<BendControls> {
    let slots = bend.properties.references();
    let style = style.filter(|style| style.save_version_major == bend.save_version_major())?;
    let SheetMetalProperty::Attachment(Attachment {
        relief_width,
        minimum_remnant,
        ..
    }) = sheet(property(*slots.get(3)?)?)?
    else {
        return None;
    };
    Some(BendControls {
        relief: relief(
            property(*slots.get(4)?),
            style,
            [*relief_width, *minimum_remnant],
            &property,
            &length,
        )
        .ok()?,
        transition: transition(property(*slots.get(7)?), style, &property, &length).ok()?,
    })
}

/// The save-version major whose 11-property bend stores scalar 0 without a
/// state in slot 8.
const COLLECTION_BEND_UNSTATED_CONTROL_VERSION: u8 = 20;

pub(crate) fn bend<'a>(
    plate: &PmDcFeature,
    bend: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    let p = plate.properties.references();
    let b = bend.properties.references();
    let Some(form) = PlateForm::of(plate) else {
        return false;
    };
    let Some(SheetMetalProperty::Attachment(Attachment { radius, .. })) =
        property(p[4]).and_then(sheet)
    else {
        return false;
    };
    match form {
        PlateForm::Collection => collection_bend(plate, bend, *radius, p[3], &property),
        PlateForm::Body => {
            b.len() == form.bend_count()
                && plate.identity.segment_token == bend.identity.segment_token
                && [(7, 0), (3, 2), (4, 3), (10, 4), (6, 5), (11, 7)]
                    .iter()
                    .all(|&(left, right)| same(p[left], b[right]))
                && same(*radius, b[1])
                && feature_dimensions(property(b[6]))
                && matches!(
                    property(b[8]).and_then(sheet),
                    Some(SheetMetalProperty::BendControl {
                        value: 0,
                        state: None
                    })
                )
        }
    }
}

/// Whether the 11-property bend repeats the operands of a 17-property plate
/// and names `radius` in slot 1 and `thickness` in slot 2.
pub(crate) fn collection_bend<'a>(
    plate: &PmDcFeature,
    bend: &PmDcFeature,
    radius: PmDcReference,
    thickness: PmDcReference,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> bool {
    let p = plate.properties.references();
    let b = bend.properties.references();
    b.len() == PlateForm::Collection.bend_count()
        && plate.identity.segment_token == bend.identity.segment_token
        && [(7, 0), (4, 3), (10, 4), (11, 7), (15, 9)]
            .iter()
            .all(|&(left, right)| same(p[left], b[right]))
        && same(b[1], radius)
        && same(b[2], thickness)
        && b[5].index() == 0
        && feature_dimensions(property(b[6]))
        && match property(b[8]).and_then(sheet) {
            Some(SheetMetalProperty::BendControl {
                value: 6,
                state: Some(1),
            }) => true,
            Some(SheetMetalProperty::BendControl {
                value: 0,
                state: None,
            }) => bend.save_version_major == COLLECTION_BEND_UNSTATED_CONTROL_VERSION,
            _ => false,
        }
        && property(b[10]).and_then(boolean) == Some(true)
}

#[cfg(test)]
mod tests;

/// The slot of the 17-property plate that holds the joined-edge collection of
/// a plate-and-bend face record.
pub(crate) const JOINED_EDGE_SLOT: usize = 5;
/// The slot of the attachment selection list.
pub(crate) const SELECTION_LIST_SLOT: usize = 12;

/// The plate slot that holds the attachment selection: the slot-12 list, or
/// the slot-5 joined-edge collection of a 17-property plate with a null slot 12.
pub(crate) fn selection_slot(source: &PmDcFeature) -> usize {
    let slots = source.properties.references();
    if PlateForm::of(source) == Some(PlateForm::Collection)
        && slots
            .get(SELECTION_LIST_SLOT)
            .is_some_and(|reference| reference.index() == 0)
    {
        JOINED_EDGE_SLOT
    } else {
        SELECTION_LIST_SLOT
    }
}

/// The edge collections of an attachment selection list, in list order.
pub(crate) fn attachment_list<'a>(
    selection: &PmDcFeatureProperty,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<Vec<&'a PmDcFeatureProperty>> {
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::SheetMetalAttachmentSelections,
        items,
    } = &selection.kind
    else {
        return None;
    };
    items
        .references()
        .iter()
        .map(|wrapper| match sheet(property(*wrapper)?)? {
            SheetMetalProperty::EdgeSelection { edges } => {
                property(*edges).filter(|edges| collection_items(&edges.kind).is_some())
            }
            _ => None,
        })
        .collect()
}

/// The edge-selector source indexes that the attachment selection of a plate
/// lists, in item order, when every item of its edge collections has source
/// indexes and none repeats. An empty collection selects no edge.
pub(crate) fn selection_sources<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<Vec<u32>> {
    let slot = selection_slot(source);
    let root = property(*source.properties.references().get(slot)?)?;
    let collections = if slot == JOINED_EDGE_SLOT {
        vec![root]
    } else {
        attachment_list(root, &property)?
    };
    let mut sources = Vec::new();
    for collection in collections {
        if collection_items(&collection.kind)?.is_empty() {
            continue;
        }
        for (_, source) in historical::selection_sources(collection, &property)? {
            if sources.contains(&source) {
                return None;
            }
            sources.push(source);
        }
    }
    (!sources.is_empty()).then_some(sources)
}
