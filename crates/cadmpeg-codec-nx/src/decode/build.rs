// SPDX-License-Identifier: Apache-2.0
//! Geometry decode delegation to the shared XT driver and NX report assembly.
//!
//! The shared `cadmpeg_parasolid::xt::driver` decodes the streams. This module
//! supplies the NX host hooks, maps the driver's ordered facts to NX loss
//! notes, and builds the NX transfer report in observation order.

use super::report::build_geometry_report;
use super::xt_host::NxXtHost;
use super::{report::GeometryReportFacts, report_untransferred_streams};
use crate::loss::{project_issue_loss, xt_loss};
use crate::native::operation::History;
use crate::scan::Scan;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::CodecError;
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_ir::codec::DecodeBody;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_parasolid::xt::driver::XtHost;

type GeometryDecode = (
    CadIr,
    DecodeBody,
    cadmpeg_ir::Annotations,
    Vec<UnknownRecord>,
    History,
    Vec<GivenUpPart>,
);

pub(super) struct RefusedCarriers {
    pub(super) given_up: Vec<GivenUpPart>,
}

pub(super) fn try_decode_geometry(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    scan: &Scan,
    dialects: &DialectLayers,
    dialect_losses: &[LossNote],
    notes: &[String],
    admitted_entities: &mut u64,
) -> Result<Result<GeometryDecode, RefusedCarriers>, CodecError> {
    let xt_streams = crate::parasolid::xt_streams(&scan.streams);
    let mut host = NxXtHost::new(token, scan, dialects, admitted_entities);
    let mut xt_host = XtHost {
        profiles: super::xt_host::NX_PROFILES,
        stream_base: 0,
        container_stream: StreamHandle::new(cadmpeg_ir::stream_name!("nx:container")),
        codec_format: cadmpeg_ir::codec_id!("nx"),
        part_codec: "nx",
        profile: &cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout,
        hooks: &mut host,
    };
    let mut decoded = match cadmpeg_parasolid::xt::driver::decode(ctx, &xt_streams, &mut xt_host)? {
        Ok(decoded) => decoded,
        Err(refused) => {
            let mut given_up = refused.given_up;
            given_up.extend(host.take_given_up());
            return Ok(Err(RefusedCarriers { given_up }));
        }
    };
    drop(xt_host);

    let carrier_losses = decoded.finish_carriers(
        ctx,
        None,
        false,
        &cadmpeg_ir::identity_namespace!("nx", "brep", "torus-sheet"),
        |loss| match loss {
            cadmpeg_parasolid::xt::driver::CarrierLoss::SupportPcurvesCleared(msg) => {
                crate::loss::NxLossCode::GeometryPcurveNotTransferred.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetUnresolved(msg) => {
                crate::loss::NxLossCode::SurfaceTorusSheetUnresolved.note(msg)
            }
            cadmpeg_parasolid::xt::driver::CarrierLoss::TorusSheetAssumed(msg) => {
                crate::loss::NxLossCode::SurfaceTorusSheetAssumed.note(msg)
            }
        },
    )?;
    let Some(model) = host.native_model() else {
        return Err(CodecError::malformed("NX native model is not extracted"));
    };
    let mut report = build_geometry_report(
        &GeometryReportFacts {
            stats: &decoded.stats,
            has_topology: !decoded.ir.geometry.faces.is_empty(),
            has_unresolved_sub_bodies: decoded.ir.geometry.bodies.len() > 1
                && !host.selection_applied(),
            unresolved_deltas: model.main_lines.unresolved(),
            tessellation_count: decoded.ir.model.tessellations.len(),
            dialect_losses,
            notes,
        },
        &decoded.ir,
    );
    report.losses.extend(carrier_losses);
    report
        .losses
        .extend(decoded.losses.primary.iter().map(xt_loss));
    for issue in &decoded.projection_issues {
        report.losses.push(project_issue_loss(issue));
    }
    report
        .losses
        .extend(decoded.losses.native.iter().map(xt_loss));
    report
        .losses
        .extend(decoded.losses.transfer.iter().map(xt_loss));
    let mut given_up = std::mem::take(&mut decoded.given_up);
    given_up.extend(host.take_given_up());
    report.losses.extend(decoded.give_up_parts(
        ctx,
        |si| xt_streams.get(si).map(|stream| stream.bytes),
        xt_loss,
        &mut given_up,
    )?);
    report.losses.extend(host.take_selection_losses());
    report.losses.extend(host.take_attach_losses());
    let external_ids: std::collections::BTreeSet<_> = decoded
        .ir
        .model
        .product_definitions
        .iter()
        .filter(|def| matches!(def.storage, cadmpeg_ir::products::Storage::External(_)))
        .map(|def| &def.id)
        .collect();
    let external_docs = external_ids.len();
    let names_other = scan.container.names_another_part() == Some(true);
    if external_docs > 0 {
        let occ_count = decoded
            .ir
            .model
            .occurrences
            .iter()
            .filter(|occ| external_ids.contains(&occ.prototype))
            .count();
        let extref_note = if names_other {
            " (EXTREFSTREAM names external part(s))"
        } else {
            ""
        };
        report.losses.push(
            crate::loss::NxLossCode::AssemblyExternalComponentsNotOpened
                .note(format!(
                    "{occ_count} occurrence(s) reference {external_docs} external document(s)\
                     {extref_note} that are not opened"
                ))
                .with_count(cadmpeg_core::decode::u64_from_index(occ_count)),
        );
    } else if names_other {
        report.losses.push(
            crate::loss::NxLossCode::AssemblyExternalComponentsNotOpened
                .note("EXTREFSTREAM names external part(s) that are not opened"),
        );
    }
    report_untransferred_streams(scan, &mut report, crate::native::TypedNative::Available);
    Ok(Ok((
        decoded.ir,
        report,
        decoded.annotations,
        decoded.unknowns,
        host.take_history(),
        given_up,
    )))
}

#[cfg(test)]
mod tests;
