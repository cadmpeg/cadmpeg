// SPDX-License-Identifier: Apache-2.0
//! Operands of compact features (§7.3.3): the records that a feature's named
//! fields select, and the values that those records store.

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
use cadmpeg_core::text::NonBlankString;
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
use cadmpeg_ir::scalar::{Angle, FiniteReal, InteriorAngle, Length, PositiveLength, SlopeAngle};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::classes;
use super::dimensions::{degrees_to_radians, feature_id, parameter_id, scalar_kind, Found};
use super::names::Names;
use super::placements::{principal_plane, Placements};
use crate::loss::{identity_statement, CatiaLossCode};
use crate::native::display::stated_text;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::named_value::StoredValue;
use crate::operation::shape::{Heading, OptionValue};
use crate::operation::{
    forward, BallRadius, DatumKind, DirectedRun, Drawn, EdgeSet, End, Ends, HoleDirection, Layout,
    Operands, Operation, OwnedScalar, PatternOperands, RadiusAt, Recess, RoundFaces, ScalarKind,
    Selected, SketchPick, Slope, Target,
};
use crate::sketch::record::SketchRecord;

mod shapes;
mod sheet_metal;

/// The class of a record that selects a curve of a sketch.
const SKETCH_CURVE: &str = "FeatureWIREREDGE";

const CONSTANT_RIBBON: &str = "CstEdgeRibbon";
const VARIABLE_RIBBON: &str = "VarEdgeRibbon";

/// The records that hold values for the feature that selects them.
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
/// The class of the record that holds the plane and the axes of a sketch.
const SKETCH_SUPPORT: &str = "SketchSupport";

/// The kinds of a limit that ends at its stored length.
const LENGTH_LIMITS: [i32; 2] = [0, 1];
/// The kinds of a limit that ends at the next face of the body.
const NEXT_LIMITS: [i32; 2] = [2, 6];
/// The kind of a limit that ends at the last material.
const LAST_LIMIT: i32 = 3;
/// The kinds of a limit that ends at the element that `Init` selects.
const ELEMENT_LIMITS: [i32; 2] = [4, 5];
const FULL_TURN_DEGREES: f64 = 360.0;
/// A stored turn within this of one full turn is a full turn.
const FULL_TURN_EPS: f64 = 1.0e-9;

/// The records of operand lists that the features of a graph of any size can
/// read. Features can share a list.
const LISTED_READS_FLOOR: usize = 1 << 12;
/// The further reads for each record of the graph.
// resource-cap: MAX_LISTED_READS_PER_RECORD = 4
const MAX_LISTED_READS_PER_RECORD: usize = 64;

/// The operand readings that a part leaves open, by loss code.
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
    /// Datums and lines whose definition or position has an assumed reading.
    pub(super) definitions: Vec<String>,
    /// Datums and lines without a position.
    pub(super) unplaced: Vec<String>,
    surface_sides: Vec<String>,
    surface_readings: Vec<String>,
    /// Feature records that take every contour of their profile sketch.
    profiles: Vec<String>,
    /// Feature records whose stored `Profile` or `ExtendedProfile` field gives
    /// no profile.
    unread_profiles: Vec<String>,
    /// Features whose profile member and body disagree on the sketch.
    profile_identities: Vec<String>,
    sheet_readings: Vec<String>,
    /// Selected records that stand for an element of another document.
    external: BTreeSet<String>,
}

impl Open {
    fn marks(&self) -> [usize; 18] {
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
            profiles,
            unread_profiles,
            sheet_readings,
            profile_identities,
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
            profiles.len(),
            unread_profiles.len(),
            sheet_readings.len(),
            profile_identities.len(),
        ]
    }

    fn truncate(&mut self, marks: [usize; 18]) {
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
            profiles,
            unread_profiles,
            sheet_readings,
            profile_identities,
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
        profiles.truncate(marks[14]);
        unread_profiles.truncate(marks[15]);
        sheet_readings.truncate(marks[16]);
        profile_identities.truncate(marks[17]);
    }

    pub(super) fn push_to(self, losses: &mut Vec<LossNote>) {
        for (features, code, statement) in [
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
                "hole(s) are stated with an assumed recess that no section profile confirms (countersink modes zero and two are settled)",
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
                self.profiles,
                CatiaLossCode::DesignProfileContoursAssumed,
                "feature(s) take their whole profile sketch; the contours of the sketch that each uses are not read",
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
                    identity_statement(&features),
                )));
            }
        }
    }
}

