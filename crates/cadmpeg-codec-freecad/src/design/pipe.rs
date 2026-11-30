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
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation};
use cadmpeg_ir::units::UnitVector3;

use super::extrude::{ReadBoolean, ReadProfile};
use super::PropertyRecord;

macro_rules! required {
    ($value:expr) => {
        match $value {
            Some(value) => value,
            None => return Ok(None),
        }
    };
}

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
    pub(super) linearize: bool,
    pub(super) allow_multi: Option<bool>,
    /// `None` for a sheet sweep, which has no boolean.
    pub(super) boolean: Option<ReadBoolean>,
    family: PipeFamily,
}

impl ReadPipe {
    /// The feature-arena copy.
    pub(super) fn arena(&self) -> FeatureDefinition {
        let shape = if let Some(boolean) = self.boolean {
            SweepShape::Solid {
                op: match boolean {
                    ReadBoolean::NewBody => SolidSweepOperation::NewBody,
                    ReadBoolean::Join => SolidSweepOperation::Join,
                    ReadBoolean::Cut => SolidSweepOperation::Cut,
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
        FeatureDefinition::Operation(FeatureOperation::Sweep {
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
            linearize: self.linearize,
            twist: None,
            path_extent: None,
            guide_rail: None,
            taper: None,
            scale: None,
            allow_multi_profile_faces: self.allow_multi,
        })
    }
}

fn solid_section(profile: &ReadProfile) -> SweepSection {
    SweepSection::Profile(super::extrude::as_planar(profile))
}

fn sheet_section(profile: &ReadProfile) -> cadmpeg_ir::features::sweeps::SheetSweepSection {
    SweepSection::Profile(super::extrude::as_planar(profile))
}

/// Whether `definition` still carries the pipe. A cycle or a malformed refine
/// replaces it, and the design then has no pipe record.
pub(super) fn holds_pipe(definition: &FeatureDefinition) -> bool {
    matches!(
        definition,
        FeatureDefinition::Operation(FeatureOperation::Sweep { .. })
            | FeatureDefinition::PostProcess {
                operation: FeatureOperation::Sweep { .. },
                ..
            }
    )
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    kind: &str,
    owner: &str,
    properties: &[&PropertyRecord],
    links: &super::extrude::Links<'_>,
) -> Result<Option<ReadPipe>, CodecError> {
    let mut sections =
        super::extrude::read_sections(owner, properties, links.sketch_ids, links.dependencies);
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
    let linearize = if kind == "Part::Sweep" {
        required!(super::bool_selector(ctx, properties, "Linearize", false)?)
    } else {
        false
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
    let boolean = solid.then(|| super::recorded_boolean(kind, links.starts_body));
    Ok(Some(ReadPipe {
        sections,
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
