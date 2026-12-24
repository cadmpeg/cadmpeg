// SPDX-License-Identifier: Apache-2.0
//! Base walls and folds of the sheet metal add-on as their properties store
//! them.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::scalar::{FiniteReal, PositiveAngle, PositiveLength};

use super::operand::{Links, ReadTarget};
use super::operation::ReadOperation;
use super::PropertyRecord;
use super::{bool_property, native_parameters, nonempty_link, property, scalar_named};

/// The module and class of the `Proxy` of a base wall.
const BASE_WALL: (&str, &str) = ("SheetMetalBaseCmd", "SMBaseBend");
/// The module and class of the `Proxy` of a fold along a sketched line.
const FOLD: (&str, &str) = ("SheetMetalFoldCmd", "SMFoldWall");

/// The module and class of the `Proxy` of a wall bent up from plate edges.
const WALL: (&str, &str) = ("SheetMetalCmd", "SMBendWall");
/// The module and class of the `Proxy` of a corner relief.
const CORNER_RELIEF: (&str, &str) = ("SheetMetalCornerReliefCmd", "SMCornerRelief");
/// The module and class of the `Proxy` of a flat pattern.
const FLAT_PATTERN: (&str, &str) = ("SheetMetalUnfoldCmd", "SMUnfold");

/// The scalar properties of a base wall that no other class stores.
const BASE_WALL_PARAMETERS: &[&str] = &["Thickness"];
/// The scalar properties of a fold.
const FOLD_PARAMETERS: &[&str] = &["angle", "radius", NEUTRAL_FACTOR];
/// The property that stores the neutral factor, a number without a unit.
pub(super) const NEUTRAL_FACTOR: &str = "kfactor";
/// The property of a flat pattern that stores the neutral factor.
const FLAT_NEUTRAL_FACTOR: &str = "KFactor";

/// A base wall: a sheet along an open sketch profile.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadBaseWall {
    pub(super) profile: SketchId,
    pub(super) thickness: PositiveLength,
    pub(super) radius: PositiveLength,
    /// The length of the wall along the profile normal.
    pub(super) length: PositiveLength,
    /// The wall lies on both sides of the sketch plane.
    pub(super) mid_plane: bool,
    /// The wall lies against the profile normal.
    pub(super) reverse: bool,
    /// `BaseFeature` names an object.
    pub(super) has_base: bool,
    /// The scalar properties, for a wall that stays native.
    pub(super) native: BTreeMap<NonBlankString, String>,
}

/// A fold of a sheet along a sketched line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadFold {
    /// The sketch that holds the line.
    pub(super) line: SketchId,
    /// The object whose sheet it folds.
    pub(super) sheet: Option<String>,
    pub(super) angle: PositiveAngle,
    pub(super) radius: PositiveLength,
    pub(super) neutral_factor: FiniteReal,
    /// The object shows the sheet unfolded.
    pub(super) unfold: bool,
    /// Whether it folds back the bend of an unfolded wall, or why not. `None`
    /// where its line is on no such bend.
    pub(super) refold: Option<Result<(), &'static str>>,
    /// The scalar properties, for a fold that stays native.
    pub(super) native: BTreeMap<NonBlankString, String>,
}

/// Whether the `Proxy` is an object of `class`, a module and a class name.
fn is_class(properties: &[&PropertyRecord], (module, class): (&str, &str)) -> bool {
    property(properties, "Proxy").is_some_and(|proxy| {
        let [value] = proxy.values() else {
            return false;
        };
        let names =
            |key: &str, name: &str| value.attributes.get(key).map(String::as_str) == Some(name);
        proxy.type_name == "App::PropertyPythonObject"
            && names("module", module)
            && names("class", class)
    })
}

/// The scalar properties of a sheet metal object that are parameters of its
/// feature, beside those that every class shares.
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

/// Whether the parameter `name` of a sheet metal object is a neutral factor.
pub(super) fn is_neutral_factor(name: &str) -> bool {
    matches!(name, NEUTRAL_FACTOR | FLAT_NEUTRAL_FACTOR)
}

/// The sheet metal operation of a `FeaturePython` object. `None` where the
/// `Proxy` is of another class, or where a property holds no value the
/// operation can use.
pub(super) fn read(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadOperation>, CodecError> {
    if is_class(properties, BASE_WALL) {
        Ok(read_base_wall(ctx, properties, links)?.map(ReadOperation::BaseWall))
    } else if is_class(properties, FOLD) {
        Ok(read_fold(ctx, properties, links)?.map(ReadOperation::Fold))
    } else {
        Ok(None)
    }
}

fn read_base_wall(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadBaseWall>, CodecError> {
    let length = |name| -> Result<_, CodecError> {
        Ok(scalar_named(ctx, properties, name)?.and_then(PositiveLength::from_assigned_real))
    };
    Ok(Some(ReadBaseWall {
        profile: required!(sketch(properties, "BendSketch", links)),
        thickness: required!(length("Thickness")?),
        radius: required!(length("Radius")?),
        length: required!(length("Length")?),
        mid_plane: required!(bool_property(ctx, properties, "MidPlane")?),
        reverse: required!(bool_property(ctx, properties, "Reverse")?),
        has_base: property(properties, "BaseFeature")
            .is_some_and(|base| base.links().iter().any(|link| nonempty_link(link.as_ref()))),
        native: native_parameters(ctx, properties)?,
    }))
}

fn read_fold(
    ctx: &DecodeContext<'_>,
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
        angle: required!(scalar_named(ctx, properties, "angle")?
            .map(FiniteReal::get)
            .filter(|angle| *angle <= 180.0)
            .and_then(|angle| PositiveAngle::new(angle.to_radians()))),
        radius: required!(
            scalar_named(ctx, properties, "radius")?.and_then(PositiveLength::from_assigned_real)
        ),
        neutral_factor: required!(scalar_named(ctx, properties, NEUTRAL_FACTOR)?),
        unfold: required!(bool_property(ctx, properties, "unfold")?),
        refold: None,
        native: native_parameters(ctx, properties)?,
    }))
}

/// The sketch that link property `name` names as a whole.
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
