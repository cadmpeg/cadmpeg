// SPDX-License-Identifier: Apache-2.0
//! Names of faces, edges, and vertices (`catia.md` §7.7): the label that a
//! selection stores, and the member of the naming report that names a face.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, Rollback};
use cadmpeg_ir::design::edit::{DependencyEdgeKind, DependencyNode, DesignDependencies};
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, InstanceIndex, NameEntry, NameKind, NameTable,
    NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::{EntityRef, Member, Position};
use cadmpeg_ir::design::selection::{PickTarget, PrincipalEntity};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::classes;
use super::placements::FACES;
use super::producers::face_tags;
use super::selections::kind as kind_of;
use crate::loss::{identity_statement, CatiaLossCode};
use crate::naming_report::{NamingReport, NamingReports, ReportMember, ReportResult};
use crate::native::feature_tree::BODY_CLASSES;
use crate::native::inline_location::{self, LocationNode};
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::operation::{Curve, Operation, Selected, SketchPick};
use crate::sketch::record::SketchRecord;

/// The class of the result of a feature.
const SOLID: &str = "Solid";
const SURFACE_SOLID: &str = "SurfaceSolid";
const TOPO_STORAGE: &str = "CATSHM_FeatForTopoStorage";
const SHEET_WALL: &str = "CATSmd_Wall";
/// The class of the wires of a sketch, whose elements no sketch states.
const WIRES: &str = "Skt2DWire";
/// The classes that join faces by a new face.
const BLENDS: [&str; 4] = ["EdgeFillet", "TritangentFillet", "FaceFillet", "Chamfer"];
const PATTERNS: [&str; 2] = ["RectPattern", "CircPattern"];
/// The classes whose result has the edges and the vertices of the element
/// that they move, cut, join, or copy.
const KEEPS: [&str; 12] = [
    "GSMTranslate",
    "GSMRotate",
    "GSMSymmetry",
    "GSMScaling",
    "GSMProject",
    "GSMNear",
    "GSMTrim",
    "GSMSplit",
    "GSMAssemble",
    "GSMExtract",
    "GSMBoundary",
    "GSMExtrapol",
];
/// The classes that cut an element by another one, or that give the common
/// part of two.
const CUTS: [&str; 3] = ["GSMIntersect", "GSMSplit", "GSMTrim"];
/// The class of the record that puts the profile of a sweep in its place.
const POSITION: &str = "GSMPositionTransfo";
const MULTI_PAD: &str = "MultiPad";
/// The class of a record that selects the axis of a face.
const AXIS_OF_FACE: &str = "FeatureAXIS";
/// The class of a label of a face, and the classes of the labels that end at a
/// vertex of faces.
const FACE_LABEL: &str = "BrpRsur";
const SIDE_LABELS: [&str; 2] = [FACE_LABEL, "BrpBRedge"];
const LIMITS: [&str; 3] = ["_Limits", "_BeginLimits", "_EndLimits"];

// resource-cap: MAX_NAME_DEPTH = 2
const MAX_NAME_DEPTH: usize = 32;
// resource-cap: MAX_NAME_NODES = 2
const MAX_NAME_NODES: usize = 1024;
// resource-cap: MAX_NAME_NODES_PER_MEMBER = 4
const MAX_NAME_NODES_PER_MEMBER: usize = 64;
/// The nodes that the names of one label may have together.
// resource-cap: MAX_LABEL_NAME_NODES = 4
const MAX_LABEL_NAME_NODES: usize = 16 * MAX_NAME_NODES;
/// The nodes that the names of a report may have beside those of its members.
const NAME_NODE_FLOOR: usize = 64 * MAX_NAME_NODES;

/// A face, an edge, or a vertex by its name.
struct Entity {
    name: TopoName,
    /// The name without the features that changed the entity later.
    origin: TopoName,
    /// The kind of the entity. `None` where the parts of the name have several.
    kind: Option<NameKind>,
    /// The name leaves out a part of the stored name. Several entities can have
    /// it.
    partial: bool,
    /// The form of the stored name, or of a part of it, has an assumed reading.
    assumed: bool,
    nodes: usize,
    depth: usize,
}

/// An element of a sketch.
#[derive(Clone)]
struct Element {
    /// The entity record of the sketch.
    sketch: u32,
    /// The entity record of the element.
    entity: u32,
    pick: SketchPick,
}

/// What one node of a name names.
enum Cell {
    /// An element of a sketch. `None` where no sketch states it.
    Element(Option<Element>),
    Entity(Entity),
    /// A plane of an axis system.
    Plane(FeatureId, PrincipalEntity),
    /// A face that no feature makes, by the body that has it and its key.
    Unmade(u32, String),
    /// The element that a record puts in place for a sweep.
    Placed(Rc<Cell>),
    /// An entity whose stored name has no neutral form.
    Unnamed,
}

impl Cell {
    /// The cell as one with an assumed reading.
    fn assume(self) -> Self {
        match self {
            Self::Entity(entity) => Self::Entity(Entity {
                assumed: true,
                ..entity
            }),
            other => other,
        }
    }

    /// The cell as one whose name leaves out a part, where `partial`.
    fn leaving_out(self, partial: bool) -> Self {
        match self {
            Self::Entity(entity) => Self::Entity(Entity {
                partial: entity.partial || partial,
                ..entity
            }),
            other => other,
        }
    }
}

/// What a current face and a selection of it have in common.
#[derive(PartialEq, Eq, Hash)]
enum Identity {
    /// The number of the origin.
    Origin(usize),
    /// The body and the key of a face that no feature makes.
    Unmade(u32, String),
}

/// The state that a selection reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    /// The state that enters the feature.
    Entering(u32),
    Current,
    /// The state of a body feature in a report that does not tell which
    /// solids a feature reads.
    Unread,
}

/// The face name that members of one state with one origin share.
#[derive(Clone, Copy)]
enum Shared {
    /// Every matching member is an unassumed face with the name of this member.
    One(u32),
    /// At least one matching member is not an unassumed face; holds the first
    /// unassumed face member so a later disagreement becomes `Conflict`.
    Unusable(Option<u32>),
    /// Two unassumed face members with the same origin have different names.
    Conflict,
}

/// The faces of one state by their origin.
struct Faces {
    state: State,
    members: HashMap<usize, Shared>,
}

/// The features that the design states.
#[derive(Default)]
pub(super) struct Stated {
    pub(super) features: HashMap<u32, FeatureId>,
    /// The set that lists a feature, and its place there.
    pub(super) places: HashMap<FeatureId, (usize, usize)>,
    /// The members of each body in stored order.
    pub(super) bodies: Vec<Vec<u32>>,
}

/// An entity that a feature makes, without its sources.
#[derive(Clone, Copy)]
struct Making<'c, 'a> {
    record: &'c NamedRecord<'a>,
    feature: &'c FeatureId,
    key: &'c str,
    kind: NameKind,
}

/// Names the faces, edges, and vertices of one object graph.
pub(super) struct Names<'r, 'a> {
    ctx: &'r DecodeContext<'r>,
    named: &'r NamedRecords<'a>,
    graph: &'a str,
    stated: Stated,
    /// The elements of each sketch, by the number that a name has.
    elements: HashMap<(u32, i32), Element>,
    /// The elements of all sketches by their entity record.
    recorded: HashMap<u32, Element>,
    /// The unique element of each projected, intersected, or offset sketch set.
    projected_sets: HashMap<u32, Element>,
    /// The unique feature whose `_FtrList` holds each `CATSHM_FeatForTopoStorage`.
    shm_owners: HashMap<u32, Option<u32>>,
    report: Option<Report<'r>>,
    /// The stored solid of each body. `None` where the body has several.
    solids: HashMap<u32, Option<FeatureId>>,
    /// The segments that store a report without a reading, or the reports
    /// beside which no report is the part's one.
    unread: usize,
    /// The cells of the report's members. `None` where a member has no name.
    cells: HashMap<u32, Option<Rc<Cell>>>,
    /// The number of each origin of the report's members.
    origins: BTreeMap<TopoName, usize>,
    /// The origin of each named member.
    origin_of: HashMap<u32, usize>,
    /// The number of members that have each origin and no source with it.
    makers: HashMap<usize, usize>,
    /// Whether each member of the report has a cell. `None` before a full walk.
    whole: Option<bool>,
    /// The nodes that further cells of the report may have.
    room: usize,
    /// The member of a body whose entering state each member of that body
    /// reads: itself, or the first later member with a solid.
    entering: HashMap<u32, u32>,
    /// The first body member whose records select each record.
    readers: HashMap<u32, u32>,
    /// The faces of the current geometry with their tag and their member.
    current: Vec<(FaceId, u32, u32)>,
    faces: Option<Faces>,
    /// Selections with a label that is not stated.
    unnamed: BTreeSet<String>,
    /// Selections whose stored limits are not stated.
    limited: BTreeSet<String>,
    /// Selections with a partial or an assumed name, and faces with a partial
    /// name.
    assumed: BTreeSet<String>,
}

/// The one naming report of a part, by its solids.
struct Report<'r> {
    stored: &'r NamingReport,
    /// The entity of each result.
    entities: HashMap<u32, u32>,
    /// The solids by their identity.
    solids: HashMap<u32, &'r ReportResult>,
    /// The last solid of each feature.
    last: HashMap<u32, &'r ReportResult>,
}

impl<'r> Report<'r> {
    /// The members that the results list, each one time: the last one of the
    /// last solid first, and the members of the other results after those of
    /// the solids.
    fn by_precedence(&self) -> Vec<(u32, &'r ReportMember)> {
        let mut listed = HashSet::new();
        let mut members = Vec::new();
        for solids in [true, false] {
            for result in self.stored.results.iter().rev() {
                if self.solids.contains_key(&result.id) != solids {
                    continue;
                }
                for id in result.members.iter().rev() {
                    if let Some(member) = self.stored.members.get(id) {
                        if listed.insert(*id) {
                            members.push((*id, member));
                        }
                    }
                }
            }
        }
        members
    }

    /// Whether the solid of the feature `entity` reads another result.
    fn reads_solid(&self, entity: u32) -> bool {
        self.last
            .get(&entity)
            .is_some_and(|result| !result.sources.is_empty())
    }

    /// The members of the solids that the feature `user` reads.
    fn entering(&self, user: u32) -> BTreeSet<u32> {
        let results = self.last.get(&user).map(|result| &result.sources);
        let sources = results.into_iter().flatten().collect::<BTreeSet<_>>();
        sources
            .into_iter()
            .filter_map(|source| self.solids.get(source))
            .flat_map(|solid| &solid.members)
            .copied()
            .collect()
    }
}

