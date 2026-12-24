// SPDX-License-Identifier: Apache-2.0
//! The operands of the sheet-metal features (§7.3.3).
//!
//! The kind that a reader states holds the values of the feature. Its
//! selections are unread: the operands beside it hold what they select.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{Construction, ConstructionKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{ParameterId, SheetMetalRuleId};
use cadmpeg_ir::design::ops::dressup::ChamferSize;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, BendSet, BendSpec, ConnectBetween, Flange, FlangeHeight, FlangeWidth,
    HeightDatum, NormalSide, RadiusSide, SheetMetalKind, SheetMetalRule, StampForm, StampOutline,
};
use cadmpeg_ir::design::options::{NativeOptions, Thickness};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Selection};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use super::{degrees_to_radians, switch, Reader, FULL_TURN_EPS};
use crate::design_v11::selections;
use crate::ids::neutral_history_id;
use crate::native::design_object_id;
use crate::native::named_records::NamedRecord;
use crate::native::named_value::StoredValue;
use crate::operation::shape::OptionValue;
use crate::operation::{
    BallRadius, Drawn, EdgeSet, End, Ends, Layout, Operands, PatternOperands, ScalarKind,
};

const HALF_TURN_DEGREES: f64 = 180.0;
const RIGHT_ANGLE_DEGREES: f64 = 90.0;

/// The options of a feature, by field or property name.
type Options = Vec<(String, OptionValue)>;

const fn unread<O: MemberOrder>() -> Selection<O> {
    selections::unread(Anchor::Current)
}

fn unread_construction<K: ConstructionKind>() -> Construction<K> {
    selections::unread_construction(Anchor::Current)
}

fn parameter<T>(id: Option<ParameterId>) -> Option<Dimension<T>> {
    id.map(Dimension::Parameter)
}

/// The bend whose stored radius is that of its inner face.
fn inside(radius: Option<ParameterId>) -> BendSpec {
    BendSpec {
        radius_side: radius.is_some().then_some(RadiusSide::Inside),
        radius: parameter(radius),
        relief: None,
    }
}

fn native(name: &str) -> Result<SheetMetalKind, CodecError> {
    NonBlankString::new(format!("catia:{name}"))
        .map(SheetMetalKind::Native)
        .ok_or_else(|| CodecError::malformed("CATIA sheet-metal class name is blank"))
}

/// The unread kind of a flange, whose fields a reader fills.
fn flange(bend: BendSpec) -> Flange {
    Flange {
        edges: unread(),
        height: None,
        angle: None,
        width: None,
        bend,
        rule: None,
        height_datum: None,
        position: None,
        corner: None,
        outline: None,
    }
}

/// Whether the length that `flange` measures from its datum is its height.
const fn is_distance(flange: &Flange) -> bool {
    matches!(flange.height, Some(FlangeHeight::Distance(_)))
}

const fn is_parameter<T>(dimension: Option<&Dimension<T>>) -> bool {
    matches!(dimension, Some(Dimension::Parameter(_)))
}

