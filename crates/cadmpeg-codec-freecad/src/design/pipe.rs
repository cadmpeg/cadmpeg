// SPDX-License-Identifier: Apache-2.0
//! A pipe or sweep as its properties store it.
//!
//! In the design statement one section is a sweep, and several sections are a
//! loft along the path.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::units::UnitVector3;

use super::operand::{allow_multi, Links, ReadBoolean, ReadMultiFace, ReadPath, ReadProfile};
use super::PropertyRecord;

/// How the section is held to the path.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum ReadOrientation {
    CorrectedFrenet,
    Fixed,
    Frenet,
    Auxiliary {
        /// The `AuxiliarySpine` property.
        path: ReadPath,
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
pub(super) enum PipeFamily {
    /// `Part::Sweep`. Absent `Frenet` is Frenet; absent `Transition` is a right corner.
    Part,
    /// `PartDesign` pipe. Absent `Mode` is corrected Frenet; absent `Transition` is transformed.
    PartDesign,
}

/// One pipe or sweep. The sections are deduplicated; the first is the
/// primary section. An absent orientation or transition stays `None`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadPipe {
    pub(super) sections: Vec<ReadProfile>,
    /// The `Sections` property, where a part-design pipe stores sections its
    /// transformation does not use. The pipe then sweeps the first section.
    pub(super) unused_sections: Option<String>,
    /// The `Spine` or `Path` property.
    pub(super) path: ReadPath,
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
    pub(super) allow_multi: ReadMultiFace,
    /// `None` for a sheet sweep, which has no boolean.
    pub(super) boolean: Option<ReadBoolean>,
    pub(super) family: PipeFamily,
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
    let Some(path) = super::operand::PATH_CARRIERS
        .iter()
        .find_map(|name| super::property(properties, name))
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
                    let auxiliary = required!(super::singular_operand(
                        properties,
                        super::operand::AUXILIARY_CARRIER
                    ));
                    ReadOrientation::Auxiliary {
                        path: ReadPath::unresolved(links.selection(auxiliary)),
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
    let allow_multi = required!(allow_multi(ctx, kind, properties)?);
    let boolean = solid.then(|| ReadBoolean::of(kind, links.starts()));
    let unused_sections =
        (part_design && transformation != ReadTransformation::MultiSection && sections.len() > 1)
            .then(|| super::property(properties, super::operand::SECTION_CARRIERS[1]))
            .flatten()
            .map(|property| property.id.clone());
    Ok(Some(ReadPipe {
        sections,
        unused_sections,
        path: ReadPath::unresolved(links.selection(path)),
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
