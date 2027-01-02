// SPDX-License-Identifier: Apache-2.0
//! Neutral drawing structure from the stored `TechDraw` objects.
//!
//! A record states each stored property once: in the member whose meaning it
//! has, or under its own name in `native_options` or `source_settings`. A
//! property that no value there can state is named in the record's one
//! `drawing.fact-unstated` loss. An annotation object is an annotation and no
//! drawing.

use crate::property_type::{FLOAT_TAG, INTEGER_TAG};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;

use cadmpeg_core::decode::{DecodeContext, View as Bytes};
use cadmpeg_core::graph::follow;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::drawings::{
    Clip, Drawing, DrawingDefinition, EdgeClass, HiddenLineMethod, Placed, ProjectionAngle,
    ProjectionGroup, ScaleFrom, Sheet, SheetSize, Template, View, ViewDerivation,
};
use cadmpeg_ir::ids::DrawingId;
use cadmpeg_ir::ids::{Identity, OccurrenceId};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

use super::source_links;
use crate::annotation::hosts::Hosts;
use crate::annotation::optional_scalar_property;
use crate::design::{draft, is_design_object};
use crate::drawing_roles::{neutral_drawing_id, role_of, LinkTargets, Role};
use crate::enumeration::Enumeration;
use crate::facts::{
    attribute, bool_property, link_targets, link_text, optional_vector_property, point, Facts,
};
use crate::loss::FreecadLossCode;
use crate::native::{id_key, stored_property, DrawingRecord, ObjectRecord, PropertyRecord};

const SETTINGS: &[&str] = &[
    "AutoDistribute",
    "FileGeomPattern",
    "FileHatchPattern",
    "Focus",
    "Height",
    "KeepUpdated",
    "LockPosition",
    "NextBalloonIndex",
    "Orientation",
    "ScaleType",
    "ScrubCount",
    "ShowFrame",
    "ShowHighlight",
    "ShowMatting",
    "Template",
    "Width",
    "spacingX",
    "spacingY",
];

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    model: &mut Model,
    records: &[DrawingRecord],
    properties: &[PropertyRecord],
    entries: &BTreeMap<String, Bytes<'_>>,
    targets: &LinkTargets,
    hosts: &Hosts,
) -> Result<Vec<LossNote>, CodecError> {
    let by_owner = crate::native::properties_by_owner(properties);
    let owned = |object: &str| by_owner.get(object).map_or(&[][..], Vec::as_slice);
    let mut placements = HashMap::new();
    for record in records {
        let owned = owned(&record.object);
        if super::read_properties(record.kind.as_str(), owned).len() == owned.len() {
            placements.insert(record.object.as_str(), placement(record, owned));
        }
    }
    let graph = Graph::new(records, targets, owned)?;
    let mut losses = Vec::new();
    let mut assets = BTreeMap::new();
    for record in records {
        let Some(role) = role_of(record.kind.as_str()) else {
            continue;
        };
        let mut reader = Reader {
            record,
            facts: Facts::new(ctx, owned(&record.object)),
            members_left_out: false,
        };
        let id = neutral_drawing_id(&record.object)?;
        let definition = match role {
            Role::Sheet => {
                DrawingDefinition::Sheet(reader.sheet(targets, hosts, &graph, &placements))
            }
            Role::Template => DrawingDefinition::Template(reader.template()),
            Role::Group => {
                DrawingDefinition::ProjectionGroup(reader.group(targets, hosts, &placements))
            }
            Role::Clip => DrawingDefinition::Clip(reader.clip(targets, hosts, &placements)),
            Role::View => {
                if let Some(code) = geometry_loss(record.kind.as_str()) {
                    losses.push(code.note(format!(
                        "{} {}: projected edges are not stored curves",
                        record.kind.as_str(),
                        record.object
                    )));
                }
                DrawingDefinition::View(Box::new(reader.view(&id, targets, &graph, &mut losses)))
            }
            Role::Native => DrawingDefinition::Native {
                native_type: NonBlankString::new(record.kind.as_str().to_owned()),
            },
        };
        if graph.listed.contains(record.object.as_str()) {
            if placements[record.object.as_str()].position.is_some() {
                reader.facts.consumed.mark_all(["X", "Y"]);
            }
            if role != Role::Group {
                reader.facts.consumed.mark("Rotation");
            }
        }
        let mut drawing = Drawing::new(id, definition);
        drawing.name = reader.facts.text("Label").map(NonBlankString::into_string);
        drawing.visible = reader.facts.flag("Visibility");
        drawing.assets = reader.facts.assets(entries, &mut assets)?;
        drawing.native_ref =
            Some(Identity::try_from(record.object.as_str()).map_err(CodecError::malformed)?);
        reader.facts.rest(|name, key, value| {
            let unused = name == "Scale" && matches!(role, Role::View | Role::Group);
            let map = if unused || SETTINGS.contains(&name) {
                &mut drawing.source_settings
            } else {
                &mut drawing.native_options
            };
            map.insert(key, value);
        });
        if reader.members_left_out {
            drawing.unstated = Some(Unstated::Members);
        }
        if !reader.facts.unstated.is_empty() {
            losses.push(FreecadLossCode::DrawingFactUnstated.note(format!(
                "drawing {} does not state {}",
                drawing.id,
                reader.facts.unstated.join(", ")
            )));
        }
        model.drawings.push(drawing);
    }
    model.assets.extend(assets.into_values());
    Ok(losses)
}

