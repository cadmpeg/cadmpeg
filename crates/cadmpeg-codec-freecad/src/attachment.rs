// SPDX-License-Identifier: Apache-2.0
//! Support attachment and frame recovery.

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::enumeration::Enumeration;
use crate::native::{stored_property, AttachmentRecord, LinkTarget, ObjectRecord, PropertyRecord};
use crate::product::readable;

pub(crate) const SUPPORT_NAMES: [&str; 2] = ["AttachmentSupport", "Support"];

const MAP_MODE_NAMES: &[&str] = &[
    "Deactivated",
    "Translate",
    "ObjectXY",
    "ObjectXZ",
    "ObjectYZ",
    "FlatFace",
    "TangentPlane",
    "NormalToEdge",
    "FrenetNB",
    "FrenetTN",
    "FrenetTB",
    "Concentric",
    "SectionOfRevolution",
    "ThreePointsPlane",
    "ThreePointsNormal",
    "Folding",
    "ObjectX",
    "ObjectY",
    "ObjectZ",
    "AxisOfCurvature",
    "Directrix1",
    "Directrix2",
    "Asymptote1",
    "Asymptote2",
    "Tangent",
    "Normal",
    "Binormal",
    "TangentU",
    "TangentV",
    "TwoPointLine",
    "IntersectionLine",
    "ProximityLine",
    "ObjectOrigin",
    "Focus1",
    "Focus2",
    "OnEdge",
    "CenterOfCurvature",
    "CenterOfMass",
    "IntersectionPoint",
    "Vertex",
    "ProximityPoint1",
    "ProximityPoint2",
    "AxisOfInertia1",
    "AxisOfInertia2",
    "AxisOfInertia3",
    "InertialCS",
    "FaceNormal",
    "OZX",
    "OZY",
    "OXY",
    "OXZ",
    "OYZ",
    "OYX",
    "ParallelPlane",
    "MidPoint",
];

/// An index in the attachment map-mode table.
///
/// The wire spelling is the decimal index as a JSON string, which is what
/// `App::PropertyEnumeration` carries in the source document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct MapModeIndex(pub(crate) u8);

impl MapModeIndex {
    fn try_new(index: usize) -> Result<Self, String> {
        if index >= MAP_MODE_NAMES.len() {
            return Err(format!("map_mode index {index} is out of range"));
        }
        u8::try_from(index)
            .map(Self)
            .map_err(|_| format!("map_mode index {index} exceeds its storage range"))
    }
}

impl TryFrom<&str> for MapModeIndex {
    type Error = String;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        let index = value
            .parse::<usize>()
            .map_err(|_| format!("map_mode {value:?} is not an index"))?;
        Self::try_new(index)
    }
}

impl TryFrom<String> for MapModeIndex {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_from(value.as_str())
    }
}

impl std::fmt::Display for MapModeIndex {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl serde::Serialize for MapModeIndex {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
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
        let [current, former] = SUPPORT_NAMES;
        let support = stored_property(owned, current);
        let mode = stored_property(owned, "MapMode");
        let primitive = crate::design::is_primitive(&object.type_name);
        let former = if mode.is_some() && (primitive || support.is_none()) {
            stored_property(owned, former)
        } else {
            None
        };
        let support = match (support, former) {
            (Some(_), Some(_)) => continue,
            (support, former) => support.or(former),
        };
        let placement = stored_property(owned, "Placement")
            .and_then(crate::placement::placement_matrix_unreported);
        let supports = readable(losses, support, support_links)?;
        let map_mode = readable(losses, mode, map_mode_value)?;
        let offset = readable(
            losses,
            stored_property(owned, "AttachmentOffset"),
            crate::placement::placement_matrix,
        )?
        .flatten();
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

pub(crate) fn effective_frame(
    placement: Option<[[f64; 4]; 4]>,
    offset: Option<[[f64; 4]; 4]>,
) -> [[f64; 4]; 4] {
    match (placement, offset) {
        (Some(placement), Some(offset)) => crate::product::multiply(placement, offset),
        (Some(placement), None) => placement,
        (None, Some(offset)) => offset,
        (None, None) => IDENTITY,
    }
}

fn support_links(property: &PropertyRecord) -> Result<Vec<Option<LinkTarget>>, CodecError> {
    let [_, former] = SUPPORT_NAMES;
    let (list, item) = match property.type_name.as_str() {
        "App::PropertyLinkSubList" => ("LinkSubList", "Link"),
        "App::PropertyLinkSub" if property.name == former => ("LinkSub", "Sub"),
        _ => {
            return Err(CodecError::malformed(format_args!(
                "attachment property {} has runtime type {}, expected App::PropertyLinkSubList",
                property.id, property.type_name
            )))
        }
    };
    let is_list = property
        .values()
        .split_first()
        .is_some_and(|(first, rest)| {
            first.tag == list && rest.iter().all(|value| value.tag == item)
        });
    if !is_list {
        return Err(CodecError::malformed(format_args!(
            "attachment property {} requires one {list} value",
            property.id
        )));
    }
    Ok(property.links().to_vec())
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

const IDENTITY: [[f64; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

#[cfg(test)]
mod tests;
