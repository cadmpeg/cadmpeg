// SPDX-License-Identifier: Apache-2.0
//! The design `Joint` features of the mates of an assembly's active
//! configuration (CADIR §6.7, Joints; `docs/formats/sldprt.md` §11.8).
//!
//! The mate records of the configuration's mate list give each joint its
//! kind, name, suppression, alignment and value. The walk of the list's mate
//! objects gives each mated entity: its component instance, its kind and its
//! geometry in assembly coordinates. A mate whose entities are not walked, or
//! do not resolve to an occurrence, keeps its joint with native picks: the
//! surface string that the mate stores for each face of two components, in the
//! occurrence of its component, or else the stored component names.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, InputReference, InputRole, PlaneValue, Relation,
    Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{CodecName, NativeName};
use cadmpeg_ir::design::ops::shared::{
    Alignment, Coupling, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, OrderedSelection, PathStep, PickContext, PickTarget, Picked,
    Picks, Selection, StepRef, Witness,
};
use cadmpeg_ir::ids::{IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::carchive::reader::V;

use super::mates::sides::MateSide;
use super::mates::{MateAlignment, MateRecord};
use super::METRES_TO_MILLIMETRES;

/// Smallest admitted length of an axis or normal before it is normalised.
const EPS_DIRECTION_LENGTH: f64 = 1e-12;
/// Largest deviation of a selection frame's translation from an occurrence's, in millimetres.
const EPS_FRAME_TRANSLATION: f64 = 1e-6;
/// Largest deviation of a selection frame's rotation entry from an occurrence's.
const EPS_FRAME_ROTATION: f64 = 1e-9;

/// The joint features of one mate list, and what their mapping left open.
#[derive(Debug, Default)]
pub(super) struct Joints {
    pub(super) features: Vec<Feature>,
    /// Each joint with a connector that picks no resolved entity, with the
    /// reason.
    pub(super) unresolved: Vec<String>,
    /// Each joint whose connectors pick a face by the surface string that its
    /// mate stores, which no face of a decoded body resolves.
    pub(super) faces_by_string: Vec<String>,
    /// Each joint whose mapping applies an assumed reading, with the
    /// assumption.
    pub(super) assumed: Vec<String>,
    /// Each limit mate's joint, which states no bounds, with the bounds.
    pub(super) limits_unread: Vec<String>,
    /// Each joint that states no value for a stored mate value, with the
    /// value.
    pub(super) values_unread: Vec<String>,
}

/// One path from the root definition to an occurrence.
struct Placed {
    steps: Vec<OccurrenceId>,
    names: Vec<String>,
    /// The occurrence's placement in the root definition, in millimetres.
    world: Option<Transform>,
}

/// The occurrence paths below the root definition of an assembly.
pub(super) struct Tree {
    paths: Vec<Placed>,
    by_name: Vec<usize>,
    by_x: Vec<(f64, usize)>,
    roots: BTreeMap<OccurrenceId, usize>,
}

impl Tree {
    /// Every path from `root` through the occurrences that `definitions`
    /// own. A step that would revisit an occurrence of its own path ends
    /// that path.
    pub(super) fn new(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        root: &ProductDefinitionId,
        definitions: &[ProductDefinition],
        occurrences: &[Occurrence],
    ) -> Result<Self, CodecError> {
        let owned = definitions
            .iter()
            .map(|definition| (&definition.id, &definition.occurrences))
            .collect::<BTreeMap<_, _>>();
        let by_id = occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect::<BTreeMap<_, _>>();
        let mut paths = Vec::new();
        let mut stack = vec![(root, Vec::<&Occurrence>::new())];
        while let Some((definition, prefix)) = stack.pop() {
            for id in owned.get(definition).copied().into_iter().flatten() {
                let Some(occurrence) = by_id.get(id).copied() else {
                    continue;
                };
                if prefix.iter().any(|step| step.id == occurrence.id) {
                    continue;
                }
                ctx.charge_entities(1, "walk SolidWorks assembly occurrence paths")?;
                let mut path = prefix.clone();
                path.push(occurrence);
                paths.push(placed(&path));
                stack.push((&occurrence.prototype, path));
            }
        }
        let mut by_name = (0..paths.len()).collect::<Vec<_>>();
        by_name.sort_unstable_by(|&a, &b| paths[a].names.cmp(&paths[b].names));
        let mut roots = BTreeMap::new();
        let mut by_x = Vec::new();
        for (index, path) in paths.iter().enumerate() {
            if let [id] = path.steps.as_slice() {
                roots.entry(id.clone()).or_insert(index);
            }
            if let Some(world) = path.world {
                by_x.push((world.affine_rows()[0][3], index));
            }
        }
        by_x.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        Ok(Self {
            paths,
            by_name,
            by_x,
            roots,
        })
    }

    /// The path a mate operand names as
    /// `<instance>@<owner>[/<instance>@<owner>…]`.
    fn resolve(&self, instance: &str) -> Option<&Placed> {
        let names = instance
            .split('/')
            .map(|segment| segment.rsplit_once('@').map(|(name, _)| name))
            .collect::<Option<Vec<_>>>()?;
        let first = self.by_name.partition_point(|&index| {
            self.paths[index]
                .names
                .iter()
                .map(String::as_str)
                .cmp(names.iter().copied())
                .is_lt()
        });
        let mut found = self.by_name[first..]
            .iter()
            .map(|&index| &self.paths[index])
            .take_while(|path| path.names == names);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    /// The one path whose placement in the root's coordinates is `frame`:
    /// nine rotation values in the row-vector form of the component tree's
    /// transforms and a translation in metres, or the translation alone for
    /// an unrotated component.
    fn placed(&self, frame: &[f64]) -> Option<&Placed> {
        let [r00, r01, r02, r10, r11, r12, r20, r21, r22, tx, ty, tz] = match *frame {
            [tx, ty, tz] => [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, tx, ty, tz],
            [r00, r01, r02, r10, r11, r12, r20, r21, r22, tx, ty, tz] => {
                [r00, r01, r02, r10, r11, r12, r20, r21, r22, tx, ty, tz]
            }
            _ => return None,
        };
        let rotation = [[r00, r10, r20], [r01, r11, r21], [r02, r12, r22]];
        let translation = [tx, ty, tz].map(|value| value * METRES_TO_MILLIMETRES);
        let first = self
            .by_x
            .partition_point(|(x, _)| x - translation[0] < -EPS_FRAME_TRANSLATION);
        let mut found = self.by_x[first..]
            .iter()
            .take_while(|(x, _)| x - translation[0] <= EPS_FRAME_TRANSLATION)
            .map(|&(_, index)| &self.paths[index])
            .filter(|path| {
                path.world.is_some_and(|world| {
                    let rows = world.affine_rows();
                    (0..3).all(|row| {
                        (rows[row][3] - translation[row]).abs() <= EPS_FRAME_TRANSLATION
                            && (0..3).all(|column| {
                                (rows[row][column] - rotation[row][column]).abs()
                                    <= EPS_FRAME_ROTATION
                            })
                    })
                })
            });
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    /// The path of a root occurrence.
    fn root_occurrence(&self, occurrence: &OccurrenceId) -> Option<&Placed> {
        self.roots.get(occurrence).map(|&index| &self.paths[index])
    }
}

fn placed(path: &[&Occurrence]) -> Placed {
    let world = path.iter().try_fold(Transform::identity(), |world, step| {
        world.compose(step.transform?).ok()
    });
    Placed {
        steps: path.iter().map(|step| step.id.clone()).collect(),
        names: path
            .iter()
            .map(|step| step.name.clone().unwrap_or_default())
            .collect(),
        world,
    }
}

/// The geometric kind of a mated entity's reference geometry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntityKind {
    Plane,
    Cylinder,
    Cone,
    Circle,
    Line,
    Point,
    Sphere,
    Other,
}

impl EntityKind {
    fn of(text: &str) -> Self {
        match text {
            "plane" => Self::Plane,
            "cylinder" => Self::Cylinder,
            "cone" => Self::Cone,
            "circle" => Self::Circle,
            "line" => Self::Line,
            "point" => Self::Point,
            "sphere" => Self::Sphere,
            _ => Self::Other,
        }
    }

    fn axial(self) -> bool {
        matches!(
            self,
            Self::Cylinder | Self::Cone | Self::Circle | Self::Line
        )
    }
}

/// One mated entity, as the walk read it.
struct Operand<'t> {
    /// The occurrence path, `None` for an entity of the assembly itself.
    path: Option<&'t Placed>,
    /// The stored text that names the entity's component.
    instance: Option<String>,
    /// The entity's identity text.
    name: Option<String>,
    kind: EntityKind,
    /// A point of the entity in assembly coordinates, in millimetres.
    origin: Option<[f64; 3]>,
    /// The entity's axis or normal in assembly coordinates.
    axis: Option<[f64; 3]>,
    /// Whether the entity's component did not resolve to an occurrence.
    lost: bool,
}

fn operand<'t>(value: &V, tree: &'t Tree) -> Operand<'t> {
    let owner = value.get("owner").as_str();
    let instance = value.get("instance").as_str().map(str::to_owned);
    let (path, lost) = match owner {
        Some("assembly") => (None, false),
        Some("placement") => {
            let frame = value
                .get("frame")
                .as_list()
                .and_then(|frame| frame.iter().map(V::as_f64).collect::<Option<Vec<_>>>());
            let path = frame.and_then(|frame| tree.placed(&frame));
            (path, path.is_none())
        }
        _ => {
            let path = instance.as_deref().and_then(|text| tree.resolve(text));
            (path, path.is_none())
        }
    };
    let kind = EntityKind::of(value.get("kind").as_str().unwrap_or_default());
    let geometry = value
        .get("geometry")
        .as_list()
        .and_then(|list| list.iter().map(V::as_f64).collect::<Option<Vec<_>>>())
        .unwrap_or_default();
    let point = |at: usize| -> Option<[f64; 3]> {
        Some([
            *geometry.get(at)?,
            *geometry.get(at + 1)?,
            *geometry.get(at + 2)?,
        ])
    };
    let (origin, axis) = match kind {
        EntityKind::Plane
        | EntityKind::Cylinder
        | EntityKind::Cone
        | EntityKind::Circle
        | EntityKind::Line => (point(0), point(3).and_then(normalised)),
        EntityKind::Point | EntityKind::Sphere => (point(0), None),
        EntityKind::Other => (None, None),
    };
    let name = value
        .get("identity")
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned);
    Operand {
        path,
        instance,
        name,
        kind,
        origin: origin.map(|point| point.map(|value| value * METRES_TO_MILLIMETRES)),
        axis,
        lost,
    }
}

