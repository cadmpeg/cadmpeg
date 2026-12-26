// SPDX-License-Identifier: Apache-2.0
//! Per-family CATIA record decoders.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{Annotations, CadIr};

use crate::container::ContainerScan;
use crate::variant::Variant;

pub(crate) mod a5a8;
pub(crate) mod b2;
pub(crate) mod b5;
pub(crate) mod chamfer;
mod chart_curve;
pub(crate) mod consolidated;
pub(crate) mod e5;
pub(crate) mod freeform;
mod knot_lane;
pub(crate) mod named_carrier;
pub(crate) mod object_frames;
mod offset_record;
mod reference_chain;
mod spline_record;
pub(crate) mod standard;
pub(crate) mod stored_elements;
pub(crate) mod zero_entity;

pub(crate) struct FamilyOutput {
    pub(crate) ir: CadIr,
    pub(crate) report: DecodeBody,
    pub(crate) annotations: Annotations,
    pub(crate) unknowns: Vec<UnknownRecord>,
    pub(crate) given_up: Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    pub(crate) admitted_model_entities: u64,
    pub(crate) face_families: crate::face_family::FaceFamilies,
}

pub(crate) struct FamilyEntityAdmission<'a, 'b> {
    ctx: &'a DecodeContext<'b>,
    admitted: u64,
    /// In a trial, the entities of the model that the trial extends.
    trial_base: Option<u64>,
}

impl<'a, 'b> FamilyEntityAdmission<'a, 'b> {
    pub(crate) fn new(ctx: &'a DecodeContext<'b>) -> Self {
        Self {
            ctx,
            admitted: 0,
            trial_base: None,
        }
    }

    pub(crate) fn context(&self) -> &DecodeContext<'b> {
        self.ctx
    }

    pub(crate) fn charge(&mut self) -> Result<(), CodecError> {
        self.charge_count(1, "admit CATIA family model entity")
    }

    pub(crate) fn charge_count(
        &mut self,
        count: u64,
        operation: &'static str,
    ) -> Result<(), CodecError> {
        let total = self.admitted.saturating_add(count);
        match self.trial_base {
            None => self.ctx.charge_entities(count, operation)?,
            Some(base) if base.saturating_add(total) > self.ctx.policy().limits.max_entities => {
                self.ctx.charge_entities(total, operation)?;
            }
            Some(_) => {}
        }
        self.admitted = total;
        Ok(())
    }

    /// Runs a transfer that can be refused. Only a kept transfer is charged.
    pub(crate) fn attempt<T>(
        &mut self,
        transfer: impl FnOnce(&mut Self) -> Result<Option<T>, CodecError>,
    ) -> Result<Option<T>, CodecError> {
        let mut trial = Self {
            trial_base: Some(self.trial_base.unwrap_or(0).saturating_add(self.admitted)),
            ..Self::new(self.ctx)
        };
        let kept = transfer(&mut trial)?;
        if kept.is_some() {
            self.charge_count(trial.admitted, "admit CATIA family topology")?;
        }
        Ok(kept)
    }

    pub(crate) fn admitted(&self) -> u64 {
        self.admitted
    }
}

pub(crate) struct Route {
    pub(crate) name: &'static str,
    pub(crate) applicable: fn(Variant) -> bool,
    pub(crate) decode: fn(
        &DecodeContext<'_>,
        &ContainerScan,
        &mut crate::nurbs::LaneRefusals,
    ) -> Result<Option<FamilyOutput>, CodecError>,
    pub(crate) standard_face_population: bool,
}

pub(crate) const ROUTES: &[Route] = &[
    Route {
        name: "the standard route",
        applicable: |v| matches!(v, Variant::StandardNested | Variant::FbbOnly),
        decode: standard::decode::try_decode_standard,
        standard_face_population: true,
    },
    Route {
        name: "the zero-entity route",
        applicable: |v| v == Variant::ZeroEntity,
        decode: zero_entity::decode::try_decode_zero_entity,
        standard_face_population: false,
    },
    Route {
        name: "the E5 route",
        applicable: |v| v == Variant::E5Stream,
        decode: e5::decode::try_decode_e5,
        standard_face_population: false,
    },
    Route {
        name: "the freeform route",
        applicable: |v| {
            matches!(
                v,
                Variant::FloatPackedInnerNoFbb | Variant::FbbOnly | Variant::InnerNoDirectory
            )
        },
        decode: freeform::try_decode_freeform_surfaces,
        standard_face_population: false,
    },
];

pub(crate) fn try_decode_wire_fallback(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, CodecError> {
    freeform::try_decode_freeform_surfaces(ctx, scan, refusal)
}

pub(crate) fn try_decode_standard(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, CodecError> {
    standard::decode::try_decode_standard(ctx, scan, refusal)
}

#[cfg(test)]
mod tests {
    use super::FamilyEntityAdmission;
    use cadmpeg_core::CodecError;

    #[test]
    fn only_a_kept_transfer_is_charged() {
        crate::test_support::with_entity_limit(5, |ctx| {
            let mut admission = FamilyEntityAdmission::new(ctx);
            let mut transfer = |count, kept: bool| {
                admission.attempt(|trial| {
                    trial.charge_count(count, "test")?;
                    Ok(kept.then_some(()))
                })
            };
            assert_eq!(transfer(4, false).expect("within the limit"), None);
            assert_eq!(
                transfer(4, true).expect("the first is not charged"),
                Some(())
            );
            assert!(matches!(
                transfer(2, true),
                Err(CodecError::ResourceLimit(_))
            ));
            assert_eq!(admission.admitted(), 4);
        });
        crate::test_support::with_entity_limit(5, |ctx| {
            let refused = FamilyEntityAdmission::new(ctx)
                .attempt(|trial| trial.charge_count(6, "test").map(|()| None::<()>));
            assert!(matches!(refused, Err(CodecError::ResourceLimit(_))));
        });
    }
}
