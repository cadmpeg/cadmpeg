// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    CircleCurve, ConeSurface, CylinderSurface, DegenerateCurve, EllipseCurve, HyperbolaCurve,
    LineCurve, ParabolaCurve, PlaneSurface, SphereSurface, TorusSurface,
};

rewrite_scalar!(CircleCurve);
rewrite_scalar!(ConeSurface);
rewrite_scalar!(CylinderSurface);
rewrite_scalar!(DegenerateCurve);
rewrite_scalar!(EllipseCurve);
rewrite_scalar!(HyperbolaCurve);
rewrite_scalar!(LineCurve);
rewrite_scalar!(ParabolaCurve);
rewrite_scalar!(PlaneSurface);
rewrite_scalar!(SphereSurface);
rewrite_scalar!(TorusSurface);

one_zero_record!(CircleCurve; {center, radius, frame});
one_zero_record!(ConeSurface; {origin, radius, ratio, half_angle, frame});
one_zero_record!(CylinderSurface; {origin, radius, frame});
one_zero_record!(DegenerateCurve; {point});
one_zero_record!(EllipseCurve; {center, radii, frame});
one_zero_record!(HyperbolaCurve; {center, major_radius, minor_radius, frame});
one_zero_record!(LineCurve; {origin, direction});
one_zero_record!(ParabolaCurve; {vertex, focal_distance, frame});
one_zero_record!(PlaneSurface; {origin, frame});
one_zero_record!(SphereSurface; {center, radius, frame});
one_zero_record!(TorusSurface; {center, major_radius, minor_radius, frame, parameter_frame_reversed});
one_zero_record!(super::OrderedMajorRadius; {major, minor});
