// SPDX-License-Identifier: Apache-2.0
//! Attached-plate dimensions and retained construction controls.

use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Length, NonNegativeLength, PositiveLength};
use cadmpeg_ir::topology::parallel::directions;
use cadmpeg_ir::topology::Sense;

use super::refusal::{require, PlateRefusal, Refuse};
use super::{style::Style, Attachment, SheetMetalProperty};
use crate::feature::edge_selection::{
    collection_items,
    historical::{self, EdgeKey},
};
use crate::feature::operation::operands::{BendControls, BendRelief, PlateSide};
use crate::feature::{
    PmDcFeature, PmDcFeatureEnumFamily, PmDcFeatureProperty, PmDcFeaturePropertyKind,
    PmDcFeatureReferenceFamily,
};
use crate::pmdc::PmDcReference;

const EPS_PLATE_DIRECTION: f64 = 1.0e-10;
const EPS_ATTACHMENT_DIRECTION: f64 = 1.0e-10;
const EPS_OBLIQUE_SECOND_DIRECTION: f64 = 1.0e-6;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlateOperands {
    pub(crate) thickness: PositiveLength,
    pub(crate) side: PlateSide,
    pub(crate) inside_radius: NonNegativeLength,
    pub(crate) relief: BendRelief,
    pub(crate) transition: NonNegativeLength,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlateForm {
    /// 15 properties; slot 6 holds the result surface body.
    Body,
    /// 17 properties; slot 15 holds the result object collection and slot 16
    /// the part operation.
    Collection,
}

impl PlateForm {
    pub(crate) const fn of_count(count: usize) -> Option<Self> {
        match count {
            15 => Some(Self::Body),
            17 => Some(Self::Collection),
            _ => None,
        }
    }

    pub(crate) fn of(source: &PmDcFeature) -> Option<Self> {
        Self::of_count(source.properties.references().len())
    }

    pub(crate) const fn result_slot(self) -> usize {
        match self {
            Self::Body => 6,
            Self::Collection => 15,
        }
    }

    pub(crate) const fn bend_result_slot(self) -> usize {
        match self {
            Self::Body => 5,
            Self::Collection => 9,
        }
    }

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
            property(slots[16]).and_then(PmDcFeatureProperty::part_operation) == Some(3),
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
    let attach_sine = (2.0 * EPS_ATTACHMENT_DIRECTION).sqrt();
    require(
        directions(
            plate_direction,
            first_direction,
            (2.0 * EPS_PLATE_DIRECTION).sqrt(),
        ) == Some(Sense::Reversed),
        PlateRefusal::PlateDirection,
    )?;
    let along_u = first_direction.as_raw().dot(*u_axis.as_raw());
    let first_along_u = directions(first_direction, u_axis, attach_sine).is_some();
    let first_along_v = directions(first_direction, v_axis, attach_sine).is_some();
    require(first_along_u || first_along_v, PlateRefusal::FirstDirection)?;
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
                second_direction.as_raw().dot(*v_axis.as_raw()) >= EPS_OBLIQUE_SECOND_DIRECTION
                    || (first_reversed
                        && directions(second_direction, v_axis, attach_sine)
                            == Some(Sense::Reversed))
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
            .and_then(|v| NonNegativeLength::try_from(v).ok())
            .refuse(PlateRefusal::Length)?,
        relief,
        transition,
    })
}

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

pub(crate) struct CornerControl {
    pub(crate) gap: Length,
    pub(crate) size: Length,
    pub(crate) jacobi_radius: Length,
    pub(crate) control: bool,
    pub(crate) option: bool,
    pub(crate) relief_form: (i16, u16),
    pub(crate) secondary_form: (i16, u16),
    pub(crate) corner_form: (i16, u16),
    pub(crate) raw_value: u32,
}

pub(crate) fn corner_control<'a>(
    source: &PmDcFeatureProperty,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(PmDcReference) -> Option<Length>,
) -> Option<CornerControl> {
    let Some(SheetMetalProperty::Corner {
        control,
        gap,
        size,
        relief_form,
        corner_form,
        secondary_form,
        jacobi_radius,
        value,
        option,
    }) = sheet(source)
    else {
        return None;
    };
    Some(CornerControl {
        gap: length(*gap)?,
        size: length(*size)?,
        jacobi_radius: length(*jacobi_radius)?,
        control: boolean(property(*control)?)?,
        option: boolean(property(*option)?)?,
        relief_form: enumeration(property(*relief_form)?)?,
        secondary_form: enumeration(property(*secondary_form)?)?,
        corner_form: enumeration(property(*corner_form)?)?,
        raw_value: *value,
    })
}