/// What a selection names.
struct Picked {
    selected: Selected,
    /// The selection also stores the elements that limit it.
    limited: bool,
    assumed: bool,
}

/// One side of an edge or of a vertex, or a face.
struct Side {
    selected: Selected,
    assumed: bool,
}

/// What the sides of an edge or of a vertex are.
enum Sides {
    Faces {
        names: BTreeSet<TopoName>,
        /// The feature that makes all of them, where the state that the
        /// selection reads lists none.
        maker: Option<FeatureId>,
        assumed: bool,
    },
    /// Planes of one axis system.
    Planes(FeatureId, BTreeSet<PrincipalEntity>),
}

impl<'r, 'a> Names<'r, 'a> {
    pub(super) fn new(
        ctx: &'r DecodeContext<'r>,
        named: &'r NamedRecords<'a>,
        graph: &'a str,
        reports: &'r NamingReports,
        sketches: &BTreeMap<u32, &SketchRecord>,
        entities: &HashMap<&str, u32>,
        stated: Stated,
    ) -> Self {
        let mut recorded = elements(sketches, entities, stored_elements);
        let elements_by_number = numbered(named, graph, sketches, &recorded);
        recorded.extend(elements(sketches, entities, projected_elements));
        let (shm_owners, projected_sets) = indexed_children(named, graph, &recorded);
        let mut names = Self {
            ctx,
            named,
            graph,
            stated,
            elements: elements_by_number,
            recorded,
            projected_sets,
            shm_owners,
            report: None,
            solids: HashMap::new(),
            unread: reports.unread,
            cells: HashMap::new(),
            origins: BTreeMap::new(),
            origin_of: HashMap::new(),
            makers: HashMap::new(),
            whole: None,
            room: 0,
            entering: HashMap::new(),
            readers: HashMap::new(),
            current: Vec::new(),
            faces: None,
            unnamed: BTreeSet::new(),
            limited: BTreeSet::new(),
            assumed: BTreeSet::new(),
        };
        names.solids = names.stored_solids();
        let mut all = reports
            .read
            .iter()
            .map(|it| names.report_of(it))
            .collect::<Vec<_>>();
        let solid_count = all.iter().filter(|it| !it.solids.is_empty()).count();
        if solid_count == 1 {
            names.report = all.into_iter().find(|it| !it.solids.is_empty());
        } else if solid_count == 0 && all.len() == 1 {
            names.report = all.pop();
        } else {
            names.unread += if solid_count > 1 {
                solid_count
            } else {
                all.len()
            };
        }
        let Some(report) = &names.report else {
            return names;
        };
        names.room = report
            .stored
            .members
            .len()
            .checked_mul(MAX_NAME_NODES_PER_MEMBER)
            .and_then(|nodes| nodes.checked_add(NAME_NODE_FLOOR))
            .unwrap_or(NAME_NODE_FLOOR);
        for body in &names.stated.bodies {
            let mut follower = None;
            for member in body.iter().rev() {
                if report.reads_solid(*member) {
                    follower = Some(*member);
                }
                names.entering.extend(follower.map(|at| (*member, at)));
            }
        }
        names.readers = readers(named, graph, &names.stated.bodies);
        names
    }

    /// Take the faces of `geometry` whose tag the report lists. The last solid
    /// that lists a tag names the face, or else the last other result that
    /// lists it.
    pub(super) fn place(&mut self, geometry: &Topology) {
        let Some(report) = &self.report else {
            return;
        };
        let mut tagged = HashMap::new();
        for (id, member) in report.by_precedence() {
            for tag in &member.tags {
                tagged.entry(*tag).or_insert(id);
            }
        }
        self.current = face_tags(geometry)
            .filter_map(|(face, tag)| Some((face.id.clone(), tag?, *tagged.get(&tag?)?)))
            .collect();
    }

