// SPDX-License-Identifier: Apache-2.0
//! Features whose operation is known and whose form is the source's own: each states its family
//! with the source's kind name in the family's open arm (§6.6).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::surface::{
    BoundaryFill, CombineOperand, CurveDefinition, CurveFeature, ImplicitSection, ImplicitSweep,
    MeshFeature, MeshKind,
};
use cadmpeg_ir::design::ops::swept::SpineLimits;
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOption, NativeOptions, PathRef, ProjectionDirection,
    SolidOutput,
};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picked, Picks, Selection, SetSelection,
};
use cadmpeg_ir::scalar::FiniteReal;

use super::super::names::native;
use super::{picks, Reader};
use crate::carchive::reader::WalkedEntity;
use crate::carchive::references::{Named, WalkedBead};
use crate::records::Feature;

const MACRO_CLASS: &str = "moMacroFeature_c";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::design_v11) enum SourceForm {
    Mesh,
    SubMesh,
    SalientSubMesh,
    Lip,
    Groove,
    MountingBoss,
    GraphicsBody,
    Graphics,
    WeldBead,
    PartingLine,
    PartingSurface,
    ToolingSplit,
    ReferenceCurve,
    Freeform,
    Deform,
}

impl SourceForm {
    pub(in crate::design_v11) fn of(record: &Feature) -> Option<Self> {
        Some(match record.input_class.as_deref()? {
            "moWeldBeadFeat_c" => Self::WeldBead,
            "moMoldPartingLine_c" => Self::PartingLine,
            "moMoldPartingGeom_c" => Self::PartingSurface,
            "moMoldCoreCavitySolids_c" => Self::ToolingSplit,
            "moRefCurve_c" => Self::ReferenceCurve,
            "moPPGordonFeature_c" => Self::Freeform,
            "moDeform_c" => Self::Deform,
            "moMeshBodyFeature_c" => Self::GraphicsBody,
            "moMeshFeatureContainer_c" => Self::Graphics,
            MACRO_CLASS => {
                let has = |name| record.parameters.contains_key(name);
                if has("BossDraft") {
                    return Some(Self::MountingBoss);
                }
                match (has("LipHeight"), has("GrooveHeight"), record.kind.as_str()) {
                    (true, false, _) => Self::Lip,
                    (false, true, _) => Self::Groove,
                    (false, false, "Mesh") => Self::Mesh,
                    (false, false, "Sub-mesh") => Self::SubMesh,
                    (false, false, "Salient Sub-mesh") => Self::SalientSubMesh,
                    _ => return None,
                }
            }
            _ => return None,
        })
    }

    pub(in crate::design_v11) fn family(self) -> OperationFamily {
        match self {
            Self::Mesh
            | Self::SubMesh
            | Self::SalientSubMesh
            | Self::GraphicsBody
            | Self::Graphics => OperationFamily::Mesh,
            Self::MountingBoss
            | Self::Lip
            | Self::Groove
            | Self::WeldBead
            | Self::PartingSurface => OperationFamily::ImplicitSweep,
            Self::PartingLine | Self::ReferenceCurve => OperationFamily::Curve,
            Self::ToolingSplit => OperationFamily::BoundaryFill,
            Self::Freeform | Self::Deform => OperationFamily::MoveFaces,
        }
    }

    fn name(self) -> NonBlankString {
        match self {
            Self::Mesh => cadmpeg_core::nonblank_literal!("sldprt:mesh"),
            Self::SubMesh => cadmpeg_core::nonblank_literal!("sldprt:sub_mesh"),
            Self::SalientSubMesh => cadmpeg_core::nonblank_literal!("sldprt:salient_sub_mesh"),
            Self::GraphicsBody => cadmpeg_core::nonblank_literal!("sldprt:graphics_body"),
            Self::Graphics => cadmpeg_core::nonblank_literal!("sldprt:graphics"),
            Self::MountingBoss => cadmpeg_core::nonblank_literal!("sldprt:mounting_boss"),
            Self::Lip => cadmpeg_core::nonblank_literal!("sldprt:lip"),
            Self::Groove => cadmpeg_core::nonblank_literal!("sldprt:groove"),
            Self::WeldBead => cadmpeg_core::nonblank_literal!("sldprt:weld_bead"),
            Self::PartingLine => cadmpeg_core::nonblank_literal!("sldprt:parting_line"),
            Self::PartingSurface => cadmpeg_core::nonblank_literal!("sldprt:parting_surface"),
            Self::ToolingSplit => cadmpeg_core::nonblank_literal!("sldprt:tooling_split"),
            Self::ReferenceCurve => cadmpeg_core::nonblank_literal!("sldprt:reference_curve"),
            Self::Freeform => cadmpeg_core::nonblank_literal!("sldprt:freeform"),
            Self::Deform => cadmpeg_core::nonblank_literal!("sldprt:deform"),
        }
    }
}

