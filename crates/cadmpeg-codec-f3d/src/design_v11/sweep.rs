// SPDX-License-Identifier: Apache-2.0
//! Sweeps and pipes in the v11 design layer (§6.3).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::swept::{
    PathExtent, ScalingLaw, SectionShape, SpineLimits, Sweep, SweepControls, SweepGuide,
    SweepOrientation, SweepSection, Twist,
};
use cadmpeg_ir::design::options::{
    BodyForm, NativeOption, NativeOptions, Targets, Thickness, ThinWall, WallSide,
};
use cadmpeg_ir::design::selection::OrderedSelection;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{Angle, FiniteReal, Fraction, PositiveLength};

use super::body::{names_bodies, output, Source, MM_PER_CM, TARGET_BODIES};
use super::extrude::profile_place;
use crate::design::extrude_travel::profile_and_bodies_read;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::path_features::{
    DesignPipeConstruction, DesignPipeSection, DesignPipeSectionShape, DesignStoredFlag,
    DesignSweepOrientation, DesignSweepOrientationKind, DesignSweepProfileScaling,
};
use cadmpeg_f3d_native::records::feature::scope::DesignSweepScope;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

fn paths(source: &mut Source<'_>) -> [Option<OrderedSelection>; 2] {
    let groups = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| {
            group.role() == DesignOperandRole::ROLE_0X5
                && source.scope.sweep_guide_faces() != Some(group.record_index)
        })
        .collect::<Vec<_>>();
    let operand = |index: usize, operand, source: &mut Source<'_>| {
        groups
            .get(index)
            .map(|group| profile_place::members(group, operand, source))
    };
    if groups.len() > 2 {
        return [None, None];
    }
    [
        operand(0, "the path", source),
        operand(1, "the guide rail", source),
    ]
}

fn rail_alone(operation: DesignExtrudeOperation, source: &Source<'_>) -> bool {
    let groups = source.read.groups(source.scope);
    let mut paths = groups
        .iter()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X5);
    let (Some(path), None) = (paths.next(), paths.next()) else {
        return false;
    };
    source
        .scope
        .unclosed_group_precedes(path.scope_reference_ordinal)
        && profile_and_bodies_read(operation, groups.iter().copied())
}

