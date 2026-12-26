// SPDX-License-Identifier: Apache-2.0
//! Detection and reading of the mesh formats.

mod collada;
mod gltf;
mod obj;
mod off;
mod ply;
mod stl;
mod threemf;

use cadmpeg_container::PackageEvidence;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;

use crate::dialect::MeshFormat;
use crate::loss::MeshLossCode;
use crate::mesh::Mesh;

const TEXT_PROBE_BYTES: usize = 4096;
// resource-cap: MAX_NESTING = 2
const MAX_NESTING: usize = 64;

/// The meshes of a file, with the dialect that the file states.
pub(crate) struct ReadFile {
    pub(crate) dialect: DialectId,
    pub(crate) meshes: Vec<Mesh>,
    pub(crate) losses: Vec<LossNote>,
}

impl ReadFile {
    fn new(dialect: DialectId) -> Self {
        Self {
            dialect,
            meshes: Vec::new(),
            losses: Vec::new(),
        }
    }

    fn assume_millimetres(&mut self, format: &str) {
        self.losses
            .push(MeshLossCode::SourceUnitAssumed.note(format!(
                "{format} states no unit; the coordinates are read as millimetres"
            )));
    }
}

pub(crate) fn read(
    format: MeshFormat,
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ReadFile, CodecError> {
    let bytes = root.window();
    let mut file = match format {
        MeshFormat::Stl => stl::read(bytes),
        MeshFormat::Obj => obj::read(bytes),
        MeshFormat::ThreeMf => threemf::read(ctx, root),
        MeshFormat::Ply => ply::read(bytes),
        MeshFormat::Off => off::read(bytes),
        MeshFormat::Gltf => gltf::read(ctx, bytes),
        MeshFormat::Collada => collada::read(ctx, bytes),
    }?;
    let mut skipped = 0;
    for mesh in &mut file.meshes {
        skipped += mesh.drop_invalid();
        mesh.weld_equal();
    }
    if skipped > 0 {
        file.losses
            .push(MeshLossCode::SourceFacetSkipped.note(format!(
                "{skipped} facet(s) name an absent or non-finite vertex and are not transferred"
            )));
    }
    file.meshes.retain(|mesh| !mesh.triangles.is_empty());
    Ok(file)
}

pub(crate) fn confidence(
    format: MeshFormat,
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    whole: bool,
) -> Result<Confidence, CodecError> {
    Ok(match format {
        MeshFormat::Stl => stl::confidence(bytes, whole),
        MeshFormat::Obj => obj::confidence(probe(bytes)),
        MeshFormat::ThreeMf => {
            match PackageEvidence::read(ctx, bytes, threemf::is_model_name, |start| {
                probe(start).windows(6).any(|window| window == b"<model")
            })? {
                PackageEvidence::Signed => Confidence::High,
                PackageEvidence::Named | PackageEvidence::Listed => Confidence::Medium,
                PackageEvidence::Zip => Confidence::Low,
                PackageEvidence::None => Confidence::No,
            }
        }
        MeshFormat::Ply if bytes.starts_with(b"ply\n") || bytes.starts_with(b"ply\r") => {
            Confidence::High
        }
        MeshFormat::Ply => Confidence::No,
        MeshFormat::Off => off::confidence(probe(bytes)),
        MeshFormat::Gltf => gltf::confidence(bytes),
        MeshFormat::Collada if probe(bytes).windows(8).any(|window| window == b"<COLLADA") => {
            Confidence::High
        }
        MeshFormat::Collada => Confidence::No,
    })
}

pub(crate) fn is_package(format: MeshFormat, members: &[&str]) -> bool {
    format == MeshFormat::ThreeMf && members.iter().any(|name| threemf::is_model_name(name))
}

fn probe(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.len().min(TEXT_PROBE_BYTES)]
}

fn number(token: Option<&str>) -> Option<f64> {
    token?.parse().ok()
}

fn point<'t>(tokens: &mut impl Iterator<Item = &'t str>) -> Option<cadmpeg_ir::math::Point3> {
    Some(cadmpeg_ir::math::Point3::new(
        number(tokens.next())?,
        number(tokens.next())?,
        number(tokens.next())?,
    ))
}

fn stated_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

fn malformed(message: impl std::fmt::Display) -> CodecError {
    CodecError::Malformed(message.to_string())
}
