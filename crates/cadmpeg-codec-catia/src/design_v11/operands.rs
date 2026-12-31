// SPDX-License-Identifier: Apache-2.0
//! Operands of compact features (§7.3.3): the records that a feature's named
//! fields select, and the values that those records store.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::text::{NamedCount, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::dressup::{
    ChamferSize, Cone, DepthTo, HoleBottom, HoleHead, StandardSize, ThreadLength, ThreadSpec,
};
use cadmpeg_ir::design::ops::shared::{Limit, PatternRun, Spacing, Span};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::{Hand, Thickness};
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, InteriorAngle, Length, PositiveReal, SlopeAngle};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::dimensions::{scalar_kind, Found};
use super::names::Names;
use super::placements::{principal_plane, Placements};
use crate::classes;
use crate::ids::neutral_parameter_id;
use crate::loss::CatiaLossCode;
use crate::math::degrees_to_radians;
use crate::native::display::stated_text;
use crate::native::member_feature_id;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::named_value::StoredValue;
use crate::operation::shape::{Heading, OptionValue};
use crate::operation::{
    forward, BallRadius, DatumKind, DirectedRun, Drawn, EdgeSet, End, Ends, HoleDirection, Layout,
    Operands, Operation, OwnedScalar, PatternOperands, RadiusAt, Recess, RoundFaces, ScalarKind,
    Selected, SketchPick, Slope, Target,
};
use crate::sketch_record::{ProfileMarks, SketchRecord};

mod shapes;
mod sheet_metal;

/// The values that a stored field takes: their kind, and the range that the
/// neutral dimension admits. Angles are stored in degrees.
#[derive(Clone, Copy)]
enum Domain {
    Length,
    PositiveLength,
    UnsignedLength,
    NonZeroLength,
    Angle,
    InteriorAngle,
    SlopeAngle,
    PositiveReal,
    NonZeroReal,
    Count,
}

impl Domain {
    const fn kind(self) -> ScalarKind {
        match self {
            Self::Length | Self::PositiveLength | Self::UnsignedLength | Self::NonZeroLength => {
                ScalarKind::Length
            }
            Self::Angle | Self::InteriorAngle | Self::SlopeAngle => ScalarKind::Angle,
            Self::PositiveReal | Self::NonZeroReal => ScalarKind::Real,
            Self::Count => ScalarKind::Integer,
        }
    }

    fn holds(self, stored: f64) -> bool {
        match self {
            Self::Length | Self::Angle => true,
            Self::PositiveLength | Self::PositiveReal => PositiveReal::new(stored).is_some(),
            Self::UnsignedLength => stored >= 0.0,
            Self::NonZeroLength | Self::NonZeroReal => stored != 0.0,
            Self::InteriorAngle => InteriorAngle::new(degrees_to_radians(stored)).is_some(),
            Self::SlopeAngle => SlopeAngle::new(degrees_to_radians(stored)).is_some(),
            Self::Count => stored >= 1.0,
        }
    }
}

const SKETCH_CURVE: &str = "FeatureWIREREDGE";

/// How near a half turn a stored tip angle is to state a flat hole bottom.
const FLAT_TIP_TOLERANCE_RAD: f64 = 1.0e-9;

const CONSTANT_RIBBON: &str = "CstEdgeRibbon";
const VARIABLE_RIBBON: &str = "VarEdgeRibbon";

const OPERAND_CLASSES: [&str; 48] = [
    "Axis1",
    "CATSm_BeadPunch",
    "CATSm_BridgePunch",
    "CATSm_CurvePunch",
    "CATSm_DowelPunch",
    "CATSm_ExtrudedHolePunch",
    "CATSm_FlangedCutoutPunch",
    "CATSm_LouverPunch",
    "CATSm_NewSurfacePunch",
    "CATSm_PointPunch",
    "CATSm_StiffeningRibPunch",
    "CATSm_UserPunch",
    "CATSmd_BendExtremity",
    "CATSmd_ConicalBendSurf",
    "CATSmd_CylindricalBendSurf",
    "ChamferRibbon",
    CONSTANT_RIBBON,
    "FilletRadius",
    "GSMBlendLimit",
    "GSMCircle2PointsRad",
    "GSMCircle3Points",
    "GSMCircleBitangentRad",
    "GSMCircleCtrPt",
    "GSMCircleCtrRad",
    "GSMCurvePt",
    "GSMCurvePtCstCrv",
    "GSMDirection",
    "GSMFillBoundary",
    "GSMFilletBiTangent",
    "GSMLoftSection",
    "GSMMultiExtractConstraint",
    "GSMPositionTransfo",
    "GSMSweepCircle",
    "GSMSweepSegment",
    "GSMSweepUnspec",
    "GSMSweepUnspecPosInputs",
    "GSMTrimElement",
    "HoleCounterBoredType",
    "HoleCounterDrilledType",
    "HoleCounterSunkType",
    "HoleLimit",
    "HoleTaperedType",
    "Limit",
    "PatternSpacing",
    "PullDir",
    "RelationSymetric",
    "SimpleLimit",
    VARIABLE_RIBBON,
];

const HORIZONTAL_AXIS: &str = "2DAxis_HDirection";
const VERTICAL_AXIS: &str = "2DAxis_VDirection";
const SKETCH_SUPPORT: &str = "SketchSupport";

const LENGTH_LIMITS: [i32; 2] = [0, 1];
/// The kinds of a limit that ends at the next face of the body.
const NEXT_LIMITS: [i32; 2] = [2, 6];
/// The kind of a limit that ends at the next face that the cut passes through.
const THROUGH_NEXT_LIMIT: i32 = 6;
/// The kind of a limit that ends at the last material.
const LAST_LIMIT: i32 = 3;
const ELEMENT_LIMITS: [i32; 2] = [4, 5];
/// The properties of a draft that select a form other than one angle on one
/// side of its neutral element.
const DRAFT_VARIANTS: [&str; 4] = ["BothSidesType", "Mode", "Mode2", "Variation"];
const FULL_TURN_DEGREES: f64 = 360.0;
const FULL_TURN_EPS: f64 = 1.0e-9;

const LISTED_READS_FLOOR: usize = 1 << 12;
// resource-cap: MAX_LISTED_READS_PER_RECORD = 4
const MAX_LISTED_READS_PER_RECORD: usize = 64;

#[derive(Default)]
pub(super) struct Open {
    unread: Vec<String>,
    limits: Vec<String>,
    unread_limits: Vec<String>,
    blend_sizes: Vec<String>,
    senses: Vec<String>,
    sides: Vec<String>,
    recesses: Vec<String>,
    unread_recesses: Vec<String>,
    threads: Vec<String>,
    propagations: Vec<String>,
    pub(super) definitions: Vec<String>,
    pub(super) unplaced: Vec<String>,
    surface_sides: Vec<String>,
    surface_readings: Vec<String>,
    continuity_assumed: Vec<String>,
    unread_profiles: Vec<String>,
    profile_identities: Vec<String>,
    profile_marks: Vec<String>,
    sheet_readings: Vec<String>,
    missing: Vec<String>,
    external: BTreeSet<String>,
}

impl Open {
    fn marks(&self) -> [usize; 19] {
        let Self {
            unread,
            limits,
            unread_limits,
            blend_sizes,
            senses,
            sides,
            recesses,
            unread_recesses,
            threads,
            propagations,
            definitions,
            unplaced,
            surface_sides,
            surface_readings,
            continuity_assumed,
            unread_profiles,
            sheet_readings,
            profile_identities,
            profile_marks,
            missing: _,
            external: _,
        } = self;
        [
            unread.len(),
            limits.len(),
            unread_limits.len(),
            blend_sizes.len(),
            senses.len(),
            sides.len(),
            recesses.len(),
            unread_recesses.len(),
            threads.len(),
            propagations.len(),
            definitions.len(),
            unplaced.len(),
            surface_sides.len(),
            surface_readings.len(),
            unread_profiles.len(),
            sheet_readings.len(),
            profile_identities.len(),
            profile_marks.len(),
            continuity_assumed.len(),
        ]
    }

    fn truncate(&mut self, marks: [usize; 19]) {
        let Self {
            unread,
            limits,
            unread_limits,
            blend_sizes,
            senses,
            sides,
            recesses,
            unread_recesses,
            threads,
            propagations,
            definitions,
            unplaced,
            surface_sides,
            surface_readings,
            continuity_assumed,
            unread_profiles,
            sheet_readings,
            profile_identities,
            profile_marks,
            missing: _,
            external: _,
        } = self;
        unread.truncate(marks[0]);
        limits.truncate(marks[1]);
        unread_limits.truncate(marks[2]);
        blend_sizes.truncate(marks[3]);
        senses.truncate(marks[4]);
        sides.truncate(marks[5]);
        recesses.truncate(marks[6]);
        unread_recesses.truncate(marks[7]);
        threads.truncate(marks[8]);
        propagations.truncate(marks[9]);
        definitions.truncate(marks[10]);
        unplaced.truncate(marks[11]);
        surface_sides.truncate(marks[12]);
        surface_readings.truncate(marks[13]);
        unread_profiles.truncate(marks[14]);
        sheet_readings.truncate(marks[15]);
        profile_identities.truncate(marks[16]);
        profile_marks.truncate(marks[17]);
        continuity_assumed.truncate(marks[18]);
    }

