// SPDX-License-Identifier: Apache-2.0
//! The part's feature tree as the projection states it: its bodies and
//! sets, the members of the part's own group, and the tree records no design
//! record can state.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{hash_map::Entry, BTreeSet, HashMap, HashSet};
use std::ops::ControlFlow;

use cadmpeg_core::graph::follow;

use cadmpeg_core::graph::dependency_order;

use crate::classes;
use crate::native::display::display_name;
use crate::native::feature_tree::{
    member_list_field, part_root, CatiaFeatureContainer, CatiaFeatureMember, CatiaFeatureReference,
    CatiaFeatureTarget, CatiaSegmentValue, UDF_SET_CLASS,
};
use crate::native::inline_location;
use crate::native::named_records::graph_catalogs;
use crate::native::named_records::{NamedRecord, NamedRecords};
use crate::native::CatiaNative;
use crate::object_graph::ModelingGraphScope;
use crate::operation::Operation;

pub(super) struct Tree<'a> {
    pub(super) graph_offset: u64,
    pub(super) root: &'a CatiaFeatureContainer,
    pub(super) group: Vec<Item<'a>>,
    pub(super) sets: Vec<Set<'a>>,
    pub(super) current: Evidence<u32>,
    pub(super) unstated: Vec<Unstated>,
    pub(super) unlisted: Vec<String>,
    unlisted_ids: Vec<u32>,
    pub(super) unread_lists: Vec<&'a str>,
    pub(super) tools: BooleanTools<'a>,
    pub(super) nested: Vec<Item<'a>>,
    pub(super) owned: HashSet<u32>,
    pub(super) template_members: HashMap<u32, Vec<u32>>,
    /// Internal section sketches owned by a hole, mapping sketch entity to hole
    /// entity.
    pub(super) hole_sections: HashMap<u32, u32>,
}

pub(super) type BooleanTools<'a> = HashMap<u32, Result<&'a CatiaFeatureContainer, &'static str>>;

pub(super) struct Set<'a> {
    pub(super) container: &'a CatiaFeatureContainer,
    pub(super) name: Option<&'a str>,
    pub(super) kind: SetKind,
    pub(super) members: Vec<Item<'a>>,
    pub(super) opens_empty: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SetKind {
    Body,
    Group,
    KindUnread,
}

pub(super) enum Item<'a> {
    Feature {
        entity_id: u32,
        record: &'a str,
        class: &'a str,
    },
    Unread {
        member: &'a CatiaFeatureMember,
        reason: &'static str,
    },
    Set(Set<'a>),
}

impl Item<'_> {
    pub(super) fn entity_id(&self) -> u32 {
        match self {
            Item::Feature { entity_id, .. } => *entity_id,
            Item::Unread { member, .. } => member.entity_id,
            Item::Set(set) => set.container.entity_id,
        }
    }

    /// The object record of a listed feature, for a member that is no set.
    pub(super) fn object_record(&self) -> Option<&str> {
        match self {
            Item::Feature { record, .. } => Some(record),
            Item::Unread { member, .. } => {
                let target = member.target.as_ref()?;
                Some(&target.object_record)
            }
            Item::Set(_) => None,
        }
    }

    pub(super) fn leaves_solid(&self) -> bool {
        match self {
            Item::Feature { class, .. } => classes::operation(class).leaves_solid(),
            Item::Unread { .. } => false,
            Item::Set(set) => set.kind != SetKind::Body,
        }
    }
}

