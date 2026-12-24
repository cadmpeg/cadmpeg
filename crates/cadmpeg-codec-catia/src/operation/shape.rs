// SPDX-License-Identifier: Apache-2.0
//! The operands of the surface, wireframe, and transform features (§7.3.3).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ParameterId, SketchId};
use cadmpeg_ir::design::ops::shared::Span;
use cadmpeg_ir::design::selection::Propagation;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

use super::{Effect, Ends, ScalarKind, SketchPick, Target};

/// The direction that a direction record states.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Heading {
    /// The record names no element: the direction is that of the profile.
    Profile,
    /// The direction of an element: a plane's normal, or a line's direction.
    Element(Target),
    /// The tangent of a curve.
    Tangent(Target),
    /// The stored components along x, y, and z of the part.
    Vector([FiniteReal; 3]),
    Components {
        /// The components along x, y, and z.
        components: [ParameterId; 3],
        /// The axis system that the components are measured in.
        frame: Option<Target>,
    },
}

/// The axis that a surface of revolution turns about.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Turning {
    Element(Target),
    /// A line of the profile's sketch.
    Sketch(SketchPick),
}

/// The contact of a surface with the support of one of its boundary curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contact {
    Point,
    Tangent,
    Curvature,
}

/// A support, and the contact with it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Supported {
    pub(crate) support: Target,
    pub(crate) contact: Contact,
    pub(crate) tension: Option<ParameterId>,
}

/// A curve that bounds a surface.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Border {
    pub(crate) curve: Target,
    /// The point that closes the curve.
    pub(crate) closing: Option<Target>,
    pub(crate) supported: Option<Supported>,
    /// The curve runs against its own sense.
    pub(crate) reversed: Option<bool>,
}

/// The line that a swept line surface holds at each station.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SweptLine {
    TwoGuides([Target; 2]),
    Surface {
        guide: Target,
        surface: Target,
        angle: Option<ParameterId>,
    },
    Direction {
        guide: Target,
        direction: Heading,
        angle: Option<ParameterId>,
    },
}

/// The section that a sweep builds from its guides.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SweptSection {
    Line {
        line: SweptLine,
        lengths: [Option<ParameterId>; 2],
    },
    /// The circle of a radius about a center curve.
    Circle {
        center: Target,
        radius: Option<ParameterId>,
    },
}

/// The motion of a transform feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Motion {
    Translate {
        direction: Heading,
        distance: ParameterId,
    },
    PointToPoint {
        from: Target,
        to: Target,
    },
    Rotate {
        axis: Target,
        angle: ParameterId,
    },
    /// The reflection in a plane or a planar face.
    MirrorPlane(Target),
    /// The half turn about a line.
    MirrorLine(Target),
    MirrorPoint(Target),
    /// The scale along the normal of a plane.
    ScalePlane {
        plane: Target,
        ratio: ParameterId,
    },
    ScalePoint {
        center: Target,
        ratio: ParameterId,
    },
    FrameToFrame {
        from: Target,
        to: Target,
    },
}

/// The pieces that a split keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeptPieces {
    Both,
    /// The side of the tool that its normal points to, or the other side.
    Side {
        against: bool,
    },
}

/// One point of a spline.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FitPoint {
    pub(crate) point: Target,
    pub(crate) tangent: Option<Heading>,
    pub(crate) tension: Option<ParameterId>,
}

/// One relation of a circle to its references.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CircleInput {
    Center(Target),
    /// The circle lies on the element, or passes through the point.
    On(Target),
    Tangent(Target),
    /// The radius ends at the point.
    RadiusTo(Target),
    Radius(ParameterId),
}

/// One end of a connecting curve.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Connected {
    pub(crate) curve: Target,
    pub(crate) at: Option<Target>,
    pub(crate) contact: Option<Contact>,
    pub(crate) tension: Option<ParameterId>,
}

/// The operands of a wireframe feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Wire {
    /// The elements that each of the two fields selects.
    Intersection([Vec<Target>; 2]),
    Projection {
        source: Vec<Target>,
        onto: Vec<Target>,
        /// The curve moves along the normal of the support.
        normal: bool,
        along: Option<Heading>,
    },
    Combined([Target; 2]),
    Helix {
        axis: Target,
        start: Target,
        pitch: Option<ParameterId>,
        height: Option<ParameterId>,
    },
    Spline {
        points: Vec<FitPoint>,
        closed: Option<bool>,
        support: Option<Target>,
    },
    Circle(Vec<CircleInput>),
    Corner {
        arc: Vec<CircleInput>,
        trim: Option<bool>,
    },
    Parallel {
        curve: Target,
        support: Target,
        offset: Option<Dimension<Length>>,
        geodesic: Option<bool>,
    },
    Connection(Box<[Connected; 2]>),
    Smoothed {
        curve: Target,
        deviation: Option<ParameterId>,
        tangency: Option<ParameterId>,
    },
}

