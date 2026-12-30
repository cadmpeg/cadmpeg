// SPDX-License-Identifier: Apache-2.0
//! Stable loss vocabulary for standalone Siemens JT decoding.
//!
//! Every fallback, assumption, and drop the decoder reports carries a stable
//! machine-readable code from [`JtLossCode`]. [`JtLossCode::note`] is the
//! single construction path for a decode-time [`LossNote`] in this crate.

use cadmpeg_ir::report::loss::NamespacedLossKind;
use cadmpeg_ir::report::loss::{LossKind, LossNamespace, LossNote, LossTaxonomy};
use cadmpeg_ir::report::Severity;

const NAMESPACE: LossNamespace<'static> = cadmpeg_ir::loss_namespace!("jt");

cadmpeg_ir::loss_codes! {
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum JtLossCode {
    /// Duplicate TOC entry referencing an already-indexed segment was omitted.
    ContainerDuplicateTocEntry,
    /// A segment header disagreed with its table-of-contents entry.
    ContainerSegmentHeaderMismatch,
    /// A segment declared an unsupported compression flag or algorithm.
    ContainerSegmentCompressionUnsupported,
    /// A compressed segment payload failed ZLIB or LZMA decompression.
    ContainerSegmentDecompressFailed,
    /// A non-LSG, non-shape data segment type was not decoded.
    ContainerSegmentUndecoded,
    /// A type-17 XT B-Rep (Parasolid) segment was not decoded.
    ContainerXtBrepUndecoded,
    /// No readable type-1 logical scene-graph segment was present.
    SceneLsgMissing,
    /// The logical scene-graph element sequence or property table was malformed.
    SceneLsgMalformed,
    /// One or more LSG node or attribute elements were not projected.
    SceneElementUndecoded,
    /// Coarser alternate children of a Range-LOD or LOD node were omitted.
    SceneCoarserLodOmitted,
    /// A cycle in the logical scene graph was stopped before infinite recursion.
    SceneGraphCycle,
    /// The scene-graph traversal reached its bounded visit limit.
    SceneWalkBounded,
    /// An external partition file was recorded as an unresolved external link.
    SceneExternalPartitionUnresolved,
    /// A geometric transform attribute failed validation and was ignored.
    SceneTransformInvalid,
    /// A material attribute failed validation and was ignored.
    SceneMaterialInvalid,
    /// A shape-LOD segment or element could not be decoded into a mesh.
    GeometryShapeLodUndecoded,
    /// An arithmetic-coded `Int32CDP2` lane hit its per-packet work bound.
    GeometryArithmeticLaneBounded,
    /// Decoded geometry consists solely of tessellated meshes with no exact B-rep.
    GeometryTessellationOnly,
    /// The file did not state its measurement unit; metres were assumed.
    DocumentUnitsAssumed,
    /// Big-endian file framing was inspected, but big-endian inner element bodies were not decoded.
    SourceBigEndianPartial,
    /// Version-specific elements in JT 8 or JT 10 were only partially decoded.
    SourceVersionPartial,
}
}

