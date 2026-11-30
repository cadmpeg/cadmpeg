// SPDX-License-Identifier: Apache-2.0
//! What one design object does, as its properties store it.
//!
//! [`ReadOperation::arena`] is the feature-arena copy. The design statement
//! matches this record.

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::features::selections::BodySelection;
use cadmpeg_ir::features::tree::{FeatureTreeNodeRole, TreeChildren};
use cadmpeg_ir::features::{FeatureId, FeatureOperation, SketchFeatureBinding};
use cadmpeg_ir::sketches::SketchId;

use super::binder::ReadBinder;
use super::body::{ReadBody, ReadImport};
use super::combine::ReadCombine;
use super::curve::{ReadCurve, ReadHelix, ReadProjection, ReadSection};
use super::datum::ReadDatum;
use super::dressup::{ReadChamfer, ReadDraft, ReadFillet, ReadThickness};
use super::extrude::ReadExtrude;
use super::helical_sweep::ReadHelicalSweep;
use super::hole::ReadHole;
use super::loft::ReadLoft;
use super::operand::{ReadBoolean, ReadSelection, Resolvable};
use super::pattern::ReadPattern;
use super::pipe::{ReadOrientation, ReadPipe};
use super::primitive::{ReadPlane, ReadPrimitive};
use super::revolve::ReadRevolve;
use super::shape_copy::{ReadMirror, ReadOffset, ReadScale};
use super::surface::{ReadFace, ReadRuled};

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
    Thickness(ReadThickness),
    Draft(ReadDraft),
    Combine(ReadCombine),
    Compound(ReadSelection),
    Binder(ReadBinder),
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
}

impl ReadOperation {
    /// The feature-arena copy of an object of class `kind`. `None` where the
    /// arena refuses the operation.
    pub(super) fn arena(&self, kind: &str) -> Option<FeatureOperation> {
        let selected = |read: &ReadSelection| BodySelection::Native(read.property.clone());
        Some(match self {
            Self::Native(parameters) => FeatureOperation::Native {
                kind: kind.to_owned().into(),
                parameters: parameters.clone(),
            },
            Self::Sketch(sketch) => FeatureOperation::Sketch {
                sketch: SketchFeatureBinding::Planar(Some(sketch.clone())),
            },
            Self::Spreadsheet => FeatureOperation::TreeNode {
                role: FeatureTreeNodeRole::Equations,
                children: TreeChildren::default(),
            },
            Self::Body(read) => return read.arena(),
            Self::Stored => FeatureOperation::StoredGeometry {},
            Self::FeatureBase(source) => FeatureOperation::DerivedGeometry {
                source: source.clone(),
            },
            Self::Import(read) => return read.arena(),
            Self::Refine(read) => FeatureOperation::RefineShape {
                source: selected(read),
            },
            Self::Reverse(read) => FeatureOperation::ReverseShape {
                source: selected(read),
            },
            Self::Datum(read) => return read.arena(),
            Self::Extrude(read) => read.arena(),
            Self::Revolve(read) => read.arena(),
            Self::Loft(read) => read.arena(),
            Self::Pipe(read) => read.arena(),
            Self::HelicalSweep(read) => return read.arena(),
            Self::Primitive(read) => return read.arena(),
            Self::Plane(read) => read.arena(),
            Self::Hole(read) => return read.arena(),
            Self::Fillet(read) => read.arena(),
            Self::Chamfer(read) => read.arena(),
            Self::Thickness(read) => read.arena(),
            Self::Draft(read) => read.arena(),
            Self::Combine(read) => return read.arena(),
            Self::Compound(read) => FeatureOperation::Compound {
                members: selected(read),
            },
            Self::Binder(read) => return read.arena(),
            Self::Pattern(read) => return read.arena(),
            Self::Mirror(read) => read.arena(),
            Self::Scale(read) => read.arena(),
            Self::Offset(read) => read.arena(),
            Self::Face(read) => return read.arena(),
            Self::Ruled(read) => read.arena(),
            Self::Curve(read) => return read.arena(),
            Self::Helix(read) => return read.arena(),
            Self::Section(read) => return read.arena(),
            Self::Projection(read) => read.arena(),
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
