// SPDX-License-Identifier: Apache-2.0
//! The part's feature tree as the projection states it: its bodies and
//! sets, the members of the part's own group, and the tree records no design
//! record can state.

use std::collections::{hash_map::Entry, BTreeSet, HashMap, HashSet};
use std::ops::ControlFlow;

use cadmpeg_core::graph::follow;

use cadmpeg_core::graph::dependency_order;

use super::classes;
use crate::decode::ModelingGraphScope;
use crate::native::display::display_name;
use crate::native::feature_tree::{
    member_list_field, part_root, CatiaFeatureContainer, CatiaFeatureMember, CatiaFeatureReference,
    CatiaFeatureTarget, CatiaSegmentValue, UDF_SET_CLASS,
};
use crate::native::inline_location;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::CatiaNative;
use crate::operation::Operation;

/// The tree of one part root.
pub(super) struct Tree<'a> {
    /// Byte offset of the graph that holds the root, the key of its identities.
    pub(super) graph_offset: u64,
    /// The part root.
    pub(super) root: &'a CatiaFeatureContainer,
    /// Members the root lists outside every set.
    pub(super) group: Vec<Item<'a>>,
    /// The root's sets in list order, then the sets no read list holds.
    pub(super) sets: Vec<Set<'a>>,
    /// The entity the root's `CurrentFeature` selects: the in-work object.
    pub(super) current: Evidence<u32>,
    /// Tree records the projection does not state.
    pub(super) unstated: Vec<Unstated>,
    /// The sets among `sets` that no read list holds.
    pub(super) unlisted: Vec<String>,
    pub(super) unread_lists: Vec<&'a str>,
    /// The root body in each Boolean feature's tool slot, by Boolean entity.
    pub(super) tools: BooleanTools<'a>,
    /// The surface, wireframe, and datum features that no list holds, that
    /// another feature selects, directly or through another record, and that
    /// no listed feature owns.
    pub(super) nested: Vec<Item<'a>>,
    /// The members that no list holds. Each is in the container of the listed
    /// feature that owns it.
    pub(super) owned: HashSet<u32>,
    /// The expanded member entities of each `UdfFeature`, in execution order.
    pub(super) template_members: HashMap<u32, Vec<u32>>,
    /// Internal section sketches owned by a hole, mapping sketch entity to hole
    /// entity.
    pub(super) hole_sections: HashMap<u32, u32>,
}

pub(super) type BooleanTools<'a> = HashMap<u32, Result<&'a CatiaFeatureContainer, &'static str>>;

/// A body or a geometrical set and its members in stored order.
pub(super) struct Set<'a> {
    pub(super) container: &'a CatiaFeatureContainer,
    /// Display name that the container's record stores.
    pub(super) name: Option<&'a str>,
    pub(super) kind: SetKind,
    pub(super) members: Vec<Item<'a>>,
    /// No material enters the set before its members: it stores no import,
    /// and `members` is its whole list.
    pub(super) opens_empty: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetKind {
    /// A `MechanicalTool`, the `HybridBody` that `MainTool` selects, or a
    /// `HybridBody` that lists a feature only a body holds or that a Boolean
    /// absorbs.
    Body,
    /// A `UdfFeatureSet`, which holds user-feature records without an order.
    Group,
    /// Any other set: whether it is a body, an ordered geometrical set, or
    /// a geometrical set is unread.
    KindUnread,
}

/// One listed member, in stored order.
pub(super) enum Item<'a> {
    Feature {
        entity_id: u32,
        /// The object record.
        record: &'a str,
        class: &'a str,
    },
    /// A member whose record the decoder cannot read; it keeps its place.
    Unread {
        member: &'a CatiaFeatureMember,
        reason: &'static str,
    },
    Set(Set<'a>),
}

impl Item<'_> {
    /// The entity identity of the item's record.
    pub(super) fn entity_id(&self) -> u32 {
        match self {
            Item::Feature { entity_id, .. } => *entity_id,
            Item::Unread { member, .. } => member.entity_id,
            Item::Set(set) => set.container.entity_id,
        }
    }

    /// The item neither adds material to the body that lists it nor changes
    /// that body's material.
    pub(super) fn leaves_solid(&self) -> bool {
        match self {
            Item::Feature { class, .. } => classes::operation(class).leaves_solid(),
            Item::Unread { .. } => false,
            Item::Set(set) => set.kind != SetKind::Body,
        }
    }
}

/// A tree record the projection does not state, and why.
pub(super) struct Unstated {
    pub(super) record: String,
    pub(super) reason: String,
}

