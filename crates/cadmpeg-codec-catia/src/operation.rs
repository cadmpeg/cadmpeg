// SPDX-License-Identifier: Apache-2.0
//! The operation of a feature, as the decoder reads it.
//!
//! Each operand has a field of its role. The design operation is built from
//! this record. [`Operation::arena`] is the copy the feature arena still
//! carries for the writers that read it.

use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::options::BooleanOp;
use cadmpeg_ir::features::{FeatureId, PrincipalPlane};
use cadmpeg_ir::sketches::SketchId;

mod arena;

/// A feature's operation and the identity the feature arena shares.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Record {
    pub(crate) id: FeatureId,
    pub(crate) native_ref: Option<String>,
    pub(crate) operation: Operation,
}

/// The body a Boolean absorbs, when that body is read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ToolBody {
    /// The tool container's object record: the pick's name.
    pub(crate) object_record: String,
    /// The design identity of that container.
    pub(crate) container: ContainerId,
}

/// One feature's operation. An operand the decoder does not read is absent
/// (`tool: None`) or is the feature's `unstated` mark, not a guessed value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Operation {
    /// The feature owns `sketch`. The sketch's entities are stored and not read.
    Sketch { sketch: SketchId },
    /// An origin plane, coincident with one principal plane.
    Principal { plane: PrincipalPlane },
    /// A plane whose construction is stored and not read.
    ReferencePlane,
    /// A Boolean. The target is the body the feature sits in, which this
    /// record does not name. `tool` is the body it absorbs; `None` where that
    /// body is stored and not read.
    Combine {
        op: BooleanOp,
        tool: Option<ToolBody>,
    },
    /// A class whose family is known and whose operands are not read.
    Family { family: OperationFamily },
    /// A class with no known family. The file does not establish an operand.
    Native { class: String },
    /// A member whose record is not read.
    Unread,
}

impl Operation {
    /// The feature is marked where a stored operand is not read. A target
    /// stated as an unread pick is not such an operand, and a class with no
    /// family does not establish one.
    pub(crate) fn unread_operand(&self) -> bool {
        match self {
            Self::Sketch { .. }
            | Self::ReferencePlane
            | Self::Family { .. }
            | Self::Unread
            | Self::Combine { tool: None, .. } => true,
            Self::Principal { .. } | Self::Native { .. } | Self::Combine { tool: Some(_), .. } => {
                false
            }
        }
    }
}
