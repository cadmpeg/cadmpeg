// SPDX-License-Identifier: Apache-2.0
//! Names of faces, edges, and vertices (`catia.md` §7.7): the label that a
//! selection stores, and the member of the naming report that names a face.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::text::hex_number;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::design::feature::OperationFamily;
use cadmpeg_ir::design::ids::{FeatureId, SketchEntityId};
use cadmpeg_ir::design::names::{
    CodecName, GenerationRole, Generator, InstanceIndex, NameEntry, NameKind, NameTable,
    NativeName, NativeNameValue, TopoName,
};
use cadmpeg_ir::design::refs::{EntityRef, Position};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, PickTarget, PrincipalEntity, Selection};
use cadmpeg_ir::design::walk::{Visit, Walk};
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::queries::history::query::DesignDependencies;
use cadmpeg_ir::queries::history::{DependencyEdgeKind, DependencyNode};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::CadIr;

use super::placements::FACES;
use super::producers::face_tags;
use crate::classes;
use crate::loss::CatiaLossCode;
use crate::naming_report::{NamingReport, NamingReports, ReportKey, ReportMember, ReportResult};
use crate::native::feature_tree::BODY_CLASSES;
use crate::native::inline_location::{self, LocationNode};
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::object_graph::persistent_identity;
use crate::operation::{Curve, Operation, Selected, SketchPick};
use crate::sketch::geometry::projection_mode;
use crate::sketch_record::SketchRecord;

mod stored;
mod targets;

const SOLID: &str = "Solid";
const SURFACE_SOLID: &str = "SurfaceSolid";
const TOPO_STORAGE: &str = "CATSHM_FeatForTopoStorage";
const SHEET_WALL: &str = "CATSmd_Wall";
const SHEET_CUTOUT: &str = "CATSmCutOut";
const WIRES: &str = "Skt2DWire";
const BLENDS: [&str; 6] = [
    "EdgeFillet",
    "TritangentFillet",
    "FaceFillet",
    "Chamfer",
    "CATSmCorner",
    "CATSmChamfer",
];
const PATTERNS: [&str; 3] = ["RectPattern", "CircPattern", "UserPattern"];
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
const CUTS: [&str; 3] = ["GSMIntersect", "GSMSplit", "GSMTrim"];
const POSITION: &str = "GSMPositionTransfo";
const MULTI_PAD: &str = "MultiPad";
const AXIS_OF_FACE: &str = "FeatureAXIS";
const FACE_LABEL: &str = "BrpRsur";
const SIDE_LABELS: [&str; 2] = [FACE_LABEL, "BrpBRedge"];
const LIMITS: [&str; 3] = ["_Limits", "_BeginLimits", "_EndLimits"];

// resource-cap: MAX_NAME_DEPTH = 2
const MAX_NAME_DEPTH: usize = 64;
// resource-cap: MAX_NAME_NODES = 2
const MAX_NAME_NODES: usize = 1024;
// resource-cap: MAX_NAME_NODES_PER_MEMBER = 4
const MAX_NAME_NODES_PER_MEMBER: usize = 64;
// resource-cap: MAX_LABEL_NAME_NODES = 4
const MAX_LABEL_NAME_NODES: usize = 16 * MAX_NAME_NODES;
const NAME_NODE_FLOOR: usize = 64 * MAX_NAME_NODES;

struct Entity {
    name: TopoName,
    origin: TopoName,
    kind: Option<NameKind>,
    partial: bool,
    assumed: bool,
    nodes: usize,
    depth: usize,
}

#[derive(Clone)]
struct Element {
    sketch: u32,
    entity: u32,
    pick: SketchPick,
}

enum Cell {
    Element(Option<Element>),
    Entity(Entity),
    Plane(FeatureId, PrincipalEntity),
    Unmade,
    Placed(Rc<Cell>),
    Unnamed,
}

impl Cell {
    fn assume(self) -> Self {
        match self {
            Self::Entity(entity) => Self::Entity(Entity {
                assumed: true,
                ..entity
            }),
            other => other,
        }
    }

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Entering(u32),
    Current,
    Unread,
}

#[derive(Clone, Copy)]
enum Shared {
    One(u32),
    Unusable(Option<u32>),
    Conflict,
}

struct Faces {
    state: State,
    members: HashMap<usize, Shared>,
}

#[derive(Default)]
pub(super) struct Stated {
    pub(super) features: HashMap<u32, FeatureId>,
    pub(super) places: HashMap<FeatureId, (usize, usize)>,
    pub(super) bodies: Vec<Vec<u32>>,
}

#[derive(Clone, Copy)]
struct Making<'c, 'a> {
    record: &'c NamedRecord<'a>,
    feature: &'c FeatureId,
    key: &'c str,
    kind: NameKind,
}

pub(super) struct Names<'r, 'a> {
    ctx: &'r DecodeContext<'r>,
    named: &'r NamedRecords<'a>,
    graph: &'a str,
    stated: Stated,
    elements: HashMap<(u32, i32), Element>,
    recorded: HashMap<u32, Element>,
    /// The unique element of each projected, intersected, silhouette, or
    /// offset sketch set.
    projected_sets: HashMap<u32, Element>,
    /// The unique feature whose `_FtrList` holds each `CATSHM_FeatForTopoStorage`.
    shm_owners: HashMap<u32, Option<u32>>,
    report: Option<Report<'r>>,
    solids: HashMap<u32, Option<FeatureId>>,
    unread: Option<usize>,
    cells: HashMap<u32, Option<Rc<Cell>>>,
    origins: BTreeMap<TopoName, usize>,
    origin_of: HashMap<u32, usize>,
    makers: HashMap<usize, Option<()>>,
    whole: Option<bool>,
    room: usize,
    entering: HashMap<u32, u32>,
    readers: HashMap<u32, u32>,
    current: Vec<(FaceId, u32, u32)>,
    faces: Option<Faces>,
    unnamed: BTreeSet<String>,
    limited: BTreeSet<String>,
    assumed: BTreeSet<String>,
}

