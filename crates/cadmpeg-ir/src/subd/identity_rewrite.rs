// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    SubdCage, SubdEdge, SubdEdgeTag, SubdEdgeUse, SubdFace, SubdFaceSide, SubdGripDirection,
    SubdGripWedge, SubdPlaneFrame, SubdRadialMapSelector, SubdRadialSymmetry,
    SubdRadialSymmetryMap, SubdScheme, SubdSecondaryGrip, SubdSurface, SubdSymmetry,
    SubdSymmetryKind, SubdUserKnot, SubdVertex, SubdVertexGripLayout, SubdVertexTag,
};

rewrite_record!(SubdCage, []; {vertices, edges, faces, symmetries});
rewrite_record!(SubdEdge, []; {vertices, sharpness, tag, knot_interval, user_knot, sector_coefficients});
rewrite_enum!(SubdEdgeTag, []; {Smooth, SmoothX, Crease});
rewrite_scalar!(SubdUserKnot);
rewrite_scalar!(SubdEdgeUse);
rewrite_record!(SubdFace, []; {sides});
rewrite_record!(SubdFaceSide, []; {edges});
rewrite_enum!(SubdGripDirection, []; {North, East, South, West});
rewrite_enum!(SubdGripWedge, []; {
    Phantom {},
    Slot {edge, sector_face, spokes, sectors},
});
rewrite_scalar!(SubdPlaneFrame);
rewrite_enum!(SubdRadialMapSelector, []; {Ef, Er, Ff, Fr, Vf, Vr});
rewrite_record!(SubdRadialSymmetry, []; {segments, sweep, radial_maps});
rewrite_record!(SubdRadialSymmetryMap, []; {selector, pairs});
rewrite_enum!(SubdScheme, []; {CatmullClark, TSpline});
rewrite_record!(SubdSecondaryGrip, []; {source_index, point, weight});
rewrite_record!(SubdSurface, []; {id, scheme, cage, source_object});
rewrite_record!(SubdSymmetry, []; {kind, plane, face_pairs, edge_pairs, vertex_pairs});
rewrite_enum!(SubdSymmetryKind, []; {
    Correspondence {},
    Radial(field0),
});
rewrite_record!(SubdVertex, []; {point, tag, secondary_grips});
rewrite_record!(SubdVertexGripLayout, []; {direction, wedges});
rewrite_enum!(SubdVertexTag, []; {Smooth, Crease, Corner, Dart});

one_zero_record!(SubdEdgeUse; {edge, reversed});
one_zero_record!(SubdPlaneFrame; {origin, first_axis, second_axis});

one_zero_enum!(SubdUserKnot; {Inherit, Override(value)});