/// The gaps that a healing closes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Healed {
    pub(crate) objective: Option<ParameterId>,
    pub(crate) tangency: Option<ParameterId>,
    pub(crate) tangency_objective: Option<ParameterId>,
}

/// What an extract or a boundary has beside the elements that it selects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Spread {
    /// The edges that bound the elements, and not the elements.
    Border,
    /// The piece of the elements that is nearest to a reference element.
    Nearest,
    Propagated(Propagation),
}

/// The operation of a surface, wireframe, or transform feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Shape {
    Extrude {
        profile: Target,
        direction: Option<Heading>,
        reversed: Option<bool>,
        ends: Option<Box<Ends>>,
    },
    Revolve {
        profile: Target,
        axis: Option<Turning>,
        turn: Option<Span<Angle>>,
    },
    Sweep {
        profile: Target,
        path: Target,
        guides: Vec<Target>,
        limits: [Option<Target>; 2],
    },
    ImplicitSweep {
        section: SweptSection,
        spine: Option<Target>,
        limits: [Option<Target>; 2],
        solution: Option<u32>,
    },
    Loft {
        sections: Vec<Border>,
        guides: Vec<Target>,
        spine: Option<Target>,
        coupling: Option<u32>,
        /// What a solid loft does with its material. `None` makes a sheet.
        solid: Option<Effect>,
    },
    Transform {
        element: Target,
        /// The feature transforms the material that its body holds.
        in_place: bool,
        motion: Motion,
    },
    Patch(Vec<Border>),
    Join {
        elements: Vec<Target>,
        tolerance: Option<ParameterId>,
        simplify: Option<bool>,
        healed: Option<Healed>,
    },
    Extract {
        elements: Vec<Target>,
        spread: Option<Spread>,
        /// The copy has the opposite sense.
        inverse: bool,
    },
    Extrapolate {
        edges: Vec<Target>,
        length: Option<ParameterId>,
        contact: Option<Contact>,
    },
    Offset {
        surface: Target,
        distance: Option<Dimension<Length>>,
    },
    Split {
        elements: Vec<Target>,
        tools: Vec<Target>,
        kept: Option<KeptPieces>,
    },
    Trim {
        elements: Vec<Target>,
        /// For each element, whether the pieces that meet it lie against its
        /// normal. `None` where the record states no one side.
        sides: Option<Vec<Option<bool>>>,
    },
    Blend {
        faces: [Target; 2],
        radius: Option<ParameterId>,
    },
    Wire(Wire),
    Template(Template),
}

/// An instance of a user feature.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Template {
    pub(crate) name: Option<NonBlankString>,
    /// The role and the element of each input.
    pub(crate) inputs: Vec<(Option<NonBlankString>, Target)>,
    /// The role and the parameter of each value.
    pub(crate) parameters: Vec<(Option<NonBlankString>, ParameterId)>,
}

/// The stored value of an operand that the operation has no field for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OptionValue {
    Integers(Vec<i32>),
    /// A text that is not blank.
    Text(NonBlankString),
    Records(Vec<Target>),
    /// Values that the feature owns.
    Values(Vec<(ParameterId, ScalarKind)>),
}

impl OptionValue {
    pub(super) fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Integers(_) | Self::Text(_) | Self::Values(_) => {}
            Self::Records(records) => targets.extend(records),
        }
    }
}

/// The operands of one surface, wireframe, or transform feature.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ShapeOperands {
    pub(crate) shape: Option<Shape>,
    /// By field or property name.
    pub(crate) options: Vec<(String, OptionValue)>,
    /// The sketches that the feature needs before it.
    pub(crate) sketches: Vec<SketchId>,
}

impl Heading {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Profile | Self::Vector(_) => {}
            Self::Element(target) | Self::Tangent(target) => targets.push(target),
            Self::Components { frame, .. } => targets.extend(frame),
        }
    }
}

impl Border {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        targets.push(&mut self.curve);
        targets.extend(&mut self.closing);
        targets.extend(self.supported.iter_mut().map(|it| &mut it.support));
    }
}