pub(super) struct Unstated {
    pub(super) record: String,
    pub(super) reason: String,
}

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
    let catalog = graph_catalogs(&native.catalogs, &native.object_graphs)
        .get(graph.id.as_str())
        .copied();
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
    let mut held = HashSet::new();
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
            if owner.is_some() {
                held.insert(tool.entity_id);
            }
            holders.entry(tool.entity_id).or_default().push(format!(
                ", the tool of {} ({})",
                boolean.object_record, boolean.class.name
            ));
        }
        tools.insert(boolean.entity_id, tool);
    }
    let (unlisted_ids, unlisted): (Vec<u32>, Vec<String>) = sets[first_unlisted..]
        .iter()
        .filter(|set| !held.contains(&set.container.entity_id))
        .map(|set| {
            let container = set.container;
            let holders = holders
                .remove(&container.entity_id)
                .unwrap_or_default()
                .concat();
            (
                container.entity_id,
                format!(
                    "{} ({}{holders})",
                    container.object_record, container.class.name
                ),
            )
        })
        .unzip();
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
        unlisted_ids,
        tools,
        nested: Vec::new(),
        owned: HashSet::new(),
        template_members: HashMap::new(),
        hole_sections: HashMap::new(),
    }))
}

const OWN_FIELDS: [&str; 4] = ["_FtrList", "Component", "ResultIN", "ResultOUT"];
const PROFILE: (&str, &str) = ("Profile", "ProfileList");
const DEFINITION: &str = "TypeObject";
const NATIVE_WIREFRAME: [&str; 2] = ["GSMExtremum", "GSMNear"];