fn normalised(vector: [f64; 3]) -> Option<[f64; 3]> {
    let length = (vector[0] * vector[0] + vector[1] * vector[1] + vector[2] * vector[2]).sqrt();
    (length > EPS_DIRECTION_LENGTH).then(|| vector.map(|value| value / length))
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

impl Operand<'_> {
    /// The transform from assembly coordinates into the coordinates of the
    /// definition the entity lies in: the identity for an entity of the
    /// assembly.
    fn local(&self) -> Option<Transform> {
        match self.path {
            None if !self.lost => Some(Transform::identity()),
            None => None,
            Some(path) => path.world?.try_inverse_affine().ok(),
        }
    }

    fn local_point(&self) -> Option<FinitePoint3> {
        let [x, y, z] = self.origin?;
        self.local()?.apply_point(Point3::new(x, y, z))
    }

    fn local_direction(&self) -> Option<UnitVector3> {
        let [x, y, z] = self.axis?;
        UnitVector3::normalized(self.local()?.apply_vector(Vector3::new(x, y, z))?.get())
    }

    /// The pick of the entity: a native pick named by the entity's identity
    /// text, with its cached geometry in the coordinates of its definition
    /// as the witness, through the occurrence path of its component.
    fn pick(&self) -> Option<Picked> {
        let context = self.path.map(|path| {
            PickContext::Occurrence(OccurrencePath(
                path.steps
                    .iter()
                    .map(|step| PathStep {
                        occurrence: StepRef::Occurrence(step.clone()),
                        configuration: None,
                    })
                    .collect(),
            ))
        });
        let witness = Witness {
            point: self.local_point(),
            direction: self.local_direction(),
            ..Witness::default()
        };
        let witness = (witness.point.is_some() || witness.direction.is_some()).then_some(witness);
        let native = self
            .name
            .clone()
            .or_else(|| self.lost.then(|| self.instance.clone()).flatten())
            .and_then(native_name);
        if native.is_none() && witness.is_none() {
            return None;
        }
        let context = if self.lost { None } else { context };
        Some(Picked {
            target: PickTarget::Native { within: None },
            context,
            native,
            domain: None,
            witness,
            resolved: None,
            resolution: None,
        })
    }

    /// The connector of the entity: a plane, axis or point construction on
    /// its pick, or the pick itself where `entity` is set or the kind has no
    /// construction.
    fn connector(&self, entity: bool) -> JointConnector {
        let Some(pick) = self.pick() else {
            return JointConnector::Entity(unread());
        };
        if entity {
            return JointConnector::Entity(named(vec![pick]));
        }
        let point = self.local_point();
        let direction = self.local_direction();
        match self.kind {
            EntityKind::Plane => JointConnector::Plane(construction(
                pick,
                Relation::Coincident,
                point.zip(direction).and_then(|(origin, normal)| {
                    Some(PlaneValue {
                        origin,
                        normal,
                        x_axis: in_plane_axis(normal)?,
                    })
                }),
            )),
            EntityKind::Cylinder | EntityKind::Cone | EntityKind::Circle | EntityKind::Line => {
                let relation = if self.kind == EntityKind::Line {
                    Relation::Coincident
                } else {
                    Relation::AxisOf
                };
                JointConnector::Axis(construction(
                    pick,
                    relation,
                    point
                        .zip(direction)
                        .map(|(origin, direction)| AxisValue { origin, direction }),
                ))
            }
            EntityKind::Point => {
                JointConnector::Point(construction(pick, Relation::Coincident, point))
            }
            EntityKind::Sphere => {
                JointConnector::Point(construction(pick, Relation::Center, point))
            }
            EntityKind::Other => JointConnector::Entity(named(vec![pick])),
        }
    }

    /// Whether the connector of the entity picks no resolved entity.
    fn unresolved(&self) -> bool {
        self.lost || self.kind == EntityKind::Other
    }
}