pub(crate) fn resolve_targets(
    ir: &mut CadIr,
    parents: &HashMap<OccurrenceId, OccurrenceId>,
    sources: &[ObjectRecord],
    losses: &mut Vec<LossNote>,
) {
    fn claim<'a>(
        objects: &mut HashMap<String, Option<PmiTarget>>,
        stated: impl Iterator<Item = (Option<&'a str>, PmiTarget)>,
    ) {
        let mut own = HashMap::new();
        for (native, target) in stated {
            if let Some(native) = native {
                cadmpeg_core::decode::insert_unique(&mut own, id_key(native).to_owned(), target);
            }
        }
        for (object, target) in own {
            objects
                .entry(object)
                .and_modify(|claimed| *claimed = claimed.take().or_else(|| target.clone()))
                .or_insert(target);
        }
    }
    let mut occurrences = HashMap::new();
    claim(
        &mut occurrences,
        ir.model
            .occurrences
            .iter()
            .filter(|occurrence| !crate::product::is_array_copy(occurrence, parents))
            .map(|occurrence| {
                let target = PmiTarget::Occurrence {
                    occurrence: occurrence.id.clone(),
                };
                (occurrence.native_ref.as_ref().map(Identity::as_str), target)
            }),
    );
    let mut products = HashMap::new();
    claim(
        &mut products,
        ir.model.product_definitions.iter().map(|product| {
            let target = PmiTarget::Product {
                product: product.id.clone(),
            };
            (product.native_ref.as_ref().map(Identity::as_str), target)
        }),
    );
    let unfolds = crate::design::v11::unfolds::derived(&ir.design.features);
    let mut features = HashMap::new();
    claim(
        &mut features,
        ir.design
            .features
            .iter()
            .filter(|feature| {
                let object = feature.native_ref.as_ref().map(Identity::as_str);
                object
                    .and_then(|object| unfolds.get(object))
                    .is_none_or(|unfold| **unfold == feature.id)
            })
            .map(|feature| {
                let target = PmiTarget::Feature {
                    feature: feature.id.clone(),
                };
                (feature.native_ref.as_ref().map(Identity::as_str), target)
            }),
    );
    let one = |objects: &HashMap<String, Option<PmiTarget>>, name: &str| {
        objects.get(name).cloned().flatten()
    };
    let annotated = ir
        .model
        .pmi
        .iter_mut()
        .flat_map(|annotation| &mut annotation.targets);
    for target in annotated {
        if let Some(resolved) = target.entity.unresolved_text().and_then(|name| {
            one(&occurrences, name)
                .or_else(|| one(&products, name))
                .or_else(|| one(&features, name))
        }) {
            target.entity = resolved;
        }
    }
    let containers = Containers {
        parents,
        placements: ir
            .model
            .occurrences
            .iter()
            .map(|occurrence| (&occurrence.id, occurrence))
            .collect(),
        links: sources
            .iter()
            .filter(|object| matches!(object.type_name.as_str(), "App::Link" | "App::LinkPython"))
            .map(|object| id_key(object.id()))
            .collect(),
    };
    for drawing in &mut ir.model.drawings {
        let mut away = Vec::new();
        let mut frames = BTreeSet::new();
        let shown = drawing.shows_mut().into_iter().flatten();
        for (index, target) in shown.enumerate() {
            let Some(name) = target.entity.unresolved_text().map(str::to_owned) else {
                continue;
            };
            if let Some(PmiTarget::Occurrence { occurrence }) = one(&occurrences, &name) {
                match containers.standing(&name, &occurrence) {
                    Some(Standing::Document(path)) => {
                        target.path = path;
                        frames.insert(None);
                    }
                    Some(Standing::Container(container)) => {
                        away.push((index, name));
                        frames.insert(Some(container));
                    }
                    None => {
                        away.push((index, name));
                        continue;
                    }
                }
                target.entity = PmiTarget::Occurrence { occurrence };
            } else if occurrences.contains_key(&name) || one(&features, &name).is_none() {
                if products.contains_key(&name) {
                    away.push((index, name));
                }
            } else if let Some(feature) = one(&features, &name) {
                target.entity = feature;
                frames.insert(None);
            }
        }
        let one_frame = frames.len() <= 1;
        let mut unplaced = Vec::new();
        let mut shows = drawing.shows_mut();
        for (index, name) in away {
            let Some(target) = shows.as_mut().and_then(|shows| shows.get_mut(index)) else {
                continue;
            };
            if one_frame && target.entity.unresolved_text().is_none() {
                continue;
            }
            if let Some(text) = NonBlankString::new(name.clone()) {
                target.entity = PmiTarget::unresolved(cadmpeg_ir::codec_id!("fcstd"), text);
            }
            unplaced.push(name);
        }
        if !unplaced.is_empty() {
            losses.push(FreecadLossCode::DrawingFactUnstated.note(format!(
                "drawing {} does not state where it shows {}",
                drawing.id,
                unplaced.join(", ")
            )));
        }
    }
}

