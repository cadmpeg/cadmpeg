// SPDX-License-Identifier: Apache-2.0
//! The relations and dimensions of the planar sketches of a part, as their
//! records state them.

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{
    SketchConstraintId, SketchEntityId, SketchId, SpatialSketchConstraintId, SpatialSketchEntityId,
    SpatialSketchId,
};
use cadmpeg_ir::design::ops::sketch::{DistanceAxis, Planar, RadialMeasure};
use cadmpeg_ir::design::stated_relation::{Place, SketchLocus, StatedRelation, StoredOperand};
use cadmpeg_ir::scalar::PositiveAngle;

use crate::carchive::reader::{WalkedGroup, WalkedProjection};
use crate::design_read::sketches::ListRecord;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraint {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) definition: SketchConstraintDefinition,
    pub(crate) driving: Option<bool>,
    pub(crate) native_ref: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SketchCoordinateAxis {
    U,
    V,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SketchNativeOperand {
    pub(crate) native_kind: NonBlankString,
    pub(crate) object_index: Option<u32>,
    pub(crate) native_ref: Option<String>,
}

impl<'a> From<&'a SketchNativeOperand> for StoredOperand<'a> {
    fn from(operand: &'a SketchNativeOperand) -> Self {
        Self {
            kind: &operand.native_kind,
            field: None,
            role: None,
            index: operand.object_index,
            record: operand.native_ref.as_deref(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchSameCoordinate {
    first: SketchLocus,
    second: SketchLocus,
    axis: SketchCoordinateAxis,
}

impl SketchSameCoordinate {
    pub(crate) fn try_new(
        first: SketchLocus,
        second: SketchLocus,
        axis: SketchCoordinateAxis,
    ) -> Result<Self, &'static str> {
        if first == second {
            return Err("first and second require distinct loci");
        }
        Ok(Self {
            first,
            second,
            axis,
        })
    }

    pub(crate) fn first(&self) -> &SketchLocus {
        &self.first
    }

    pub(crate) fn second(&self) -> &SketchLocus {
        &self.second
    }

    pub(crate) fn axis(&self) -> SketchCoordinateAxis {
        self.axis
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum SketchConstraintDefinitionInput {
    CoincidentLoci {
        loci: Vec<SketchLocus>,
    },
    SameCoordinate {
        relation: SketchSameCoordinate,
    },
    PointOnObject {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    Midpoint {
        point: SketchLocus,
        entity: SketchEntityId,
    },
    AtIntersection {
        point: SketchLocus,
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Concentric {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Coradial {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Collinear {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Symmetric {
        first: SketchLocus,
        second: SketchLocus,
        axis: SketchEntityId,
    },
    Horizontal {
        entity: SketchEntityId,
    },
    Vertical {
        entity: SketchEntityId,
    },
    Parallel {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Perpendicular {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Tangent {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Equal {
        first: SketchEntityId,
        second: SketchEntityId,
    },
    Fixed {
        entity: SketchEntityId,
    },
    ArcAngle {
        entity: SketchEntityId,
        angle: PositiveAngle,
    },
    EllipseAngle {
        entity: SketchEntityId,
        angle: PositiveAngle,
    },
    Distance {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    DistanceLoci {
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    HorizontalDistance {
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    VerticalDistance {
        first: SketchLocus,
        second: SketchLocus,
        parameter: ParameterId,
    },
    Angle {
        first: SketchEntityId,
        second: SketchEntityId,
        parameter: ParameterId,
    },
    Radius {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    RepeatedRadius {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    Diameter {
        entity: SketchEntityId,
        parameter: ParameterId,
    },
    RepeatedDiameter {
        entities: Vec<SketchEntityId>,
        parameter: ParameterId,
    },
    Native {
        native_kind: NonBlankString,
        native_flags: Option<u64>,
        native_properties: BTreeMap<String, String>,
        entities: Vec<SketchEntityId>,
        parameter: Option<ParameterId>,
        operands: Vec<SketchNativeOperand>,
    },
}

/// The flag of a relation-table row that the sketch does not apply.
pub(crate) const NOT_APPLIED_ROW_FLAG: u64 = 1;

impl SketchConstraintDefinitionInput {
    pub(crate) fn stated(&self) -> (&str, StatedRelation<'_, Planar>) {
        use StatedRelation as Stated;
        fn entities(ids: &[SketchEntityId]) -> Vec<Place<'_, SketchEntityId>> {
            ids.iter().map(|id| (id, None)).collect()
        }
        fn pair<'a>(
            first: &'a SketchEntityId,
            second: &'a SketchEntityId,
        ) -> [Place<'a, SketchEntityId>; 2] {
            [(first, None), (second, None)]
        }
        fn distance(
            between: [Place<'_, SketchEntityId>; 2],
            along: DistanceAxis<Planar>,
        ) -> StatedRelation<'_, Planar> {
            StatedRelation::Distance {
                between,
                along,
                doubled: false,
                signed: false,
            }
        }
        fn radial<'a>(
            of: impl IntoIterator<Item = &'a SketchEntityId>,
            measure: RadialMeasure,
        ) -> StatedRelation<'a, Planar> {
            StatedRelation::Radial {
                of: of.into_iter().collect(),
                measure,
            }
        }
        match self {
            Self::CoincidentLoci { loci } => (
                "coincident_loci",
                Stated::Coincident(loci.iter().map(SketchLocus::place).collect()),
            ),
            Self::SameCoordinate { relation } => {
                let (first, second) = (relation.first().place(), Some(relation.second().place()));
                match relation.axis() {
                    SketchCoordinateAxis::U => ("vertical", Stated::Vertical(first, second)),
                    SketchCoordinateAxis::V => ("horizontal", Stated::Horizontal(first, second)),
                }
            }
            Self::PointOnObject { point, entity } => (
                "point_on_object",
                Stated::Coincident(vec![point.place(), (entity, None)]),
            ),
            Self::Midpoint { point, entity: of } => (
                "midpoint",
                Stated::Midpoint {
                    point: point.place(),
                    of,
                },
            ),
            Self::AtIntersection {
                point,
                first,
                second,
            } => (
                "at_intersection",
                Stated::Coincident(vec![point.place(), (first, None), (second, None)]),
            ),
            Self::Concentric { first, second } => {
                ("concentric", Stated::Concentric(pair(first, second)))
            }
            Self::Coradial { first, second } => ("coradial", Stated::Coradial(pair(first, second))),
            Self::Collinear { first, second } => {
                ("collinear", Stated::Collinear(pair(first, second)))
            }
            Self::Symmetric {
                first,
                second,
                axis,
            } => (
                "symmetric",
                Stated::Symmetric {
                    members: [first.place(), second.place()],
                    about: (axis, None),
                },
            ),
            Self::Horizontal { entity } => ("horizontal", Stated::Horizontal((entity, None), None)),
            Self::Vertical { entity } => ("vertical", Stated::Vertical((entity, None), None)),
            Self::Parallel { first, second } => ("parallel", Stated::Parallel(pair(first, second))),
            Self::Perpendicular { first, second } => {
                ("perpendicular", Stated::Perpendicular(pair(first, second)))
            }
            Self::Tangent { first, second } => ("tangent", Stated::Tangent(pair(first, second))),
            Self::Equal { first, second } => ("equal", Stated::Equal(pair(first, second))),
            Self::Fixed { entity } => ("fixed", Stated::Fixed((entity, None))),
            Self::ArcAngle { entity, .. } => ("arc_angle", Stated::Sweep(entity)),
            Self::EllipseAngle { entity, .. } => ("ellipse_angle", Stated::Sweep(entity)),
            Self::Distance { entities: ids, .. } => (
                "distance",
                match ids.as_slice() {
                    [first, second] => distance(pair(first, second), DistanceAxis::Aligned),
                    ids => Stated::Other(entities(ids)),
                },
            ),
            Self::DistanceLoci { first, second, .. } => (
                "distance_loci",
                distance([first.place(), second.place()], DistanceAxis::Aligned),
            ),
            Self::HorizontalDistance { first, second, .. } => (
                "horizontal_distance",
                distance([first.place(), second.place()], DistanceAxis::Horizontal),
            ),
            Self::VerticalDistance { first, second, .. } => (
                "vertical_distance",
                distance([first.place(), second.place()], DistanceAxis::Vertical),
            ),
            Self::Angle { first, second, .. } => ("angle", Stated::Angle(pair(first, second))),
            Self::Radius { entity, .. } => ("radius", radial([entity], RadialMeasure::Radius)),
            Self::RepeatedRadius { entities: ids, .. } => {
                ("repeated_radius", radial(ids, RadialMeasure::Radius))
            }
            Self::Diameter { entity, .. } => {
                ("diameter", radial([entity], RadialMeasure::Diameter))
            }
            Self::RepeatedDiameter { entities: ids, .. } => {
                ("repeated_diameter", radial(ids, RadialMeasure::Diameter))
            }
            Self::Native {
                native_kind,
                entities: ids,
                ..
            } => (native_kind.as_str(), Stated::Other(entities(ids))),
        }
    }

    pub(crate) fn parameter(&self) -> Option<&ParameterId> {
        match self {
            Self::Distance { parameter, .. }
            | Self::DistanceLoci { parameter, .. }
            | Self::HorizontalDistance { parameter, .. }
            | Self::VerticalDistance { parameter, .. }
            | Self::Angle { parameter, .. }
            | Self::Radius { parameter, .. }
            | Self::RepeatedRadius { parameter, .. }
            | Self::Diameter { parameter, .. }
            | Self::RepeatedDiameter { parameter, .. } => Some(parameter),
            Self::Native { parameter, .. } => parameter.as_ref(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SketchConstraintDefinition(SketchConstraintDefinitionInput);

impl SketchConstraintDefinition {
    pub(crate) fn kind(&self) -> &SketchConstraintDefinitionInput {
        &self.0
    }

    /// Whether the relation is a row of a relation table with row flag `1`,
    /// which the sketch does not apply.
    pub(crate) fn not_applied(&self) -> bool {
        matches!(
            self.0,
            SketchConstraintDefinitionInput::Native {
                native_flags: Some(NOT_APPLIED_ROW_FLAG),
                ..
            }
        )
    }
}

impl TryFrom<SketchConstraintDefinitionInput> for SketchConstraintDefinition {
    type Error = &'static str;

    fn try_from(kind: SketchConstraintDefinitionInput) -> Result<Self, Self::Error> {
        use SketchConstraintDefinitionInput as Kind;
        let valid = match &kind {
            Kind::CoincidentLoci { loci } => loci.len() >= 2,
            Kind::Distance { entities, .. } => !entities.is_empty(),
            Kind::RepeatedRadius { entities, .. } | Kind::RepeatedDiameter { entities, .. } => {
                entities.len() >= 2
                    && entities.iter().collect::<HashSet<_>>().len() == entities.len()
            }
            Kind::Native {
                entities, operands, ..
            } => !entities.is_empty() || !operands.is_empty(),
            _ => true,
        };
        if !valid {
            return Err("a sketch relation must name its operands");
        }
        Ok(Self(kind))
    }
}

/// The array of a sketch's records that a handle selects from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ArrayKind {
    Point,
    Line,
    Arc,
    Ellipse,
    Spline,
    Parabola,
    /// A plane that a relation of a spatial sketch names.
    Plane,
    /// A curved face that a relation of a spatial sketch names.
    Surface,
}

impl ArrayKind {
    pub(crate) const fn is_curve(self) -> bool {
        matches!(
            self,
            Self::Line | Self::Arc | Self::Ellipse | Self::Spline | Self::Parabola
        )
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Point => "point",
            Self::Line => "line",
            Self::Arc => "arc",
            Self::Ellipse => "ellipse",
            Self::Spline => "spline",
            Self::Parabola => "parabola",
            Self::Plane => "plane",
            Self::Surface => "surface",
        }
    }
}

/// The operand of a native relation: a handle that selects the record at `slot` of an array of
/// `kind`.
pub(crate) fn native_operand(
    kind: Option<ArrayKind>,
    slot: u16,
    record: Option<String>,
    resolved: bool,
) -> SketchNativeOperand {
    let kind = kind.map_or("unknown", ArrayKind::name);
    SketchNativeOperand {
        native_kind: if resolved {
            cadmpeg_core::nonblank_literal!("sldprt:relation-operand:{kind}")
        } else {
            cadmpeg_core::nonblank_literal!("sldprt:relation-operand:{kind}:unresolved")
        },
        object_index: Some(u32::from(slot)),
        native_ref: record,
    }
}

/// The name of the property that holds the class tag of the operand at `position`.
pub(crate) fn class_tag_property(position: usize) -> String {
    format!("operand.{position}.class-tag")
}

/// An operand of a relation-table row: a place of the sketch, or what the record of an entity
/// projected from outside the sketch names, where the walk read it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RowPlace {
    Own(SketchLocus),
    Outside(Option<WalkedProjection>),
}

/// A row of flag `0` whose operands are each a place of the sketch or an entity outside it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowRelation {
    pub(crate) code: u32,
    pub(crate) operands: Vec<(ArrayKind, RowPlace)>,
    /// The name of the dimension that sizes the relation.
    pub(crate) size: Option<String>,
}

/// A dimension of `sketch`, with its operands.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowDimension {
    pub(crate) id: SketchConstraintId,
    pub(crate) sketch: SketchId,
    pub(crate) class: String,
    /// The name of its parameter.
    pub(crate) name: String,
    /// The value that the sketch stores with it, in metres or in radians.
    pub(crate) value: Option<f64>,
    pub(crate) measure: Option<u32>,
    /// The operands, or none where a handle names no record that has a place.
    pub(crate) operands: Option<Vec<(ArrayKind, RowPlace)>>,
    /// The number of the side of each operand at which an arc is measured.
    pub(crate) sides: Option<[u16; 2]>,
    /// The direction from which the angle of one line is measured.
    pub(crate) direction: Option<[f64; 3]>,
}

/// The polygons and the patterns of one relation group of `sketch`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RowGroup {
    pub(crate) sketch: SketchId,
    /// The key of the lane whose offsets the members have.
    pub(crate) lane: String,
    /// The center of each entry of the group.
    pub(crate) centers: Vec<Option<RowPlace>>,
    pub(crate) group: WalkedGroup,
}

/// The rows of the relation tables that name entities outside their sketch, and the records that
/// the handles of the sketches select.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct RowRelations {
    pub(crate) rows: HashMap<SketchConstraintId, RowRelation>,
    pub(crate) slots: HashMap<(SketchId, ArrayKind, u16), SketchEntityId>,
    pub(crate) groups: Vec<RowGroup>,
    pub(crate) dimensions: Vec<RowDimension>,
    /// The relation instances whose dimension the sketch does not apply, by id.
    pub(crate) unapplied: HashSet<String>,
    /// The rows that the stream of another configuration repeats, by id.
    pub(crate) repeated_rows: HashSet<String>,
    /// The relation instances of the dimensions that the stream of another configuration repeats,
    /// by id, each with the sketch whose drawn object states the dimension.
    pub(crate) repeated_dimensions: HashMap<String, SketchId>,
    /// The history record of the feature whose object holds each sketch.
    pub(crate) sketch_features: HashMap<SketchId, String>,
    /// The marker records that head an `sgSlot_c` object, which states no relation, by id.
    pub(crate) slot_records: HashSet<String>,
    /// The lanes whose rows are those that the walk of the archive read, by lane id, each with the
    /// rows that belong to no known sketch.
    pub(crate) unowned: HashMap<String, Vec<UnownedRow>>,
    pub(crate) spatial: Vec<SpatialRow>,
    /// The dimensions that belong to no known sketch.
    pub(crate) unowned_dimensions: Vec<RecordDimension>,
}

/// A row that belongs to no known sketch.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnownedRow {
    pub(crate) id: String,
    /// The feature that owns most records of the block of the row.
    pub(crate) feature: Option<String>,
    /// Whether the sketch applies the relation of the row.
    pub(crate) applied: bool,
    /// What the row states, where each handle selects a record.
    pub(crate) stated: Option<RecordRelation>,
}

/// A relation between the records of a sketch object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordRelation {
    pub(crate) code: u32,
    pub(crate) flag: u16,
    pub(crate) operands: Vec<RecordOperand>,
}

/// An applied dimension between the records of a sketch object.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordDimension {
    /// The key of its lane, and the bytes that it covers there.
    pub(crate) lane: String,
    pub(crate) span: std::ops::Range<usize>,
    pub(crate) class: String,
    pub(crate) operands: Vec<RecordOperand>,
}

/// A record that a handle of a relation selects.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RecordOperand {
    pub(crate) kind: ArrayKind,
    /// The class tag of its handle.
    pub(crate) tag: String,
    /// Its place in the array of its kind.
    pub(crate) slot: u16,
    /// The id of its marker record.
    pub(crate) record: Option<String>,
    pub(crate) list_record: ListRecord,
    pub(crate) origin: RecordOrigin,
}

/// Where the entity of a record comes from.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RecordOrigin {
    Sketch,
    /// What the record of an entity from outside the sketch names.
    Outside(Option<WalkedProjection>),
}

/// A relation that a row of the relation table of a spatial sketch states.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SpatialRow {
    /// The id of the row.
    pub(crate) row: String,
    pub(crate) id: SpatialSketchConstraintId,
    pub(crate) sketch: SpatialSketchId,
    pub(crate) relation: RecordRelation,
    /// The entity of each operand, or none for one from outside the sketch.
    pub(crate) entities: Vec<Option<SpatialSketchEntityId>>,
}

impl RowRelations {
    /// Whether `constraint` repeats a row or a dimension that the drawn object of its sketch
    /// states.
    pub(crate) fn repeats(&self, constraint: &SketchConstraint) -> bool {
        if self.repeated_rows.contains(constraint.id.as_str()) {
            return true;
        }
        let native = constraint.native_ref.as_ref();
        native.and_then(|native| self.repeated_dimensions.get(native)) == Some(&constraint.sketch)
    }

    pub(crate) fn extend(&mut self, read: Self) {
        self.rows.extend(read.rows);
        for (slot, entity) in read.slots {
            self.slots.entry(slot).or_insert(entity);
        }
        self.unapplied.extend(read.unapplied);
        self.repeated_rows.extend(read.repeated_rows);
        self.repeated_dimensions.extend(read.repeated_dimensions);
        self.sketch_features.extend(read.sketch_features);
        self.slot_records.extend(read.slot_records);
        for dimension in read.dimensions {
            let known = |known: &RowDimension| known.id == dimension.id;
            if !self.dimensions.iter().any(known) {
                self.dimensions.push(dimension);
            }
        }
        self.unowned.extend(read.unowned);
        self.unowned_dimensions.extend(read.unowned_dimensions);
        for group in read.groups {
            if !self.groups.contains(&group) {
                self.groups.push(group);
            }
        }
    }
}
