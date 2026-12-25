// SPDX-License-Identifier: Apache-2.0
//! Neutral drawing structure from the stored `TechDraw` objects.
//!
//! A record states each stored property once: in the member whose meaning it
//! has, or under its own name in `native_options` or `source_settings`. A
//! property that no value there can state is named in the record's one
//! `drawing.fact-unstated` loss. An annotation object is an annotation and no
//! drawing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::ControlFlow;

use cadmpeg_core::decode::{DecodeContext, View as Bytes};
use cadmpeg_core::graph::follow;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::drawings::{
    Clip, Drawing, DrawingDefinition, DrawingId, EdgeClass, HiddenLineMethod, Placed,
    ProjectionAngle, ProjectionGroup, ScaleFrom, Sheet, SheetSize, Template, View, ViewDerivation,
};
use cadmpeg_ir::ids::{Identity, OccurrenceId};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};
use cadmpeg_ir::CadIr;

use super::{
    neutral_drawing_id, role_of, scalar_property, source_links, vector_property, LinkTargets, Role,
};
use crate::annotation::hosts::Hosts;
use crate::annotation::{
    bool_property, enumeration_entry, enumeration_property, optional_scalar_property,
};
use crate::design::{draft, is_design_object};
use crate::facts::{attribute, link_targets, link_text, point, Facts};
use crate::loss::FreecadLossCode;
use crate::native::{id_key, sole_named_property, DrawingRecord, ObjectRecord, PropertyRecord};

