// SPDX-License-Identifier: Apache-2.0
//! A pipe or sweep as its properties store it.
//!
//! [`ReadPipe::arena`] is the feature-arena copy. The design statement
//! matches this record: one section is a sweep, and several sections are a
//! loft along the path.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::features::profiles::PathRef;
use cadmpeg_ir::features::sweeps::{
    SolidSweepOperation, SweepOrientation, SweepSection, SweepShape, SweepTransformation,
    SweepTransition,
};
use cadmpeg_ir::features::FeatureOperation;
use cadmpeg_ir::units::UnitVector3;

use super::operand::{Links, ReadBoolean, ReadProfile};
use super::PropertyRecord;

/// How the section is held to the path.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadOrientation {
    CorrectedFrenet,
    Fixed,
    Frenet,
    Auxiliary {
        /// The `AuxiliarySpine` property.
        property: String,
        tangent: bool,
        curvilinear: bool,
    },
    Binormal(UnitVector3),
}

/// How the sweep passes a corner, where `Transition` is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadTransition {
    Transformed,
    RightCorner,
    RoundCorner,
}

/// How the section changes along the path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReadTransformation {
    Constant,
    MultiSection,
    Linear,
    SShape,
    Interpolation,
}

/// Which constructor supplies an absent orientation or transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PipeFamily {
    /// `Part::Sweep`. Absent `Frenet` is Frenet; absent `Transition` is a right corner.
    Part,
    /// `PartDesign` pipe. Absent `Mode` is corrected Frenet; absent `Transition` is transformed.
    PartDesign,
}

/// One pipe or sweep. The sections are deduplicated; the first is the
/// primary section. An absent orientation or transition stays `None` here;
/// [`ReadPipe::arena`] fills the family's constructor default.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPipe {
    pub(super) sections: Vec<ReadProfile>,
    /// The `Sections` property, where a part-design pipe stores sections its
    /// transformation does not use. The pipe then sweeps the first section.
    pub(super) unused_sections: Option<String>,
    /// The `Spine` or `Path` property.
    pub(super) path: String,
    pub(super) solid: bool,
    /// `SpineTangent` after the family's default. `true` only when the
    /// property is stored and set.
    pub(super) path_tangent: bool,
    /// `None` when `Mode` or `Frenet` is absent.
    pub(super) orientation: Option<ReadOrientation>,
    /// `None` when `Transition` is absent.
    pub(super) transition: Option<ReadTransition>,
    pub(super) transformation: ReadTransformation,
    /// `None` where `Linearize` is not stored.
    pub(super) linearize: Option<bool>,
    pub(super) allow_multi: Option<bool>,
    /// `None` for a sheet sweep, which has no boolean.
    pub(super) boolean: Option<ReadBoolean>,
    family: PipeFamily,
}

impl ReadPipe {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureOperation {
        let shape = if let Some(boolean) = self.boolean {
            SweepShape::Solid {
                op: match boolean {
                    ReadBoolean::NewBody => SolidSweepOperation::NewBody,
                    ReadBoolean::Join => SolidSweepOperation::Join,
                    ReadBoolean::Cut => SolidSweepOperation::Cut,
                    ReadBoolean::Intersect => SolidSweepOperation::Intersect,
                },
                section: solid_section(&self.sections[0]),
                sections: self.sections[1..].iter().map(solid_section).collect(),
            }
        } else {
            SweepShape::Surface {
                section: sheet_section(&self.sections[0]),
                sections: self.sections[1..].iter().map(sheet_section).collect(),
            }
        };
        let orientation = self.orientation.clone().unwrap_or(match self.family {
            PipeFamily::Part => ReadOrientation::Frenet,
            PipeFamily::PartDesign => ReadOrientation::CorrectedFrenet,
        });
        let transition = self.transition.unwrap_or(match self.family {
            PipeFamily::Part => ReadTransition::RightCorner,
            PipeFamily::PartDesign => ReadTransition::Transformed,
        });
        FeatureOperation::Sweep {
            shape,
            path: Some(PathRef::Native(self.path.clone())),
            orientation: Some(match orientation {
                ReadOrientation::CorrectedFrenet => SweepOrientation::CorrectedFrenet {},
                ReadOrientation::Fixed => SweepOrientation::Fixed {},
                ReadOrientation::Frenet => SweepOrientation::Frenet {},
                ReadOrientation::Auxiliary {
                    property,
                    tangent,
                    curvilinear,
                } => SweepOrientation::Auxiliary {
                    path: PathRef::Native(property),
                    tangent,
                    curvilinear,
                },
                ReadOrientation::Binormal(direction) => SweepOrientation::Binormal { direction },
            }),
            transition: Some(match transition {
                ReadTransition::Transformed => SweepTransition::Transformed,
                ReadTransition::RightCorner => SweepTransition::RightCorner,
                ReadTransition::RoundCorner => SweepTransition::RoundCorner,
            }),
            transformation: Some(match self.transformation {
                ReadTransformation::Constant => SweepTransformation::Constant,
                ReadTransformation::MultiSection => SweepTransformation::MultiSection,
                ReadTransformation::Linear => SweepTransformation::Linear,
                ReadTransformation::SShape => SweepTransformation::SShape,
                ReadTransformation::Interpolation => SweepTransformation::Interpolation,
            }),
            path_tangent: self.path_tangent,
            linearize: self.linearize.unwrap_or(false),
            twist: None,
            path_extent: None,
            guide_rail: None,
            taper: None,
            scale: None,
            allow_multi_profile_faces: self.allow_multi,
        }
    }
}

