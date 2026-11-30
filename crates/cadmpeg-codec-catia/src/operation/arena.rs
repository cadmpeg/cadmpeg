// SPDX-License-Identifier: Apache-2.0
//! The copy of an operation that the feature arena holds. Conversion reads
//! it; `design` does not.

use cadmpeg_ir::features::{FeatureOperation, SketchFeatureBinding, UnresolvedFamily};

use super::Operation;

impl Operation {
    /// The feature arena's copy. An operation the arena does not carry has
    /// none: the tree still states it, and no v10 feature is added for it.
    pub(crate) fn arena(&self) -> Option<FeatureOperation> {
        Some(match self {
            Self::Sketch { sketch } => FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch.clone())),
            },
            Self::Principal { plane } => FeatureOperation::DatumPrincipalPlane { plane: *plane },
            Self::ReferencePlane => FeatureOperation::Unresolved {
                family: UnresolvedFamily::DatumPlane,
            },
            Self::Combine { .. } | Self::Family { .. } | Self::Native { .. } | Self::Unread => {
                return None
            }
        })
    }
}