/// A unit axis perpendicular to `normal`.
fn in_plane_axis(normal: UnitVector3) -> Option<UnitVector3> {
    let z = normal.as_raw();
    let z = [z.x, z.y, z.z];
    let seed = if z[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let [x, y, z] = cross(seed, z);
    UnitVector3::normalized(Vector3::new(x, y, z))
}

fn construction<K: cadmpeg_ir::design::construction::ConstructionKind>(
    pick: Picked,
    relation: Relation,
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(named(vec![pick]))),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }
}

/// A construction whose one input the decoder did not read.
fn unread_construction<K: cadmpeg_ir::design::construction::ConstructionKind>() -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(unread())),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::new(),
    }
}

/// A selection of `picks` in order. A pick whose identity key repeats an
/// earlier pick's names the same entity and is left out.
fn named(picks: Vec<Picked>) -> OrderedSelection {
    let mut distinct = Vec::<Picked>::new();
    for pick in picks {
        let mut candidate = distinct.clone();
        candidate.push(pick.clone());
        if Members::<Picked, cadmpeg_ir::design::selection::Ordered>::new(candidate).is_ok() {
            distinct.push(pick);
        }
    }
    match Members::new(distinct) {
        Ok(members) => Selection {
            at: Anchor::Current,
            picks: Picks::Named(members),
            native: None,
        },
        Err(_) => unread(),
    }
}

