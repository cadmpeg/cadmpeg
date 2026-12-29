// SPDX-License-Identifier: Apache-2.0
//! Support attachment and frame recovery.

use crate::native::{MapModeIndex, MAP_MODE_NAMES};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::enumeration::Enumeration;
use crate::native::{stored_property, AttachmentRecord, LinkTarget, ObjectRecord, PropertyRecord};
use crate::product::{readable_property, stored_frame};

pub(crate) const SUPPORT_NAMES: [&str; 2] = ["AttachmentSupport", "Support"];

pub(crate) struct ChosenSupport<'a> {
    pub(crate) property: &'a PropertyRecord,
    pub(crate) replaced: Option<&'a PropertyRecord>,
}

/// The attachment support restored from `AttachmentSupport` and legacy
/// `Support`, matching `PropertyContainer::Restore` and
/// `AttachExtension::extensionHandleChangedPropertyName`:
/// properties apply in file order (`PropertyRecord.order`); a dynamic `Support`
/// is a user property and is ignored; a legacy `Support` of type
/// `PropertyLinkSub` or `PropertyLinkSubList` overwrites `AttachmentSupport`
/// only when it is non-empty.
pub(crate) fn support_property<'a>(
    get: impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> Option<ChosenSupport<'a>> {
    let [current, former] = SUPPORT_NAMES;
    let current = get(current);
    let former = get(former).filter(|property| {
        property.dynamic().is_none()
            && matches!(
                property.type_name.as_str(),
                "App::PropertyLinkSub" | "App::PropertyLinkSubList"
            )
    });
    match (current, former) {
        (Some(current), Some(former)) => {
            let former_non_empty = former
                .links()
                .iter()
                .any(|link| link.as_ref().is_some_and(|link| link.object().is_some()));
            let former_wins = former_non_empty && former.order > current.order;
            let (chosen, other) = if former_wins {
                (former, current)
            } else {
                (current, former)
            };
            let differs = (former_wins || former_non_empty) && current.links() != former.links();
            Some(ChosenSupport {
                property: chosen,
                replaced: differs.then_some(other),
            })
        }
        (Some(property), None) | (None, Some(property)) => Some(ChosenSupport {
            property,
            replaced: None,
        }),
        (None, None) => None,
    }
}

pub(crate) fn transfer(
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<AttachmentRecord>, CodecError> {
    let by_owner = crate::native::properties_by_owner(properties);
    let mut records = Vec::new();
    for object in objects {
        let Some(owned) = by_owner.get(object.id().as_str()) else {
            continue;
        };
        let mode = stored_property(owned, "MapMode");
        // A sketch of an early version states no mode. A shape binder names its
        // own operand `Support`, so an object without a mode is taken only there.
        let attached = mode.is_some()
            || crate::type_names::is_sketch(&object.type_name)
            || stored_property(owned, SUPPORT_NAMES[0]).is_some();
        let chosen = support_property(|name| stored_property(owned, name)).filter(|_| attached);
        if let Some(chosen) = &chosen {
            if let Some(replaced) = chosen.replaced {
                losses.push(
                    crate::loss::FreecadLossCode::PersistencePropertyRepeated.note(format!(
                        "object {} carries both {} and {}; took {} (later non-empty in file order) and dropped {}",
                        object.id(),
                        SUPPORT_NAMES[0],
                        SUPPORT_NAMES[1],
                        chosen.property.name,
                        replaced.name
                    )),
                );
            }
        }
        let support = chosen.map(|chosen| chosen.property);
        let placement = stored_property(owned, "Placement")
            .and_then(crate::placement::placement_matrix_unreported);
        let supports = readable_property(losses, support, support_links)?;
        let map_mode = readable_property(losses, mode, map_mode_value)?;
        let offset = stored_frame(losses, owned, "AttachmentOffset")?;
        if supports.is_none() && map_mode.is_none() && placement.is_none() && offset.is_none() {
            continue;
        }
        let record = AttachmentRecord::try_new(
            crate::native::native_id("attachment", object.name()),
            object.id().to_owned(),
            supports.unwrap_or_default(),
            map_mode,
            placement,
            offset,
        )
        .map_err(CodecError::Malformed)?;
        records.push(record);
    }
    Ok(records)
}

fn support_links(property: &PropertyRecord) -> Result<Vec<Option<LinkTarget>>, CodecError> {
    let [_, former] = SUPPORT_NAMES;
    match property.type_name.as_str() {
        "App::PropertyLinkSubList" => {}
        "App::PropertyLinkSub" if property.name == former => {}
        _ => {
            return Err(CodecError::malformed(format_args!(
                "attachment property {} has runtime type {}, expected App::PropertyLinkSubList",
                property.id, property.type_name
            )))
        }
    }
    Ok(property.links().to_vec())
}

/// The mode of an attachment that states no `MapMode`. An early version names
/// the one flat face of a sketch in an `App::PropertyLinkSub`.
pub(crate) fn implied_map_mode(support: &PropertyRecord) -> Option<&'static str> {
    let mut links = support.links().iter().flatten();
    (support.type_name == "App::PropertyLinkSub" && links.any(|link| link.object().is_some()))
        .then_some("FlatFace")
}

pub(crate) fn map_mode_name(property: &PropertyRecord) -> Option<&'static str> {
    let mode = map_mode_value(property).ok()?;
    MAP_MODE_NAMES.get(usize::from(mode.0)).copied()
}

pub(crate) fn map_mode_value(property: &PropertyRecord) -> Result<MapModeIndex, CodecError> {
    Enumeration::of(property)
        .and_then(|selected| selected.position(MAP_MODE_NAMES))
        .and_then(|index| MapModeIndex::try_new(index).ok())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "{} of type {} selects no map mode",
                property.name, property.type_name
            ))
        })
}

#[cfg(test)]
mod tests;