    /// `report` indexed by its solids, if any.
    fn report_of(&self, report: &'r NamingReport) -> Report<'r> {
        let mut solids = HashMap::new();
        let mut last = HashMap::new();
        for result in &report.results {
            let Some(record) = self.named.record(self.graph, result.entity) else {
                continue;
            };
            if record.class() == SOLID {
                solids.insert(result.id, result);
                last.extend(record.object.owner_entity_id().map(|owner| (owner, result)));
            }
        }
        Report {
            stored: report,
            entities: report
                .results
                .iter()
                .map(|result| (result.id, result.entity))
                .collect(),
            solids,
            last,
        }
    }

    /// The stated feature of the stored solid of each body.
    fn stored_solids(&self) -> HashMap<u32, Option<FeatureId>> {
        cadmpeg_core::decode::unique_index(self.stated.features.iter().filter_map(
            |(entity, feature)| {
                let owner = self
                    .named
                    .record(self.graph, *entity)
                    .filter(|record| record.class() == SOLID)
                    .and_then(|record| record.object.owner_entity_id())
                    .and_then(|owner| self.named.record(self.graph, owner))
                    .filter(|owner| BODY_CLASSES.contains(&owner.class()))?;
                Some((owner.entity.entity_id, feature.clone()))
            },
        ))
    }

    /// What the record `entity_id` selects for the feature `user`. A face has
    /// its name in the state that `user` reads.
    pub(super) fn pick(
        &mut self,
        entity_id: u32,
        user: u32,
    ) -> Result<Option<Selected>, CodecError> {
        let Some(record) = self.named.record(self.graph, entity_id) else {
            return Ok(None);
        };
        let Some(label) = self.label_of(record) else {
            return Ok(None);
        };
        let state = self.state(user);
        let picked = self
            .labelled(label, bounding_kind(record.class()), state)?
            .filter(|picked| match &picked.selected {
                Selected::Entity { name, .. } => self.precedes(name, user),
                Selected::Sketch(_) | Selected::Frame { .. } => true,
            });
        let native_ref = record.object.id.clone();
        let Some(picked) = picked else {
            self.unnamed.insert(native_ref);
            return Ok(None);
        };
        if picked.assumed {
            self.assumed.insert(native_ref.clone());
        }
        if picked.limited {
            self.limited.insert(native_ref);
        }
        Ok(Some(picked.selected))
    }

    /// The label record of a selection. An intersection edge selects the edge
    /// that it starts from, and an axis selects the face that has it.
    fn label_of(&self, record: &'r NamedRecord<'a>) -> Option<&'r NamedRecord<'a>> {
        let record = if record.class() == AXIS_OF_FACE {
            self.named.target(record, "Support")?
        } else {
            record
        };
        self.named.target(record, "Label").or_else(|| {
            let initial = self.named.target(record, "AreteInit")?;
            self.named.target(initial, "Label")
        })
    }

    /// The state that `user` reads: the one that enters it, or that enters the
    /// first body member that depends on it or that owns it, so that a name
    /// mentions no feature that needs `user`. It is the current one where no
    /// body member does, and where no solid follows that member.
    fn state(&self, user: u32) -> State {
        let reads_solid = |entity| {
            self.report
                .as_ref()
                .is_some_and(|report| report.reads_solid(entity))
        };
        let mut at = user;
        let mut depends = false;
        for _ in 0..MAX_NAME_DEPTH {
            if reads_solid(at) {
                return State::Entering(at);
            }
            let reader = self.readers.get(&at);
            depends |= reader.is_some();
            if let Some(entered) = reader.and_then(|reader| self.entering.get(reader)) {
                return State::Entering(*entered);
            }
            let owner = self
                .named
                .record(self.graph, at)
                .and_then(|record| record.object.owner_entity_id());
            match owner {
                Some(owner) if owner != at => at = owner,
                Some(_) | None => break,
            }
        }
        if depends && self.entering.is_empty() {
            State::Unread
        } else {
            State::Current
        }
    }

    /// Read the faces of `state` by their origin.
    fn enter(&mut self, state: State) -> Result<(), CodecError> {
        if self
            .faces
            .as_ref()
            .is_some_and(|faces| faces.state == state)
        {
            return Ok(());
        }
        let listed = match (state, &self.report) {
            (State::Current, _) => self.current.iter().map(|(_, _, member)| *member).collect(),
            (State::Entering(user), Some(report)) => report.entering(user),
            (State::Entering(_), None) | (State::Unread, _) => BTreeSet::new(),
        };
        let mut members = HashMap::new();
        for id in listed {
            let Some(origin) = self.origin(id)? else {
                continue;
            };
            let name = self.named_member(id);
            let next = match (members.get(&origin).copied(), name) {
                (None, Some(_)) => Shared::One(id),
                (None, None) => Shared::Unusable(None),
                (Some(Shared::Conflict), _) => Shared::Conflict,
                (Some(Shared::One(other)), None) => Shared::Unusable(Some(other)),
                (Some(Shared::Unusable(first)), None) => Shared::Unusable(first),
                (Some(Shared::Unusable(None)), Some(_)) => Shared::Unusable(Some(id)),
                (Some(Shared::One(other) | Shared::Unusable(Some(other))), Some(name))
                    if self.named_member(other) != Some(name) =>
                {
                    Shared::Conflict
                }
                (Some(current), Some(_)) => current,
            };
            members.insert(origin, next);
        }
        self.faces = Some(Faces { state, members });
        Ok(())
    }

    /// The number of the origin of the report's member `id`, which has a name.
    fn origin(&mut self, id: u32) -> Result<Option<usize>, CodecError> {
        self.member(id)?;
        Ok(self.origin_of.get(&id).copied())
    }

    /// The number of the origin of `label` in the report. A partial name has one
    /// only where every member of the report is read and one member makes all
    /// entities of the report with this name.
    fn origin_of_label(&mut self, label: &Entity) -> Result<Option<usize>, CodecError> {
        if label.partial && self.whole.is_none() {
            let members = self.report.iter().flat_map(|it| it.stored.members.keys());
            let ids = members.copied().collect::<BTreeSet<_>>();
            for id in &ids {
                self.member(*id)?;
            }
            self.whole = Some(
                ids.iter()
                    .all(|id| self.cells.get(id).is_some_and(Option::is_some)),
            );
        }
        if label.partial && self.whole != Some(true) {
            return Ok(None);
        }
        let origin = self.origins.get(&label.origin).copied();
        Ok(origin.filter(|origin| !label.partial || self.makers.get(origin) == Some(&1)))
    }

    /// The face name of the member `id`, where it is read and not assumed.
    fn named_member(&self, id: u32) -> Option<&TopoName> {
        match self.cells.get(&id)?.as_ref()?.as_ref() {
            Cell::Entity(entity) if entity.kind == Some(NameKind::Face) && !entity.assumed => {
                Some(&entity.name)
            }
            _ => None,
        }
    }

    /// The identity of the face `cell`. `None` where no member of the report
    /// that is read has it.
    fn identity(&self, cell: &Cell) -> Option<Identity> {
        match cell {
            Cell::Entity(entity) => self
                .origins
                .get(&entity.origin)
                .filter(|_| !entity.partial && !entity.assumed)
                .copied()
                .map(Identity::Origin),
            Cell::Unmade(body, key) => Some(Identity::Unmade(*body, key.clone())),
            _ => None,
        }
    }

    fn labelled(
        &mut self,
        label: &NamedRecord<'a>,
        kind: Option<NameKind>,
        state: State,
    ) -> Result<Option<Picked>, CodecError> {
        let supports = |names: &[&str]| {
            names
                .iter()
                .flat_map(|name| label.fields().entities(name))
                .map(|entity| self.named.record(self.graph, *entity))
                .collect::<Option<Vec<_>>>()
        };
        let mut limits = limited(label);
        let side = match (label.class(), kind) {
            ("BrpRsur", None) => self.side(label, state)?,
            ("BrpIRedge", None) => {
                let Some(sides) = supports(&["_Supports", "_LeftSupport", "_RightSupport"]) else {
                    return Ok(None);
                };
                limits |= sides.iter().any(|side| limited(side));
                match sides.as_slice() {
                    [_, _] => self.between(&sides, state)?,
                    _ => None,
                }
            }
            ("BrpVertex", Some(NameKind::Vertex)) => {
                let Some(sides) = supports(&["_Supports"]) else {
                    return Ok(None);
                };
                limits |= sides.iter().any(|side| limited(side));
                self.shared_point(&sides)?.map(|selected| Side {
                    selected,
                    assumed: false,
                })
            }
            ("BrpVertex", None) => {
                let Some(sides) = supports(&["_Supports"]) else {
                    return Ok(None);
                };
                limits |= sides.iter().any(|side| limited(side));
                self.meeting(&sides, state)?
            }
            ("BrpBRedge" | "BrpWire", Some(kind)) => self.bounding(label, kind)?,
            _ => None,
        };
        Ok(side.map(|Side { selected, assumed }| Picked {
            selected,
            limited: limits,
            assumed,
        }))
    }

    /// The face of a body, or the plane of an axis system, that a `BrpRsur`
    /// record selects. A label does not tell the features that changed the
    /// face, so the name that all members of the state with this label share
    /// has them. The label itself is the name where these members differ or
    /// where there is none.
    fn side(&mut self, side: &NamedRecord<'a>, state: State) -> Result<Option<Side>, CodecError> {
        if side.class() != FACE_LABEL {
            return Ok(None);
        }
        let supported = self.supported(side, NameKind::Face)?;
        let label = match supported.as_deref() {
            Some(Cell::Entity(label)) => label,
            Some(Cell::Plane(feature, entity)) => {
                return Ok(Some(Side {
                    selected: Selected::Frame {
                        feature: feature.clone(),
                        entity: *entity,
                    },
                    assumed: false,
                }));
            }
            _ => return Ok(None),
        };
        self.enter(state)?;
        let shared = self
            .origin_of_label(label)?
            .and_then(|origin| self.faces.as_ref()?.members.get(&origin));
        let (name, keep_maker) = match shared {
            Some(Shared::One(member)) => (self.named_member(*member).cloned(), false),
            Some(Shared::Conflict) => (None, false),
            Some(Shared::Unusable(_)) | None => (None, true),
        };
        Ok(Some(Side {
            assumed: label.partial || label.assumed,
            selected: Selected::Entity {
                maker: if keep_maker {
                    maker(&label.name).cloned()
                } else {
                    None
                },
                name: name.unwrap_or_else(|| label.name.clone()),
            },
        }))
    }

    /// What the location that `label` selects names.
    fn supported(
        &self,
        label: &NamedRecord<'a>,
        kind: NameKind,
    ) -> Result<Option<Rc<Cell>>, CodecError> {
        match self.named.target(label, "_Support") {
            Some(location) => self.location(location, kind),
            None => Ok(None),
        }
    }

    /// The edge between two faces, or the axis between two planes of an axis
    /// system.
    fn between(
        &mut self,
        sides: &[&'r NamedRecord<'a>],
        state: State,
    ) -> Result<Option<Side>, CodecError> {
        let Some(sides) = self.sides(sides, state)? else {
            return Ok(None);
        };
        Ok(match sides {
            Sides::Faces {
                names,
                maker,
                assumed,
            } => (names.len() == 2).then(|| Side {
                selected: Selected::Entity {
                    name: between(names),
                    maker,
                },
                assumed,
            }),
            Sides::Planes(feature, planes) => {
                use PrincipalEntity::{XAxis, XyPlane, XzPlane, YAxis, YzPlane, ZAxis};
                let entity = match planes.into_iter().collect::<Vec<_>>().as_slice() {
                    [XyPlane, XzPlane] => XAxis,
                    [XyPlane, YzPlane] => YAxis,
                    [XzPlane, YzPlane] => ZAxis,
                    _ => return Ok(None),
                };
                Some(Side {
                    selected: Selected::Frame { feature, entity },
                    assumed: false,
                })
            }
        })
    }

    /// The vertex where faces meet, or the origin of an axis system. A border
    /// edge that also ends at the vertex is no part of the name.
    fn meeting(
        &mut self,
        sides: &[&'r NamedRecord<'a>],
        state: State,
    ) -> Result<Option<Side>, CodecError> {
        let faces = sides
            .iter()
            .filter(|side| side.class() == FACE_LABEL)
            .copied()
            .collect::<Vec<_>>();
        let borders = faces.len() != sides.len();
        if borders
            && sides
                .iter()
                .any(|side| !SIDE_LABELS.contains(&side.class()))
        {
            return Ok(None);
        }
        let Some(sides) = self.sides(&faces, state)? else {
            return Ok(None);
        };
        Ok(match sides {
            Sides::Faces {
                names,
                maker,
                assumed,
            } => (names.len() > 1).then_some(Side {
                selected: Selected::Entity {
                    name: TopoName::Meeting {
                        faces: names,
                        index: None,
                    },
                    maker,
                },
                assumed: assumed || borders,
            }),
            Sides::Planes(feature, planes) => (planes.len() == 3 && !borders).then_some(Side {
                selected: Selected::Frame {
                    feature,
                    entity: PrincipalEntity::Origin,
                },
                assumed: false,
            }),
        })
    }

    /// The faces, or the planes of one axis system, that `sides` select.
    fn sides(
        &mut self,
        sides: &[&'r NamedRecord<'a>],
        state: State,
    ) -> Result<Option<Sides>, CodecError> {
        let mut names = BTreeSet::new();
        let mut makers = BTreeSet::new();
        let mut systems = BTreeSet::new();
        let mut planes = BTreeSet::new();
        let mut assumed = false;
        for side in sides {
            let Some(side) = self.side(side, state)? else {
                return Ok(None);
            };
            assumed |= side.assumed;
            match side.selected {
                Selected::Entity { name, maker } => {
                    names.insert(name);
                    makers.insert(maker);
                }
                Selected::Frame { feature, entity } => {
                    systems.insert(feature);
                    planes.insert(entity);
                }
                Selected::Sketch(_) => return Ok(None),
            }
        }
        let system = systems.pop_first();
        Ok(match (system, systems.is_empty(), names.is_empty()) {
            (Some(system), true, true) => Some(Sides::Planes(system, planes)),
            (None, _, false) => {
                let maker = makers.pop_first().flatten();
                Some(Sides::Faces {
                    names,
                    maker: maker.filter(|_| makers.is_empty()),
                    assumed,
                })
            }
            _ => None,
        })
    }

    /// The sketch point at which the two elements that `sides` select meet:
    /// the one point record that both have as an end.
    fn shared_point(&self, sides: &[&'r NamedRecord<'a>]) -> Result<Option<Selected>, CodecError> {
        let mut ends = Vec::new();
        for side in sides {
            let supported = self.supported(side, NameKind::Edge)?;
            let Some(Cell::Element(Some(element))) = supported.as_deref() else {
                return Ok(None);
            };
            let Some(record) = self.named.record(self.graph, element.entity) else {
                return Ok(None);
            };
            ends.push(
                ["StartPoint", "EndPoint"]
                    .into_iter()
                    .filter_map(|name| record.fields().entity(name))
                    .collect::<BTreeSet<_>>(),
            );
        }
        let [first, second] = ends.as_slice() else {
            return Ok(None);
        };
        let mut shared = first.intersection(second);
        let (Some(point), None) = (shared.next(), shared.next()) else {
            return Ok(None);
        };
        Ok(self
            .recorded
            .get(point)
            .map(|point| Selected::Sketch(point.pick.clone())))
    }

    /// The element of a sketch, or the edge or the vertex of a feature, that
    /// one location of `label` names.
    fn bounding(
        &self,
        label: &NamedRecord<'a>,
        kind: NameKind,
    ) -> Result<Option<Side>, CodecError> {
        Ok(match self.supported(label, kind)?.as_deref() {
            Some(Cell::Element(Some(element))) => Some(Side {
                selected: Selected::Sketch(element.pick.clone()),
                assumed: false,
            }),
            Some(Cell::Entity(entity)) => Some(Side {
                assumed: entity.partial || entity.assumed,
                selected: Selected::Entity {
                    maker: maker(&entity.name).cloned(),
                    name: entity.name.clone(),
                },
            }),
            _ => None,
        })
    }

    /// What the record `location` names. `kind` is the kind of the entity that
    /// the label selects.
    fn location(
        &self,
        location: &NamedRecord<'a>,
        kind: NameKind,
    ) -> Result<Option<Rc<Cell>>, CodecError> {
        let mut room = MAX_LABEL_NAME_NODES;
        let cell = self.evaluated(location, kind, &mut room);
        self.ctx.charge_entities(
            u64_from_index(MAX_LABEL_NAME_NODES - room),
            "name a CATIA selection",
        )?;
        Ok(cell)
    }

    fn evaluated(
        &self,
        location: &NamedRecord<'a>,
        kind: NameKind,
        room: &mut usize,
    ) -> Option<Rc<Cell>> {
        let (nodes, entities) = self.nodes(location)?;
        let mut kinds = vec![None; nodes.len()];
        let mut keys = nodes
            .iter()
            .map(|node| node.key.as_ref())
            .collect::<Vec<_>>();
        kinds[0] = Some(kind);
        // A node opens before its children.
        for (index, node) in nodes.iter().enumerate() {
            let kind = kinds[index]?;
            let kind = self.source_kind(entities[index], kind, node.children.len());
            if node.kind == Kind::Thickness {
                if let [child] = node.children.as_slice() {
                    if nodes[*child].kind == Kind::Entity && nodes[*child].key.is_empty() {
                        keys[*child] = node.key.as_ref();
                    }
                }
            }
            for child in &node.children {
                if kinds[*child].is_none() {
                    let own = entities[*child].and_then(|entity| self.own_kind(entity));
                    kinds[*child] = Some(own.unwrap_or(kind));
                }
            }
        }
        let mut cells = vec![None::<Rc<Cell>>; nodes.len()];
        for index in closing_order(&nodes) {
            let node = &nodes[index];
            let sources = node
                .children
                .iter()
                .map(|child| cells.get(*child)?.as_ref())
                .collect::<Option<Vec<_>>>()?;
            let child_entities = node
                .children
                .iter()
                .map(|child| entities[*child])
                .collect::<Vec<_>>();
            let cell = match (node.kind, entities[index]) {
                (Kind::Entity, Some(entity)) => self.cell(
                    entity,
                    keys[index],
                    &sources,
                    &child_entities,
                    kinds[index]?,
                    room,
                ),
                (Kind::Merged, None) => {
                    let raw = sources.iter().copied().map(Rc::as_ref).collect::<Vec<_>>();
                    merged(None, &raw, room).map(Rc::new)
                }
                (Kind::Thickness, None) => match (node.children.as_slice(), sources.as_slice()) {
                    ([child], [source]) if nodes[*child].kind == Kind::Entity => {
                        if nodes[*child].key.is_empty() {
                            Some(Rc::clone(source))
                        } else {
                            Some(assume_shared(source))
                        }
                    }
                    _ => None,
                },
                _ => None,
            };
            cells[index] = Some(cell.unwrap_or_else(|| Rc::new(Cell::Unnamed)));
        }
        let outer = cells.swap_remove(0)?;
        match outer.as_ref() {
            Cell::Entity(entity) => entity.kind == Some(kind),
            Cell::Unnamed | Cell::Placed(_) => false,
            Cell::Element(_) | Cell::Plane(..) | Cell::Unmade(..) => true,
        }
        .then_some(outer)
    }

    /// The nodes of `location` in the order in which they open, and the entity
    /// of each one: those of its text, or those of the inline records that it
    /// opens.
    fn nodes(&self, location: &NamedRecord<'a>) -> Option<Nodes<'a>> {
        let stored = location.properties().octets("_Label");
        if stored.is_empty() {
            return opened(location.entity.entity_id, |id| {
                inline_location::read(self.named.record(self.graph, id)?)
            });
        }
        let text = std::str::from_utf8(stored).ok()?;
        let nodes = parse(text)?;
        let mut listed = location.fields().entities("_SpecList").iter();
        // The nodes take their entities in the order in which they open.
        let entities = nodes
            .iter()
            .map(|node| match node.kind {
                Kind::Entity => listed.next().copied().map(Some),
                Kind::Merged | Kind::Thickness => Some(None),
            })
            .collect::<Option<Vec<_>>>()?;
        listed.next().is_none().then_some((nodes, entities))
    }

    /// The kind of the entities that a node of `count` sources, which names an
    /// entity of `kind`, derives from. An edge or a vertex of several sources
    /// lies on faces.
    fn source_kind(&self, entity: Option<u32>, kind: NameKind, count: usize) -> NameKind {
        let class = entity
            .and_then(|entity| self.named.record(self.graph, entity))
            .map_or("", |record| record.class());
        if count > 1 && (CUTS.contains(&class) || selects(class)) {
            NameKind::Face
        } else {
            kind
        }
    }

    /// The kind of each entity that the record `entity` makes, where its class
    /// tells it.
    fn own_kind(&self, entity: u32) -> Option<NameKind> {
        let class = self.named.record(self.graph, entity)?.class();
        if selects(class) {
            return match class {
                _ if class.ends_with("VERTEX") => Some(NameKind::Vertex),
                _ if class.ends_with("EDGE") => Some(NameKind::Edge),
                _ if class.ends_with("SUR") => Some(NameKind::Face),
                _ => None,
            };
        }
        match classes::operation(class) {
            Operation::Point => Some(NameKind::Vertex),
            Operation::Curve(_) | Operation::Shape(OperationFamily::Curve) => Some(NameKind::Edge),
            Operation::Stored if class == "GSMMonoDim" => Some(NameKind::Edge),
            Operation::Stored if class == "GSMZeroDim" => Some(NameKind::Vertex),
            _ => None,
        }
    }

    /// Read the cell of the report's member `id` and of the members that it
    /// derives from.
    fn member(&mut self, id: u32) -> Result<(), CodecError> {
        let Some(report) = self.report.as_ref().map(|report| report.stored) else {
            return Ok(());
        };
        let room = self.room;
        let mut open = vec![id];
        let mut entered = HashSet::new();
        while let Some(&top) = open.last() {
            if self.cells.contains_key(&top) {
                open.pop();
                continue;
            }
            let member = report.members.get(&top);
            let pending = member
                .into_iter()
                .flat_map(|member| &member.sources)
                .filter(|source| !self.cells.contains_key(source))
                .copied()
                .collect::<Vec<_>>();
            if !pending.is_empty() && entered.insert(top) {
                open.extend(pending);
                continue;
            }
            let mut left = self.room;
            let cell = member
                .filter(|_| pending.is_empty())
                .and_then(|member| self.reported(member, &mut left));
            self.room = left;
            if let Some(Cell::Entity(entity)) = cell.as_deref() {
                let next = self.origins.len();
                let origin = match self.origins.get(&entity.origin) {
                    Some(origin) => *origin,
                    None => *self.origins.entry(entity.origin.clone()).or_insert(next),
                };
                let derived = member
                    .into_iter()
                    .flat_map(|member| &member.sources)
                    .any(|source| self.origin_of.get(source) == Some(&origin));
                if !derived {
                    *self.makers.entry(origin).or_default() += 1;
                }
                self.origin_of.insert(top, origin);
            }
            self.cells.insert(top, cell);
            open.pop();
        }
        self.ctx
            .charge_entities(u64_from_index(room - self.room), "name a CATIA report cell")
    }

    /// The cell of `member`, whose sources have cells.
    fn reported(&self, member: &ReportMember, room: &mut usize) -> Option<Rc<Cell>> {
        let report = self.report.as_ref()?;
        let entity = *report.entities.get(&member.result)?;
        let key = member.key.text()?;
        let unnamed = Rc::new(Cell::Unnamed);
        let sources = member
            .sources
            .iter()
            .map(|source| {
                self.cells
                    .get(source)
                    .and_then(Option::as_ref)
                    .unwrap_or(&unnamed)
            })
            .collect::<Vec<_>>();
        let child_entities = member
            .sources
            .iter()
            .map(|source| {
                let source = report.stored.members.get(source)?;
                report.entities.get(&source.result).copied()
            })
            .collect::<Vec<_>>();
        let kind = self.own_kind(entity).unwrap_or(NameKind::Face);
        self.cell(entity, &key, &sources, &child_entities, kind, room)
            .filter(|cell| !matches!(cell.as_ref(), Cell::Unnamed))
    }

    /// The record that makes the cells of `entity`. A solid or a sheet-metal
    /// topology store stands for its owner.
    fn maker(&self, entity: u32) -> Option<&'r NamedRecord<'a>> {
        let record = self.named.record(self.graph, entity)?;
        if matches!(record.class(), SOLID | SURFACE_SOLID) {
            let owner = record.object.owner_entity_id()?;
            return self.named.record(self.graph, owner);
        }
        if record.class() == TOPO_STORAGE {
            let owner = self.shm_owners.get(&entity).copied().flatten()?;
            return self.named.record(self.graph, owner);
        }
        Some(record)
    }

    /// The cell with `key` that the record `entity` makes from `sources`, a
    /// part of the name of an entity of `kind`.
    fn cell(
        &self,
        entity: u32,
        key: &str,
        sources: &[&Rc<Cell>],
        child_entities: &[Option<u32>],
        kind: NameKind,
        room: &mut usize,
    ) -> Option<Rc<Cell>> {
        let record = self.maker(entity)?;
        let class = record.class();
        if class == POSITION || selects(class) {
            return key
                .is_empty()
                .then(|| passed(class, sources, kind, room))
                .flatten();
        }
        let sources = sources.iter().copied().map(Rc::as_ref).collect::<Vec<_>>();
        if BODY_CLASSES.contains(&class) {
            return self
                .stored_face(entity, record, key, &sources, kind, room)
                .map(Rc::new);
        }
        let entity = record.entity.entity_id;
        if classes::is_sketch(class) || class == WIRES {
            return Some(Rc::new(self.sketch_element(entity, key, child_entities)));
        }
        if class == classes::AXIS_SYSTEM {
            let plane = match key {
                "1" => PrincipalEntity::XyPlane,
                "2" => PrincipalEntity::YzPlane,
                "3" => PrincipalEntity::XzPlane,
                _ => return None,
            };
            let feature = self.stated.features.get(&entity)?;
            return sources
                .is_empty()
                .then(|| Rc::new(Cell::Plane(feature.clone(), plane)));
        }
        let feature = self.stated.features.get(&entity)?;
        let made = Making {
            record,
            feature,
            key,
            kind,
        };
        if kind == NameKind::Face {
            self.face(&made, &sources, room)
        } else {
            self.edge_or_vertex(&made, &sources, room)
        }
        .map(Rc::new)
    }

    /// The element of `sketch` with `key`, or the unique element of the
    /// projected, intersected, or offset set that an empty-key node wraps.
    fn sketch_element(&self, sketch: u32, key: &str, children: &[Option<u32>]) -> Cell {
        if key.is_empty() {
            if let [Some(child)] = children {
                if let Some(element) = self
                    .projected_sets
                    .get(child)
                    .filter(|element| element.sketch == sketch)
                {
                    return Cell::Element(Some(element.clone()));
                }
            }
        }
        let element = key
            .parse()
            .ok()
            .and_then(|number| self.elements.get(&(sketch, number)));
        Cell::Element(element.cloned())
    }

    /// The face with `key` of `body`, whose stored solid makes it. `entity` is
    /// the body or its solid. A body without a key copies the face of its one
    /// source.
    fn stored_face(
        &self,
        entity: u32,
        body: &NamedRecord<'a>,
        key: &str,
        sources: &[&Cell],
        kind: NameKind,
        room: &mut usize,
    ) -> Option<Cell> {
        let body = body.entity.entity_id;
        let solid = match self
            .named
            .record(self.graph, entity)
            .map(NamedRecord::class)
        {
            Some(SOLID) => self.stated.features.get(&entity),
            Some(SURFACE_SOLID) => None,
            _ => self.solids.get(&body).and_then(Option::as_ref),
        }
        .filter(|_| kind == NameKind::Face);
        match (solid, sources, stored_index(key)) {
            (Some(solid), [], Some(index)) => made(stored(kind, solid, index), room),
            (_, [], _) => Some(Cell::Unmade(body, key.to_owned())),
            (Some(solid), [Cell::Entity(face)], _) if key.is_empty() && face.kind == Some(kind) => {
                modified(solid, &[face], room).map(Cell::assume)
            }
            _ => None,
        }
    }

    fn face(&self, made_by: &Making<'_, 'a>, sources: &[&Cell], room: &mut usize) -> Option<Cell> {
        let Making {
            record,
            feature,
            key,
            ..
        } = *made_by;
        let class = record.class();
        let operation = classes::operation(class);
        let makes_faces = !matches!(
            operation,
            Operation::Point
                | Operation::Plane
                | Operation::AxisSystem
                | Operation::Origin { .. }
                | Operation::Curve(_)
        );
        makes_faces.then_some(())?;
        let mut faces = Vec::new();
        let mut elements = Vec::new();
        for source in sources {
            match source {
                Cell::Element(element) => elements.push(element),
                Cell::Entity(face) if face.kind == Some(NameKind::Face) => faces.push(face),
                _ => return self.partly(made_by, sources, room),
            }
        }
        let generated = |role, generator| generated(NameKind::Face, feature, role, generator);
        if key.is_empty() {
            return match (faces.as_slice(), elements.as_slice()) {
                ([], []) => made(generated(None, None), room),
                ([_], []) => modified(feature, &faces, room),
                (_, []) if BLENDS.contains(&class) => {
                    let blend = |mut between: Vec<TopoName>| {
                        between.sort_unstable();
                        TopoName::Blend {
                            feature: feature.clone(),
                            between,
                            index: None,
                        }
                    };
                    made_from(&faces, room, blend, blend)
                }
                (_, []) if merges(class) => merged(Some(feature), sources, room),
                _ => self.partly(made_by, sources, room),
            };
        }
        if let Some((first, second)) = key.split_once('-') {
            let ([_], []) = (faces.as_slice(), elements.as_slice()) else {
                return None;
            };
            return self.copied(record, feature, (first, second), &faces, room);
        }
        if class == "GSMBiDim" && sources.is_empty() {
            if let Some(index) = key.strip_prefix('*').and_then(|_| stored_index(key)) {
                return made(stored(NameKind::Face, feature, index), room);
            }
        }
        let other = numbered_role(key)?;
        match (faces.as_slice(), elements.as_slice()) {
            ([], []) => made(generated(Some(role(class, key, false)?), None), room),
            ([], [element]) => {
                let role = role(class, key, true)?;
                of_element(NameKind::Face, feature, Some(role), element.as_ref(), room)
            }
            ([_], [])
                if matches!(class, "Shell" | "ThickSurface")
                    || classes::SHEET_METAL.contains(&class) =>
            {
                let role = role(class, key, true).unwrap_or(other);
                let offset = |mut names: Vec<TopoName>| {
                    let of = Generator::Entity(Box::new(names.swap_remove(0)));
                    generated(Some(role.clone()), Some(of))
                };
                made_from(&faces, room, offset, offset)
            }
            (_, []) if PATTERNS.contains(&class) => {
                merged(Some(feature), sources, room).map(Cell::assume)
            }
            _ => self.partly(made_by, sources, room),
        }
    }

    /// The edge or the vertex that `made_by` tells, from `sources`.
    fn edge_or_vertex(
        &self,
        made_by: &Making<'_, 'a>,
        sources: &[&Cell],
        room: &mut usize,
    ) -> Option<Cell> {
        let Making {
            record,
            feature,
            key,
            kind,
        } = *made_by;
        let class = record.class();
        let operation = classes::operation(class);
        let makes_it = match operation {
            Operation::Point => kind == NameKind::Vertex,
            Operation::Plane | Operation::Origin { .. } => false,
            _ => true,
        };
        makes_it.then_some(())?;
        let generated = |role, generator| generated(kind, feature, role, generator);
        match (key, sources) {
            ("", []) => made(generated(None, None), room),
            ("", [Cell::Element(Some(element))]) if KEEPS.contains(&class) => {
                of_element(kind, feature, None, Some(element), room)
            }
            ("", [Cell::Entity(entity)]) if KEEPS.contains(&class) && entity.kind == Some(kind) => {
                modified(feature, &[entity], room)
            }
            ("", [Cell::Entity(first), Cell::Entity(second)])
                if CUTS.contains(&class) && kind == NameKind::Edge =>
            {
                edge_between(first, second, room)
            }
            (key, [])
                if matches!(
                    (class, kind),
                    ("GSMBiDim" | "GSMMonoDim", NameKind::Edge)
                        | ("GSMBiDim" | "GSMMonoDim" | "GSMZeroDim", NameKind::Vertex)
                ) && key.starts_with('*') =>
            {
                made(stored(kind, feature, stored_index(key)?), room)
            }
            (key, []) => made(generated(Some(numbered_role(key)?), None), room),
            (key, [Cell::Element(element)]) if numbered_role(key).is_some() => {
                of_element(kind, feature, numbered_role(key), element.as_ref(), room)
            }
            (key, [Cell::Entity(entity)]) if PATTERNS.contains(&class) => {
                self.copied(record, feature, key.split_once('-')?, &[entity], room)
            }
            _ => self.partly(made_by, sources, room),
        }
    }

    /// The entity that `made_by` tells, which derives from `sources`, by its
    /// feature, its key, and the one source that generates it. The name leaves
    /// out the other sources, such as the guide curve of a sweep. `None` for a
    /// feature that only changes the entities it reads.
    fn partly(
        &self,
        made_by: &Making<'_, 'a>,
        sources: &[&Cell],
        room: &mut usize,
    ) -> Option<Cell> {
        let Making {
            record,
            feature,
            key,
            kind,
        } = *made_by;
        let class = record.class();
        generates(class).then_some(())?;
        let role = match key {
            "" => None,
            key => Some(role(class, key, true).or_else(|| paired_role(key))?),
        };
        let name = |generator| generated(kind, feature, role.clone(), generator);
        let cell = match self.generator(record, sources) {
            Some(Cell::Element(element)) => {
                of_element(kind, feature, role.clone(), element.as_ref(), room)
            }
            Some(Cell::Entity(entity)) => {
                let of = |mut names: Vec<TopoName>| {
                    name(Some(Generator::Entity(Box::new(names.swap_remove(0)))))
                };
                made_from(&[entity], room, of, of)
            }
            _ => made(name(None), room).map(|cell| cell.leaving_out(!sources.is_empty())),
        };
        cell.map(|cell| cell.leaving_out(sources.len() > 1).assume())
    }

    /// The source among `sources` that generates the entity of the feature
    /// `record`: the placed profile of a sweep, the element of the profile of a
    /// rib, the one element of a sketch, or the only source.
    fn generator<'c>(&self, record: &NamedRecord<'a>, sources: &[&'c Cell]) -> Option<&'c Cell> {
        let one = |admits: &dyn Fn(&Cell) -> bool| {
            let mut found = sources.iter().copied().filter(|source| admits(source));
            found.next().filter(|_| found.next().is_none())
        };
        if let Some(Cell::Placed(profile)) = one(&|source| matches!(source, Cell::Placed(_))) {
            return Some(profile);
        }
        let profile = self.named.target(record, "Profile").and_then(|profile| {
            match profile.fields().entities("ProfileList") {
                [only] => Some(*only),
                _ => None,
            }
        });
        one(&|source| match source {
            Cell::Element(Some(element)) => Some(element.sketch) == profile,
            _ => false,
        })
        .or_else(|| one(&|source| matches!(source, Cell::Element(Some(_)))))
        .or_else(|| one(&|_| true))
    }

    /// The copy that the pattern `record` makes of the one entity of `of`.
    fn copied(
        &self,
        record: &NamedRecord<'a>,
        feature: &FeatureId,
        (first, second): (&str, &str),
        of: &[&Entity],
        room: &mut usize,
    ) -> Option<Cell> {
        let instance = self.instance(record, first.parse().ok()?, second.parse().ok()?)?;
        let copy = |mut names: Vec<TopoName>| TopoName::Instance {
            feature: feature.clone(),
            instance: instance.clone(),
            of: Box::new(names.swap_remove(0)),
        };
        made_from(of, room, copy, copy)
    }

    /// The instance coordinates of the key `first-second` of a pattern whose
    /// seed is the first instance. A rectangular key counts along the first
    /// and the second direction, and a circular key along the radius and the
    /// turn.
    fn instance(
        &self,
        pattern: &NamedRecord<'a>,
        first: i32,
        second: i32,
    ) -> Option<InstanceIndex> {
        let class = pattern.class();
        PATTERNS.contains(&class).then_some(())?;
        let selects = |name| self.named.target(pattern, name);
        let opens = |name| {
            selects(name).is_none_or(|position| {
                matches!(position.value().and_then(|value| value.integer()), Some(1))
            })
        };
        let index = if class == "RectPattern" {
            (opens("i") && opens("j")).then_some(())?;
            [("Line1", first), ("Line2", second)]
                .into_iter()
                .filter_map(|(line, steps)| match (selects(line), steps) {
                    (Some(_), steps) => Some(Some(steps)),
                    (None, 0) => None,
                    (None, _) => Some(None),
                })
                .collect::<Option<Vec<_>>>()?
        } else {
            (opens("AngularPosition") && opens("RadialPosition")).then_some(())?;
            selects("Direction")?;
            vec![second, first]
        };
        index
            .iter()
            .any(|steps| *steps != 0)
            .then_some(InstanceIndex(index))
    }

    /// Whether the feature `user` follows each feature that `name` mentions
    /// and that the same set lists.
    fn precedes(&self, name: &TopoName, user: u32) -> bool {
        let place = |feature| self.stated.places.get(feature);
        let Some((set, position)) = self.stated.features.get(&user).and_then(place) else {
            return true;
        };
        mentioned(name)
            .into_iter()
            .filter_map(place)
            .all(|(in_set, at)| in_set != set || at < position)
    }

    /// The sketch element that a `BrpWire` label names.
    pub(super) fn wire(
        &self,
        edge: &NamedRecord<'a>,
    ) -> Result<Option<SketchEntityId>, CodecError> {
        let Some(label) = self
            .named
            .target(edge, "Label")
            .filter(|label| label.class() == "BrpWire")
        else {
            return Ok(None);
        };
        Ok(match self.supported(label, NameKind::Edge)?.as_deref() {
            Some(Cell::Element(Some(element))) => match &element.pick.target {
                PickTarget::SketchEntity(id) => Some(id.clone()),
                _ => None,
            },
            _ => None,
        })
    }

    /// Name the selection `native_ref` as one without its stored limits.
    pub(super) fn limit(&mut self, native_ref: &str) {
        self.limited.insert(native_ref.to_owned());
    }

    /// The names of the current faces.
    pub(super) fn current(&mut self) -> Result<NameTable, CodecError> {
        let mut entries = BTreeMap::new();
        for (face, tag, member) in std::mem::take(&mut self.current) {
            self.member(member)?;
            let cell = self
                .cells
                .get(&member)
                .and_then(Option::as_ref)
                .map(Rc::as_ref);
            let name = match cell {
                Some(Cell::Entity(entity))
                    if !entity.assumed && entity.kind == Some(NameKind::Face) =>
                {
                    if entity.partial {
                        self.assumed.insert(face.as_str().to_owned());
                    }
                    Some(entity.name.clone())
                }
                _ => None,
            };
            if name.is_none() && !matches!(cell, Some(Cell::Unmade(..))) {
                self.unnamed.insert(face.as_str().to_owned());
            }
            entries.insert(
                EntityRef::Face(face.clone()),
                NameEntry {
                    name,
                    native: Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("catia"),
                        value: NativeNameValue::Integers(vec![i64::from(tag)]),
                    }),
                },
            );
        }
        Ok(NameTable::from(entries))
    }

    /// The current faces that each selection record of a face names, by the
    /// record's entity.
    pub(super) fn selected_faces(&mut self) -> Result<BTreeMap<u32, Vec<FaceId>>, CodecError> {
        let mut faces = HashMap::<Identity, Vec<FaceId>>::new();
        for (face, _, member) in self.current.clone() {
            self.member(member)?;
            let cell = self
                .cells
                .get(&member)
                .and_then(Option::as_ref)
                .map(Rc::as_ref);
            if let Some(identity) = cell.and_then(|cell| self.identity(cell)) {
                faces.entry(identity).or_default().push(face);
            }
        }
        let mut selected = BTreeMap::new();
        let graphs = self.named.graphs().iter();
        for graph in graphs.filter(|graph| graph.id == self.graph) {
            for record in self.named.records(graph) {
                let Some(label) = Some(record)
                    .filter(|record| FACES.contains(&record.class()))
                    .and_then(|record| self.named.target(record, "Label"))
                    .filter(|label| label.class() == "BrpRsur" && !limited(label))
                else {
                    continue;
                };
                let identity = self
                    .supported(label, NameKind::Face)?
                    .and_then(|cell| self.identity(&cell));
                if let Some(faces) = identity.and_then(|identity| faces.get(&identity)) {
                    self.ctx.charge_entities(
                        u64_from_index(faces.len()),
                        "resolve a CATIA selection of a face",
                    )?;
                    selected.insert(record.entity.entity_id, faces.clone());
                }
            }
        }
        Ok(selected)
    }

    pub(super) fn push_to(self, losses: &mut Vec<LossNote>) {
        if self.unread != 0 {
            losses.push(CatiaLossCode::DesignNamesUnstated.note(format!(
                "the current faces have no name: {} naming report(s) have no reading, or are not the part's only report",
                self.unread
            )));
        }
        for (records, code, statement) in [
            (
                self.unnamed,
                CatiaLossCode::DesignNamesUnstated,
                "face(s) or selection(s) with a stored name that is not read are stated by their native name",
            ),
            (
                self.limited,
                CatiaLossCode::DesignPickLimitsUnread,
                "selection(s) of an edge or a face are stated without the limits that select a part of it",
            ),
            (
                self.assumed,
                CatiaLossCode::DesignNameFormAssumed,
                "face(s) or selection(s) are stated by a name that leaves out a part of the stored name, or whose form has an assumed reading",
            ),
        ] {
            if !records.is_empty() {
                let records = records.into_iter().collect::<Vec<_>>();
                losses.push(code.note(format!(
                    "{} {statement}: {}",
                    records.len(),
                    identity_statement(&records),
                )));
            }
        }
    }
}

/// The unique owning feature of each `CATSHM_FeatForTopoStorage`, and the
/// unique decoded element of each projected, intersected, or offset sketch set.
fn indexed_children(
    named: &NamedRecords<'_>,
    graph: &str,
    recorded: &HashMap<u32, Element>,
) -> (HashMap<u32, Option<u32>>, HashMap<u32, Element>) {
    let mut shm_links = Vec::new();
    let mut projected_sets = HashMap::new();
    for graph_record in named.graphs().iter().filter(|it| it.id == graph) {
        for record in named.records(graph_record) {
            let class = record.class();
            if matches!(class, "ShortBrpLocation" | "BrpLocation" | TOPO_STORAGE) {
                continue;
            }
            let members = record.fields().entities("_FtrList");
            if is_projection_set(class) {
                let mut found = members.iter().filter_map(|id| recorded.get(id));
                if let (Some(only), None) = (found.next(), found.next()) {
                    projected_sets.insert(record.entity.entity_id, only.clone());
                }
                continue;
            }
            for &member in members {
                if named
                    .record(graph, member)
                    .is_some_and(|target| target.class() == TOPO_STORAGE)
                {
                    shm_links.push((member, record.entity.entity_id));
                }
            }
        }
    }
    (
        cadmpeg_core::decode::unique_index(shm_links),
        projected_sets,
    )
}

fn is_projection_set(class: &str) -> bool {
    matches!(
        class,
        "R21ProjectedGeometrySet"
            | "R7ProjectedGeometrySet"
            | "R6ProjectedGeometrySet"
            | "Projected3DGeometrySet"
            | "ProjectedGeomSet"
            | "R21IntersectedGeometrySet"
            | "R7IntersectedGeometrySet"
            | "R6IntersectedGeometrySet"
            | "Intersected3DGeometrySet"
            | "IntersectedGeomSet"
            | "OffsetGeometrySet"
            | "Offset"
    )
}

/// The first member of `bodies` whose fields lead to each record. A body or a
/// set is no operand of a member.
fn readers(named: &NamedRecords<'_>, graph: &str, bodies: &[Vec<u32>]) -> HashMap<u32, u32> {
    let mut readers = HashMap::new();
    for member in bodies.iter().flatten() {
        let mut open = vec![*member];
        while let Some(entity) = open.pop() {
            let record = named
                .record(graph, entity)
                .filter(|record| !BODY_CLASSES.contains(&record.class()));
            if let (Some(record), false) = (record, readers.contains_key(&entity)) {
                readers.insert(entity, *member);
                open.extend(record.fields().all());
            }
        }
    }
    readers
}

/// The elements that `of` gives for each of `sketches`, by their entity record.
fn elements<'s, I: Iterator<Item = (&'s SketchEntityId, &'s str)>>(
    sketches: &BTreeMap<u32, &'s SketchRecord>,
    entities: &HashMap<&str, u32>,
    of: impl Fn(&'s SketchRecord) -> I,
) -> HashMap<u32, Element> {
    let mut elements = HashMap::new();
    for (owner, sketch) in sketches {
        for (id, native_ref) in of(sketch) {
            if let Some(entity) = entities.get(native_ref) {
                let element = Element {
                    sketch: *owner,
                    entity: *entity,
                    pick: SketchPick {
                        sketch: sketch.id.clone(),
                        target: PickTarget::SketchEntity(id.clone()),
                    },
                };
                elements.insert(*entity, element);
            }
        }
    }
    elements
}

/// The curves, the points, and the splines of `sketch` with their record.
fn stored_elements(sketch: &SketchRecord) -> impl Iterator<Item = (&SketchEntityId, &str)> {
    let curves = sketch.curves.iter();
    let splines = sketch.splines.iter();
    curves
        .map(|curve| (&curve.id, curve.native_ref.as_str()))
        .chain(splines.map(|spline| (&spline.id, spline.native_ref.as_str())))
}

/// The elements that `sketch` computes from model geometry, with their record.
/// Their stored number counts within one source.
fn projected_elements(sketch: &SketchRecord) -> impl Iterator<Item = (&SketchEntityId, &str)> {
    sketch
        .projections
        .iter()
        .map(|element| (&element.id, element.native_ref.as_str()))
}

/// The elements of `sketches` by their sketch and their stored number.
fn numbered(
    named: &NamedRecords<'_>,
    graph: &str,
    sketches: &BTreeMap<u32, &SketchRecord>,
    recorded: &HashMap<u32, Element>,
) -> HashMap<(u32, i32), Element> {
    let owners = sketches
        .iter()
        .map(|(entity, sketch)| (&sketch.id, *entity))
        .collect::<HashMap<_, _>>();
    let mut elements = HashMap::new();
    let mut repeated = HashSet::new();
    for element in recorded.values() {
        let number = named
            .record(graph, element.entity)
            .and_then(|record| record.properties().integers("ReportName")?.pop());
        if let (Some(owner), Some(number)) = (owners.get(&element.pick.sketch), number) {
            if elements.insert((*owner, number), element.clone()).is_some() {
                repeated.insert((*owner, number));
            }
        }
    }
    elements.retain(|element, _| !repeated.contains(element));
    elements
}

/// The kind of the entity that a selection record of `class` selects on a
/// wire or on the border of a surface. `None` for an entity of faces.
fn bounding_kind(class: &str) -> Option<NameKind> {
    match class {
        "FeatureWIREREDGE" | "FeatureBORDERREDGE" => Some(NameKind::Edge),
        "FeatureWIREFVERTEX" | "FeatureBORDERFVERTEX" => Some(NameKind::Vertex),
        _ => None,
    }
}

/// Whether a label stores the faces that bound the selected part.
fn limited(label: &NamedRecord<'_>) -> bool {
    LIMITS
        .iter()
        .any(|field| !label.fields().entities(field).is_empty())
}

/// Whether a face of the class that comes from several faces is their union.
fn merges(class: &str) -> bool {
    classes::BODY_FEATURES.contains(&class)
        || PATTERNS.contains(&class)
        || classes::boolean(class).is_some()
}

/// Whether a feature of `class` makes new entities from the elements that it
/// reads.
fn generates(class: &str) -> bool {
    class == MULTI_PAD
        || matches!(
            classes::operation(class),
            Operation::Extrude { .. }
                | Operation::SurfaceExtrude
                | Operation::Revolve { .. }
                | Operation::Sweep { .. }
                | Operation::Stiffener
                | Operation::Loft
                | Operation::Fill
                | Operation::OffsetSurface
                | Operation::ThickSurface
                | Operation::Curve(
                    Curve::Helix | Curve::Intersection | Curve::Projection | Curve::Combined
                )
                | Operation::Shape(_)
        )
}

/// Whether a record of `class` selects a face, an edge, or a vertex.
fn selects(class: &str) -> bool {
    class.strip_prefix("Feature").is_some_and(|kind| {
        ["REDGE", "FVERTEX", "FSUR", "RSUR", "IntersectionEdge"]
            .iter()
            .any(|end| kind.ends_with(end))
    })
}

/// The entity that a selection record of `class`, or the record that places a
/// profile, takes from `sources`: the one that it selects, or the edge or the
/// vertex where the selected faces meet.
fn passed(
    class: &str,
    sources: &[&Rc<Cell>],
    kind: NameKind,
    room: &mut usize,
) -> Option<Rc<Cell>> {
    if let [only] = sources {
        return Some(if class == POSITION {
            Rc::new(Cell::Placed(Rc::clone(only)))
        } else {
            Rc::clone(only)
        });
    }
    let raw = sources.iter().copied().map(Rc::as_ref).collect::<Vec<_>>();
    match (kind, raw.as_slice()) {
        (NameKind::Edge, [Cell::Entity(first), Cell::Entity(second)]) => {
            edge_between(first, second, room)
        }
        (NameKind::Vertex, _) => {
            let faces = faces_of(&raw)?;
            (faces.len() > 1).then_some(())?;
            let meet = |names: Vec<TopoName>| TopoName::Meeting {
                faces: names.into_iter().collect(),
                index: None,
            };
            made_from(&faces, room, meet, meet).map(Cell::assume)
        }
        _ => None,
    }
    .map(Rc::new)
}

/// The entities of `sources`, where each one is a face.
fn faces_of<'c>(sources: &[&'c Cell]) -> Option<Vec<&'c Entity>> {
    sources
        .iter()
        .map(|source| match source {
            Cell::Entity(face) if face.kind == Some(NameKind::Face) => Some(face),
            _ => None,
        })
        .collect()
}

