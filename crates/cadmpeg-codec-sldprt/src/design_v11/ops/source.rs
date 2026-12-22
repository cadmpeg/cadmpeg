// SPDX-License-Identifier: Apache-2.0
//! Features whose operation is known and whose form is the source's own: each states its family
//! with the source's kind name in the family's open arm (§6.6).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::body::{MoveFaces, TransformStep, Transformation};
use cadmpeg_ir::design::ops::surface::{
    BoundaryFill, CurveDefinition, CurveFeature, ImplicitSection, ImplicitSweep, MeshFeature,
    MeshKind,
};
use cadmpeg_ir::design::ops::swept::SpineLimits;
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, NativeOptions, SolidOutput};

use super::Reader;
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
    /// A fillet weld bead between two sets of faces.
    FilletBead,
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
}

impl SourceForm {
    /// The form of `record`, from its class. Add-in features share one class: the dimensions that
    /// only a lip or only a groove has, and the type tokens of the mesh add-in, tell them apart.
    pub(in crate::design_v11) fn of(record: &Feature) -> Option<Self> {
        Some(match record.input_class.as_deref()? {
            "moWeldBeadFeat_c" => Self::FilletBead,
            "moMoldPartingLine_c" => Self::PartingLine,
            "moMoldPartingGeom_c" => Self::PartingSurface,
            "moMoldCoreCavitySolids_c" => Self::ToolingSplit,
            "moRefCurve_c" => Self::ReferenceCurve,
            "moPPGordonFeature_c" => Self::Freeform,
            MACRO_CLASS => {
                let has = |name| record.parameters.contains_key(name);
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
            Self::Mesh | Self::SubMesh | Self::SalientSubMesh => OperationFamily::Mesh,
            Self::Lip | Self::Groove | Self::FilletBead | Self::PartingSurface => {
                OperationFamily::ImplicitSweep
            }
            Self::PartingLine | Self::ReferenceCurve => OperationFamily::Curve,
            Self::ToolingSplit => OperationFamily::BoundaryFill,
            Self::Freeform => OperationFamily::MoveFaces,
        }
    }

    /// The source's kind name in an open arm.
    fn name(self) -> NonBlankString {
        match self {
            Self::Mesh => cadmpeg_core::nonblank_literal!("sldprt:mesh"),
            Self::SubMesh => cadmpeg_core::nonblank_literal!("sldprt:sub_mesh"),
            Self::SalientSubMesh => cadmpeg_core::nonblank_literal!("sldprt:salient_sub_mesh"),
            Self::Lip => cadmpeg_core::nonblank_literal!("sldprt:lip"),
            Self::Groove => cadmpeg_core::nonblank_literal!("sldprt:groove"),
            Self::FilletBead => cadmpeg_core::nonblank_literal!("sldprt:fillet_bead"),
            Self::PartingLine => cadmpeg_core::nonblank_literal!("sldprt:parting_line"),
            Self::PartingSurface => cadmpeg_core::nonblank_literal!("sldprt:parting_surface"),
            Self::ToolingSplit => cadmpeg_core::nonblank_literal!("sldprt:tooling_split"),
            Self::ReferenceCurve => cadmpeg_core::nonblank_literal!("sldprt:reference_curve"),
            Self::Freeform => cadmpeg_core::nonblank_literal!("sldprt:freeform"),
        }
    }
}

/// The operation of a feature of `form`, with its operands named as unread.
pub(super) fn read(form: SourceForm, mut reader: Reader<'_>) -> FeatureOperation {
    let name = form.name();
    match form {
        SourceForm::Mesh | SourceForm::SubMesh | SourceForm::SalientSubMesh => {
            FeatureOperation::Mesh(Box::new(MeshFeature {
                source: reader.unread_picks("the mesh of a mesh feature"),
                kind: MeshKind::Native(name),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
            }))
        }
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
        SourceForm::FilletBead => {
            reader.unread("the face sets and the section of a fillet weld bead");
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
        SourceForm::PartingLine | SourceForm::ReferenceCurve => {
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
        SourceForm::Freeform => FeatureOperation::MoveFaces(Box::new(MoveFaces {
            faces: reader.unread_picks("the face of a freeform"),
            transformation: Transformation {
                steps: vec![TransformStep::Native(name)],
                resolved: None,
            },
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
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
}
