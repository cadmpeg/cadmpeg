// SPDX-License-Identifier: Apache-2.0
//! The digests of the document that a decode records for a patch, and the
//! patch compares.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::document_digest::canonical_json_sha256;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::hash::sha256_hex;
use cadmpeg_ir::source_fidelity::CodecDigests;

use super::{materials, metadata_attributes};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LocalDigest {
    Brep,
    /// The linear tolerance, which the BODY records of a patched partition
    /// keep (`parasolid.md` §4).
    LinearTolerance,
    Pmi,
    Swobjects,
    SwobjectsMaterial,
    SwobjectsMetadataIdentity,
}

impl LocalDigest {
    pub(crate) const ALL: [Self; 6] = [
        Self::Brep,
        Self::LinearTolerance,
        Self::Pmi,
        Self::Swobjects,
        Self::SwobjectsMaterial,
        Self::SwobjectsMetadataIdentity,
    ];

    pub(crate) fn key(self) -> NonBlankString {
        match self {
            Self::Brep => nonblank_literal!("brep_local_sha256"),
            Self::LinearTolerance => nonblank_literal!("sldprt_linear_tolerance_local_sha256"),
            Self::Pmi => nonblank_literal!("sldprt_pmi_local_sha256"),
            Self::Swobjects => nonblank_literal!("sldprt_swobjects_local_sha256"),
            Self::SwobjectsMaterial => nonblank_literal!("sldprt_swobjects_material_local_sha256"),
            Self::SwobjectsMetadataIdentity => {
                nonblank_literal!("sldprt_swobjects_metadata_identity_local_sha256")
            }
        }
    }

    pub(crate) fn of(self, ctx: &DecodeContext<'_>, ir: &CadIr) -> Result<String, CodecError> {
        let attributes = || {
            metadata_attributes(ir)
                .into_iter()
                .filter(|attribute| attribute.name != "source_linear_unit_code")
        };
        let materials = || materials::swobjects_materials(ir).digest_view();
        Ok(match self {
            Self::Brep => return brep_local_sha256(ctx, ir),
            Self::LinearTolerance => canonical_json_sha256(ctx, &ir.tolerances.linear),
            Self::Pmi => {
                let supplied = ir
                    .model
                    .pmi
                    .iter()
                    .filter(|pmi| crate::swift::supplies(pmi))
                    .collect::<Vec<_>>();
                // Saved CADIR files hold the digest of the compact form.
                let bytes = json::to_vec(&supplied).map_err(|error| {
                    CodecError::malformed(format_args!("cannot hash SLDPRT PMI: {error}"))
                })?;
                return Ok(sha256_hex(&bytes));
            }
            Self::Swobjects => {
                canonical_json_sha256(ctx, &(attributes().collect::<Vec<_>>(), materials()))
            }
            Self::SwobjectsMaterial => canonical_json_sha256(ctx, &materials()),
            Self::SwobjectsMetadataIdentity => {
                let identities = attributes()
                    .map(|attribute| (&attribute.id, attribute.name.as_str()))
                    .collect::<Vec<_>>();
                canonical_json_sha256(ctx, &identities)
            }
        }?)
    }

    /// The digest that the decode recorded.
    pub(crate) fn recorded(self, digests: &CodecDigests) -> Option<&str> {
        digests.get(&self.key()).map(Sha256Digest::as_str)
    }

    /// Whether `ir` states what the decode recorded.
    pub(crate) fn matches(
        self,
        ctx: &DecodeContext<'_>,
        digests: &CodecDigests,
        ir: &CadIr,
    ) -> Result<bool, CodecError> {
        match self.recorded(digests) {
            Some(recorded) => Ok(self.of(ctx, ir)? == recorded),
            None => Ok(false),
        }
    }
}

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
    let hash = cadmpeg_ir::document_digest::canonical_json_sha256(ctx, &partition);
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
