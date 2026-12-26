// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    Clip, Drawing, DrawingCurve, DrawingCurveGeometry, DrawingDefinition, DrawingSet, EdgeClass,
    HiddenLineMethod, Placed, ProjectionAngle, ProjectionGroup, ScaleFrom, SetSheet, Sheet,
    SheetSize, Template, TemplateGeometry, TemplateText, TitleBlockField, View, ViewDerivation,
};

rewrite_record!(Drawing, []; {id, name, visible, definition, assets, native_ref, unstated, native_options, source_settings});
rewrite_enum!(DrawingDefinition, []; {
    Set(field0),
    Sheet(field0),
    Template(field0),
    View(field0),
    ProjectionGroup(field0),
    Clip(field0),
    Native {native_type},
});
rewrite_record!(DrawingSet, []; {number, drawing_type, revision, intended_scale, sheets});
rewrite_record!(SetSheet, []; {sheet, number});
rewrite_record!(Sheet, []; {revision, size, template, items, scale, projection});
rewrite_record!(SheetSize, []; {width, height});
rewrite_record!(Placed, []; {drawing, position, rotation});
rewrite_record!(Template, []; {size, fields, geometry});
rewrite_record!(View, []; {derivation, shows, scale, scale_from, direction, x_direction, origin, perspective, hidden_line, edge_classes, iso_count, caption, curves});
rewrite_enum!(ViewDerivation, []; {
    Projected {of},
    Section {of, mark, origin, normal},
    Detail {of, mark, center, radius},
});
rewrite_record!(ProjectionGroup, []; {items, anchor, shows, scale, scale_from, projection});
rewrite_record!(Clip, []; {items, size});
rewrite_enum!(EdgeClass, []; {VisibleSmooth, VisibleSeam, VisibleIso, HiddenHard, HiddenSmooth, HiddenSeam, HiddenIso});
rewrite_enum!(ScaleFrom, []; {Sheet, Fit, Own});
rewrite_enum!(ProjectionAngle, []; {First, Third});
rewrite_enum!(HiddenLineMethod, []; {Exact, Polygonal});
rewrite_record!(TitleBlockField, []; {name, value});
rewrite_record!(DrawingCurve, []; {geometry, visibility, displayed, source});
rewrite_enum!(DrawingCurveGeometry, []; {
    Line {start, end},
    Circle {center, radius},
    Arc {center, radius, start, middle, end},
    Polyline {points},
    Ellipse {center, major, radii, range},
    Nurbs {nurbs},
});
rewrite_enum!(super::CurveVisibility, []; {Visible, Hidden});
rewrite_enum!(super::CurveSource, []; {Cosmetic, CenterLine});
rewrite_record!(TemplateGeometry, []; {curves, texts});
rewrite_record!(TemplateText, []; {text, position, height, field});