impl JtLossCode {
    #[must_use]
    const fn code(self) -> &'static str {
        match self {
            Self::ContainerDuplicateTocEntry => "container.duplicate-toc-entry",
            Self::ContainerSegmentHeaderMismatch => "container.segment-header-mismatch",
            Self::ContainerSegmentCompressionUnsupported => {
                "container.segment-compression-unsupported"
            }
            Self::ContainerSegmentDecompressFailed => "container.segment-decompress-failed",
            Self::ContainerSegmentUndecoded => "container.segment-undecoded",
            Self::ContainerXtBrepUndecoded => "container.xt-brep-undecoded",
            Self::SceneLsgMissing => "scene.lsg-missing",
            Self::SceneLsgMalformed => "scene.lsg-malformed",
            Self::SceneElementUndecoded => "scene.element-undecoded",
            Self::SceneCoarserLodOmitted => "scene.coarser-lod-omitted",
            Self::SceneGraphCycle => "scene.graph-cycle",
            Self::SceneWalkBounded => "scene.walk-bounded",
            Self::SceneExternalPartitionUnresolved => "scene.external-partition-unresolved",
            Self::SceneTransformInvalid => "scene.transform-invalid",
            Self::SceneMaterialInvalid => "scene.material-invalid",
            Self::GeometryShapeLodUndecoded => "geometry.shape-lod-undecoded",
            Self::GeometryArithmeticLaneBounded => "geometry.arithmetic-lane-bounded",
            Self::GeometryTessellationOnly => "geometry.tessellation-only",
            Self::DocumentUnitsAssumed => "document.units-assumed",
            Self::SourceBigEndianPartial => "source.big-endian-partial",
            Self::SourceVersionPartial => "source.version-partial",
        }
    }

    #[must_use]
    const fn severity(self) -> Severity {
        match self {
            Self::ContainerDuplicateTocEntry
            | Self::SceneElementUndecoded
            | Self::SceneCoarserLodOmitted
            | Self::SceneExternalPartitionUnresolved
            | Self::GeometryTessellationOnly
            | Self::DocumentUnitsAssumed
            | Self::SourceVersionPartial => Severity::Info,
            Self::ContainerSegmentHeaderMismatch
            | Self::ContainerSegmentCompressionUnsupported
            | Self::ContainerSegmentDecompressFailed
            | Self::ContainerSegmentUndecoded
            | Self::ContainerXtBrepUndecoded
            | Self::SceneLsgMissing
            | Self::SceneLsgMalformed
            | Self::SceneGraphCycle
            | Self::SceneWalkBounded
            | Self::SceneTransformInvalid
            | Self::SceneMaterialInvalid
            | Self::GeometryShapeLodUndecoded
            | Self::GeometryArithmeticLaneBounded
            | Self::SourceBigEndianPartial => Severity::Warning,
        }
    }

    #[must_use]
    const fn taxonomy(self) -> LossTaxonomy {
        match self {
            Self::ContainerDuplicateTocEntry
            | Self::ContainerSegmentHeaderMismatch
            | Self::ContainerSegmentCompressionUnsupported
            | Self::ContainerSegmentDecompressFailed
            | Self::ContainerSegmentUndecoded
            | Self::SceneLsgMissing
            | Self::SceneLsgMalformed
            | Self::SceneElementUndecoded
            | Self::SceneCoarserLodOmitted
            | Self::SceneGraphCycle
            | Self::SceneWalkBounded
            | Self::SceneExternalPartitionUnresolved
            | Self::SceneTransformInvalid
            | Self::SceneMaterialInvalid
            | Self::SourceBigEndianPartial
            | Self::SourceVersionPartial => LossTaxonomy::ObjectRecordsUntransferred,
            Self::ContainerXtBrepUndecoded
            | Self::GeometryShapeLodUndecoded
            | Self::GeometryArithmeticLaneBounded
            | Self::GeometryTessellationOnly => LossTaxonomy::GeometryNotTransferred,
            Self::DocumentUnitsAssumed => LossTaxonomy::DecodeDiagnostic,
        }
    }

    /// Constructs a [`LossNote`] with the stable code, severity, and taxonomy of `self`.
    #[must_use]
    pub(crate) fn note(self, message: impl Into<String>) -> LossNote {
        let kind = LossKind::Namespaced(NamespacedLossKind::new(
            NAMESPACE,
            self.code(),
            self.taxonomy(),
        ));
        LossNote::new(kind, message).with_severity(self.severity())
    }

    /// Returns the full namespaced loss code (`jt/...`).
    #[cfg(test)]
    #[must_use]
    pub(crate) fn full_code(self) -> String {
        format!("{}/{}", NAMESPACE.as_str(), self.code())
    }
}

#[cfg(test)]
mod tests {
    use super::JtLossCode;
    use std::collections::BTreeSet;

    #[test]
    fn loss_codes_are_unique_and_well_formed() {
        let mut seen = BTreeSet::new();
        for &code in JtLossCode::ALL {
            let full = code.full_code();
            assert!(full.starts_with("jt/"), "unexpected prefix: {full}");
            assert!(
                full.contains('.'),
                "loss code must have family.detail shape: {full}"
            );
            assert!(seen.insert(full.clone()), "duplicate loss code: {full}");
            let note = code.note("test");
            assert_eq!(note.code.to_string(), full);
        }
    }
}
