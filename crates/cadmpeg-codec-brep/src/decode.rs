// SPDX-License-Identifier: Apache-2.0
//! Full exact B-rep decode for standalone Open CASCADE `BRep` files.

use std::collections::BTreeMap;

use cadmpeg_brep::{
    detect_header, parse_bytes, topology_transfer, transfer_curves, transfer_surfaces, BrepForm,
    BrepPayloadRef, TransferProfile,
};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::ExternalDocument;
use cadmpeg_ir::provenance::SourceMeta;
use cadmpeg_ir::report::decode::DecodeTransfer;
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
    let mut hex = String::with_capacity(24);
    for &byte in &digest[..12] {
        hex.push(char::from(HEX[usize::from(byte >> 4)]));
        hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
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

    let payload = parse_bytes(bytes)?;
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

    if let Some(set) = payload.shape_set() {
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
                    payload: &payload,
                };
                let mut curves = transfer_curves(ctx, payload_ref, SOURCE_OBJECT_ID, &profile)?;
                let surfaces =
                    transfer_surfaces(ctx, payload_ref, SOURCE_OBJECT_ID, &profile, &mut curves)?;
                ir.geometry.curves = curves.curves;
                ir.geometry
                    .add_procedural_curves(curves.procedural)?
                    .map_err(CodecError::malformed)?;
                ir.geometry.surfaces = surfaces.surfaces;
                ir.geometry
                    .add_procedural_surfaces(surfaces.procedural)?
                    .map_err(CodecError::malformed)?;
                // discarded-value: standalone BRep has no property occurrence bindings to retain
                let _ = topology_transfer::transfer(
                    ctx,
                    &mut ir,
                    payload_ref,
                    SOURCE_OBJECT_ID,
                    &profile,
                    &mut losses,
                )?;
            }
        }
    } else if !ctx.container_only() {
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
    let source_fidelity = SourceFidelity::for_root(root);
    let geometry_transferred = !ir.geometry.bodies.is_empty()
        || !ir.geometry.faces.is_empty()
        || !ir.model.tessellations.is_empty();
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), geometry_transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}
