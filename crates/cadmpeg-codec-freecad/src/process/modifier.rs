// SPDX-License-Identifier: Apache-2.0
//! Dressups, arrays, and copies: operations that take another's path.

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::units::{Feed, Quantity};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::process::groups::ProcessOwner;
use cadmpeg_ir::process::operation::{
    GeometryRole, ModifierKind, Operation, OperationKind, ProcessGeometry,
};
use cadmpeg_ir::process::settings::{
    Lead, LeadAlong, LeadAngleFrom, Leads, LineTurn, Linking, PlungeKind, PlungeStrategy,
};
use cadmpeg_ir::process::technology::{FeedRate, FeedRole, TabPlacement, TabShape, Tabs};
use cadmpeg_ir::process::{Choice, ProcessDimension};
use cadmpeg_ir::scalar::{Angle, Length};

use super::operation::blank_linking;
use super::parameter::Fields;
use super::source::{self, Class};
use super::tool::{degrees, nonnegative, positive};
use super::{chosen, selection};

/// The kind of a modifier, by its module where the class name is one that
/// several modules use.
pub(super) fn kind(class: Class<'_>) -> ModifierKind {
    let module = class.module.rsplit('.').next().unwrap_or_default();
    match (module.trim_start_matches("PathDressup"), class.name) {
        ("RampEntry", _) => ModifierKind::Ramp,
        ("LeadInOut", _) => ModifierKind::LeadInOut,
        ("Dogbone" | "DogboneII", _) => ModifierKind::Dogbone,
        ("AxisMap", _) => ModifierKind::AxisMap,
        ("Dragknife", _) => ModifierKind::DragKnife,
        ("ZCorrect", _) => ModifierKind::ProbeCorrection,
        (_, "DressupPathBoundary") => ModifierKind::Boundary,
        (_, "ObjectTagDressup") => ModifierKind::Tags,
        (_, "DressupArray" | "ObjectArray") => ModifierKind::Pattern,
        _ => ModifierKind::Unclassified,
    }
}

pub(super) fn read(fields: &mut Fields<'_, '_>, operation: &mut Operation) {
    let OperationKind::Modifier { modifier, .. } = &operation.kind else {
        return;
    };
    match modifier {
        ModifierKind::Ramp => ramp(fields, operation),
        ModifierKind::LeadInOut => lead_in_out(fields, operation),
        ModifierKind::Tags => tags(fields, operation),
        ModifierKind::Boundary => boundary(fields, operation),
        _ => {}
    }
}

/// The stock whose solid bounds the path. Its values are parameters of the
/// operation where no setup owns them.
fn boundary(fields: &mut Fields<'_, '_>, operation: &Operation) {
    let Some(stock) = fields.parameters.graph.link(fields.object, "Stock") else {
        return;
    };
    fields.take("Stock");
    fields.charge("the solid that bounds the path is a stock, and no record states it");
    let owner = ProcessOwner::Operation(operation.id.clone());
    if fields.parameters.owned_by(stock, &owner) {
        let mut stock = Fields::new(fields.parameters, stock);
        stock.take("Base");
        stock.rest();
    }
}

fn ramp(fields: &mut Fields<'_, '_>, operation: &mut Operation) {
    let method = match fields.option("Method") {
        Some("Helix") => Some(PlungeKind::Helix),
        Some("RampMethod1" | "RampMethod2" | "RampMethod3") => Some(PlungeKind::Ramp),
        _ => None,
    };
    // The stored angle is measured from the tool axis.
    let angle = fields.derived(
        &["Angle"],
        "90[deg] - {0}",
        Quantity::ANGLE,
        |values| 90.0 - values[0],
        degrees,
    );
    operation.plunge = Some(PlungeStrategy {
        kind: method.map(|method| Choice {
            value: Some(method),
            parameters: fields.held(&["Method"]),
        }),
        angle,
        helix_diameter: None,
        helix_taper: None,
        start_above: None,
    });
    if fields.option("RampFeedRate") == Some("Custom") {
        if let Some(feed) = fields.dimension("CustomFeedRate", Feed::new) {
            operation
                .technology
                .feeds
                .insert(FeedRole::Ramp, FeedRate::PerTime(feed));
        }
    }
}

