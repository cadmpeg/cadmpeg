// SPDX-License-Identifier: Apache-2.0
//! Coils in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{
    Apex, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixStart, HelixTaper,
    SectionPlacement, SectionShape, SpiralLaw,
};
use cadmpeg_ir::design::options::{BodyForm, Hand, NativeOptions, SolidOutput, Targets};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::Anchor;
use cadmpeg_ir::design::units::{Quantity, ValueKind};

use super::body::{construction, input, output, Source};
use crate::design::datum::Frame;
use crate::loss::F3dLossCode;
use crate::records::feature::coil::{
    DesignCoilExtent, DesignCoilScope, DesignCoilSection, DesignCoilSectionPlacement,
};
use crate::records::feature::extrude::DesignExtrudeOperation;

/// The parameter of `quantity` with `role`, where `admits` holds for its value.
fn parameter(
    role: &str,
    quantity: Quantity,
    admits: impl Fn(f64) -> bool,
    operand: &'static str,
    source: &mut Source<'_>,
) -> Option<ParameterId> {
    let found = source
        .role(role, &ValueKind::Quantity(quantity))
        .filter(|parameter| {
            matches!(&parameter.value, Some(ParameterValue::Number(value)) if admits(value.get()))
        })
        .map(|parameter| parameter.id.clone());
    if found.is_none() {
        source.unstated(operand);
    }
    found
}

fn positive(value: f64) -> bool {
    value > 0.0
}