/// One stored value of a record that an operand selects.
pub(super) struct Value {
    pub(super) id: ParameterId,
    pub(super) kind: ScalarKind,
    pub(super) stored: f64,
}

/// The size that a ribbon states.
enum StoredSize<S> {
    /// The ribbon has no size field.
    Absent,
    /// The part of the size that has a reading, and whether that is all of it.
    Stored { size: Option<S>, complete: bool },
}

impl<S> StoredSize<S> {
    const UNREAD: Self = Self::Stored {
        size: None,
        complete: false,
    };
}

/// One end of a turn.
struct TurnEnd {
    limit: Limit<Angle>,
    /// The stored angle, where it has a reading.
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

/// Whether `record` holds none of the fields `names`.
fn lacks(record: &NamedRecord<'_>, names: &[&str]) -> bool {
    let fields = record.fields();
    fields.is_complete() && !names.iter().any(|name| fields.contains(name))
}

/// The persistent identities that the bodies state for their members.
#[derive(Default)]
pub(super) struct BodyIdentities {
    /// The body that lists each feature, by entity.
    bodies: HashMap<u32, u32>,
    /// The nonzero identity of each member, by body and member entity.
    members: HashMap<(u32, u32), u32>,
}

impl BodyIdentities {
    /// Add the body `body`, which lists `features` and whose list stores
    /// `members` as entities with their identities.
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

    /// The identity that the body of `feature` states for `member`.
    fn of(&self, feature: u32, member: u32) -> Option<u32> {
        let body = *self.bodies.get(&feature)?;
        self.members.get(&(body, member)).copied()
    }
}

/// What the profile record of a feature lists.
enum Listed<'r, 'a> {
    /// The one element.
    Element(&'r NamedRecord<'a>),
    /// A sketch for which the `Profile` record and the body state different
    /// persistent identities.
    Mismatch {
        profile: &'r NamedRecord<'a>,
        sketch: &'r SketchId,
        member: u32,
        body: u32,
    },
}

/// Reads the operands of the features of one object graph.
pub(super) struct Reader<'r, 'a> {
    pub(super) ctx: &'r DecodeContext<'r>,
    pub(super) named: &'r NamedRecords<'a>,
    pub(super) graph: &'a str,
    pub(super) graph_offset: u64,
    /// The definition that holds the part's design.
    pub(super) scope: &'r ProductDefinitionId,
    /// The sketches of the graph, by the feature that owns them.
    pub(super) sketches: &'r BTreeMap<&'r FeatureId, &'r SketchRecord>,
    /// Internal section sketches owned by listed holes (section entity to hole
    /// entity).
    pub(super) hole_sections: &'r HashMap<u32, u32>,
    pub(super) identities: BodyIdentities,
    pub(super) curves: SketchCurves<'r>,
    /// The reads of listed operand records that are left.
    pub(super) reads: WorkBudget,
    /// Whether the current feature hit a refusal from `reads`.
    pub(super) read_refused: Cell<bool>,
    /// The value records that a feature owns. The first feature that reaches
    /// a value owns it.
    pub(super) reached: BTreeSet<u32>,
    /// The operand records whose values a feature owns.
    pub(super) entered: BTreeSet<u32>,
    /// What each element that a transform refers to is.
    pub(super) elements: BTreeMap<u32, Option<shapes::Element>>,
    /// The positions of the graph's datums and lines.
    pub(super) places: Placements<'r, 'a>,
    pub(super) open: Open,
    pub(super) names: Names<'r, 'a>,
}

/// The curves of sketches by their entities, each with its sketch.
pub(super) type SketchCurves<'r> =
    BTreeMap<&'r SketchEntityId, (&'r SketchRecord, &'r PlanarCurve)>;

/// The curves of `sketches`.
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

/// Whether `operation` takes no result state of a solid or surface body.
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

/// The reads of listed operand records in a graph of `records` records.
pub(super) fn listed_reads(records: usize) -> WorkBudget {
    WorkBudget::new(
        records
            .checked_mul(MAX_LISTED_READS_PER_RECORD)
            .and_then(|reads| reads.checked_add(LISTED_READS_FLOOR))
            .unwrap_or(records),
    )
}

/// The values that the reading of one feature reaches.
type Values = Vec<Found>;

impl<'r, 'a> Reader<'r, 'a> {
    /// Charge one listed operand read, recording if this feature hit the cap.
    pub(super) fn charge_read(&self) -> bool {
        if self.reads.charge() {
            true
        } else {
            self.read_refused.set(true);
            false
        }
    }