struct Report<'r> {
    stored: &'r NamingReport,
    entities: HashMap<u32, u32>,
    solids: HashMap<u32, &'r ReportResult>,
    last: HashMap<u32, &'r ReportResult>,
}

impl<'r> Report<'r> {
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

    fn reads_solid(&self, entity: u32) -> bool {
        self.last
            .get(&entity)
            .is_some_and(|result| !result.sources.is_empty())
    }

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

struct Picked {
    selected: Selected,
    limited: bool,
    assumed: bool,
}

struct Side {
    selected: Selected,
    assumed: bool,
}

enum Sides {
    Faces {
        names: BTreeSet<TopoName>,
        maker: Option<FeatureId>,
        assumed: bool,
    },
    Planes(FeatureId, BTreeSet<PrincipalEntity>),
}

enum PatternStep {
    Seed,
    Instance(InstanceIndex),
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
        recorded.extend(elements(sketches, entities, projected_elements));
        let elements_by_number = numbered(named, graph, sketches, &recorded);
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
            unread: Some(reports.unread),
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
            let extra = if solid_count > 1 {
                solid_count
            } else {
                all.len()
            };
            names.unread = names.unread.and_then(|count| count.checked_add(extra));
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

    pub(super) fn place(&mut self, geometry: &Topology) {
        let Some(report) = &self.report else {
            return;
        };
        let mut tagged = HashMap::new();
        let mut fallback = HashMap::new();
        for (id, member) in report.by_precedence() {
            let empty_selector = member.sources.is_empty()
                && matches!(member.key, ReportKey::None)
                && report.entities.get(&member.result).is_some_and(|&entity| {
                    self.named
                        .record(self.graph, entity)
                        .is_some_and(|record| selects(record.class()))
                });
            let table = if empty_selector {
                &mut fallback
            } else {
                &mut tagged
            };
            for tag in &member.tags {
                table.entry(*tag).or_insert(id);
            }
        }
        self.current = face_tags(geometry)
            .filter_map(|(face, tag)| {
                let tag = tag?;
                let member = tagged.get(&tag).or_else(|| fallback.get(&tag))?;
                Some((face.id.clone(), tag, *member))
            })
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

    fn origin(&mut self, id: u32) -> Result<Option<usize>, CodecError> {
        self.member(id)?;
        Ok(self.origin_of.get(&id).copied())
    }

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
        Ok(origin.filter(|origin| !label.partial || self.makers.get(origin) == Some(&Some(()))))
    }