impl<'a> Tree<'a> {
    pub(super) fn expand_templates(&mut self, named: &NamedRecords<'a>) {
        let graph = self.root.object_graph.as_str();
        let mut placed = HashSet::new();
        placed.insert(self.root.entity_id);
        collect_placed(&self.group, &mut placed);
        for set in &self.sets {
            placed.insert(set.container.entity_id);
            collect_placed(&set.members, &mut placed);
        }
        let mut expander = Expander {
            named,
            graph,
            placed: &mut placed,
            template_members: &mut self.template_members,
            unstated: &mut self.unstated,
            newly_placed_booleans: Vec::new(),
        };
        expander.list(&mut self.group, None);
        for set in &mut self.sets {
            expander.set(set);
        }
        let newly_placed = expander.newly_placed_booleans;
        if !newly_placed.is_empty() {
            let mut held_expanded = HashSet::new();
            for (entity_id, body_id) in newly_placed {
                let Some(Ok(tool)) = self.tools.get(&entity_id).copied() else {
                    continue;
                };
                if tool.entity_id == body_id {
                    self.tools.insert(
                        entity_id,
                        Err("no field selects an eligible ordered root body"),
                    );
                } else {
                    held_expanded.insert(tool.entity_id);
                }
            }
            if !held_expanded.is_empty() {
                let mut keep = self
                    .unlisted_ids
                    .iter()
                    .map(|id| !held_expanded.contains(id));
                self.unlisted.retain(|_| keep.next().unwrap_or(true));
                self.unlisted_ids.retain(|id| !held_expanded.contains(id));
            }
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

fn add_owned<'a>(items: &mut Vec<Item<'a>>, owned: &mut HashMap<u32, Vec<Item<'a>>>) {
    for mut item in std::mem::take(items) {
        if let Item::Set(set) = &mut item {
            add_owned(&mut set.members, owned);
        }
        items.extend(owned.remove(&item.entity_id()).unwrap_or_default());
        items.push(item);
    }
}

struct Selected<'s, 'a> {
    named: &'s NamedRecords<'a>,
    graph: &'s str,
    listed: &'s HashMap<u32, u32>,
    skipped: &'s HashMap<u32, u32>,
    entered: HashSet<u32>,
    definitions: HashSet<u32>,
    order: Vec<u32>,
}

impl Selected<'_, '_> {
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
    let mut sections: HashMap<_, _> =
        cadmpeg_core::decode::unique_entries(listed.iter().filter_map(|&entity_id| {
            let record = named.record(graph, entity_id)?;
            if !matches!(record.class(), "Hole" | "CATSm_Hole3D") {
                return None;
            }
            let [profile] = *record.fields().entities("Profile") else {
                return None;
            };
            if anchors.contains_key(&profile) || !is_sketch(profile) {
                return None;
            }
            classes::is_sketch(named.record(graph, profile)?.class())
                .then_some((profile, entity_id))
        }));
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

fn nests(class: &str) -> bool {
    class.starts_with("GSM")
        && (NATIVE_WIREFRAME.contains(&class)
            || !matches!(classes::operation(class), Operation::Native { .. }))
}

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

struct Expander<'a, 'e> {
    named: &'e NamedRecords<'a>,
    graph: &'e str,
    placed: &'e mut HashSet<u32>,
    template_members: &'e mut HashMap<u32, Vec<u32>>,
    unstated: &'e mut Vec<Unstated>,
    newly_placed_booleans: Vec<(u32, u32)>,
}

impl<'a> Expander<'a, '_> {
    fn set(&mut self, set: &mut Set<'a>) {
        let body_id = (set.kind == SetKind::Body).then_some(set.container.entity_id);
        self.list(&mut set.members, body_id);
    }

    fn list(&mut self, items: &mut Vec<Item<'a>>, body_id: Option<u32>) {
        let original = std::mem::take(items);
        for item in original {
            let mut item = item;
            if let Item::Set(ref mut set) = item {
                self.set(set);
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
            let Some(record) = self.named.record(self.graph, udf_id) else {
                self.unstated.push(Unstated {
                    record: format!("entity {udf_id}"),
                    reason: "UdfFeature record is absent".to_owned(),
                });
                continue;
            };
            let mut seen = HashSet::new();
            let mut components = Vec::new();
            for &id in record.fields().entities("UdfComponents") {
                if self.placed.contains(&id) || !seen.insert(id) {
                    continue;
                }
                let Some(target) = self.named.record(self.graph, id) else {
                    self.unstated.push(Unstated {
                        record: format!("entity {id}"),
                        reason: format!("UdfComponents member of entity {udf_id} is absent"),
                    });
                    continue;
                };
                let class = target.class();
                let op = classes::operation(class);
                if matches!(op, Operation::Unread) {
                    self.unstated.push(Unstated {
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
            let ordered = order_components(self.named, self.graph, &components);
            let mut member_ids = Vec::with_capacity(ordered.len());
            for (entity_id, record, class) in ordered {
                self.placed.insert(entity_id);
                member_ids.push(entity_id);
                if let Some(owner_body) = body_id {
                    if classes::boolean(class).is_some() {
                        self.newly_placed_booleans.push((entity_id, owner_body));
                    }
                }
                items.push(Item::Feature {
                    entity_id,
                    record,
                    class,
                });
            }
            self.template_members.insert(udf_id, member_ids);
        }
    }
}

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
    result_lists: &'m HashMap<&'a str, &'a CatiaFeatureContainer>,
    listed: &'m BTreeSet<u32>,
    names: HashMap<&'a str, &'a str>,
    main: Option<&'a str>,
    absorbed: HashSet<&'a str>,
    placed: HashMap<u32, u32>,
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
            let Some(position) = index.checked_add(1) else {
                self.unstated.push(Unstated {
                    record: parent.object_record.clone(),
                    reason: format!(
                        "membership past usize::MAX for entity {} repeats an earlier placement",
                        member.entity_id
                    ),
                });
                return None;
            };
            self.unstated.push(Unstated {
                record: parent.object_record.clone(),
                reason: format!(
                    "membership at position {position} for entity {} repeats an earlier placement",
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
        if depth >= MAX_SET_DEPTH {
            return unread("is a set below the deepest stated set");
        }
        Some(Item::Set(self.set(container, depth)))
    }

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
                            .is_some_and(|class| classes::makes_solid(&class.name))
                    })))
        {
            SetKind::Body
        } else {
            SetKind::KindUnread
        };
        let mut members = Vec::with_capacity(listed.len());
        let mut first_placements = true;
        for (index, member) in listed.iter().enumerate() {
            let Some(child_depth) = depth.checked_add(1) else {
                self.unstated.push(Unstated {
                    record: container.object_record.clone(),
                    reason: "set depth overflows usize".to_owned(),
                });
                first_placements = false;
                continue;
            };
            members.extend(self.results(container, member, child_depth));
            let item = self.item(container, index, member, child_depth);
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
