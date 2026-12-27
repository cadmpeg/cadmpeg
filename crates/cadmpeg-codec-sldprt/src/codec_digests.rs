// SPDX-License-Identifier: Apache-2.0
//! The codec digests (§3.1, Rule B) the SLDPRT decoder records for its patch
//! path, and the writer's lookup of them. `docs/formats/sldprt.md` §12 lists
//! the keys.
//!
//! The decode stages record each digest among the source attributes of the
//! document they build; the decode moves them into the sidecar before it
//! returns, so the document holds none.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::Decoded;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::source_fidelity::CodecDigests;
use cadmpeg_ir::CadIr;

pub(crate) const KEYS: [&str; 6] = [
    "brep_local_sha256",
    crate::codec_digests::LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::PMI_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE,
    crate::codec_digests::SWOBJECTS_METADATA_IDENTITY_LOCAL_DIGEST_ATTRIBUTE,
];

pub(crate) fn move_to_sidecar(decoded: &mut Decoded) -> Result<(), CodecError> {
    let digests = take(&mut decoded.ir)?;
    decoded.source_fidelity.codec_digests.extend(digests);
    Ok(())
}

fn take(ir: &mut CadIr) -> Result<CodecDigests, CodecError> {
    let mut digests = CodecDigests::new();
    let Some(source) = ir.source.as_mut() else {
        return Ok(digests);
    };
    for key in KEYS {
        if let Some((key, value)) = source.attributes.remove_entry(key) {
            let digest = sha256(&key, value)?;
            digests.insert(key, digest);
        }
    }
    Ok(digests)
}

fn sha256(key: &NonBlankString, value: String) -> Result<Sha256Digest, CodecError> {
    Sha256Digest::try_from(value).map_err(|_| {
        CodecError::malformed(format_args!(
            "SLDPRT codec digest {key} is no SHA-256 digest"
        ))
    })
}

pub(crate) fn baseline<'a>(digests: &'a CodecDigests, key: &str) -> Option<&'a str> {
    digests.get(key).map(Sha256Digest::as_str)
}

pub(crate) const SWOBJECTS_LOCAL_DIGEST_ATTRIBUTE: &str = "sldprt_swobjects_local_sha256";

pub(crate) const SWOBJECTS_MATERIAL_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_swobjects_material_local_sha256";

pub(crate) const SWOBJECTS_METADATA_IDENTITY_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_swobjects_metadata_identity_local_sha256";

pub(crate) const PMI_LOCAL_DIGEST_ATTRIBUTE: &str = "sldprt_pmi_local_sha256";

pub(crate) const LINEAR_TOLERANCE_LOCAL_DIGEST_ATTRIBUTE: &str =
    "sldprt_linear_tolerance_local_sha256";

pub(crate) fn brep_local_sha256(ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<String, CodecError> {
    brep_digest(ctx, ir.tolerances, &mut ir.geometry.clone(), &ir.model)
}

pub(crate) fn brep_digest(
    ctx: &DecodeContext<'_>,
    tolerances: cadmpeg_ir::units::Tolerances,
    geometry: &mut cadmpeg_ir::document::Topology,
    model: &cadmpeg_ir::document::Model,
) -> Result<String, CodecError> {
    let mut partition = CadIr::empty();
    partition.tolerances = tolerances;
    partition.model.appearance_bindings = model
        .appearance_bindings
        .iter()
        .filter(|binding| matches!(binding.target.entity, AppearanceTarget::Face(_)))
        .cloned()
        .collect();
    let used = partition
        .model
        .appearance_bindings
        .iter()
        .map(|binding| &binding.appearance)
        .collect::<std::collections::HashSet<_>>();
    let appearances = model
        .appearances
        .iter()
        .filter(|appearance| used.contains(&appearance.id))
        .cloned()
        .collect();
    partition.model.appearances = appearances;
    exchange_digest_arenas(&mut partition.geometry, geometry);
    let display = partition
        .geometry
        .bodies
        .iter_mut()
        .map(|body| (body.name.take(), body.color.take()))
        .collect::<Vec<_>>();
    let hash = cadmpeg_ir::hash::canonical_json_sha256(ctx, &partition);
    for (body, (name, color)) in partition.geometry.bodies.iter_mut().zip(display) {
        body.name = name;
        body.color = color;
    }
    exchange_digest_arenas(&mut partition.geometry, geometry);
    Ok(hash?)
}

fn exchange_digest_arenas(
    left: &mut cadmpeg_ir::document::Topology,
    right: &mut cadmpeg_ir::document::Topology,
) {
    use std::mem::swap;

    swap(&mut left.bodies, &mut right.bodies);
    swap(&mut left.regions, &mut right.regions);
    swap(&mut left.shells, &mut right.shells);
    swap(&mut left.faces, &mut right.faces);
    swap(&mut left.loops, &mut right.loops);
    swap(&mut left.coedges, &mut right.coedges);
    swap(&mut left.edges, &mut right.edges);
    swap(&mut left.vertices, &mut right.vertices);
    swap(&mut left.points, &mut right.points);
    swap(&mut left.surfaces, &mut right.surfaces);
    swap(&mut left.curves, &mut right.curves);
    swap(&mut left.pcurves, &mut right.pcurves);
    swap(
        &mut left.procedural_surfaces,
        &mut right.procedural_surfaces,
    );
    swap(&mut left.procedural_curves, &mut right.procedural_curves);
}