/// The edge between two faces, by an assumed reading of a node that has both as
/// sources.
fn edge_between(first: &Entity, second: &Entity, room: &mut usize) -> Option<Cell> {
    let faces = [first, second];
    let differ =
        first.name != second.name && faces.iter().all(|face| face.kind == Some(NameKind::Face));
    differ.then_some(())?;
    let edge = |names: Vec<TopoName>| between(names.into_iter().collect());
    made_from(&faces, room, edge, edge).map(Cell::assume)
}

fn between(faces: BTreeSet<TopoName>) -> TopoName {
    TopoName::Bounded {
        faces,
        ends: BTreeSet::new(),
        index: None,
    }
}

/// The number of an entity of a stored result: `*` and uppercase hexadecimal
/// digits without leading zeros, or decimal digits without leading zeros.
fn stored_index(key: &str) -> Option<u32> {
    let (digits, radix, valid): (&str, u32, fn(&u8) -> bool) = match key.strip_prefix('*') {
        Some(digits) => (digits, 16, |byte| {
            byte.is_ascii_digit() || matches!(byte, b'A'..=b'F')
        }),
        None => (key, 10, u8::is_ascii_digit),
    };
    let plain = !digits.is_empty()
        && (digits == "0" || !digits.starts_with('0'))
        && digits.bytes().all(|byte| valid(&byte));
    plain
        .then(|| u32::from_str_radix(digits, radix).ok())
        .flatten()
}