enum Standing {
    Document(Option<OccurrencePath>),
    Container(OccurrenceId),
}

struct Containers<'a> {
    parents: &'a HashMap<OccurrenceId, OccurrenceId>,
    placements: HashMap<&'a OccurrenceId, &'a Occurrence>,
    links: BTreeSet<&'a str>,
}

impl Containers<'_> {
    fn standing(&self, name: &str, occurrence: &OccurrenceId) -> Option<Standing> {
        let mut chain = Vec::new();
        let mut link = occurrence;
        while let Some(parent) = self.parents.get(link) {
            if chain.len() > self.parents.len() {
                return None;
            }
            chain.push(*self.placements.get(parent)?);
            link = parent;
        }
        let moved = chain
            .iter()
            .any(|container| container.transform != Some(Transform::default()));
        if let Some(container) = chain.first().filter(|_| moved && self.links.contains(name)) {
            return Some(Standing::Container(container.id.clone()));
        }
        let path = chain
            .into_iter()
            .rev()
            .map(|container| container.id.clone())
            .collect::<OccurrencePath>();
        Some(Standing::Document((!path.0.is_empty()).then_some(path)))
    }
}

pub(crate) fn targets_feature(
    ir: &CadIr,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
) -> bool {
    let drafted = draft::features(objects, properties);
    let names = objects
        .iter()
        .filter(|object| {
            is_design_object(&object.type_name) || drafted.contains(object.id().as_str())
        })
        .map(|object| id_key(object.id()))
        .collect::<BTreeSet<_>>();
    let shown = ir.model.drawings.iter().flat_map(Drawing::shows);
    let annotated = ir
        .model
        .pmi
        .iter()
        .flat_map(|annotation| &annotation.targets);
    shown.chain(annotated).any(|target| {
        target
            .entity
            .unresolved_text()
            .is_some_and(|name| names.contains(name))
    })
}

struct Placement {
    position: Option<FiniteVector<2>>,
    rotation: Option<Angle>,
}

fn real(owned: &[&PropertyRecord], name: &str) -> Option<FiniteReal> {
    FiniteReal::new(
        attribute(stored_property(owned, name)?, FLOAT_TAG)?
            .parse()
            .ok()?,
    )
}

fn placement(record: &DrawingRecord, owned: &[&PropertyRecord]) -> Placement {
    let position = real(owned, "X").zip(real(owned, "Y"));
    let rotation = real(owned, "Rotation")
        .and_then(|degrees| Angle::new(degrees.get().to_radians()))
        .filter(|_| role_of(record.kind.as_str()) != Some(Role::Group));
    Placement {
        position: position.map(|(x, y)| FiniteVector::from([x, y])),
        rotation,
    }
}

