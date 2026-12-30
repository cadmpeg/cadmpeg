// SPDX-License-Identifier: Apache-2.0
//! Restrict a decoded shape to numbered subelements in its original root frame.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use crate::location_identity::{LocationIdentity, LocationIdentityError};
use crate::{
    ShapePayload, Tables, TextLocation, TextOrientation, TextShapeKind, TextShapeUse, TextTShape,
    TextTShapeGeometry,
};

/// Replaces the root of `payload` with the numbered `FaceN` and `SolidN` subelements in `selectors`.
///
/// The selected shapes keep their placement below the root. Returns the transform of the original root.
pub fn restrict(
    ctx: &DecodeContext<'_>,
    payload: &mut ShapePayload,
    selectors: &[String],
) -> Result<Transform, CodecError> {
    let tables = Tables::from_shape(payload)
        .ok_or_else(|| CodecError::malformed("selected shape is empty"))?;
    let [root] = tables.roots else {
        return Err(CodecError::malformed(
            "subelement selection requires one shape root",
        ));
    };
    let root_location = root.location;
    let root_transform = root_location.resolve(tables.locations)?;
    let locations = tables.location_identities(ctx).map_err(identity_error)?;
    let mut selected = Vec::new();
    for selector in selectors {
        let (target, number) = if let Some(number) = selector.strip_prefix("Face") {
            (TextShapeKind::Face, number)
        } else if let Some(number) = selector.strip_prefix("Solid") {
            (TextShapeKind::Solid, number)
        } else {
            return Err(CodecError::malformed(
                "link selection supports numbered Face and Solid selectors",
            ));
        };
        let number = number
            .parse::<usize>()
            .ok()
            .filter(|&number| number > 0)
            .ok_or_else(|| CodecError::malformed("invalid subelement number"))?;
        let mut visited = HashSet::new();
        let mut stack = vec![(
            root.clone(),
            LocationIdentity::identity(),
            Transform::identity(),
            false,
        )];
        let mut count: usize = 0;
        let mut found = None;
        while let Some((shape_use, parent, relative, reversed)) = stack.pop() {
            ctx.charge_entities(1, "select FCStd link subelement")?;
            let local = locations
                .get(shape_use.location.index())
                .ok_or_else(|| CodecError::malformed("missing subelement location"))?;
            let identity = parent.compose(ctx, local).map_err(identity_error)?;
            if !visited.insert((shape_use.shape, identity.clone())) {
                continue;
            }
            let relative = if parent.term_count() == 0 && shape_use.shape == root.shape {
                Transform::identity()
            } else {
                relative
                    .compose(shape_use.location.resolve(tables.locations)?)
                    .map_err(CodecError::malformed)?
            };
            let reversed = match shape_use.orientation {
                TextOrientation::Forward => reversed,
                TextOrientation::Reversed => !reversed,
                _ => {
                    return Err(CodecError::malformed(
                        "selected topology has internal or external orientation",
                    ))
                }
            };
            let shape = tables.tshapes.resolve(shape_use.shape)?;
            if shape.kind() == target {
                count = count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("subelement count overflow"))?;
                if count == number {
                    found = Some((shape_use.shape, relative, reversed));
                    break;
                }
                continue;
            }
            stack.extend(
                shape
                    .children
                    .iter()
                    .rev()
                    .cloned()
                    .map(|child| (child, identity.clone(), relative, reversed)),
            );
        }
        selected.push(
            found.ok_or_else(|| CodecError::malformed("numbered link subelement is absent"))?,
        );
    }
    let set = match payload {
        ShapePayload::Text { facts, .. } | ShapePayload::Binary { facts, .. } => facts,
        ShapePayload::Empty => return Err(CodecError::malformed("selected shape is empty")),
    };
    let mut children = Vec::new();
    for (shape, transform, reversed) in selected {
        set.locations.push(TextLocation {
            factors: Vec::new(),
            transform,
        });
        children.push(TextShapeUse {
            shape,
            location: set.locations.len().into(),
            orientation: if reversed {
                TextOrientation::Reversed
            } else {
                TextOrientation::Forward
            },
        });
    }
    set.tshapes.0.push(TextTShape {
        geometry: TextTShapeGeometry::Compound,
        flags: [false; 7],
        children,
    });
    set.roots = vec![TextShapeUse {
        shape: set.tshapes.len(),
        location: root_location,
        orientation: TextOrientation::Forward,
    }];
    Ok(root_transform)
}

fn identity_error(error: LocationIdentityError) -> CodecError {
    match error {
        LocationIdentityError::Decode(error) => error,
        LocationIdentityError::Bounded => {
            CodecError::malformed("subelement location identity reached its work bound")
        }
    }
}