/// The names of the properties of one lead.
struct Names {
    enabled: &'static str,
    style: &'static str,
    /// The radius, or before 1.1 the length.
    size: &'static str,
    angle: Option<&'static str>,
    extend: &'static str,
    invert: Option<&'static str>,
}

/// Before 1.1 both leads have a length and no angle.
const LENGTHS: [Names; 2] = [
    Names {
        enabled: "LeadIn",
        style: "StyleOn",
        size: "Length",
        angle: None,
        extend: "ExtendLeadIn",
        invert: None,
    },
    Names {
        enabled: "LeadOut",
        style: "StyleOff",
        size: "LengthOut",
        angle: None,
        extend: "ExtendLeadOut",
        invert: None,
    },
];

const RADII: [Names; 2] = [
    Names {
        enabled: "LeadIn",
        style: "StyleIn",
        size: "RadiusIn",
        angle: Some("AngleIn"),
        extend: "ExtendLeadIn",
        invert: Some("InvertIn"),
    },
    Names {
        enabled: "LeadOut",
        style: "StyleOut",
        size: "RadiusOut",
        angle: Some("AngleOut"),
        extend: "ExtendLeadOut",
        invert: Some("InvertOut"),
    },
];

fn lead_in_out(fields: &mut Fields<'_, '_>, operation: &mut Operation) {
    let names = if fields.property("StyleIn").is_some() {
        &RADII
    } else {
        &LENGTHS
    };
    let [entry, exit] = names;
    operation.leads = Some(Leads {
        entry: Some(lead(fields, entry)),
        exit: Some(lead(fields, exit)),
    });
    let stay_down = fields.boolean("KeepToolDown");
    let stay_down_distance = fields.dimension("RetractThreshold", nonnegative);
    if stay_down.is_some() || stay_down_distance.is_some() {
        operation.linking = Some(Linking {
            stay_down,
            stay_down_distance,
            ..blank_linking()
        });
    }
}

fn lead(fields: &mut Fields<'_, '_>, names: &Names) -> Lead {
    let mut lead = Lead {
        enabled: fields.boolean(names.enabled),
        arc_radius: None,
        arc_sweep: None,
        line_length: None,
        vertical_radius: None,
        line_turn: None,
        from_axis: None,
        helical: None,
    };
    let Some(style) = fields.option(names.style) else {
        if fields.property(names.style).is_some() {
            fields.charge("the style of a lead is an index with no list item");
        }
        return lead;
    };
    let angle = names.angle.and_then(|angle| fields.number(angle));
    let extend = fields.number(names.extend).unwrap_or(0.0);
    let turn = match (style, names.angle) {
        ("Arc", _) => {
            lead.arc_radius = fields.dimension(names.size, nonnegative);
            lead.arc_sweep = match names.angle {
                Some(angle) => fields.dimension(angle, degrees),
                None => Some(Dimension::Literal(Angle::QUARTER_TURN)),
            };
            lead.line_length = fields.dimension(names.extend, nonnegative);
            Some(LineTurn::Tangent)
        }
        ("Perpendicular", _) => {
            lead.line_length = length(fields, names);
            Some(LineTurn::Perpendicular)
        }
        ("Tangent", Some(_)) => {
            lead.line_length = length(fields, names);
            Some(LineTurn::Tangent)
        }
        ("Tangent", None) if extend == 0.0 && !fields.driven(names.extend) => {
            lead.line_length = fields.dimension(names.size, nonnegative);
            Some(LineTurn::Tangent)
        }
        ("Line", Some(name)) if angle.is_some_and(|angle| (0.0..=180.0).contains(&angle)) => {
            let backward = angle.is_some_and(|angle| angle > 90.0);
            lead.line_length = length(fields, names);
            let angle = if backward {
                fields.derived(
                    &[name],
                    "180[deg] - {0}",
                    Quantity::ANGLE,
                    |values| 180.0 - values[0],
                    degrees,
                )
            } else {
                fields.dimension(name, degrees)
            };
            let angle = fields.needed(name, angle);
            Some(LineTurn::Angle {
                angle,
                from: Some(chosen(LeadAngleFrom::Cut)),
                along: Some(if backward {
                    LeadAlong::Backward
                } else {
                    LeadAlong::Forward
                }),
            })
        }
        ("ArcZ", Some(name))
            if angle == Some(90.0) && extend == 0.0 && !fields.driven(names.extend) =>
        {
            lead.vertical_radius = fields.dimension(names.size, nonnegative);
            fields.take(name);
            fields.take(names.extend);
            None
        }
        _ => {
            fields.charge(&format!("a {style} lead has no form in the record"));
            return lead;
        }
    };
    if names
        .invert
        .is_some_and(|invert| fields.flag(invert) == Some(true))
    {
        fields.charge("an inverted lead turns to the other side of the cut");
    }
    lead.line_turn = turn.map(|turn| Choice {
        value: Some(turn),
        parameters: if fields.driven(names.style) {
            fields.held(&[names.style])
        } else {
            BTreeSet::new()
        },
    });
    if lead.line_turn.is_some() {
        fields.take(names.style);
    }
    lead
}