fn scale(owned: &[&PropertyRecord]) -> Option<PositiveReal> {
    PositiveReal::from_finite(real(owned, "Scale")?)
}

fn scale_from(owned: &[&PropertyRecord]) -> Option<ScaleFrom> {
    match Enumeration::named(owned, "ScaleType")?.entry(&["Page", "Automatic", "Custom"])? {
        "Page" => Some(ScaleFrom::Sheet),
        "Automatic" => Some(ScaleFrom::Fit),
        "Custom" => Some(ScaleFrom::Own),
        _ => None,
    }
}

struct Graph<'a> {
    listed: BTreeSet<&'a str>,
    inside: BTreeSet<DrawingId>,
    anchors: BTreeMap<DrawingId, Option<DrawingId>>,
    groups: BTreeMap<DrawingId, DrawingId>,
    scales: BTreeMap<DrawingId, (Option<PositiveReal>, Option<ScaleFrom>)>,
    pages: BTreeMap<DrawingId, Option<PositiveReal>>,
}

impl<'a> Graph<'a> {
    fn new<'p>(
        records: &'a [DrawingRecord],
        targets: &LinkTargets,
        owned: impl Fn(&str) -> &'p [&'p PropertyRecord],
    ) -> Result<Self, CodecError> {
        let mut graph = Self {
            listed: BTreeSet::new(),
            inside: BTreeSet::new(),
            anchors: BTreeMap::new(),
            groups: BTreeMap::new(),
            scales: BTreeMap::new(),
            pages: BTreeMap::new(),
        };
        let mut sheets = BTreeMap::new();
        let mut listers = BTreeMap::new();
        for (object, (owner, role)) in
            crate::drawing_roles::listers(records, targets, |role, link| {
                targets
                    .drawing(link)
                    .is_some_and(|(_, target)| role.lists(*target))
            })
        {
            if let Some(id) = targets.id(&object) {
                if role == Role::Sheet {
                    sheets.insert(id.clone(), owner);
                } else {
                    graph.inside.insert(id.clone());
                    listers.insert(id.clone(), owner);
                }
            }
        }
        for record in records {
            let role = role_of(record.kind.as_str());
            let owned = owned(&record.object);
            let own = neutral_drawing_id(&record.object)?;
            if matches!(role, Some(Role::Sheet | Role::Group | Role::View)) {
                let scales = (scale(owned), scale_from(owned));
                graph.scales.insert(own.clone(), scales);
            }
            let views = record.relationships.get("Views").into_iter().flatten();
            for link in views.flatten() {
                let Some((id, item_role)) = targets.drawing(link) else {
                    continue;
                };
                if !role.is_some_and(|role| role.lists(*item_role)) {
                    continue;
                }
                graph.listed.extend(link.object());
                if role == Some(Role::Group) {
                    let anchor = one_link(record, "Anchor", targets, Role::View);
                    graph.anchors.insert(id.clone(), anchor);
                    graph
                        .groups
                        .entry(id.clone())
                        .or_insert_with(|| own.clone());
                }
            }
        }
        let mut known = HashMap::new();
        for id in graph.scales.keys() {
            let page = follow(id, &mut known, |id| match listers.get(id) {
                Some(lister) => ControlFlow::Continue(lister),
                None => {
                    ControlFlow::Break(sheets.get(id).and_then(|sheet| graph.scales.get(sheet)?.0))
                }
            });
            graph.pages.insert(id.clone(), page);
        }
        Ok(graph)
    }

    fn group_of(&self, record: &DrawingRecord, id: &DrawingId) -> Option<&DrawingId> {
        self.groups
            .get(id)
            .filter(|_| record.kind.as_str() == "TechDraw::DrawProjGroupItem")
    }

    fn scale(&self, record: &DrawingRecord, id: &DrawingId) -> Option<PositiveReal> {
        let id = self.group_of(record, id).unwrap_or(id);
        let (own, from) = *self.scales.get(id)?;
        match from {
            Some(ScaleFrom::Sheet) => *self.pages.get(id)?,
            _ => own,
        }
    }
}

impl Role {
    fn lists(self, item: Self) -> bool {
        match self {
            Self::Sheet | Self::Clip => {
                matches!(item, Self::View | Self::Group | Self::Clip | Self::Native)
            }
            Self::Group => matches!(item, Self::View | Self::Native),
            Self::Template | Self::View | Self::Native => false,
        }
    }
}