/// The deepest set that the projection states below the part root.
// resource-cap: MAX_SET_DEPTH = 2
pub(super) const MAX_SET_DEPTH: usize = 128;

const ORDERED_BODY_CLASS: &str = "MechanicalTool";
const MAIN_BODY_CLASS: &str = "HybridBody";
const SET_CLASSES: [&str; 4] = [
    ORDERED_BODY_CLASS,
    MAIN_BODY_CLASS,
    "GSMTool",
    UDF_SET_CLASS,
];

/// The tree of the one part root in the modelling graphs: `Ok(None)` where
/// the graphs hold no feature-tree record, and `Err` with the reason where
/// they hold records but no tree is read.
pub(super) fn read<'a>(
    native: &'a CatiaNative,
    scope: &ModelingGraphScope,
) -> Result<Option<Tree<'a>>, &'static str> {
    let in_scope = native
        .feature_containers
        .iter()
        .filter(|container| scope.contains(&container.object_graph))
        .collect::<Vec<_>>();
    if in_scope.is_empty() {
        return Ok(None);
    }
    let root = part_root(in_scope.iter().copied())
        .ok_or("the modelling graphs store no part root or several")?;
    let graph = native
        .object_graphs
        .iter()
        .find(|graph| graph.id == root.object_graph)
        .ok_or("the part root's object graph is absent")?;
    let containers = native
        .feature_containers
        .iter()
        .filter(|container| {
            container.object_graph == root.object_graph
                && SET_CLASSES.contains(&container.class.name.as_str())
        })
        .map(|container| (container.object_record.as_str(), container))
        .collect::<HashMap<_, _>>();
    let result_lists = native
        .feature_containers
        .iter()
        .filter(|container| {
            container.object_graph == root.object_graph
                && container.class.name == classes::RESULT_LIST
        })
        .map(|container| (container.object_record.as_str(), container))
        .collect::<HashMap<_, _>>();
    let main = RecordEvidence(root)
        .token("MainTool")
        .value()
        .and_then(|reference| reference.target.as_ref())
        .map(|target| target.object_record.as_str());
    let catalog = native
        .catalogs
        .iter()
        .find(|catalog| Some(&catalog.id) == graph.catalog.as_ref());
    let set_records = containers
        .values()
        .map(|container| container.entity_record.as_str())
        .collect::<BTreeSet<_>>();
    let names = native
        .entity_records
        .iter()
        .filter(|entity| set_records.contains(entity.id.as_str()))
        .filter_map(|entity| Some((entity.id.as_str(), display_name(entity, catalog?)?)))
        .collect();
    let absorbed = in_scope
        .iter()
        .copied()
        .filter(|boolean| {
            boolean.object_graph == root.object_graph
                && classes::boolean(&boolean.class.name).is_some()
        })
        .flat_map(|boolean| RecordEvidence(boolean).selected_tools())
        .flatten()
        .filter_map(|tool| Some(tool.target.as_ref()?.object_record.as_str()))
        .collect();
    let listed_anywhere = containers
        .values()
        .filter_map(|container| RecordEvidence(container).members().value())
        .flatten()
        .map(|member| member.entity_id)
        .collect::<BTreeSet<_>>();
    let mut walk = Walk {
        containers: &containers,
        result_lists: &result_lists,
        listed: &listed_anywhere,
        names,
        main,
        absorbed,
        placed: HashMap::from([(root.entity_id, root.entity_id)]),
        read_results: HashSet::new(),
        unstated: Vec::new(),
        unread_lists: Vec::new(),
    };
    let mut group = Vec::new();
    let mut sets = Vec::new();
    for (index, member) in walk.members(root).iter().enumerate() {
        group.extend(walk.results(root, member, 0));
        match walk.item(root, index, member, 0) {
            Some(Item::Set(set)) => sets.push(set),
            Some(item) => group.push(item),
            None => {}
        }
    }
    let mut unlisted_sets = containers
        .values()
        .copied()
        .filter(|container| {
            !walk.placed.contains_key(&container.entity_id)
                && !listed_anywhere.contains(&container.entity_id)
        })
        .collect::<Vec<_>>();
    unlisted_sets.sort_by(|a, b| a.object_record.cmp(&b.object_record));
    let first_unlisted = sets.len();
    for container in unlisted_sets {
        walk.placed.insert(container.entity_id, root.entity_id);
        sets.push(walk.set(container, 0));
    }
    for container in containers.values() {
        if !walk.placed.contains_key(&container.entity_id) {
            walk.unstated.push(Unstated {
                record: container.object_record.clone(),
                reason: "unreachable from every stated root".to_owned(),
            });
        }
    }
    walk.unstated.sort_by(|a, b| a.record.cmp(&b.record));
    let root_bodies = sets
        .iter()
        .filter(|set| set.kind == SetKind::Body)
        .map(|set| (set.container.object_record.as_str(), set.container))
        .collect::<HashMap<_, _>>();
    let mut holders = HashMap::<_, Vec<String>>::new();
    let mut tools = HashMap::new();
    for boolean in in_scope {
        if boolean.object_graph != root.object_graph
            || classes::boolean(&boolean.class.name).is_none()
        {
            continue;
        }
        let owner = walk.placed.get(&boolean.entity_id).copied();
        let tool = RecordEvidence(boolean).boolean_tool(&root_bodies, owner);
        if let Ok(tool) = tool {
            holders.entry(tool.entity_id).or_default().push(format!(
                ", the tool of {} ({})",
                boolean.object_record, boolean.class.name
            ));
        }
        tools.insert(boolean.entity_id, tool);
    }
    let unlisted = sets[first_unlisted..]
        .iter()
        .map(|set| {
            let container = set.container;
            let holders = holders
                .remove(&container.entity_id)
                .unwrap_or_default()
                .concat();
            format!(
                "{} ({}{holders})",
                container.object_record, container.class.name
            )
        })
        .collect();
    Ok(Some(Tree {
        graph_offset: graph.byte_offset,
        root,
        group,
        sets,
        current: RecordEvidence(root)
            .token("CurrentFeature")
            .map(|reference| reference.entity_id),
        unstated: walk.unstated,
        unread_lists: walk.unread_lists,
        unlisted,
        tools,
        nested: Vec::new(),
        owned: HashSet::new(),
        template_members: HashMap::new(),
        hole_sections: HashMap::new(),
    }))
}

