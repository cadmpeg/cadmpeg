// SPDX-License-Identifier: Apache-2.0
//! Located copies of one shape that a stored compound holds.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use crate::native::{EntryRecord, PropertyRecord};
use cadmpeg_brep::{
    location_transform_error, transform_power, LocationFactor, LocationRef, ShapePayload, Tables,
    TextLocation, TextOrientation, TextShapeKind,
};

use crate::native::{
    CONFUSION_MM as EPS_COPY_POSITION, PERPENDICULAR_TOLERANCE as EPS_COPY_ROTATION,
};

#[derive(Debug)]
pub(crate) struct StoredCopies {
    pub(crate) root: Transform,
    pub(crate) copies: Vec<Transform>,
}

pub(crate) fn root_orientation(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &[EntryRecord<'_>],
) -> Result<TextOrientation, CodecError> {
    let Some(payload) = super::stored_payload(ctx, property, entries)? else {
        return Ok(TextOrientation::Forward);
    };
    let Some(tables) = Tables::from_shape(&payload) else {
        return Ok(TextOrientation::Forward);
    };
    let [root] = tables.roots else {
        return Ok(TextOrientation::Forward);
    };
    Ok(root.orientation)
}

pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &[EntryRecord<'_>],
    source: Transform,
    expected_orientation: TextOrientation,
) -> Result<StoredCopies, CodecError> {
    let payload = super::stored_payload(ctx, property, entries)?
        .ok_or_else(|| CodecError::malformed("its shape names no stored entry"))?;
    located(&payload, source, expected_orientation)
}

fn located(
    payload: &ShapePayload,
    source: Transform,
    expected_orientation: TextOrientation,
) -> Result<StoredCopies, CodecError> {
    let tables = Tables::from_shape(payload)
        .ok_or_else(|| CodecError::malformed("its stored shape is null"))?;
    let [root] = tables.roots else {
        return Err(CodecError::malformed("its stored shape has no single root"));
    };
    let compound = tables.tshapes.resolve(root.shape)?;
    let Some(first) = compound.children.first().filter(|_| {
        compound.kind() == TextShapeKind::Compound && root.orientation == TextOrientation::Forward
    }) else {
        return Err(CodecError::malformed(
            "its stored shape is no compound of copies",
        ));
    };
    let mut copies = Vec::new();
    for child in &compound.children {
        if child.shape != first.shape || child.orientation != expected_orientation {
            return Err(CodecError::malformed(
                "its stored compound holds more than one shape",
            ));
        }
        if !starts_from(child.location, tables.locations, source)? {
            return Err(CodecError::malformed(
                "a copy in its stored compound does not start from the placement of its Base",
            ));
        }
        copies.push(child.location.resolve(tables.locations)?);
    }
    Ok(StoredCopies {
        root: root.location.resolve(tables.locations)?,
        copies,
    })
}

fn starts_from(
    location: LocationRef,
    locations: &[TextLocation],
    source: Transform,
) -> Result<bool, CodecError> {
    if agrees(source, Transform::identity()) {
        return Ok(true);
    }
    let factors = match location {
        LocationRef::Identity => &[][..],
        LocationRef::Table(index) => index.resolve(locations)?.factors.as_slice(),
    };
    let [first, second, ..] = factors else {
        return Ok(false);
    };
    let start = powered(first, locations)?;
    let removed = powered(second, locations)?
        .compose(start)
        .map_err(location_transform_error)?;
    Ok(agrees(start, source) && agrees(removed, Transform::identity()))
}

fn powered(factor: &LocationFactor, locations: &[TextLocation]) -> Result<Transform, CodecError> {
    let location = factor
        .location
        .checked_sub(1)
        .and_then(|index| locations.get(index))
        .ok_or_else(|| CodecError::malformed("missing location factor"))?;
    transform_power(location.transform, factor.power)
}

pub(crate) fn agrees(left: Transform, right: Transform) -> bool {
    left.agrees_with(right, EPS_COPY_POSITION, EPS_COPY_ROTATION)
}