fn one_link(
    record: &DrawingRecord,
    name: &str,
    targets: &LinkTargets,
    role: Role,
) -> Option<DrawingId> {
    let Some([Some(link)]) = record.relationships.get(name).map(Vec::as_slice) else {
        return None;
    };
    targets
        .drawing(link)
        .filter(|(_, target)| *target == role)
        .map(|(id, _)| id.clone())
}

struct Reader<'a, 'ctx> {
    record: &'a DrawingRecord,
    facts: Facts<'a, 'ctx>,
    members_left_out: bool,
}

impl Reader<'_, '_> {
    fn sheet(
        &mut self,
        targets: &LinkTargets,
        hosts: &Hosts,
        graph: &Graph<'_>,
        placements: &HashMap<&str, Placement>,
    ) -> Sheet {
        Sheet {
            template: self.link("Template", targets, Role::Template),
            items: self.items(Role::Sheet, targets, hosts, &graph.inside, placements),
            scale: self.scale(None),
            projection: self.projection(&["First angle", "Third angle"]),
            ..Sheet::new()
        }
    }

    fn template(&mut self) -> Template {
        self.facts.consumed.mark("EditableTexts");
        Template {
            size: self.size(),
            ..Template::default()
        }
    }

    fn group(
        &mut self,
        targets: &LinkTargets,
        hosts: &Hosts,
        placements: &HashMap<&str, Placement>,
    ) -> ProjectionGroup {
        let items = self.items(Role::Group, targets, hosts, &BTreeSet::new(), placements);
        let mut anchor = self.link("Anchor", targets, Role::View);
        if let Some(named) = &anchor {
            if !items.iter().any(|item| &item.drawing == named) {
                self.leave_out(format!("Anchor {named}, which the group does not list"));
                anchor = None;
            }
        }
        let scale_from = self.scale_from();
        ProjectionGroup {
            items,
            anchor,
            shows: self.shows(),
            scale: self.scale(scale_from),
            scale_from,
            projection: self.projection(&["Default", "First angle", "Third angle"]),
            ..ProjectionGroup::new()
        }
    }

    fn clip(
        &mut self,
        targets: &LinkTargets,
        hosts: &Hosts,
        placements: &HashMap<&str, Placement>,
    ) -> Clip {
        Clip {
            items: self.items(Role::Clip, targets, hosts, &BTreeSet::new(), placements),
            size: self.size(),
            ..Clip::new()
        }
    }

    fn view(
        &mut self,
        id: &DrawingId,
        targets: &LinkTargets,
        graph: &Graph<'_>,
        losses: &mut Vec<LossNote>,
    ) -> View {
        self.facts.consumed.mark_all(
            self.facts
                .owned
                .iter()
                .filter(|property| super::content::is_curve_list(property))
                .map(|property| property.name.as_str()),
        );
        let direction = optional_vector_property(self.facts.owned, "Direction")
            .and_then(NonzeroVector::from_finite);
        if direction.is_some() {
            self.facts.consumed.mark("Direction");
        }
        let x_direction = self.normal("XDirection");
        if x_direction.is_none() && self.facts.stored("XDirection").is_some() {
            self.facts.consumed.mark("XDirection");
            losses.push(FreecadLossCode::DrawingViewAxisNotTransferred.note(format!(
                "{}: XDirection has no admitted finite nonzero model axis",
                self.record.object
            )));
        }
        let mut edge_classes = BTreeMap::new();
        for (name, class) in [
            ("SmoothVisible", EdgeClass::VisibleSmooth),
            ("SeamVisible", EdgeClass::VisibleSeam),
            ("IsoVisible", EdgeClass::VisibleIso),
            ("HardHidden", EdgeClass::HiddenHard),
            ("SmoothHidden", EdgeClass::HiddenSmooth),
            ("SeamHidden", EdgeClass::HiddenSeam),
            ("IsoHidden", EdgeClass::HiddenIso),
        ] {
            if let Some(drawn) = self.facts.flag(name) {
                edge_classes.insert(class, drawn);
            }
        }
        let iso_count = self
            .facts
            .stored("IsoCount")
            .and_then(|property| attribute(property, INTEGER_TAG))
            .and_then(|text| text.parse().ok());
        if iso_count.is_some() {
            self.facts.consumed.mark("IsoCount");
        }
        let (scale, scale_from) = if graph.group_of(self.record, id).is_some() {
            (None, None)
        } else if self.record.kind.as_str() == "TechDraw::DrawProjGroupItem" {
            (self.scale(None), None)
        } else {
            let scale_from = self.scale_from();
            (self.scale(scale_from), scale_from)
        };
        let mut view = View {
            derivation: self.derivation(id, targets, graph),
            shows: self.shows(),
            scale,
            scale_from,
            direction,
            x_direction,
            origin: None,
            perspective: self.perspective(graph.scale(self.record, id)),
            hidden_line: self.facts.flag("CoarseView").map(|coarse| {
                if coarse {
                    HiddenLineMethod::Polygonal
                } else {
                    HiddenLineMethod::Exact
                }
            }),
            edge_classes,
            iso_count,
            caption: self.facts.text("Caption"),
            curves: Vec::new(),
        };
        if view.has_parallel_axes() {
            view.x_direction = None;
            self.facts.consumed.unmark("XDirection");
            losses.push(FreecadLossCode::DrawingViewAxisNotTransferred.note(format!(
                "{}: XDirection is parallel to Direction",
                self.record.object
            )));
        }
        view
    }

