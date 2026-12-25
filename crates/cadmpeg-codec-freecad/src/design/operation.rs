// SPDX-License-Identifier: Apache-2.0
//! What one design object does, as its properties store it.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;

use super::bend_wall::ReadBendWall;
use super::binder::ReadBinder;
use super::body::{ReadBody, ReadImport};
use super::clone::ReadClone;
use super::combine::ReadCombine;
use super::corner_relief::ReadCornerRelief;
use super::curve::{ReadCurve, ReadHelix, ReadProjection, ReadSection};
use super::datum::ReadDatum;
use super::dressup::{ReadChamfer, ReadChamferSize, ReadDraft, ReadFillet, ReadThickness};
use super::edge_sizes::ReadEdgeSizes;
use super::extrude::ReadExtrude;
use super::helical_sweep::ReadHelicalSweep;
use super::hole::ReadHole;
use super::loft::ReadLoft;
use super::operand::{ReadBoolean, ReadEdges, ReadSelection, Resolvable};
use super::pattern::ReadPattern;
use super::pipe::{ReadOrientation, ReadPipe};
use super::primitive::{ReadPlane, ReadPrimitive};
use super::revolve::ReadRevolve;
use super::shape_copy::{ReadMirror, ReadOffset, ReadScale};
use super::sheet_metal::{ReadBaseWall, ReadFold};
use super::surface::{ReadFace, ReadRuled};
use super::unfold::ReadUnfold;
use crate::loss::FreecadLossCode;

/// The operation of one design object, with its operands in their roles.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ReadOperation {
    /// An object whose operation is not read, and its scalar properties.
    Native(BTreeMap<NonBlankString, String>),
    Sketch(SketchId),
    Spreadsheet,
    Body(ReadBody),
    /// An object whose only content is its shape.
    Stored,
    /// The copy of a feature of another body.
    FeatureBase(FeatureId),
    Import(ReadImport),
    Refine(ReadSelection),
    Reverse(ReadSelection),
    Datum(ReadDatum),
    Extrude(ReadExtrude),
    Revolve(ReadRevolve),
    Loft(ReadLoft),
    Pipe(ReadPipe),
    HelicalSweep(ReadHelicalSweep),
    Primitive(ReadPrimitive),
    Plane(ReadPlane),
    Hole(ReadHole),
    Fillet(ReadFillet),
    Chamfer(ReadChamfer),
    /// A fillet whose edges differ in radius.
    SizedFillet(ReadEdgeSizes),
    /// A chamfer whose edges differ in size.
    SizedChamfer(ReadEdgeSizes),
    Thickness(ReadThickness),
    Draft(ReadDraft),
    Combine(ReadCombine),
    Compound(ReadSelection),
    Binder(ReadBinder),
    /// A `Draft` clone.
    Clone(ReadClone),
    Pattern(ReadPattern),
    Mirror(ReadMirror),
    Scale(ReadScale),
    Offset(ReadOffset),
    Face(ReadFace),
    Ruled(ReadRuled),
    Curve(ReadCurve),
    Helix(ReadHelix),
    Section(ReadSection),
    Projection(ReadProjection),
    /// A sheet-metal wall.
    BendWall(ReadBendWall),
    BaseWall(ReadBaseWall),
    Fold(ReadFold),
    /// A relief at a corner of two sheet-metal bends.
    CornerRelief(ReadCornerRelief),
    /// The flat pattern of a sheet-metal part.
    Unfold(ReadUnfold),
}

impl ReadOperation {
    /// The edges of each chamfer whose two sizes differ, and where the side of
    /// the first size goes.
    pub(super) fn uneven_edges(&mut self) -> Vec<(&ReadEdges, &mut Option<Vec<bool>>)> {
        match self {
            Self::Chamfer(read) if !matches!(read.size, ReadChamferSize::Distance(_)) => {
                vec![(&read.edges, &mut read.against)]
            }
            Self::SizedChamfer(read) => read
                .sets
                .iter_mut()
                .filter(|set| set.sizes[0] != set.sizes[1])
                .map(|set| (&set.edges, &mut set.against))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The scalar properties of an object whose operation is not read or stays native.
    pub(super) fn native_parameters(&self) -> Option<&BTreeMap<NonBlankString, String>> {
        match self {
            Self::Native(parameters) => Some(parameters),
            Self::BendWall(read) if read.wall.is_err() => Some(&read.parameters),
            Self::Clone(read) if read.copy.is_err() => Some(&read.parameters),
            Self::BaseWall(read) => Some(&read.native),
            Self::Fold(read) => Some(&read.native),
            Self::CornerRelief(read) if read.cut.is_err() => Some(&read.parameters),
            Self::Unfold(read) if read.flat.is_err() => Some(&read.parameters),
            _ => None,
        }
    }

    /// The loss code, the name, and the reason of a sheet-metal object that
    /// stays native.
    pub(super) fn refusal(&self) -> Option<(FreecadLossCode, &'static str, &'static str)> {
        Some(match self {
            Self::BendWall(read) => (
                FreecadLossCode::FeatureSheetMetalWallNotTransferred,
                "wall",
                *read.wall.as_ref().err()?,
            ),
            Self::CornerRelief(read) => (
                FreecadLossCode::FeatureSheetMetalCornerReliefNotTransferred,
                "corner relief",
                *read.cut.as_ref().err()?,
            ),
            Self::Unfold(read) => (
                FreecadLossCode::FeatureSheetMetalFlatPatternNotTransferred,
                "flat pattern",
                *read.flat.as_ref().err()?,
            ),
            _ => return None,
        })
    }

    /// The feature whose result a flat pattern unfolds. `None` for each other
    /// operation.
    pub(super) fn unfolded(&self) -> Option<&FeatureId> {
        match self {
            Self::Unfold(read) => read.flat.as_ref().ok()?.folded(),
            _ => None,
        }
    }

    /// The selections that the current model can hold.
    pub(super) fn selections(&mut self) -> Vec<Resolvable<'_>> {
        match self {
            Self::Fillet(read) => vec![Resolvable::Edges(&mut read.edges)],
            Self::Chamfer(read) => vec![Resolvable::Edges(&mut read.edges)],
            Self::SizedFillet(read) | Self::SizedChamfer(read) => read
                .sets
                .iter_mut()
                .map(|set| Resolvable::Edges(&mut set.edges))
                .collect(),
            Self::Thickness(read) => vec![Resolvable::Faces(&mut read.faces)],
            Self::Draft(read) => vec![Resolvable::Faces(&mut read.faces)],
            Self::Pipe(read) => {
                let mut paths = vec![Resolvable::Path(&mut read.path)];
                if let Some(ReadOrientation::Auxiliary { path, .. }) = &mut read.orientation {
                    paths.push(Resolvable::Path(path));
                }
                paths
            }
            Self::Mirror(read) => vec![Resolvable::Mirror(read)],
            _ => Vec::new(),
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
            Self::Primitive(read) => Some(read.boolean),
            Self::Hole(_) => Some(ReadBoolean::Cut),
            _ => None,
        };
        boolean.is_some_and(ReadBoolean::removes)
    }
}