/// The fields that select the parts or the results of a record, and not what
/// it reads.
const OWN_FIELDS: [&str; 4] = ["_FtrList", "Component", "ResultIN", "ResultOUT"];
/// The class of a record that selects a profile, and the field that does it.
const PROFILE: (&str, &str) = ("Profile", "ProfileList");
/// The field of a datum that selects the record that defines it.
const DEFINITION: &str = "TypeObject";
/// The wireframe classes that have no neutral operation.
const NATIVE_WIREFRAME: [&str; 2] = ["GSMExtremum", "GSMNear"];

impl<'a> Tree<'a> {
    /// Expand each `UdfFeature` with the non-set, unplaced modeling, datum,
    /// and sketch features that `UdfComponents` lists. Members follow their
    /// instance in `ResultIN`/`ResultOUT` order where chained, else in
    /// `UdfComponents` order.
    pub(super) fn expand_templates(&mut self, named: &NamedRecords<'a>) {
        let graph = self.root.object_graph.as_str();
        let mut placed = HashSet::new();
        placed.insert(self.root.entity_id);
        collect_placed(&self.group, &mut placed);
        for set in &self.sets {
            placed.insert(set.container.entity_id);
            collect_placed(&set.members, &mut placed);
        }
        expand_list(
            named,
            graph,
            &mut self.group,
            &mut placed,
            &mut self.template_members,
            &mut self.unstated,
        );
        for set in &mut self.sets {
            expand_set(
                named,
                graph,
                set,
                &mut placed,
                &mut self.template_members,
                &mut self.unstated,
            );
        }
    }