/// The stored properties that change nothing the drawing shows or means: how
/// the application edits, updates, and displays the record.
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
    let mut by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        by_owner.entry(&property.owner).or_default().push(property);
    }
    let owned = |object: &str| by_owner.get(object).map_or(&[][..], Vec::as_slice);
    let mut placements = HashMap::new();
    for record in records {
        let owned = owned(&record.object);
        if super::read_properties(record.kind.as_str(), owned).len() == owned.len() {
            placements.insert(record.object.as_str(), placement(ctx, record, owned)?);
        }
    }
    let graph = Graph::new(ctx, records, targets, owned)?;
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
                DrawingDefinition::Sheet(reader.sheet(targets, hosts, &graph, &placements)?)
            }
            Role::Template => DrawingDefinition::Template(reader.template()?),
            Role::Group => {
                DrawingDefinition::ProjectionGroup(reader.group(targets, hosts, &placements)?)
            }
            Role::Clip => DrawingDefinition::Clip(reader.clip(targets, hosts, &placements)?),
            Role::View => {
                if let Some(code) = geometry_loss(record.kind.as_str()) {
                    losses.push(code.note(format!(
                        "{} {}: projected edges are not stored curves",
                        record.kind.as_str(),
                        record.object
                    )));
                }
                DrawingDefinition::View(Box::new(reader.view(&id, targets, &graph, &mut losses)?))
            }
            Role::Native => DrawingDefinition::Native {
                native_type: NonBlankString::new(record.kind.as_str().to_owned()),
            },
        };
        if graph.listed.contains(record.object.as_str()) {
            reader.facts.consumed.extend(["X", "Y"]);
            if role != Role::Group {
                reader.facts.consumed.insert("Rotation");
            }
        }
        let mut drawing = Drawing::new(id, definition);
        drawing.name = reader.facts.text("Label")?.map(NonBlankString::into_string);
        drawing.visible = reader.facts.flag("Visibility")?;
        drawing.assets = reader.facts.assets(entries, &mut assets)?;
        drawing.native_ref =
            Some(Identity::try_from(record.object.as_str()).map_err(CodecError::malformed)?);
        reader.facts.rest(|name, key, value| {
            // The scale in force is another record's.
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

/// States the model object of each target of a view or an annotation that
/// names one object whole. A drawing shows an object where it stands, so that
/// is the object's one occurrence, else its one product definition, else its
/// one feature. An entry that a view shows is in the frame of the view: an
/// occurrence in a container has the path to it from the document, and an
/// object that does not stand in that frame stays a name.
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
                own.entry(id_key(native).to_owned())
                    .and_modify(|claimed| *claimed = None)
                    .or_insert(Some(target));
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
        // Entries of one container alone are in its frame, which is the
        // view's.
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

/// The coordinates in which a view shows an occurrence.
enum Standing {
    /// The document's, by the path to the occurrence from there.
    Document(Option<OccurrencePath>),
    /// Those of the container of a link, where the container stands elsewhere.
    Container(OccurrenceId),
}

/// The containers of the occurrences, and where they stand.
struct Containers<'a> {
    parents: &'a HashMap<OccurrenceId, OccurrenceId>,
    placements: HashMap<&'a OccurrenceId, &'a Occurrence>,
    links: BTreeSet<&'a str>,
}

impl Containers<'_> {
    /// Where a view shows the occurrence of the object `name`. `FreeCAD`
    /// places a link by the link's own placement alone, and any other object
    /// by its containers too.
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

/// Whether a view or an annotation names, as a name that stays unresolved, an
/// object that the design projection reads as a feature. A depth without the
/// design class does not hold it.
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

/// Where a lister places a record.
struct Placement {
    position: Option<FiniteVector<2>>,
    rotation: Option<Angle>,
}

/// The stored position and rotation of `record`. A projection group does not
/// turn on its page.
fn placement(
    ctx: &DecodeContext<'_>,
    record: &DrawingRecord,
    owned: &[&PropertyRecord],
) -> Result<Placement, CodecError> {
    let position = match (
        scalar_property(ctx, owned, "X")?,
        scalar_property(ctx, owned, "Y")?,
    ) {
        (Some(x), Some(y)) => Some(FiniteVector::from([x, y])),
        (None, None) => None,
        _ => {
            return Err(CodecError::malformed(format_args!(
                "drawing {} position requires both X and Y",
                record.id
            )));
        }
    };
    let rotation = scalar_property(ctx, owned, "Rotation")?
        .map(|degrees| {
            Angle::new(degrees.get().to_radians())
                .ok_or_else(|| CodecError::malformed("drawing rotation must be finite"))
        })
        .transpose()?
        .filter(|_| role_of(record.kind.as_str()) != Some(Role::Group));
    scale(ctx, owned)?;
    if let Some(direction) = vector_property(ctx, owned, "Direction")? {
        NonzeroVector::from_finite(direction)
            .ok_or_else(|| CodecError::malformed("drawing direction must be finite and nonzero"))?;
    }
    Ok(Placement { position, rotation })
}

fn scale(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
) -> Result<Option<PositiveReal>, CodecError> {
    scalar_property(ctx, owned, "Scale")?
        .map(|value| {
            PositiveReal::from_finite(value)
                .ok_or_else(|| CodecError::malformed("drawing scale must be positive and finite"))
        })
        .transpose()
}

fn scale_from(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
) -> Result<Option<ScaleFrom>, CodecError> {
    let selected = enumeration_property(ctx, owned, "ScaleType")?;
    Ok(
        match enumeration_entry(selected.as_ref(), &["Page", "Automatic", "Custom"]) {
            Some("Page") => Some(ScaleFrom::Sheet),
            Some("Automatic") => Some(ScaleFrom::Fit),
            Some("Custom") => Some(ScaleFrom::Own),
            _ => None,
        },
    )
}

/// What the records list of each other.
struct Graph<'a> {
    /// The objects a page, a group, or a clip lists.
    listed: BTreeSet<&'a str>,
    /// The records a group or a clip lists, which a page that lists them too
    /// does not place.
    inside: BTreeSet<DrawingId>,
    /// The anchor of the group that lists each record.
    anchors: BTreeMap<DrawingId, Option<DrawingId>>,
    /// The group that lists each record.
    groups: BTreeMap<DrawingId, DrawingId>,
    /// The stored scale of each record, and where the record takes it from.
    scales: BTreeMap<DrawingId, (Option<PositiveReal>, Option<ScaleFrom>)>,
    /// The scale of the page that each record is on.
    pages: BTreeMap<DrawingId, Option<PositiveReal>>,
}

