// SPDX-License-Identifier: Apache-2.0
//! Coils in the v11 design layer (§6.3).

use cadmpeg_ir::design::construction::{kinds, Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::shared::RadialDimension;
use cadmpeg_ir::design::ops::swept::{
    Apex, HelicalSection, HelicalSweep, Helix, HelixLaw, HelixShape, HelixStart, HelixTaper,
    SectionPlacement, SectionShape, SpiralLaw,
};
use cadmpeg_ir::design::options::{BodyForm, Hand, NativeOptions, SolidOutput};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::geometry::parallel::planes;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::Exactness;

use super::body::{input, output, Source, TARGET_BODIES};
use crate::design::datum::Frame;
use crate::loss::F3dLossCode;
use crate::records::feature::coil::{
    DesignCoilExtent, DesignCoilScope, DesignCoilSection, DesignCoilSectionPlacement,
};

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
    let (shape, reversed) = shape(source);
    let helix = Helix {
        placement: placement(stored, reversed, source),
        start: Some(HelixStart::Radius {
            radius: diameter.map(|id| RadialDimension::Diameter(Dimension::Parameter(id))),
            angle: None,
        }),
        shape,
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

/// The stored frame, turned a half turn about its x axis where the helix
/// advances against the stored axis.
fn placement(
    stored: &DesignCoilScope,
    reversed: bool,
    source: &mut Source<'_>,
) -> Construction<kinds::Frame> {
    let support = stored
        .placement
        .as_ref()
        .map(|placement| placement.selection_record_index);
    let frame = stored
        .placement
        .as_ref()
        .map(|placement| *placement.transform())
        .or_else(|| stored.transform.as_ref().map(|stored| stored.transform))
        .map(Frame::from);
    let resolved = frame.and_then(|frame| {
        let advancing = if reversed {
            frame.turned_about_x()
        } else {
            frame
        };
        advancing.coordinate_system(&source.read.tolerances)
    });
    if reversed && resolved.is_some() {
        source.mark("value.helix.placement.resolved", Exactness::Derived);
    }
    if support.is_some() && resolved.is_none() {
        source.unstated("the placement frame");
    }
    let reference = match (support, &resolved) {
        (Some(support), _) => {
            let pick = stored
                .placement
                .as_ref()
                .and_then(|placement| source.read.coil_support(source.scope, placement));
            Some(match pick {
                Some((pick, plane)) => {
                    if !frame
                        .and_then(|frame| frame.plane(&source.read.tolerances))
                        .is_some_and(|base| coplanar(&base, &plane))
                    {
                        source.assume(
                            F3dLossCode::CoilSupportSelectionAssumed,
                            "the placement selection's sole persistent identity is read as its registered origin plane although the stored frame does not lie on that plane (DR-4065H)",
                        );
                    }
                    source.selection(vec![pick], "the placement")
                }
                None => source.records([support], "the placement"),
            })
        }
        (None, Some(_)) => None,
        (None, None) => Some(source.unread("the placement")),
    };
    Construction::new(
        reference
            .map(|reference| input(reference, None))
            .into_iter()
            .collect(),
        resolved,
    )
}

/// Whether two planes are the same plane, with either sense of the normal.
fn coplanar(left: &PlaneValue, right: &PlaneValue) -> bool {
    const EPS_NORMAL: f64 = 1.0e-9;
    const EPS_DISTANCE_MM: f64 = 1.0e-6;
    planes(
        (right.origin.get(), right.normal),
        (left.origin.get(), left.normal),
        EPS_NORMAL,
    )
    .is_some_and(|(_, distance)| distance.abs() <= EPS_DISTANCE_MM)
}

/// A driving length of the helix: the parameter of a positive value, else the
/// magnitude of a negative value, which advances the helix against the axis of
/// its stored frame.
struct Driving {
    length: Dimension<PositiveLength>,
    reversed: bool,
}

fn driving(role: &str, operand: &'static str, source: &mut Source<'_>) -> Option<Driving> {
    let found = source
        .role(role, &ValueKind::Quantity(Quantity::LENGTH))
        .and_then(|parameter| match &parameter.value {
            Some(ParameterValue::Number(value)) if value.get() > 0.0 => Some(Driving {
                length: Dimension::Parameter(parameter.id.clone()),
                reversed: false,
            }),
            Some(ParameterValue::Number(value)) => Some(Driving {
                length: Dimension::Literal(PositiveLength::new(-value.get())?),
                reversed: true,
            }),
            _ => None,
        });
    if found.is_none() {
        source.unstated(operand);
    }
    found
}

/// The driving lengths of one law, where they advance the same way along the
/// stored axis, and whether that way is against it.
fn agreeing<const N: usize>(
    lengths: [(Option<Driving>, &'static str, &'static str); N],
    source: &mut Source<'_>,
) -> ([Option<Dimension<PositiveLength>>; N], bool) {
    let reversed = lengths
        .iter()
        .filter_map(|(length, _, _)| length.as_ref().map(|length| length.reversed));
    let (any, all) = reversed.fold((false, true), |(any, all), reversed| {
        (any || reversed, all && reversed)
    });
    let agree = !any || all;
    let lengths = lengths.map(|(length, operand, field)| {
        let length = length?;
        if !agree {
            source.unstated(operand);
            return None;
        }
        if length.reversed {
            source.mark(field, Exactness::Derived);
        }
        Some(length.length)
    });
    (lengths, any && agree)
}

const HEIGHT: &str = "value.helix.shape.value.law.value.height";
const PITCH: &str = "value.helix.shape.value.law.value.pitch";

/// The path that the two driving dimensions state, and whether the helix
/// advances against the axis of its stored frame.
fn shape(source: &mut Source<'_>) -> (HelixShape, bool) {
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
    let (law, reversed) = match source.scope.coil_extent() {
        Some(DesignCoilExtent::RevolutionsHeight) => {
            let height = driving("Height", "the height", source);
            let ([height], reversed) = agreeing([(height, "the height", HEIGHT)], source);
            let turns = turns(source);
            (HelixLaw::HeightTurns { height, turns }, reversed)
        }
        Some(DesignCoilExtent::RevolutionsPitch) => {
            let pitch = driving("Pitch", "the pitch", source);
            let ([pitch], reversed) = agreeing([(pitch, "the pitch", PITCH)], source);
            let turns = turns(source);
            (HelixLaw::PitchTurns { pitch, turns }, reversed)
        }
        Some(DesignCoilExtent::HeightPitch) => {
            let pitch = driving("Pitch", "the pitch", source);
            let height = driving("Height", "the height", source);
            let ([pitch, height], reversed) = agreeing(
                [(pitch, "the pitch", PITCH), (height, "the height", HEIGHT)],
                source,
            );
            (HelixLaw::PitchHeight { pitch, height }, reversed)
        }
        Some(DesignCoilExtent::Spiral) => {
            let shape = HelixShape::Spiral {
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
            return (shape, false);
        }
        None => {
            source.unstated("the driving dimensions");
            let shape = HelixShape::Helix {
                law: None,
                taper: None,
            };
            return (shape, false);
        }
    };
    let taper = parameter("TaperAngle", Quantity::ANGLE, |_| true, "the taper", source);
    let shape = HelixShape::Helix {
        law: Some(law),
        taper: taper.map(|id| HelixTaper::Angle(Dimension::Parameter(id))),
    };
    (shape, reversed)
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
    let groups = source.read.groups(scope).iter().copied().filter(|group| {
        scope.coil_target_group_admits(group.role(), group.scope_reference_ordinal)
    });
    let groups = groups.collect::<Vec<_>>();
    let held = groups.iter().any(|group| !group.members().is_empty());
    let targets = source.targets(operation, held, |source| {
        let group = match groups.as_slice() {
            [group] => Some(*group),
            _ => None,
        };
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
        source.members(group, TARGET_BODIES)
    });
    output(operation, Some(BodyForm::Solid), targets)
}

#[cfg(test)]
mod tests;
