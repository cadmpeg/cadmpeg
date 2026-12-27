// SPDX-License-Identifier: Apache-2.0
//! Per-family CATIA record decoders.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::{Annotations, CadIr};

use crate::families::scan::FamilyScan;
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
pub(crate) mod owner_numeric_tail;
mod reference_chain;
pub(crate) mod scan;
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
}

impl<'a, 'b> FamilyEntityAdmission<'a, 'b> {
    pub(crate) fn new(ctx: &'a DecodeContext<'b>) -> Self {
        Self { ctx, admitted: 0 }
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
        self.ctx.charge_entities(count, operation)?;
        self.admitted += count;
        Ok(())
    }

    pub(crate) fn admitted(&self) -> u64 {
        self.admitted
    }
}

/// The positions of the nodes that the compact meshes of a file store.
pub(crate) type StoredNodePositions = fn(&[u8]) -> Vec<Vec<FinitePoint3>>;

type RouteDecode = fn(
    &DecodeContext<'_>,
    &FamilyScan,
    StoredNodePositions,
    &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, CodecError>;

pub(crate) struct Route {
    pub(crate) name: &'static str,
    pub(crate) applicable: fn(Variant) -> bool,
    pub(crate) decode: RouteDecode,
    pub(crate) standard_face_population: bool,
}

pub(crate) const ROUTES: &[Route] = &[
    Route {
        name: "the standard route",
        applicable: |v| matches!(v, Variant::StandardNested | Variant::FbbOnly),
        decode: |ctx, scan, _, refusal| standard::decode::try_decode_standard(ctx, scan, refusal),
        standard_face_population: true,
    },
    Route {
        name: "the zero-entity route",
        applicable: |v| v == Variant::ZeroEntity,
        decode: |ctx, scan, _, refusal| {
            zero_entity::decode::try_decode_zero_entity(ctx, scan, refusal)
        },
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
        decode: |ctx, scan, _, refusal| freeform::try_decode_freeform_surfaces(ctx, scan, refusal),
        standard_face_population: false,
    },
];

pub(crate) fn try_decode_wire_fallback(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, CodecError> {
    freeform::try_decode_freeform_surfaces(ctx, scan, refusal)
}

pub(crate) fn try_decode_standard(
    ctx: &DecodeContext<'_>,
    scan: &FamilyScan,
    refusal: &mut crate::nurbs::LaneRefusals,
) -> Result<Option<FamilyOutput>, CodecError> {
    standard::decode::try_decode_standard(ctx, scan, refusal)
}
