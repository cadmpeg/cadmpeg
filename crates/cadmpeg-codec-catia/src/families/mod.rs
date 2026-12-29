// SPDX-License-Identifier: Apache-2.0
//! Per-family CATIA record decoders.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::scalar::FinitePoint3;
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
mod parameter_map;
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

pub(crate) use freeform::try_decode_freeform_surfaces as try_decode_wire_fallback;
pub(crate) use standard::decode::try_decode_standard;

/// Distance at which a lifted curve endpoint counts as matching a stored vertex.
pub(in crate::families) const ENDPOINT_MATCH_TOLERANCE_MM: f64 = 2.0e-3;

pub(in crate::families) fn pass_or_limit<T>(
    result: Result<T, CodecError>,
) -> Option<Result<T, CodecError>> {
    match result {
        Ok(value) => Some(Ok(value)),
        Err(error @ CodecError::ResourceLimit(_)) => Some(Err(error)),
        Err(_) => None,
    }
}

pub(in crate::families) fn attach_unbound_point_owner(
    ir: &mut cadmpeg_ir::document::CadIr,
    annotations: &mut cadmpeg_ir::AnnotationBuilder<
        impl cadmpeg_ir::annotations::AnnotationStorage,
    >,
    admission: &mut crate::admission::FamilyEntityAdmission<'_, '_>,
    scope: &'static str,
    source: &'static str,
) -> Result<(), CodecError> {
    if ir.geometry.vertices.is_empty() {
        return Ok(());
    }
    let body_id = crate::ids::scoped_id(
        scope,
        "body",
        "unbound-points",
        cadmpeg_ir::ids::BodyId::mint,
    )?;
    let region_id = crate::ids::scoped_id(
        scope,
        "region",
        "unbound-points",
        cadmpeg_ir::ids::RegionId::mint,
    )?;
    let shell_id = crate::ids::scoped_id(
        scope,
        "shell",
        "unbound-points",
        cadmpeg_ir::ids::ShellId::mint,
    )?;
    for key in [
        cadmpeg_ir::annotations::AnnotationKey::from(&body_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&region_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&shell_id),
    ] {
        crate::assemble::annotate(
            annotations,
            &key,
            source,
            None,
            "unbound_point_owner",
            cadmpeg_ir::Exactness::Inferred,
        )?;
    }
    let free_vertices = ir
        .geometry
        .vertices
        .iter()
        .map(|vertex| vertex.id.clone())
        .collect();
    for _ in 0..3 {
        admission.charge()?;
    }
    ir.geometry.push_wire_body(
        cadmpeg_ir::brep::wire_body::WireBodyIds {
            body: body_id,
            region: region_id,
            shell: shell_id,
        },
        Vec::new(),
        free_vertices,
    );
    Ok(())
}