impl SweptSection {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Line { line, .. } => match line {
                SweptLine::TwoGuides(guides) => targets.extend(guides),
                SweptLine::Surface { guide, surface, .. } => targets.extend([guide, surface]),
                SweptLine::Direction {
                    guide, direction, ..
                } => {
                    targets.push(guide);
                    direction.targets_mut(targets);
                }
            },
            Self::Circle { center, .. } => targets.push(center),
        }
    }
}

impl Motion {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Translate { direction, .. } => direction.targets_mut(targets),
            Self::PointToPoint { from, to } | Self::FrameToFrame { from, to } => {
                targets.extend([from, to]);
            }
            Self::Rotate { axis: target, .. }
            | Self::MirrorPlane(target)
            | Self::MirrorLine(target)
            | Self::MirrorPoint(target)
            | Self::ScalePlane { plane: target, .. }
            | Self::ScalePoint { center: target, .. } => targets.push(target),
        }
    }
}

impl CircleInput {
    fn target_mut(&mut self) -> Option<&mut Target> {
        match self {
            Self::Center(target)
            | Self::On(target)
            | Self::Tangent(target)
            | Self::RadiusTo(target) => Some(target),
            Self::Radius(_) => None,
        }
    }
}

impl Wire {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Intersection(sides) => targets.extend(sides.iter_mut().flatten()),
            Self::Projection {
                source,
                onto,
                along,
                ..
            } => {
                targets.extend(source.iter_mut().chain(onto));
                if let Some(along) = along {
                    along.targets_mut(targets);
                }
            }
            Self::Combined(curves) => targets.extend(curves),
            Self::Helix { axis, start, .. } => targets.extend([axis, start]),
            Self::Spline {
                points, support, ..
            } => {
                for point in points {
                    targets.push(&mut point.point);
                    if let Some(tangent) = &mut point.tangent {
                        tangent.targets_mut(targets);
                    }
                }
                targets.extend(support);
            }
            Self::Circle(inputs) | Self::Corner { arc: inputs, .. } => {
                targets.extend(inputs.iter_mut().filter_map(CircleInput::target_mut));
            }
            Self::Parallel { curve, support, .. } => targets.extend([curve, support]),
            Self::Connection(ends) => {
                for end in &mut **ends {
                    targets.push(&mut end.curve);
                    targets.extend(&mut end.at);
                }
            }
            Self::Smoothed { curve, .. } => targets.push(curve),
        }
    }
}

impl Shape {
    fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        match self {
            Self::Extrude {
                profile,
                direction,
                ends,
                ..
            } => {
                targets.push(profile);
                if let Some(direction) = direction {
                    direction.targets_mut(targets);
                }
                if let Some(ends) = ends {
                    targets.extend(ends.targets_mut());
                }
            }
            Self::Revolve { profile, axis, .. } => {
                targets.push(profile);
                if let Some(Turning::Element(axis)) = axis {
                    targets.push(axis);
                }
            }
            Self::Sweep {
                profile,
                path,
                guides,
                limits,
            } => {
                targets.extend([profile, path]);
                targets.extend(guides);
                targets.extend(limits.iter_mut().flatten());
            }
            Self::ImplicitSweep {
                section,
                spine,
                limits,
                ..
            } => {
                section.targets_mut(targets);
                targets.extend(spine);
                targets.extend(limits.iter_mut().flatten());
            }
            Self::Loft {
                sections,
                guides,
                spine,
                ..
            } => {
                for section in sections {
                    section.targets_mut(targets);
                }
                targets.extend(guides);
                targets.extend(spine);
            }
            Self::Transform {
                element, motion, ..
            } => {
                targets.push(element);
                motion.targets_mut(targets);
            }
            Self::Patch(borders) => {
                for border in borders {
                    border.targets_mut(targets);
                }
            }
            Self::Join { elements, .. }
            | Self::Extract { elements, .. }
            | Self::Extrapolate {
                edges: elements, ..
            }
            | Self::Trim { elements, .. } => targets.extend(elements),
            Self::Offset { surface, .. } => targets.push(surface),
            Self::Split {
                elements, tools, ..
            } => targets.extend(elements.iter_mut().chain(tools)),
            Self::Blend { faces, .. } => targets.extend(faces),
            Self::Wire(wire) => wire.targets_mut(targets),
            Self::Template(template) => {
                targets.extend(template.inputs.iter_mut().map(|(_, target)| target));
            }
        }
    }
}

impl ShapeOperands {
    /// The records that the shape and its options select.
    pub(super) fn targets_mut<'s>(&'s mut self, targets: &mut Vec<&'s mut Target>) {
        if let Some(shape) = &mut self.shape {
            shape.targets_mut(targets);
        }
        for (_, value) in &mut self.options {
            value.targets_mut(targets);
        }
    }
}
