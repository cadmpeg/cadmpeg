// SPDX-License-Identifier: Apache-2.0
//! Cell grids, living hinges, finger joints, and tab and slot joints.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::fabrication::{
    CellBoundary, CellField, CellForm, CellLattice, CellShape, HingeBoundary, LivingHinge,
    PlateJoint, PlateJointKind, TabRelief, TabReliefStyle, TabSlot, TabVariation,
};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::{NativeOptions, SymmetricMeasure, Targets};
use cadmpeg_ir::design::selection::PickTarget;
use cadmpeg_ir::scalar::{FiniteReal, Fraction, NonNegativeLength};
use serde_json::Value;

use super::bind;
use super::expr::Kind;
use super::fields::Fields;
use super::make;
use super::operations::Inputs;
use super::sketch;

/// The fields that [`super::Walk`] reads of every feature record.
const SHARED: &[&str] = &[
    "id",
    "name",
    "type",
    "suppressed",
    "component",
    "param_names",
    "body_names",
];

impl Inputs<'_> {
    fn width(&self, value: &Value) -> Option<Dimension<NonNegativeLength>> {
        let literal = make::non_negative(self.scope.eval_json(value, Kind::Length)?)?;
        Some(bind::signed_link(self.scope, value, Kind::Length).unwrap_or(literal))
    }

    fn real(&self, value: &Value) -> Option<Dimension<FiniteReal>> {
        let literal = FiniteReal::new(self.scope.eval_json(value, Kind::Unitless)?)?;
        Some(
            bind::signed_link(self.scope, value, Kind::Unitless)
                .unwrap_or(Dimension::Literal(literal)),
        )
    }

    fn part(&self, value: &Value) -> Option<Dimension<Fraction>> {
        let literal = Fraction::new(self.scope.eval_json(value, Kind::Unitless)?)?;
        Some(
            match bind::signed_link::<Fraction>(self.scope, value, Kind::Unitless) {
                Some(Dimension::Parameter(id)) => Dimension::Parameter(id),
                _ => Dimension::Literal(literal),
            },
        )
    }

    fn known_sketch(&self, value: &Value) -> Option<u64> {
        value.as_u64().filter(|id| self.sketches.contains_key(id))
    }

    /// The bodies that `record` changes. An upstream feature whose bodies it
    /// also changes stays a native option.
    fn changed(&self, fields: &mut Fields<'_>, record: &Value) -> Targets {
        let targets = make::body_targets(record, self.bodies);
        if matches!(targets, Targets::Selected(_)) {
            fields.skip(&["targets", "participants"]);
        }
        targets
    }

    pub(super) fn cell_grid(&self, record: &Value) -> Option<FeatureOperation> {
        let fields = &mut Fields::of(record);
        fields.skip(SHARED);
        let sketch = fields.take("sketch", |id| self.known_sketch(id))?;
        let region = self.decode_profile(record, sketch)?;
        fields.skip(&["profiles"]);
        let cells = self.cells(fields)?;
        let boundary = |value: &Value, inset| {
            Some(match value.as_str()? {
                "whole" => CellBoundary::Whole,
                "snap" => CellBoundary::Snapped { inset },
                "free" => CellBoundary::Trimmed,
                _ => return None,
            })
        };
        let snaps = fields
            .get("clip")
            .is_none_or(|clip| clip.as_str() == Some("snap"));
        let inset = if snaps {
            fields.take("snap_inset", |value| self.real(value))
        } else {
            None
        };
        let kept = match fields.get("clip") {
            None => CellBoundary::Snapped { inset },
            Some(_) => fields.take("clip", |value| boundary(value, inset))?,
        };
        let amount = fields.take("depth", |value| bind::signed_length(self.scope, value));
        let direction = fields.take("direction", Value::as_str);
        let extent = if fields.flag("through_all") {
            match direction {
                Some("symmetric") => Span::each_side(Limit::ThroughAll),
                Some("negative") => Span::between(Limit::ThroughAll, Limit::AtOrigin),
                _ => Span::one_side(Limit::ThroughAll),
            }
        } else {
            match direction {
                Some("symmetric") => Span::symmetric(amount?, SymmetricMeasure::Total),
                Some("negative") => Span::between(Limit::Amount(amount?), Limit::AtOrigin),
                _ => Span::one_side(Limit::Amount(amount?)),
            }
        };
        let raised = fields.take("mode", Value::as_str) == Some("raised");
        let targets = self.changed(fields, record);
        let mut field = CellField::new(region, cells);
        field.web = fields.take("web", |value| self.width(value));
        field.angle = fields.take("angle", |value| bind::signed_angle(self.scope, value));
        field.anchor = fields.take("anchor", |value| {
            make::point(sketch::point(Some(value), self.scope)?)
        });
        field.boundary = Some(kept);
        field.keep_out_boundary = fields.take("keepout_clip", |value| boundary(value, None));
        field.margin = fields.take("margin", |value| self.width(value));
        field.form = Some(if raised {
            CellForm::Raised
        } else {
            CellForm::Cut
        });
        field.extent = Some(extent);
        field.targets = Some(targets);
        field.native_options = self.left_over(fields);
        Some(FeatureOperation::CellField(Box::new(field)))
    }

    fn cells<'r>(&self, fields: &mut Fields<'r>) -> Option<CellShape> {
        if let Some(sketch) = fields.get("cell_sketch") {
            let sketch = self.known_sketch(sketch)?;
            fields.skip(&["cell_sketch", "shape", "size", "dot_grid"]);
            let mut length =
                |key: &'r str| fields.take(key, |value| bind::signed_length(self.scope, value));
            let origin = [length("cell_origin_x"), length("cell_origin_y")];
            let mut pitch =
                |key: &'r str| fields.take(key, |value| bind::positive_length(self.scope, value));
            let pitch = [pitch("pitch_x"), pitch("pitch_y")];
            return Some(CellShape::Profile {
                profile: Box::new(make::named(vec![PickTarget::Sketch(make::sketch_id(
                    &sketch.to_string(),
                ))])?),
                origin,
                pitch,
                stagger: fields.take("stagger", |value| self.real(value)),
                angle: fields.take("cell_angle", |value| bind::signed_angle(self.scope, value)),
                alternate_mirrored: fields.flag("flip"),
            });
        }
        let shape = fields.take("shape", Value::as_str).unwrap_or("hexagon");
        let size = fields.take("size", |value| bind::positive_length(self.scope, value));
        let mut lattice = || {
            Some(match fields.take("dot_grid", Value::as_str) {
                None | Some("hexagonal") => CellLattice::Hexagonal,
                Some("square") => CellLattice::Square,
                Some(_) => return None,
            })
        };
        Some(match shape {
            "hexagon" => CellShape::Hexagon { size },
            "square" => CellShape::Square { size },
            "triangle" => CellShape::Triangle { size },
            "circle" => CellShape::Circle {
                size,
                lattice: Some(lattice()?),
            },
            "polygon" => CellShape::Polygon {
                size,
                lattice: Some(lattice()?),
                sides: fields.take("sides", |value| {
                    bind::count_dimension(self.scope, value, self.integers)
                }),
            },
            "voronoi" => CellShape::Voronoi {
                size,
                seed: fields.take("seed", |value| self.real(value)),
                irregularity: fields.take("irregularity", |value| self.part(value)),
                corner_radius: fields.take("corner_radius", |value| self.width(value)),
            },
            _ => return None,
        })
    }

    pub(super) fn living_hinge(&self, record: &Value) -> Option<FeatureOperation> {
        let fields = &mut Fields::of(record);
        fields.skip(SHARED);
        let sketch = fields.take("sketch", |id| self.known_sketch(id))?;
        let region = self.decode_profile(record, sketch)?;
        fields.skip(&["profiles"]);
        let boundary = match fields.get("clip") {
            None => HingeBoundary::RunOut,
            Some(_) => fields.take("clip", |value| {
                Some(match value.as_str()? {
                    "run_out" => HingeBoundary::RunOut,
                    "shorten" => HingeBoundary::Shortened,
                    "whole" => HingeBoundary::Whole,
                    _ => return None,
                })
            })?,
        };
        let targets = self.changed(fields, record);
        let mut hinge = LivingHinge::new(region);
        let positive = |value: &Value| bind::positive_length(self.scope, value);
        hinge.slot_length = fields.take("slot_length", positive);
        hinge.bridge = fields.take("bridge", positive);
        hinge.row_spacing = fields.take("row_spacing", positive);
        hinge.slot_width = fields.take("slot_width", positive);
        hinge.angle = fields.take("angle", |value| bind::signed_angle(self.scope, value));
        hinge.anchor = fields.take("anchor", |value| {
            make::point(sketch::point(Some(value), self.scope)?)
        });
        hinge.boundary = Some(boundary);
        hinge.margin = fields.take("margin", |value| self.width(value));
        hinge.targets = Some(targets);
        hinge.native_options = self.left_over(fields);
        Some(FeatureOperation::LivingHinge(Box::new(hinge)))
    }

    pub(super) fn finger_joint(&self, record: &Value) -> Option<FeatureOperation> {
        let fields = &mut Fields::of(record);
        fields.skip(SHARED);
        let plates = fields.take("bodies", |names| {
            (names.as_array()?.len() == 2)
                .then(|| self.bodies(names))
                .flatten()
        })?;
        let mut joint = PlateJoint::new(PlateJointKind::Finger {
            plates,
            count: fields.count("count").map(Dimension::Literal),
            inverted: fields.flag("inverted"),
            edge_offset: fields.take("edge_offset", |value| {
                bind::signed_length(self.scope, value)
            }),
        });
        joint.clearance = fields.take("clearance", |value| self.width(value));
        joint.native_options = self.left_over(fields);
        Some(FeatureOperation::PlateJoint(Box::new(joint)))
    }

    pub(super) fn tab_slot(&self, record: &Value) -> Option<FeatureOperation> {
        let fields = &mut Fields::of(record);
        fields.skip(SHARED);
        let plates = |key| {
            fields
                .get(key)
                .and_then(Value::as_array)
                .filter(|plates| !plates.is_empty())
                .and_then(|plates| {
                    let names = plates
                        .iter()
                        .map(|plate| plate.get("body").cloned())
                        .collect::<Option<Vec<_>>>()?;
                    self.bodies(&Value::Array(names))
                })
        };
        let (tabbed, slotted) = (plates("tab_plates")?, plates("slot_plates")?);
        let positive = |value: &Value| bind::positive_length(self.scope, value);
        let width = |value: &Value| self.width(value);
        let variation = TabVariation {
            width: fields.take("width_jitter", width),
            seed: fields.take("seed", |value| self.real(value)),
            ..TabVariation::new()
        };
        let style = fields.take("relief", |value| {
            Some(match value.as_str()? {
                "dogbone" => TabReliefStyle::Dogbone,
                "tbone" => TabReliefStyle::TBone,
                _ => return None,
            })
        });
        let relief = style.map(|style| TabRelief {
            diameter: fields.take("bit_diameter", positive),
            tab_roots: fields.take("relief_tab_roots", Value::as_bool),
            ..TabRelief::new(style)
        });
        let mut joint = PlateJoint::new(PlateJointKind::TabSlot(Box::new(TabSlot {
            count: fields.take("count", |value| {
                bind::count_dimension(self.scope, value, self.integers)
            }),
            spacing: fields.take("spacing", positive),
            tab_width: fields.take("tab_width", positive),
            end_distance: fields.take("end_distance", width),
            thickness_clearance: fields.take("thickness_clearance", width),
            protrusion: fields.take("protrusion", width),
            tip_chamfer: fields.take("tip_chamfer", width),
            variation: (variation != TabVariation::new()).then_some(variation),
            relief,
            ..TabSlot::new(tabbed, slotted)
        })));
        joint.clearance = fields.take("clearance", width);
        joint.native_options = self.left_over(fields);
        Some(FeatureOperation::PlateJoint(Box::new(joint)))
    }

    /// The fields that the operation does not state, as native options.
    fn left_over(&self, fields: &Fields<'_>) -> NativeOptions {
        let make::Stated { options, omitted } = fields.rest();
        self.omitted.borrow_mut().extend(omitted);
        options
    }
}
