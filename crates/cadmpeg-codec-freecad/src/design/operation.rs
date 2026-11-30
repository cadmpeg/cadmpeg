// SPDX-License-Identifier: Apache-2.0
//! What one design object does, as its properties store it.
//!
//! [`ReadOperation::arena`] is the feature-arena copy. The design statement
//! matches this record.

use cadmpeg_ir::features::FeatureOperation;

use super::extrude::ReadExtrude;
use super::helical_sweep::ReadHelicalSweep;
use super::loft::ReadLoft;
use super::operand::ReadBoolean;
use super::pipe::ReadPipe;
use super::revolve::ReadRevolve;

/// The operation of one design object, with its operands in their roles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReadOperation {
    Extrude(ReadExtrude),
    Revolve(ReadRevolve),
    Loft(ReadLoft),
    Pipe(ReadPipe),
    HelicalSweep(ReadHelicalSweep),
}

impl ReadOperation {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        match self {
            Self::Extrude(read) => read.arena(),
            Self::Revolve(read) => read.arena(),
            Self::Loft(read) => read.arena(),
            Self::Pipe(read) => read.arena(),
            Self::HelicalSweep(read) => read.arena(),
        }
    }

    /// Whether the operation removes material from the body it changes.
    pub(super) fn removes(&self) -> bool {
        let boolean = match self {
            Self::Extrude(read) => Some(read.boolean),
            Self::Revolve(read) => Some(read.boolean),
            Self::Loft(read) => Some(read.boolean),
            Self::Pipe(read) => read.boolean,
            Self::HelicalSweep(read) => Some(read.boolean),
        };
        boolean.is_some_and(ReadBoolean::removes)
    }
}