    /// Find the features that no list holds, and add each one that a listed
    /// feature owns to the container of that feature, right before it. A
    /// template instance and its members stay contiguous. `stated` tells
    /// whether an operation record states the feature of an entity.
    /// `is_sketch` tells whether an admitted sketch record exists for it.
    pub(super) fn nest(
        &mut self,
        named: &NamedRecords<'a>,
        stated: impl Fn(u32) -> bool,
        is_sketch: impl Fn(u32) -> bool,
    ) {
        let graph = self.root.object_graph.as_str();
        let mut listed = Vec::new();
        let mut sets = self.sets.iter().collect::<Vec<_>>();
        for item in &self.group {
            features_of(item, &mut listed, &mut sets);
        }
        while let Some(set) = sets.pop() {
            for item in &set.members {
                features_of(item, &mut listed, &mut sets);
            }
        }
        let mut anchors = listed
            .iter()
            .map(|id| (*id, *id))
            .collect::<HashMap<_, _>>();
        for (instance, members) in &self.template_members {
            anchors.extend(members.iter().map(|member| (*member, *instance)));
        }
        self.hole_sections = hole_sections(named, graph, &listed, &anchors, &is_sketch);
        let mut selected = Selected {
            named,
            graph,
            listed: &anchors,
            skipped: &self.hole_sections,
            entered: HashSet::new(),
            definitions: HashSet::new(),
            order: Vec::new(),
        };
        for entity_id in listed {
            selected.enter(entity_id);
        }
        let unlisted = named
            .graphs()
            .iter()
            .filter(|it| it.id == graph)
            .flat_map(|it| named.records(it))
            .map(|record| (record.entity.entity_id, record.class()))
            .filter(|(id, class)| {
                !class.is_empty()
                    && !anchors.contains_key(id)
                    && !self.hole_sections.contains_key(id)
                    && stated(*id)
            })
            .map(|(id, _)| id)
            .collect::<HashSet<_>>();
        let mut roots = unlisted.iter().copied().collect::<Vec<_>>();
        roots.sort_unstable();
        for entity_id in roots {
            selected.enter(entity_id);
        }
        let Selected {
            definitions, order, ..
        } = selected;
        let mut known = HashMap::new();
        let mut owned = HashMap::<u32, Vec<Item<'a>>>::new();
        for entity_id in order {
            let Some(record) = named.record(graph, entity_id) else {
                continue;
            };
            let states = unlisted.contains(&entity_id);
            if !states && (definitions.contains(&entity_id) || !nests(record.class())) {
                continue;
            }
            let item = Item::Feature {
                entity_id,
                record: record.object.id.as_str(),
                class: record.class(),
            };
            let owner = record.object.owner_entity_id();
            let anchor = owner.and_then(|owner| {
                follow(owner, &mut known, |id| {
                    if let Some(anchor) = anchors.get(&id) {
                        return ControlFlow::Break(Some(*anchor));
                    }
                    named
                        .record(graph, id)
                        .filter(|record| !SET_CLASSES.contains(&record.class()))
                        .and_then(|record| record.object.owner_entity_id())
                        .map_or(ControlFlow::Break(None), ControlFlow::Continue)
                })
            });
            if let Some(anchor) = anchor {
                self.owned.insert(entity_id);
                owned.entry(anchor).or_default().push(item);
            } else if !states {
                self.nested.push(item);
            }
        }
        self.nested.sort_unstable_by_key(Item::entity_id);
        add_owned(&mut self.group, &mut owned);
        for set in &mut self.sets {
            add_owned(&mut set.members, &mut owned);
        }
    }
}

/// Add to `items` the features that each one owns, right before it.
fn add_owned<'a>(items: &mut Vec<Item<'a>>, owned: &mut HashMap<u32, Vec<Item<'a>>>) {
    for mut item in std::mem::take(items) {
        if let Item::Set(set) = &mut item {
            add_owned(&mut set.members, owned);
        }
        items.extend(owned.remove(&item.entity_id()).unwrap_or_default());
        items.push(item);
    }
}

/// The records that no list holds and that a feature selects, directly or
/// through another record.
struct Selected<'s, 'a> {
    named: &'s NamedRecords<'a>,
    graph: &'s str,
    listed: &'s HashMap<u32, u32>,
    skipped: &'s HashMap<u32, u32>,
    entered: HashSet<u32>,
    /// The records that define a datum. Such a record is no feature.
    definitions: HashSet<u32>,
    /// The entered records, each after the ones that it selects.
    order: Vec<u32>,
}

impl Selected<'_, '_> {
    /// Enter the record of `root` and the records that it selects.
    fn enter(&mut self, root: u32) {
        let mut open = vec![(root, false)];
        while let Some((entity_id, left)) = open.pop() {
            if left {
                self.order.push(entity_id);
                continue;
            }
            let Some(record) = self.named.record(self.graph, entity_id) else {
                continue;
            };
            if !self.entered.insert(entity_id) {
                continue;
            }
            if !self.listed.contains_key(&entity_id) {
                open.push((entity_id, true));
            }
            let first = open.len();
            for (selected, defines) in selections(record) {
                if defines {
                    self.definitions.insert(selected);
                }
                if self.enters(selected) {
                    open.push((selected, false));
                }
            }
            open[first..].reverse();
        }
    }