    fn named_member(&self, id: u32) -> Option<&TopoName> {
        match self.cells.get(&id)?.as_ref()?.as_ref() {
            Cell::Entity(entity) if entity.kind == Some(NameKind::Face) && !entity.assumed => {
                Some(&entity.name)
            }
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
                    label.name.feature().cloned()
                } else {
                    None
                },
                name: name.unwrap_or_else(|| label.name.clone()),
            },
        }))
    }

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
                    maker: entity.name.feature().cloned(),
                    name: entity.name.clone(),
                },
            }),
            _ => None,
        })
    }

    fn location(
        &self,
        location: &NamedRecord<'a>,
        kind: NameKind,
    ) -> Result<Option<Rc<Cell>>, CodecError> {
        let mut room = MAX_LABEL_NAME_NODES;
        let cell = self.evaluated(location, kind, &mut room);
        let spent = MAX_LABEL_NAME_NODES
            .checked_sub(room)
            .ok_or_else(|| CodecError::malformed("CATIA selection name node budget underflowed"))?;
        self.ctx
            .charge_entities(u64_from_index(spent), "name a CATIA selection")?;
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
            Cell::Element(_) | Cell::Plane(..) | Cell::Unmade => true,
        }
        .then_some(outer)
    }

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
        let entities = nodes
            .iter()
            .map(|node| match node.kind {
                Kind::Entity => listed.next().copied().map(Some),
                Kind::Merged | Kind::Thickness => Some(None),
            })
            .collect::<Option<Vec<_>>>()?;
        listed.next().is_none().then_some((nodes, entities))
    }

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
                    cadmpeg_core::decode::insert_unique(&mut self.makers, origin, ());
                }
                self.origin_of.insert(top, origin);
            }
            self.cells.insert(top, cell);
            open.pop();
        }
        let spent = room
            .checked_sub(self.room)
            .ok_or_else(|| CodecError::malformed("CATIA report cell node budget underflowed"))?;
        self.ctx
            .charge_entities(u64_from_index(spent), "name a CATIA report cell")
    }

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
        let kind = self.own_kind(entity).unwrap_or_else(|| {
            let class = self.maker(entity).map_or("", NamedRecord::class);
            match sources.as_slice() {
                [only] if KEEPS.contains(&class) => match only.as_ref() {
                    Cell::Entity(entity) => entity.kind.unwrap_or(NameKind::Face),
                    _ => NameKind::Face,
                },
                _ => NameKind::Face,
            }
        });
        self.cell(entity, &key, &sources, &child_entities, kind, room)
            .filter(|cell| !matches!(cell.as_ref(), Cell::Unnamed))
    }

    /// The record that makes the cells of `entity`. A solid, a sheet-metal
    /// topology store, a stamp's `CATSm_ExtrudedHolePunch`, or a pattern's
    /// internal `MechanicalShapeFeature` stands for its owner.
    fn maker(&self, entity: u32) -> Option<&'r NamedRecord<'a>> {
        let mut record = self.named.record(self.graph, entity)?;
        if matches!(record.class(), SOLID | SURFACE_SOLID) {
            let owner = record.object.owner_entity_id()?;
            record = self.named.record(self.graph, owner)?;
        }
        let id = record.entity.entity_id;
        if record.class() == TOPO_STORAGE {
            let owner = self.shm_owners.get(&id).copied().flatten()?;
            return self.named.record(self.graph, owner);
        }
        if record.class() == "CATSm_ExtrudedHolePunch" {
            if let Some(stamp) = record
                .object
                .owner_entity_id()
                .and_then(|owner| self.named.record(self.graph, owner))
                .filter(|stamp| {
                    stamp.class() == "CATSmd_Stamp"
                        && stamp.fields().entity("Stamp_Punch") == Some(id)
                })
            {
                return Some(stamp);
            }
        }
        if record.class() == "MechanicalShapeFeature"
            && record.second_name().as_deref() == Some("InternalPattern")
        {
            if let Some(pattern) = record
                .object
                .owner_entity_id()
                .and_then(|owner| self.named.record(self.graph, owner))
                .filter(|pattern| {
                    self.stated.features.contains_key(&pattern.entity.entity_id)
                        && PATTERNS.contains(&pattern.class())
                })
            {
                return Some(pattern);
            }
        }
        Some(record)
    }

    /// The owning pattern and `GenerativeTool` holder of a feature copy inside
    /// a `GenerativeTool` record.
    fn pattern_of_copy(
        &self,
        record: &'r NamedRecord<'a>,
    ) -> Option<(&'r NamedRecord<'a>, &'r NamedRecord<'a>)> {
        let holder = record
            .object
            .owner_entity_id()
            .and_then(|id| self.named.record(self.graph, id))
            .filter(|owner| owner.class() == classes::GENERATIVE_TOOL)?;
        let pattern = holder
            .object
            .owner_entity_id()
            .and_then(|id| self.named.record(self.graph, id))
            .filter(|pattern| {
                self.stated.features.contains_key(&pattern.entity.entity_id)
                    && classes::operation(pattern.class()) == Operation::Pattern
            })?;
        Some((pattern, holder))
    }

    /// The owning pattern, seed feature entity, and instance index of a feature
    /// copy inside a `Mirror` or one-dimensional `RectPattern` `GenerativeTool`
    /// record.
    fn pattern_copy(
        &self,
        record: &'r NamedRecord<'a>,
    ) -> Option<(&'r NamedRecord<'a>, u32, InstanceIndex)> {
        let (pattern, holder) = self.pattern_of_copy(record)?;
        let (None, seed) = persistent_identity(&record.object.head)? else {
            return None;
        };
        let seed_record = self.named.record(self.graph, seed)?;
        let listed = pattern.fields().entities("ListSpec").contains(&seed)
            || pattern.fields().entity("Item") == Some(seed);
        if !listed
            || seed_record.class() != record.class()
            || !self.stated.features.contains_key(&seed)
        {
            return None;
        }
        let instance = match pattern.class() {
            "Mirror" => InstanceIndex(vec![1]),
            "RectPattern" => self.rect_copy_instance(pattern, holder, record, seed)?,
            _ => return None,
        };
        Some((pattern, seed, instance))
    }

    /// The 1-based instance index of `record` inside a one-dimensional
    /// `RectPattern`'s `GenerativeTool._FtrList`, requiring exact copy count
    /// agreement with `Nb1` and a unique occurrence of `record`.
    fn rect_copy_instance(
        &self,
        pattern: &NamedRecord<'a>,
        holder: &NamedRecord<'a>,
        record: &NamedRecord<'a>,
        seed: u32,
    ) -> Option<InstanceIndex> {
        let selects = |name| self.named.target(pattern, name);
        let opens = |name| {
            selects(name).is_none_or(|position| {
                matches!(position.value().and_then(|value| value.integer()), Some(1))
            })
        };
        if !opens("i") || !opens("j") || selects("Line1").is_none() {
            return None;
        }
        let single_second = selects("Line2").is_none()
            || matches!(
                selects("Nb2")
                    .and_then(NamedRecord::value)
                    .and_then(|value| value.integer()),
                Some(1)
            );
        if !single_second {
            return None;
        }
        let count = selects("Nb1")
            .and_then(NamedRecord::value)
            .and_then(|value| value.integer())
            .filter(|&count| count >= 2)?;
        let expected = usize::try_from(count.checked_sub(1)?).ok()?;
        let target_id = record.entity.entity_id;
        let target_class = record.class();
        let mut total = 0_usize;
        let mut found = None;
        for &member_id in holder.fields().entities("_FtrList") {
            let Some(member) = self.named.record(self.graph, member_id) else {
                continue;
            };
            if member.class() != target_class {
                continue;
            }
            if persistent_identity(&member.object.head) != Some((None, seed)) {
                continue;
            }
            if member_id == target_id && found.replace(total).is_some() {
                return None;
            }
            total = total.checked_add(1)?;
        }
        if total != expected {
            return None;
        }
        let step = i32::try_from(found?.checked_add(1)?).ok()?;
        let index = if selects("Line2").is_some() {
            vec![step, 0]
        } else {
            vec![step]
        };
        Some(InstanceIndex(index))
    }

    /// The seed sketch entity of a sketch owned by a `Mirror` or `RectPattern`
    /// `GenerativeTool` feature copy, or directly by a `RectPattern`'s
    /// `GenerativeTool` record.
    fn copy_sketch_seed(&self, sketch: u32) -> Option<u32> {
        let record = self.named.record(self.graph, sketch)?;
        if !classes::is_sketch(record.class()) {
            return None;
        }
        let owner = record
            .object
            .owner_entity_id()
            .and_then(|id| self.named.record(self.graph, id))?;
        let (None, seed) = persistent_identity(&record.object.head)? else {
            return None;
        };
        let allowed = if owner.class() == classes::GENERATIVE_TOOL {
            owner
                .object
                .owner_entity_id()
                .and_then(|id| self.named.record(self.graph, id))
                .is_some_and(|pattern| {
                    self.stated.features.contains_key(&pattern.entity.entity_id)
                        && pattern.class() == "RectPattern"
                        && (pattern.fields().entities("ListSpec").contains(&seed)
                            || pattern.fields().entity("Item") == Some(seed))
                })
        } else {
            self.pattern_copy(owner).is_some()
        };
        if !allowed {
            return None;
        }
        let seed_record = self.named.record(self.graph, seed)?;
        (seed_record.class() == record.class() && classes::is_sketch(seed_record.class()))
            .then_some(seed)
    }

    fn cell(
        &self,
        entity: u32,
        key: &str,
        sources: &[&Rc<Cell>],
        child_entities: &[Option<u32>],
        kind: NameKind,
        room: &mut usize,
    ) -> Option<Rc<Cell>> {
        let raw_sources = sources;
        let mut record = self.maker(entity)?;
        if key.is_empty()
            && !sources.is_empty()
            && !self.stated.features.contains_key(&record.entity.entity_id)
        {
            if let Some((pattern, _)) = self.pattern_of_copy(record) {
                record = pattern;
            }
        }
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
        if projection_mode(class).is_some() {
            return key
                .is_empty()
                .then(|| self.projected_sets.get(&entity).cloned())
                .flatten()
                .map(|element| Rc::new(Cell::Element(Some(element))));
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
        let Some(feature) = self.stated.features.get(&entity) else {
            let (pattern, seed, instance) = self.pattern_copy(record)?;
            let pattern_feature = self.stated.features.get(&pattern.entity.entity_id)?;
            let seed_cell = self.cell(seed, key, raw_sources, child_entities, kind, room)?;
            let Cell::Entity(seed_entity) = seed_cell.as_ref() else {
                return None;
            };
            return wrap_instance(pattern_feature, &instance, seed_entity, room).map(Rc::new);
        };
        let made = Making {
            record,
            feature,
            key,
            kind,
        };
        if kind == NameKind::Face && class == "RectPattern" {
            self.copied_hole_wire(feature, record, key, &sources, child_entities, room)
                .or_else(|| self.face(&made, &sources, room))
        } else if kind == NameKind::Face {
            self.face(&made, &sources, room)
        } else {
            self.edge_or_vertex(&made, &sources, room)
        }
        .map(Rc::new)
    }

    /// The element of `sketch` with `key`, or the unique element of the
    /// projected, intersected, silhouette, or offset set that an empty-key node wraps.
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
        let element = key.parse().ok().and_then(|number| {
            self.elements.get(&(sketch, number)).or_else(|| {
                let seed = self.copy_sketch_seed(sketch)?;
                self.elements.get(&(seed, number))
            })
        });
        Cell::Element(element.cloned())
    }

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
            (_, [], _) => Some(Cell::Unmade),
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
        if matches!(class, "Rib" | "Slot") && key == "0" && sources.len() >= 2 {
            if let Some(cell) = self.swept_side(made_by, sources, room) {
                return Some(cell);
            }
        }
        if class == "GSMLoft" && key.is_empty() && sources.len() >= 2 {
            if let Some(cell) = Self::loft_face(feature, sources, room) {
                return Some(cell);
            }
        }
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
                ([], [element]) if matches!(class, SHEET_WALL | SHEET_CUTOUT) => {
                    of_element(NameKind::Face, feature, None, element.as_ref(), room)
                }
                ([face], [element]) if class == SHEET_CUTOUT && !face.assumed => {
                    of_element(NameKind::Face, feature, None, element.as_ref(), room)
                        .map(|cell| cell.leaving_out(true))
                }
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
        if key.contains('-') {
            let ([_], []) = (faces.as_slice(), elements.as_slice()) else {
                return None;
            };
            return self.copied(record, feature, key, &faces, room);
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
            (_, []) if faces.len() >= 2 && matches!(class, "Shell" | "ThickSurface") => {
                let role = role(class, key, true).unwrap_or(other);
                let merged_cell = merged(None, sources, room)?;
                let Cell::Entity(merged_entity) = &merged_cell else {
                    return None;
                };
                let offset = |mut names: Vec<TopoName>| {
                    let of = Generator::Entity(Box::new(names.swap_remove(0)));
                    generated(Some(role.clone()), Some(of))
                };
                made_from(&[merged_entity], room, offset, offset)
            }
            (_, []) if PATTERNS.contains(&class) => {
                merged(Some(feature), sources, room).map(Cell::assume)
            }
            _ => self.partly(made_by, sources, room),
        }
    }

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
            (key, [Cell::Entity(entity)]) if PATTERNS.contains(&class) && key.contains('-') => {
                self.copied(record, feature, key, &[entity], room)
            }
            _ => self.partly(made_by, sources, room),
        }
    }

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

    fn profile_sketch(&self, record: &NamedRecord<'a>) -> Option<u32> {
        self.named
            .target(record, "Profile")
            .or_else(|| self.named.target(record, "ExtendedProfile"))
            .and_then(|profile| match profile.fields().entities("ProfileList") {
                [only] => Some(*only),
                _ => None,
            })
    }

    /// A `Rib` or `Slot` side face (`key = "0"`) generated from its unique
    /// profile sketch element and one or more path curves or elements. The
    /// paths are omitted from the neutral name, so the result is marked partial.
    fn swept_side(
        &self,
        made_by: &Making<'_, 'a>,
        sources: &[&Cell],
        room: &mut usize,
    ) -> Option<Cell> {
        let Making {
            record,
            feature,
            key,
            ..
        } = *made_by;
        let profile = self.profile_sketch(record);
        let element = match sources {
            [first, second] => match (
                swept_profile(first, second, profile),
                swept_profile(second, first, profile),
            ) {
                (Some(element), None) | (None, Some(element)) => element,
                _ => return None,
            },
            _ if sources.len() >= 3 => {
                let profile_sketch = profile?;
                let mut found = None;
                for source in sources {
                    match source {
                        Cell::Element(Some(element)) if element.sketch == profile_sketch => {
                            if found.replace(element).is_some() {
                                return None;
                            }
                        }
                        other if swept_path(other, profile_sketch) => {}
                        _ => return None,
                    }
                }
                found?
            }
            _ => return None,
        };
        let role = role(record.class(), key, true)?;
        of_element(NameKind::Face, feature, Some(role), Some(element), room)
            .map(|cell| cell.leaving_out(true))
    }

    /// A `GSMLoft` face (`key = ""`) generated from two or more sketch elements
    /// or unassumed edge or face curves, with at least one decoded sketch
    /// element. Section, guide, and support roles are not separated by the
    /// naming report, so the generators are omitted and the name is marked
    /// partial.
    fn loft_face(feature: &FeatureId, sources: &[&Cell], room: &mut usize) -> Option<Cell> {
        let mut has_sketch_element = false;
        for source in sources {
            match source {
                Cell::Element(Some(_)) => has_sketch_element = true,
                Cell::Element(None) => {}
                Cell::Entity(entity)
                    if !entity.assumed
                        && matches!(entity.kind, Some(NameKind::Edge | NameKind::Face)) => {}
                _ => return None,
            }
        }
        has_sketch_element.then_some(())?;
        made(generated(NameKind::Face, feature, None, None), room)
            .map(|cell| cell.leaving_out(true))
    }

    fn generator<'c>(&self, record: &NamedRecord<'a>, sources: &[&'c Cell]) -> Option<&'c Cell> {
        let one = |admits: &dyn Fn(&Cell) -> bool| {
            let mut found = sources.iter().copied().filter(|source| admits(source));
            found.next().filter(|_| found.next().is_none())
        };
        if let Some(Cell::Placed(profile)) = one(&|source| matches!(source, Cell::Placed(_))) {
            return Some(profile);
        }
        let profile = self.profile_sketch(record);
        one(&|source| match source {
            Cell::Element(Some(element)) => Some(element.sketch) == profile,
            _ => false,
        })
        .or_else(|| one(&|source| matches!(source, Cell::Element(Some(_)))))
        .or_else(|| one(&|_| true))
    }

    fn copied(
        &self,
        record: &NamedRecord<'a>,
        feature: &FeatureId,
        key: &str,
        of: &[&Entity],
        room: &mut usize,
    ) -> Option<Cell> {
        let parts = key.split('-').collect::<Vec<_>>();
        let (first, second, inner) = match *parts.as_slice() {
            [first, second] => (first, second, None),
            [first, second, inner_first, inner_second] if record.class() == "RectPattern" => {
                (first, second, Some((inner_first, inner_second)))
            }
            _ => return None,
        };
        let outer_instance = self.instance(record, first.parse().ok()?, second.parse().ok()?)?;
        let inner_cell = if let Some((inner_first, inner_second)) = inner {
            let (inner_record, inner_feature) = self.unique_rect_seed(record)?;
            let inner_steps = (
                inner_first.parse::<i32>().ok()?,
                inner_second.parse::<i32>().ok()?,
            );
            match self.instance_or_seed(inner_record, inner_steps.0, inner_steps.1)? {
                PatternStep::Instance(inner_instance) => {
                    let copy = |mut names: Vec<TopoName>| TopoName::Instance {
                        feature: inner_feature.clone(),
                        instance: inner_instance.clone(),
                        of: Box::new(names.swap_remove(0)),
                    };
                    Some(made_from(of, room, copy, copy)?)
                }
                PatternStep::Seed => None,
            }
        } else {
            None
        };
        let copy = |mut names: Vec<TopoName>| TopoName::Instance {
            feature: feature.clone(),
            instance: outer_instance.clone(),
            of: Box::new(names.swap_remove(0)),
        };
        match inner_cell.as_ref() {
            Some(Cell::Entity(entity)) => made_from(&[entity], room, copy, copy),
            _ => made_from(of, room, copy, copy),
        }
    }

    /// A three-part `RectPattern` face key `<role>-<i>-<j>` whose child is an
    /// unindexed `Skt2DWire` owned by the pattern's unique stated `Hole` seed.
    fn copied_hole_wire(
        &self,
        feature: &FeatureId,
        pattern: &NamedRecord<'a>,
        key: &str,
        sources: &[&Cell],
        child_entities: &[Option<u32>],
        room: &mut usize,
    ) -> Option<Cell> {
        let parts = key.split('-').collect::<Vec<_>>();
        let [role_key, first, second] = *parts.as_slice() else {
            return None;
        };
        let role = numbered_role(role_key)?;
        let ([Cell::Element(None)], [Some(child_id)]) = (sources, child_entities) else {
            return None;
        };
        let child = self.named.record(self.graph, *child_id)?;
        if child.class() != WIRES {
            return None;
        }
        let (hole_id, hole_feature) = self.unique_seed_of_class(pattern, "Hole")?;
        if child.object.owner_entity_id() != Some(hole_id) {
            return None;
        }
        let outer_instance = self.instance(pattern, first.parse().ok()?, second.parse().ok()?)?;
        let seed = made(
            generated(NameKind::Face, hole_feature, Some(role), None),
            room,
        )?;
        let Cell::Entity(seed_entity) = &seed else {
            return None;
        };
        let copy = |mut names: Vec<TopoName>| TopoName::Instance {
            feature: feature.clone(),
            instance: outer_instance.clone(),
            of: Box::new(names.swap_remove(0)),
        };
        made_from(&[seed_entity], room, copy, copy)
    }

    /// The unique `RectPattern` seed feature of a `RectPattern`, when its
    /// `ListSpec` and `Item` fields select a single stated `RectPattern`.
    fn unique_rect_seed<'s>(
        &'s self,
        pattern: &NamedRecord<'a>,
    ) -> Option<(&'r NamedRecord<'a>, &'s FeatureId)> {
        let (seed_id, feature) = self.unique_seed_of_class(pattern, "RectPattern")?;
        Some((self.named.record(self.graph, seed_id)?, feature))
    }

    /// The unique seed entity and feature id of `expected_class` selected by a
    /// pattern's `ListSpec` and `Item` fields.
    fn unique_seed_of_class<'s>(
        &'s self,
        pattern: &NamedRecord<'a>,
        expected_class: &str,
    ) -> Option<(u32, &'s FeatureId)> {
        let mut seed_id = None;
        for &id in pattern
            .fields()
            .entities("ListSpec")
            .iter()
            .chain(pattern.fields().entity("Item").iter())
        {
            match seed_id {
                None => seed_id = Some(id),
                Some(prev) if prev == id => {}
                Some(_) => return None,
            }
        }
        let seed_id = seed_id?;
        let seed = self.named.record(self.graph, seed_id)?;
        if seed.class() != expected_class {
            return None;
        }
        Some((seed_id, self.stated.features.get(&seed_id)?))
    }

    /// The instance index of a `RectPattern`, or `PatternStep::Seed` when
    /// both step counts are zero (the seed position itself).
    fn instance_or_seed(
        &self,
        pattern: &NamedRecord<'a>,
        first: i32,
        second: i32,
    ) -> Option<PatternStep> {
        if first == 0 && second == 0 {
            let selects = |name| self.named.target(pattern, name);
            let opens = |name| {
                selects(name).is_none_or(|position| {
                    matches!(position.value().and_then(|value| value.integer()), Some(1))
                })
            };
            return (opens("i") && opens("j")).then_some(PatternStep::Seed);
        }
        self.instance(pattern, first, second)
            .map(PatternStep::Instance)
    }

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
        } else if class == "UserPattern" {
            let numbers = pattern.properties().integers("InstanceNumberList")?;
            let points = pattern.fields().entities("VertexList").len();
            (second == 0 && first >= 1 && numbers.len() == points).then_some(())?;
            let mut matches = numbers
                .iter()
                .enumerate()
                .filter_map(|(position, &number)| (number == first).then_some(position));
            let position = matches.next()?;
            matches.next().is_none().then_some(())?;
            vec![i32::try_from(position.checked_add(1)?).ok()?]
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

    fn precedes(&self, name: &TopoName, user: u32) -> bool {
        let place = |feature| self.stated.places.get(feature);
        let Some((set, position)) = self.stated.features.get(&user).and_then(place) else {
            return true;
        };
        name.features()
            .filter_map(place)
            .all(|(in_set, at)| in_set != set || at < position)
    }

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

    pub(super) fn limit(&mut self, native_ref: &str) {
        self.limited.insert(native_ref.to_owned());
    }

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
            if name.is_none() && !matches!(cell, Some(Cell::Unmade)) {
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
                    ..NameEntry::new()
                },
            );
        }
        Ok(NameTable::from(entries))
    }

    pub(super) fn push_to(self, losses: &mut Vec<LossNote>) {
        match self.unread {
            Some(0) => {}
            Some(count) => losses.push(CatiaLossCode::DesignNamesUnstated.note(format!(
                "the current faces have no name: {count} naming report(s) have no reading, or are not the part's only report"
            ))),
            None => losses.push(CatiaLossCode::DesignNamesUnstated.note(
                "the current faces have no name: naming report unread count overflowed usize",
            )),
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
                    NamedCount::of(&records),
                )));
            }
        }
    }
}