impl Reader<'_> {
    /// The mesh that a mesh feature takes: that of the feature that its object
    /// names, or none where the object holds a mesh of its own. No pick target
    /// names a mesh (CADIR §6), so the pick is native, within that feature.
    fn meshes(&mut self) -> Option<SetSelection> {
        use crate::carchive::reader::MeshSource;

        let source = self.context.read.mesh_source(self.record)?;
        let picks = if let MeshSource::Feature(source) = source {
            let (_, feature) = self.preceding(source)?;
            let mut mesh = Picked::new(PickTarget::Native {
                within: Some(NativeOwner::Feature(feature.clone())),
            });
            mesh.native = Some(native(&[source]));
            self.context.name(feature, &self.feature.id);
            vec![mesh]
        } else {
            Vec::new()
        };
        Some(Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(picks).ok()?),
        ))
    }
}

pub(super) fn read(form: SourceForm, mut reader: Reader<'_>) -> FeatureOperation {
    let name = form.name();
    match form {
        SourceForm::Mesh
        | SourceForm::SubMesh
        | SourceForm::SalientSubMesh
        | SourceForm::GraphicsBody
        | SourceForm::Graphics => FeatureOperation::Mesh(Box::new(MeshFeature::new(
            reader
                .meshes()
                .unwrap_or_else(|| reader.unread_picks("the mesh of a mesh feature")),
            MeshKind::Native(name),
        ))),
        SourceForm::Lip | SourceForm::Groove => {
            reader.unread("the edges, the direction and the section of a lip or a groove");
            let op = if form == SourceForm::Lip {
                BooleanOp::Join
            } else {
                BooleanOp::Cut
            };
            let output = reader.output(false, Some(&op), true);
            implicit_sweep(name, output)
        }
        SourceForm::MountingBoss => {
            reader.unread("the face, the point and the section of a mounting boss");
            let output = reader.output(false, Some(&BooleanOp::Join), true);
            implicit_sweep(name, output)
        }
        SourceForm::WeldBead => weld_bead(reader, name),
        SourceForm::PartingSurface => {
            reader.unread("the parting line and the direction of a parting surface");
            implicit_sweep(
                name,
                SolidOutput {
                    body: Some(BodyForm::Sheet),
                    boolean: Some(Boolean::NewBody),
                    ..SolidOutput::new()
                },
            )
        }
        SourceForm::ReferenceCurve => projected_curve(reader, name),
        SourceForm::PartingLine => {
            reader.unread("the edges or the points of a curve");
            FeatureOperation::Curve(Box::new(CurveFeature::new(CurveDefinition::Native(name))))
        }
        SourceForm::ToolingSplit => {
            reader.unread("the block sketch and the block depths of a tooling split");
            FeatureOperation::BoundaryFill(Box::new(BoundaryFill {
                cells: vec![reader.unread_picks("the core and the cavity of a tooling split")],
                boolean: Some(Boolean::NewBody),
                ..BoundaryFill::new(
                    reader.unread_picks("the parting, core and cavity surfaces of a tooling split"),
                )
            }))
        }
        SourceForm::Freeform | SourceForm::Deform => {
            let named = reader.context.read.deformed_faces(reader.record);
            let named = named.unwrap_or_default();
            let picked = named.iter().map(|face| reader.entity(face));
            let faces = match picks::named(picked).filter(|_| !named.is_empty()) {
                Some(faces) => reader.selection(faces),
                None => reader.unread_picks(if form == SourceForm::Deform {
                    "the faces of a deform"
                } else {
                    "the face of a freeform"
                }),
            };
            reader.out.deformations.push(reader.feature.id.clone());
            FeatureOperation::MoveFaces(Box::new(MoveFaces::new(
                faces,
                Transformation {
                    steps: vec![TransformStep::Native(name)],
                    ..Transformation::new()
                },
            )))
        }
    }
}

