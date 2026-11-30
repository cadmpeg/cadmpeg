// SPDX-License-Identifier: Apache-2.0
//! Sweeps and pipes in the v11 design layer (§6.3).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    PathExtent, ScalingLaw, SectionShape, SpineLimits, Sweep, SweepControls, SweepGuide,
    SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, NativeOption, NativeOptions, SolidOutput, Thickness, ThinWall, WallSide,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::operation_settings::BooleanOp;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Fraction};

use super::body::Source;
use super::swept;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::path_features::{
    DesignPipeConstruction, DesignPipeSection, DesignPipeSectionShape,
};
use crate::records::feature::scope::DesignSweepScope;
use crate::records::topology::extrude_selection::DesignOperandRole;

fn boolean(operation: DesignExtrudeOperation) -> BooleanOp {
    match operation {
        DesignExtrudeOperation::Join => BooleanOp::Join,
        DesignExtrudeOperation::Cut => BooleanOp::Cut,
        DesignExtrudeOperation::Intersect => BooleanOp::Intersect,
        DesignExtrudeOperation::NewBody => BooleanOp::NewBody,
    }
}

/// The path and the guide rail of the scope, in the order of its reference
/// table.
fn paths(source: &mut Source<'_>) -> [Option<OrderedSelection>; 2] {
    let groups = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5)
        .collect::<Vec<_>>();
    let operand = |index: usize, operand, source: &mut Source<'_>| {
        groups
            .get(index)
            .map(|group| source.members(Some(group), operand))
    };
    if groups.len() > 2 {
        return [None, None];
    }
    [
        operand(0, "the path", source),
        operand(1, "the guide rail", source),
    ]
}

/// The pair of fractions that the lanes `along` and `against` hold.
fn extent(along: Lane, against: Lane, source: &Source<'_>) -> PathExtent {
    let fraction = |(value, record): Lane| {
        let value = value.get();
        Some(source.owned(Fraction::new(value)?, value, Quantity::REAL, record))
    };
    PathExtent {
        along: fraction(along),
        against: fraction(against),
    }
}

/// A scalar of a scope and its owner record.
type Lane = (FiniteReal, u32);

pub(super) fn sweep(
    stored: &DesignSweepScope,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let construction = stored.construction.as_ref()?;
    let lanes = construction
        .values
        .iter()
        .copied()
        .zip(construction.record_indexes.iter().copied())
        .collect::<Vec<_>>();
    let (along, against, turn) = match lanes.as_slice() {
        [along, against] => (*along, *against, None),
        [along, against, along_rail, against_rail, twist, taper] => (
            *along,
            *against,
            Some([*along_rail, *against_rail, *twist, *taper]),
        ),
        _ => return None,
    };
    let body = source.read.form(source.feature).or_else(|| {
        (construction.operation != DesignExtrudeOperation::NewBody).then_some(BodyForm::Solid)
    });
    if body.is_none() {
        source.unstated("the body form");
    }
    let [path, rail] = paths(source);
    let guide = source.group(DesignOperandRole::FACES);
    // A guide surface form holds the profile selection beside the sketch
    // record that carries it.
    let carrier = stored.sweep_profile.as_ref();
    let mut profiles = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| {
            group.role() == DesignOperandRole::PROFILE
                && (guide.is_none()
                    || carrier.is_none_or(|carrier| {
                        !group
                            .members()
                            .iter()
                            .map(|member| member.value)
                            .eq([carrier.record_index])
                    }))
        });
    let profile = profiles
        .next()
        .filter(|_| profiles.next().is_none())
        .and_then(|group| source.read.profile(source.scope, group, carrier));
    let orientation = guide
        .map(|guide| SweepOrientation::Surface(source.members(Some(guide), "the guide surface")));
    if orientation.is_none() {
        source.unstated("the orientation");
    }
    let angle = |(value, record): Lane, source: &Source<'_>| {
        let value = value.get();
        (value != 0.0).then_some(())?;
        Some(source.owned(Angle::new(value)?, value, Quantity::ANGLE, record))
    };
    Some(FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Profile(match profile {
            Some(profile) => profile,
            None => source.unread("the profile"),
        }),
        path: match path {
            Some(path) => path,
            None => source.unread("the path"),
        },
        controls: SweepControls {
            orientation,
            twist: turn
                .and_then(|[_, _, twist, _]| angle(twist, source))
                .map(Twist::Angle),
            scaling: turn
                .and_then(|[_, _, _, taper]| angle(taper, source))
                .map(ScalingLaw::Taper),
        },
        guides: rail
            .into_iter()
            .map(|path| SweepGuide {
                path,
                extent: turn.map(|[along, against, ..]| extent(along, against, source)),
            })
            .collect(),
        extent: Some(extent(along, against, source)),
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: SolidOutput {
            body,
            ..swept::output(boolean(construction.operation), None)
        },
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

pub(super) fn pipe(stored: &DesignPipeConstruction, source: &mut Source<'_>) -> FeatureOperation {
    let [along, against, size, thickness] = stored.record_indexes;
    let value = |record, quantity: Quantity, source: &Source<'_>| {
        source
            .owner(record, &ValueKind::Quantity(quantity))
            .map(|parameter| parameter.id.clone())
    };
    let mut native_options = NativeOptions::new();
    let size = value(size, Quantity::LENGTH, source);
    if size.is_none() {
        source.unstated("the section size");
    }
    let length = size.clone().map(Dimension::Parameter);
    let shape = match stored.section.and_then(DesignPipeSection::shape) {
        Some(DesignPipeSectionShape::Circular) => SectionShape::Circle {
            diameter: length,
            inner_diameter: None,
        },
        Some(DesignPipeSectionShape::Square) => SectionShape::Square { size: length },
        Some(DesignPipeSectionShape::Triangular) => SectionShape::Triangle {
            size: length,
            apex: None,
        },
        None => {
            if let Some(size) = size {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:section_size"),
                    NativeOption::Length(Dimension::Parameter(size)),
                );
            }
            SectionShape::Native(cadmpeg_core::nonblank_literal!("f3d:pipe-section"))
        }
    };
    let wall = stored.is_hollow.then(|| {
        let thickness = value(thickness, Quantity::LENGTH, source);
        if thickness.is_none() {
            source.unstated("the section thickness");
        }
        BodyForm::Thin(ThinWall {
            thickness: Thickness::OneSide {
                value: thickness.map(Dimension::Parameter),
                side: Some(WallSide::Inside),
            },
            ends: None,
            corner_round: None,
        })
    });
    let [along, against] = [along, against].map(|record| value(record, Quantity::REAL, source));
    if along.is_none() || against.is_none() {
        source.unstated("a fraction of the path");
    }
    let [path, _] = paths(source);
    source.unstated("the orientation");
    FeatureOperation::Sweep(Box::new(Sweep {
        section: SweepSection::Generated { shape, turn: None },
        path: match path {
            Some(path) => path,
            None => source.unread("the path"),
        },
        controls: SweepControls {
            orientation: None,
            twist: None,
            scaling: None,
        },
        guides: Vec::new(),
        extent: Some(PathExtent {
            along: along.map(Dimension::Parameter),
            against: against.map(Dimension::Parameter),
        }),
        placement: None,
        limits: SpineLimits {
            start: None,
            end: None,
        },
        transition: None,
        output: SolidOutput {
            body: Some(wall.unwrap_or(BodyForm::Solid)),
            ..swept::output(boolean(stored.operation), None)
        },
        native_options,
        source_settings: NativeOptions::new(),
    }))
}