/// The unique owning feature of each `CATSHM_FeatForTopoStorage`, and the
/// unique decoded element of each projected, intersected, silhouette, or
/// offset sketch set.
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
            if projection_mode(class).is_some() {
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

fn stored_elements(sketch: &SketchRecord) -> impl Iterator<Item = (&SketchEntityId, &str)> {
    let curves = sketch.curves.iter();
    let splines = sketch.splines.iter();
    curves
        .map(|curve| (&curve.id, curve.native_ref.as_str()))
        .chain(splines.map(|spline| (&spline.id, spline.native_ref.as_str())))
}

fn projected_elements(sketch: &SketchRecord) -> impl Iterator<Item = (&SketchEntityId, &str)> {
    sketch
        .projections
        .iter()
        .map(|element| (&element.id, element.native_ref.as_str()))
}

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
    cadmpeg_core::decode::unique_entries(recorded.values().filter_map(|element| {
        let record = named.record(graph, element.entity)?;
        let number = record.properties().integers("ReportName")?.pop()?;
        let owner = *owners.get(&element.pick.sketch)?;
        Some(((owner, number), element.clone()))
    }))
}

fn bounding_kind(class: &str) -> Option<NameKind> {
    match class {
        "FeatureWIREREDGE" | "FeatureBORDERREDGE" => Some(NameKind::Edge),
        "FeatureWIREFVERTEX" | "FeatureBORDERFVERTEX" => Some(NameKind::Vertex),
        _ => None,
    }
}

