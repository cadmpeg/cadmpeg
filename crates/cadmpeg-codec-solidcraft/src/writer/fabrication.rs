// SPDX-License-Identifier: Apache-2.0
//! Cell grids, living hinges, finger joints, and tab and slot joints.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::design::construction::{kinds, Construction};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::fabrication::{
    CellBoundary, CellField, CellForm, CellLattice, CellShape, HingeBoundary, LivingHinge,
    PlateJoint, PlateJointKind, TabReliefStyle, TabSlot,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{NativeOption, SymmetricMeasure, Targets};
use cadmpeg_ir::design::selection::{Anchor, Picks};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Fraction, Length, NonNegativeLength, PositiveLength};
use serde_json::Value;

use super::expr::{dimension, Names};
use super::lower::Lineage;
use super::records::{own_name, restore};

fn refuse(reason: impl std::fmt::Display) -> CodecError {
    CodecError::NotImplemented(format!("SolidCraft fabrication feature {reason}"))
}

/// A record and the names of the parameters that its fields can bind.
struct Fields<'a> {
    record: Value,
    names: &'a Names,
}

impl Fields<'_> {
    fn put<T: Copy>(
        &mut self,
        key: &str,
        value: Option<&Dimension<T>>,
        literal: impl Fn(T) -> f64,
        unit: &str,
    ) -> Result<(), CodecError> {
        if value.is_some() {
            self.record[key] = json!(dimension(value, self.names, literal, unit)?);
        }
        Ok(())
    }

    fn width(
        &mut self,
        key: &str,
        value: Option<&Dimension<NonNegativeLength>>,
    ) -> Result<(), CodecError> {
        self.put(key, value, NonNegativeLength::get, " mm")
    }

    fn size(
        &mut self,
        key: &str,
        value: Option<&Dimension<PositiveLength>>,
    ) -> Result<(), CodecError> {
        self.put(key, value, PositiveLength::get, " mm")
    }

    fn angle(&mut self, key: &str, value: Option<&Dimension<Angle>>) -> Result<(), CodecError> {
        self.put(key, value, Angle::get, " rad")
    }

    fn real(&mut self, key: &str, value: Option<&Dimension<FiniteReal>>) -> Result<(), CodecError> {
        self.put(key, value, FiniteReal::get, "")
    }

    /// Refuses a record that lacks a field of `keys`.
    fn require(&self, keys: &[&str]) -> Result<(), CodecError> {
        match keys.iter().find(|key| self.record.get(**key).is_none()) {
            Some(key) => Err(refuse(format_args!("does not state its {key}"))),
            None => Ok(()),
        }
    }

    fn anchor(&mut self, anchor: Option<&Construction<kinds::Point>>) -> Result<(), CodecError> {
        let Some(anchor) = anchor else {
            return Ok(());
        };
        let point = anchor
            .resolved
            .filter(|_| super::planes::fixed(anchor))
            .ok_or_else(|| refuse("has an anchor that follows other geometry"))?
            .get();
        self.record["anchor"] =
            json!([point.x, point.y, point.z].map(|value| format!("{value} mm")));
        Ok(())
    }

    fn targets(&mut self, lineage: &Lineage, targets: Option<&Targets>) -> Result<(), CodecError> {
        match targets {
            None | Some(Targets::All) => Ok(()),
            Some(targets) if *targets == Targets::unread(Anchor::Input) => Ok(()),
            Some(Targets::Selected(selection)) => {
                self.record["targets"] = json!(super::body_ops::bodies(lineage, selection)?);
                Ok(())
            }
        }
    }

    fn close<'o>(
        mut self,
        options: impl IntoIterator<Item = (&'o CodecName, &'o NativeOption)>,
    ) -> Result<Value, CodecError> {
        let mut left = Vec::new();
        // It names a feature of the design that was read.
        let holds = |name: &str| name != "target_features";
        restore(options, &mut self.record, holds, &mut left);
        if left.is_empty() {
            Ok(self.record)
        } else {
            Err(refuse(format_args!("has {}", left.join(", "))))
        }
    }
}

fn boundary(boundary: &CellBoundary) -> &'static str {
    match boundary {
        CellBoundary::Whole => "whole",
        CellBoundary::Snapped { .. } => "snap",
        CellBoundary::Trimmed => "free",
    }
}