    /// Removes the sense charges of the records that `stated` names.
    pub(super) fn settle_senses(&mut self, stated: &BTreeSet<&str>) {
        self.senses
            .retain(|record| !stated.contains(record.as_str()));
    }

    pub(super) fn push_to(self, losses: &mut Vec<LossNote>) {
        for (features, code, statement) in [
            (
                self.missing,
                CatiaLossCode::DesignOperandsUnread,
                "feature(s) list an entity that has no record, and are stated without it",
            ),
            (
                self.unread,
                CatiaLossCode::DesignOperandsUnread,
                "feature(s) are stated without operands, because reading their operand lists or operand records exceeded the read budget",
            ),
            (
                self.limits,
                CatiaLossCode::DesignLimitKindAssumed,
                "hole(s) with an unknown limit kind are stated with their stored depth",
            ),
            (
                self.unread_limits,
                CatiaLossCode::DesignLimitUnread,
                "feature limit(s) are stated as their stored kind, or as unread where no kind is read",
            ),
            (
                self.blend_sizes,
                CatiaLossCode::DesignBlendSizeUnread,
                "edge set(s) of a fillet or a chamfer are stated without their stored size, with a part of it, or with the size of the ribbon before them",
            ),
            (
                self.senses,
                CatiaLossCode::DesignOperandSenseAssumed,
                "feature(s) are stated with an assumed sense of a partial turn, a direction along an element, a rotation, a translation, a draft angle, or a pattern direction",
            ),
            (
                self.sides,
                CatiaLossCode::DesignThicknessSideAssumed,
                "feature(s) are stated with an assumed side of a wall thickness",
            ),
            (
                self.recesses,
                CatiaLossCode::DesignHoleRecessAssumed,
                "hole(s) are stated with an assumed recess (counterdrill, or countersink without a known mode)",
            ),
            (
                self.unread_recesses,
                CatiaLossCode::DesignHoleRecessUnread,
                "hole(s) are stated without their stored recess, which has no reading",
            ),
            (
                self.threads,
                CatiaLossCode::DesignThreadReadingAssumed,
                "thread(s) are stated with an assumed right-hand sense",
            ),
            (
                self.propagations,
                CatiaLossCode::DesignPropagationAssumed,
                "extract(s) or boundary(ies) are stated with an assumed continuity of the elements that extend the selected one",
            ),
            (
                self.definitions,
                CatiaLossCode::DesignDatumDefinitionAssumed,
                "point(s), plane(s), axis system(s), or line(s) are stated with an assumed reading of their definition, or with the normal of a sketch whose support can have the opposite one",
            ),
            (
                self.unplaced,
                CatiaLossCode::DesignDatumUnplaced,
                "point(s), plane(s), axis system(s), or line(s) are stated without a position: neither the definition, nor a sketch on the plane, nor the display, nor the stored geometry gives it",
            ),
            (
                self.surface_sides,
                CatiaLossCode::DesignSurfaceSideAssumed,
                "feature(s) are stated with an assumed side: the piece that a split keeps, or the side of an offset surface or curve",
            ),
            (
                self.surface_readings,
                CatiaLossCode::DesignSurfaceReadingAssumed,
                "feature(s) are stated under an assumed reading of a stored mode number or of an element's role",
            ),
            (
                self.continuity_assumed,
                CatiaLossCode::DesignContinuityAssumed,
                "feature(s) state a supported blend limit or fill boundary whose continuity is absent or unknown, read as point contact",
            ),
            (
                self.unread_profiles,
                CatiaLossCode::DesignProfileUnread,
                "feature(s) state a Profile or ExtendedProfile field that gives no profile",
            ),
            (
                self.profile_identities,
                CatiaLossCode::DesignProfileIdentityMismatch,
                "feature(s) name their Profile record and take no sketch: the persistent identity of the ProfileList member differs from the one the body lists for that sketch",
            ),
            (
                self.profile_marks,
                CatiaLossCode::DesignProfileMarksUnread,
                "feature(s) take a whole profile sketch that holds a curve with an unread mark",
            ),
            (
                self.sheet_readings,
                CatiaLossCode::DesignSheetMetalReadingAssumed,
                "sheet-metal feature(s) are stated under an assumed reading of a stored mode number, of a bend angle, or of a value's role",
            ),
            (
                self.external.into_iter().collect(),
                CatiaLossCode::DesignPickExternal,
                "selected record(s) stand for an element of another document and are stated by their native name",
            ),
        ] {
            if !features.is_empty() {
                losses.push(code.note(format!(
                    "{} {statement}: {}",
                    features.len(),
                    NamedCount::of(&features),
                )));
            }
        }
    }
}

pub(super) struct Value {
    pub(super) id: ParameterId,
    pub(super) kind: ScalarKind,
    pub(super) stored: f64,
}

enum StoredSize<S> {
    Absent,
    Stored { size: Option<S>, complete: bool },
}

impl<S> StoredSize<S> {
    const UNREAD: Self = Self::Stored {
        size: None,
        complete: false,
    };
}

struct TurnEnd {
    limit: Limit<Angle>,
    degrees: Option<f64>,
}

impl TurnEnd {
    fn at(value: Value) -> Self {
        Self {
            limit: Limit::Amount(Dimension::Parameter(value.id)),
            degrees: Some(value.stored),
        }
    }
}

fn lacks(record: &NamedRecord<'_>, names: &[&str]) -> bool {
    let fields = record.fields();
    fields.is_complete() && !names.iter().any(|name| fields.contains(name))
}

#[derive(Default)]
pub(super) struct BodyIdentities {
    bodies: HashMap<u32, u32>,
    members: HashMap<(u32, u32), u32>,
}

impl BodyIdentities {
    pub(super) fn add(
        &mut self,
        body: u32,
        features: impl Iterator<Item = u32>,
        members: impl Iterator<Item = (u32, u32)>,
    ) {
        self.bodies.extend(features.map(|feature| (feature, body)));
        let stated = members.filter(|&(_, identity)| identity != 0);
        self.members
            .extend(stated.map(|(member, identity)| ((body, member), identity)));
    }

    fn of(&self, feature: u32, member: u32) -> Option<u32> {
        let body = *self.bodies.get(&feature)?;
        self.members.get(&(body, member)).copied()
    }
}

enum Listed<'r, 'a> {
    Element(&'r NamedRecord<'a>),
    Mismatch {
        profile: &'r NamedRecord<'a>,
        sketch: &'r SketchId,
        member: u32,
        body: u32,
    },
}

pub(super) struct Reader<'r, 'a> {
    pub(super) ctx: &'r DecodeContext<'r>,
    pub(super) named: &'r NamedRecords<'a>,
    pub(super) graph: &'a str,
    pub(super) graph_offset: u64,
    pub(super) scope: &'r ProductDefinitionId,
    pub(super) sketches: &'r BTreeMap<&'r FeatureId, &'r SketchRecord>,
    /// Internal section sketches owned by listed holes (section entity to hole
    /// entity).
    pub(super) hole_sections: &'r HashMap<u32, u32>,
    pub(super) identities: BodyIdentities,
    pub(super) curves: SketchCurves<'r>,
    pub(super) reads: WorkBudget,
    pub(super) read_refused: Cell<bool>,
    pub(super) missing_record: Cell<bool>,
    pub(super) reached: BTreeSet<u32>,
    pub(super) entered: BTreeSet<u32>,
    pub(super) elements: BTreeMap<u32, Option<shapes::Element>>,
    pub(super) places: Placements<'r, 'a>,
    pub(super) open: Open,
    pub(super) names: Names<'r, 'a>,
}

pub(super) type SketchCurves<'r> =
    BTreeMap<&'r SketchEntityId, (&'r SketchRecord, &'r PlanarCurve)>;

pub(super) fn sketch_curves<'r>(
    sketches: &BTreeMap<&'r FeatureId, &'r SketchRecord>,
) -> SketchCurves<'r> {
    let mut curves = BTreeMap::new();
    for sketch in sketches.values() {
        for (id, _, curve) in sketch.drawn() {
            curves.entry(id).or_insert((*sketch, curve));
        }
    }
    curves
}

pub(super) fn is_stateless(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Sketch(_)
            | Operation::UnreadSketch
            | Operation::Origin { .. }
            | Operation::Point
            | Operation::Plane
            | Operation::AxisSystem
            | Operation::Template
    )
}

pub(super) fn listed_reads(records: usize) -> WorkBudget {
    WorkBudget::new(
        records
            .checked_mul(MAX_LISTED_READS_PER_RECORD)
            .and_then(|reads| reads.checked_add(LISTED_READS_FLOOR))
            .unwrap_or(records),
    )
}