fn limited(label: &NamedRecord<'_>) -> bool {
    LIMITS
        .iter()
        .any(|field| !label.fields().entities(field).is_empty())
}

fn merges(class: &str) -> bool {
    classes::BODY_FEATURES.contains(&class)
        || classes::SHEET_METAL.contains(&class)
        || BLENDS.contains(&class)
        || PATTERNS.contains(&class)
        || classes::boolean(class).is_some()
}

fn generates(class: &str) -> bool {
    class == MULTI_PAD
        || classes::SHEET_METAL.contains(&class)
        || matches!(
            classes::operation(class),
            Operation::Extrude { .. }
                | Operation::SurfaceExtrude
                | Operation::Revolve { .. }
                | Operation::Sweep { .. }
                | Operation::Stiffener
                | Operation::Loft
                | Operation::Fill
                | Operation::Shell
                | Operation::OffsetSurface
                | Operation::ThickSurface
                | Operation::Extrapolate
                | Operation::Wall
                | Operation::SheetMetal
                | Operation::Curve(
                    Curve::Helix
                        | Curve::Spiral
                        | Curve::Intersection
                        | Curve::Projection
                        | Curve::Combined
                )
                | Operation::Shape(_)
        )
}

fn selects(class: &str) -> bool {
    class.strip_prefix("Feature").is_some_and(|kind| {
        [
            "REDGE",
            "FEDGE",
            "FVERTEX",
            "FSUR",
            "RSUR",
            "IntersectionEdge",
        ]
        .iter()
        .any(|end| kind.ends_with(end))
    })
}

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
        (NameKind::Face, _) if selects(class) => {
            let faces = faces_of(&raw)?;
            (faces.len() > 1).then_some(())?;
            merged(None, &raw, room).map(Cell::assume)
        }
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

