// SPDX-License-Identifier: Apache-2.0
//! Full exact B-rep decode for standalone Open CASCADE `BRep` files.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_brep::{
    detect_header, parse_bytes, topology_transfer, transfer_curves, transfer_surfaces, BrepForm,
    BrepPayloadRef, TransferProfile,
};
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::ExternalDocument;
use cadmpeg_ir::SourceMeta;
use cadmpeg_ir::{CadIr, SourceFidelity, SourceObjectAssociation};
use sha2::{Digest, Sha256};

use crate::dialect::classify;
use crate::loss::{from_brep_loss, BrepLossCode};

const PAYLOAD_ID: &str = "brep:native:shape#root";
const SOURCE_OBJECT_ID: &str = "brep:native:object#root";

fn model_id(kind: &str, parent: &str, child: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(b"brep\0");
    hasher.update(kind.as_bytes());
    hasher.update(b"\0");
    hasher.update(parent.as_bytes());
    hasher.update(b"\0");
    hasher.update(child.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::new();
    for &byte in digest.get(..12).into_iter().flatten() {
        if let Some(&hi) = HEX.get(usize::from(byte >> 4)) {
            hex.push(char::from(hi));
        }
        if let Some(&lo) = HEX.get(usize::from(byte & 0x0f)) {
            hex.push(char::from(lo));
        }
    }
    format!("brep:model:{kind}#{hex}")
}

fn source_association(object_id: &str) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation::new(
        cadmpeg_ir::codec_id!("brep"),
        NonBlankString::new(object_id.to_owned())
            .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let bytes = root.window();
    let Some(header) = detect_header(bytes) else {
        return Err(CodecError::WrongFormat(
            "not an Open CASCADE BRep file".to_owned(),
        ));
    };
    let dialect = classify(header);
    let form_label = match header.form {
        BrepForm::Text => "text",
        BrepForm::Binary => "binary",
    };

    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    attributes.insert(
        cadmpeg_core::nonblank_const!("brep.form"),
        form_label.to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("brep.topology_version"),
        header.topology_version.to_string(),
    );

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let mut given_up = Vec::new();

    let payload = match ctx.run_part(|| parse_bytes(bytes))? {
        Ok(payload) => Some(payload),
        Err(error) => {
            given_up.push(ctx.give_up_part(
                Part::new("brep", "shape-payload", root, [ArenaClass::Model]).digest_only(),
                Cause::Unreadable,
                error,
            )?);
            None
        }
    };

    if let Some(set) = payload.as_ref().and_then(|payload| payload.shape_set()) {
        let counts = set.section_counts();
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.locations"),
            counts.locations.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.curve2ds"),
            counts.curve2ds.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.curves"),
            counts.curves.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.polygons3d"),
            counts.polygons3d.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.polygons_on_triangulations"),
            counts.polygons_on_triangulations.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.surfaces"),
            counts.surfaces.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.triangulations"),
            counts.triangulations.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.tshapes"),
            counts.tshapes.to_string(),
        );
        attributes.insert(
            cadmpeg_core::nonblank_const!("brep.roots"),
            counts.roots.to_string(),
        );

        if !ctx.container_only() {
            if counts.roots == 0 {
                losses.push(
                    BrepLossCode::DocumentEmpty
                        .note("Open CASCADE BRep stream contains no root shape records"),
                );
            } else {
                losses.push(BrepLossCode::DocumentUnitsAssumed.note(
                    "Open CASCADE BRep files state no measurement unit; millimeters are assumed",
                ));
                let profile = TransferProfile {
                    model_id,
                    association: source_association,
                    empty_shell_message: "BRep shell has no faces and no wire edges",
                    curve_nesting_label: "BRep curve transfer nesting",
                    surface_nesting_label: "BRep surface transfer nesting",
                    make_loss: &from_brep_loss,
                };
                let payload_ref = BrepPayloadRef {
                    id: PAYLOAD_ID,
                    property: PAYLOAD_ID,
                    payload: payload
                        .as_ref()
                        .ok_or_else(|| CodecError::malformed("BRep payload missing after parse"))?,
                };
                let mut curves = match ctx
                    .run_part(|| transfer_curves(ctx, payload_ref, SOURCE_OBJECT_ID, &profile))?
                {
                    Ok(curves) => curves,
                    Err(error) => {
                        given_up.push(ctx.give_up_part(
                            Part::new("brep", "curves", root, [ArenaClass::Model]).digest_only(),
                            Cause::Unreadable,
                            error,
                        )?);
                        cadmpeg_brep::CurveTransfer::default()
                    }
                };
                let surfaces = match ctx.run_part(|| {
                    transfer_surfaces(ctx, payload_ref, SOURCE_OBJECT_ID, &profile, &mut curves)
                })? {
                    Ok(surfaces) => surfaces,
                    Err(error) => {
                        given_up.push(ctx.give_up_part(
                            Part::new("brep", "surfaces", root, [ArenaClass::Model]).digest_only(),
                            Cause::Unreadable,
                            error,
                        )?);
                        cadmpeg_brep::SurfaceTransfer::default()
                    }
                };
                ir.geometry.curves = curves.curves;
                ir.geometry
                    .add_procedural_batch(curves.procedural)?
                    .map_err(CodecError::malformed)?;
                ir.geometry.surfaces = surfaces.surfaces;
                ir.geometry
                    .add_procedural_batch(surfaces.procedural)?
                    .map_err(CodecError::malformed)?;
                if let Err(error) = ctx.run_part(|| {
                    // discarded-value: standalone BRep has no property occurrence bindings to retain
                    let _ = topology_transfer::transfer(
                        ctx,
                        &mut ir,
                        payload_ref,
                        SOURCE_OBJECT_ID,
                        &profile,
                        &mut losses,
                    )?;
                    Ok::<(), CodecError>(())
                })? {
                    given_up.push(ctx.give_up_part(
                        Part::new("brep", "topology", root, [ArenaClass::Model]).digest_only(),
                        Cause::Unreadable,
                        error,
                    )?);
                }
            }
        }
    } else if payload.is_some() && !ctx.container_only() {
        losses.push(BrepLossCode::DocumentEmpty.note("Open CASCADE BRep stream is empty"));
    }

    // discarded-value: state_root_definition returns the root handle after assigning bodies
    let _ = ir.state_root_definition(
        ctx,
        ProductDefinitionId::mint(model_id("product", PAYLOAD_ID, "root"))
            .map_err(CodecError::malformed)?,
        ExternalDocument::default(),
    )?;

    ir.source = Some(SourceMeta::classified(
        DialectLayers::of(dialect),
        attributes,
    ));
    let mut source_fidelity = SourceFidelity::for_root(root);
    GivenUpPart::commit_all(given_up, ctx, &mut ir, &mut source_fidelity, &mut losses)?;
    let geometry_transferred = ir.has_transferred_geometry();
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