impl<'a> Graph<'a> {
    fn new<'p>(
        ctx: &DecodeContext<'_>,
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
        for record in records {
            let role = role_of(record.kind.as_str());
            let owned = owned(&record.object);
            let own = neutral_drawing_id(&record.object)?;
            if matches!(role, Some(Role::Sheet | Role::Group | Role::View)) {
                let scales = (scale(ctx, owned)?, scale_from(ctx, owned)?);
                graph.scales.insert(own.clone(), scales);
            }
            let views = record.relationships.get("Views").into_iter().flatten();
            for link in views.flatten() {
                let Some((id, listed)) = targets.drawing(link) else {
                    continue;
                };
                if !role.is_some_and(|role| role.lists(*listed)) {
                    continue;
                }
                graph.listed.extend(link.object());
                if matches!(role, Some(Role::Group | Role::Clip)) {
                    graph.inside.insert(id.clone());
                    listers.entry(id.clone()).or_insert_with(|| own.clone());
                } else {
                    sheets.entry(id.clone()).or_insert_with(|| own.clone());
                }
                if role == Some(Role::Group) {
                    let anchor = one_link(record, "Anchor", targets, Role::View);
                    graph.anchors.insert(id.clone(), anchor);
                    let group = graph.groups.entry(id.clone());
                    group.or_insert_with(|| own.clone());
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

    /// The group of a projection group's item. The item has the group's
    /// scale: its own scale and scale source are not read.
    fn group_of(&self, record: &DrawingRecord, id: &DrawingId) -> Option<&DrawingId> {
        self.groups
            .get(id)
            .filter(|_| record.kind.as_str() == "TechDraw::DrawProjGroupItem")
    }

    /// The scale in force of a view or a group.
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
    /// Whether a record of this role lists a record of role `item`.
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

/// The drawing that the single link `name` of `record` names, where it has
/// role `role`.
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

/// Reads one record's stored properties and keeps which of them it stated.
struct Reader<'a, 'ctx> {
    record: &'a DrawingRecord,
    facts: Facts<'a, 'ctx>,
    /// A list or a link of the record names more than the record states.
    members_left_out: bool,
}

impl Reader<'_, '_> {
    fn sheet(
        &mut self,
        targets: &LinkTargets,
        hosts: &Hosts,
        graph: &Graph<'_>,
        placements: &HashMap<&str, Placement>,
    ) -> Result<Sheet, CodecError> {
        Ok(Sheet {
            revision: None,
            size: None,
            template: self.link("Template", targets, Role::Template),
            items: self.items(Role::Sheet, targets, hosts, &graph.inside, placements),
            scale: self.scale(None)?,
            projection: self.projection(&["First angle", "Third angle"])?,
        })
    }

    fn template(&mut self) -> Result<Template, CodecError> {
        self.facts.consumed.insert("EditableTexts");
        Ok(Template {
            size: self.size()?,
            ..Template::default()
        })
    }

    fn group(
        &mut self,
        targets: &LinkTargets,
        hosts: &Hosts,
        placements: &HashMap<&str, Placement>,
    ) -> Result<ProjectionGroup, CodecError> {
        let items = self.items(Role::Group, targets, hosts, &BTreeSet::new(), placements);
        let mut anchor = self.link("Anchor", targets, Role::View);
        if let Some(named) = &anchor {
            if !items.iter().any(|item| &item.drawing == named) {
                self.leave_out(format!("Anchor {named}, which the group does not list"));
                anchor = None;
            }
        }
        let scale_from = self.scale_from()?;
        Ok(ProjectionGroup {
            items,
            anchor,
            shows: self.shows()?,
            scale: self.scale(scale_from)?,
            scale_from,
            projection: self.projection(&["Default", "First angle", "Third angle"])?,
        })
    }

    fn clip(
        &mut self,
        targets: &LinkTargets,
        hosts: &Hosts,
        placements: &HashMap<&str, Placement>,
    ) -> Result<Clip, CodecError> {
        Ok(Clip {
            items: self.items(Role::Clip, targets, hosts, &BTreeSet::new(), placements),
            size: self.size()?,
        })
    }

    fn view(
        &mut self,
        id: &DrawingId,
        targets: &LinkTargets,
        graph: &Graph<'_>,
        losses: &mut Vec<LossNote>,
    ) -> Result<View, CodecError> {
        self.facts.consumed.extend(
            self.facts
                .owned
                .iter()
                .filter(|property| super::content::is_curve_list(property))
                .map(|property| property.name.as_str()),
        );
        let direction = vector_property(self.facts.ctx, self.facts.owned, "Direction")?
            .and_then(NonzeroVector::from_finite);
        if direction.is_some() {
            self.facts.consumed.insert("Direction");
        }
        let x_direction = self.normal("XDirection")?;
        if x_direction.is_none()
            && sole_named_property("drawing", self.facts.owned, "XDirection")?.is_some()
        {
            self.facts.consumed.insert("XDirection");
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
            if let Some(drawn) = self.facts.flag(name)? {
                edge_classes.insert(class, drawn);
            }
        }
        let iso_count = self
            .facts
            .stored("IsoCount")?
            .and_then(|property| attribute(property, "Integer"))
            .and_then(|text| text.parse().ok());
        if iso_count.is_some() {
            self.facts.consumed.insert("IsoCount");
        }
        let (scale, scale_from) = if graph.group_of(self.record, id).is_some() {
            (None, None)
        } else if self.record.kind.as_str() == "TechDraw::DrawProjGroupItem" {
            (self.scale(None)?, None)
        } else {
            let scale_from = self.scale_from()?;
            (self.scale(scale_from)?, scale_from)
        };
        let mut view = View {
            derivation: self.derivation(id, targets, graph)?,
            shows: self.shows()?,
            scale,
            scale_from,
            direction,
            x_direction,
            origin: None,
            perspective: self.perspective(graph.scale(self.record, id))?,
            hidden_line: self.facts.flag("CoarseView")?.map(|coarse| {
                if coarse {
                    HiddenLineMethod::Polygonal
                } else {
                    HiddenLineMethod::Exact
                }
            }),
            edge_classes,
            iso_count,
            caption: self.facts.text("Caption")?,
            curves: Vec::new(),
        };
        if view.has_parallel_axes() {
            view.x_direction = None;
            self.facts.consumed.remove("XDirection");
            losses.push(FreecadLossCode::DrawingViewAxisNotTransferred.note(format!(
                "{}: XDirection is parallel to Direction",
                self.record.object
            )));
        }
        Ok(view)
    }

    fn derivation(
        &mut self,
        id: &DrawingId,
        targets: &LinkTargets,
        graph: &Graph<'_>,
    ) -> Result<Option<ViewDerivation>, CodecError> {
        Ok(match self.record.kind.as_str() {
            "TechDraw::DrawProjGroupItem" => match graph.anchors.get(id) {
                Some(Some(anchor)) if anchor == id => None,
                Some(anchor) => Some(ViewDerivation::Projected { of: anchor.clone() }),
                None => Some(ViewDerivation::Projected { of: None }),
            },
            "TechDraw::DrawViewSection" | "TechDraw::DrawViewSectionPython" => {
                Some(ViewDerivation::Section {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.facts.text("SectionSymbol")?,
                    origin: self.facts.vector("SectionOrigin")?.and_then(point),
                    normal: self.normal("SectionNormal")?,
                })
            }
            // A complex section cuts along a profile, not a plane.
            "TechDraw::DrawComplexSection" | "TechDraw::DrawComplexSectionPython" => {
                Some(ViewDerivation::Section {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.facts.text("SectionSymbol")?,
                    origin: None,
                    normal: None,
                })
            }
            "TechDraw::DrawViewDetail" | "TechDraw::DrawViewDetailPython" => {
                let center = match self.facts.vector("AnchorPoint")?.map(FiniteVector::get) {
                    Some([x, y, 0.0]) => FiniteVector::new([x, y]),
                    Some(_) => {
                        self.facts.consumed.remove("AnchorPoint");
                        None
                    }
                    None => None,
                };
                Some(ViewDerivation::Detail {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.facts.text("Reference")?,
                    center,
                    radius: self.facts.length("Radius")?,
                })
            }
            _ => None,
        })
    }

    /// The listed records, each placed. A repeated link lists its record
    /// once. An annotation states its own place and is no item.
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
                        drawing: id.clone(),
                        position: placed.and_then(|placed| placed.position),
                        rotation: placed.and_then(|placed| placed.rotation),
                    });
                }
                _ if link.object().is_some_and(|object| hosts.places(object)) => {}
                _ => left_out.push(link_text(link)),
            }
        }
        if links.is_some() {
            self.facts.consumed.insert("Views");
        }
        if !left_out.is_empty() {
            self.leave_out(format!("the listed {}", left_out.join(", ")));
        }
        items
    }

    /// The record a single link names, where it has role `role`. A link to
    /// anything else is left out.
    fn link(&mut self, name: &'static str, targets: &LinkTargets, role: Role) -> Option<DrawingId> {
        let links = self.record.relationships.get(name)?;
        self.facts.consumed.insert(name);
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

    fn shows(&mut self) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        let mut shows = Vec::new();
        for name in ["Source", "XSource", "Sources"] {
            for link in source_links(self.facts.owned, name)?.iter().flatten() {
                match link_targets(link) {
                    Some(targets) => shows.extend(targets.into_iter().map(InstanceTarget::new)),
                    None => self.leave_out(format!("{name} {}", link_text(link))),
                }
            }
            if self.facts.stored(name)?.is_some() {
                self.facts.consumed.insert(name);
            }
        }
        Ok(shows)
    }

    /// The stored scale. A record that takes the page's scale states none.
    fn scale(&mut self, from: Option<ScaleFrom>) -> Result<Option<PositiveReal>, CodecError> {
        if from == Some(ScaleFrom::Sheet) {
            return Ok(None);
        }
        let scale = scale(self.facts.ctx, self.facts.owned)?;
        if scale.is_some() {
            self.facts.consumed.insert("Scale");
        }
        Ok(scale)
    }

    fn scale_from(&mut self) -> Result<Option<ScaleFrom>, CodecError> {
        let from = scale_from(self.facts.ctx, self.facts.owned)?;
        if from.is_some() {
            self.facts.consumed.insert("ScaleType");
        }
        Ok(from)
    }

    /// The projection angle. `Default` is the page's, which a group states
    /// by stating none.
    fn projection(&mut self, built_in: &[&str]) -> Result<Option<ProjectionAngle>, CodecError> {
        let selected = enumeration_property(self.facts.ctx, self.facts.owned, "ProjectionType")?;
        let angle = match enumeration_entry(selected.as_ref(), built_in) {
            Some("First angle") => Some(ProjectionAngle::First),
            Some("Third angle") => Some(ProjectionAngle::Third),
            Some("Default") => None,
            _ => return Ok(None),
        };
        self.facts.consumed.insert("ProjectionType");
        Ok(angle)
    }

    /// `Focus` is the distance from the view plane to the eye of the scaled
    /// shape. It means something where `Perspective` is on.
    fn perspective(
        &mut self,
        scale: Option<PositiveReal>,
    ) -> Result<Option<PositiveLength>, CodecError> {
        let perspective = bool_property(self.facts.ctx, self.facts.owned, "Perspective")?;
        let focus = optional_scalar_property(
            self.facts.ctx,
            self.facts.owned,
            "Focus",
            &[
                "App::PropertyDistance",
                "App::PropertyLength",
                "App::PropertyFloat",
            ],
        )?;
        let distance = focus
            .zip(scale)
            .and_then(|(focus, scale)| PositiveLength::new(focus / scale.get()));
        match (perspective, distance) {
            (Some(true), Some(distance)) => {
                self.facts.consumed.extend(["Perspective", "Focus"]);
                Ok(Some(distance))
            }
            (Some(false), _) => {
                self.facts.consumed.insert("Perspective");
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn size(&mut self) -> Result<Option<SheetSize>, CodecError> {
        let size = self
            .facts
            .peek_length("Width")?
            .zip(self.facts.peek_length("Height")?)
            .map(|(width, height)| SheetSize { width, height });
        if size.is_some() {
            self.facts.consumed.extend(["Width", "Height"]);
        }
        Ok(size)
    }

    fn normal(&mut self, name: &'static str) -> Result<Option<NonzeroVector<3>>, CodecError> {
        let vector = self.facts.vector(name)?;
        let nonzero = vector.and_then(NonzeroVector::from_finite);
        if nonzero.is_none() {
            self.facts.consumed.remove(name);
        }
        Ok(nonzero)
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