fn faces_of<'c>(sources: &[&'c Cell]) -> Option<Vec<&'c Entity>> {
    sources
        .iter()
        .map(|source| match source {
            Cell::Entity(face) if face.kind == Some(NameKind::Face) => Some(face),
            _ => None,
        })
        .collect()
}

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

fn paired_role(key: &str) -> Option<GenerationRole> {
    let (first, second) = key.split_once('-')?;
    (numbered_role(first).is_some() && numbered_role(second).is_some()).then_some(())?;
    CodecName::new(&cadmpeg_ir::codec_id!("catia"), &format!("key:{key}"))
        .map(GenerationRole::Other)
}

fn numbered_role(key: &str) -> Option<GenerationRole> {
    (!key.is_empty() && key.bytes().all(|byte| byte.is_ascii_digit())).then_some(())?;
    CodecName::new(&cadmpeg_ir::codec_id!("catia"), &format!("key:{key}"))
        .map(GenerationRole::Other)
}

fn sketched(element: Option<&Element>) -> Option<Generator> {
    match &element?.pick.target {
        PickTarget::SketchEntity(id) => Some(Generator::SketchEntity(id.clone())),
        _ => None,
    }
}

fn swept_path(cell: &Cell, profile_sketch: u32) -> bool {
    match cell {
        Cell::Entity(entity) => {
            !entity.assumed && matches!(entity.kind, Some(NameKind::Edge | NameKind::Face))
        }
        Cell::Element(Some(other_element)) => other_element.sketch != profile_sketch,
        _ => false,
    }
}

