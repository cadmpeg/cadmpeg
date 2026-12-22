// SPDX-License-Identifier: Apache-2.0
//! The walk over sheet metal (§6.6).

use cadmpeg_core::CodecError;

use crate::design::ops::sheet_metal::{
    AngleRange, BendAllowance, BendEquations, BendQuantity, BendSet, BendSpec, BendTable,
    BendTableLookup, ConnectBetween, Convert, ConvertBend, ConvertFrom, ConvertRip, CornerCut, CornerRelief,
    CornerSeamForm, Flange, FlangeHeight, FlangeWidth, Hem, HemForm, KFactorRow, KFactorTable,
    OutsideGrid, Relief, Rip, RipPath, RipWidth, SheetMetal, SheetMetalKind, SheetMetalRule,
    StampForm, StampOutline, VertexBend,
};

use super::{Collect, Walk};
use crate::design::units::Quantity;

collect_fields! {
    enum BendAllowance { Equations(f0), KFactor(f0), KFactorTable(f0), Table(f0) }
}

impl Walk for BendEquations {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        let Self {
            yields,
            angle: _,
            ranges,
        } = self;
        let quantity = match yields {
            BendQuantity::Compensation { .. }
            | BendQuantity::Deduction { .. }
            | BendQuantity::Allowance => Some(Quantity::LENGTH),
            BendQuantity::KFactor => Some(Quantity::REAL),
            BendQuantity::Native(_) => None,
        };
        for range in ranges {
            let AngleRange {
                from: _,
                from_inclusive: _,
                to: _,
                to_inclusive: _,
                value,
            } = range;
            into.push_expression(super::ExpressionPlace::BendAllowance(quantity), value);
            value.walk(into)?;
        }
        Ok(())
    }
}

collect_fields! {
    enum BendSet { Selected(f0), All }
    struct BendSpec { radius, radius_side: _, relief }
    struct BendTable { blocks: _, angle: _, value: _, lookup }
    struct BendTableLookup { thickness: _, radius: _, angle: _, outside }
    enum ConnectBetween { Apart(f0), SharedEdge(f0) }
    struct Convert {
        rule,
        thickness => "Convert.thickness",
        bend,
        body,
        fixed,
        from,
        rips,
        keep_solid: _,
    }
    enum ConvertBend {
        Edge { radius, edge },
        Face { face },
    }
    enum ConvertFrom { Faces { side: _, bends }, ThinSolid }
    struct ConvertRip { gap => "ConvertRip.gap", path }
    enum CornerRelief {
        Round { diameter => "CornerRelief::Round.diameter" },
        Square { width => "CornerRelief::Square.width" },
        Absent,
        Tear,
        TrimToBend,
        Native(_),
    }
    enum CornerCut {
        Round { radius => "CornerCut::Round.radius" },
        Square { width => "CornerCut::Square.width" },
        Tear,
        Native(_),
    }
    enum CornerSeamForm {
        Butt { gap => "CornerSeamForm::Butt.gap" },
        Overlap { gap => "CornerSeamForm::Overlap.gap", over: _ },
        Native(_),
    }
    struct Flange {
        rule,
        angle,
        bend,
        edges,
        height,
        width,
        outline,
        height_datum: _,
        position: _,
    }
    enum FlangeHeight { UpTo { offset, target }, Distance(f0) }
}

impl Walk for FlangeWidth {
    fn walk<'a>(&'a self, into: &mut Collect<'a, '_>) -> Result<(), CodecError> {
        match self {
            Self::FromReference {
                from,
                offset,
                width,
                reversed,
            } => {
                into.operand(reversed.as_ref(), "FlangeWidth::FromReference.reversed")?;
                into.operand(offset.as_ref(), "FlangeWidth::FromReference.offset")?;
                into.operand(width.as_ref(), "FlangeWidth::FromReference.width")?;
                from.walk(into)
            }
            Self::Centered { width } => into.operand(width.as_ref(), "FlangeWidth::Centered.width"),
            Self::FromEnds { first, second } => {
                into.operand(first.as_ref(), "FlangeWidth::FromEnds.first")?;
                into.operand(second.as_ref(), "FlangeWidth::FromEnds.second")?;
                Ok(())
            }
            Self::PerEdge(f0) => f0
                .iter()
                .flatten()
                .try_for_each(|entry| into.operand(entry.as_ref(), "FlangeWidth::PerEdge")),
            Self::CenteredPerEdge(f0) => f0
                .iter()
                .try_for_each(|entry| into.operand(entry.as_ref(), "FlangeWidth::CenteredPerEdge")),
            Self::Full => Ok(()),
        }
    }
}

