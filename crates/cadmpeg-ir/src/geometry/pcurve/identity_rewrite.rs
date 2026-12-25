// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    CirclePcurve, EllipsePcurve, HarmonicPcurve, HyperbolaPcurve, HyperbolicPcurve, LinePcurve,
    OffsetPcurve, ParabolaPcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveInlineForm,
    PcurveMetadata, PcurveNurbs, PcurveNurbsPoles, PlacedPcurve, PolarHarmonicPcurve,
    PolarNurbsPole, PolarNurbsPoles, PolarPcurveNurbs, SphericalGreatCirclePcurve, TrimmedPcurve,
    WeightedPolarNurbsPole, WeightedPole2,
};

rewrite_record!(Pcurve, []; {id, geometry, metadata});
rewrite_record!(PcurveGeneralForm, []; {support_surface, wrapper_reversed, parameter_range, uv_offset, fit_tolerance});
// No form of a pcurve names an identity.
rewrite_scalar!(PcurveGeometry);
one_zero_enum!(PcurveGeometry; {
    Line(field0),
    PolarHarmonic(field0),
    PolarNurbs {nurbs},
    SphericalGreatCircle(field0),
    Circle(field0),
    Ellipse(field0),
    Harmonic(field0),
    Parabola(field0),
    Hyperbola(field0),
    Hyperbolic(field0),
    Nurbs {nurbs},
    Transformed(field0),
    Trimmed(field0),
    Offset(field0),
});
rewrite_record!(PcurveInlineForm, []; {wrapper_reversed, native_tail_flags, uv_offset, fit_tolerance});
rewrite_enum!(PcurveMetadata, []; {
    AsmInline {form},
    General {form},
});
rewrite_scalar!(PcurveNurbs);
rewrite_enum!(PcurveNurbsPoles<P>, [P]; {
    Polynomial {points},
    Rational {points},
});
rewrite_record!(PolarNurbsPole<P, S>, [P, S]; {radial, axial});
rewrite_enum!(PolarNurbsPoles<P, S>, [P, S]; {
    Polynomial {poles},
    Rational {poles},
});
rewrite_record!(WeightedPolarNurbsPole<P, S>, [P, S]; {radial, axial, weight});
rewrite_record!(WeightedPole2<P>, [P]; {point, weight});

one_zero_record!(CirclePcurve; {center, x_axis, y_axis, radius});
one_zero_record!(EllipsePcurve; {center, x_axis, y_axis, major_radius, minor_radius});
one_zero_record!(HarmonicPcurve; {center, cosine, sine});
one_zero_record!(HyperbolaPcurve; {center, x_axis, y_axis, major_radius, minor_radius});
one_zero_record!(HyperbolicPcurve; {center, cosine, sine});
one_zero_record!(LinePcurve; {origin, direction});
one_zero_record!(OffsetPcurve; {distance, basis, depth});
one_zero_record!(ParabolaPcurve; {vertex, x_axis, y_axis, focal_distance});
one_zero_record!(PlacedPcurve; {basis, transform, depth});
one_zero_record!(PolarHarmonicPcurve; {radial_center, radial_cos, radial_sin, axial_origin, axial_cos, axial_sin});
one_zero_record!(PolarPcurveNurbs; {degree, knots, poles, periodic});
one_zero_record!(SphericalGreatCirclePcurve; {azimuth_origin, azimuth_rate, plane_phase, plane_slope});
one_zero_record!(TrimmedPcurve; {parameter_range, same_sense, basis, depth});