fn extent(along: Lane, against: Lane, source: &Source<'_>) -> PathExtent {
    let fraction = |(value, record): Lane| {
        let value = value.get();
        if let Some(fraction) = Fraction::new(value) {
            return Some(source.owned(fraction, value, Quantity::REAL, record));
        }
        // No literal states an end past the path. A parameter does.
        match source.linked((), value, Quantity::REAL, record) {
            Dimension::Parameter(id) if value > 1.0 => Some(Dimension::Parameter(id)),
            _ => None,
        }
    };
    PathExtent {
        along: fraction(along),
        against: fraction(against),
        ..PathExtent::new()
    }
}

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
    let body = source.stored_form(construction.operation, construction.solid_flag);
    let [path, rail] = match paths(source) {
        [Some(rail), None] if rail_alone(construction.operation, source) => [None, Some(rail)],
        read => read,
    };
    let paired_guide = source.group(DesignOperandRole::FACES);
    let guide = construction
        .guide_faces
        .and_then(|record| source.read.group_at(source.scope, record))
        .or(paired_guide);
    let carrier = stored.sweep_profile.as_ref();
    let mut profiles = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| {
            group.role() == DesignOperandRole::PROFILE
                && (paired_guide.is_none()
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
        .and_then(|group| {
            let mut profile = source.read.profile(source.scope, group, carrier)?;
            profile_place::state_group(&mut profile, group, source);
            Some(profile)
        });
    let orientation = match guide {
        Some(guide) => Some(SweepOrientation::Surface(
            source.members(Some(guide), "the guide surface"),
        )),
        None => construction
            .orientation
            .and_then(DesignSweepOrientation::kind)
            .map(|kind| match kind {
                DesignSweepOrientationKind::Parallel => SweepOrientation::Fixed,
                DesignSweepOrientationKind::Perpendicular
                | DesignSweepOrientationKind::RailToPathEnd
                | DesignSweepOrientationKind::RailFullExtent => SweepOrientation::FollowPath,
            }),
    };
    if orientation.is_none() {
        source.unstated("the orientation");
    }
    let stored_orientation = construction
        .orientation
        .and_then(DesignSweepOrientation::kind);
    let names_rail = stored_orientation.is_some_and(DesignSweepOrientationKind::follows_rail);
    if stored_orientation.is_some() && guide.is_none() && (names_rail || rail.is_some()) {
        source.assume(
            F3dLossCode::FeatureSweepRailTurnAssumed,
            "its section is assumed to keep the stated orientation, without a turn toward the guide rail",
        );
    }
    if names_rail && rail.is_none() {
        source.unstated("the guide rail");
    }
    let path_extent = extent(along, against, source);
    if path_extent.along.is_none() || path_extent.against.is_none() {
        source.unstated("a fraction of the path");
    }
    let rail_extent = turn
        .filter(|_| rail.is_some())
        .map(|[along, against, ..]| extent(along, against, source));
    if rail_extent
        .as_ref()
        .is_some_and(|extent| extent.along.is_none() || extent.against.is_none())
    {
        source.unstated("a fraction of the guide rail");
    }
    if let Some([_, _, twist, taper]) = turn {
        for ((value, record), operand) in [(twist, "twist angle"), (taper, "taper angle")] {
            if value.get() == 0.0 {
                let parameter = source.owner(record, &ValueKind::Quantity(Quantity::ANGLE));
                source.charge_zero(parameter, operand);
            }
        }
    }
    let angle = |(value, record): Lane, source: &Source<'_>| {
        let value = value.get();
        (value != 0.0).then_some(())?;
        Some(source.owned(Angle::new(value)?, value, Quantity::ANGLE, record))
    };
    let taper = turn.and_then(|[_, _, _, taper]| angle(taper, source));
    let rail_scaling = construction.profile_scaling.and_then(rail_scaling);
    if (names_rail || rail.is_some())
        && (construction.profile_scaling.is_none() || (taper.is_some() && rail_scaling.is_some()))
    {
        source.unstated("the profile scaling of the guide rail");
    }
    let mut native_options = NativeOptions::new();
    if stored_orientation == Some(DesignSweepOrientationKind::RailFullExtent) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:sweep_rail_full_extent"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
    }
    if construction.chain_selection.and_then(DesignStoredFlag::set) == Some(false) {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:is_chain_selection"),
            NativeOption::Bool(Dimension::Literal(false)),
        );
    }
    let targets = targets(construction.operation, source);
    Some(FeatureOperation::Sweep(Box::new(Sweep {
        guides: rail
            .into_iter()
            .map(|path| SweepGuide {
                extent: rail_extent.clone(),
                ..SweepGuide::new(path)
            })
            .collect(),
        extent: Some(path_extent),
        native_options,
        ..Sweep::new(
            SweepSection::Profile(match profile {
                Some(profile) => profile,
                None => source.unread("the profile"),
            }),
            match path {
                Some(path) => path,
                None => source.unread("the path"),
            },
            SweepControls {
                orientation,
                twist: turn
                    .and_then(|[_, _, twist, _]| angle(twist, source))
                    .map(Twist::Angle),
                scaling: taper.map(ScalingLaw::Taper).or(rail_scaling),
                ..SweepControls::new()
            },
            SpineLimits::new(),
            output(construction.operation, body, targets),
        )
    })))
}

fn targets(operation: DesignExtrudeOperation, source: &mut Source<'_>) -> Targets {
    source.targets(operation, source.holds_bodies(), |source| {
        let mut groups = source
            .read
            .groups(source.scope)
            .iter()
            .copied()
            .filter(|group| names_bodies(group.role()));
        let group = groups.next().filter(|_| groups.next().is_none());
        source.members(group, TARGET_BODIES)
    })
}