/// The entity `index` of the stored result `feature`.
fn stored(kind: NameKind, feature: &FeatureId, index: u32) -> TopoName {
    TopoName::Generated {
        kind,
        feature: feature.clone(),
        role: None,
        generator: None,
        index: Some(index),
    }
}

fn assume_shared(cell: &Rc<Cell>) -> Rc<Cell> {
    match cell.as_ref() {
        Cell::Entity(entity) if !entity.assumed => Rc::new(Cell::Entity(Entity {
            name: entity.name.clone(),
            origin: entity.origin.clone(),
            kind: entity.kind,
            partial: entity.partial,
            assumed: true,
            nodes: entity.nodes,
            depth: entity.depth,
        })),
        _ => Rc::clone(cell),
    }
}

/// The role of a cell with the number `key` of a feature of `class`.
/// `derived` tells that the cell derives from a source.
fn role(class: &str, key: &str, derived: bool) -> Option<GenerationRole> {
    let extrudes = matches!(class, "Pad" | "Pocket");
    let wall = class == SHEET_WALL;
    let sheet = classes::SHEET_METAL.contains(&class);
    match (key, derived) {
        ("0", true) if extrudes => Some(GenerationRole::Side),
        ("1", false) if extrudes => Some(GenerationRole::Start),
        ("2", false) if extrudes => Some(GenerationRole::End),
        ("0", _) if sheet => Some(GenerationRole::Side),
        ("1", _) if wall => Some(GenerationRole::Start),
        ("2", _) if wall => Some(GenerationRole::End),
        _ => numbered_role(key),
    }
}

