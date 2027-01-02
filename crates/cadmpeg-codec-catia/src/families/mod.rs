// SPDX-License-Identifier: Apache-2.0
//! Per-family CATIA record decoders.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::report::loss::LossNote;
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
pub(crate) const ENDPOINT_MATCH_TOLERANCE_MM: f64 = 2.0e-3;

pub(in crate::families) fn pass_or_limit<T>(
    result: Result<T, CodecError>,
    refusal: &mut crate::nurbs::LaneRefusals,
    stage: &'static str,
) -> Option<Result<T, CodecError>> {
    match result {
        Ok(value) => Some(Ok(value)),
        Err(error @ CodecError::ResourceLimit(_)) => Some(Err(error)),
        Err(error) => {
            refusal.push_note(
                crate::loss::CatiaLossCode::SourceRouteFellThrough,
                format!("{stage} failed ({error}); the route fell through"),
            );
            None
        }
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

pub(crate) type MapId<'a> = dyn FnMut(&str) -> Result<String, CodecError> + 'a;

pub(crate) struct EntityIds<'a, 'b, 'c> {
    pub(crate) ctx: &'a DecodeContext<'b>,
    pub(crate) map: &'a mut MapId<'c>,
}

impl cadmpeg_ir::arenas::home::EntityRewrite for EntityIds<'_, '_, '_> {
    type Error = CodecError;

    fn rewrite<T: cadmpeg_ir::schema::rewrite::typed::RewriteIdentities>(
        &mut self,
        entity: T,
    ) -> Result<T, Self::Error> {
        cadmpeg_ir::schema::rewrite::identities(self.ctx, entity, &mut self.map)
    }
}

/// Passes each id of the records and annotations of `output` through `map`.
pub(crate) fn map_ids(
    ctx: &DecodeContext<'_>,
    output: &mut FamilyOutput,
    map: &mut MapId<'_>,
) -> Result<Result<(), cadmpeg_ir::annotations::AnnotationIdentityCollision>, CodecError> {
    let geometry = std::mem::take(&mut output.ir.geometry);
    let model = std::mem::take(&mut output.ir.model);
    let mut entities = EntityIds { ctx, map };
    output
        .ir
        .geometry
        .extend_rewritten(geometry, &mut entities)?;
    output.ir.model.extend_rewritten(model, &mut entities)?;
    let unknowns = std::mem::take(&mut output.unknowns);
    output.unknowns = cadmpeg_ir::schema::rewrite::identities(ctx, unknowns, &mut *map)?;
    // A link names a record by its id in plain text, which the walk above
    // does not take for one.
    for record in &mut output.unknowns {
        for link in record.links_mut() {
            *link = map(link)?;
        }
    }
    let sheets = &mut output.face_families.selected_sheets;
    *sheets = sheets
        .iter()
        .map(|id| cadmpeg_ir::ids::ShellId::mint(map(id.as_str())?).map_err(CodecError::malformed))
        .collect::<Result<_, CodecError>>()?;
    output.annotations.map_ids(map)
}

/// Moves the records of `from`, whose ids [`map_ids`] has passed, into `into`.
/// `renamed` states the new id of each old one for the losses and the parts
/// given up, and `loss_of_file` the form of every other loss, or `None` for a
/// loss that `into` states already. An annotation collision leaves `into` as it
/// was.
pub(crate) fn join(
    ctx: &DecodeContext<'_>,
    into: &mut FamilyOutput,
    from: &mut FamilyOutput,
    renamed: &dyn Fn(&str) -> String,
    mut loss_of_file: impl FnMut(LossNote) -> Option<LossNote>,
) -> Result<Result<(), cadmpeg_ir::annotations::AnnotationIdentityCollision>, CodecError> {
    if let Err(error) = into
        .annotations
        .append(std::mem::take(&mut from.annotations))
    {
        return Ok(Err(error));
    }
    into.ir
        .geometry
        .append(std::mem::take(&mut from.ir.geometry));
    into.ir.model.append(std::mem::take(&mut from.ir.model));
    into.admitted_model_entities = into
        .admitted_model_entities
        .checked_add(from.admitted_model_entities)
        .ok_or_else(|| CodecError::malformed("admitted model entity count overflows usize"))?;
    into.face_families
        .extend(std::mem::take(&mut from.face_families));
    for mut loss in std::mem::take(&mut from.report.losses) {
        if cadmpeg_ir::unknown::part::gives_up(&loss.code)
            || cadmpeg_ir::unknown::part::needs(&loss).is_some()
        {
            cadmpeg_ir::unknown::part::rescope_give_up(&mut loss, |id| Ok(renamed(id)))?;
        } else {
            let Some(stated) = loss_of_file(loss) else {
                continue;
            };
            loss = stated;
        }
        into.report.losses.push(loss);
    }
    for mut part in std::mem::take(&mut from.given_up) {
        part.rename_released(ctx, renamed)?;
        into.given_up.push(part);
    }
    Ok(Ok(()))
}

#[cfg(test)]
mod tests {
    use super::pass_or_limit;
    use cadmpeg_core::CodecError;

    #[test]
    fn pass_or_limit_reports_non_limit_errors_and_propagates_limits() {
        let mut refusal = crate::nurbs::LaneRefusals::new();
        assert!(pass_or_limit::<()>(
            Err(CodecError::malformed("attach failed")),
            &mut refusal,
            "standard attach",
        )
        .is_none());
        let notes = refusal.take_notes();
        let [note] = notes.as_slice() else {
            panic!("expected one route-fell-through note, got {notes:?}");
        };
        assert_eq!(
            note.code,
            crate::loss::CatiaLossCode::SourceRouteFellThrough.kind()
        );
        assert!(note.message.contains("standard attach"));

        let limit = crate::test_support::with_retained_limit(7, |ctx| {
            ctx.retain_bytes(10, "catia_test_limit")
        });
        assert!(matches!(
            pass_or_limit(limit, &mut refusal, "standard attach"),
            Some(Err(CodecError::ResourceLimit(_)))
        ));
    }
}