fn rail_scaling(scaling: DesignSweepProfileScaling) -> Option<ScalingLaw> {
    match scaling {
        DesignSweepProfileScaling::Scale => Some(ScalingLaw::Native(
            cadmpeg_core::nonblank_literal!("f3d:sweep_rail_scale"),
        )),
        DesignSweepProfileScaling::Stretch => Some(ScalingLaw::Native(
            cadmpeg_core::nonblank_literal!("f3d:sweep_rail_stretch"),
        )),
        DesignSweepProfileScaling::None => None,
    }
}

pub(super) fn pipe(stored: &DesignPipeConstruction, source: &mut Source<'_>) -> FeatureOperation {
    let [along, against, size, thickness] = stored.record_indexes;
    let mut native_options = NativeOptions::new();
    let length = |record, source: &mut Source<'_>| {
        source.scalar(record, Quantity::LENGTH, |value| {
            PositiveLength::new(value * MM_PER_CM)
        })
    };
    let size = length(size, source);
    if size.is_none() {
        source.unstated("the section size");
    }
    let shape = match stored.section.and_then(DesignPipeSection::shape) {
        Some(DesignPipeSectionShape::Circular) => SectionShape::Circle {
            diameter: size,
            inner_diameter: None,
        },
        Some(DesignPipeSectionShape::Square) => SectionShape::Square { size },
        Some(DesignPipeSectionShape::Triangular) => SectionShape::Triangle { size, apex: None },
        None => {
            if let Some(size) = size {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:section_size"),
                    NativeOption::Length(match size {
                        Dimension::Literal(size) => Dimension::Literal(size.into()),
                        Dimension::Parameter(id) => Dimension::Parameter(id),
                        Dimension::Negated(id) => Dimension::Negated(id),
                    }),
                );
            }
            SectionShape::Native(cadmpeg_core::nonblank_literal!("f3d:pipe-section"))
        }
    };
    let wall = stored.is_hollow.then(|| {
        let thickness = length(thickness, source);
        if thickness.is_none() {
            source.unstated("the section thickness");
        }
        BodyForm::Thin(ThinWall::new(Thickness::OneSide {
            value: thickness,
            side: Some(WallSide::Inside),
        }))
    });
    let [along, against] =
        [along, against].map(|record| source.scalar(record, Quantity::REAL, Fraction::new));
    if along.is_none() || against.is_none() {
        source.unstated("a fraction of the path");
    }
    let fractions = [0, 1].map(|slot| {
        source
            .read
            .scalar_owner(source.scope, stored.record_indexes[slot])
            .map(|owner| owner.evaluated_value().get())
    });
    let whole_path = stored.point_selection.is_none()
        && fractions.contains(&Some(1.0))
        && fractions
            .iter()
            .all(|fraction| matches!(fraction, Some(value) if *value == 0.0 || *value == 1.0));
    if (along.is_some() || against.is_some()) && !whole_path {
        source.assume(
            F3dLossCode::FeaturePipePathParameterizationAssumed,
            "its forward and reverse fractions are assumed to be the fractions along and against the path",
        );
    }
    if stored.point_selection.is_some() {
        source.unread.push("the point that places the section");
    }
    let [path, _] = paths(source);
    let targets = super::extrude::targets(stored.operation, source);
    FeatureOperation::Sweep(Box::new(Sweep {
        extent: Some(PathExtent {
            along,
            against,
            ..PathExtent::new()
        }),
        native_options,
        ..Sweep::new(
            SweepSection::Generated { shape, turn: None },
            match path {
                Some(path) => path,
                None => source.unread("the path"),
            },
            SweepControls::new(),
            SpineLimits::new(),
            output(
                stored.operation,
                Some(wall.unwrap_or(BodyForm::Solid)),
                targets,
            ),
        )
    }))
}