    /// The operands of the feature `entity_id` and the values it owns.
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
        let marks = self.open.marks();
        let mut operands = self.stored(record, class)?;
        if self.read_refused.get() {
            self.open.truncate(marks);
            self.open.unread.push(record.object.id.clone());
            return Ok((Operands::default(), values));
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
        if let Some(sketch) = self.withheld(record, class)? {
            self.withhold(record, &sketch, &mut operands)?;
        }
        if operands.offset.is_some() {
            self.open.sides.push(record.object.id.clone());
        }
        Ok((operands, values))
    }

    /// The sketch of the profile of `record`, a feature of class `class`, for
    /// which the profile record and the body state different persistent
    /// identities.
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

    /// Leave each pick of `sketch`, or of a part of it, that the feature
    /// `record` makes with the record that it selects.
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

    /// The operands that `record` stores for a feature of class `class`.
    fn stored(&mut self, record: &NamedRecord<'a>, class: &str) -> Result<Operands, CodecError> {
        Ok(match class {
            "Pad" | "Pocket" => self.extrude(record)?,
            "Shaft" | "Groove" => self.revolve(record)?,
            "Rib" | "Slot" => self.sweep(record)?,
            "Stiffener" => self.stiffener(record)?,
            "Hole" | "CATSm_Hole3D" => self.hole(record)?,
            "EdgeFillet" => self.fillet(record)?,
            "TritangentFillet" => self.round(record)?,
            "Chamfer" => self.chamfer(record)?,
            "Shell" => self.shell(record)?,
            "Draft" => self.draft(record)?,
            "ThickSurface" => self.thick_surface(record)?,
            "Thickness" => Operands {
                offset: self.length(record, "Thickness")?,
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

    /// Own each value that the feature `record` selects, and each value of the
    /// operand records that it selects. The first feature that reaches an
    /// operand record owns its values.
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

    /// Own the value of `record` where no earlier feature owns it.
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

    /// The one entity that field `name` selects, alone or in a list.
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

    /// The records that field `name` selects, in stored order.
    fn records(&self, record: &NamedRecord<'a>, name: &str) -> Vec<&'r NamedRecord<'a>> {
        record
            .fields()
            .entities(name)
            .iter()
            .take_while(|_| self.charge_read())
            .filter_map(|&entity_id| self.named.record(self.graph, entity_id))
            .collect()
    }

    /// The text that field `name` selects, where it is not blank.
    fn text(&self, record: &NamedRecord<'a>, name: &str) -> Option<NonBlankString> {
        match self.select(record, name)?.value()?.value {
            StoredValue::Text(text) => NonBlankString::new(text),
            _ => None,
        }
    }

    /// The value of kind `kind` that field `name` selects.
    fn value(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        kind: ScalarKind,
    ) -> Result<Option<Value>, CodecError> {
        let Some(target) = self.select(record, name) else {
            return Ok(None);
        };
        Ok(value(target)?.filter(|value| value.kind == kind))
    }

    fn length(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<ParameterId>, CodecError> {
        Ok(self
            .value(record, name, ScalarKind::Length)?
            .map(|value| value.id))
    }

    fn positive(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<ParameterId>, CodecError> {
        Ok(self
            .value(record, name, ScalarKind::Length)?
            .filter(|value| PositiveLength::new(value.stored).is_some())
            .map(|value| value.id))
    }

    /// The value of field `name` where it is not negative.
    fn unsigned(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
        kind: ScalarKind,
    ) -> Result<Option<ParameterId>, CodecError> {
        Ok(self
            .value(record, name, kind)?
            .filter(|value| value.stored >= 0.0)
            .map(|value| value.id))
    }

    /// The angle between zero and a half turn that field `name` selects.
    fn interior(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Dimension<InteriorAngle>>, CodecError> {
        Ok(self
            .value(record, name, ScalarKind::Angle)?
            .filter(|value| InteriorAngle::new(degrees_to_radians(value.stored)).is_some())
            .map(|value| Dimension::Parameter(value.id)))
    }

    /// The class and the number of the kind record that `Type` selects.
    fn kind(&self, record: &NamedRecord<'a>) -> Option<(&'a str, i32)> {
        let kind = self.select(record, "Type")?;
        Some((kind.class(), kind.value()?.integer()?))
    }

    pub(super) fn target(&self, entity_id: u32) -> Result<Option<Target>, CodecError> {
        let Some(record) = self.named.record(self.graph, entity_id) else {
            return Ok(None);
        };
        let feature = feature_id(self.graph_offset, entity_id)?;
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

    /// The axis or the plane of a sketch that `record` is.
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

    /// Whether the record `entity_id` stands for an element of another
    /// document.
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

    /// The records that field `name` selects, each one time.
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
                targets.extend(self.target(entity_id)?);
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

    /// `SplitType` zero keeps the side that the normal of the tool points to.
    fn split(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let mut operands = self.tool(record, "SplitPlane")?;
        if operands.tool.is_some() {
            operands.kept_against = switch(record, "SplitType");
        }
        if operands.kept_against.is_some() {
            self.open.surface_sides.push(record.object.id.clone());
        }
        Ok(operands)
    }

    /// The feature whose solid a Boolean absorbs. A body that it absorbs is no
    /// operand of the record: the feature tree gives it.
    fn feature_tool(&self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let selected = self.select(record, "ToolList");
        if selected.is_none_or(|tool| !classes::BODY_FEATURES.contains(&tool.class())) {
            return Ok(Operands::default());
        }
        self.tool(record, "ToolList")
    }

    /// The sketch that `record` is.
    pub(super) fn sketch(
        &self,
        record: &NamedRecord<'a>,
    ) -> Result<Option<&'r SketchRecord>, CodecError> {
        let feature = feature_id(self.graph_offset, record.entity.entity_id)?;
        Ok(self.sketches.get(&feature).copied())
    }

    /// The one record that the profile record of field `name` lists.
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

    /// `record` as a sketch, a curve of a sketch, or another element.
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

    /// The section that the profile record of field `name` lists.
    fn profile(
        &mut self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Drawn>, CodecError> {
        let drawn = match self.listed(record, name)? {
            Some(Listed::Element(listed)) => self.drawn(listed)?,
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
        if matches!(
            &drawn,
            Some(Drawn::Sketch(pick)) if matches!(pick.target, PickTarget::Sketch(_))
        ) {
            self.open.profiles.push(record.object.id.clone());
        }
        Ok(drawn)
    }

    fn extrude(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let end = self.end(record, "EndLimit")?;
        let start = self.end(record, "StartLimit")?;
        let lengths = self
            .limit_length(record, "StartLimit")?
            .zip(self.limit_length(record, "EndLimit")?);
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
            ..Operands::default()
        })
    }

    /// The wall of a thin feature, which the property `Thin` one marks.
    /// `NeutralFiber` one centers the wall on the profile.
    fn wall(&mut self, record: &NamedRecord<'a>) -> Result<Option<Thickness>, CodecError> {
        let properties = record.properties();
        if properties.integer("Thin") != Some(1) {
            return Ok(None);
        }
        if properties.integer("NeutralFiber") != Some(1) {
            return self.offsets(record, "ThickThin2", "ThickThin1");
        }
        let thickness = self.positive(record, "ThickThin1")?;
        if thickness.is_some() {
            self.open.sides.push(record.object.id.clone());
        }
        Ok(thickness.map(|id| Thickness::Symmetric(Dimension::Parameter(id))))
    }

    /// The stored length of the limit that field `role` selects.
    fn limit_length(
        &self,
        record: &NamedRecord<'a>,
        role: &str,
    ) -> Result<Option<f64>, CodecError> {
        let Some(limit) = self.select(record, role) else {
            return Ok(None);
        };
        Ok(self
            .value(limit, "Length", ScalarKind::Length)?
            .map(|length| length.stored))
    }

    /// The direction of an extrude and whether the property `Rev` reverses it.
    /// The profile of the feature gives its normal.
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
        let reversed = switch(direction, "Rev");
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
        if along.is_some() {
            self.open.senses.push(record.object.id.clone());
        }
        Ok((along, reversed))
    }

    /// The start and the end of the feature `record`, where one of them is
    /// stated. The other one is then `unread`.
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

    /// The limit of the feature `record` that has no reading, by its stored
    /// kind.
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

    /// The end that `limit` states for the feature `record`. `None` for a kind
    /// without a reading.
    fn known_end(&mut self, limit: &NamedRecord<'a>) -> Result<Option<End>, CodecError> {
        let Some((_, number)) = self.kind(limit) else {
            return Ok(None);
        };
        if LENGTH_LIMITS.contains(&number) {
            return Ok(self
                .length(limit, "Length")?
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
        let offset = self
            .value(limit, "OffsetFromSurface", ScalarKind::Length)?
            .filter(|offset| offset.stored != 0.0)
            .map(|offset| offset.id);
        Ok(Some(End::Element { target, offset }))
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

    /// The turn between two ends. The sense of a partial turn is assumed.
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

    /// The end of a turn at the angle of field `angle`, or at the length of
    /// the limit that field `limit` selects.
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

    /// The axis of a revolve: the center line of its sketch, or the sketch
    /// line or the axis of its sketch that the feature selects.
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

    /// The center line of `sketch`, or its axis that the record `axis` selects.
    fn sketch_axis(
        &self,
        axis: Option<&NamedRecord<'a>>,
        declaration: &NamedRecord<'a>,
        sketch: &SketchRecord,
    ) -> Option<SketchPick> {
        // An axis record without a direction selects no axis.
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

    /// The sketch curve `id`, where `admits` holds for it.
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

    /// The element that gives the axis of a revolve, where it is no part of a
    /// sketch.
    fn axis_record(&self, record: &NamedRecord<'a>) -> Result<Option<Target>, CodecError> {
        let direction = self
            .select(record, "Axis")
            .and_then(|axis| self.select(axis, "Direction"));
        match direction {
            Some(direction) => self.target(direction.entity.entity_id),
            None => Ok(None),
        }
    }

    /// The center line of `sketch`, whose record is `declaration`.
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

    /// The record that the path of the sweep `record` selects.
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
            .positive(record, "ThicknessValue")?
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
        let positions_sketch = match self.select(record, "Sketch") {
            Some(sketch) => self.sketch(sketch)?,
            None => None,
        };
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
        if let Some(limit) = limit {
            hole_extent = self.known_end(limit)?;
            if hole_extent.is_none() {
                if let Some(length) = self.length(limit, "Length")? {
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
                Some(1) => Some(HoleBottom::DrillPoint {
                    angle: self.interior(limit, "BottomAngle")?,
                    depth_to: Some(DepthTo::Shoulder),
                }),
                Some(2) if bounded => Some(HoleBottom::Trimmed),
                _ => None,
            };
        }
        let mut options = Vec::new();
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
        let bore_diameter = self
            .value(record, "Diameter", ScalarKind::Length)?
            .filter(|value| PositiveLength::new(value.stored).is_some());
        let hole_recess = self.recess(
            record,
            section_sketch,
            bore_diameter.as_ref().map(|value| value.stored),
        )?;
        Ok(Operands {
            hole_positions: positions,
            hole_section,
            hole_direction,
            hole_diameter: bore_diameter.map(|value| value.id),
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

    /// The thread whose major diameter, minor diameter, pitch, and length the
    /// four fields select. A minor diameter that is not less than the major
    /// one is not current. A name of a standard without a size, or a size
    /// without a standard, is no designation and becomes an option.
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
                .filter(|value| PositiveLength::new(value.stored).is_some()))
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
            (Some(standard), Some(size)) => Some(StandardSize {
                standard,
                kind: None,
                size: Some(Dimension::Literal(size)),
                class: None,
            }),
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
            pitch_diameter: None,
            pitch: pitch.map(dimension),
            hand: (sense == Some(0)).then_some(Hand::Right),
            length: depth.map(|depth| ThreadLength::Blind(dimension(depth))),
            modeled: None,
        })
    }

    /// The `Mode` of a countersink tells its two current values. Mode zero is
    /// the depth and the angle, one the depth and the diameter, and two the
    /// diameter and the angle. A counterdrill is a counterbore with a cone from
    /// its wall to the bore.
    fn recess(
        &mut self,
        record: &NamedRecord<'a>,
        section: Option<&SketchRecord>,
        bore_diameter: Option<f64>,
    ) -> Result<Recess, CodecError> {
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
        let diameter_value = self
            .value(stored, "Diameter", ScalarKind::Length)?
            .filter(|value| PositiveLength::new(value.stored).is_some());
        let depth_value = self
            .value(stored, "Depth", ScalarKind::Length)?
            .filter(|value| PositiveLength::new(value.stored).is_some());
        let angle_value = self.value(stored, "Angle", ScalarKind::Angle)?;
        let diameter = diameter_value
            .as_ref()
            .map(|value| Dimension::Parameter(value.id.clone()));
        let depth = depth_value
            .as_ref()
            .map(|value| Dimension::Parameter(value.id.clone()));
        let interior = angle_value
            .as_ref()
            .filter(|value| InteriorAngle::new(degrees_to_radians(value.stored)).is_some())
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
                    depth: None,
                    angle: Some(angle),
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
                    })),
                    ..Recess::default()
                })
            }
            "HoleTaperedType" => angle_value
                .as_ref()
                .and_then(|angle| SlopeAngle::new(degrees_to_radians(angle.stored / 2.0)))
                .map(|taper| Recess {
                    head: Some(HoleHead::Plain),
                    neck: None,
                    taper: Some(Dimension::Literal(taper)),
                }),
            _ => None,
        };
        let confirmed = section.is_some_and(|section| {
            section_confirms_recess(
                section,
                class,
                mode,
                diameter_value.as_ref().map(|value| value.stored),
                depth_value.as_ref().map(|value| value.stored),
                angle_value.as_ref().map(|value| value.stored),
                bore_diameter,
            )
        });
        let settled = confirmed || (class == "HoleCounterSunkType" && matches!(mode, Some(0 | 2)));
        if recess.is_none() {
            self.open.unread_recesses.push(record.object.id.clone());
        } else if !settled {
            self.open.recesses.push(record.object.id.clone());
        }
        Ok(recess.unwrap_or_default())
    }

    /// The edge sets of the ribbons of `record`. A ribbon without a size field
    /// has the size of the last ribbon of its class with one, and a variable
    /// ribbon that of the last constant one.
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
                        if ribbon.class() == VARIABLE_RIBBON {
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

    fn fillet(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        Ok(Operands {
            fillets: self.edge_sets(record, Self::fillet_size)?,
            ..Operands::default()
        })
    }

    fn fillet_size(
        &mut self,
        ribbon: &NamedRecord<'a>,
    ) -> Result<StoredSize<BallRadius>, CodecError> {
        const RADII: &str = "FilletRadiusList";
        match ribbon.class() {
            CONSTANT_RIBBON if lacks(ribbon, &["Radius"]) => Ok(StoredSize::Absent),
            CONSTANT_RIBBON => {
                let size = self.positive(ribbon, "Radius")?;
                Ok(StoredSize::Stored {
                    complete: size.is_some(),
                    size: size.map(BallRadius::Constant),
                })
            }
            VARIABLE_RIBBON if lacks(ribbon, &[RADII]) => Ok(StoredSize::Absent),
            VARIABLE_RIBBON => {
                let mut stations = Vec::new();
                for stored in self.records(ribbon, RADII) {
                    let Some(station) = self.radius_at(stored)? else {
                        return Ok(StoredSize::UNREAD);
                    };
                    stations.push(station);
                }
                // The law between the points has no reading.
                Ok(StoredSize::Stored {
                    size: (stations.len() > 1).then_some(BallRadius::Variable(stations)),
                    complete: false,
                })
            }
            _ => Ok(StoredSize::UNREAD),
        }
    }

    /// The radius of `stored` at its point: a point on an edge, which stores
    /// its position, or a point feature.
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
            radius: self.unsigned(stored, "Radius", ScalarKind::Length)?,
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

    fn chamfer(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        Ok(Operands {
            chamfers: self.edge_sets(record, |reader, ribbon| reader.chamfer_size(ribbon))?,
            ..Operands::default()
        })
    }

    /// `Mode` 0 is two lengths. `Mode` 1, the default, is a length and an
    /// angle.
    fn chamfer_size(
        &self,
        ribbon: &NamedRecord<'a>,
    ) -> Result<StoredSize<ChamferSize>, CodecError> {
        if lacks(ribbon, &["Length1", "Length2", "Angle"]) {
            return Ok(StoredSize::Absent);
        }
        let first = self.positive(ribbon, "Length1")?.map(Dimension::Parameter);
        let (size, complete) = match ribbon.properties().integer("Mode").unwrap_or(1) {
            0 => {
                let second = self.positive(ribbon, "Length2")?.map(Dimension::Parameter);
                let complete = first.is_some() && second.is_some();
                let read = first.is_some() || second.is_some();
                (
                    read.then_some(ChamferSize::Distances { first, second }),
                    complete,
                )
            }
            1 => {
                let angle = self.interior(ribbon, "Angle")?;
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

    /// The two offsets of a wall, where their sum is a thickness.
    fn offsets(
        &mut self,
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
        self.open.sides.push(record.object.id.clone());
        Ok(Some(Thickness::Offsets {
            outside: outside.map(|value| Dimension::Parameter(value.id)),
            inside: inside.map(|value| Dimension::Parameter(value.id)),
        }))
    }

    fn shell(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        Ok(Operands {
            thickness: self.offsets(record, "ExtOffset", "IntOffset")?,
            faces: self.targets(record, "FaceList")?,
            ..Operands::default()
        })
    }

    fn thick_surface(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        Ok(Operands {
            thickness: self.offsets(record, "TopOffset", "BotOffset")?,
            tool: self.only(record, "Surface")?,
            ..Operands::default()
        })
    }

    fn draft(&mut self, record: &NamedRecord<'a>) -> Result<Operands, CodecError> {
        let angle = self
            .value(record, "Angle", ScalarKind::Angle)?
            .filter(|value| SlopeAngle::new(degrees_to_radians(value.stored)).is_some())
            .map(|value| Dimension::Parameter(value.id));
        if angle.is_some() {
            self.open.senses.push(record.object.id.clone());
        }
        let pull = self.select(record, "PullDir").and_then(|pull| {
            let [x, y, z] = reals(pull, ["XVector", "YVector", "ZVector"])?;
            UnitVector3::normalized(Vector3::new(x, y, z))
        });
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

    /// The features that a pattern repeats: its list, and its item where the
    /// list does not hold it.
    fn seeds(&self, record: &NamedRecord<'a>) -> Result<Vec<Target>, CodecError> {
        let mut seeds = self.targets(record, "ListSpec")?;
        if let Some(item) = self.only(record, "Item")? {
            if !seeds.contains(&item) {
                seeds.push(item);
            }
        }
        Ok(seeds)
    }

    /// The integer that field `name` selects.
    fn count(
        &self,
        record: &NamedRecord<'a>,
        name: &str,
    ) -> Result<Option<Dimension<u32>>, CodecError> {
        Ok(self
            .value(record, name, ScalarKind::Integer)?
            .filter(|value| value.stored >= 1.0)
            .map(|value| Dimension::Parameter(value.id)))
    }

    /// The seed's step count from the first instance. The stored position
    /// starts at one, and position one states none.
    fn seed(&self, record: &NamedRecord<'a>, name: &str) -> Option<Dimension<u32>> {
        let position = self.select(record, name)?.value()?.integer()?;
        u32::try_from(position)
            .ok()?
            .checked_sub(1)
            .filter(|steps| *steps != 0)
            .map(Dimension::Literal)
    }

    /// The equal steps of the count, the step, and the seed position that
    /// three fields select.
    fn steps<Q>(
        &self,
        record: &NamedRecord<'a>,
        [count, step, position]: [&str; 3],
        kind: ScalarKind,
    ) -> Result<PatternRun<Q>, CodecError> {
        Ok(PatternRun {
            spacing: Spacing::Pitch {
                count: self.count(record, count)?,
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
            run: self.steps(record, fields, ScalarKind::Length)?,
        }))
    }

    /// The stored switches `names` of a pattern.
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

    /// `VertexList` names the point of each instance but the seed. Without it,
    /// `ListSpec` selects the points, or the sketch that has them.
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

    /// A rectangular pattern has a run for each direction that it selects.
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

    /// A complete crown divides one turn by its count.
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
                count: self.count(record, "AngularNumber")?,
            };
        } else {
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

/// Whether the lines of a hole's section sketch (axial `u`, radial `v`)
/// confirm the stored values of its recess.
fn section_confirms_recess(
    section: &SketchRecord,
    class: &str,
    mode: Option<i32>,
    diameter: Option<f64>,
    depth: Option<f64>,
    angle: Option<f64>,
    bore_diameter: Option<f64>,
) -> bool {
    const LINEAR_EPS: f64 = 1.0e-3;
    const ANGLE_EPS_DEG: f64 = 1.0e-2;
    let lines = section.curves.iter().filter_map(|curve| match curve.curve {
        PlanarCurve::Line { start, end } => {
            let (start, end) = (start.get(), end.get());
            Some(((start.u, start.v), (end.u, end.v)))
        }
        _ => None,
    });
    let mut axial = false;
    let mut cone = false;
    for ((u0, v0), (u1, v1)) in lines {
        let du = (u1 - u0).abs();
        let dv = (v1 - v0).abs();
        let is_axial = dv <= LINEAR_EPS;
        let is_cone = du > LINEAR_EPS && dv > LINEAR_EPS;
        let at_mouth = u0.min(u1).abs() <= LINEAR_EPS || u0.max(u1).abs() <= LINEAR_EPS;
        let max_r = v0.max(v1);
        let min_r = v0.min(v1);
        let included_deg = 2.0 * dv.atan2(du).to_degrees();
        match class {
            "HoleCounterBoredType" => {
                if let (Some(d), Some(h)) = (diameter, depth) {
                    axial |= is_axial
                        && at_mouth
                        && (v0 - d / 2.0).abs() <= LINEAR_EPS
                        && (du - h).abs() <= LINEAR_EPS;
                }
            }
            "HoleCounterDrilledType" => {
                if let (Some(d), Some(h), Some(a)) = (diameter, depth, angle) {
                    axial |= is_axial
                        && at_mouth
                        && (v0 - d / 2.0).abs() <= LINEAR_EPS
                        && (du - h).abs() <= LINEAR_EPS;
                    cone |= is_cone
                        && (max_r - d / 2.0).abs() <= LINEAR_EPS
                        && (included_deg - a).abs() <= ANGLE_EPS_DEG;
                }
            }
            "HoleCounterSunkType" => match mode {
                Some(0) => {
                    if let (Some(h), Some(a)) = (depth, angle) {
                        cone |= is_cone
                            && (du - h).abs() <= LINEAR_EPS
                            && (included_deg - a).abs() <= ANGLE_EPS_DEG;
                    }
                }
                Some(1) => {
                    if let (Some(d), Some(h)) = (diameter, depth) {
                        cone |= is_cone
                            && at_mouth
                            && (max_r - d / 2.0).abs() <= LINEAR_EPS
                            && (du - h).abs() <= LINEAR_EPS;
                    }
                }
                _ => {
                    if let (Some(d), Some(a)) = (diameter, angle) {
                        cone |= is_cone
                            && (max_r - d / 2.0).abs() <= LINEAR_EPS
                            && (included_deg - a).abs() <= ANGLE_EPS_DEG;
                    }
                }
            },
            "HoleTaperedType" => {
                if let (Some(a), Some(bore_d)) = (angle, bore_diameter) {
                    let narrows_toward_bottom = (u1 - u0) * (v1 - v0) < 0.0;
                    cone |= is_cone
                        && narrows_toward_bottom
                        && (min_r - bore_d / 2.0).abs() <= LINEAR_EPS
                        && (included_deg - a).abs() <= ANGLE_EPS_DEG;
                }
            }
            _ => return false,
        }
    }
    match class {
        "HoleCounterBoredType" => axial,
        "HoleCounterDrilledType" => axial && cone,
        "HoleCounterSunkType" | "HoleTaperedType" => cone,
        _ => false,
    }
}

/// The property `name` of `record`, which is zero or one.
fn switch(record: &NamedRecord<'_>, name: &str) -> Option<bool> {
    match record.properties().integer(name)? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// The one real of each of three properties of `record`.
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

/// The components of the direction that `record` stores.
fn vector(record: &NamedRecord<'_>) -> Option<[FiniteReal; 3]> {
    let [x, y, z] = reals(record, ["DX", "DY", "DZ"])?.map(FiniteReal::new);
    Some([x?, y?, z?])
        .filter(|components| components.iter().any(|component| component.get() != 0.0))
}

/// The axis of the part's own frame that `record` is.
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

/// The value that `record` stores, where it is a value record.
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
        id: parameter_id(&record.entity.id)?,
        kind,
        stored,
    }))
}

#[cfg(test)]
mod tests;