    fn enters(&self, entity_id: u32) -> bool {
        !self.entered.contains(&entity_id)
            && !self.listed.contains_key(&entity_id)
            && !self.skipped.contains_key(&entity_id)
            && self
                .named
                .record(self.graph, entity_id)
                .is_some_and(|record| {
                    !SET_CLASSES.contains(&record.class())
                        && record
                            .fields()
                            .entity("FromExternalSpecification")
                            .is_none()
                })
    }
}

/// Internal section sketches owned by listed holes: an un-listed admitted
/// sketch selected by `Hole.Profile` or `CATSm_Hole3D.Profile` and by no other
/// feature.
fn hole_sections(
    named: &NamedRecords<'_>,
    graph: &str,
    listed: &[u32],
    anchors: &HashMap<u32, u32>,
    is_sketch: &impl Fn(u32) -> bool,
) -> HashMap<u32, u32> {
    let mut candidates = HashMap::<u32, Option<u32>>::new();
    for &entity_id in listed {
        let Some(record) = named.record(graph, entity_id) else {
            continue;
        };
        if !matches!(record.class(), "Hole" | "CATSm_Hole3D") {
            continue;
        }
        let Some([profile]) = (match record.fields().entities("Profile") {
            [one] => Some([*one]),
            _ => None,
        }) else {
            continue;
        };
        if anchors.contains_key(&profile) || !is_sketch(profile) {
            continue;
        }
        let Some(sketch) = named.record(graph, profile) else {
            continue;
        };
        if !classes::is_sketch(sketch.class()) {
            continue;
        }
        match candidates.entry(profile) {
            Entry::Vacant(entry) => {
                entry.insert(Some(entity_id));
            }
            Entry::Occupied(mut entry) => {
                entry.insert(None);
            }
        }
    }
    let mut sections = candidates
        .into_iter()
        .filter_map(|(sketch, hole)| Some((sketch, hole?)))
        .collect::<HashMap<_, _>>();
    if sections.is_empty() {
        return sections;
    }
    let mut rejected = HashSet::new();
    for record in named
        .graphs()
        .iter()
        .filter(|it| it.id == graph)
        .flat_map(|it| named.records(it))
    {
        let owner = record.object.owner_entity_id();
        let record_id = record.entity.entity_id;
        for (selected, _) in selections(record) {
            let Some(&hole) = sections.get(&selected) else {
                continue;
            };
            if record_id != hole && record_id != selected && owner != Some(selected) {
                rejected.insert(selected);
            }
        }
    }
    for id in rejected {
        sections.remove(&id);
    }
    sections
}

/// The entities that `record` reads, and whether each one defines it.
fn selections(record: &NamedRecord<'_>) -> Vec<(u32, bool)> {
    let fields = record.fields();
    let mut selected = Vec::new();
    for name in fields.names() {
        let skipped =
            OWN_FIELDS.contains(&name) || (record.class() == PROFILE.0 && name != PROFILE.1);
        if !skipped {
            let defines = name == DEFINITION;
            selected.extend(fields.entities(name).iter().map(|id| (*id, defines)));
        }
    }
    if let Some(location) = inline_location::read(record) {
        let linked = location.entity.into_iter().chain(location.children);
        selected.extend(linked.map(|id| (id, false)));
    }
    selected
}

/// Whether a record of `class` is a surface, wireframe, or datum feature that
/// another feature can hold.
fn nests(class: &str) -> bool {
    class.starts_with("GSM")
        && (NATIVE_WIREFRAME.contains(&class)
            || !matches!(classes::operation(class), Operation::Native { .. }))
}

/// Add the feature that `item` is to `features`, or the set to `sets`.
fn features_of<'s, 'a>(item: &'s Item<'a>, features: &mut Vec<u32>, sets: &mut Vec<&'s Set<'a>>) {
    match item {
        Item::Set(set) => sets.push(set),
        Item::Feature { .. } | Item::Unread { .. } => features.push(item.entity_id()),
    }
}

fn collect_placed(items: &[Item<'_>], placed: &mut HashSet<u32>) {
    for item in items {
        placed.insert(item.entity_id());
        if let Item::Set(set) = item {
            collect_placed(&set.members, placed);
        }
    }
}

fn expand_set<'a>(
    named: &NamedRecords<'a>,
    graph: &str,
    set: &mut Set<'a>,
    placed: &mut HashSet<u32>,
    template_members: &mut HashMap<u32, Vec<u32>>,
    unstated: &mut Vec<Unstated>,
) {
    expand_list(
        named,
        graph,
        &mut set.members,
        placed,
        template_members,
        unstated,
    );
}