fn cells(
    ir: &CadIr,
    lineage: &Lineage,
    cells: &CellShape,
    fields: &mut Fields<'_>,
) -> Result<(), CodecError> {
    let lattice = |lattice: &Option<CellLattice>| match lattice {
        Some(CellLattice::Square) => "square",
        Some(CellLattice::Hexagonal) | None => "hexagonal",
    };
    let size = match cells {
        CellShape::Hexagon { size } => {
            fields.record["shape"] = json!("hexagon");
            size
        }
        CellShape::Square { size } => {
            fields.record["shape"] = json!("square");
            size
        }
        CellShape::Triangle { size } => {
            fields.record["shape"] = json!("triangle");
            size
        }
        CellShape::Circle {
            size,
            lattice: dots,
        } => {
            fields.record["shape"] = json!("circle");
            fields.record["dot_grid"] = json!(lattice(dots));
            size
        }
        CellShape::Polygon {
            size,
            sides,
            lattice: dots,
        } => {
            fields.record["shape"] = json!("polygon");
            fields.record["dot_grid"] = json!(lattice(dots));
            fields.put("sides", sides.as_ref(), f64::from, "")?;
            size
        }
        CellShape::Voronoi {
            size,
            seed,
            irregularity,
            corner_radius,
        } => {
            fields.record["shape"] = json!("voronoi");
            fields.real("seed", seed.as_ref())?;
            fields.put("irregularity", irregularity.as_ref(), Fraction::get, "")?;
            fields.width("corner_radius", corner_radius.as_ref())?;
            size
        }
        CellShape::Profile {
            profile,
            origin,
            pitch,
            stagger,
            angle,
            alternate_mirrored,
        } => {
            let (_, _, sketch) =
                super::extrude::picked_sketch(ir, lineage, profile).map_err(refuse)?;
            let whole = matches!(
                &profile.picks,
                Picks::Named(picks) if picks.as_slice().iter().all(|pick| matches!(
                    pick.target,
                    cadmpeg_ir::design::selection::PickTarget::Sketch(_)
                ))
            );
            if !whole {
                return Err(refuse("repeats a part of a sketch"));
            }
            fields.record["cell_sketch"] = json!(sketch);
            for (key, value) in ["cell_origin_x", "cell_origin_y"].iter().zip(origin) {
                fields.put(key, value.as_ref(), Length::get, " mm")?;
            }
            for (key, value) in ["pitch_x", "pitch_y"].iter().zip(pitch) {
                fields.size(key, value.as_ref())?;
            }
            fields.real("stagger", stagger.as_ref())?;
            fields.angle("cell_angle", angle.as_ref())?;
            fields.record["flip"] = json!(alternate_mirrored);
            return Ok(());
        }
    };
    fields.size("size", size.as_ref())?;
    fields.require(&["size"])
}

pub(super) fn cell_field(
    ir: &CadIr,
    lineage: &Lineage,
    field: &CellField,
    head: Value,
) -> Result<Value, CodecError> {
    let (_, sketch, profiles) = super::extrude::profile(ir, lineage, &field.region, None)?;
    let mut fields = Fields {
        record: head,
        names: &lineage.parameters,
    };
    fields.record["type"] = json!("cell_grid");
    fields.record["sketch"] = json!(sketch);
    fields.record["profiles"] = profiles;
    fields.record["mode"] = json!(match field.form {
        Some(CellForm::Raised) => "raised",
        Some(CellForm::Cut) => "cut",
        None => return Err(refuse("does not state whether its cells are cut")),
    });
    cells(ir, lineage, &field.cells, &mut fields)?;
    fields.width("web", field.web.as_ref())?;
    fields.require(&["web"])?;
    fields.angle("angle", field.angle.as_ref())?;
    fields.anchor(field.anchor.as_ref())?;
    let edge = field
        .boundary
        .as_ref()
        .ok_or_else(|| refuse("does not state what its boundary does to cells"))?;
    fields.record["clip"] = json!(boundary(edge));
    if let CellBoundary::Snapped { inset } = edge {
        fields.real("snap_inset", inset.as_ref())?;
    }
    if let Some(edge) = &field.keep_out_boundary {
        if matches!(edge, CellBoundary::Snapped { inset: Some(_) }) {
            return Err(refuse("snaps its cells to a hole with an inset"));
        }
        fields.record["keepout_clip"] = json!(boundary(edge));
    }
    fields.width("margin", field.margin.as_ref())?;
    let (direction, depth) = match &field.extent {
        Some(Span::Between { start, end }) => match (start.as_ref(), end.as_ref()) {
            (Limit::AtOrigin, Limit::Amount(depth)) => ("positive", Some(depth)),
            (Limit::Amount(depth), Limit::AtOrigin) => ("negative", Some(depth)),
            (Limit::AtOrigin, Limit::ThroughAll) => ("positive", None),
            (Limit::ThroughAll, Limit::AtOrigin) => ("negative", None),
            (Limit::ThroughAll, Limit::ThroughAll) => ("symmetric", None),
            _ => return Err(refuse("has an unsupported extent")),
        },
        Some(Span::Symmetric {
            amount: Some(depth),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        }) => ("symmetric", Some(depth)),
        _ => return Err(refuse("has an unsupported extent")),
    };
    fields.record["direction"] = json!(direction);
    fields.record["through_all"] = json!(depth.is_none());
    fields.put("depth", depth, Length::get, " mm")?;
    fields.targets(lineage, field.targets.as_ref())?;
    fields.close(field.native_options.iter().chain(&field.source_settings))
}

