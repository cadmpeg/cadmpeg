//! The form of a hole, from the dimensions of the sketch that its profile is.

use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};

use crate::history::literals::{
    parse_bounded_angle_rad, parse_dimension_display_length, parse_positive_dimension_length_mm,
    strip_diameter_modifier,
};
use crate::records::{Feature, FeatureContent};

use super::holes::catalog::Family;

/// What the dimension `name` of a profile sketch shows; no name where several
/// dimensions show it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shown<'a, Q> {
    pub(crate) name: Option<&'a str>,
    pub(crate) value: Q,
}

impl<Q> std::ops::Deref for Shown<'_, Q> {
    type Target = Q;

    fn deref(&self) -> &Q {
        &self.value
    }
}

/// A hole whose sizes are the dimensions that its profile sketch draws.
pub(crate) type DrawnHole<'a> = HoleProfile<Shown<'a, PositiveLength>, Shown<'a, InteriorAngle>>;

/// A hole that its profile sketch draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HoleProfile<L = PositiveLength, A = InteriorAngle> {
    pub(crate) diameter: L,
    /// The depth to the shoulder, `None` where the profile runs through.
    pub(crate) depth: Option<L>,
    pub(crate) head: HoleHead<L, A>,
    pub(crate) tip: Option<HoleTip<A>>,
    /// The angle of the wall to the axis; positive narrows toward the bottom.
    pub(crate) taper: Option<SlopeAngle>,
    /// The diameter and the included angle of a countersink at the exit.
    pub(crate) exit: Option<(L, A)>,
    /// The major diameter and the length of the thread.
    pub(crate) thread: Option<(L, L)>,
}

/// The recess at a hole's entry.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleHead<L = PositiveLength, A = InteriorAngle> {
    Plain,
    Counterbore {
        diameter: L,
        depth: L,
    },
    Countersink {
        diameter: L,
        angle: A,
    },
    /// A cylindrical recess that a cone enters.
    Counterdrill {
        diameter: L,
        depth: L,
        entry_diameter: L,
        angle: A,
    },
}

/// The bottom of a blind hole.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleTip<A = InteriorAngle> {
    Flat,
    /// A drill point of this included angle.
    Point(A),
}

impl<L, A> HoleProfile<L, A> {
    /// A plain through hole.
    pub(crate) fn plain(diameter: L) -> Self {
        Self {
            diameter,
            depth: None,
            head: HoleHead::Plain,
            tip: None,
            taper: None,
            exit: None,
            thread: None,
        }
    }
}

impl<L: Copy, A: Copy> HoleProfile<L, A> {
    /// The hole that the profile draws for a hole of `family`. A counterbored
    /// hole draws the dimensions of a straight threaded one: the larger
    /// diameter and the shorter length are then the counterbore's (§2).
    pub(crate) fn of_family(self, family: Option<Family>) -> Self {
        match (family, self.head, self.taper, self.thread) {
            (
                Some(Family::Counterbore | Family::CounterboreSlot),
                HoleHead::Plain,
                None,
                Some((diameter, depth)),
            ) => Self {
                head: HoleHead::Counterbore { diameter, depth },
                thread: None,
                ..self
            },
            _ => self,
        }
    }
}

impl DrawnHole<'_> {
    /// The sizes alone.
    pub(crate) fn values(self) -> HoleProfile {
        HoleProfile {
            diameter: self.diameter.value,
            depth: self.depth.map(|depth| depth.value),
            head: match self.head {
                HoleHead::Plain => HoleHead::Plain,
                HoleHead::Counterbore { diameter, depth } => HoleHead::Counterbore {
                    diameter: diameter.value,
                    depth: depth.value,
                },
                HoleHead::Countersink { diameter, angle } => HoleHead::Countersink {
                    diameter: diameter.value,
                    angle: angle.value,
                },
                HoleHead::Counterdrill {
                    diameter,
                    depth,
                    entry_diameter,
                    angle,
                } => HoleHead::Counterdrill {
                    diameter: diameter.value,
                    depth: depth.value,
                    entry_diameter: entry_diameter.value,
                    angle: angle.value,
                },
            },
            tip: self.tip.map(|tip| match tip {
                HoleTip::Flat => HoleTip::Flat,
                HoleTip::Point(angle) => HoleTip::Point(angle.value),
            }),
            taper: self.taper,
            exit: self
                .exit
                .map(|(diameter, angle)| (diameter.value, angle.value)),
            thread: self
                .thread
                .map(|(major, length)| (major.value, length.value)),
        }
    }
}

/// The sizes of the hole that the dimensions of `profile` alone state.
pub(crate) fn hole_sketch_construction(profile: &Feature) -> Option<HoleProfile> {
    drawn_hole(profile, &display_length).map(DrawnHole::values)
}