fn expand_list<'a>(
    named: &NamedRecords<'a>,
    graph: &str,
    items: &mut Vec<Item<'a>>,
    placed: &mut HashSet<u32>,
    template_members: &mut HashMap<u32, Vec<u32>>,
    unstated: &mut Vec<Unstated>,
) {
    let original = std::mem::take(items);
    for item in original {
        let mut item = item;
        if let Item::Set(ref mut set) = item {
            expand_set(named, graph, set, placed, template_members, unstated);
            items.push(item);
            continue;
        }
        let udf = match &item {
            Item::Feature {
                entity_id,
                class: "UdfFeature",
                ..
            } => Some(*entity_id),
            _ => None,
        };
        items.push(item);
        let Some(udf_id) = udf else {
            continue;
        };
        let Some(record) = named.record(graph, udf_id) else {
            unstated.push(Unstated {
                record: format!("entity {udf_id}"),
                reason: "UdfFeature record is absent".to_owned(),
            });
            continue;
        };
        let mut seen = HashSet::new();
        let mut components = Vec::new();
        for &id in record.fields().entities("UdfComponents") {
            if placed.contains(&id) || !seen.insert(id) {
                continue;
            }
            let Some(target) = named.record(graph, id) else {
                unstated.push(Unstated {
                    record: format!("entity {id}"),
                    reason: format!("UdfComponents member of entity {udf_id} is absent"),
                });
                continue;
            };
            let class = target.class();
            let op = classes::operation(class);
            if matches!(op, Operation::Unread) {
                unstated.push(Unstated {
                    record: target.object.id.clone(),
                    reason: format!(
                        "UdfComponents member of entity {udf_id} has unread class {class}"
                    ),
                });
                continue;
            }
            if SET_CLASSES.contains(&class)
                || class == "UdfFeature"
                || target
                    .fields()
                    .entity("FromExternalSpecification")
                    .is_some()
                || matches!(
                    op,
                    Operation::Native { .. } | Operation::Stored | Operation::StoredSolid
                )
            {
                continue;
            }
            components.push((id, target.object.id.as_str(), class));
        }
        if components.is_empty() {
            continue;
        }
        let ordered = order_components(named, graph, &components);
        let mut member_ids = Vec::with_capacity(ordered.len());
        for (entity_id, record, class) in ordered {
            placed.insert(entity_id);
            member_ids.push(entity_id);
            items.push(Item::Feature {
                entity_id,
                record,
                class,
            });
        }
        template_members.insert(udf_id, member_ids);
    }
}

/// Topologically order `components` by `ResultIN` -> `ResultOUT` edges and
/// member-sketch references inside the list, keeping `UdfComponents` order
/// where no edge orders two entries.
fn order_components<'a>(
    named: &NamedRecords<'a>,
    graph: &str,
    components: &[(u32, &'a str, &'a str)],
) -> Vec<(u32, &'a str, &'a str)> {
    let index_by_id = components
        .iter()
        .enumerate()
        .map(|(index, (id, _, _))| (*id, index))
        .collect::<HashMap<_, _>>();
    let mut before = components.iter().map(|_| Vec::new()).collect::<Vec<_>>();
    let mut add_edge = |prev: u32, index: usize| {
        if let Some(&prev_index) = index_by_id.get(&prev) {
            if prev_index != index {
                before[index].push(prev_index);
            }
        }
    };
    for (index, (id, _, _)) in components.iter().enumerate() {
        let Some(record) = named.record(graph, *id) else {
            continue;
        };
        let fields = record.fields();
        if let Some((prev, "ResultOUT")) = fields.selected_field("ResultIN") {
            add_edge(prev, index);
        }
        for referenced in fields.all() {
            if let Some(&prev_index) = index_by_id.get(&referenced) {
                if matches!(
                    classes::operation(components[prev_index].2),
                    Operation::UnreadSketch
                ) {
                    add_edge(referenced, index);
                }
            }
        }
        for field in ["Profile", "ExtendedProfile"] {
            let Some(profile) = fields
                .entity(field)
                .and_then(|profile_id| named.record(graph, profile_id))
                .filter(|profile| profile.class() == "Profile")
            else {
                continue;
            };
            if let Some([sketch]) = profile.fields().list("ProfileList") {
                if let Some(&prev_index) = index_by_id.get(sketch) {
                    if matches!(
                        classes::operation(components[prev_index].2),
                        Operation::UnreadSketch
                    ) {
                        add_edge(*sketch, index);
                    }
                }
            }
        }
    }
    let mut order = dependency_order(
        components.len(),
        |index| std::mem::take(&mut before[index]),
        |index| index,
    );
    let ordered = order.iter().copied().collect::<HashSet<_>>();
    order.extend((0..components.len()).filter(|index| !ordered.contains(index)));
    order.into_iter().map(|index| components[index]).collect()
}

