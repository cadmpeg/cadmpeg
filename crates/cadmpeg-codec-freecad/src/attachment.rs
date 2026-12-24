// SPDX-License-Identifier: Apache-2.0
//! Support attachment and frame recovery.

use std::collections::HashMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::native::{
    sole_named_property, AttachmentRecord, LinkTarget, ObjectRecord, PropertyRecord,
};

/// The names of the property that holds what an object is attached to, the
/// current one first. `FreeCAD` before 1.0 named it `Support`, and later
/// releases read that name in its place.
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
pub(crate) struct MapModeIndex(u8);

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
    /// Writes the [`Display`](std::fmt::Display) spelling as a JSON string.
    /// `collect_str` hands the serializer the formatting rather than a built
    /// `String`, so a writer-backed serializer formats the digits straight into
    /// its output and the value serializer owns one string instead of two.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

pub(crate) fn transfer(
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<AttachmentRecord>, CodecError> {
    let mut by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        let owner = property.owner.as_str();
        let owned = by_owner.entry(owner).or_default();
        owned.push(property);
    }
    let mut records = Vec::new();
    for object in objects {
        let Some(owned) = by_owner.get(object.id().as_str()) else {
            continue;
        };
        let [current, former] = SUPPORT_NAMES;
        let support = sole_named_property("attachment", owned, current)?;
        let mode = sole_named_property("attachment", owned, "MapMode")?;
        let primitive = crate::design::is_primitive(&object.type_name);
        let former = if mode.is_some() && (primitive || support.is_none()) {
            sole_named_property("attachment", owned, former)?
        } else {
            None
        };
        let support = match (support, former) {
            (Some(_), Some(_)) => continue,
            (support, former) => support.or(former),
        };
        let placement = sole_named_property("attachment", owned, "Placement")?
            .and_then(crate::placement::placement_matrix_unreported);
        let offset = match sole_named_property("attachment", owned, "AttachmentOffset")? {
            Some(property) => match crate::placement::placement_matrix(property) {
                Ok(offset) => offset,
                Err(error) => {
                    crate::product::give_up(losses, property, error, None)?;
                    None
                }
            },
            None => None,
        };
        if support.is_none() && mode.is_none() && placement.is_none() && offset.is_none() {
            continue;
        }
        let record = AttachmentRecord::try_new(
            crate::native::native_id("attachment", object.name()),
            object.id().to_owned(),
            support.map(support_links).transpose()?.unwrap_or_default(),
            mode.map(map_mode_value).transpose()?,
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

/// The links of a support. The former name can also hold one link instead of a
/// list.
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

/// The name of the attachment mode `property` stores.
pub(crate) fn map_mode_name(property: &PropertyRecord) -> Option<&'static str> {
    let mode = map_mode_value(property).ok()?;
    MAP_MODE_NAMES.get(usize::from(mode.0)).copied()
}

fn map_mode_value(property: &PropertyRecord) -> Result<MapModeIndex, CodecError> {
    if property.type_name != "App::PropertyEnumeration" {
        return Err(CodecError::malformed(format_args!(
            "attachment property {} has runtime type {}, expected App::PropertyEnumeration",
            property.id, property.type_name
        )));
    }
    let [value] = property.values() else {
        return Err(CodecError::malformed(format_args!(
            "attachment property {} requires one Integer value",
            property.id
        )));
    };
    if value.tag != "Integer" {
        return Err(CodecError::malformed(format_args!(
            "attachment property {} requires an Integer value",
            property.id
        )));
    }
    let Some(index) = value.attributes.get("value") else {
        return Err(CodecError::malformed(format_args!(
            "attachment property {} has no enum index",
            property.id
        )));
    };
    let mode = match index.parse::<usize>() {
        Ok(index) => MapModeIndex::try_new(index),
        Err(_) => Err(format!("map_mode {index:?} is not an index")),
    };
    mode.map_err(|error| {
        CodecError::malformed(format_args!("attachment property {}: {error}", property.id))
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