fn unread() -> OrderedSelection {
    Selection {
        at: Anchor::Current,
        picks: Picks::Unread,
        native: None,
    }
}

fn native_name(text: String) -> Option<NativeName> {
    Some(NativeName::text(
        cadmpeg_ir::codec_id!("sldprt"),
        NonBlankString::new(text)?,
    ))
}

fn codec_name(name: &str) -> Option<CodecName> {
    CodecName::new(&cadmpeg_ir::codec_id!("sldprt"), name)
}

fn insert(options: &mut NativeOptions, name: &str, value: NativeOption) {
    if let Some(name) = codec_name(name) {
        options.insert(name, value);
    }
}

/// The connector of a component that a mate record names, where the walk
/// gives no entity: a native pick of the stored instance text through the
/// occurrence it names, or an unread selection.
fn named_component(record: &MateRecord, index: usize, tree: &Tree) -> JointConnector {
    let Some(component) = record.components.get(index) else {
        return JointConnector::Entity(unread());
    };
    let context = component
        .occurrence
        .as_ref()
        .and_then(|occurrence| tree.root_occurrence(occurrence))
        .map(|path| {
            PickContext::Occurrence(OccurrencePath(
                path.steps
                    .iter()
                    .map(|step| PathStep {
                        occurrence: StepRef::Occurrence(step.clone()),
                        configuration: None,
                    })
                    .collect(),
            ))
        });
    match native_name(component.instance.clone()) {
        Some(native) => JointConnector::Entity(named(vec![Picked {
            target: PickTarget::Native { within: None },
            context,
            native: Some(native),
            domain: None,
            witness: None,
            resolved: None,
            resolution: None,
        }])),
        None => JointConnector::Entity(unread()),
    }
}

/// The joint kind of a mate class, the connectors it relates, and whether
/// its connectors are the picked entities themselves.
enum Form {
    /// A width mate: two width faces and a tab.
    Width,
    /// A symmetric mate: two entities and a symmetry plane.
    Symmetric,
    /// A mate that relates its first two entities.
    Pairwise(Pairwise),
}