impl<'a> Reader<'_, 'a> {
    /// The operands of a sheet-metal feature of `class`. A class with no
    /// reading keeps each record that its fields select as an option.
    pub(super) fn sheet_metal(
        &mut self,
        record: &NamedRecord<'a>,
        class: &str,
    ) -> Result<Operands, CodecError> {
        let mut operands = match class {
            "ShePart" => self.sheet_rule(record)?,
            "CATSmd_Wall" => return self.sheet_wall(record),
            "CATSmd_NewWallOnEdge" => self.wall_on_edge(record)?,
            "PredefinedFlange" => self.predefined_flange(record)?,
            "CATSmd_Extrusion" => self.contour_flange(record)?,
            "CATSmd_Bend" => self.joining_bend(record)?,
            "CATSm_FlatBend" => self.flat_bend(record)?,
            "CATSm_Unfold" | "CATSm_Fold" => self.folds(record, class == "CATSm_Unfold")?,
            "CATSmd_Stamp" => self.stamp(record)?,
            _ => Operands::default(),
        };
        if operands.sheet.is_some() {
            self.open.sheet_readings.push(record.object.id.clone());
        } else {
            operands.sheet = Some(Box::new(native(class)?));
            self.field_options(record, &mut operands.options)?;
        }
        Ok(operands)
    }

    /// The integer of the record that field `name` selects.
    fn number(&self, record: &NamedRecord<'a>, name: &str) -> Option<i32> {
        self.select(record, name)?.value()?.integer()
    }

    /// The length that field `name` selects, where it is not zero.
    fn shift(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<ParameterId>, CodecError> {
        Ok(self
            .value(record, name, ScalarKind::Length)?
            .filter(|value| value.stored != 0.0)
            .map(|value| value.id))
    }

    fn drawn_by(&self, record: &NamedRecord<'a>, name: &str) -> Result<Option<Drawn>, CodecError> {
        match self.select(record, name) {
            Some(selected) => self.drawn(selected),
            None => Ok(None),
        }
    }

    /// The turn of a bend between two walls at the angle that field `name`
    /// selects. A right angle is its own supplement.
    fn turn_between(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Dimension<Angle>>, CodecError> {
        let Some(between) = self.value(record, name, ScalarKind::Angle)? else {
            return Ok(None);
        };
        if (between.stored - RIGHT_ANGLE_DEGREES).abs() < FULL_TURN_EPS {
            return Ok(Some(Dimension::Parameter(between.id)));
        }
        let turn = degrees_to_radians(HALF_TURN_DEGREES - between.stored);
        Ok(Angle::new(turn).map(Dimension::Literal))
    }

    /// The values of the fields and the properties `names` of `record`.
    pub(super) fn kept(
        &self,
        record: &NamedRecord<'a>,
        names: &[&str],
    ) -> Result<Options, CodecError> {
        let mut options = Vec::new();
        for &name in names {
            let selected = self.records(record, name);
            let values = selected
                .iter()
                .map(|selected| super::value(selected))
                .collect::<Result<Option<Vec<_>>, _>>()?
                .filter(|values| !values.is_empty());
            let stored = match values {
                Some(values) => Some(OptionValue::Values(
                    values
                        .into_iter()
                        .map(|value| (value.id, value.kind))
                        .collect(),
                )),
                None => selected
                    .iter()
                    .map(|selected| selected.value()?.integer())
                    .collect::<Option<Vec<_>>>()
                    .filter(|integers| !integers.is_empty())
                    .map(OptionValue::Integers),
            };
            let stored = match stored {
                Some(stored) => Some(stored),
                None => self.option(record, name)?,
            };
            options.extend(stored.map(|stored| (name.to_owned(), stored)));
        }
        Ok(options)
    }

    /// The relief at each end of the bends that the records of field `name`
    /// describe.
    fn ends_of_bend(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        options: &mut Options,
    ) -> Result<(), CodecError> {
        const RELIEF: &[&str] = &[
            "BendExtremity_Type",
            "BendExtremity_RadialLength",
            "BendExtremity_AxialLength",
        ];
        for (at, extremity) in self.records(record, name).into_iter().enumerate() {
            for (field, value) in self.kept(extremity, RELIEF)? {
                options.push((format!("{field}_{}", at + 1), value));
            }
        }
        Ok(())
    }

    /// A cut of a sheet by a profile.
    pub(super) fn cut_out(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const OTHERS: &[&str] = &[
            "CATSmCutOutOrientation",
            "CATSmCutOutSide",
            "CATSmCutOutType",
            "CATSmCutOutSkinType",
            "CATSmCutOutSupport",
            "CATSmCutOutThickProfile",
            "CATSmCutOutThickness1",
            "CATSmCutOutThickness2",
        ];
        let end = self.end(record, "CATSmCutOutEndLimit")?;
        let start = self.end(record, "CATSmCutOutStartLimit")?;
        let ends = self
            .both(record, start, end, || End::Limit(Limit::Unread))
            .map(|(start, end)| Ends { start, end });
        self.open.sheet_readings.push(record.object.id.clone());
        Ok(Operands {
            profile: self.drawn_by(record, "CATSmCutOutProfile")?,
            direction: self.heading(record, "CATSmCutOutDirection")?,
            ends,
            options: self.kept(record, OTHERS)?,
            ..Operands::default()
        })
    }

    /// Rounded corners of a sheet, which are a fillet of the edges across it.
    pub(super) fn sheet_corner(
        &mut self,
        record: &NamedRecord<'a>,
    ) -> Result<Operands, CodecError> {
        let size = self.positive(record, "CornerRadius")?;
        if size.is_none() {
            self.open.blend_sizes.push(record.object.id.clone());
        }
        Ok(Operands {
            fillets: vec![EdgeSet {
                edges: self.targets(record, "CornerChamferEdges")?,
                size: size.map(BallRadius::Constant),
            }],
            ..Operands::default()
        })
    }

    /// `ChamferType` one is a length and an angle.
    pub(super) fn sheet_chamfer(
        &mut self,
        record: &NamedRecord<'a>,
    ) -> Result<Operands, CodecError> {
        let mut names = vec!["ChamferType", "ChamferLength2", "ChamferReverse"];
        let size = if self.number(record, "ChamferType") == Some(1) {
            Some(ChamferSize::DistanceAngle {
                distance: parameter(self.positive(record, "ChamferLength1")?),
                angle: self.interior(record, "ChamferAngle")?,
            })
        } else {
            self.open.blend_sizes.push(record.object.id.clone());
            names.extend(["ChamferLength1", "ChamferAngle"]);
            None
        };
        self.open.sheet_readings.push(record.object.id.clone());
        Ok(Operands {
            chamfers: vec![EdgeSet {
                edges: self.targets(record, "CornerChamferEdges")?,
                size,
            }],
            options: self.kept(record, &names)?,
            ..Operands::default()
        })
    }

    /// A round hole through a sheet at the points of a sketch.
    pub(super) fn sheet_hole(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const POINT: &str = "CATSmHolePoint";
        let hole_positions = match self.select(record, POINT) {
            Some(point) => self.sketch(point)?.map(|sketch| sketch.id.clone()),
            None => None,
        };
        let mut names = vec!["CATSmHoleType", "CATSmHoleSupport"];
        if hole_positions.is_none() {
            names.push(POINT);
        }
        self.open.sheet_readings.push(record.object.id.clone());
        Ok(Operands {
            hole_positions,
            hole_diameter: self.positive(record, "Diameter")?,
            options: self.kept(record, &names)?,
            ..Operands::default()
        })
    }

    pub(super) fn sheet_mirror(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let Some(plane) = self.only(record, "MirroringPlane")? else {
            return Ok(Operands::default());
        };
        Ok(Operands {
            pattern: Some(Box::new(PatternOperands {
                seeds: self.targets(record, "ObjectToMirror")?,
                layout: Layout::Mirror { plane },
            })),
            ..Operands::default()
        })
    }

    /// The defaults that the features of a sheet-metal part share.
    fn sheet_rule(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const FACTOR: &str = "KFactor";
        const OTHERS: &[&str] = &[
            "BendExtremityType",
            "ReliefRadialLength",
            "ReliefAxialLength",
            "CornerReliefType",
            "CornerReliefRadius",
            "CornerRelievesMode",
            "MinimumBendRadius",
        ];
        let id = SheetMetalRuleId::from(neutral_history_id(
            &design_object_id(self.graph_offset, record.entity.entity_id),
            &cadmpeg_ir::identity_component!("sheet-metal-rule"),
        )?);
        let factor = self
            .value(record, FACTOR, ScalarKind::Real)?
            .filter(|factor| factor.stored > 0.0)
            .map(|factor| factor.id);
        let mut options = self.kept(record, OTHERS)?;
        if factor.is_none() {
            options.extend(self.kept(record, &[FACTOR])?);
        }
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::ApplyRule {
                rule: id.clone(),
                bodies: None,
            })),
            rule: Some(Box::new(SheetMetalRule {
                id,
                scope: self.scope.clone(),
                name: None,
                thickness: parameter(self.positive(record, "Thickness")?),
                bend: inside(self.unsigned(record, "BendRadius", ScalarKind::Length)?),
                allowance: parameter(factor).map(BendAllowance::KFactor),
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: native_record_id(record.object.id.clone()),
            })),
            options,
            ..Operands::default()
        })
    }

    /// `Wall_MaterialDir` one puts the thickness along the normal of the
    /// profile. `Wall_Position` one centers it.
    fn sheet_wall(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const OFFSET: &str = "Wall_OffsetValue";
        let centered = record.properties().integer("Wall_Position") == Some(1);
        let side = if centered {
            Some(NormalSide::Symmetric)
        } else {
            switch(record, "Wall_MaterialDir").map(|along| {
                if along {
                    NormalSide::Along
                } else {
                    NormalSide::Against
                }
            })
        };
        let mut options = self.kept(record, &["Wall_ListTangentTo"])?;
        let moved = self.shift(record, OFFSET)?.is_some();
        if moved {
            options.extend(self.kept(record, &[OFFSET])?);
        }
        if centered || moved {
            self.open.sheet_readings.push(record.object.id.clone());
        }
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::Wall {
                profile: unread(),
                thickness: parameter(self.positive(record, "Wall_Thickness")?),
                side,
                rule: None,
            })),
            profile: self.drawn_by(record, "Wall_Profile")?,
            options,
            ..Operands::default()
        })
    }

    /// `NewWallOnEdge_Type` zero is a flat wall on a bend, with a height or with
    /// a sketched outline.
    fn wall_on_edge(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const EDGES: &str = "NewWallOnEdge_EdgeList";
        const OUTLINE: &str = "NewWallOnEdge_WallProfile";
        const LENGTH: &str = "NewWallOnEdge_Length";
        const ANGLE: &str = "NewWallOnEdge_Angle";
        const RADIUS: &str = "NewWallOnEdge_BendRadiusValue";
        const MEASURE: &str = "NewWallOnEdge_LengthCotation";
        const LIMIT: &str = "NewWallOnEdge_HeightLimit";
        const LIMIT_TYPE: &str = "NewWallOnEdge_HeightLimitType";
        const LIMIT_OFFSET: &str = "NewWallOnEdge_HeightLimitOffset";
        const KIND: &str = "NewWallOnEdge_Type";
        const OFFSETS: [&str; 2] = ["NewWallOnEdge_WidthOffset1", "NewWallOnEdge_WidthOffset2"];
        const WIDTH_LIMITS: [&str; 2] = ["NewWallOnEdge_WidthLimit1", "NewWallOnEdge_WidthLimit2"];
        const OTHERS: &[&str] = &[
            "NewWallOnEdge_MaterialDir",
            "NewWallOnEdge_Position",
            "NewWallOnEdge_WithBend",
            "NewWallOnEdge_ClearanceType",
            "NewWallOnEdge_Clearance",
            "NewWallOnEdge_PlaneSupport",
            "SHM_KFacteur",
        ];
        let mut options = self.kept(record, OTHERS)?;
        self.ends_of_bend(record, "NewWallOnEdge_BendExtremities", &mut options)?;
        if self.number(record, KIND) != Some(0) {
            let names = [
                KIND,
                EDGES,
                OUTLINE,
                LENGTH,
                ANGLE,
                RADIUS,
                MEASURE,
                LIMIT,
                LIMIT_TYPE,
                LIMIT_OFFSET,
                OFFSETS[0],
                OFFSETS[1],
                WIDTH_LIMITS[0],
                WIDTH_LIMITS[1],
            ];
            options.extend(self.kept(record, &names)?);
            return Ok(Operands {
                sheet: Some(Box::new(native(record.class())?)),
                options,
                ..Operands::default()
            });
        }
        let edges = self.targets(record, EDGES)?;
        let outline = self.drawn_by(record, OUTLINE)?;
        let datum = (self.number(record, MEASURE) == Some(0)).then_some(HeightDatum::OuterSharp);
        let outlined = outline.is_some() && edges.len() == 1 && datum.is_some();
        let bend = inside(self.unsigned(record, RADIUS, ScalarKind::Length)?);
        let mut flange = flange(bend);
        let mut limit = None;
        let mut names = Vec::new();
        if outlined {
            flange.outline = Some(unread());
            flange.height_datum = datum;
            names.extend([LIMIT, LIMIT_TYPE, LIMIT_OFFSET]);
        } else {
            names.push(OUTLINE);
            if record.properties().integer(LIMIT_TYPE) == Some(1) {
                limit = self.only(record, LIMIT)?;
            }
            flange.height = if limit.is_some() {
                Some(FlangeHeight::UpTo {
                    target: unread(),
                    offset: parameter(self.shift(record, LIMIT_OFFSET)?),
                })
            } else {
                names.extend([LIMIT, LIMIT_TYPE, LIMIT_OFFSET]);
                parameter(self.positive(record, LENGTH)?).map(FlangeHeight::Distance)
            };
            flange.height_datum = datum.filter(|_| is_distance(&flange));
            flange.angle = self.turn_between(record, ANGLE)?;
            let mut whole = !WIDTH_LIMITS
                .iter()
                .any(|name| record.fields().contains(name));
            for name in OFFSETS {
                whole &= self.shift(record, name)?.is_none();
            }
            flange.width = whole.then_some(FlangeWidth::Full);
        }
        if flange.height_datum.is_none() {
            names.push(MEASURE);
        }
        if !is_distance(&flange) {
            names.push(LENGTH);
        }
        if !is_parameter(flange.angle.as_ref()) {
            names.push(ANGLE);
        }
        if flange.width.is_none() {
            names.extend(OFFSETS.iter().chain(&WIDTH_LIMITS));
        }
        options.extend(self.kept(record, &names)?);
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::Flange(flange))),
            faces: edges,
            profile: outline.filter(|_| outlined),
            tool: limit,
            options,
            ..Operands::default()
        })
    }

    /// `Flange_Type` two is a flat flange. The other numbers are hems and
    /// flanges on a sketch.
    fn predefined_flange(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const EDGES: &str = "Flange_Guide";
        const KIND: &str = "Flange_Type";
        const LENGTH: &str = "PredefinedFlange_Length";
        const ANGLE: &str = "PredefinedFlange_Angle";
        const ANGLE_KIND: &str = "PredefinedFlange_AngleType";
        const RADIUS: &str = "PredefinedFlange_Radius";
        const MEASURE: &str = "PredefinedFlange_LengthType";
        const LIMITS: [&str; 2] = ["Flange_Limit1", "Flange_Limit2"];
        const OTHERS: &[&str] = &[
            "Flange_Profile",
            "Flange_TopBottomInformation",
            "PredefinedFlange_Orientation",
            "SHM_KFacteur",
        ];
        let properties = record.properties();
        let mut options = self.kept(record, OTHERS)?;
        if !matches!(properties.integer(KIND), None | Some(2)) {
            let names = [
                KIND, EDGES, LENGTH, ANGLE, ANGLE_KIND, RADIUS, MEASURE, LIMITS[0], LIMITS[1],
            ];
            options.extend(self.kept(record, &names)?);
            return Ok(Operands {
                sheet: Some(Box::new(native(record.class())?)),
                options,
                ..Operands::default()
            });
        }
        let bend = inside(self.unsigned(record, RADIUS, ScalarKind::Length)?);
        let mut flange = flange(bend);
        flange.height = parameter(self.positive(record, LENGTH)?).map(FlangeHeight::Distance);
        flange.height_datum = match properties.integer(MEASURE) {
            Some(1) => Some(HeightDatum::InnerSharp),
            Some(2) => Some(HeightDatum::OuterSharp),
            Some(3) => Some(HeightDatum::TangentToBend),
            _ => None,
        }
        .filter(|_| is_distance(&flange));
        flange.angle = if properties.integer(ANGLE_KIND) == Some(1) {
            parameter(self.angle(record, ANGLE)?)
        } else {
            self.turn_between(record, ANGLE)?
        };
        let limited = LIMITS.iter().any(|name| record.fields().contains(name));
        flange.width = (!limited).then_some(FlangeWidth::Full);
        let mut names = LIMITS.to_vec();
        if flange.height_datum.is_none() {
            names.push(MEASURE);
        }
        if !is_distance(&flange) {
            names.push(LENGTH);
        }
        if !is_parameter(flange.angle.as_ref()) {
            names.push(ANGLE);
        }
        if !matches!(properties.integer(ANGLE_KIND), None | Some(0 | 1))
            || !is_parameter(flange.angle.as_ref())
        {
            names.push(ANGLE_KIND);
        }
        options.extend(self.kept(record, &names)?);
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::Flange(flange))),
            faces: self.targets(record, EDGES)?,
            options,
            ..Operands::default()
        })
    }

    /// An open profile with a thickness. The start length is measured against
    /// the normal of the profile, and `Extrude_InvertExtrusionDirection` minus
    /// one turns both lengths.
    fn contour_flange(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const OTHERS: &[&str] = &[
            "Extrude_ExtrudeType",
            "Extrude_AutomaticBend",
            "Extrude_FixedPoint",
            "SHM_KFacteur",
        ];
        const START: [&str; 3] = [
            "Extrude_StartLength",
            "Extrude_StartLimit",
            "Extrude_StartLimitType",
        ];
        const END: [&str; 3] = [
            "Extrude_EndLength",
            "Extrude_EndLimit",
            "Extrude_EndLimitType",
        ];
        let mut ends = Ends {
            start: self.extrusion_end(record, START)?,
            end: self.extrusion_end(record, END)?,
        };
        if record
            .properties()
            .integer("Extrude_InvertExtrusionDirection")
            == Some(-1)
        {
            std::mem::swap(&mut ends.start, &mut ends.end);
        }
        let mut options = self.kept(record, OTHERS)?;
        self.ends_of_bend(record, "Extrude_BendExtremities", &mut options)?;
        let thickness = self.positive(record, "Extrude_Thickness")?;
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::ContourFlange {
                profile: unread(),
                edges: None,
                width: None,
                extent: Some(Span::Between {
                    start: Box::new(Limit::Unread),
                    end: Box::new(Limit::Unread),
                }),
                thickness: thickness.map(|thickness| Thickness::OneSide {
                    value: Some(Dimension::Parameter(thickness)),
                    side: None,
                }),
                bend: inside(self.unsigned(record, "Extrude_Radius", ScalarKind::Length)?),
                vertex_bends: Vec::new(),
                rule: None,
            })),
            profile: self.drawn_by(record, "Extrude_Profile")?,
            ends: Some(ends),
            options,
            ..Operands::default()
        })
    }

    /// The end at a stored length, or at the element that the limit field
    /// selects where the kind of the limit is one.
    fn extrusion_end(
        &self,
        record: &NamedRecord<'a>,
        [length, limit, kind]: [&str; 3],
    ) -> Result<End, CodecError> {
        if record.properties().integer(kind) == Some(1) {
            return Ok(self
                .only(record, limit)?
                .map_or(End::Limit(Limit::Unread), |target| End::Element {
                    target,
                    offset: None,
                }));
        }
        let length = self.value(record, length, ScalarKind::Length)?;
        Ok(End::Limit(match length {
            Some(length) if length.stored > 0.0 => Limit::Amount(Dimension::Parameter(length.id)),
            Some(length) if length.stored == 0.0 => Limit::AtOrigin,
            _ => Limit::Unread,
        }))
    }

    /// A bend that joins two walls.
    fn joining_bend(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let Some(walls) = self.pair(record, ["Bend_FirstSupport", "Bend_SecondSupport"])? else {
            return Ok(Operands::default());
        };
        let radius = match self.select(record, "Bend_Surface") {
            Some(surface) => {
                self.unsigned(surface, "CylindricalBendSurf_Radius", ScalarKind::Length)?
            }
            None => None,
        };
        let mut options = self.kept(
            record,
            &[
                "Bend_FirstOrientation",
                "Bend_SecondOrientation",
                "Bend_KFactor",
            ],
        )?;
        self.ends_of_bend(record, "Bend_Extremities", &mut options)?;
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::Connect {
                between: ConnectBetween::Apart([unread(), unread()]),
                radius: parameter(radius),
                extension: None,
                double: None,
            })),
            faces: walls.into(),
            options,
            ..Operands::default()
        })
    }

    /// A bend about lines of a sketch. The lists hold one value for each line,
    /// and one operation has one value.
    fn flat_bend(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const ANGLES: &str = "FlatBend_AngleList";
        const RADII: &str = "FlatBend_RadiusList";
        let angle = self.turn_between(record, ANGLES)?;
        let bend = inside(self.unsigned(record, RADII, ScalarKind::Length)?);
        let mut names = vec![
            "FlatBend_OrientationList",
            "FlatBend_AxisTypeList",
            "FlatBend_KFactorList",
            "FlatBend_FixedPoint",
        ];
        if !is_parameter(angle.as_ref()) {
            names.push(ANGLES);
        }
        if bend.radius.is_none() {
            names.push(RADII);
        }
        Ok(Operands {
            sheet: Some(Box::new(SheetMetalKind::Bend {
                line: unread(),
                angle,
                radius: bend.radius,
                radius_side: bend.radius_side,
                flat_length: None,
                zone: None,
                line_face: None,
                fixed_side: None,
            })),
            faces: self.targets(record, "FlatBend_LinesFeaturized")?,
            options: self.kept(record, &names)?,
            ..Operands::default()
        })
    }

    fn folds(&self, record: &NamedRecord<'a>, unfold: bool) -> Result<Operands, CodecError> {
        const FIXED: &str = "FoldUnfold_ReferenceFaces";
        let faces = self.targets(record, "FoldUnfold_FoldUnfoldFaces")?;
        let bends = (!faces.is_empty()).then(|| BendSet::Selected(unread()));
        let mut options = self.kept(record, &["FoldUnfold_Angles", "FoldUnfold_AnglesTypes"])?;
        let fixed = if unfold {
            self.only(record, FIXED)?
        } else {
            None
        };
        if fixed.is_none() {
            options.extend(self.kept(record, &[FIXED])?);
        }
        Ok(Operands {
            sheet: Some(Box::new(if unfold {
                SheetMetalKind::Unfold {
                    fixed: fixed.is_some().then(unread),
                    bends,
                }
            } else {
                SheetMetalKind::Refold { bends }
            })),
            faces,
            tool: fixed,
            options,
            ..Operands::default()
        })
    }

    /// The form that the punch of a stamp makes on its sketch.
    fn stamp(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        const FILLET: &str = "Stamp_FilletRadius";
        const SKETCH: &str = "Punch_Sketch";
        let Some(punch) = self.select(record, "Stamp_Punch") else {
            return Ok(Operands::default());
        };
        let length = |name: &str| -> Result<Option<Dimension<PositiveLength>>, CodecError> {
            Ok(parameter(self.positive(punch, name)?))
        };
        let angle = |name: &str| -> Result<Option<Dimension<Angle>>, CodecError> {
            Ok(parameter(self.angle(punch, name)?))
        };
        let circle = || -> Result<StampOutline, CodecError> {
            Ok(StampOutline::Circle {
                center: unread_construction(),
                diameter: length("ExtrudedHolePunch_Diameter")?,
            })
        };
        let form = |form| SheetMetalKind::Stamp {
            entry: None,
            form,
            rule: None,
        };
        let fillet = parameter(self.positive(record, FILLET)?);
        let mut sketch = self.drawn_by(punch, SKETCH)?;
        let mut tool = None;
        let mut names = vec!["Punch_Orientation"];
        let mut own = &[FILLET][..];
        let (mut options, coned) = self.punch_options(punch);
        let kind = match punch.class() {
            "CATSm_ExtrudedHolePunch" if !coned => {
                own = &[];
                names.extend([
                    "ExtrudedHolePunch_Angle",
                    "ExtrudedHolePunch_FlatDiameter",
                    "ExtrudedHolePunch_FilletRadius",
                ]);
                SheetMetalKind::ExtrudedHole {
                    bore: circle()?,
                    entry: None,
                    height: length("ExtrudedHolePunch_Height")?,
                    root_fillet: fillet,
                    rule: None,
                }
            }
            "CATSm_FlangedCutoutPunch" => {
                own = &[];
                names.extend(["FlangedCutoutPunch_Angle", "FlangedCutoutPunch_HeightType"]);
                SheetMetalKind::ExtrudedHole {
                    bore: StampOutline::Profile(unread()),
                    entry: None,
                    height: length("FlangedCutoutPunch_Height")?,
                    root_fillet: fillet,
                    rule: None,
                }
            }
            "CATSm_PointPunch" => form(StampForm::Raised {
                outline: circle()?,
                height: length("ExtrudedHolePunch_Height")?,
                wall_angle: angle("ExtrudedHolePunch_Angle")?,
                rim_radius: length("ExtrudedHolePunch_FilletRadius")?,
                floor_radius: length("PointPunch_Radius")?,
            }),
            "CATSm_NewSurfacePunch" => {
                own = &[];
                names.extend([
                    "NewSurfacePunch_ProfilePositionType",
                    "NewSurfacePunch_RadiusType",
                    "NewSurfacePunch_IsHalfPierce",
                ]);
                form(StampForm::Raised {
                    outline: StampOutline::Profile(unread()),
                    height: length("NewSurfacePunch_Height")?,
                    wall_angle: angle("NewSurfacePunch_Angle")?,
                    rim_radius: fillet,
                    floor_radius: length("NewSurfacePunch_Radius")?,
                })
            }
            "CATSm_BeadPunch" => form(StampForm::Bead {
                path: unread(),
                height: length("BeadPunch_Height")?,
                section_radius: length("BeadPunch_CrossSectionRadius")?,
                end_radius: length("BeadPunch_EndRadius")?,
            }),
            "CATSm_LouverPunch" => {
                tool = self.only(punch, "LouverPunch_OpenedEdgeList")?;
                form(StampForm::Louver {
                    profile: unread(),
                    open_edge: unread(),
                    depth: length("LouverPunch_Param3")?,
                    flap_angle: angle("LouverPunch_Param1")?,
                    wall_angle: angle("LouverPunch_Param2")?,
                    rim_radius: length("LouverPunch_Radius")?,
                })
            }
            "CATSm_BridgePunch" => {
                sketch = None;
                names.extend([
                    SKETCH,
                    "BridgePunch_PositioningAngle",
                    "BridgePunch_ReliefType",
                ]);
                form(StampForm::Bridge {
                    placement: None,
                    height: length("BridgePunch_Height")?,
                    wall_angle: angle("BridgePunch_Angle")?,
                    length: length("BridgePunch_Length")?,
                    width: length("BridgePunch_Width")?,
                    rim_radius: length("BridgePunch_Radius")?,
                    floor_radius: None,
                    relief_length: [
                        length("BridgePunch_ReliefLength1")?,
                        length("BridgePunch_ReliefLength2")?,
                    ],
                })
            }
            "CATSm_StiffeningRibPunch" => {
                own = &[];
                tool = self.only(punch, "Punch_Support")?;
                form(StampForm::StiffeningRib {
                    bend: unread(),
                    at: unread_construction(),
                    length: length("StiffeningRibPunch_Length")?,
                    bottom_radius: length("StiffeningRibPunch_Radius")?,
                    wall_angle: angle("StiffeningRibPunch_Angle")?,
                    rim_radius: fillet,
                })
            }
            class => {
                sketch = None;
                names.extend(punch.fields().names().filter(|name| {
                    name.contains("Punch_") && !matches!(*name, "Punch_OptionsList")
                }));
                native(class)?
            }
        };
        options.extend(self.kept(punch, &names)?);
        options.extend(self.kept(record, own)?);
        Ok(Operands {
            sheet: Some(Box::new(kind)),
            profile: sketch,
            tool,
            options,
            ..Operands::default()
        })
    }

    /// The numbers of the records of `Punch_OptionsList`, by their names, and
    /// whether one of them states a conical wall.
    fn punch_options(&self, punch: &NamedRecord<'a>) -> (Options, bool) {
        let mut options = Vec::new();
        let mut coned = false;
        for option in self.records(punch, "Punch_OptionsList") {
            let (Some(name), Some(value)) = (option.second_name(), option.value()) else {
                continue;
            };
            let number = match value.value {
                StoredValue::Integer(number) => number,
                StoredValue::Boolean(on) => {
                    coned |= on && name == "ConeOption";
                    i32::from(on)
                }
                _ => continue,
            };
            options.push((name, OptionValue::Integers(vec![number])));
        }
        (options, coned)
    }
}

#[cfg(test)]
mod tests;
