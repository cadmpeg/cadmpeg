// SPDX-License-Identifier: Apache-2.0
//! Base walls and folds of the sheet metal add-on as their properties store
//! them.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::scalar::{FiniteReal, PositiveAngle, PositiveLength};

use super::operand::{Links, ReadTarget};
use super::operation::ReadOperation;
use super::PropertyRecord;
use super::{bool_property, native_parameters, nonempty_link, scalar_named};
use crate::native::property;

const BASE_WALL: (&str, &str) = ("SheetMetalBaseCmd", "SMBaseBend");
const FOLD: (&str, &str) = ("SheetMetalFoldCmd", "SMFoldWall");

const WALL: (&str, &str) = ("SheetMetalCmd", "SMBendWall");
const CORNER_RELIEF: (&str, &str) = ("SheetMetalCornerReliefCmd", "SMCornerRelief");
const FLAT_PATTERN: (&str, &str) = ("SheetMetalUnfoldCmd", "SMUnfold");

const BASE_WALL_PARAMETERS: &[&str] = &["Thickness"];
const FOLD_PARAMETERS: &[&str] = &["angle", "radius", NEUTRAL_FACTOR];
pub(super) const NEUTRAL_FACTOR: &str = "kfactor";
const FLAT_NEUTRAL_FACTOR: &str = "KFactor";

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadBaseWall {
    pub(super) profile: SketchId,
    pub(super) thickness: PositiveLength,
    pub(super) radius: PositiveLength,
    pub(super) length: PositiveLength,
    pub(super) mid_plane: bool,
    pub(super) reverse: bool,
    pub(super) has_base: bool,
    pub(super) native: BTreeMap<NonBlankString, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadFold {
    pub(super) line: SketchId,
    pub(super) sheet: Option<String>,
    pub(super) angle: PositiveAngle,
    pub(super) radius: PositiveLength,
    pub(super) neutral_factor: FiniteReal,
    pub(super) unfold: bool,
    pub(super) refold: Option<Result<(), &'static str>>,
    pub(super) native: BTreeMap<NonBlankString, String>,
}

fn is_class(properties: &[&PropertyRecord], (module, class): (&str, &str)) -> bool {
    property(properties, "Proxy").is_some_and(|proxy| {
        proxy.type_name == "App::PropertyPythonObject"
            && proxy
                .sole_value(crate::property_type::PYTHON_TAG)
                .is_some_and(|value| {
                    let names = |key: &str, name: &str| {
                        value.attributes.get(key).map(String::as_str) == Some(name)
                    };
                    names("module", module) && names("class", class)
                })
    })
}

pub(super) fn parameter_names(properties: &[&PropertyRecord]) -> &'static [&'static str] {
    if is_class(properties, BASE_WALL) {
        BASE_WALL_PARAMETERS
    } else if is_class(properties, FOLD) {
        FOLD_PARAMETERS
    } else if is_class(properties, WALL) || is_class(properties, CORNER_RELIEF) {
        &[NEUTRAL_FACTOR]
    } else if is_class(properties, FLAT_PATTERN) {
        &[FLAT_NEUTRAL_FACTOR]
    } else {
        &[]
    }
}

pub(super) fn is_neutral_factor(name: &str) -> bool {
    matches!(name, NEUTRAL_FACTOR | FLAT_NEUTRAL_FACTOR)
}

pub(super) fn read(
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadOperation>, CodecError> {
    if is_class(properties, BASE_WALL) {
        Ok(read_base_wall(properties, links)?.map(ReadOperation::BaseWall))
    } else if is_class(properties, FOLD) {
        Ok(read_fold(properties, links)?.map(ReadOperation::Fold))
    } else {
        Ok(None)
    }
}

fn read_base_wall(
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadBaseWall>, CodecError> {
    let length = |name| -> Result<_, CodecError> {
        Ok(scalar_named(properties, name).and_then(PositiveLength::from_assigned_real))
    };
    Ok(Some(ReadBaseWall {
        profile: required!(sketch(properties, "BendSketch", links)),
        thickness: required!(length("Thickness")?),
        radius: required!(length("Radius")?),
        length: required!(length("Length")?),
        mid_plane: required!(bool_property(properties, "MidPlane")),
        reverse: required!(bool_property(properties, "Reverse")),
        has_base: property(properties, "BaseFeature")
            .is_some_and(|base| base.links().iter().any(|link| nonempty_link(link.as_ref()))),
        native: native_parameters(properties),
    }))
}

fn read_fold(
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadFold>, CodecError> {
    Ok(Some(ReadFold {
        line: required!(sketch(properties, "BendLine", links)),
        sheet: property(properties, "baseObject").and_then(|base| {
            match links.selection(base).links.as_slice() {
                [Some(link)] => Some(link.object.clone()),
                _ => None,
            }
        }),
        angle: required!(scalar_named(properties, "angle")
            .map(FiniteReal::get)
            .filter(|angle| *angle <= 180.0)
            .and_then(|angle| PositiveAngle::new(angle.to_radians()))),
        radius: required!(
            scalar_named(properties, "radius").and_then(PositiveLength::from_assigned_real)
        ),
        neutral_factor: required!(scalar_named(properties, NEUTRAL_FACTOR)),
        unfold: required!(bool_property(properties, "unfold")),
        refold: None,
        native: native_parameters(properties),
    }))
}

fn sketch(properties: &[&PropertyRecord], name: &str, links: &Links<'_>) -> Option<SketchId> {
    let selection = links.selection(property(properties, name)?);
    let [Some(link)] = selection.links.as_slice() else {
        return None;
    };
    match &link.target {
        Some(ReadTarget::Sketch { sketch, .. }) if link.subelements.is_empty() => {
            Some(sketch.clone())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{PropertyBody, RetainedXml, ValueRecord};
    use crate::property_type::PropertyFamily;

    #[test]
    fn is_class_rejects_wrong_value_tag() {
        let property = |tag: &str| PropertyRecord {
            id: "fcstd:property#test".to_owned(),
            owner: "fcstd:native:object#Fold".to_owned(),
            name: "Proxy".to_owned(),
            type_name: "App::PropertyPythonObject".to_owned(),
            family: PropertyFamily::PythonObject,
            status: None,
            body: PropertyBody::Persisted {
                values: vec![ValueRecord {
                    tag: tag.to_owned(),
                    order: 0,
                    attributes: BTreeMap::from([
                        ("module".to_owned(), FOLD.0.to_owned()),
                        ("class".to_owned(), FOLD.1.to_owned()),
                    ]),
                    text: None,
                    raw_xml: String::new(),
                }],
                links: Vec::new(),
                side_entries: Vec::new(),
                dynamic: None,
            },
            order: 0,
            xml: RetainedXml::from_text(String::new(), 0).expect("xml"),
        };
        let wrong = property("Note");
        assert!(!is_class(&[&wrong], FOLD));
        let right = property("Python");
        assert!(is_class(&[&right], FOLD));
    }
}