fn swept_profile<'c>(cand: &'c Cell, other: &Cell, profile: Option<u32>) -> Option<&'c Element> {
    let Cell::Element(Some(element)) = cand else {
        return None;
    };
    let matches_profile = profile.is_some_and(|sketch| element.sketch == sketch);
    (swept_path(other, element.sketch)
        && (matches_profile || (profile.is_none() && !matches!(other, Cell::Element(_)))))
    .then_some(element)
}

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

fn wrap_instance(
    feature: &FeatureId,
    instance: &InstanceIndex,
    entity: &Entity,
    room: &mut usize,
) -> Option<Cell> {
    let depth = entity.depth.checked_add(1)?;
    let nodes = entity.nodes.checked_add(1)?;
    (depth <= MAX_NAME_DEPTH && nodes <= MAX_NAME_NODES).then_some(())?;
    *room = room.checked_sub(1)?;
    let wrap = |name: &TopoName| TopoName::Instance {
        feature: feature.clone(),
        instance: instance.clone(),
        of: Box::new(name.clone()),
    };
    Some(Cell::Entity(Entity {
        kind: entity.kind,
        name: wrap(&entity.name),
        partial: entity.partial,
        assumed: entity.assumed,
        origin: wrap(&entity.origin),
        nodes,
        depth,
    }))
}

fn made(name: TopoName, room: &mut usize) -> Option<Cell> {
    let origin = name.clone();
    made_from(&[], room, |_| name, |_| origin)
}

fn made_from(
    sources: &[&Entity],
    room: &mut usize,
    name: impl FnOnce(Vec<TopoName>) -> TopoName,
    origin: impl FnOnce(Vec<TopoName>) -> TopoName,
) -> Option<Cell> {
    let max_depth = sources.iter().map(|it| it.depth).max().unwrap_or(0_usize);
    let depth = max_depth.checked_add(1)?;
    let nodes = sources
        .iter()
        .try_fold(1_usize, |nodes, it| nodes.checked_add(it.nodes))?;
    (depth <= MAX_NAME_DEPTH && nodes <= MAX_NAME_NODES).then_some(())?;
    *room = room.checked_sub(nodes)?;
    let name = name(sources.iter().map(|it| it.name.clone()).collect());
    Some(Cell::Entity(Entity {
        kind: name.kind(),
        name,
        partial: sources.iter().any(|it| it.partial),
        assumed: sources.iter().any(|it| it.assumed),
        origin: origin(sources.iter().map(|it| it.origin.clone()).collect()),
        nodes,
        depth,
    }))
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Entity,
    Merged,
    /// A thickness face wrapper of a sheet-metal node, with key `0`, `1`, or `2`.
    Thickness,
}