pub(super) fn coil(stored: &DesignCoilScope, source: &mut Source<'_>) -> FeatureOperation {
    let size = parameter(
        "SectionSize",
        Quantity::LENGTH,
        positive,
        "the section size",
        source,
    )
    .map(Dimension::Parameter);
    let section = match source.scope.coil_section() {
        Some(DesignCoilSection::Circular) => SectionShape::Circle {
            diameter: size,
            inner_diameter: None,
        },
        Some(DesignCoilSection::Square) => SectionShape::Square { size },
        Some(DesignCoilSection::ExternalTriangle) => SectionShape::Triangle {
            size,
            apex: Some(Apex::Outward),
        },
        Some(DesignCoilSection::InternalTriangle) => SectionShape::Triangle {
            size,
            apex: Some(Apex::Inward),
        },
        None => {
            source.unstated("the section");
            SectionShape::Native(cadmpeg_core::nonblank_literal!("f3d:coil-section"))
        }
    };
    let section_placement = source
        .scope
        .coil_section_placement()
        .map(|stored| match stored {
            DesignCoilSectionPlacement::Inside => SectionPlacement::Inside,
            DesignCoilSectionPlacement::Center => SectionPlacement::Center,
            DesignCoilSectionPlacement::Outside => SectionPlacement::Outside,
        });
    if section_placement.is_none() {
        source.unstated("the section position");
    }
    let diameter = parameter(
        "Diameter",
        Quantity::LENGTH,
        positive,
        "the diameter",
        source,
    );
    if source.scope.coil_has_short_compact_prologue() {
        source.assume(
            F3dLossCode::CoilShortControlsAssumed,
            "the short form is read through the compact discriminator lanes although its control bytes are not read (DR-800)",
        );
    }
    let hand = source
        .scope
        .coil_clockwise()
        .map(|clockwise| Dimension::Literal(if clockwise { Hand::Right } else { Hand::Left }));
    if hand.is_none() {
        source.unstated("the turning sense");
    }
    let helix = Helix {
        placement: placement(stored, source),
        start: Some(HelixStart::Radius {
            radius: diameter.map(|id| RadialDimension::Diameter(Dimension::Parameter(id))),
            angle: None,
        }),
        shape: shape(source),
        hand,
    };
    let output = result(source);
    FeatureOperation::HelicalSweep(Box::new(HelicalSweep {
        section: HelicalSection::Generated {
            shape: section,
            placement: section_placement,
        },
        helix,
        output,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn placement(stored: &DesignCoilScope, source: &mut Source<'_>) -> Construction<kinds::Frame> {
    let support = stored
        .placement
        .as_ref()
        .map(|placement| placement.selection_record_index);
    let resolved = stored
        .placement
        .as_ref()
        .map(|placement| *placement.transform())
        .or_else(|| stored.transform.as_ref().map(|stored| stored.transform))
        .and_then(|matrix| Frame::from(matrix).coordinate_system());
    let reference = match (support, &resolved) {
        (Some(support), _) => Some(source.records([support], "the placement")),
        (None, Some(_)) => None,
        (None, None) => Some(source.unread("the placement")),
    };
    construction(
        reference
            .map(|reference| input(reference, None))
            .into_iter()
            .collect(),
        resolved,
    )
}

/// The path that the two driving dimensions state. A coil travels along the
/// axis of its frame, so a driving length that is not positive states no size.
fn shape(source: &mut Source<'_>) -> HelixShape {
    let length = |role, operand, source: &mut Source<'_>| {
        parameter(role, Quantity::LENGTH, positive, operand, source).map(Dimension::Parameter)
    };
    let turns = |source: &mut Source<'_>| {
        parameter(
            "Revolutions",
            Quantity::REAL,
            positive,
            "the revolutions",
            source,
        )
        .map(Dimension::Parameter)
    };
    let law = match source.scope.coil_extent() {
        Some(DesignCoilExtent::RevolutionsHeight) => HelixLaw::HeightTurns {
            height: length("Height", "the height", source),
            turns: turns(source),
        },
        Some(DesignCoilExtent::RevolutionsPitch) => HelixLaw::PitchTurns {
            pitch: length("Pitch", "the pitch", source),
            turns: turns(source),
        },
        Some(DesignCoilExtent::HeightPitch) => HelixLaw::PitchHeight {
            pitch: length("Pitch", "the pitch", source),
            height: length("Height", "the height", source),
        },
        Some(DesignCoilExtent::Spiral) => {
            return HelixShape::Spiral {
                law: Some(SpiralLaw::PitchTurns {
                    pitch: parameter(
                        "Pitch",
                        Quantity::LENGTH,
                        |value| value != 0.0,
                        "the pitch",
                        source,
                    )
                    .map(Dimension::Parameter),
                    turns: turns(source),
                }),
            };
        }
        None => {
            source.unstated("the driving dimensions");
            return HelixShape::Helix {
                law: None,
                taper: None,
            };
        }
    };
    let taper = parameter("TaperAngle", Quantity::ANGLE, |_| true, "the taper", source);
    HelixShape::Helix {
        law: Some(law),
        taper: taper.map(|id| HelixTaper::Angle(Dimension::Parameter(id))),
    }
}

fn result(source: &mut Source<'_>) -> SolidOutput {
    let scope = source.scope;
    let Some(operation) = scope.coil_operation() else {
        source.unstated("the result operation");
        return SolidOutput {
            body: Some(BodyForm::Solid),
            boolean: None,
        };
    };
    let mut groups = source.read.groups(scope).iter().copied().filter(|group| {
        scope.coil_target_group_admits(group.role(), group.scope_reference_ordinal)
    });
    let group = groups.next().filter(|_| groups.next().is_none());
    let targets = match operation {
        DesignExtrudeOperation::NewBody => Targets::unread(Anchor::Input),
        _ => {
            if let Some(group) = group.filter(|group| group.members().len() != 1) {
                source.assume(
                    F3dLossCode::CoilTargetMembersAssumed,
                    format_args!(
                        "group {} of {} members is read as the target bodies",
                        group.record_index,
                        group.members().len()
                    ),
                );
            }
            Targets::Selected(source.members(group, "the target bodies"))
        }
    };
    output(operation, Some(BodyForm::Solid), targets)
}

#[cfg(test)]
mod tests;