pub(super) fn living_hinge(
    ir: &CadIr,
    lineage: &Lineage,
    hinge: &LivingHinge,
    head: Value,
) -> Result<Value, CodecError> {
    let (_, sketch, profiles) = super::extrude::profile(ir, lineage, &hinge.region, None)?;
    let mut fields = Fields {
        record: head,
        names: &lineage.parameters,
    };
    fields.record["type"] = json!("living_hinge");
    fields.record["sketch"] = json!(sketch);
    fields.record["profiles"] = profiles;
    fields.size("slot_length", hinge.slot_length.as_ref())?;
    fields.size("bridge", hinge.bridge.as_ref())?;
    fields.size("row_spacing", hinge.row_spacing.as_ref())?;
    fields.require(&["slot_length", "bridge", "row_spacing"])?;
    fields.size("slot_width", hinge.slot_width.as_ref())?;
    fields.angle("angle", hinge.angle.as_ref())?;
    fields.anchor(hinge.anchor.as_ref())?;
    fields.record["clip"] = json!(match hinge.boundary {
        Some(HingeBoundary::RunOut) => "run_out",
        Some(HingeBoundary::Shortened) => "shorten",
        Some(HingeBoundary::Whole) => "whole",
        None => return Err(refuse("does not state what its boundary does to slots")),
    });
    fields.width("margin", hinge.margin.as_ref())?;
    fields.targets(lineage, hinge.targets.as_ref())?;
    fields.close(hinge.native_options.iter().chain(&hinge.source_settings))
}

/// The record of `joint` and the bodies that it changes.
pub(super) fn plate_joint(
    lineage: &Lineage,
    joint: &PlateJoint,
    head: Value,
) -> Result<(Value, Vec<String>), CodecError> {
    let mut fields = Fields {
        record: head,
        names: &lineage.parameters,
    };
    fields.width("clearance", joint.clearance.as_ref())?;
    fields.require(&["clearance"])?;
    let options = || joint.native_options.iter().chain(&joint.source_settings);
    match &joint.kind {
        PlateJointKind::Finger {
            plates,
            count,
            inverted,
            edge_offset,
        } => {
            let bodies = super::body_ops::bodies(lineage, plates)?;
            let Some(Dimension::Literal(count)) = count else {
                return Err(refuse("has a finger count that is no number"));
            };
            fields.record["type"] = json!("finger_joint");
            fields.record["bodies"] = json!(bodies);
            fields.record["count"] = json!(count);
            fields.record["inverted"] = json!(inverted);
            fields.put("edge_offset", edge_offset.as_ref(), Length::get, " mm")?;
            Ok((fields.close(options())?, bodies))
        }
        PlateJointKind::TabSlot(joint) => {
            let TabSlot {
                tabbed,
                slotted,
                count,
                spacing,
                tab_width,
                end_distance,
                thickness_clearance,
                protrusion,
                tip_chamfer,
                variation,
                relief,
            } = joint.as_ref();
            fields.record["type"] = json!("tab_slot");
            let mut bodies = Vec::new();
            for (key, plates) in [("tab_plates", tabbed), ("slot_plates", slotted)] {
                let names = super::body_ops::bodies(lineage, plates)?;
                fields.record[key] = plate_picks(options(), key, &names);
                bodies.extend(names);
            }
            fields.put("count", count.as_ref(), f64::from, "")?;
            fields.size("spacing", spacing.as_ref())?;
            fields.size("tab_width", tab_width.as_ref())?;
            fields.width("end_distance", end_distance.as_ref())?;
            fields.width("thickness_clearance", thickness_clearance.as_ref())?;
            fields.width("protrusion", protrusion.as_ref())?;
            fields.width("tip_chamfer", tip_chamfer.as_ref())?;
            if let Some(variation) = variation {
                fields.width("width_jitter", variation.width.as_ref())?;
                fields.real("seed", variation.seed.as_ref())?;
            }
            if let Some(relief) = relief {
                fields.record["relief"] = json!(match relief.style {
                    TabReliefStyle::Dogbone => "dogbone",
                    TabReliefStyle::TBone => "tbone",
                });
                fields.size("bit_diameter", relief.diameter.as_ref())?;
                if let Some(roots) = relief.tab_roots {
                    fields.record["relief_tab_roots"] = json!(roots);
                }
            }
            let rest = options().filter(|(name, _)| {
                own_name(name).is_none_or(|name| !["tab_plates", "slot_plates"].contains(&name))
            });
            bodies.sort();
            bodies.dedup();
            Ok((fields.close(rest)?, bodies))
        }
    }
}

/// The picks of the plates `names`, with the key and the place that the
/// source kept for each.
fn plate_picks<'o>(
    options: impl IntoIterator<Item = (&'o CodecName, &'o NativeOption)>,
    key: &str,
    names: &[String],
) -> Value {
    let source = options.into_iter().find_map(|(name, option)| {
        let NativeOption::Text(Dimension::Literal(text)) = option else {
            return None;
        };
        (own_name(name) == Some(key))
            .then(|| serde_json::from_str::<Vec<Value>>(text.as_str()).ok())?
    });
    let kept = source.filter(|source| source.len() == names.len());
    names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let mut record = kept
                .as_ref()
                .map_or_else(|| json!({}), |kept| kept[index].clone());
            record["body"] = json!(name);
            record
        })
        .collect()
}