/// The joint kind of a mate that relates its first two entities.
enum Pairwise {
    Coincident,
    Concentric,
    Distance,
    LimitDistance,
    Angle,
    LimitAngle,
    Parallel,
    Perpendicular,
    Tangent,
    Coordinate,
    Rigid,
    Gear,
    Native(String),
}

impl Form {
    /// The form of mate class `class` (`sldprt.md` §11.8).
    fn of(class: &str) -> Self {
        Self::Pairwise(match class {
            "moMateWidth" => return Self::Width,
            "moMateSymmetric" => return Self::Symmetric,
            "moMateCoincident" => Pairwise::Coincident,
            "moMateConcentric" => Pairwise::Concentric,
            "moMateDistanceDim_c" => Pairwise::Distance,
            "moMateLimitDistanceDim_c" => Pairwise::LimitDistance,
            "moMatePlanarAngleDim_c" => Pairwise::Angle,
            "moMateLimitPlanarAngleDim_c" => Pairwise::LimitAngle,
            "moMateParallel" => Pairwise::Parallel,
            "moMatePerpendicular" => Pairwise::Perpendicular,
            "moMateTangent" => Pairwise::Tangent,
            "moMateCoordinate" => Pairwise::Coordinate,
            "moMateInPlace" => Pairwise::Rigid,
            "moMateGearDim_c" => Pairwise::Gear,
            other => Pairwise::Native(other.to_owned()),
        })
    }

    /// Whether a connector on an entity of `kind` relates the picked entity
    /// itself (§6.7, Connectors): every connector of a tangent or rigid
    /// joint, and an entity of a concentric joint that has no axis.
    fn entity(&self, kind: EntityKind) -> bool {
        match self {
            Self::Pairwise(Pairwise::Tangent | Pairwise::Rigid) => true,
            Self::Pairwise(Pairwise::Concentric) => !kind.axial(),
            _ => false,
        }
    }

    fn concentric(&self) -> bool {
        matches!(self, Self::Pairwise(Pairwise::Concentric))
    }
}

/// The joint feature of each mate record of `records`, one mate list in
/// list order, with the walked mate of the same name from `walked` where the
/// list was walked.
pub(super) fn project(records: &[&MateRecord], walked: Option<&[V]>, tree: &Tree) -> Joints {
    let mut joints = Joints::default();
    let mut used = BTreeSet::new();
    for record in records {
        let mate = walked.and_then(|walked| {
            let (index, mate) = walked.iter().enumerate().find(|(index, mate)| {
                !used.contains(index) && mate.get("name").as_str() == Some(record.name.as_str())
            })?;
            used.insert(index);
            Some(mate)
        });
        let feature = feature(record, mate, tree, &mut joints);
        joints.features.push(feature);
    }
    joints
}

/// The feature identity of a mate record.
pub(super) fn feature_id(record: &MateRecord) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("sldprt", "model", "feature"),
        IdentityKey::encode_segment(&format!("mate-{}-{}", record.configuration, record.ordinal)),
    )
}