/// The length of a straight lead: its size and its extension.
fn length(fields: &mut Fields<'_, '_>, names: &Names) -> Option<ProcessDimension<Length>> {
    fields.derived(
        &[names.size, names.extend],
        "{0} + {1}",
        Quantity::LENGTH,
        |values| values[0] + values[1],
        nonnegative,
    )
}

/// The tabs of a path: a radius and a side angle of 90° give tabs of a
/// rectangular section. A position is the centre of a tab.
fn tags(fields: &mut Fields<'_, '_>, operation: &mut Operation) {
    let Some(positions) = fields.property("Positions") else {
        return;
    };
    let role = NonBlankString::new("Positions");
    let (Some(points), Some(role)) = (fields.parameters.graph.points(positions), role) else {
        fields.charge("Positions is not read");
        return;
    };
    fields.take("Positions");
    let disabled = fields
        .property("Disabled")
        .and_then(source::integers)
        .unwrap_or_default();
    let off: Vec<FinitePoint3> = points
        .iter()
        .enumerate()
        .filter(|(index, _)| i64::try_from(*index).is_ok_and(|index| disabled.contains(&index)))
        .map(|(_, point)| *point)
        .collect();
    if off.len() == disabled.len() {
        fields.take("Disabled");
    }
    if !points.is_empty() {
        operation.geometry.push(ProcessGeometry {
            role: GeometryRole::Native(role.clone()),
            source: selection::points(points),
            slot: None,
            combine: None,
        });
    }
    if !off.is_empty() {
        operation.geometry.push(ProcessGeometry {
            role: GeometryRole::Exclude,
            source: selection::points(off),
            slot: None,
            combine: None,
        });
    }
    let square = fields.number("Angle") == Some(90.0)
        && fields.number("Radius") == Some(0.0)
        && !fields.driven("Angle")
        && !fields.driven("Radius");
    if square {
        let height = fields.dimension("Height", positive);
        let height = fields.needed("Height", height);
        let width = fields.dimension("Width", positive);
        let width = fields.needed("Width", width);
        fields.take("Angle");
        fields.take("Radius");
        operation.technology.tabs = Some(Tabs {
            height,
            width,
            shape: chosen(TabShape::Rectangular),
            placement: TabPlacement::Native(role),
        });
    } else {
        fields.charge("a tab with sloped or rounded sides has no form in the record");
    }
}
