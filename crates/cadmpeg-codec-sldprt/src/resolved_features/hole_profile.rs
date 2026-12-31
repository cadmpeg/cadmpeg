//! The form of a hole, from the dimensions of the sketch that its profile is.

use cadmpeg_ir::design::ops::dressup::HoleBottom;
use cadmpeg_ir::scalar::{InteriorAngle, PositiveLength, SlopeAngle};

use crate::design_read::parameters::DimensionDisplay;
use crate::history::literals::{
    dimension_display, parse_angle_rad, parse_bounded_angle_rad, parse_positive_dimension_length_mm,
};
use crate::records::{Feature, FeatureContent};

use super::holes::catalog::Family;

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

pub(crate) type DrawnHole<'a> = HoleProfile<Shown<'a, PositiveLength>, Shown<'a, InteriorAngle>>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HoleProfile<L = PositiveLength, A = InteriorAngle> {
    pub(crate) diameter: L,
    pub(crate) depth: Option<L>,
    pub(crate) head: HoleHead<L, A>,
    pub(crate) tip: Option<HoleTip<A>>,
    pub(crate) taper: Option<SlopeAngle>,
    pub(crate) exit: Option<(L, A)>,
    pub(crate) thread: Option<(L, L)>,
}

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
    Counterdrill {
        diameter: L,
        depth: L,
        entry_diameter: L,
        angle: A,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoleTip<A = InteriorAngle> {
    Flat,
    Point(A),
}

impl<L, A> HoleProfile<L, A> {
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

pub(crate) fn hole_sketch_construction(profile: &Feature) -> Option<HoleProfile> {
    drawn_hole(profile, &display_length).map(DrawnHole::values)
}

pub(crate) fn display_length(_: &str, text: &str) -> Option<PositiveLength> {
    parse_positive_dimension_length_mm(text)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SizeKind {
    Diameter,
    Length,
    Angle,
}

#[derive(Default)]
pub(crate) struct ProfileSizes<'a> {
    order: Vec<SizeKind>,
    pub(super) diameters: Vec<Shown<'a, PositiveLength>>,
    pub(super) lengths: Vec<Shown<'a, PositiveLength>>,
    pub(super) angles: Vec<Shown<'a, InteriorAngle>>,
    pub(super) flat_bottom: bool,
}

const SAME_LENGTH_MM: f64 = 1.0e-9;
pub(crate) const SAME_ANGLE_RAD: f64 = 1.0e-12;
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
        let mark = dimension_display(text);
        let (kind, new) = if mark == Some(DimensionDisplay::Diameter) {
            let new = add_size(&mut self.diameters, read()?, SAME_LENGTH_MM)?;
            (SizeKind::Diameter, new)
        } else if let Some(value) = parse_bounded_angle_rad(text) {
            let shown = Shown { name, value };
            let new = add_size(&mut self.angles, shown, SAME_ANGLE_RAD)?;
            (SizeKind::Angle, new)
        } else if let Some(angle) = parse_angle_rad(text) {
            self.flat_bottom |= HoleBottom::is_flat_tip_angle(angle.get(), SAME_ANGLE_RAD);
            return Some(());
        } else if mark == Some(DimensionDisplay::Radius) {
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
            ([diameter, entry_diameter], [entry_depth, depth], [])
                if self.flat_bottom
                    && self.order.last() == Some(&Diameter)
                    && diameter.get() < entry_diameter.get()
                    && entry_depth.get() < depth.get() =>
            {
                Some(HoleProfile {
                    depth: Some(*depth),
                    tip: Some(HoleTip::Flat),
                    head: HoleHead::Counterbore {
                        diameter: *entry_diameter,
                        depth: *entry_depth,
                    },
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

    #[test]
    fn a_flat_bottom_counterbore_uses_its_180_degree_angle() {
        use super::{ProfileSizes, Shown};
        use crate::history::literals::parse_positive_dimension_length_mm;
        use crate::records::Feature;
        use std::collections::BTreeMap;

        let parameters = BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D1"), "4mm".into()),
            (cadmpeg_core::nonblank_literal!("D2"), "Ø6mm".into()),
            (cadmpeg_core::nonblank_literal!("D3"), "10mm".into()),
            (cadmpeg_core::nonblank_literal!("D4"), "Ø12mm".into()),
            (cadmpeg_core::nonblank_literal!("D5"), "180deg".into()),
        ]);
        let feature = Feature {
            id: "profile".into(),
            parent: "history".into(),
            xml_tag: "Sketch".into(),
            tree_parent: None,
            source_id: None,
            ordinal: 0,
            name: "Profile".into(),
            kind: "Sketch".into(),
            input_class: Some("moProfileFeature_c".into()),
            suppressed: false,
            parameters,
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        };
        let length = |_: &str, text: &str| parse_positive_dimension_length_mm(text);
        let sizes = ProfileSizes::of(&feature, &length).expect("profile sizes");
        let drawn = sizes.drawn_hole().expect("flat-bottom counterbore");
        assert_eq!(drawn.tip, Some(HoleTip::Flat));
        assert_eq!(drawn.diameter.value.get(), 6.0);
        assert_eq!(drawn.depth.map(|depth| depth.value.get()), Some(10.0));
        assert_eq!(
            drawn.head,
            HoleHead::Counterbore {
                diameter: Shown {
                    name: Some("D4"),
                    value: parse_positive_dimension_length_mm("Ø12mm").unwrap(),
                },
                depth: Shown {
                    name: Some("D1"),
                    value: parse_positive_dimension_length_mm("4mm").unwrap(),
                },
            }
        );
    }

    #[test]
    fn a_flat_bottom_counterbore_accepts_any_order_ending_in_diameter() {
        use super::ProfileSizes;
        use crate::history::literals::parse_positive_dimension_length_mm;
        use crate::records::Feature;
        use std::collections::BTreeMap;

        let parameters = BTreeMap::from([
            (cadmpeg_core::nonblank_literal!("D1"), "Ø12mm".into()),
            (cadmpeg_core::nonblank_literal!("D2"), "4mm".into()),
            (cadmpeg_core::nonblank_literal!("D3"), "10mm".into()),
            (cadmpeg_core::nonblank_literal!("D4"), "Ø6mm".into()),
            (cadmpeg_core::nonblank_literal!("D5"), "180deg".into()),
        ]);
        let feature = Feature {
            id: "profile".into(),
            parent: "history".into(),
            xml_tag: "Sketch".into(),
            tree_parent: None,
            source_id: None,
            ordinal: 0,
            name: "Profile".into(),
            kind: "Sketch".into(),
            input_class: Some("moProfileFeature_c".into()),
            suppressed: false,
            parameters,
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        };
        let length = |_: &str, text: &str| parse_positive_dimension_length_mm(text);
        let sizes = ProfileSizes::of(&feature, &length).expect("profile sizes");
        let drawn = sizes.drawn_hole().expect("flat-bottom counterbore");
        assert_eq!(drawn.tip, Some(HoleTip::Flat));
        assert_eq!(drawn.diameter.value.get(), 6.0);
        assert_eq!(drawn.depth.map(|depth| depth.value.get()), Some(10.0));
    }
}
