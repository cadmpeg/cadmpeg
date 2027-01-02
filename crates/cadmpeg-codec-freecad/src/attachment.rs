// SPDX-License-Identifier: Apache-2.0
//! Support attachment and frame recovery.

use crate::native::{MapModeIndex, MAP_MODE_NAMES};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::enumeration::Enumeration;
use crate::native::{
    legacy_support, names_support, property, stored_property, support_property, AttachmentRecord,
    ChosenSupport, LinkTarget, ObjectRecord, PropertyRecord, SUPPORT_NAMES,
};
use crate::product::{readable_property, stored_frame};

pub(crate) const FLAT_FACE: MapModeIndex = MapModeIndex(5);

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
        let chosen = attachment_support(&object.type_name, |name| property(owned, name));
        if let Some(chosen) = &chosen {
            if let Some(replaced) = chosen.replaced {
                losses.push(
                    crate::loss::FreecadLossCode::PersistencePropertyRepeated.note(format!(
                        "object {} carries both {} and {}; took {} (later in file order) and dropped {}",
                        object.id(),
                        SUPPORT_NAMES[0],
                        SUPPORT_NAMES[1],
                        chosen.property.name,
                        replaced.name
                    )),
                );
            }
        }
        let support = chosen
            .map(|chosen| chosen.property)
            .filter(|property| property.unreadable().is_none());
        let placement = stored_property(owned, "Placement")
            .and_then(crate::placement::placement_matrix_unreported);
        let supports = readable_property(losses, support, support_links)?;
        let stored_mode = readable_property(losses, mode, map_mode_value)?;
        let map_mode = if takes_attachment(&object.type_name, &|name| property(owned, name)) {
            match effective_map_mode_value(|name| property(owned, name)) {
                Some(Ok(FLAT_FACE)) => Some(FLAT_FACE),
                _ => stored_mode,
            }
        } else {
            stored_mode
        };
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

/// The support of an object that an attachment rule applies to. A sketch of an
/// early version states no mode. A shape binder names its own operand
/// `Support`, so any other object needs a mode or an `AttachmentSupport`.
pub(crate) fn attachment_support<'a>(
    type_name: &str,
    get: impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> Option<ChosenSupport<'a>> {
    let attached = takes_attachment(type_name, &get);
    support_property(get).filter(|_| attached)
}

fn takes_attachment<'a>(
    type_name: &str,
    get: &impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> bool {
    crate::type_names::is_sketch(type_name)
        || get(SUPPORT_NAMES[0]).is_some()
        || effective_map_mode_value(get).is_some()
}

/// The `MapMode` restored from `MapMode` and any non-dynamic
/// `App::PropertyLinkSub` named `Support` with a link, matching
/// `PropertyContainer::Restore` and
/// `AttachExtension::extensionHandleChangedPropertyName`: a non-empty legacy
/// `PropertyLinkSub` `Support` sets `MapMode` to `FlatFace`, and a later
/// `MapMode` overwrites it.
pub(crate) fn effective_map_mode_value<'a>(
    get: impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> Option<Result<MapModeIndex, CodecError>> {
    let mode = get("MapMode");
    let flat_face_former = legacy_support(&get).filter(|former| {
        former.type_name == "App::PropertyLinkSub"
            && names_support(former)
            && mode.is_none_or(|mode| former.order > mode.order)
    });
    if let Some(former) = flat_face_former {
        if former.unreadable().is_some() {
            Some(Err(CodecError::malformed(
                "unreadable legacy Support may override MapMode with FlatFace",
            )))
        } else {
            Some(Ok(FLAT_FACE))
        }
    } else {
        mode.map(map_mode_value)
    }
}

pub(crate) fn effective_map_mode_name<'a>(
    get: impl Fn(&str) -> Option<&'a PropertyRecord>,
) -> Option<&'static str> {
    let mode = effective_map_mode_value(get)?.ok()?;
    MAP_MODE_NAMES.get(usize::from(mode.0)).copied()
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
