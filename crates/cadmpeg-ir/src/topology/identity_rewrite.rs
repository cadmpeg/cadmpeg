// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    AnchoredVertexUse, Body, BodyKind, Coedge, CoedgeUseCurve, Color, Edge, EdgeCarrier, EdgeEnds,
    Face, FaceLoops, IncreasingParameterInterval, Loop, LoopBoundary, LoopRing, ParameterInterval,
    PcurveUse, Point, Region, RegionUnstated, Sense, Shell, ShellMember, Unstated, Vertex,
};

rewrite_record!(AnchoredVertexUse, []; {vertex, after, pcurves});
rewrite_record!(Body, []; {id, kind, transform, name, color, visible, unstated});
rewrite_enum!(BodyKind, []; {Solid, Sheet, Wire, General});
rewrite_record!(Coedge, []; {id, owner_loop, edge, radial_next, sense, pcurves, use_curve});
rewrite_record!(CoedgeUseCurve, []; {curve, parameter_range});
rewrite_scalar!(Color);
rewrite_record!(Edge, []; {id, carrier, ends, tolerance});
rewrite_record!(EdgeEnds, []; {start, end});
rewrite_enum!(EdgeCarrier, []; {
    Free,
    Endpoints(field0),
    Curve(field0),
    Bounded(field0, field1),
});
rewrite_record!(Face, []; {id, shell, surface, sense, loops, non_boundary_wires, name, color, tolerance});
rewrite_enum!(FaceLoops, []; {
    Unspecified {loops},
    Classified {outer, inner},
    PartialUnspecified {loops},
    PartialClassified {outer, inner},
});
rewrite_scalar!(IncreasingParameterInterval);
rewrite_record!(Loop, []; {id, face, boundary});
rewrite_enum!(LoopBoundary, []; {
    Vertex {vertex, pcurves},
    Ring(field0),
});
rewrite_record!(LoopRing, []; {coedges, vertex_uses});
rewrite_scalar!(ParameterInterval);
rewrite_record!(PcurveUse, []; {pcurve, isoparametric, parameter_range});
rewrite_record!(Point, []; {id, position, source_object});
rewrite_record!(Region, []; {id, body, shells, unstated});
rewrite_enum!(RegionUnstated, []; {
    Voids,
    Exterior {voids},
    Unclassified {shells},
});
rewrite_enum!(Sense, []; {Forward, Reversed});
rewrite_record!(Shell, []; {id, region, members, unstated});
rewrite_enum!(Unstated, []; {Members});
rewrite_enum!(ShellMember, []; {
    WireEdge {id},
    FreeVertex {id},
    Subd {id},
});
rewrite_record!(Vertex, []; {id, point, tolerance});

rewrite_record!(super::FaceWireUse, []; {boundary_loop, edges}; literal {source_order, orientation});
rewrite_record!(super::FaceEdgeUse, []; {edge, pcurves}; literal {role, orientation, source_order});

one_zero_record!(Color; {r, g, b, a});
one_zero_wrapper!(ParameterInterval);
one_zero_wrapper!(IncreasingParameterInterval);
one_zero_enum!(super::UseOrientation; {Forward, Reversed, Internal, External});
one_zero_enum!(super::NonBoundaryRole; {Internal, External});