type Values = Vec<Found>;

impl<'r, 'a> Reader<'r, 'a> {
    pub(super) fn charge_read(&self) -> bool {
        if self.reads.charge() {
            true
        } else {
            self.read_refused.set(true);
            false
        }
    }

    pub(super) fn feature(
        &mut self,
        entity_id: u32,
        class: &str,
    ) -> Result<(Operands, Values), CodecError> {
        let mut values = Vec::new();
        let Some(record) = self.named.record(self.graph, entity_id) else {
            return Ok((Operands::default(), values));
        };
        self.own(record, &mut values)?;
        self.read_refused.set(false);
        self.missing_record.set(false);
        let marks = self.open.marks();
        let mut operands = self.stored(record, class)?;
        if self.read_refused.get() {
            self.open.truncate(marks);
            self.open.unread.push(record.object.id.clone());
            return Ok((Operands::default(), values));
        }
        if self.missing_record.get() {
            self.open.missing.push(record.object.id.clone());
        }
        for target in operands.targets_mut() {
            if self.is_external(target.entity_id) {
                target.datum = None;
                target.stateless = false;
                target.selected = None;
                target.principal = None;
                target.external = true;
                self.open.external.insert(target.native_ref.clone());
            } else if let Some(selected) = self.names.pick(target.entity_id, entity_id)? {
                target.selected = Some(Box::new(selected));
            }
        }
        if let Some(crate::operation::shape::Shape::Transform {
            motion: crate::operation::shape::Motion::Translate { direction, .. },
            ..
        }) = operands.shape.as_ref().and_then(|s| s.shape.as_ref())
        {
            if !self.settled_direction(direction) {
                self.open.senses.push(record.object.id.clone());
            }
        }
        if let Some(sketch) = self.withheld(record, class)? {
            self.withhold(record, &sketch, &mut operands)?;
        }
        if operands.offset.is_some() {
            self.open.sides.push(record.object.id.clone());
        }
        Ok((operands, values))
    }

    fn withheld(
        &self,
        record: &NamedRecord<'a>,
        class: &str,
    ) -> Result<Option<SketchId>, CodecError> {
        let name = match class {
            "Pad" | "Pocket" | "Shaft" | "Groove" => "Profile",
            "Rib" | "Slot" | "Stiffener" => "ExtendedProfile",
            _ => return Ok(None),
        };
        Ok(match self.listed(record, name)? {
            Some(Listed::Mismatch { sketch, .. }) => Some(sketch.clone()),
            Some(Listed::Element(_)) | None => None,
        })
    }

    fn withhold(
        &self,
        record: &NamedRecord<'a>,
        sketch: &SketchId,
        operands: &mut Operands,
    ) -> Result<(), CodecError> {
        if operands.path.as_ref().and_then(Drawn::sketch) == Some(sketch) {
            operands.path = match self.path_item(record) {
                Some(item) => self.target(item.entity.entity_id)?,
                None => None,
            }
            .map(|mut target| {
                target.withhold();
                Drawn::Record(target)
            });
        }
        for target in operands.targets_mut() {
            if target.sketch() == Some(sketch) {
                target.withhold();
            }
        }
        Ok(())
    }

    fn stored(&mut self, record: &NamedRecord<'a>, class: &str) -> Result<Operands, CodecError> {
        Ok(match class {
            "Pad" | "Pocket" => self.extrude(record)?,
            "Shaft" | "Groove" => self.revolve(record)?,
            "Rib" | "Slot" => self.sweep(record)?,
            "Stiffener" => self.stiffener(record)?,
            "Hole" | "CATSm_Hole3D" => self.hole(record)?,
            "EdgeFillet" => Operands {
                fillets: self.edge_sets(record, Self::fillet_size)?,
                ..Operands::default()
            },
            "TritangentFillet" => self.round(record)?,
            "Chamfer" => Operands {
                chamfers: self.edge_sets(record, |reader, ribbon| reader.chamfer_size(ribbon))?,
                ..Operands::default()
            },
            "Shell" => {
                let mut thickness = self.offsets(record, "ExtOffset", "IntOffset")?;
                let outside = self.value(record, "ExtOffset", ScalarKind::Length)?;
                if outside.is_some_and(|outside| outside.stored != 0.0) {
                    thickness = self.assumed_side(record, thickness);
                }
                Operands {
                    thickness,
                    faces: self.targets(record, "FaceList")?,
                    ..Operands::default()
                }
            }
            "Draft" => self.draft(record)?,
            "ThickSurface" => {
                let thickness = self.offsets(record, "TopOffset", "BotOffset")?;
                Operands {
                    thickness: self.assumed_side(record, thickness),
                    tool: self.only(record, "Surface")?,
                    ..Operands::default()
                }
            }
            "Thickness" => Operands {
                offset: self.parameter(record, "Thickness", Domain::Length)?,
                faces: self.targets(record, "FaceList")?,
                ..Operands::default()
            },
            "Thread" => self.thread(record)?,
            "RemoveFace" => Operands {
                faces: self.targets(record, "RemoveFacesList")?,
                ..Operands::default()
            },
            "Split" => self.split(record)?,
            "SewSurface" => self.tool(record, "SplitPlane")?,
            "CloseSurface" => self.tool(record, "CloseElement")?,
            "RectPattern" | "CATSHM_RectPattern" => self.rectangular(record)?,
            "CircPattern" | "CATSHM_CircPattern" => self.circular(record)?,
            "UserPattern" => self.points(record)?,
            "Mirror" => self.mirror(record)?,
            "CATSHM_Mirror" => self.sheet_mirror(record)?,
            "CATSmCutOut" => self.cut_out(record)?,
            "CATSmCorner" => self.sheet_corner(record)?,
            "CATSmChamfer" => self.sheet_chamfer(record)?,
            "CATSmHole" => self.sheet_hole(record)?,
            _ if classes::SHEET_METAL.contains(&class) => self.sheet_metal(record, class)?,
            classes::SKETCH | classes::EARLY_SKETCH => self.support(record)?,
            _ if classes::boolean(class).is_some() => self.feature_tool(record)?,
            _ if classes::states_datum(class) && principal_plane(record).is_none() => {
                self.datum(record)?
            }
            class => self.shape(record, class)?,
        })
    }

    fn own(&mut self, record: &'r NamedRecord<'a>, values: &mut Values) -> Result<(), CodecError> {
        let mut open = vec![record];
        while let Some(record) = open.pop() {
            for entity_id in record.fields().all() {
                let Some(child) = self.named.record(self.graph, entity_id) else {
                    continue;
                };
                let defines = classes::states_datum(record.class())
                    && record.fields().entity("TypeObject") == Some(entity_id);
                if !defines && !OPERAND_CLASSES.contains(&child.class()) {
                    self.take(child, values)?;
                } else if self.entered.insert(entity_id) {
                    open.push(child);
                }
            }
        }
        Ok(())
    }

    pub(super) fn take(
        &mut self,
        record: &NamedRecord<'a>,
        values: &mut Values,
    ) -> Result<(), CodecError> {
        let Some(value) = value(record)? else {
            return Ok(());
        };
        if self.reached.insert(record.entity.entity_id) {
            let tolerance =
                crate::formula::domain::scalar_tolerance(record.properties(), value.kind);
            values.push(Found {
                scalar: OwnedScalar {
                    id: value.id,
                    native_ref: record.entity.id.clone(),
                    role: record
                        .second_name()
                        .filter(|name| !name.is_empty())
                        .unwrap_or_else(|| record.class().to_owned()),
                    kind: value.kind,
                    stored: value.stored,
                    tolerance: tolerance.tolerance,
                    options: tolerance.option.into_iter().collect(),
                },
                object_offset: record.object.byte_offset,
                entity_offset: record.entity.byte_offset,
            });
        }
        Ok(())
    }

    pub(super) fn chosen(record: &NamedRecord<'a>, name: &str) -> Option<u32> {
        match record.fields().entities(name) {
            [one] => Some(*one),
            _ => None,
        }
    }