fn feature(record: &MateRecord, mate: Option<&V>, tree: &Tree, joints: &mut Joints) -> Feature {
    let class = record
        .class
        .clone()
        .or_else(|| mate.and_then(|mate| mate.get("class").as_str().map(str::to_owned)));
    let form = class.as_deref().map_or_else(
        || Form::Pairwise(Pairwise::Native("unread".to_owned())),
        Form::of,
    );
    let operands = mate
        .and_then(|mate| mate.get("operands").as_list())
        .map(|list| {
            list.iter()
                .map(|value| operand(value, tree))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let label = &record.name;
    let third = concentric_third(&form, &operands);
    let related = || {
        operands
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != third)
            .map(|(_, operand)| operand)
    };
    let mut reasons = Vec::new();
    let faces = mate
        .is_none()
        .then(|| stated(record))
        .flatten()
        .filter(|face| {
            face.owners
                .iter()
                .all(|owner| tree.root_occurrence(owner).is_some())
        })
        .map(|face| face.joint.connectors);
    if mate.is_none() {
        if faces.is_some() {
            joints.faces_by_string.push(label.clone());
        } else {
            reasons.push("its mate object is not walked".to_owned());
        }
    }
    if related().any(|operand| operand.lost) {
        reasons.push("a mated component does not resolve to an occurrence".to_owned());
    }
    if related().any(|operand| operand.kind == EntityKind::Other) {
        reasons.push("a mated entity has reference geometry of no read kind".to_owned());
    }
    let connect = |index: usize| match operands.get(index) {
        Some(operand) => operand.connector(form.entity(operand.kind)),
        None if operands.is_empty() => faces
            .as_ref()
            .and_then(|faces| faces.get(index).cloned())
            .unwrap_or_else(|| named_component(record, index, tree)),
        None => JointConnector::Entity(unread()),
    };
    let mut native_options = NativeOptions::new();
    let extra = |options: &mut NativeOptions, from: usize| {
        let rest = operands
            .iter()
            .skip(from)
            .filter_map(|operand| {
                operand
                    .name
                    .clone()
                    .or_else(|| operand.instance.clone())
                    .and_then(NonBlankString::new)
                    .map(|text| NativeOption::Text(Dimension::Literal(text)))
            })
            .collect::<Vec<_>>();
        if !rest.is_empty() {
            insert(options, "extra_operands", NativeOption::List(rest));
        }
    };
    let (connectors, kind) = match &form {
        Form::Pairwise(Pairwise::Concentric) if operands.len() == 3 => {
            let axial = operands
                .iter()
                .enumerate()
                .filter(|(_, operand)| operand.kind.axial())
                .map(|(index, _)| index)
                .collect::<Vec<_>>();
            let connectors = match axial.as_slice() {
                [first, second] => {
                    let third = (0..3).find(|index| !axial.contains(index));
                    if let Some(third) = third.and_then(|third| operands.get(third)) {
                        if let Some(text) = third
                            .name
                            .clone()
                            .or_else(|| third.instance.clone())
                            .and_then(NonBlankString::new)
                        {
                            insert(
                                &mut native_options,
                                "third_operand",
                                NativeOption::Text(Dimension::Literal(text)),
                            );
                        }
                    }
                    [connect(*first), connect(*second)]
                }
                _ => {
                    reasons.push("its three mated entities hold no one axial pair".to_owned());
                    extra(&mut native_options, 2);
                    [connect(0), connect(1)]
                }
            };
            (connectors, JointKind::Concentric)
        }
        Form::Width => {
            let pair = |first: usize| match (operands.get(first), operands.get(first + 1)) {
                (Some(a), Some(b)) => {
                    let picks = [a.pick(), b.pick()];
                    match picks {
                        [Some(a), Some(b)] => JointConnector::Entity(named(vec![a, b])),
                        _ => JointConnector::Entity(unread()),
                    }
                }
                _ => JointConnector::Entity(unread()),
            };
            if operands.len() != 4 {
                reasons.push(format!(
                    "its width mate lists {} mated entities, not four",
                    operands.len()
                ));
            }
            joints.assumed.push(format!(
                "{label} (the first two mated entities are the width faces, the last two the \
                 tab, and the tab is centred)"
            ));
            let width = [
                operands
                    .first()
                    .map_or_else(|| JointConnector::Entity(unread()), |o| o.connector(false)),
                operands
                    .get(1)
                    .map_or_else(|| JointConnector::Entity(unread()), |o| o.connector(false)),
            ];
            (
                [pair(0), pair(2)],
                JointKind::Width {
                    pair: Box::new(width),
                    mode: None,
                },
            )
        }
        Form::Symmetric => {
            let plane = operands
                .iter()
                .position(|operand| operand.path.is_none() && !operand.lost)
                .or_else(|| (operands.len() == 3).then_some(2));
            let plane_construction = match plane.and_then(|index| operands.get(index)) {
                Some(operand) => match operand.connector(false) {
                    JointConnector::Plane(plane) => plane,
                    _ => {
                        reasons.push("its symmetry plane is no plane".to_owned());
                        unread_construction()
                    }
                },
                None => {
                    reasons.push("its symmetry plane is not walked".to_owned());
                    unread_construction()
                }
            };
            let rest = (0..operands.len().max(2))
                .filter(|index| Some(*index) != plane)
                .collect::<Vec<_>>();
            if plane == Some(2) && operands.iter().all(|operand| operand.path.is_some()) {
                joints.assumed.push(format!(
                    "{label} (the third mated entity is the symmetry plane)"
                ));
            }
            (
                [
                    rest.first()
                        .map_or_else(|| JointConnector::Entity(unread()), |&i| connect(i)),
                    rest.get(1)
                        .map_or_else(|| JointConnector::Entity(unread()), |&i| connect(i)),
                ],
                JointKind::Symmetric {
                    plane: plane_construction,
                },
            )
        }
        Form::Pairwise(pairwise) => {
            if operands.len() > 2 {
                extra(&mut native_options, 2);
                reasons.push(format!(
                    "it lists {} mated entities and the joint relates two",
                    operands.len()
                ));
            }
            let connectors = [connect(0), connect(1)];
            let kind = match pairwise {
                Pairwise::Coincident => JointKind::Coincident { offset: None },
                Pairwise::Concentric => JointKind::Concentric,
                Pairwise::Distance => JointKind::Distance {
                    distance: record
                        .distance
                        .and_then(|value| Length::new(value.get()))
                        .map(Dimension::Literal),
                    limits: None,
                },
                Pairwise::LimitDistance => {
                    joints
                        .limits_unread
                        .push(format!("{label} (distance limits)"));
                    JointKind::Distance {
                        distance: None,
                        limits: None,
                    }
                }
                Pairwise::Angle => JointKind::Angle {
                    angle: record
                        .angle
                        .and_then(|value| Angle::new(value.get()))
                        .map(Dimension::Literal),
                    limits: None,
                },
                Pairwise::LimitAngle => {
                    joints.limits_unread.push(format!("{label} (angle limits)"));
                    JointKind::Angle {
                        angle: None,
                        limits: None,
                    }
                }
                Pairwise::Parallel => JointKind::Parallel,
                Pairwise::Perpendicular => JointKind::Perpendicular,
                Pairwise::Tangent => JointKind::Tangent { contact: None },
                Pairwise::Coordinate
                    if matches!(
                        connectors,
                        [JointConnector::Point(_), JointConnector::Point(_)]
                    ) =>
                {
                    JointKind::Coincident { offset: None }
                }
                Pairwise::Coordinate => native_kind("moMateCoordinate"),
                Pairwise::Rigid => JointKind::Motion {
                    motion: JointMotion::Rigid,
                    axes: None,
                    offset: JointOffset {
                        x: None,
                        y: None,
                        z: None,
                        angle: None,
                    },
                    limits: Vec::new(),
                    drives: Vec::new(),
                },
                Pairwise::Gear => {
                    joints.values_unread.push(format!("{label} (gear ratio)"));
                    JointKind::Coupling {
                        coupling: Coupling::Gear {
                            ratio: None,
                            radii: [None, None],
                        },
                        joints: None,
                    }
                }
                Pairwise::Native(class) => native_kind(class),
            };
            (connectors, kind)
        }
    };
    if let Some(lock) = record.lock_rotation {
        insert(
            &mut native_options,
            "lock_rotation",
            NativeOption::Bool(Dimension::Literal(lock)),
        );
    }
    if let Some(flip) = record.dimension_flip {
        insert(
            &mut native_options,
            "dimension_flip",
            NativeOption::Bool(Dimension::Literal(flip)),
        );
    }
    let unresolved_operand = related().any(Operand::unresolved);
    if connectors
        .iter()
        .any(|connector| matches!(connector, JointConnector::Entity(selection) if matches!(selection.picks, Picks::Unread)))
        && !unresolved_operand
        && mate.is_some()
    {
        reasons.push("a connector has no mated entity".to_owned());
    }
    if !reasons.is_empty() {
        joints
            .unresolved
            .push(format!("{label} ({})", reasons.join("; ")));
    }
    if record.alignment == Some(MateAlignment::None)
        && matches!(
            connectors,
            [JointConnector::Plane(_), JointConnector::Plane(_)]
                | [JointConnector::Axis(_), JointConnector::Axis(_)]
        )
        && !matches!(form, Form::Pairwise(Pairwise::Perpendicular))
    {
        joints
            .values_unread
            .push(format!("{label} (alignment word 0)"));
    }
    let joint = Joint {
        connectors,
        kind,
        alignment: match record.alignment {
            Some(MateAlignment::Aligned) => Some(Alignment::Aligned),
            Some(MateAlignment::AntiAligned) => Some(Alignment::Opposed),
            Some(MateAlignment::None) | None => None,
        },
        native_options,
        source_settings: NativeOptions::new(),
    };
    Feature {
        id: feature_id(record),
        name: (!record.name.is_empty()).then(|| record.name.clone()),
        suppressed: record.suppressed.map(Dimension::Literal),
        definition: FeatureDefinition {
            operation: FeatureOperation::Joint(Box::new(joint)),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        unstated: None,
        native_ref: cadmpeg_ir::native::native_record_id(record.id.clone()),
    }
}

/// The entity of a concentric mate with three mated entities that is not
/// one of its two axial entities, where exactly two are axial.
fn concentric_third(form: &Form, operands: &[Operand<'_>]) -> Option<usize> {
    if !form.concentric() || operands.len() != 3 {
        return None;
    }
    let mut other = operands
        .iter()
        .enumerate()
        .filter(|(_, operand)| !operand.kind.axial())
        .map(|(index, _)| index);
    let third = other.next()?;
    other.next().is_none().then_some(third)
}

fn native_kind(class: &str) -> JointKind {
    JointKind::Native(cadmpeg_core::nonblank_literal!("sldprt:{}", class))
}

/// The wrapper classes of a side that holds a face.
const FACE_CLASSES: [&str; 2] = ["moPlaneRef_w", "moCylinderRef_w"];
/// The number of sides of a mate that a face joint relates.
const JOINT_SIDES: usize = 2;

/// The joint of a mate that relates one face of a component to one face of
/// another component, and the occurrences of the two components.
struct Stated {
    joint: Joint,
    owners: [OccurrenceId; 2],
}

/// The joint of `record`, where the record states two faces of two
/// components and a mate class that the IR has a joint kind for.
fn stated(record: &MateRecord) -> Option<Stated> {
    let kind = kind(record)?;
    if record.operand_count != Some(2) || record.sides.len() != JOINT_SIDES {
        return None;
    }
    let first = face(record, &record.sides[0])?;
    let second = face(record, &record.sides[1])?;
    let mut native_options = NativeOptions::new();
    if let Some(lock) = record.lock_rotation {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:lock_rotation"),
            NativeOption::Bool(Dimension::Literal(lock)),
        );
    }
    if let Some(flip) = record.dimension_flip {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:dimension_flip"),
            NativeOption::Bool(Dimension::Literal(flip)),
        );
    }
    let alignment = match record.alignment {
        Some(MateAlignment::Aligned) => Some(Alignment::Aligned),
        Some(MateAlignment::AntiAligned) => Some(Alignment::Opposed),
        Some(MateAlignment::None) | None => None,
    };
    let owners = [first.0.clone(), second.0.clone()];
    Some(Stated {
        joint: Joint {
            connectors: [face_connector(first)?, face_connector(second)?],
            kind,
            alignment,
            native_options,
            source_settings: NativeOptions::new(),
        },
        owners,
    })
}

/// The joint kind of the mate class of `record`.
fn kind(record: &MateRecord) -> Option<JointKind> {
    Some(match record.class.as_deref()? {
        "moMateCoincident" => JointKind::Coincident { offset: None },
        "moMateConcentric" => JointKind::Concentric,
        "moMateParallel" => JointKind::Parallel,
        "moMatePerpendicular" => JointKind::Perpendicular,
        "moMateTangent" => JointKind::Tangent { contact: None },
        "moMateDistanceDim_c" => JointKind::Distance {
            distance: record
                .distance
                .and_then(|distance| Length::new(distance.get()))
                .map(Dimension::Literal),
            limits: None,
        },
        "moMatePlanarAngleDim_c" => JointKind::Angle {
            angle: record
                .angle
                .and_then(|angle| Angle::new(angle.get()))
                .map(Dimension::Literal),
            limits: None,
        },
        _ => return None,
    })
}

/// The occurrence and the surface string of a listed face side with one
/// component.
fn face<'a>(record: &'a MateRecord, side: &'a MateSide) -> Option<(&'a OccurrenceId, &'a str)> {
    let [instance] = side.instances.as_slice() else {
        return None;
    };
    let [surface] = side.surfaces.as_slice() else {
        return None;
    };
    if !side.listed
        || !side.features.is_empty()
        || !side
            .class
            .as_deref()
            .is_some_and(|class| FACE_CLASSES.contains(&class))
    {
        return None;
    }
    let occurrence = record
        .components
        .iter()
        .find(|component| &component.instance == instance)?
        .occurrence
        .as_ref()?;
    Some((occurrence, surface))
}

/// The connector that picks the face named `surface` of `occurrence`.
fn face_connector(face: (&OccurrenceId, &str)) -> Option<JointConnector> {
    let (occurrence, surface) = face;
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence.clone()),
            configuration: None,
        }]))),
        native: Some(NativeName::text(
            cadmpeg_ir::codec_id!("sldprt"),
            NonBlankString::new(surface)?,
        )),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    Some(JointConnector::Entity(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick]).ok()?),
        native: None,
    }))
}

#[cfg(test)]
mod tests;
