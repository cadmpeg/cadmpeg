// SPDX-License-Identifier: Apache-2.0
//! Features whose operation is known and whose form is the source's own: each states its family
//! with the source's kind name in the family's open arm (§6.6).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::surface::{
    BoundaryFill, CombineOperand, CurveDefinition, CurveFeature, ImplicitSection, ImplicitSweep,
    MeshFeature, MeshKind,
};
use cadmpeg_ir::design::ops::swept::SpineLimits;
use cadmpeg_ir::design::options::{
    BodyForm, Boolean, BooleanOp, NativeOptions, ProjectionDirection, SolidOutput,
};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picked, Picks, Selection, SetSelection,
};

use super::super::names::native;
use super::{picks, Reader};
use crate::carchive::reader::WalkedEntity;
use crate::records::Feature;

/// The class of a feature that an add-in defines.
const MACRO_CLASS: &str = "moMacroFeature_c";

/// A feature with a construction of the source's own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::design_v11) enum SourceForm {
    /// A mesh that an add-in keeps as a feature.
    Mesh,
    /// A group of facets of such a mesh.
    SubMesh,
    /// A group of facets of such a mesh that the add-in marks as salient.
    SalientSubMesh,
    /// The lip of a lip and groove.
    Lip,
    /// The groove of a lip and groove.
    Groove,
    /// A mounting boss of the source's fastening features.
    MountingBoss,
    /// A body of an imported file that the source keeps as graphics.
    GraphicsBody,
    /// The graphics that a file was imported as.
    Graphics,
    /// A weld bead between two sets of faces.
    WeldBead,
    /// The edges where a mold parts.
    PartingLine,
    /// The sheet that leaves a parting line.
    PartingSurface,
    /// The core and the cavity of a tooling block.
    ToolingSplit,
    /// A curve with no other established definition.
    ReferenceCurve,
    /// A face that control curves deform.
    Freeform,
    /// Faces that a point, a curve or a surface pushes out of shape.
    Deform,
}

impl SourceForm {
    /// The form of `record`, from its class. Add-in features share one class: the dimensions that
    /// only a lip or only a groove has, and the type tokens of the mesh add-in, tell them apart.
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

    /// The source's kind name in an open arm.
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
        Some(Selection {
            at: Anchor::Input,
            picks: Picks::Named(Members::new(picks).ok()?),
            native: None,
        })
    }
}

