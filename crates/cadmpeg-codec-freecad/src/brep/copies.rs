// SPDX-License-Identifier: Apache-2.0
//! Located copies of one shape that a stored compound holds.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use super::{
    location_transform_error, transform_power, LocationFactor, LocationRef, ShapePayload, Tables,
    TextLocation, TextOrientation, TextShapeKind,
};
use crate::native::{EntryRecord, PropertyRecord};

/// The largest difference between two entries of one stored rotation.
const EPS_COPY_ROTATION: f64 = 1.0e-9;
/// The largest difference in millimetres between two stored positions of one
/// placement.
const EPS_COPY_POSITION: f64 = 1.0e-7;

/// The placements a stored compound of copies states.
#[derive(Debug)]
pub(crate) struct StoredCopies {
    /// The root location of the compound.
    pub(crate) root: Transform,
    /// The placement of each copy in the compound, in stored order.
    pub(crate) copies: Vec<Transform>,
}

/// Reads the shape of `property` as copies of an object placed at `source`.
///
/// # Errors
///
/// The shape does not read, is no compound of one shape, or has a copy whose
/// location does not start from `source`.
pub(crate) fn read(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &[EntryRecord<'_>],
    source: Transform,
) -> Result<StoredCopies, CodecError> {
    let payload = super::stored_payload(ctx, property, entries)?
        .ok_or_else(|| CodecError::malformed("its shape names no stored entry"))?;
    located(&payload, source)
}

fn located(payload: &ShapePayload, source: Transform) -> Result<StoredCopies, CodecError> {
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
        if child.shape != first.shape || child.orientation != TextOrientation::Forward {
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

/// Whether `location` proves that the shape it places is in the frame of an
/// object placed at `source`: its first factor is `source` and its second
/// removes it. An object at the identity needs no such factors, and its copies
/// can have any.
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

/// Whether `left` and `right` are one placement within the tolerances of a
/// stored copy.
pub(crate) fn agrees(left: Transform, right: Transform) -> bool {
    left.affine_rows()
        .iter()
        .zip(&right.affine_rows())
        .all(|(left, right)| {
            left.iter()
                .zip(right)
                .enumerate()
                .all(|(column, (left, right))| {
                    let tolerance = if column == 3 {
                        EPS_COPY_POSITION
                    } else {
                        EPS_COPY_ROTATION
                    };
                    (left - right).abs() <= tolerance
                })
        })
}
