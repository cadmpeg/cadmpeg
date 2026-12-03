// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    DatumReference, DatumTargetForm, DimensionDisplay, DimensionModifier, FitStandard, FitZone,
    GeometricToleranceKind, LimitsAndFits, MeasuredAlong, MeasuredIn, Movable, Placement,
    PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiMagnitude, PmiQuantity,
    PmiTarget, PmiValue, Presentation, PresentationForm, TextStyle, ViewElementRef,
};

rewrite_record!(DatumReference, []; {datum, precedence, modifiers});
rewrite_enum!(DatumTargetForm, []; {
    Point,
    Line {length},
    Rectangle {length, width},
    Circle {diameter},
    CircularCurve {diameter},
    Area,
    Curve,
    Native(field0),
});
rewrite_record!(Movable, []; {direction});
rewrite_enum!(PmiDimensionKind, []; {
    Size,
    Location,
    DirectedLocation,
    Linear,
    Ordinate,
    Extent,
    AngularSize,
    AngularLocation,
    Angular,
    Diameter,
    Radius,
    SphericalDiameter,
    SphericalRadius,
    CurveLength {path},
    Area {holes_excluded},
    Native(field0),
});
rewrite_enum!(DimensionModifier, []; {
    Reference,
    Statistical,
    ControlledRadius,
    Envelope,
    Independency,
    TheoreticallyExact,
    Native(field0),
});
rewrite_enum!(GeometricToleranceKind, []; {
    Straightness,
    Flatness,
    Roundness,
    Cylindricity,
    Coaxiality,
    LineProfile,
    SurfaceProfile,
    Angularity,
    Perpendicularity,
    Parallelism,
    Position,
    Concentricity,
    Symmetry,
    CircularRunout,
    TotalRunout,
    Native(field0),
});
rewrite_record!(LimitsAndFits, []; {form_variance, zone, grade, source});
rewrite_enum!(FitZone, []; {Hole, Shaft});
rewrite_enum!(FitStandard, []; {
    Iso286,
    AnsiB41,
    Native(field0),
});
rewrite_record!(PmiAnnotation, []; {id, name, visible, targets, unstated, definition, native_ref, native_options, source_settings});
rewrite_enum!(PmiDefinition, []; {
    Datum {identification},
    DatumSystem {references},
    DatumTarget {form, identification, datum, placement, movable, basis},
    GeometricTolerance {tolerance, magnitude, defined_unit, defined_area_unit, defined_area_second_unit, datum_system, modifiers, displacement, maximum_upper, composite_of, zones},
    Dimension(field0),
    Presentation(field0),
});
rewrite_record!(PmiDimension, []; {dimension, nominal, tolerance, decimals, modifiers, measured, along, angle_selection, first_side});
rewrite_scalar!(PmiMagnitude);
rewrite_enum!(PmiQuantity, []; {Length, Angle, Ratio, Area});
rewrite_enum!(PmiTarget, []; {
    Body {body},
    Face {face},
    Edge {edge},
    Vertex {vertex},
    Point {point},
    Curve {curve},
    Product {product},
    Occurrence {occurrence},
    Surface {surface},
    Subd {subd},
    Tessellation {tessellation},
    Annotation {annotation},
    Feature {feature},
    ViewElement {view, element},
    External {document, object},
    Unresolved {native},
});
rewrite_enum!(ViewElementRef, []; {
    Curve(field0),
    Native(field0),
});
rewrite_enum!(MeasuredIn, []; {
    Model,
    View(field0),
    Sheet(field0),
});
rewrite_enum!(MeasuredAlong, []; {
    SheetX,
    SheetY,
    Direction(field0),
});
rewrite_scalar!(super::AngleSelection);
rewrite_scalar!(super::TextAnchor);
rewrite_record!(Presentation, []; {form, text, placement, anchor, text_style, semantics, curves, assets});
rewrite_enum!(PresentationForm, []; {
    Note,
    Symbol,
    Image,
    Dimension(field0),
    Balloon {tip},
    Leader {path},
    CenterMark {radius},
});
rewrite_record!(DimensionDisplay, []; {number_format, negated, line_directions, anchors, line_at});
rewrite_enum!(Placement, []; {
    Point(field0),
    Plane {plane, at, rotation},
    Drawing {on, at, rotation},
    Annotation {on, at, rotation},
});
rewrite_record!(TextStyle, []; {height, font_family});
rewrite_scalar!(PmiValue);

one_zero_record!(PmiValue; {value, quantity});
one_zero_wrapper!(PmiMagnitude);

one_zero_enum!(super::AngleSelection; {Small, Large, Equal});
one_zero_enum!(super::HorizontalAnchor; {Left, Center, Right});
one_zero_enum!(super::VerticalAnchor; {Top, Middle, Baseline, Bottom});
one_zero_record!(super::TextAnchor; {horizontal, vertical});

impl crate::one_zero::ZeroFree for DimensionModifier {}