    fn derivation(
        &mut self,
        id: &DrawingId,
        targets: &LinkTargets,
        graph: &Graph<'_>,
    ) -> Option<ViewDerivation> {
        match self.record.kind.as_str() {
            "TechDraw::DrawProjGroupItem" => match graph.anchors.get(id) {
                Some(Some(anchor)) if anchor == id => None,
                Some(anchor) => Some(ViewDerivation::Projected { of: anchor.clone() }),
                None => Some(ViewDerivation::Projected { of: None }),
            },
            "TechDraw::DrawViewSection" | "TechDraw::DrawViewSectionPython" => {
                Some(ViewDerivation::Section {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.facts.text("SectionSymbol"),
                    origin: self.facts.vector("SectionOrigin").and_then(point),
                    normal: self.normal("SectionNormal"),
                })
            }
            "TechDraw::DrawComplexSection" | "TechDraw::DrawComplexSectionPython" => {
                Some(ViewDerivation::Section {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.facts.text("SectionSymbol"),
                    origin: None,
                    normal: None,
                })
            }
            "TechDraw::DrawViewDetail" | "TechDraw::DrawViewDetailPython" => {
                let center = match self.facts.vector("AnchorPoint").map(FiniteVector::get) {
                    Some([x, y, 0.0]) => FiniteVector::new([x, y]),
                    Some(_) => {
                        self.facts.consumed.unmark("AnchorPoint");
                        None
                    }
                    None => None,
                };
                Some(ViewDerivation::Detail {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.facts.text("Reference"),
                    center,
                    radius: self.facts.length("Radius"),
                })
            }
            _ => None,
        }
    }

    fn items(
        &mut self,
        role: Role,
        targets: &LinkTargets,
        hosts: &Hosts,
        inside: &BTreeSet<DrawingId>,
        placements: &HashMap<&str, Placement>,
    ) -> Vec<Placed> {
        let mut items = Vec::<Placed>::new();
        let mut seen = BTreeSet::new();
        let mut left_out = Vec::new();
        let links = self.record.relationships.get("Views");
        for link in links.into_iter().flatten().flatten() {
            match targets.drawing(link) {
                Some((id, listed)) if role.lists(*listed) => {
                    if inside.contains(id) || !seen.insert(id) {
                        continue;
                    }
                    let placed = link.object().and_then(|object| placements.get(object));
                    items.push(Placed {
                        position: placed.and_then(|placed| placed.position),
                        rotation: placed.and_then(|placed| placed.rotation),
                        ..Placed::new(id.clone())
                    });
                }
                _ if link.object().is_some_and(|object| hosts.places(object)) => {}
                _ => left_out.push(link_text(link)),
            }
        }
        if links.is_some() {
            self.facts.consumed.mark("Views");
        }
        if !left_out.is_empty() {
            self.leave_out(format!("the listed {}", left_out.join(", ")));
        }
        items
    }

    fn link(&mut self, name: &'static str, targets: &LinkTargets, role: Role) -> Option<DrawingId> {
        let links = self.record.relationships.get(name)?;
        self.facts.consumed.mark(name);
        let named = one_link(self.record, name, targets, role);
        if named.is_none() {
            let texts = links.iter().flatten().map(link_text).collect::<Vec<_>>();
            if !texts.is_empty() {
                self.leave_out(format!("{name} {}", texts.join(", ")));
            }
        }
        named
    }