struct Walk<'a, 'm> {
    containers: &'m HashMap<&'a str, &'a CatiaFeatureContainer>,
    /// The features that list the results they state, by object record.
    result_lists: &'m HashMap<&'a str, &'a CatiaFeatureContainer>,
    /// The entities that the read list of a set holds.
    listed: &'m BTreeSet<u32>,
    /// The display names of the containers, by entity record.
    names: HashMap<&'a str, &'a str>,
    main: Option<&'a str>,
    /// The records that Boolean features select as tools.
    absorbed: HashSet<&'a str>,
    /// The first parent of each placed entity.
    placed: HashMap<u32, u32>,
    /// Result lists that were already scanned once.
    read_results: HashSet<&'a str>,
    unstated: Vec<Unstated>,
    unread_lists: Vec<&'a str>,
}

impl<'a> Walk<'a, '_> {
    fn members(&mut self, container: &'a CatiaFeatureContainer) -> &'a [CatiaFeatureMember] {
        match RecordEvidence(container).members() {
            Evidence::Read(members) => members,
            Evidence::Absent => &[],
            Evidence::Unread => {
                self.unread_lists.push(&container.object_record);
                &[]
            }
        }
    }

    fn item(
        &mut self,
        parent: &CatiaFeatureContainer,
        index: usize,
        member: &'a CatiaFeatureMember,
        depth: usize,
    ) -> Option<Item<'a>> {
        let Entry::Vacant(placement) = self.placed.entry(member.entity_id) else {
            self.unstated.push(Unstated {
                record: parent.object_record.clone(),
                reason: format!(
                    "membership at position {} for entity {} repeats an earlier placement",
                    index + 1,
                    member.entity_id
                ),
            });
            return None;
        };
        placement.insert(parent.entity_id);
        let unread = |reason| Some(Item::Unread { member, reason });
        let Some(target) = member.target.as_ref() else {
            return unread("selects no record");
        };
        let record = target.object_record.as_str();
        let Some(container) = self.containers.get(record).copied() else {
            return match target.class.as_ref() {
                None => unread("has no compact class"),
                Some(class) => match classes::read(&class.name) {
                    Some(class) => Some(Item::Feature {
                        entity_id: member.entity_id,
                        record,
                        class,
                    }),
                    None => unread("selects a blank catalog entry"),
                },
            };
        };
        if depth == MAX_SET_DEPTH {
            return unread("is a set below the deepest stated set");
        }
        Some(Item::Set(self.set(container, depth)))
    }

    /// The results that `member` of `parent` lists and that no set holds. The
    /// container that holds the feature holds them right before it.
    fn results(
        &mut self,
        parent: &CatiaFeatureContainer,
        member: &'a CatiaFeatureMember,
        depth: usize,
    ) -> Vec<Item<'a>> {
        let list = member
            .target
            .as_ref()
            .and_then(|target| self.result_lists.get(target.object_record.as_str()))
            .copied()
            .filter(|list| {
                !self.placed.contains_key(&member.entity_id)
                    && self.read_results.insert(list.object_record.as_str())
            });
        let Some(list) = list else {
            return Vec::new();
        };
        let mut results = Vec::new();
        for (index, result) in self.members(list).iter().enumerate() {
            let stated = result
                .target
                .as_ref()
                .and_then(|target| classes::read(&target.class.as_ref()?.name))
                .is_some_and(|class| {
                    !matches!(classes::operation(class), Operation::Native { .. })
                });
            if stated
                && !self.listed.contains(&result.entity_id)
                && !self.placed.contains_key(&result.entity_id)
            {
                results.extend(self.item(parent, index, result, depth));
            }
        }
        results
    }

    /// The set of `container`, which `depth` sets hold.
    fn set(&mut self, container: &'a CatiaFeatureContainer, depth: usize) -> Set<'a> {
        let listed = self.members(container);
        let kind = if container.class.name == UDF_SET_CLASS {
            SetKind::Group
        } else if container.class.name == ORDERED_BODY_CLASS
            || (container.class.name == MAIN_BODY_CLASS
                && (self.main == Some(container.object_record.as_str())
                    || self.absorbed.contains(container.object_record.as_str())
                    || listed.iter().any(|member| {
                        member
                            .target
                            .as_ref()
                            .and_then(|target| target.class.as_ref())
                            .is_some_and(|class| {
                                class.name == classes::STORED_SOLID
                                    || classes::BODY_FEATURES.contains(&class.name.as_str())
                                    || classes::boolean(&class.name).is_some()
                            })
                    })))
        {
            SetKind::Body
        } else {
            SetKind::KindUnread
        };
        let mut members = Vec::with_capacity(listed.len());
        let mut first_placements = true;
        for (index, member) in listed.iter().enumerate() {
            members.extend(self.results(container, member, depth + 1));
            let item = self.item(container, index, member, depth + 1);
            first_placements &= item.is_some();
            members.extend(item);
        }
        Set {
            container,
            name: self.names.get(container.entity_record.as_str()).copied(),
            kind,
            opens_empty: first_placements
                && matches!(
                    RecordEvidence(container).list("ListOfImports"),
                    Evidence::Absent
                ),
            members,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Evidence<T> {
    Absent,
    Read(T),
    Unread,
}

impl<T> Evidence<T> {
    fn map<U>(self, project: impl FnOnce(T) -> U) -> Evidence<U> {
        match self {
            Self::Absent => Evidence::Absent,
            Self::Read(value) => Evidence::Read(project(value)),
            Self::Unread => Evidence::Unread,
        }
    }

    pub(super) fn value(self) -> Option<T> {
        match self {
            Self::Read(value) => Some(value),
            Self::Absent | Self::Unread => None,
        }
    }
}

struct RecordEvidence<'a>(&'a CatiaFeatureContainer);

impl<'a> RecordEvidence<'a> {
    fn field<T>(
        &self,
        name: &str,
        read: impl FnOnce(&'a CatiaSegmentValue) -> Option<T>,
    ) -> Evidence<T> {
        let mut matches = self
            .0
            .segments
            .iter()
            .filter(|segment| segment.name == name);
        match (matches.next(), matches.next()) {
            (Some(segment), None) => read(&segment.value).map_or(Evidence::Unread, Evidence::Read),
            (None, _) if self.0.unsegmented_payload_offset.is_none() => Evidence::Absent,
            _ => Evidence::Unread,
        }
    }

    fn list(&self, name: &str) -> Evidence<&'a [CatiaFeatureMember]> {
        self.field(name, |value| match value {
            CatiaSegmentValue::List(members) => Some(members.as_slice()),
            _ => None,
        })
    }

    fn members(&self) -> Evidence<&'a [CatiaFeatureMember]> {
        self.list(member_list_field(&self.0.class.name))
    }

    fn token(&self, name: &str) -> Evidence<&'a CatiaFeatureReference> {
        self.field(name, |value| match value {
            CatiaSegmentValue::Token(reference) => Some(reference),
            _ => None,
        })
    }

    /// The members of `_FtrList` and `ToolList` in the tool slot of a Boolean.
    fn selected_tools(&self) -> [Option<&'a CatiaFeatureMember>; 2] {
        let feature_tool = self.members().value().and_then(|list| match list {
            [_, tool] => Some(tool),
            _ => None,
        });
        let explicit_tool = self.list("ToolList").value().and_then(|list| match list {
            [tool] => Some(tool),
            _ => None,
        });
        [feature_tool, explicit_tool]
    }

    /// The body that a Boolean absorbs. Its tool slot selects the body, or
    /// `SecondOperand` selects the body's result.
    fn boolean_tool(
        &self,
        root_bodies: &HashMap<&str, &'a CatiaFeatureContainer>,
        owner: Option<u32>,
    ) -> Result<&'a CatiaFeatureContainer, &'static str> {
        let body = |target: &CatiaFeatureTarget| {
            let body = *root_bodies.get(target.object_record.as_str())?;
            (Some(body.entity_id) != owner).then_some(body)
        };
        let [feature_tool, explicit_tool] = self
            .selected_tools()
            .map(|tool| body(tool?.target.as_ref()?));
        let operand_tool = self
            .field("SecondOperand", |value| match value {
                CatiaSegmentValue::FieldOf { record, name, .. } if name == "ResultOUT" => {
                    Some(record)
                }
                _ => None,
            })
            .value()
            .and_then(|record| body(record.target.as_ref()?));
        let mut tools = [feature_tool, explicit_tool, operand_tool]
            .into_iter()
            .flatten();
        let tool = tools
            .next()
            .ok_or("no field selects an eligible ordered root body")?;
        if tools.all(|other| other.entity_id == tool.entity_id) {
            Ok(tool)
        } else {
            Err("the fields select different bodies")
        }
    }
}