/// The role of a cell with the two numbers `key`, which have no known meaning.
fn paired_role(key: &str) -> Option<GenerationRole> {
    let (first, second) = key.split_once('-')?;
    (numbered_role(first).is_some() && numbered_role(second).is_some()).then_some(())?;
    CodecName::new(&cadmpeg_ir::codec_id!("catia"), &format!("key:{key}"))
        .map(GenerationRole::Other)
}

/// The role of a cell with the number `key`, which has no known meaning.
fn numbered_role(key: &str) -> Option<GenerationRole> {
    (!key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit())).then_some(())?;
    CodecName::new(&cadmpeg_ir::codec_id!("catia"), &format!("key:{key}"))
        .map(GenerationRole::Other)
}

/// The generator that `element` is.
fn sketched(element: Option<&Element>) -> Option<Generator> {
    match &element?.pick.target {
        PickTarget::SketchEntity(id) => Some(Generator::SketchEntity(id.clone())),
        _ => None,
    }
}

/// The entity of `feature` that `element` generates. The name is partial where
/// no element of a sketch is known.
fn of_element(
    kind: NameKind,
    feature: &FeatureId,
    role: Option<GenerationRole>,
    element: Option<&Element>,
    room: &mut usize,
) -> Option<Cell> {
    let generator = sketched(element);
    let partial = generator.is_none();
    made(generated(kind, feature, role, generator), room).map(|cell| cell.leaving_out(partial))
}