#[derive(Debug, PartialEq)]
struct Node<'t> {
    kind: Kind,
    key: Cow<'t, str>,
    children: Vec<usize>,
    closed: usize,
}

fn parse(text: &str) -> Option<Vec<Node<'_>>> {
    let mut rest = text.strip_prefix('2')?;
    let mut nodes = Vec::<Node<'_>>::new();
    let mut open = Vec::<usize>::new();
    let mut closed = 0_usize;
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
            closed = closed.checked_add(1)?;
            nodes[index].closed = closed;
            rest = after;
            if open.is_empty() {
                return rest.is_empty().then_some(nodes);
            }
        } else {
            let after = rest.strip_prefix('#')?;
            let end = after.find(['(', ')', '#'])?;
            let (number, after) = after.split_at(end);
            let child = usize::try_from(hex_number(number.as_bytes())?)
                .ok()?
                .checked_sub(1)?;
            (nodes.get(child)?.closed != 0).then_some(())?;
            nodes[*open.last()?].children.push(child);
            rest = after;
        }
    }
}

type Nodes<'t> = (Vec<Node<'t>>, Vec<Option<u32>>);

fn opened<'t>(root: u32, read: impl Fn(u32) -> Option<LocationNode>) -> Option<Nodes<'t>> {
    let mut nodes = Vec::<Node<'t>>::new();
    let mut entities = Vec::new();
    let mut closed = 0_usize;
    let mut room = MAX_NAME_NODES;
    crate::naming_report::walk_location(
        root,
        &mut room,
        MAX_NAME_DEPTH,
        |id| {
            let stored = read(id)?;
            Some((
                (stored.entity, stored.key),
                stored.children.into_iter().map(Some),
            ))
        },
        |event| match event {
            crate::naming_report::WalkEvent::Open {
                value: (entity, key),
                parent,
                index,
            } => {
                if let Some(parent) = parent {
                    nodes[parent].children.push(index);
                }
                let key = key.text()?.into_owned();
                let kind = match entity {
                    Some(_) => Kind::Entity,
                    None if key.is_empty() => Kind::Merged,
                    None => return None,
                };
                entities.push(entity);
                nodes.push(Node {
                    kind,
                    key: Cow::Owned(key),
                    children: Vec::new(),
                    closed: 0,
                });
                Some(())
            }
            crate::naming_report::WalkEvent::Close { index } => {
                closed = closed.checked_add(1)?;
                nodes[index].closed = closed;
                Some(())
            }
        },
    )?;
    Some((nodes, entities))
}

fn closing_order(nodes: &[Node<'_>]) -> Vec<usize> {
    let mut order = (0..nodes.len()).collect::<Vec<_>>();
    order.sort_unstable_by_key(|index| nodes[*index].closed);
    order
}

pub(super) fn settle(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
) -> Result<Option<LossNote>, CodecError> {
    let Some(scope) = ir.design.scopes.first() else {
        return Ok(None);
    };
    if ir.design.names.entries().is_empty() {
        return Ok(None);
    }
    let dependencies = ir.design_dependencies().map_err(CodecError::malformed)?;
    let pinned = pinned_positions(ctx, ir)?;
    let mut states = HashMap::new();
    for state in scope.current.iter().filter(|it| !it.bodies.is_empty()) {
        let features = Rc::new(held(&dependencies, &pinned, [&state.at]));
        for body in &state.bodies {
            states.insert(body.clone(), Rc::clone(&features));
        }
    }
    let geometry = &ir.geometry;
    let faces = geometry.body_owners().of_faces(&geometry.faces);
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
            .and_then(|body| states.get(*body))
            .is_some_and(|features| name.features().all(|it| features.contains(it)));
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
        NamedCount::of(&dropped),
    ))))
}

pub(super) fn pinned_positions<'i>(
    ctx: &DecodeContext<'_>,
    ir: &'i CadIr,
) -> Result<HashMap<&'i FeatureId, Vec<&'i Position>>, CodecError> {
    struct Collector<'a>(Vec<&'a Position>);
    impl<'a> Visit<'a> for Collector<'a> {
        fn selection<O: MemberOrder>(
            &mut self,
            selection: &'a Selection<O>,
        ) -> Result<(), CodecError> {
            if let Anchor::Pinned(position) = &selection.at {
                self.0.push(position);
            }
            Ok(())
        }
    }
    let mut pinned = HashMap::new();
    for feature in &ir.design.features {
        let mut collector = Collector(Vec::new());
        feature.definition.operation.walk(ctx, &mut collector)?;
        if !collector.0.is_empty() {
            pinned.insert(&feature.id, collector.0);
        }
    }
    Ok(pinned)
}

pub(super) fn held<'p>(
    dependencies: &DesignDependencies,
    pinned: &HashMap<&FeatureId, Vec<&Position>>,
    positions: impl IntoIterator<Item = &'p Position>,
) -> BTreeSet<FeatureId> {
    let mut features = positions
        .into_iter()
        .filter_map(|at| dependencies.features_at(at))
        .flatten()
        .collect::<BTreeSet<_>>();
    let mut open = features.iter().cloned().collect::<Vec<_>>();
    while let Some(feature) = open.pop() {
        if let Some(states) = pinned.get(&feature) {
            for state in states {
                for on in dependencies.features_at(state).into_iter().flatten() {
                    if features.insert(on.clone()) {
                        open.push(on);
                    }
                }
            }
        }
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

#[cfg(test)]
mod tests;