collect_fields! {
    struct Hem { rule, form, edges, side: _, position: _ }
    enum HemForm {
        Flat { length => "HemForm::Flat.length", length_basis: _, gap },
        Open { length => "HemForm::Open.length", length_basis: _, gap => "HemForm::Open.gap" },
        FlatOrOpen {
            length => "HemForm::FlatOrOpen.length",
            length_basis: _,
            gap => "HemForm::FlatOrOpen.gap",
        },
        Teardrop {
            radius => "HemForm::Teardrop.radius",
            length => "HemForm::Teardrop.length",
            gap => "HemForm::Teardrop.gap",
        },
        Rolled { radius => "HemForm::Rolled.radius", angle => "HemForm::Rolled.angle" },
        Native(_),
    }
    struct KFactorRow { ratio: _, k_factor }
    struct KFactorTable { rows, lookup: _ }
    enum OutsideGrid { BackupKFactor { k_factor } }
    struct Relief { shape: _, width, width_ratio, depth }
    enum Rip { Faces { faces }, Along { width, path } }
    enum RipPath {
        Ruling { face, at },
        Line { face, from, to },
        Edges(f0),
        Sketched { profile, through: _ },
    }
    enum RipWidth { Gap { gap => "RipWidth::Gap.gap", side: _ }, Tear }
    struct SheetMetal { kind, native_options, source_settings }
    enum SheetMetalKind {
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
        ApplyRule { rule, bodies },
        Wall { rule, thickness, profile, side: _ },
        ContourFlange { rule, thickness, bend, profile, edges, width, extent, vertex_bends },
        Flange(f0),
        Hem(f0),
        Bend {
            angle,
            radius,
            flat_length,
            line,
            radius_side: _,
            zone: _,
            line_face: _,
            fixed_side: _,
        },
        Connect { radius, between, extension: _, double: _ },
        Rip(f0),
        Convert(f0),
        BreakCorner { size => "SheetMetalKind::BreakCorner.size", corners, shape: _ },
        CornerSeam { rule, seam, relief, corners },
        CornerRelief { rule, cut, corners },
        ExtendWall { edge, to },
        ExtrudedHole {
            rule,
            height => "SheetMetalKind::ExtrudedHole.height",
            root_fillet,
            bore,
            entry,
        },
        Stamp { rule, entry, form },
        ToolForm { rule, tool, placement, constraints },
        Unfold { fixed, bends },
        Refold { bends },
        FlatPattern { fixed },
        Native(_),
    }
    struct SheetMetalRule, scoped {
        id: _,
        scope: _,
        name: _,
        thickness,
        bend,
        allowance,
        native_options,
        source_settings,
        native_ref: _,
    }
    enum StampForm {
        Raised {
            height => "StampForm::Raised.height",
            wall_angle => "StampForm::Raised.wall_angle",
            rim_radius,
            floor_radius,
            outline,
        },
        Bridge {
            height => "StampForm::Bridge.height",
            wall_angle => "StampForm::Bridge.wall_angle",
            length => "StampForm::Bridge.length",
            width => "StampForm::Bridge.width",
            rim_radius,
            floor_radius,
            relief_length,
            placement,
        },
        Louver {
            depth => "StampForm::Louver.depth",
            flap_angle => "StampForm::Louver.flap_angle",
            wall_angle => "StampForm::Louver.wall_angle",
            rim_radius,
            profile,
            open_edge,
        },
        Bead {
            height => "StampForm::Bead.height",
            section_radius => "StampForm::Bead.section_radius",
            end_radius => "StampForm::Bead.end_radius",
            path,
        },
        StiffeningRib {
            length => "StampForm::StiffeningRib.length",
            bottom_radius => "StampForm::StiffeningRib.bottom_radius",
            wall_angle => "StampForm::StiffeningRib.wall_angle",
            rim_radius => "StampForm::StiffeningRib.rim_radius",
            bend,
            at,
        },
    }
    enum StampOutline {
        Profile(f0),
        Circle { diameter => "StampOutline::Circle.diameter", center },
    }
    struct VertexBend { radius => "VertexBend.radius", vertex, radius_side: _ }
}
