// SPDX-License-Identifier: Apache-2.0
//! The part's points, planes, and axis systems as datums (§6.2), and the
//! constructions of its lines.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AnyConstruction, Construction, ConstructionInput, ConstructionKind, InputReference, InputRole,
    Relation, Subject,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::ops::surface::CurveDefinition;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, PrincipalEntity};

use super::placements::{principal, Placed};
use super::selections::{self, Reach};
use crate::operation::{Definition, Input, Pick, PrincipalPlane, Reference, Target};

pub(super) fn datum(element: DatumElement, native_options: NativeOptions) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// An origin plane's construction: one `Coincident` input on the matching
/// principal plane.
pub(super) fn origin(plane: PrincipalPlane, at: Anchor) -> Result<DatumElement, CodecError> {
    let pick = Picked::new(PickTarget::Principal {
        entity: match plane {
            PrincipalPlane::Xy => PrincipalEntity::XyPlane,
            PrincipalPlane::Yz => PrincipalEntity::YzPlane,
            PrincipalPlane::Zx => PrincipalEntity::XzPlane,
        },
        container: None,
    });
    let input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(selections::named(at, vec![pick])?)),
        value: None,
        reversed: None,
    };
    Ok(DatumElement::Plane(Construction::new(
        vec![input],
        Placed::Plane(principal(plane)).plane(),
    )))
}

const fn construction<K: ConstructionKind>(
    inputs: Vec<ConstructionInput>,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

/// State `definition` as the construction of `element`.
pub(super) fn define(
    element: &mut DatumElement,
    definition: &Definition,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match element {
        DatumElement::Points(points) => {
            if let [point] = points.as_mut_slice() {
                fill(point, definition, Placed::point, reach)?;
            }
        }
        DatumElement::Axis(axis) => fill(axis, definition, Placed::axis, reach)?,
        DatumElement::Plane(plane) => fill(plane, definition, Placed::plane, reach)?,
        DatumElement::Frame(frame) => fill(frame, definition, Placed::frame, reach)?,
    }
    Ok(())
}

/// State `definition` as the construction of the line `curve`.
pub(super) fn define_line(
    curve: &mut CurveDefinition,
    definition: &Definition,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    match curve {
        CurveDefinition::Constructed(line) => fill(line, definition, Placed::segment, reach),
        _ => Ok(()),
    }
}

/// State the inputs and the value of `definition` in `target`, which stays as
/// it is where the definition states neither.
fn fill<K: ConstructionKind>(
    target: &mut Construction<K>,
    definition: &Definition,
    value: impl Fn(Placed) -> Option<K::Value>,
    reach: Reach<'_>,
) -> Result<(), CodecError> {
    let resolved = definition.at.and_then(value);
    if definition.inputs.is_empty() && resolved.is_none() {
        return Ok(());
    }
    *target = construction(inputs(&definition.inputs, reach)?, resolved);
    if !definition.complete {
        target
            .inputs
            .extend(selections::unread_construction::<K>(reach.place.anchor()).inputs);
    }
    Ok(())
}

fn inputs(stated: &[Input], reach: Reach<'_>) -> Result<Vec<ConstructionInput>, CodecError> {
    stated
        .iter()
        .map(|input| {
            Ok(ConstructionInput {
                role: Some(input.role.clone()),
                reference: input
                    .reference
                    .as_ref()
                    .map(|reference| self::reference(reference, reach))
                    .transpose()?,
                value: input.value.clone(),
                reversed: input.reversed,
            })
        })
        .collect()
}

fn reference(stated: &Reference, reach: Reach<'_>) -> Result<InputReference, CodecError> {
    Ok(match stated {
        Reference::Picks(picks) => InputReference::Picks(reach.picks(picks)?),
        Reference::Direction(stated) => InputReference::Built(Box::new(
            AnyConstruction::Direction(construction(inputs(stated, reach)?, None)),
        )),
        Reference::Frame(stated) => InputReference::Built(Box::new(AnyConstruction::Frame(
            construction(inputs(stated, reach)?, None),
        ))),
    })
}

/// The input that lays a sketch on `support`.
pub(super) fn on_support(
    support: &Target,
    reach: Reach<'_>,
) -> Result<ConstructionInput, CodecError> {
    Ok(ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Coincident,
        }),
        reference: Some(InputReference::Picks(
            reach.picks(&[Pick::Record(support.clone())])?,
        )),
        value: None,
        reversed: None,
    })
}
