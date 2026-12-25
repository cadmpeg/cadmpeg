//! The form of a hole, from the dimensions of the sketch that its profile is.

use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};

use crate::history::literals::{
    parse_angle_rad, parse_bounded_angle_rad, parse_dimension_display_length,
    parse_positive_dimension_length_mm, strip_diameter_modifier, strip_radius_modifier,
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

/// The kind of value that a dimension of a hole profile shows.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SizeKind {
    Diameter,
    Length,
    Angle,
}

/// The sizes that the dimensions of the profile sketch of a hole show, each value once.
#[derive(Default)]
pub(crate) struct ProfileSizes<'a> {
    /// What each size is, in the order of the dimensions.
    order: Vec<SizeKind>,
    /// The diameters in increasing order.
    pub(super) diameters: Vec<Shown<'a, PositiveLength>>,
    /// The lengths in increasing order.
    pub(super) lengths: Vec<Shown<'a, PositiveLength>>,
    /// The angles below a half turn in increasing order.
    pub(super) angles: Vec<Shown<'a, InteriorAngle>>,
    /// Whether a drill point angle of a half turn makes the bottom flat.
    pub(super) flat_bottom: bool,
}

/// The largest difference of two lengths, in millimetres, that are one size.
const SAME_LENGTH_MM: f64 = 1.0e-9;
/// The largest difference of two angles, in radians, that are one size.
const SAME_ANGLE_RAD: f64 = 1.0e-12;
/// The most sizes of one kind that a hole form has.
const KIND_SIZES: usize = 3;

/// Adds the value `shown` to `sizes`. A size that is there already within `tolerance` then names no
/// dimension. `None` where no hole form has so many sizes, else whether the size is new.
fn add_size<'a, Q: Copy + Into<f64>>(
    sizes: &mut Vec<Shown<'a, Q>>,
    shown: Shown<'a, Q>,
    tolerance: f64,
) -> Option<bool> {
    let value: f64 = shown.value.into();
    for kept in &mut *sizes {
        if (kept.value.into() - value).abs() <= tolerance {
            kept.name = None;
            return Some(false);
        }
    }
    let at = sizes.partition_point(|kept| kept.value.into() < value);
    sizes.insert(at, shown);
    (sizes.len() <= KIND_SIZES).then_some(true)
}

impl<'a> ProfileSizes<'a> {
    /// The sizes that `profile` shows in its listed dimensions, or in all its parameters where it
    /// lists none. `length` reads the length that a dimension shows, by its name and its text.
    /// `None` where a length is not read or no hole form has so many sizes.
    pub(crate) fn of(
        profile: &'a Feature,
        length: &impl Fn(&str, &str) -> Option<PositiveLength>,
    ) -> Option<Self> {
        let mut listed = profile
            .content
            .iter()
            .filter_map(|content| match content {
                FeatureContent::Dimension(name) => Some(name.as_str()),
                FeatureContent::Feature(_) | FeatureContent::Text(_) => None,
            })
            .peekable();
        let every = listed.peek().is_none();
        let parameters = profile.parameters.iter().filter(|_| every);
        let mut sizes = Self::default();
        for (name, text) in listed
            .filter_map(|name| Some((name, profile.parameters.get(name)?)))
            .chain(parameters.map(|(name, text)| (name.as_str(), text)))
        {
            sizes.add(name, text, length)?;
        }
        Some(sizes)
    }

    fn add(
        &mut self,
        name: &'a str,
        text: &str,
        length: &impl Fn(&str, &str) -> Option<PositiveLength>,
    ) -> Option<()> {
        let name = Some(name);
        let read = || length(name?, text).map(|value| Shown { name, value });
        let (kind, new) = if strip_diameter_modifier(text).is_some() {
            let new = add_size(&mut self.diameters, read()?, SAME_LENGTH_MM)?;
            (SizeKind::Diameter, new)
        } else if let Some(value) = parse_bounded_angle_rad(text) {
            let shown = Shown { name, value };
            let new = add_size(&mut self.angles, shown, SAME_ANGLE_RAD)?;
            (SizeKind::Angle, new)
        } else if let Some(angle) = parse_angle_rad(text) {
            self.flat_bottom |= (angle.get() - std::f64::consts::PI).abs() <= SAME_ANGLE_RAD;
            return Some(());
        } else if strip_radius_modifier(text).is_some() {
            return Some(());
        } else {
            let Some(shown) = read() else {
                return parse_positive_dimension_length_mm(text)
                    .is_none()
                    .then_some(());
            };
            let new = add_size(&mut self.lengths, shown, SAME_LENGTH_MM)?;
            (SizeKind::Length, new)
        };
        if new {
            self.order.push(kind);
        }
        Some(())
    }

    /// The hole that the sizes alone state.
    pub(crate) fn drawn_hole(&self) -> Option<DrawnHole<'a>> {
        use SizeKind::{Angle, Diameter, Length};
        match (&self.diameters[..], &self.lengths[..], &self.angles[..]) {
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
                if self.order == [Diameter, Length, Diameter, Length, Angle]
                    && diameter.get() < major_diameter.get()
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
                if self.order.last() == Some(&Diameter)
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
            ) if self.order == [Length, Diameter, Angle, Length, Diameter, Diameter]
                && diameter.get() < exit_diameter.get()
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
}

/// The hole that the dimensions of `profile` alone state.
pub(crate) fn drawn_hole<'a>(
    profile: &'a Feature,
    length: &impl Fn(&str, &str) -> Option<PositiveLength>,
) -> Option<DrawnHole<'a>> {
    ProfileSizes::of(profile, length)?.drawn_hole()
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
