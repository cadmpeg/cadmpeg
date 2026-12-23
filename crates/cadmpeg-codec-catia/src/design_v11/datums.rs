// SPDX-License-Identifier: Apache-2.0
//! The part's points, planes, and axis systems as datums (§6.2).

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::construction::{
    ConstructionInput, InputReference, InputRole, Relation, Subject,
};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{Anchor, PickTarget, PrincipalEntity};

use super::selections;
use crate::operation::PrincipalPlane;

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
    let pick = selections::picked(PickTarget::Principal {
        entity: match plane {
            PrincipalPlane::Xy => PrincipalEntity::XyPlane,
            PrincipalPlane::Yz => PrincipalEntity::YzPlane,
            PrincipalPlane::Zx => PrincipalEntity::XzPlane,
        },
        container: None,
    });
    Ok(DatumElement::Plane(Construction::new(
        vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Coincident,
            }),
            reference: Some(InputReference::Picks(selections::named(at, vec![pick])?)),
            value: None,
            reversed: None,
        }],
        None,
    )))
}
