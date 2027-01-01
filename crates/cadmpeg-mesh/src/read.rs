// SPDX-License-Identifier: Apache-2.0
//! The meshes of a read file, and the text helpers of the readers.

use cadmpeg_core::dialect::DialectId;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::MeshLossCode;
use crate::mesh::Mesh;

const TEXT_PROBE_BYTES: usize = 4096;
/// The deepest nesting of scene nodes or components that a reader follows.
// resource-cap: MAX_NESTING = 2
pub const MAX_NESTING: usize = 64;

/// The meshes of a file, with the dialect that the file states.
#[derive(Debug)]
pub struct ReadFile {
    /// The dialect that the file states.
    pub dialect: DialectId,
    /// The meshes in file order.
    pub meshes: Vec<Mesh>,
    /// The losses of the read.
    pub losses: Vec<LossNote>,
}

impl ReadFile {
    /// A file of `dialect` without a mesh.
    #[must_use]
    pub fn new(dialect: DialectId) -> Self {
        Self {
            dialect,
            meshes: Vec::new(),
            losses: Vec::new(),
        }
    }

    /// Reports that `format` states no unit.
    pub fn assume_millimetres(&mut self, format: &str) {
        self.losses
            .push(MeshLossCode::SourceUnitAssumed.note(format!(
                "{format} states no unit; the coordinates are read as millimetres"
            )));
    }

    /// Drops the facets that name no vertex, joins equal vertices, and leaves
    /// out each mesh without a triangle.
    pub(crate) fn cleaned(mut self) -> Self {
        let mut skipped = 0;
        for mesh in &mut self.meshes {
            skipped += mesh.drop_invalid();
            mesh.weld_equal();
        }
        if skipped > 0 {
            self.losses
                .push(MeshLossCode::SourceFacetSkipped.note(format!(
                    "{skipped} facet(s) name an absent or non-finite vertex and are not transferred"
                )));
        }
        self.meshes.retain(|mesh| !mesh.triangles.is_empty());
        self
    }
}

/// The start of a file, in which a reader looks for its format.
#[must_use]
pub fn probe(bytes: &[u8]) -> &[u8] {
    &bytes[..bytes.len().min(TEXT_PROBE_BYTES)]
}

/// The number that `token` states.
#[must_use]
pub fn number(token: Option<&str>) -> Option<f64> {
    token?.parse().ok()
}

/// The point that the next three tokens state.
pub fn point<'t>(tokens: &mut impl Iterator<Item = &'t str>) -> Option<Point3> {
    Some(Point3::new(
        number(tokens.next())?,
        number(tokens.next())?,
        number(tokens.next())?,
    ))
}

/// `name` without outer whitespace, or `None` where nothing is left.
#[must_use]
pub fn stated_name(name: &str) -> Option<String> {
    let name = name.trim();
    (!name.is_empty()).then(|| name.to_owned())
}

/// The refusal of a malformed file.
pub fn malformed(message: impl std::fmt::Display) -> CodecError {
    CodecError::Malformed(message.to_string())
}

#[cfg(test)]
mod tests;