    pub(super) fn select(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Option<&'r NamedRecord<'a>> {
        self.named.record(self.graph, Self::chosen(record, name)?)
    }

    fn selected<T>(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        read: impl FnOnce(&'r NamedRecord<'a>) -> Result<Option<T>, CodecError>,
    ) -> Result<Option<T>, CodecError> {
        match self.select(record, name) {
            Some(selected) => read(selected),
            None => Ok(None),
        }
    }

    fn records(&self, record: &NamedRecord<'a>, name: &str) -> Vec<&'r NamedRecord<'a>> {
        self.record_slots(record, name)
            .into_iter()
            .flatten()
            .collect()
    }

    fn record_slots(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Vec<Option<&'r NamedRecord<'a>>> {
        record
            .fields()
            .entities(name)
            .iter()
            .take_while(|_| self.charge_read())
            .map(|&entity_id| {
                let listed = self.named.record(self.graph, entity_id);
                if listed.is_none() {
                    self.missing_record.set(true);
                }
                listed
            })
            .collect()
    }

    fn text(&self, record: &NamedRecord<'a>, name: &str) -> Option<NonBlankString> {
        match self.select(record, name)?.value()?.value {
            StoredValue::Text(text) => NonBlankString::new(text),
            _ => None,
        }
    }

    fn value(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        kind: ScalarKind,
    ) -> Result<Option<Value>, CodecError> {
        self.selected(record, name, |target| {
            Ok(value(target)?.filter(|value| value.kind == kind))
        })
    }

    fn parameter(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        domain: Domain,
    ) -> Result<Option<ParameterId>, CodecError> {
        Ok(self
            .value(record, name, domain.kind())?
            .filter(|value| domain.holds(value.stored))
            .map(|value| value.id))
    }

    fn kind(&self, record: &NamedRecord<'a>) -> Option<(&'a str, i32)> {
        let kind = self.select(record, "Type")?;
        Some((kind.class(), kind.value()?.integer()?))
    }

    pub(super) fn target(&self, entity_id: u32) -> Result<Option<Target>, CodecError> {
        let Some(record) = self.named.record(self.graph, entity_id) else {
            return Ok(None);
        };
        let feature = member_feature_id(self.graph_offset, entity_id)?;
        let native_ref = record.object.id.clone();
        if self.is_external(entity_id) {
            return Ok(Some(Target {
                entity_id,
                feature,
                native_ref,
                datum: None,
                stateless: false,
                selected: None,
                principal: None,
                external: true,
                withheld: false,
            }));
        }
        let operation = classes::operation(record.class());
        let datum = match operation {
            Operation::Point => Some(DatumKind::Point),
            Operation::Plane | Operation::Origin { .. } => Some(DatumKind::Plane),
            Operation::AxisSystem => Some(DatumKind::AxisSystem),
            _ => None,
        };
        Ok(Some(Target {
            entity_id,
            feature,
            native_ref,
            datum,
            stateless: is_stateless(&operation),
            selected: match self.sketch(record)? {
                Some(sketch) => Some(SketchPick {
                    sketch: sketch.id.clone(),
                    target: PickTarget::Sketch(sketch.id.clone()),
                }),
                None => self.sketch_frame(record)?,
            }
            .map(|pick| Box::new(Selected::Sketch(pick))),
            principal: explicit_axis(record),
            external: false,
            withheld: false,
        }))
    }

    fn sketch_frame(&self, record: &NamedRecord<'a>) -> Result<Option<SketchPick>, CodecError> {
        let entity = match record.class() {
            HORIZONTAL_AXIS => PrincipalEntity::XAxis,
            VERTICAL_AXIS => PrincipalEntity::YAxis,
            SKETCH_SUPPORT => PrincipalEntity::XyPlane,
            _ => return Ok(None),
        };
        let owner = |record: &NamedRecord<'a>| {
            self.named
                .record(self.graph, record.object.owner_entity_id()?)
        };
        let support = if record.class() == SKETCH_SUPPORT {
            Some(record)
        } else {
            self.select(record, "PlanarSupport")
                .or_else(|| owner(record))
                .filter(|support| support.class() == SKETCH_SUPPORT)
        };
        let Some(declaration) = support.and_then(owner) else {
            return Ok(None);
        };
        Ok(self.sketch(declaration)?.map(|sketch| SketchPick {
            sketch: sketch.id.clone(),
            target: PickTarget::SketchFrame {
                sketch: sketch.id.clone(),
                entity,
            },
        }))
    }

    fn is_external(&self, entity_id: u32) -> bool {
        self.named
            .record(self.graph, entity_id)
            .is_some_and(|record| {
                record
                    .fields()
                    .entity("FromExternalSpecification")
                    .is_some()
            })
    }

    pub(super) fn targets(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Vec<Target>, CodecError> {
        let mut seen = BTreeSet::new();
        let mut targets = Vec::new();
        for &entity_id in record.fields().entities(name) {
            if !self.charge_read() {
                break;
            }
            if seen.insert(entity_id) {
                match self.target(entity_id)? {
                    Some(target) => targets.push(target),
                    None => self.missing_record.set(true),
                }
            }
        }
        Ok(targets)
    }

    pub(super) fn only(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Target>, CodecError> {
        match Self::chosen(record, name) {
            Some(entity_id) => self.target(entity_id),
            None => Ok(None),
        }
    }

    fn tool(&self, record: &NamedRecord<'a>, name: &str) -> Result<Operands, CodecError> {
        Ok(Operands {
            tool: self.only(record, name)?,
            ..Operands::default()
        })
    }

    pub(super) fn settled_plane(&mut self, tool: &Target) -> bool {
        tool.is_plane()
            && self
                .places
                .of(tool.entity_id)
                .is_some_and(|position| !position.assumed)
    }

    fn split(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let mut operands = self.tool(record, "SplitPlane")?;
        if operands.tool.is_some() {
            operands.kept_against = record.properties().flag("SplitType");
        }
        let settled_plane = operands
            .tool
            .as_ref()
            .is_some_and(|tool| self.settled_plane(tool));
        if operands.kept_against.is_some() && !settled_plane {
            self.open.surface_sides.push(record.object.id.clone());
        }
        Ok(operands)
    }

    fn feature_tool(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let selected = self.select(record, "ToolList");
        if selected.is_none_or(|tool| !classes::BODY_FEATURES.contains(&tool.class())) {
            return Ok(Operands::default());
        }
        self.tool(record, "ToolList")
    }

    pub(super) fn sketch(
        &self,
        record: &NamedRecord<'a>,
    ) -> Result<Option<&'r SketchRecord>, CodecError> {
        let feature = member_feature_id(self.graph_offset, record.entity.entity_id)?;
        Ok(self.sketches.get(&feature).copied())
    }

    fn listed(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Listed<'r, 'a>>, CodecError> {
        let Some(profile) = self.select(record, name) else {
            return Ok(None);
        };
        if profile.class() != "Profile" {
            return Ok(None);
        }
        let one = match profile.fields().list("ProfileList") {
            Some([one]) if *one != 0 => *one,
            _ => return Ok(None),
        };
        let Some(element) = self.named.record(self.graph, one) else {
            return Ok(None);
        };
        let member = profile.fields().persistent_identity("ProfileList");
        let body = self.identities.of(record.entity.entity_id, one);
        Ok(Some(match (member.zip(body), self.sketch(element)?) {
            (Some((member, body)), Some(sketch)) if member != body => Listed::Mismatch {
                profile,
                sketch: &sketch.id,
                member,
                body,
            },
            _ => Listed::Element(element),
        }))
    }

    fn drawn(&self, record: &NamedRecord<'a>) -> Result<Option<Drawn>, CodecError> {
        if self.is_external(record.entity.entity_id) {
            return self
                .target(record.entity.entity_id)
                .map(|t| t.map(Drawn::Record));
        }
        if let Some(sketch) = self.sketch(record)? {
            return Ok(Some(Drawn::Sketch(SketchPick::whole(sketch.id.clone()))));
        }
        let curve = if record.class() == SKETCH_CURVE {
            self.names.wire(record)?
        } else {
            None
        };
        let curve = curve.and_then(|curve| self.curve(&curve, |_| true));
        Ok(match curve {
            Some(curve) => Some(Drawn::Sketch(curve)),
            None => self.target(record.entity.entity_id)?.map(Drawn::Record),
        })
    }

    fn profile(
        &mut self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Drawn>, CodecError> {
        let drawn = match self.listed(record, name)? {
            Some(Listed::Element(listed)) => {
                if !self.is_external(listed.entity.entity_id)
                    && self
                        .sketch(listed)?
                        .is_some_and(|sketch| sketch.profile_marks == ProfileMarks::Unread)
                {
                    self.open.profile_marks.push(record.object.id.clone());
                }
                self.drawn(listed)?
            }
            Some(Listed::Mismatch {
                profile,
                member,
                body,
                ..
            }) => {
                self.open.profile_identities.push(format!(
                    "{} ({}: member {member}, body {body})",
                    record.object.id, profile.object.id
                ));
                self.target(profile.entity.entity_id)?.map(Drawn::Record)
            }
            None => None,
        };
        if drawn.is_none() && record.fields().contains(name) {
            self.open.unread_profiles.push(record.object.id.clone());
        }
        Ok(drawn)
    }

    fn extrude(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let end = self.end(record, "EndLimit")?;
        let start = self.end(record, "StartLimit")?;
        let mut options = Vec::new();
        for role in ["StartLimit", "EndLimit"] {
            if let Some(limit) = self.select(record, role) {
                self.keep_through_next(limit, role, &mut options);
            }
        }
        let length = |role| {
            self.selected(record, role, |limit| {
                self.value(limit, "Length", ScalarKind::Length)
            })
        };
        let lengths = length("StartLimit")?
            .zip(length("EndLimit")?)
            .map(|(start, end)| (start.stored, end.stored));
        let (direction, reversed) = self.heading_of_extrude(record)?;
        let both = self.both(record, start, end, || End::Limit(Limit::Unread));
        let (ends, reversed) = match both {
            Some((start, end)) => {
                let ends = Ends { start, end };
                let (ends, reversed) = forward(ends, reversed, lengths.map(<[f64; 2]>::from));
                (Some(ends), reversed)
            }
            None => (None, reversed),
        };
        Ok(Operands {
            profile: self.profile(record, "Profile")?,
            direction,
            reversed,
            ends,
            thickness: self.wall(record)?,
            options,
            ..Operands::default()
        })
    }

    fn wall(&mut self, record: &NamedRecord<'a>) -> Result<Option<Thickness>, CodecError> {
        let properties = record.properties();
        if properties.integer("Thin") != Some(1) {
            return Ok(None);
        }
        if properties.integer("NeutralFiber") != Some(1) {
            let thickness = self.offsets(record, "ThickThin2", "ThickThin1")?;
            return Ok(self.assumed_side(record, thickness));
        }
        let thickness = self.parameter(record, "ThickThin1", Domain::PositiveLength)?;
        let thickness = self.assumed_side(record, thickness);
        Ok(thickness.map(|id| Thickness::Symmetric(Dimension::Parameter(id))))
    }

    fn heading_of_extrude(
        &mut self,
        record: &NamedRecord<'a>,
    ) -> Result<(Option<Heading>, Option<bool>), CodecError> {
        let Some(direction) = self.select(record, "Direction") else {
            return Ok((None, None));
        };
        let Some(along) = self.select(direction, "Direction") else {
            return Ok((None, None));
        };
        let reversed = direction.properties().flag("Rev");
        if Some(along.entity.entity_id) == record.fields().entity("Profile") {
            return Ok((Some(Heading::Profile), reversed));
        }
        if along.class() == "Profile" {
            return Ok((None, None));
        }
        let along = match vector(along) {
            Some(components) => Some(Heading::Vector(components)),
            None => self.target(along.entity.entity_id)?.map(Heading::Element),
        };
        let settled = reversed.is_some()
            && matches!(
                &along,
                Some(Heading::Element(target)) if self.settled_plane(target)
            );
        if along.is_some() && !settled {
            self.open.senses.push(record.object.id.clone());
        }
        Ok((along, reversed))
    }

    fn both<T>(
        &mut self,
        record: &NamedRecord<'a>,
        start: Option<T>,
        end: Option<T>,
        unread: impl Fn() -> T,
    ) -> Option<(T, T)> {
        if start.is_some() != end.is_some() {
            self.open.unread_limits.push(record.object.id.clone());
        }
        (start.is_some() || end.is_some())
            .then(|| (start.unwrap_or_else(&unread), end.unwrap_or_else(&unread)))
    }

    fn unread_limit<T>(&mut self, record: &NamedRecord<'a>, kind: Option<(&str, i32)>) -> Limit<T> {
        self.open.unread_limits.push(record.object.id.clone());
        kind.and_then(|(name, value)| NonBlankString::new(format!("{name} {value}")))
            .map_or(Limit::Unread, Limit::Native)
    }

    fn end(&mut self, record: &NamedRecord<'a>, role: &str) -> Result<Option<End>, CodecError> {
        if !record.fields().contains(role) {
            return Ok(None);
        }
        let Some(limit) = self.select(record, role) else {
            return Ok(Some(End::Limit(self.unread_limit(record, None))));
        };
        if let Some(end) = self.known_end(limit)? {
            return Ok(Some(end));
        }
        let kind = self.kind(limit);
        Ok(Some(End::Limit(self.unread_limit(record, kind))))
    }

    fn known_end(&mut self, limit: &NamedRecord<'a>) -> Result<Option<End>, CodecError> {
        let Some((_, number)) = self.kind(limit) else {
            return Ok(None);
        };
        if LENGTH_LIMITS.contains(&number) {
            return Ok(self
                .parameter(limit, "Length", Domain::Length)?
                .map(|length| End::Limit(Limit::Amount(Dimension::Parameter(length)))));
        }
        if NEXT_LIMITS.contains(&number) || number == LAST_LIMIT {
            return Ok(Some(End::Limit(if number == LAST_LIMIT {
                Limit::Last
            } else {
                Limit::Next
            })));
        }
        if !ELEMENT_LIMITS.contains(&number) {
            return Ok(None);
        }
        let Some(target) = self.only(limit, "Init")? else {
            return Ok(None);
        };
        let offset = self.parameter(limit, "OffsetFromSurface", Domain::NonZeroLength)?;
        Ok(Some(End::Element { target, offset }))
    }

    /// Keep limit kind 6 (up through next) as a native option, because kinds
    /// 2 and 6 both transfer as `Limit::Next`.
    pub(super) fn keep_through_next(
        &self,
        limit: &NamedRecord<'a>,
        role: &str,
        options: &mut Vec<(String, OptionValue)>,
    ) {
        if self
            .kind(limit)
            .is_some_and(|(_, number)| number == THROUGH_NEXT_LIMIT)
        {
            options.push((
                format!("{role}Type"),
                OptionValue::Integers(vec![THROUGH_NEXT_LIMIT]),
            ));
        }
    }

    fn revolve(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let start = self.angle_end(record, "StartAngle", "StartLimit")?;
        let end = self.angle_end(record, "EndAngle", "EndLimit")?;
        let turn = self.turn(record, start, end);
        let axis = match self.listed(record, "Profile")? {
            Some(Listed::Element(listed)) => match self.sketch(listed)? {
                Some(sketch) => self.axis(record, listed, sketch)?,
                None => None,
            },
            Some(Listed::Mismatch { .. }) | None => None,
        };
        let axis = match axis {
            Some(axis) => Some(Drawn::Sketch(axis)),
            None => self.axis_record(record)?.map(Drawn::Record),
        };
        Ok(Operands {
            profile: self.profile(record, "Profile")?,
            turn,
            axis,
            thickness: self.wall(record)?,
            ..Operands::default()
        })
    }

    fn turn(
        &mut self,
        record: &NamedRecord<'a>,
        start: Option<TurnEnd>,
        end: Option<TurnEnd>,
    ) -> Option<Span<Angle>> {
        let degrees = |end: &Option<TurnEnd>| end.as_ref()?.degrees;
        let (before, after) = (degrees(&start), degrees(&end));
        let full = before.zip(after).is_some_and(|(before, after)| {
            ((after + before).abs() - FULL_TURN_DEGREES).abs() <= FULL_TURN_EPS
        });
        if (before.is_some() || after.is_some()) && !full {
            self.open.senses.push(record.object.id.clone());
        }
        self.both(record, start, end, || TurnEnd {
            limit: Limit::Unread,
            degrees: None,
        })
        .map(|(start, end)| Span::between(start.limit, end.limit))
    }

    fn angle_end(
        &mut self,
        record: &NamedRecord<'a>,
        angle: &str,
        limit: &str,
    ) -> Result<Option<TurnEnd>, CodecError> {
        let fields = record.fields();
        if !fields.contains(angle) && !fields.contains(limit) {
            return Ok(None);
        }
        let selected = self.select(record, limit);
        let kind = selected.and_then(|limit| self.kind(limit));
        let value = match self.value(record, angle, ScalarKind::Angle)? {
            Some(value) => Some(value),
            None => match selected {
                Some(limit) if kind.is_some_and(|(_, kind)| LENGTH_LIMITS.contains(&kind)) => {
                    self.value(limit, "Length", ScalarKind::Angle)?
                }
                _ => None,
            },
        };
        Ok(Some(match value {
            Some(value) => TurnEnd::at(value),
            None => TurnEnd {
                limit: self.unread_limit(record, kind),
                degrees: None,
            },
        }))
    }

    fn axis(
        &self,
        record: &NamedRecord<'a>,
        declaration: &NamedRecord<'a>,
        sketch: &SketchRecord,
    ) -> Result<Option<SketchPick>, CodecError> {
        let axis = self.select(record, "Axis");
        if let Some(edge) = axis.and_then(|axis| self.select(axis, "Direction")) {
            if edge.class() == SKETCH_CURVE && !self.is_external(edge.entity.entity_id) {
                let is_line = |curve: &PlanarCurve| matches!(curve, PlanarCurve::Line { .. });
                let line = self.names.wire(edge)?;
                return Ok(line.and_then(|line| self.curve(&line, is_line)));
            }
        }
        Ok(self.sketch_axis(axis, declaration, sketch))
    }

    fn sketch_axis(
        &self,
        axis: Option<&NamedRecord<'a>>,
        declaration: &NamedRecord<'a>,
        sketch: &SketchRecord,
    ) -> Option<SketchPick> {
        let target = match axis.filter(|axis| !lacks(axis, &["Direction"])) {
            None => return self.center_line(declaration, sketch),
            Some(axis) => {
                let direction = self.select(axis, "Direction")?;
                let entity = match direction.class() {
                    HORIZONTAL_AXIS => PrincipalEntity::XAxis,
                    VERTICAL_AXIS => PrincipalEntity::YAxis,
                    _ => return None,
                };
                let support = declaration.fields().entity("AbsoluteAxis")?;
                let held = direction.object.owner_entity_id() == Some(support)
                    || direction.fields().entity("PlanarSupport") == Some(support);
                held.then(|| PickTarget::SketchFrame {
                    sketch: sketch.id.clone(),
                    entity,
                })?
            }
        };
        Some(SketchPick {
            sketch: sketch.id.clone(),
            target,
        })
    }

    fn curve(
        &self,
        id: &SketchEntityId,
        admits: impl Fn(&PlanarCurve) -> bool,
    ) -> Option<SketchPick> {
        let (sketch, _) = self.curves.get(id).filter(|(_, curve)| admits(curve))?;
        Some(SketchPick {
            sketch: sketch.id.clone(),
            target: PickTarget::SketchEntity(id.clone()),
        })
    }

    fn axis_record(&self, record: &NamedRecord<'a>) -> Result<Option<Target>, CodecError> {
        let direction = self
            .select(record, "Axis")
            .and_then(|axis| self.select(axis, "Direction"));
        match direction {
            Some(direction) => self.target(direction.entity.entity_id),
            None => Ok(None),
        }
    }

    fn center_line(
        &self,
        declaration: &NamedRecord<'a>,
        sketch: &SketchRecord,
    ) -> Option<SketchPick> {
        let line = self.select(declaration, "CurrentCenterLine")?;
        let (id, ..) = sketch.drawn().find(|(_, native_ref, curve)| {
            *native_ref == line.entity.id && matches!(curve, PlanarCurve::Line { .. })
        })?;
        Some(SketchPick {
            sketch: sketch.id.clone(),
            target: PickTarget::SketchEntity(id.clone()),
        })
    }

    fn path_item(&self, record: &NamedRecord<'a>) -> Option<&'r NamedRecord<'a>> {
        self.select(record, "ExtendedCenterCurve")
            .and_then(|center| self.select(center, "Item"))
    }

    fn sweep(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let path = match self.path_item(record) {
            Some(item) => self.drawn(item)?,
            None => None,
        };
        Ok(Operands {
            profile: self.profile(record, "ExtendedProfile")?,
            path,
            ..Operands::default()
        })
    }

    fn stiffener(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let thickness = self
            .parameter(record, "ThicknessValue", Domain::PositiveLength)?
            .map(|id| Thickness::Symmetric(Dimension::Parameter(id)));
        if thickness.is_some() {
            self.open.sides.push(record.object.id.clone());
        }
        Ok(Operands {
            profile: self.profile(record, "ExtendedProfile")?,
            thickness,
            ..Operands::default()
        })
    }

    fn hole(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let positions_sketch = self.selected(record, "Sketch", |sketch| self.sketch(sketch))?;
        let positions = positions_sketch.map(|sketch| sketch.id.clone());
        let (hole_section, section_sketch) = match self.select(record, "Profile") {
            Some(profile) => {
                let sketch = self.sketch(profile)?;
                let owned = sketch
                    .filter(|_| {
                        self.hole_sections.get(&profile.entity.entity_id)
                            == Some(&record.entity.entity_id)
                    })
                    .map(|sketch| sketch.id.clone());
                (owned, sketch)
            }
            None => (None, None),
        };
        let hole_direction = section_sketch
            .and_then(|sketch| sketch.frame)
            .and_then(|frame| UnitVector3::normalized(frame.u_axis))
            .map(HoleDirection::Vector)
            .or_else(|| {
                let rev = record.properties().integer("Rev")?;
                if rev != 1 && rev != -1 {
                    return None;
                }
                let sketch = positions_sketch?;
                let reversed = rev == 1;
                let resolved = sketch.frame.and_then(|frame| {
                    let normal = if reversed {
                        Vector3::new(-frame.normal.x, -frame.normal.y, -frame.normal.z)
                    } else {
                        frame.normal
                    };
                    UnitVector3::normalized(normal)
                });
                Some(HoleDirection::SketchNormal {
                    sketch: sketch.id.clone(),
                    reversed,
                    resolved,
                })
            });
        let limit = self.select(record, "StartLimit");
        let mut hole_extent = None;
        let mut hole_bottom = None;
        let mut options = Vec::new();
        if let Some(limit) = limit {
            hole_extent = self.known_end(limit)?;
            self.keep_through_next(limit, "StartLimit", &mut options);
            if hole_extent.is_none() {
                if let Some(length) = self.parameter(limit, "Length", Domain::Length)? {
                    self.open.limits.push(record.object.id.clone());
                    hole_extent = Some(End::Limit(Limit::Amount(Dimension::Parameter(length))));
                }
            }
            let bounded = matches!(
                hole_extent,
                Some(End::Limit(Limit::Next | Limit::Last) | End::Element { .. })
            );
            hole_bottom = match record.properties().integer("BottomType") {
                Some(0) if !bounded => Some(HoleBottom::Flat),
                Some(1) => {
                    let angle = self.value(limit, "BottomAngle", Domain::InteriorAngle.kind())?;
                    Some(match angle {
                        Some(angle)
                            if HoleBottom::is_flat_tip_angle(
                                degrees_to_radians(angle.stored),
                                FLAT_TIP_TOLERANCE_RAD,
                            ) =>
                        {
                            HoleBottom::Flat
                        }
                        angle => HoleBottom::DrillPoint {
                            angle: angle
                                .filter(|angle| Domain::InteriorAngle.holds(angle.stored))
                                .map(|angle| Dimension::Parameter(angle.id)),
                            depth_to: Some(DepthTo::Shoulder),
                        },
                    })
                }
                Some(2) if bounded => Some(HoleBottom::Trimmed),
                _ => None,
            };
        }
        if record.properties().integer("AnchorType") == Some(1) {
            options.push(("AnchorType".to_owned(), OptionValue::Integers(vec![1])));
        }
        let threaded = record.properties().integer("ThreadType") == Some(1);
        let thread = if threaded {
            let standard = self
                .select(record, "StandardTable")
                .and_then(|table| NonBlankString::new(stated_text(table.properties(), "comment")?));
            let spec = self.thread_spec(
                record,
                ["DiameterThread", "InternalDiameter", "Pas", "ThreadDepth"],
                standard,
                "StandardTable",
                &mut options,
            )?;
            if spec.hand.is_some() {
                self.open.threads.push(record.object.id.clone());
            }
            Some(Box::new(spec))
        } else {
            None
        };
        let hole_diameter = self.parameter(record, "Diameter", Domain::PositiveLength)?;
        let hole_recess = self.recess(record)?;
        Ok(Operands {
            hole_positions: positions,
            hole_section,
            hole_direction,
            hole_diameter,
            hole_extent,
            hole_bottom,
            hole_recess,
            thread,
            options,
            ..Operands::default()
        })
    }

    fn thread(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let mut options = self.kept(record, &["SupportDiameter", "TypeThread"])?;
        let standard = self.text(record, "StandardType");
        let spec = self.thread_spec(
            record,
            ["Diameter", "InternalDiameter", "Pitch", "Depth"],
            standard,
            "StandardType",
            &mut options,
        )?;
        let start = self.only(record, "FaceLimit")?;
        if spec.hand.is_some() {
            self.open.threads.push(record.object.id.clone());
        }
        Ok(Operands {
            faces: self.targets(record, "FaceSupport")?,
            thread: Some(Box::new(spec)),
            thread_start: start,
            options,
            ..Operands::default()
        })
    }

    fn thread_spec(
        &self,
        record: &NamedRecord<'a>,
        [major, minor, pitch, depth]: [&str; 4],
        standard: Option<NonBlankString>,
        standard_key: &str,
        options: &mut Vec<(String, OptionValue)>,
    ) -> Result<ThreadSpec, CodecError> {
        let length = |name| -> Result<Option<Value>, CodecError> {
            Ok(self
                .value(record, name, ScalarKind::Length)?
                .filter(|value| Domain::PositiveLength.holds(value.stored)))
        };
        let dimension = |value: Value| Dimension::Parameter(value.id);
        let major = length(major)?;
        let minor = length(minor)?.filter(|minor| {
            major
                .as_ref()
                .is_none_or(|major| minor.stored < major.stored)
        });
        let pitch = length(pitch)?;
        let depth = length(depth)?;
        let standard = match (standard, self.text(record, "ThreadDescription")) {
            (Some(standard), Some(size)) => Some(StandardSize::sized(standard, Some(size))),
            (standard, size) => {
                for (name, text) in [(standard_key, standard), ("ThreadDescription", size)] {
                    options.extend(text.map(|text| (name.to_owned(), OptionValue::Text(text))));
                }
                None
            }
        };
        let sense = record.properties().integer("SensThread");
        if let Some(sense) = sense.filter(|sense| *sense != 0) {
            options.push(("SensThread".to_owned(), OptionValue::Integers(vec![sense])));
        }
        Ok(ThreadSpec {
            standard,
            major_diameter: major.map(dimension),
            minor_diameter: minor.map(dimension),
            pitch: pitch.map(dimension),
            hand: (sense == Some(0)).then_some(Hand::Right),
            length: depth.map(|depth| ThreadLength::Blind(dimension(depth))),
            ..ThreadSpec::new()
        })
    }

    fn recess(&mut self, record: &NamedRecord<'a>) -> Result<Recess, CodecError> {
        let Some(stored) = self.select(record, "TypeObject") else {
            let head = match record.properties().integer("Type") {
                Some(0) => Some(HoleHead::Plain),
                Some(_) => {
                    self.open.unread_recesses.push(record.object.id.clone());
                    None
                }
                None => None,
            };
            return Ok(Recess {
                head,
                ..Recess::default()
            });
        };
        let diameter = self
            .parameter(stored, "Diameter", Domain::PositiveLength)?
            .map(Dimension::Parameter);
        let depth = self
            .parameter(stored, "Depth", Domain::PositiveLength)?
            .map(Dimension::Parameter);
        let angle = self.value(stored, "Angle", ScalarKind::Angle)?;
        let interior = angle
            .as_ref()
            .filter(|value| Domain::InteriorAngle.holds(value.stored))
            .map(|value| Dimension::Parameter(value.id.clone()));
        let mode = stored.properties().integer("Mode");
        let class = stored.class();
        let recess = match class {
            "HoleCounterBoredType" => Some(Recess {
                head: Some(HoleHead::Counterbore { diameter, depth }),
                ..Recess::default()
            }),
            "HoleCounterDrilledType" => Some(Recess {
                neck: interior.map(|angle| Cone {
                    diameter: diameter.clone(),
                    angle: Some(angle),
                    ..Cone::new()
                }),
                head: Some(HoleHead::Counterbore { diameter, depth }),
                taper: None,
            }),
            "HoleCounterSunkType" => {
                let (diameter, depth, angle) = match mode {
                    Some(0) if depth.is_some() => (None, depth, interior),
                    Some(1) if depth.is_some() => (diameter, depth, None),
                    _ => (diameter, None, interior),
                };
                Some(Recess {
                    head: Some(HoleHead::Countersink(Cone {
                        diameter,
                        depth,
                        angle,
                        ..Cone::new()
                    })),
                    ..Recess::default()
                })
            }
            "HoleTaperedType" => angle
                .as_ref()
                .and_then(|angle| SlopeAngle::new(degrees_to_radians(angle.stored / 2.0)))
                .map(|taper| Recess {
                    head: Some(HoleHead::Plain),
                    neck: None,
                    taper: Some(Dimension::Literal(taper)),
                }),
            _ => None,
        };
        let settled = matches!(class, "HoleCounterBoredType" | "HoleTaperedType")
            || (class == "HoleCounterSunkType" && matches!(mode, Some(0..=2)));
        if recess.is_none() {
            self.open.unread_recesses.push(record.object.id.clone());
        } else if !settled {
            self.open.recesses.push(record.object.id.clone());
        }
        Ok(recess.unwrap_or_default())
    }

    fn edge_sets<S>(
        &mut self,
        record: &NamedRecord<'a>,
        size: impl Fn(&mut Self, &NamedRecord<'a>) -> Result<StoredSize<S>, CodecError>,
    ) -> Result<Vec<EdgeSet<S>>, CodecError> {
        let mut sets = Vec::<(EdgeSet<S>, BTreeSet<u32>)>::new();
        let mut last = BTreeMap::new();
        let ribbons = self.records(record, "RibbonList");
        for ribbon in &ribbons {
            let stored = size(self, ribbon)?;
            let edges = self.targets(ribbon, "ObjectList")?;
            let absent = matches!(stored, StoredSize::Absent);
            let class = match ribbon.class() {
                VARIABLE_RIBBON if absent => CONSTANT_RIBBON,
                class => class,
            };
            let (size, complete) = match stored {
                StoredSize::Absent => {
                    let before = last.get(class).and_then(|&at: &usize| sets.get_mut(at));
                    if let Some((set, seen)) = before {
                        let new = edges.into_iter().filter(|edge| seen.insert(edge.entity_id));
                        set.edges.extend(new);
                        if ribbon.class() == VARIABLE_RIBBON && set.size.is_none() {
                            self.open.blend_sizes.push(ribbon.object.id.clone());
                        }
                        continue;
                    }
                    if edges.is_empty() {
                        continue;
                    }
                    (None, false)
                }
                StoredSize::Stored { size, complete } => (size, complete),
            };
            if !complete {
                self.open.blend_sizes.push(ribbon.object.id.clone());
            }
            last.insert(class, sets.len());
            let seen = edges.iter().map(|edge| edge.entity_id).collect();
            sets.push((EdgeSet { edges, size }, seen));
        }
        if sets.is_empty() && !ribbons.is_empty() {
            self.open.blend_sizes.push(record.object.id.clone());
        }
        Ok(sets.into_iter().map(|(set, _)| set).collect())
    }

    fn fillet_size(
        &mut self,
        ribbon: &NamedRecord<'a>,
    ) -> Result<StoredSize<BallRadius>, CodecError> {
        const RADII: &str = "FilletRadiusList";
        match ribbon.class() {
            CONSTANT_RIBBON if lacks(ribbon, &["Radius"]) => Ok(StoredSize::Absent),
            CONSTANT_RIBBON => {
                let size = self.parameter(ribbon, "Radius", Domain::PositiveLength)?;
                Ok(StoredSize::Stored {
                    complete: size.is_some(),
                    size: size.map(BallRadius::Constant),
                })
            }
            VARIABLE_RIBBON if lacks(ribbon, &[RADII, "Radius"]) => Ok(StoredSize::Absent),
            VARIABLE_RIBBON => {
                let mut stations = Vec::new();
                for stored in self.records(ribbon, RADII) {
                    let Some(station) = self.radius_at(stored)? else {
                        return Ok(StoredSize::UNREAD);
                    };
                    stations.push(station);
                }
                Ok(StoredSize::Stored {
                    size: (stations.len() > 1).then_some(BallRadius::Variable(stations)),
                    complete: false,
                })
            }
            _ => Ok(StoredSize::UNREAD),
        }
    }

    fn radius_at(&mut self, stored: &NamedRecord<'a>) -> Result<Option<RadiusAt>, CodecError> {
        let Some(vertex) = self.select(stored, "Vertex") else {
            return Ok(None);
        };
        let entity_id = vertex.entity.entity_id;
        let Some(point) = self.target(entity_id)? else {
            return Ok(None);
        };
        let at = match reals(vertex, ["XptOnEdge", "YptOnEdge", "ZptOnEdge"]) {
            Some([x, y, z]) => FinitePoint3::new(Point3::new(x, y, z)),
            None => self
                .places
                .of(entity_id)
                .and_then(|position| position.at.point()),
        };
        Ok(Some(RadiusAt {
            point,
            at,
            radius: self.parameter(stored, "Radius", Domain::UnsignedLength)?,
        }))
    }

    fn round(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let round = match (
            self.only(record, "Face1")?,
            self.only(record, "RemoveFace")?,
            self.only(record, "Face2")?,
        ) {
            (Some(first), Some(center), Some(second)) => Some(RoundFaces {
                first,
                center,
                second,
            }),
            _ => None,
        };
        Ok(Operands {
            round,
            ..Operands::default()
        })
    }

    fn chamfer_size(
        &self,
        ribbon: &NamedRecord<'a>,
    ) -> Result<StoredSize<ChamferSize>, CodecError> {
        if lacks(ribbon, &["Length1", "Length2", "Angle"]) {
            return Ok(StoredSize::Absent);
        }
        let first = self
            .parameter(ribbon, "Length1", Domain::PositiveLength)?
            .map(Dimension::Parameter);
        let (size, complete) = match ribbon.properties().integer("Mode").unwrap_or(1) {
            0 => {
                let second = self
                    .parameter(ribbon, "Length2", Domain::PositiveLength)?
                    .map(Dimension::Parameter);
                let complete = first.is_some() && second.is_some();
                let read = first.is_some() || second.is_some();
                (
                    read.then_some(ChamferSize::Distances { first, second }),
                    complete,
                )
            }
            1 => {
                let angle = self
                    .parameter(ribbon, "Angle", Domain::InteriorAngle)?
                    .map(Dimension::Parameter);
                let complete = first.is_some() && angle.is_some();
                let read = first.is_some() || angle.is_some();
                let size = ChamferSize::DistanceAngle {
                    distance: first,
                    angle,
                };
                (read.then_some(size), complete)
            }
            _ => (None, false),
        };
        Ok(StoredSize::Stored { size, complete })
    }

    /// `thickness`, charged with an assumed side where the record states one.
    fn assumed_side<T>(&mut self, record: &NamedRecord<'a>, thickness: Option<T>) -> Option<T> {
        if thickness.is_some() {
            self.open.sides.push(record.object.id.clone());
        }
        thickness
    }

    fn offsets(
        &self,
        record: &NamedRecord<'a>,
        outside: &str,
        inside: &str,
    ) -> Result<Option<Thickness>, CodecError> {
        let outside = self.value(record, outside, ScalarKind::Length)?;
        let inside = self.value(record, inside, ScalarKind::Length)?;
        let stored = |value: &Option<Value>| value.as_ref().map_or(0.0, |value| value.stored);
        if stored(&outside) + stored(&inside) <= 0.0 {
            return Ok(None);
        }
        Ok(Some(Thickness::Offsets {
            outside: outside.map(|value| Dimension::Parameter(value.id)),
            inside: inside.map(|value| Dimension::Parameter(value.id)),
        }))
    }

    fn draft(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let angle = self
            .parameter(record, "Angle", Domain::SlopeAngle)?
            .map(Dimension::Parameter);
        let pull = self.select(record, "PullDir").and_then(|pull| {
            let [x, y, z] = reals(pull, ["XVector", "YVector", "ZVector"])?;
            UnitVector3::normalized(Vector3::new(x, y, z))
        });
        let properties = record.properties();
        let one_sided = DRAFT_VARIANTS
            .iter()
            .all(|name| properties.integer(name).is_none_or(|value| value == 0));
        if angle.is_some() && !(one_sided && pull.is_some()) {
            self.open.senses.push(record.object.id.clone());
        }
        Ok(Operands {
            faces: self.targets(record, "SupportToDraft")?,
            slope: Some(Slope {
                angle,
                pull,
                neutral: self.only(record, "Neutral")?,
            }),
            ..Operands::default()
        })
    }

    fn seeds(&self, record: &NamedRecord<'a>) -> Result<Vec<Target>, CodecError> {
        let mut seeds = self.targets(record, "ListSpec")?;
        if let Some(item) = self.only(record, "Item")? {
            if !seeds.contains(&item) {
                seeds.push(item);
            }
        }
        Ok(seeds)
    }

    fn seed(&self, record: &NamedRecord<'a>, name: &str) -> Option<Dimension<u32>> {
        let position = self.select(record, name)?.value()?.integer()?;
        u32::try_from(position)
            .ok()?
            .checked_sub(1)
            .filter(|steps| *steps != 0)
            .map(Dimension::Literal)
    }

    fn steps<Q>(
        &self,
        record: &NamedRecord<'a>,
        [count, step, position]: [&str; 3],
        kind: ScalarKind,
    ) -> Result<PatternRun<Q>, CodecError> {
        Ok(PatternRun {
            spacing: Spacing::Pitch {
                count: self
                    .parameter(record, count, Domain::Count)?
                    .map(Dimension::Parameter),
                pitch: self
                    .value(record, step, kind)?
                    .map(|value| Dimension::Parameter(value.id)),
            },
            sides: None,
            seed: self.seed(record, position),
            increments: Vec::new(),
        })
    }

    fn directed(
        &self,
        record: &NamedRecord<'a>,
        line: &str,
        fields: [&str; 3],
    ) -> Result<Option<DirectedRun>, CodecError> {
        let Some(direction) = self.only(record, line)? else {
            return Ok(None);
        };
        Ok(Some(DirectedRun {
            direction,
            measured: None,
            run: self.steps(record, fields, ScalarKind::Length)?,
        }))
    }

    fn switches(record: &NamedRecord<'a>, names: &[&str]) -> Vec<(String, OptionValue)> {
        let properties = record.properties();
        names
            .iter()
            .filter_map(|name| {
                let values = properties.integers(name)?;
                Some(((*name).to_owned(), OptionValue::Integers(values)))
            })
            .collect()
    }

    fn pattern(&self, record: &NamedRecord<'a>, layout: Layout) -> Result<Operands, CodecError> {
        Ok(Operands {
            pattern: Some(Box::new(PatternOperands {
                seeds: self.seeds(record)?,
                layout,
            })),
            options: Self::switches(record, &["Sens1", "Sens2", "AxialSens"]),
            ..Operands::default()
        })
    }

    fn points(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let mut points = self.targets(record, "VertexList")?;
        if points.is_empty() {
            points = self.targets(record, "ListSpec")?;
            if points.is_empty() {
                return Ok(Operands::default());
            }
            let readings = &mut self.open.surface_readings;
            readings.push(record.object.id.clone());
        }
        Ok(Operands {
            pattern: Some(Box::new(PatternOperands {
                seeds: self.only(record, "Item")?.into_iter().collect(),
                layout: Layout::Points {
                    points,
                    anchor: self.only(record, "AnchorPoint")?,
                },
            })),
            options: Self::switches(record, &["InstanceNumberList"]),
            ..Operands::default()
        })
    }

    fn rectangular(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let first = self.directed(record, "Line1", ["Nb1", "Step1", "i"])?;
        let second = self.directed(record, "Line2", ["Nb2", "Step2", "j"])?;
        let (first, second) = match (first, second) {
            (Some(first), second) => (first, second),
            (None, Some(second)) => (second, None),
            (None, None) => return Ok(Operands::default()),
        };
        self.open.senses.push(record.object.id.clone());
        self.pattern(record, Layout::Rectangular { first, second })
    }

    /// Whether the angular copies divide a full turn, so that both senses give
    /// the same copies.
    fn full_turn(&self, record: &NamedRecord<'a>) -> Result<bool, CodecError> {
        let count = self.value(record, "AngularNumber", ScalarKind::Integer)?;
        let step = self.value(record, "AngularStep", ScalarKind::Angle)?;
        Ok(count.zip(step).is_some_and(|(count, step)| {
            ((count.stored * step.stored).abs() - FULL_TURN_DEGREES).abs() <= FULL_TURN_EPS
        }))
    }

    fn circular(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let Some(axis) = self.only(record, "Direction")? else {
            return Ok(Operands::default());
        };
        let mut angular = self.steps::<Angle>(
            record,
            ["AngularNumber", "AngularStep", "AngularPosition"],
            ScalarKind::Angle,
        )?;
        if record.properties().integer("CompleteCrown") == Some(1) {
            angular.spacing = Spacing::Fit {
                count: self
                    .parameter(record, "AngularNumber", Domain::Count)?
                    .map(Dimension::Parameter),
            };
        } else if !self.full_turn(record)? {
            self.open.senses.push(record.object.id.clone());
        }
        let radial = self.steps::<Length>(
            record,
            ["RadialNumber", "RadialStep", "RadialPosition"],
            ScalarKind::Length,
        )?;
        self.pattern(
            record,
            Layout::Circular {
                axis,
                angular,
                radial,
            },
        )
    }

    fn mirror(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        match self.only(record, "SymPlane")? {
            Some(plane) => self.pattern(record, Layout::Mirror { plane }),
            None => Ok(Operands::default()),
        }
    }
}

fn reals(record: &NamedRecord<'_>, names: [&str; 3]) -> Option<[f64; 3]> {
    let mut reals = [0.0; 3];
    for (real, name) in reals.iter_mut().zip(names) {
        match record.properties().reals(name)?.as_slice() {
            [value] => *real = *value,
            _ => return None,
        }
    }
    Some(reals)
}

fn vector(record: &NamedRecord<'_>) -> Option<[FiniteReal; 3]> {
    let [x, y, z] = reals(record, ["DX", "DY", "DZ"])?.map(FiniteReal::new);
    Some([x?, y?, z?])
        .filter(|components| components.iter().any(|component| component.get() != 0.0))
}

fn explicit_axis(record: &NamedRecord<'_>) -> Option<PrincipalEntity> {
    if record.class() != "GSMAxisExplicit" {
        return None;
    }
    match record.properties().integer("AxisReferenceNumber")? {
        1 => Some(PrincipalEntity::XAxis),
        2 => Some(PrincipalEntity::YAxis),
        3 => Some(PrincipalEntity::ZAxis),
        _ => None,
    }
}

pub(super) fn value(record: &NamedRecord<'_>) -> Result<Option<Value>, CodecError> {
    let (Some(kind), Some(suffix)) = (scalar_kind(record), record.value()) else {
        return Ok(None);
    };
    let stored = match kind {
        ScalarKind::Integer => suffix.integer().map(f64::from),
        ScalarKind::Length | ScalarKind::Angle | ScalarKind::Real => suffix.real(),
    };
    let Some(stored) = stored else {
        return Ok(None);
    };
    Ok(Some(Value {
        id: neutral_parameter_id(&record.entity.id)?,
        kind,
        stored,
    }))
}

#[cfg(test)]
mod tests;