fn corner<'a>(
    source: &PmDcFeatureProperty,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    length: &impl Fn(PmDcReference) -> Option<Length>,
) -> bool {
    corner_control(source, property, length).is_some_and(|c| {
        c.raw_value == 0
            && c.gap.get() >= 0.0
            && c.size.get() >= 0.0
            && c.jacobi_radius.get() >= 0.0
    })
}

pub(crate) fn corner_shares_plate<'a>(
    plate: &PmDcFeature,
    corner: &PmDcFeature,
    property: &impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    require_target_kinds: bool,
) -> bool {
    let p = plate.properties.references();
    let c = corner.properties.references();
    c.len() == 7
        && p.len() >= 16
        && plate.identity.segment_token == corner.identity.segment_token
        && [(9, 0), (12, 3), (0, 4), (15, 6)]
            .iter()
            .all(|&(left, right)| same(p[left], c[right]))
        && c[1].index() == 0
        && c[5].index() == 0
        && property(c[2]).is_some_and(|p| feature_dimensions(Some(p)))
        && (!require_target_kinds
            || (property(c[4]).is_some_and(|p| profile_selection(Some(p)))
                && matches!(
                    property(c[6]).map(|p| &p.kind),
                    Some(PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::ObjectCollection,
                        ..
                    })
                )))
}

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

pub(crate) const BEND_RELIEF_SLOT: usize = 4;
pub(crate) const BEND_TRANSITION_SLOT: usize = 7;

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
            property(*slots.get(BEND_RELIEF_SLOT)?),
            style,
            [*relief_width, *minimum_remnant],
            &property,
            &length,
        )
        .ok()?,
        transition: transition(
            property(*slots.get(BEND_TRANSITION_SLOT)?),
            style,
            &property,
            &length,
        )
        .ok()?,
    })
}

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

pub(crate) const ATTACHMENT_SLOT: usize = 4;
pub(crate) const JOINED_EDGE_SLOT: usize = 5;
pub(crate) const SELECTION_LIST_SLOT: usize = 12;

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

pub(crate) fn attachment_collections<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
    require_single_joined: bool,
) -> Result<(&'a PmDcFeatureProperty, Vec<&'a PmDcFeatureProperty>), PlateRefusal> {
    let slots = source.properties.references();
    let null = |slot: usize| slots.get(slot).is_some_and(|r| r.index() == 0);
    if null(SELECTION_LIST_SLOT) {
        return match (PlateForm::of(source), null(JOINED_EDGE_SLOT)) {
            (Some(_), true) => Err(PlateRefusal::AttachmentNotStored),
            (Some(PlateForm::Collection), false) => {
                let collection = property(
                    *slots
                        .get(JOINED_EDGE_SLOT)
                        .refuse(PlateRefusal::SelectionList)?,
                )
                .refuse(PlateRefusal::SelectionList)?;
                match &collection.kind {
                    PmDcFeaturePropertyKind::References {
                        family: PmDcFeatureReferenceFamily::EdgeCollection,
                        items,
                    } if !require_single_joined || items.references().len() == 1 => {
                        Ok((collection, vec![collection]))
                    }
                    _ => Err(PlateRefusal::SelectionList),
                }
            }
            _ => Err(PlateRefusal::SelectionList),
        };
    }
    let selection = property(
        *slots
            .get(SELECTION_LIST_SLOT)
            .refuse(PlateRefusal::SelectionList)?,
    )
    .refuse(PlateRefusal::SelectionList)?;
    let collections = attachment_list(selection, property).refuse(PlateRefusal::SelectionList)?;
    Ok((selection, collections))
}

pub(crate) fn selection_sources<'a>(
    source: &PmDcFeature,
    property: impl Fn(PmDcReference) -> Option<&'a PmDcFeatureProperty>,
) -> Option<Vec<EdgeKey>> {
    let (_, collections) = attachment_collections(source, &property, false).ok()?;
    let mut sources = Vec::new();
    for collection in collections {
        if collection_items(&collection.kind)?.is_empty() {
            continue;
        }
        for (item, source) in
            historical::sources(collection, &property, historical::EmptyItems::Reject)?
        {
            let key = EdgeKey::new(item, source)?;
            if sources.contains(&key) {
                return None;
            }
            sources.push(key);
        }
    }
    (!sources.is_empty()).then_some(sources)
}