    fn leave_out(&mut self, what: String) {
        self.members_left_out = true;
        self.facts.unstated.push(what);
    }

    fn shows(&mut self) -> Vec<InstanceTarget<PmiTarget>> {
        let mut shows = Vec::new();
        for name in ["Source", "XSource", "Sources"] {
            for link in source_links(self.facts.owned, name).iter().flatten() {
                match link_targets(link) {
                    Some(targets) => shows.extend(targets.into_iter().map(InstanceTarget::new)),
                    None => self.leave_out(format!("{name} {}", link_text(link))),
                }
            }
            if self.facts.stored(name).is_some() {
                self.facts.consumed.mark(name);
            }
        }
        shows
    }

    fn scale(&mut self, from: Option<ScaleFrom>) -> Option<PositiveReal> {
        let scale = scale(self.facts.owned).filter(|_| from != Some(ScaleFrom::Sheet));
        self.facts.consume("Scale", scale)
    }

    fn scale_from(&mut self) -> Option<ScaleFrom> {
        self.facts
            .consume("ScaleType", scale_from(self.facts.owned))
    }

    fn projection(&mut self, built_in: &[&str]) -> Option<ProjectionAngle> {
        let selected = Enumeration::named(self.facts.owned, "ProjectionType");
        let angle = match selected.and_then(|selected| selected.entry(built_in)) {
            Some("First angle") => Some(ProjectionAngle::First),
            Some("Third angle") => Some(ProjectionAngle::Third),
            Some("Default") => None,
            _ => return None,
        };
        self.facts.consumed.mark("ProjectionType");
        angle
    }

    fn perspective(&mut self, scale: Option<PositiveReal>) -> Option<PositiveLength> {
        let perspective = bool_property(self.facts.owned, "Perspective");
        let focus = optional_scalar_property(
            self.facts.owned,
            "Focus",
            &[
                "App::PropertyDistance",
                "App::PropertyLength",
                "App::PropertyFloat",
            ],
        );
        let distance = focus
            .zip(scale)
            .and_then(|(focus, scale)| PositiveLength::new(focus.get() / scale.get()));
        match (perspective, distance) {
            (Some(true), Some(distance)) => {
                self.facts.consumed.mark_all(["Perspective", "Focus"]);
                Some(distance)
            }
            (Some(false), _) => {
                self.facts.consumed.mark("Perspective");
                None
            }
            _ => None,
        }
    }

    fn size(&mut self) -> Option<SheetSize> {
        let size = self
            .facts
            .peek_length("Width")
            .zip(self.facts.peek_length("Height"))
            .map(|(width, height)| SheetSize { width, height });
        if size.is_some() {
            self.facts.consumed.mark_all(["Width", "Height"]);
        }
        size
    }

    fn normal(&mut self, name: &'static str) -> Option<NonzeroVector<3>> {
        let vector = self.facts.vector(name);
        let nonzero = vector.and_then(NonzeroVector::from_finite);
        if nonzero.is_none() {
            self.facts.consumed.unmark(name);
        }
        nonzero
    }
}

fn geometry_loss(runtime: &str) -> Option<FreecadLossCode> {
    match runtime {
        "TechDraw::DrawViewPart"
        | "TechDraw::DrawViewPartPython"
        | "TechDraw::DrawProjGroupItem"
        | "TechDraw::DrawViewSection"
        | "TechDraw::DrawViewSectionPython"
        | "TechDraw::DrawComplexSection"
        | "TechDraw::DrawComplexSectionPython"
        | "TechDraw::DrawViewDetail"
        | "TechDraw::DrawViewDetailPython"
        | "TechDraw::DrawBrokenView"
        | "TechDraw::DrawBrokenViewPython" => Some(FreecadLossCode::ViewGeometryNotStored),
        "TechDraw::DrawViewMulti"
        | "TechDraw::DrawViewMultiPython"
        | "TechDraw::DrawViewArch"
        | "TechDraw::DrawViewDraft"
        | "TechDraw::DrawViewDraftPython"
        | "TechDraw::DrawViewSpreadsheet"
        | "TechDraw::DrawViewSpreadsheetPython" => {
            Some(FreecadLossCode::ViewGeometryNotTransferred)
        }
        _ => None,
    }
}
