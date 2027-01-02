// SPDX-License-Identifier: Apache-2.0
//! Conversion from a PSB container to [`CadIr`].
//!
//! Decode transfers reference geometry, display meshes, features, sketches,
//! and supported native, extrusion, revolution, and circular B-rep routes.
//! Source metadata records the namespace census, units, and layout identity.
//! Preserved native records and geometry sections retain unresolved source
//! geometry. The report states geometry and topology losses for withheld data.

use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::unknown::part::{DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ExternalDocument;

use crate::container;

pub(crate) mod analytic;
mod appearance;
mod assembly;
mod build;
mod coverage;
mod curve_expressions;
mod drawing;
mod expanded;
mod feature_history;
mod feature_record;
mod holes;
mod metadata;
mod native;
mod native_records;
mod operation;
mod parameter;
pub(crate) mod pmi;
mod producer_index;
mod quadratic;
mod records;
mod section;
mod sketch;
mod sketch_ids;
mod sketch_transfer;
mod source_carriers;
mod surfaces;
mod sweep;
mod uniqueness;

use crate::decode::build::ir::{build_container_ir, build_ir, BuiltIr};
use crate::decode::build::report::build_report;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub(crate) fn with_service_context<T>(run: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[0],
        &cadmpeg_core::decode::DecodePolicy::service(),
        run,
    )
}

pub(crate) fn decode(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    root: View<'_>,
) -> Result<Decoded, CodecError> {
    let mut scan = container::scan_bytes(ctx, root.window())?;
    surfaces::cap_envelopes::withhold_unresolved_cap_envelopes(ctx, &mut scan)?;
    surfaces::cone_origins::withhold_unresolved_cone_origins(ctx, &mut scan)?;
    scan.plane_candidates = crate::plane::PlaneCandidateMemo::on();
    scan.surface_arrays = crate::surface::SurfaceArrayMemo::on();
    let classification = crate::dialect::classify(&scan)?;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(scan.framing.sections.len()),
        "admit Creo sections",
    )?;
    let BuiltIr {
        mut ir,
        annotations,
        unknowns,
        coverage,
        brep_diagnostics,
        transferred_geometry,
        transfer_losses,
        mut given_up,
    } = if ctx.container_only() {
        build_container_ir(ctx, token, &scan, &classification)?
    } else {
        build_ir(ctx, token, &scan, &classification)?
    };
    let mut body = build_report(
        &scan,
        &classification,
        &ir,
        coverage,
        &brep_diagnostics,
        transferred_geometry,
        ctx.container_only(),
    )?;
    body.losses.extend(transfer_losses);
    if let Some(definition) =
        ir.state_root_definition(ctx, root_definition_id()?, ExternalDocument::default())?
    {
        if let Some(length) = scan
            .framing
            .principal_unit
            .and_then(crate::legacy::PrincipalUnitSystem::length_unit)
        {
            definition
                .units
                .get_or_insert_with(|| cadmpeg_ir::design::units::UnitSystem::new(length))
                .length = length;
        }
        if crate::decode::assembly::declares_assembly(&scan.framing.version_line) {
            definition
                .kind
                .get_or_insert(cadmpeg_ir::products::ProductDefinitionKind::Assembly);
        } else if !crate::drawing::declares_drawing(&scan.framing.version_line) {
            definition
                .kind
                .get_or_insert(cadmpeg_ir::products::ProductDefinitionKind::Part);
        }
        let (general_tolerance, unstated) = crate::general_tolerance::state(
            scan.framing.general_tolerance.as_ref(),
            scan.framing
                .principal_unit
                .and_then(crate::legacy::PrincipalUnitSystem::length_scale_mm),
        );
        definition.general_tolerance = general_tolerance;
        body.losses.extend(unstated);
        let root = definition.id.clone();
        ir.display_unresolved_meshes(&root);
    }
    let mut source_fidelity = cadmpeg_ir::SourceFidelity::for_root(root);
    source_fidelity.annotations = annotations;
    source_fidelity.attach_native_unknown_records(&mut ir, "creo", unknowns, ctx)?;
    given_up.extend(build::report_coverage::give_up_unread_section_rows(
        ctx, &scan,
    )?);
    for expansion in &scan.framing.expansion_losses {
        given_up.push(give_up_unexpanded_section(ctx, &scan, expansion)?);
    }
    for failure in &scan.framing.part_failures {
        given_up.push(give_up_section_failure(ctx, &scan, failure)?);
    }
    GivenUpPart::commit_all(
        given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    crate::loss::name_held_records(&ir, &mut body.losses);
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn root_definition_id() -> Result<ProductDefinitionId, CodecError> {
    crate::identity::compose_checked(&crate::identity::MODEL_PRODUCT_DEFINITION, "root")
}

fn root_definition<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir mut CadIr,
) -> Result<&'ir mut ProductDefinition, CodecError> {
    ir.root_definition(ctx, root_definition_id()?, ExternalDocument::default())
}

fn give_up_unexpanded_section(
    ctx: &DecodeContext<'_>,
    scan: &container::ContainerScan<'_>,
    expansion: &crate::compress::SectionExpansionLoss,
) -> Result<GivenUpPart, CodecError> {
    let bytes = scan
        .framing
        .sections
        .iter()
        .find(|section| section.offset() == expansion.section_offset)
        .and_then(|section| container::section_region(&scan.framing.data, section))
        .ok_or_else(|| CodecError::malformed("an unexpanded Creo section has no stored region"))?;
    let section = crate::identity::compose_checked::<cadmpeg_ir::ids::UnknownId>(
        &cadmpeg_ir::identity_namespace!("creo", "compressed", "section"),
        expansion.section_offset,
    )?;
    let part = Part::at(
        "creo",
        "compressed-section",
        cadmpeg_core::decode::u64_from_index(expansion.section_offset),
        bytes,
        [ArenaClass::Model, ArenaClass::Design],
    )
    .contained_in(cadmpeg_ir::ids::Identity::from(section))
    .digest_only();
    let why = format!(
        "{}: {}",
        crate::loss::CreoLossCode::CompressedSectionUnexpanded.kind(),
        expansion.message
    );
    ctx.give_up_part(part, expansion.cause, expansion.cause.error(why))
}

fn give_up_section_failure(
    ctx: &DecodeContext<'_>,
    scan: &container::ContainerScan<'_>,
    failure: &container::SectionPartFailure,
) -> Result<GivenUpPart, CodecError> {
    let bytes = scan
        .framing
        .data
        .get(failure.section_offset..failure.section_end)
        .unwrap_or_default();
    let part = Part::at(
        "creo",
        failure.kind,
        cadmpeg_core::decode::u64_from_index(failure.section_offset),
        bytes,
        [ArenaClass::Model, ArenaClass::Design],
    )
    .digest_only();
    let why = format!(
        "{}: {}",
        crate::loss::CreoLossCode::ContainerCensus.kind(),
        failure.message
    );
    ctx.give_up_part(part, failure.cause, failure.cause.error(why))
}