pub(crate) fn display_length(_: &str, text: &str) -> Option<PositiveLength> {
    if strip_diameter_modifier(text).is_some() {
        parse_dimension_display_length(text).and_then(|value| PositiveLength::try_from(value).ok())
    } else {
        parse_positive_dimension_length_mm(text)
    }
}

/// The hole that the dimensions of `profile` alone state.
pub(crate) fn drawn_hole<'a>(
    profile: &'a Feature,
    length: &impl Fn(&str, &str) -> Option<PositiveLength>,
) -> Option<DrawnHole<'a>> {
    #[derive(Clone, Copy)]
    enum ParsedDimension<'a> {
        Diameter(Shown<'a, PositiveLength>),
        Length(Shown<'a, PositiveLength>),
        Angle(Shown<'a, InteriorAngle>),
    }

    // resource-cap: MAX_DIMENSIONS = 1
    const MAX_DIMENSIONS: usize = 7;
    // resource-cap: MAX_DIAMETERS = 1
    const MAX_DIAMETERS: usize = 3;
    // resource-cap: MAX_LENGTHS = 1
    const MAX_LENGTHS: usize = 2;
    // resource-cap: MAX_ANGLES = 1
    const MAX_ANGLES: usize = 2;
    let initial_length = Shown {
        name: None,
        value: PositiveLength::new(1.0)?,
    };
    let initial_angle = Shown {
        name: None,
        value: InteriorAngle::new(std::f64::consts::FRAC_PI_2)?,
    };
    let mut dimensions = [ParsedDimension::Length(initial_length); MAX_DIMENSIONS];
    let mut dimension_count = 0;
    let has_source_dimensions = profile
        .content
        .iter()
        .any(|content| matches!(content, FeatureContent::Dimension(_)));
    let expressions = profile
        .parameters
        .iter()
        .map(|(name, expression)| (name.as_str(), expression))
        .filter(|_| !has_source_dimensions)
        .chain(profile.content.iter().filter_map(|content| match content {
            FeatureContent::Dimension(name) => {
                Some((name.as_str(), profile.parameters.get(name.as_str())?))
            }
            FeatureContent::Feature(_) | FeatureContent::Text(_) => None,
        }));
    for (name, expression) in expressions {
        let dimension = if strip_diameter_modifier(expression).is_some() {
            Some(ParsedDimension::Diameter(Shown {
                name: Some(name),
                value: length(name, expression)?,
            }))
        } else if let Some(value) = parse_bounded_angle_rad(expression) {
            Some(ParsedDimension::Angle(Shown {
                name: Some(name),
                value,
            }))
        } else if parse_positive_dimension_length_mm(expression).is_some() {
            Some(ParsedDimension::Length(Shown {
                name: Some(name),
                value: length(name, expression)?,
            }))
        } else {
            None
        };
        if let Some(dimension) = dimension {
            let slot = dimensions.get_mut(dimension_count)?;
            *slot = dimension;
            dimension_count += 1;
        }
    }
    let dimensions = &dimensions[..dimension_count];
    let mut diameters = [initial_length; MAX_DIAMETERS];
    let mut lengths = [initial_length; MAX_LENGTHS];
    let mut angles = [initial_angle; MAX_ANGLES];
    let (mut diameter_count, mut length_count, mut angle_count) = (0, 0, 0);
    for dimension in dimensions {
        match dimension {
            ParsedDimension::Diameter(value) => {
                let slot = diameters.get_mut(diameter_count)?;
                *slot = *value;
                diameter_count += 1;
            }
            ParsedDimension::Length(value) => {
                let slot = lengths.get_mut(length_count)?;
                *slot = *value;
                length_count += 1;
            }
            ParsedDimension::Angle(value) => {
                let slot = angles.get_mut(angle_count)?;
                *slot = *value;
                angle_count += 1;
            }
        }
    }
    let diameters = &mut diameters[..diameter_count];
    let lengths = &mut lengths[..length_count];
    let angles = &mut angles[..angle_count];
    diameters.sort_by(|left, right| left.get().total_cmp(&right.get()));
    lengths.sort_by(|left, right| left.get().total_cmp(&right.get()));
    angles.sort_by(|left, right| left.get().total_cmp(&right.get()));
    match (&*diameters, &*lengths, &*angles) {
        ([diameter], [depth], angles @ ([] | [_])) => Some(HoleProfile {
            depth: Some(*depth),
            tip: Some(
                angles
                    .first()
                    .map_or(HoleTip::Flat, |angle| HoleTip::Point(*angle)),
            ),
            ..HoleProfile::plain(*diameter)
        }),
        ([diameter, major_diameter], [thread_depth, drill_depth], [drill_point_angle])
            if matches!(
                dimensions,
                [
                    ParsedDimension::Diameter(_),
                    ParsedDimension::Length(_),
                    ParsedDimension::Diameter(_),
                    ParsedDimension::Length(_),
                    ParsedDimension::Angle(_),
                ]
            ) && diameter.get() < major_diameter.get()
                && thread_depth.get() < drill_depth.get() =>
        {
            Some(HoleProfile {
                depth: Some(*drill_depth),
                tip: Some(HoleTip::Point(*drill_point_angle)),
                thread: Some((*major_diameter, *thread_depth)),
                ..HoleProfile::plain(*diameter)
            })
        }
        (
            [diameter, major_diameter],
            [thread_depth, drill_depth],
            [taper_angle, drill_point_angle],
        ) if diameter.get() < major_diameter.get()
            && thread_depth.get() < drill_depth.get()
            && taper_angle.get() < drill_point_angle.get() =>
        {
            Some(HoleProfile {
                depth: Some(*drill_depth),
                tip: Some(HoleTip::Point(*drill_point_angle)),
                taper: SlopeAngle::new(taper_angle.get() / 2.0),
                thread: Some((*major_diameter, *thread_depth)),
                ..HoleProfile::plain(*diameter)
            })
        }
        ([diameter, entry_diameter], [entry_depth, depth], [drill_point_angle])
            if matches!(dimensions.last(), Some(ParsedDimension::Diameter(_)))
                && diameter.get() < entry_diameter.get()
                && entry_depth.get() < depth.get() =>
        {
            Some(HoleProfile {
                depth: Some(*depth),
                tip: Some(HoleTip::Point(*drill_point_angle)),
                head: HoleHead::Counterbore {
                    diameter: *entry_diameter,
                    depth: *entry_depth,
                },
                ..HoleProfile::plain(*diameter)
            })
        }
        (
            [diameter, exit_diameter, counterbore_diameter],
            [counterbore_depth, through_depth],
            [exit_angle],
        ) if matches!(
            dimensions,
            [
                ParsedDimension::Length(_),
                ParsedDimension::Diameter(_),
                ParsedDimension::Angle(_),
                ParsedDimension::Length(_),
                ParsedDimension::Diameter(_),
                ParsedDimension::Diameter(_),
            ]
        ) && diameter.get() < exit_diameter.get()
            && exit_diameter.get() < counterbore_diameter.get()
            && counterbore_depth.get() < through_depth.get() =>
        {
            Some(HoleProfile {
                head: HoleHead::Counterbore {
                    diameter: *counterbore_diameter,
                    depth: *counterbore_depth,
                },
                exit: Some((*exit_diameter, *exit_angle)),
                ..HoleProfile::plain(*diameter)
            })
        }
        (
            [diameter, recess_diameter, entry_diameter],
            [recess_depth, drill_depth],
            [entry_angle, drill_point_angle],
        ) if diameter.get() < recess_diameter.get()
            && recess_diameter.get() < entry_diameter.get()
            && recess_depth.get() < drill_depth.get()
            && entry_angle.get() < drill_point_angle.get() =>
        {
            Some(HoleProfile {
                depth: Some(*drill_depth),
                tip: Some(HoleTip::Point(*drill_point_angle)),
                head: HoleHead::Counterdrill {
                    diameter: *recess_diameter,
                    depth: *recess_depth,
                    entry_diameter: *entry_diameter,
                    angle: *entry_angle,
                },
                ..HoleProfile::plain(*diameter)
            })
        }
        _ => None,
    }
}

pub(crate) fn is_hole_profile_construction(feature: &Feature) -> bool {
    hole_sketch_construction(feature).is_some()
}

#[cfg(test)]
mod tests {
    use super::{Family, HoleHead, HoleProfile, HoleTip};

    #[test]
    fn a_counterbore_takes_the_larger_diameter_and_the_shorter_length() {
        let threaded = HoleProfile::<f64, f64> {
            depth: Some(12.0),
            tip: Some(HoleTip::Point(2.06)),
            thread: Some((9.0, 5.7)),
            ..HoleProfile::plain(5.5)
        };
        assert_eq!(threaded.of_family(Some(Family::Tapped)), threaded);
        assert_eq!(threaded.of_family(None), threaded);
        let counterbored = threaded.of_family(Some(Family::Counterbore));
        assert_eq!(
            counterbored.head,
            HoleHead::Counterbore {
                diameter: 9.0,
                depth: 5.7
            }
        );
        assert_eq!(counterbored.thread, None);
        assert_eq!(counterbored.depth, Some(12.0));
        assert_eq!(counterbored.diameter, 5.5);
        let plain = HoleProfile::<f64, f64>::plain(5.5);
        assert_eq!(plain.of_family(Some(Family::Counterbore)), plain);
    }
}
