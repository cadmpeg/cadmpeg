// SPDX-License-Identifier: Apache-2.0
//! The walk over sheet metal (§6.6).

use cadmpeg_core::CodecError;

use crate::design::ops::sheet_metal::{
    AngleRange, BendAllowance, BendEquations, BendSet, ConnectBetween, Convert, ConvertBend,
    ConvertFrom, ConvertRip, Flange, FlangeHeight, FlangeWidth, Hem, Rip, RipPath, SheetMetal,
    SheetMetalKind, SheetMetalRule, StampForm, StampOutline, VertexBend,
};

use super::{Visit, Walk};

normalize_fields! {
    struct AngleRange { from: _, from_inclusive: _, to: _, to_inclusive: _, value }
    enum BendAllowance { Equations(f0), KFactor(_), KFactorTable(_), Table(_) }
    struct BendEquations { yields: _, angle: _, ranges }
    enum BendSet {
        Selected(f0),
        All,
    }
    enum ConnectBetween { Apart(f0), SharedEdge(f0) }
    struct Convert { body, fixed, thickness: _, from, rips, bend: _, keep_solid: _, rule: _ }
    enum ConvertBend {
        Edge { edge, radius: _ },
        Face { face },
    }
    enum ConvertFrom { Faces { side: _, bends }, ThinSolid }
    struct ConvertRip { path, gap: _ }
    struct Flange {
        edges,
        height,
        angle: _,
        width,
        bend: _,
        rule: _,
        height_datum: _,
        position: _,
        corner: _,
        outline,
    }
    enum FlangeHeight {
        UpTo { target, offset: _ },
        Distance(_),
    }
    enum FlangeWidth {
        FromReference { from, offset: _, width: _, reversed: _ },
        Full,
        Centered { width: _ },
        FromEnds { first: _, second: _ },
        PerEdge(_),
        CenteredPerEdge(_),
    }
    struct Hem { edges, form: _, side: _, position: _, rule: _ }
    enum Rip { Faces { faces }, Along { path, width: _ } }
    enum RipPath {
        Ruling { face, at },
        Line { face, from, to },
        Edges(f0),
        Sketched { profile, through: _ },
    }
    struct SheetMetal { kind, allowance, native_options, source_settings }
    enum SheetMetalKind {
        ApplyRule { rule: _, bodies },
        Wall { profile, thickness: _, side: _, rule: _ },
        AttachedPlate { profile, thickness: _, side: _, attachment },
        AttachedBend {
            plate: _,
            attachment,
            inside_radius: _,
            relief: _,
            transition_form: _,
            transition_radius: _,
        },
        UnchangedCorner { bend: _ },
        ContourFlange {
            profile,
            edges,
            width,
            extent,
            thickness: _,
            bend: _,
            vertex_bends,
            rule: _,
        },
        Flange(f0),
        Hem(f0),
        Bend {
            line,
            angle: _,
            radius: _,
            radius_side: _,
            flat_length: _,
            zone: _,
            line_face: _,
            fixed_side: _,
        },
        Connect { between, radius: _, extension: _, double: _ },
        Rip(f0),
        Convert(f0),
        BreakCorner { corners, size: _, shape: _ },
        CornerSeam { corners, seam: _, relief: _, rule: _ },
        CornerRelief { corners, relief: _ },
        ExtendWall { edge, to },
        ExtrudedHole { bore, entry, height: _, root_fillet: _, rule: _ },
        Stamp { entry, form, rule: _ },
        ToolForm { tool: _, placement, constraints, rule: _ },
        Unfold { fixed, bends },
        Refold { bends },
        FlatPattern { fixed },
        Native(_),
    }
    struct SheetMetalRule {
        id: _,
        scope: _,
        name: _,
        thickness: _,
        bend: _,
        allowance,
        native_options,
        source_settings,
        native_ref: _,
    }
    enum StampForm {
        Raised { outline, height: _, wall_angle: _, rim_radius: _, floor_radius: _ },
        Bridge {
            placement,
            height: _,
            wall_angle: _,
            length: _,
            width: _,
            rim_radius: _,
            floor_radius: _,
            relief_length: _,
        },
        Louver { profile, open_edge, depth: _, flap_angle: _, wall_angle: _, rim_radius: _ },
        Bead { path, height: _, section_radius: _, end_radius: _ },
        StiffeningRib { bend, at, length: _, bottom_radius: _, wall_angle: _, rim_radius: _ },
    }
    enum StampOutline {
        Profile(f0),
        Circle { center, diameter: _ },
    }
    struct VertexBend { vertex, radius: _, radius_side: _ }
}