/// The operation of a feature of `form`, with its operands named as unread.
pub(super) fn read(form: SourceForm, mut reader: Reader<'_>) -> FeatureOperation {
    let name = form.name();
    match form {
        SourceForm::Mesh
        | SourceForm::SubMesh
        | SourceForm::SalientSubMesh
        | SourceForm::GraphicsBody
        | SourceForm::Graphics => FeatureOperation::Mesh(Box::new(MeshFeature {
            source: reader
                .meshes()
                .unwrap_or_else(|| reader.unread_picks("the mesh of a mesh feature")),
            kind: MeshKind::Native(name),
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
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
        SourceForm::WeldBead => {
            reader.unread("the face sets and the section of a weld bead");
            implicit_sweep(
                name,
                SolidOutput {
                    body: None,
                    boolean: Some(Boolean::NewBody),
                },
            )
        }
        SourceForm::PartingSurface => {
            reader.unread("the parting line and the direction of a parting surface");
            implicit_sweep(
                name,
                SolidOutput {
                    body: Some(BodyForm::Sheet),
                    boolean: Some(Boolean::NewBody),
                },
            )
        }
        SourceForm::ReferenceCurve => projected_curve(reader, name),
        SourceForm::PartingLine => {
            reader.unread("the edges or the points of a curve");
            FeatureOperation::Curve(Box::new(CurveFeature {
                definition: CurveDefinition::Native(name),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        }
        SourceForm::ToolingSplit => {
            reader.unread("the block sketch and the block depths of a tooling split");
            FeatureOperation::BoundaryFill(Box::new(BoundaryFill {
                tools: reader
                    .unread_picks("the parting, core and cavity surfaces of a tooling split"),
                cells: vec![reader.unread_picks("the core and the cavity of a tooling split")],
                regions: None,
                cap_planar: None,
                merge: None,
                tools_after: None,
                boolean: Some(Boolean::NewBody),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        }
        SourceForm::Freeform | SourceForm::Deform => {
            FeatureOperation::MoveFaces(Box::new(MoveFaces {
                faces: reader.unread_picks(if form == SourceForm::Deform {
                    "the faces of a deform"
                } else {
                    "the face of a freeform"
                }),
                transformation: Transformation {
                    steps: vec![TransformStep::Native(name)],
                    resolved: None,
                },
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        }
    }
}

fn implicit_sweep(name: NonBlankString, output: SolidOutput) -> FeatureOperation {
    FeatureOperation::ImplicitSweep(Box::new(ImplicitSweep {
        section: ImplicitSection::Native(name),
        spine: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        solution: None,
        corner: None,
        output,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A projected curve: a sketch projected along its normal onto the faces that
/// the object names, or the curve where the extrusions of two sketches along
/// their normals meet.
fn projected_curve(mut reader: Reader<'_>, name: NonBlankString) -> FeatureOperation {
    let read = reader.context.read;
    let sketches = read.children(reader.record);
    let picks = sketches.iter().map(|sketch| {
        let sketch = WalkedEntity::Sketch(sketch.source_value()?);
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
                CombineOperand {
                    curve: reader.selection(sketch.unwrap_or(Picks::Unread)),
                    direction: None,
                }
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
    FeatureOperation::Curve(Box::new(CurveFeature {
        definition,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::SourceForm;
    use crate::records::Feature;

    #[test]
    fn an_add_in_feature_takes_its_form_from_its_dimensions_or_its_type_token() {
        let form = |kind: &str, dimension: Option<&'static str>| {
            let mut record = Feature {
                id: "sldprt:history:feature#9".into(),
                parent: "history".into(),
                xml_tag: "Feature".into(),
                tree_parent: None,
                source_id: None,
                ordinal: 0,
                name: "Node".into(),
                kind: kind.into(),
                input_class: Some("moMacroFeature_c".into()),
                suppressed: false,
                parameters: BTreeMap::new(),
                dimension_properties: BTreeMap::new(),
                properties: BTreeMap::new(),
                text: None,
                content: Vec::new(),
            };
            if let Some(name) = dimension.and_then(cadmpeg_core::text::NonBlankString::new) {
                record.parameters.insert(name, "2mm".into());
            }
            SourceForm::of(&record)
        };
        assert_eq!(
            form("Localized", Some("BossDraft")),
            Some(SourceForm::MountingBoss)
        );
        assert_eq!(form("Localized", Some("LipHeight")), Some(SourceForm::Lip));
        assert_eq!(
            form("Localized", Some("GrooveHeight")),
            Some(SourceForm::Groove)
        );
        assert_eq!(form("Mesh", None), Some(SourceForm::Mesh));
        assert_eq!(form("Sub-mesh", None), Some(SourceForm::SubMesh));
        assert_eq!(
            form("Salient Sub-mesh", None),
            Some(SourceForm::SalientSubMesh)
        );
        assert_eq!(form("Other", None), None);
    }

    #[test]
    fn a_classed_record_takes_the_form_of_its_class() {
        let record = |class: &str| Feature {
            id: "sldprt:history:feature#9".into(),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: None,
            ordinal: 0,
            name: "Node".into(),
            kind: "Localized".into(),
            input_class: Some(class.into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        };
        for (class, form) in [
            ("moDeform_c", SourceForm::Deform),
            ("moMeshBodyFeature_c", SourceForm::GraphicsBody),
            ("moMeshFeatureContainer_c", SourceForm::Graphics),
        ] {
            assert_eq!(SourceForm::of(&record(class)), Some(form), "{class}");
        }
    }
}