/// A weld bead: it follows the edges between the two face sets of a side. CADIR has no form for
/// the face sets, the section and the edges that start the path, so these are native options.
fn weld_bead(mut reader: Reader<'_>, name: NonBlankString) -> FeatureOperation {
    let mut native_options = reader
        .kept_dimensions()
        .into_iter()
        .collect::<NativeOptions>();
    let bead = match reader.context.read.weld_beads(reader.record) {
        [(_, Some(bead))] => bead_operands(&mut reader, bead),
        _ => None,
    };
    let spine = if let Some((path, sides)) = bead {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), "sides");
        native_options.extend(key.zip(Some(NativeOption::List(sides))));
        path
    } else {
        reader.unread_picks("the face sets and the edges of a weld bead")
    };
    reader.out.weld_beads.push(reader.feature.id.clone());
    let output = SolidOutput {
        body: Some(BodyForm::Solid),
        boolean: Some(Boolean::NewBody),
        ..SolidOutput::new()
    };
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
        spine: Some(spine),
        native_options,
        ..ImplicitSweep::new(ImplicitSection::Native(name), SpineLimits::new(), output)
    }))
}

/// The edges that the weld bead `bead` follows, and an option for each of its sides.
fn bead_operands(
    reader: &mut Reader<'_>,
    bead: &WalkedBead,
) -> Option<(PathRef, Vec<NativeOption>)> {
    let named = |reader: &Reader<'_>, list: &Named| {
        picks::named(list.iter().map(|entity| reader.entity(entity.as_ref()?)))
    };
    let path = bead.path.iter();
    let path = picks::named(path.map(|entity| reader.entity(entity.as_ref()?)))?;
    let mut sides = Vec::new();
    for side in &bead.sides {
        let [first, second] = &side.faces;
        let lists = [first, second, &side.starts].map(|list| named(reader, list));
        let mut options = Vec::new();
        for picks in lists {
            options.push(NativeOption::Selection(reader.selection(picks?)));
        }
        options.extend(side.words.map(|word| {
            let word = i64::from(word);
            NativeOption::Integer(Dimension::Literal(word))
        }));
        let value = FiniteReal::new(side.value)?;
        options.push(NativeOption::Real(Dimension::Literal(value)));
        sides.push(NativeOption::List(options));
    }
    Some((reader.selection(path), sides))
}

fn implicit_sweep(name: NonBlankString, output: SolidOutput) -> FeatureOperation {
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep::new(
        ImplicitSection::Native(name),
        SpineLimits::new(),
        output,
    )))
}

fn projected_curve(mut reader: Reader<'_>, name: NonBlankString) -> FeatureOperation {
    let read = reader.context.read;
    let sketches = read.children(reader.record);
    let picks = sketches.iter().map(|sketch| {
        let sketch = WalkedEntity::Curve(sketch.source_value()?);
        reader.entity(&sketch)
    });
    let picks = picks.collect::<Option<Vec<_>>>().unwrap_or_default();
    let faces = read.walked_faces(reader.record);
    let definition = match &picks[..] {
        [_] if faces.as_ref().is_some_and(|faces| !faces.is_empty()) => {
            let faces = faces.into_iter().flatten();
            let onto = picks::named(faces.map(|face| reader.entity(face)));
            let onto = match onto {
                Some(onto) => reader.selection(onto),
                None => reader.unread_picks("the faces of a projected curve"),
            };
            let source = picks::named(picks.into_iter().map(Some)).unwrap_or(Picks::Unread);
            CurveDefinition::Projection {
                source: reader.selection(source),
                onto,
                direction: Some(ProjectionDirection::SketchNormal),
            }
        }
        [first, second] if faces.as_ref().is_none_or(Vec::is_empty) => {
            if faces.is_none() {
                reader.unread("what a projected curve names beside its sketches");
            }
            let mut operand = |sketch: &Picked| {
                let sketch = picks::named(std::iter::once(Some(sketch.clone())));
                CombineOperand::new(reader.selection(sketch.unwrap_or(Picks::Unread)))
            };
            CurveDefinition::Combined {
                first: operand(first),
                second: operand(second),
                nearest: None,
            }
        }
        _ => {
            reader.unread("the edges or the points of a curve");
            CurveDefinition::Native(name)
        }
    };
    FeatureOperation::Curve(Box::new(CurveFeature::new(definition)))
}