fn solid_section(profile: &ReadProfile) -> SweepSection {
    SweepSection::Profile(profile.planar())
}

fn sheet_section(profile: &ReadProfile) -> cadmpeg_ir::features::sweeps::SheetSweepSection {
    SweepSection::Profile(profile.planar())
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Option<ReadPipe>, CodecError> {
    let mut sections = links.sections(owner, properties);
    sections.dedup();
    if sections.is_empty() {
        return Ok(None);
    }
    let Some(path) = super::property(properties, "Spine")
        .or_else(|| super::property(properties, "Path"))
        .filter(|property| super::singular_operand(properties, &property.name).is_some())
    else {
        return Ok(None);
    };
    let part_design = kind.starts_with("PartDesign::");
    let solid = if part_design {
        true
    } else {
        required!(super::bool_selector(ctx, properties, "Solid", true)?)
    };
    let path_tangent = if part_design {
        required!(super::bool_selector(
            ctx,
            properties,
            "SpineTangent",
            false
        )?)
    } else {
        false
    };
    let auxiliary_spine_tangent = if part_design {
        required!(super::bool_selector(
            ctx,
            properties,
            "AuxiliarySpineTangent",
            false
        )?)
    } else {
        false
    };
    let auxiliary_curvilinear = if part_design {
        required!(super::bool_selector(
            ctx,
            properties,
            "AuxiliaryCurvilinear",
            true
        )?)
    } else {
        true
    };
    let transition_default = u64::from(kind == "Part::Sweep");
    let transition = if super::property(properties, "Transition").is_some() {
        Some(
            match super::integer_property(ctx, properties, "Transition")?
                .unwrap_or(transition_default)
            {
                0 => ReadTransition::Transformed,
                1 => ReadTransition::RightCorner,
                2 => ReadTransition::RoundCorner,
                _ => return Ok(None),
            },
        )
    } else {
        None
    };
    let orientation = if kind == "Part::Sweep" {
        if super::property(properties, "Frenet").is_some() {
            Some(
                if required!(super::bool_selector(ctx, properties, "Frenet", true)?) {
                    ReadOrientation::Frenet
                } else {
                    ReadOrientation::CorrectedFrenet
                },
            )
        } else {
            None
        }
    } else if super::property(properties, "Mode").is_some() {
        Some(
            match super::integer_property(ctx, properties, "Mode")?.unwrap_or(0) {
                0 => ReadOrientation::CorrectedFrenet,
                1 => ReadOrientation::Fixed,
                2 => ReadOrientation::Frenet,
                3 => {
                    let auxiliary =
                        required!(super::singular_operand(properties, "AuxiliarySpine"));
                    ReadOrientation::Auxiliary {
                        property: auxiliary.id.clone(),
                        tangent: auxiliary_spine_tangent,
                        curvilinear: auxiliary_curvilinear,
                    }
                }
                4 => ReadOrientation::Binormal(required!(super::vector_property(
                    ctx, properties, "Binormal"
                )?
                .and_then(|value| UnitVector3::normalized(value.get())))),
                _ => return Ok(None),
            },
        )
    } else {
        None
    };
    let transformation = if kind == "Part::Sweep" {
        ReadTransformation::Constant
    } else {
        match super::integer_property(ctx, properties, "Transformation")?.unwrap_or(0) {
            0 => ReadTransformation::Constant,
            1 => ReadTransformation::MultiSection,
            2 => ReadTransformation::Linear,
            3 => ReadTransformation::SShape,
            4 => ReadTransformation::Interpolation,
            _ => return Ok(None),
        }
    };
    let linearize = if !part_design && super::property(properties, "Linearize").is_some() {
        Some(required!(super::bool_selector(
            ctx,
            properties,
            "Linearize",
            false
        )?))
    } else {
        None
    };
    let allow_multi = if part_design {
        Some(required!(super::bool_selector(
            ctx,
            properties,
            "AllowMultiFace",
            false
        )?))
    } else {
        None
    };
    let boolean = solid.then(|| ReadBoolean::of(kind, links.starts_body));
    let unused_sections =
        (part_design && transformation != ReadTransformation::MultiSection && sections.len() > 1)
            .then(|| super::property(properties, "Sections"))
            .flatten()
            .map(|property| property.id.clone());
    Ok(Some(ReadPipe {
        sections,
        unused_sections,
        path: path.id.clone(),
        solid,
        path_tangent,
        orientation,
        transition,
        transformation,
        linearize,
        allow_multi,
        boolean,
        family: if part_design {
            PipeFamily::PartDesign
        } else {
            PipeFamily::Part
        },
    }))
}