fn generated(
    kind: NameKind,
    feature: &FeatureId,
    role: Option<GenerationRole>,
    generator: Option<Generator>,
) -> TopoName {
    TopoName::Generated {
        kind,
        feature: feature.clone(),
        role,
        generator,
        index: None,
    }
}

/// The one entity of `of`, which `feature` changes.
fn modified(feature: &FeatureId, of: &[&Entity], room: &mut usize) -> Option<Cell> {
    made_from(
        of,
        room,
        |mut names| TopoName::Modified {
            feature: feature.clone(),
            from: Box::new(names.swap_remove(0)),
        },
        |mut origins| origins.swap_remove(0),
    )
}

/// An entity that `sources` merge into.
fn merged(feature: Option<&FeatureId>, sources: &[&Cell], room: &mut usize) -> Option<Cell> {
    let entities = sources
        .iter()
        .map(|source| match source {
            Cell::Entity(entity) => Some(entity),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    (!entities.is_empty()).then_some(())?;
    made_from(
        &entities,
        room,
        |names| TopoName::Merged {
            feature: feature.cloned(),
            from: names.into_iter().collect(),
        },
        |origins| TopoName::Merged {
            feature: None,
            from: origins.into_iter().collect(),
        },
    )
}

/// An entity whose name holds no other name.
fn made(name: TopoName, room: &mut usize) -> Option<Cell> {
    let origin = name.clone();
    made_from(&[], room, |_| name, |_| origin)
}

/// An entity whose name holds the names of `sources`. `None` where the name
/// nests too deep, is too large, or does not fit in `room`, from which it
/// takes its nodes.
fn made_from(
    sources: &[&Entity],
    room: &mut usize,
    name: impl FnOnce(Vec<TopoName>) -> TopoName,
    origin: impl FnOnce(Vec<TopoName>) -> TopoName,
) -> Option<Cell> {
    let depth = 1 + sources.iter().map(|it| it.depth).max().unwrap_or(0);
    let nodes = sources
        .iter()
        .try_fold(1_usize, |nodes, it| nodes.checked_add(it.nodes))?;
    (depth <= MAX_NAME_DEPTH && nodes <= MAX_NAME_NODES).then_some(())?;
    *room = room.checked_sub(nodes)?;
    let name = name(sources.iter().map(|it| it.name.clone()).collect());
    Some(Cell::Entity(Entity {
        kind: kind_of(&name),
        name,
        partial: sources.iter().any(|it| it.partial),
        assumed: sources.iter().any(|it| it.assumed),
        origin: origin(sources.iter().map(|it| it.origin.clone()).collect()),
        nodes,
        depth,
    }))
}

/// The feature that makes the entity of `name`, where the name states one.
fn maker(name: &TopoName) -> Option<&FeatureId> {
    match name {
        TopoName::Generated { feature, .. }
        | TopoName::Instance { feature, .. }
        | TopoName::Blend { feature, .. }
        | TopoName::Modified { feature, .. } => Some(feature),
        TopoName::Split { feature, .. } | TopoName::Merged { feature, .. } => feature.as_ref(),
        TopoName::Bounded { .. } | TopoName::Meeting { .. } | TopoName::Root { .. } => None,
    }
}

/// The features that `name` mentions.
fn mentioned(name: &TopoName) -> Vec<&FeatureId> {
    let mut features = Vec::new();
    let mut open = vec![name];
    while let Some(name) = open.pop() {
        match name {
            TopoName::Generated {
                feature, generator, ..
            } => {
                features.push(feature);
                if let Some(Generator::Entity(of)) = generator {
                    open.push(of);
                }
            }
            TopoName::Instance { feature, of, .. } | TopoName::Modified { feature, from: of } => {
                features.push(feature);
                open.push(of);
            }
            TopoName::Blend {
                feature, between, ..
            } => {
                features.push(feature);
                open.extend(between);
            }
            TopoName::Split { feature, from, .. } => {
                features.extend(feature);
                open.push(from);
            }
            TopoName::Merged { feature, from } => {
                features.extend(feature);
                open.extend(from);
            }
            TopoName::Bounded { faces, ends, .. } => {
                open.extend(faces);
                open.extend(ends);
            }
            TopoName::Meeting { faces, .. } => open.extend(faces),
            TopoName::Root { .. } => {}
        }
    }
    features
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    /// A node of the next listed entity.
    Entity,
    /// A face that the node's children merge into.
    Merged,
    /// A thickness face wrapper of a sheet-metal node, with key `0`, `1`, or `2`.
    Thickness,
}

/// One node of a label.
#[derive(Debug, PartialEq)]
struct Node<'t> {
    kind: Kind,
    key: Cow<'t, str>,
    /// The nodes that this one derives from.
    children: Vec<usize>,
    /// The place of the node in the order in which the nodes close.
    closed: usize,
}

/// The nodes of a label in the order in which they open. `None` for a letter
/// without a known meaning and for text of another form.
fn parse(text: &str) -> Option<Vec<Node<'_>>> {
    let mut rest = text.strip_prefix('2')?;
    let mut nodes = Vec::<Node<'_>>::new();
    let mut open = Vec::<usize>::new();
    let mut closed = 0;
    loop {
        if let Some(after) = rest.strip_prefix('(') {
            let (kind, after) = match after.split_at_checked(1)? {
                ("E", after) => (Kind::Entity, after),
                ("S", after) => (Kind::Merged, after),
                ("T", after) => (Kind::Thickness, after),
                _ => return None,
            };
            let index = nodes.len();
            match open.last() {
                Some(parent) => nodes[*parent].children.push(index),
                None if index == 0 => {}
                None => return None,
            }
            let end = after.find(['(', ')', '#'])?;
            let (key, after) = after.split_at(end);
            let key = match (kind, key) {
                (Kind::Entity | Kind::Merged, "") => "",
                (Kind::Entity, key) => key.strip_prefix(',')?,
                (Kind::Thickness, key) => {
                    let key = key.strip_prefix(',')?;
                    matches!(key, "0" | "1" | "2").then_some(key)?
                }
                (Kind::Merged, _) => return None,
            };
            (nodes.len() < MAX_NAME_NODES).then_some(())?;
            nodes.push(Node {
                kind,
                key: Cow::Borrowed(key),
                children: Vec::new(),
                closed: 0,
            });
            (open.len() < MAX_NAME_DEPTH).then_some(())?;
            open.push(index);
            rest = after;
        } else if let Some(after) = rest.strip_prefix(')') {
            let index = open.pop()?;
            if nodes[index].kind == Kind::Thickness && nodes[index].children.is_empty() {
                return None;
            }
            closed += 1;
            nodes[index].closed = closed;
            rest = after;
            if open.is_empty() {
                return rest.is_empty().then_some(nodes);
            }
        } else {
            let after = rest.strip_prefix('#')?;
            let end = after.find(['(', ')', '#'])?;
            let (number, after) = after.split_at(end);
            let child = usize::from_str_radix(number, 16).ok()?.checked_sub(1)?;
            (nodes.get(child)?.closed != 0).then_some(())?;
            nodes[*open.last()?].children.push(child);
            rest = after;
        }
    }
}

