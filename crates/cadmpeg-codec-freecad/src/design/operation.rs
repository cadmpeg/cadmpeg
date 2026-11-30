// SPDX-License-Identifier: Apache-2.0
//! What one design object does, as its properties store it.
//!
//! [`ReadOperation::arena`] is the feature-arena copy. The design statement
//! matches this record.

use cadmpeg_ir::features::FeatureOperation;

use super::dressup::{ReadChamfer, ReadDraft, ReadFillet, ReadThickness};
use super::extrude::ReadExtrude;
use super::helical_sweep::ReadHelicalSweep;
use super::hole::ReadHole;
use super::loft::ReadLoft;
use super::operand::{ReadBoolean, Resolvable};
use super::pipe::{ReadOrientation, ReadPipe};
use super::revolve::ReadRevolve;

/// The operation of one design object, with its operands in their roles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReadOperation {
    Extrude(ReadExtrude),
    Revolve(ReadRevolve),
    Loft(ReadLoft),
    Pipe(ReadPipe),
    HelicalSweep(ReadHelicalSweep),
    Hole(ReadHole),
    Fillet(ReadFillet),
    Chamfer(ReadChamfer),
    Thickness(ReadThickness),
    Draft(ReadDraft),
}

impl ReadOperation {
    /// The feature-arena copy. `None` where the arena refuses the operation.
    pub(super) fn arena(&self) -> Option<FeatureOperation> {
        Some(match self {
            Self::Extrude(read) => read.arena(),
            Self::Revolve(read) => read.arena(),
            Self::Loft(read) => read.arena(),
            Self::Pipe(read) => read.arena(),
            Self::HelicalSweep(read) => read.arena(),
            Self::Hole(read) => return read.arena(),
            Self::Fillet(read) => read.arena(),
            Self::Chamfer(read) => read.arena(),
            Self::Thickness(read) => read.arena(),
            Self::Draft(read) => read.arena(),
        })
    }

    /// The selections that the current model can hold.
    pub(super) fn selections(&mut self) -> Vec<Resolvable<'_>> {
        match self {
            Self::Fillet(read) => vec![Resolvable::Edges(&mut read.edges)],
            Self::Chamfer(read) => vec![Resolvable::Edges(&mut read.edges)],
            Self::Thickness(read) => vec![Resolvable::Faces(&mut read.faces)],
            Self::Draft(read) => vec![Resolvable::Faces(&mut read.faces)],
            Self::Pipe(read) => {
                let mut paths = vec![Resolvable::Path(&mut read.path)];
                if let Some(ReadOrientation::Auxiliary { path, .. }) = &mut read.orientation {
                    paths.push(Resolvable::Path(path));
                }
                paths
            }
            Self::Extrude(_)
            | Self::Revolve(_)
            | Self::Loft(_)
            | Self::HelicalSweep(_)
            | Self::Hole(_) => Vec::new(),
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
            Self::Hole(_) => Some(ReadBoolean::Cut),
            Self::Fillet(_) | Self::Chamfer(_) | Self::Thickness(_) | Self::Draft(_) => None,
        };
        boolean.is_some_and(ReadBoolean::removes)
    }
}