/// The nodes of a name in the order in which they open, and the entity of
/// each one.
type Nodes<'t> = (Vec<Node<'t>>, Vec<Option<u32>>);

/// The nodes that `root` opens, where `read` gives the node of a record.
fn opened<'t>(root: u32, read: impl Fn(u32) -> Option<LocationNode>) -> Option<Nodes<'t>> {
    enum Step {
        Open(u32, Option<usize>),
        Close(usize),
    }
    let mut nodes = Vec::<Node<'t>>::new();
    let mut entities = Vec::new();
    let mut steps = vec![Step::Open(root, None)];
    let (mut depth, mut closed) = (0, 0);
    while let Some(step) = steps.pop() {
        match step {
            Step::Open(id, parent) => {
                let stored = read(id)?;
                let index = nodes.len();
                depth += 1;
                let fits = index + stored.children.len() < MAX_NAME_NODES;
                (fits && depth <= MAX_NAME_DEPTH).then_some(())?;
                if let Some(parent) = parent {
                    nodes[parent].children.push(index);
                }
                let key = stored.key.text()?.into_owned();
                let kind = match stored.entity {
                    Some(_) => Kind::Entity,
                    None if key.is_empty() => Kind::Merged,
                    None => return None,
                };
                entities.push(stored.entity);
                nodes.push(Node {
                    kind,
                    key: Cow::Owned(key),
                    children: Vec::new(),
                    closed: 0,
                });
                steps.push(Step::Close(index));
                let children = stored.children.into_iter().rev();
                steps.extend(children.map(|child| Step::Open(child, Some(index))));
            }
            Step::Close(index) => {
                depth -= 1;
                closed += 1;
                nodes[index].closed = closed;
            }
        }
    }
    Some((nodes, entities))
}

/// The nodes in the order in which they close, which has each node after its
/// children.
fn closing_order(nodes: &[Node<'_>]) -> Vec<usize> {
    let mut order = (0..nodes.len()).collect::<Vec<_>>();
    order.sort_unstable_by_key(|index| nodes[*index].closed);
    order
}

/// Keep of each face the native name alone where no current state holds the
/// face, or where its name mentions a feature that the state does not depend
/// on. Returns the loss that names these faces.
pub(super) fn settle(ir: &mut CadIr) -> Result<Option<LossNote>, CodecError> {
    let Some(scope) = ir.design.scopes.first() else {
        return Ok(None);
    };
    if ir.design.names.entries().is_empty() {
        return Ok(None);
    }
    let dependencies = ir.design_dependencies().map_err(CodecError::malformed)?;
    let containers = Containers::new(ir);
    let mut states = HashMap::new();
    for state in scope.current.iter().filter(|it| !it.bodies.is_empty()) {
        let features = Rc::new(held_in(&containers, &dependencies, [&state.at]));
        for body in &state.bodies {
            states.insert(body.clone(), Rc::clone(&features));
        }
    }
    let geometry = &ir.geometry;
    let bodies = geometry
        .regions
        .iter()
        .map(|region| (&region.id, &region.body))
        .collect::<HashMap<_, _>>();
    let shells = geometry
        .shells
        .iter()
        .filter_map(|shell| Some((&shell.id, *bodies.get(&shell.region)?)))
        .collect::<HashMap<_, _>>();
    let faces = geometry
        .faces
        .iter()
        .filter_map(|face| Some((&face.id, states.get(*shells.get(&face.shell)?)?)))
        .collect::<HashMap<_, _>>();
    let mut entries = ir.design.names.entries().clone();
    let mut dropped = Vec::new();
    for (entity, entry) in &mut entries {
        let EntityRef::Face(face) = entity else {
            continue;
        };
        let Some(name) = &entry.name else {
            continue;
        };
        let held = faces
            .get(face)
            .is_some_and(|features| mentioned(name).into_iter().all(|it| features.contains(it)));
        if !held {
            entry.name = None;
            dropped.push(face.as_str().to_owned());
        }
    }
    if dropped.is_empty() {
        return Ok(None);
    }
    ir.design.names = NameTable::from(entries);
    Ok(Some(CatiaLossCode::DesignNamesUnstated.note(format!(
        "{} face(s) that no current state holds, or whose name mentions a feature that the state does not depend on, are stated by their native name: {}",
        dropped.len(),
        identity_statement(&dropped),
    ))))
}

/// Containers of a design, indexed by id and by the ordered containers that
/// list each feature.
struct Containers<'i> {
    by_id: BTreeMap<&'i ContainerId, &'i Container>,
    ordered: HashMap<&'i FeatureId, Vec<(&'i [Member], usize)>>,
}

impl<'i> Containers<'i> {
    fn new(ir: &'i CadIr) -> Self {
        let mut by_id = BTreeMap::new();
        let mut ordered = HashMap::<&'i FeatureId, Vec<(&'i [Member], usize)>>::new();
        for container in &ir.design.containers {
            by_id.entry(container.id()).or_insert(container);
            let Container::Ordered { members, .. } = container else {
                continue;
            };
            for (index, member) in members.iter().enumerate() {
                if let Member::Feature(feature) = member {
                    ordered
                        .entry(feature)
                        .or_default()
                        .push((members.as_slice(), index));
                }
            }
        }
        Self { by_id, ordered }
    }
}

/// The features on which the states at `positions` depend.
pub(super) fn held<'p>(
    ir: &CadIr,
    dependencies: &DesignDependencies,
    positions: impl IntoIterator<Item = &'p Position>,
) -> BTreeSet<FeatureId> {
    let containers = Containers::new(ir);
    held_in(&containers, dependencies, positions)
}

fn held_in<'p>(
    containers: &Containers<'_>,
    dependencies: &DesignDependencies,
    positions: impl IntoIterator<Item = &'p Position>,
) -> BTreeSet<FeatureId> {
    let mut features = BTreeSet::new();
    for at in positions {
        members(containers, at, &mut features);
    }
    let mut open = features.iter().cloned().collect::<Vec<_>>();
    while let Some(feature) = open.pop() {
        for edge in dependencies.direct_edges(&DependencyNode::Feature(feature)) {
            if let (DependencyNode::Feature(on), DependencyEdgeKind::FeatureRef) =
                (edge.to, edge.kind)
            {
                if features.insert(on.clone()) {
                    open.push(on);
                }
            }
        }
    }
    features
}

/// Add the members that the state at `at` holds.
fn members(containers: &Containers<'_>, at: &Position, features: &mut BTreeSet<FeatureId>) {
    let Position::After(at) = at else {
        return;
    };
    let mut open = Vec::new();
    match at {
        Member::Container(container) => open.push(container),
        Member::Feature(feature) => {
            features.insert(feature.clone());
            if let Some(holders) = containers.ordered.get(feature) {
                for &(members, end) in holders {
                    for member in &members[..end] {
                        match member {
                            Member::Feature(feature) => {
                                features.insert(feature.clone());
                            }
                            Member::Container(container) => open.push(container),
                        }
                    }
                }
            }
        }
    }
    let mut entered = BTreeSet::new();
    while let Some(id) = open.pop() {
        if !entered.insert(id) {
            continue;
        }
        let held: Vec<&Member> = match containers.by_id.get(id) {
            Some(Container::Ordered {
                members, rollback, ..
            }) => {
                let end = match rollback {
                    Some(Rollback::Before(before)) => {
                        members.iter().position(|member| member == before)
                    }
                    Some(Rollback::End) | None => None,
                };
                members.iter().take(end.unwrap_or(members.len())).collect()
            }
            Some(Container::Unordered { members, .. }) => members.iter().collect(),
            _ => Vec::new(),
        };
        for member in held {
            match member {
                Member::Feature(feature) => {
                    features.insert(feature.clone());
                }
                Member::Container(container) => open.push(container),
            }
        }
    }
}

#[cfg(test)]
mod tests;
