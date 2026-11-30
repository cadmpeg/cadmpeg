// SPDX-License-Identifier: Apache-2.0
//! Neutral drawing structure from the stored `TechDraw` objects.
//!
//! A record states each stored property once: in the member whose meaning it
//! has, or under its own name in `native_options` or `source_settings`. A
//! property that no value there can state is named in the record's one
//! `drawing.fact-unstated` loss. An annotation object is a semantic
//! annotation and no drawing.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{CodecName, NativeNameValue};
use cadmpeg_ir::design::options::{BlankText, NativeOption};
use cadmpeg_ir::document::Model;
use cadmpeg_ir::drawings::{
    Clip, Drawing, DrawingDefinition, DrawingId, EdgeClass, HiddenLineMethod, Placed,
    ProjectionAngle, ProjectionGroup, ScaleFrom, Sheet, SheetSize, Template, View, ViewDerivation,
};
use cadmpeg_ir::features::geometry::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};
use cadmpeg_ir::CadIr;

use super::{
    neutral_drawing_id, role_of, scalar_property, source_links, vector_property, vector_value,
    LinkTargets, Role,
};
use crate::annotation::{
    bool_property, enumeration_entry, enumeration_property, optional_scalar_property,
};
use crate::design::is_design_object;
use crate::loss::FreecadLossCode;
use crate::native::{
    id_key, sole_named_property, DrawingRecord, LinkTarget, ObjectRecord, PropertyRecord,
};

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
    targets: &LinkTargets,
) -> Result<Vec<LossNote>, CodecError> {
    let mut by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        by_owner.entry(&property.owner).or_default().push(property);
    }
    let owned = |object: &str| by_owner.get(object).map_or(&[][..], Vec::as_slice);
    let mut placements = HashMap::new();
    for record in records {
        placements.insert(
            record.object.as_str(),
            placement(ctx, record, owned(&record.object))?,
        );
    }
    let graph = Graph::new(records, targets);
    let mut losses = Vec::new();
    for record in records {
        let Some(role) = role_of(record.kind.as_str()) else {
            losses.extend(annotation_losses(record, owned(&record.object))?);
            continue;
        };
        let mut reader = Reader {
            ctx,
            record,
            owned: owned(&record.object),
            consumed: BTreeSet::new(),
            unstated: Vec::new(),
            members_left_out: false,
        };
        let id = neutral_drawing_id(&record.object)?;
        let definition = match role {
            Role::Sheet => DrawingDefinition::Sheet(reader.sheet(targets, &graph, &placements)?),
            Role::Template => DrawingDefinition::Template(reader.template()?),
            Role::Group => DrawingDefinition::ProjectionGroup(reader.group(targets, &placements)?),
            Role::Clip => DrawingDefinition::Clip(reader.clip(targets, &placements)?),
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
            reader.consumed.extend(["X", "Y"]);
            if role != Role::Group {
                reader.consumed.insert("Rotation");
            }
        }
        let mut drawing = Drawing::new(id, definition);
        drawing.name = reader.text("Label")?.map(NonBlankString::into_string);
        drawing.visible = reader.flag("Visibility")?;
        drawing.assets = reader.assets()?;
        drawing.native_ref =
            Some(Identity::try_from(record.object.as_str()).map_err(CodecError::malformed)?);
        reader.rest(&mut drawing);
        if reader.members_left_out {
            drawing.unstated = Some(Unstated::Members);
        }
        if !reader.unstated.is_empty() {
            losses.push(FreecadLossCode::DrawingFactUnstated.note(format!(
                "drawing {} does not state {}",
                drawing.id,
                reader.unstated.join(", ")
            )));
        }
        model.drawings.push(drawing);
    }
    Ok(losses)
}

/// States the model object of each `shows` entry that names one object whole.
/// A view draws an object where it stands, so that is the object's one
/// occurrence, else its one product definition, else its one feature.
pub(crate) fn resolve_shows(ir: &mut CadIr) {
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
    let mut objects = HashMap::new();
    claim(
        &mut objects,
        ir.model.occurrences.iter().map(|occurrence| {
            let target = PmiTarget::Occurrence {
                occurrence: occurrence.id.clone(),
            };
            (occurrence.native_ref.as_deref(), target)
        }),
    );
    claim(
        &mut objects,
        ir.model.product_definitions.iter().map(|product| {
            let target = PmiTarget::Product {
                product: product.id.clone(),
            };
            (product.native_ref.as_deref(), target)
        }),
    );
    claim(
        &mut objects,
        ir.design.features.iter().map(|feature| {
            let target = PmiTarget::Feature {
                feature: feature.id.clone(),
            };
            (feature.native_ref.as_deref(), target)
        }),
    );
    for drawing in &mut ir.model.drawings {
        for target in drawing.shows_mut().into_iter().flatten() {
            let PmiTarget::Unresolved { native } = &target.entity else {
                continue;
            };
            let NativeNameValue::Text(name) = &native.value else {
                continue;
            };
            if let Some(Some(resolved)) = objects.get(name.as_str()) {
                target.entity = resolved.clone();
            }
        }
    }
}

/// Whether a view names, as a name that stays unresolved, an object that the
/// design projection reads as a feature. A depth without the design class does
/// not hold it.
pub(crate) fn shows_feature(ir: &CadIr, objects: &[ObjectRecord]) -> bool {
    let names = objects
        .iter()
        .filter(|object| is_design_object(&object.type_name))
        .map(|object| id_key(object.id()))
        .collect::<BTreeSet<_>>();
    ir.model
        .drawings
        .iter()
        .flat_map(Drawing::shows)
        .any(|target| match &target.entity {
            PmiTarget::Unresolved { native } => {
                matches!(&native.value, NativeNameValue::Text(name) if names.contains(name.as_str()))
            }
            _ => false,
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
            )))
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

/// What the records list of each other.
struct Graph<'a> {
    /// The objects a page, a group, or a clip lists.
    listed: BTreeSet<&'a str>,
    /// The records a group or a clip lists, which a page that lists them too
    /// does not place.
    inside: BTreeSet<DrawingId>,
    /// The anchor of the group that lists each record.
    anchors: BTreeMap<DrawingId, Option<DrawingId>>,
}

impl<'a> Graph<'a> {
    fn new(records: &'a [DrawingRecord], targets: &LinkTargets) -> Self {
        let mut graph = Self {
            listed: BTreeSet::new(),
            inside: BTreeSet::new(),
            anchors: BTreeMap::new(),
        };
        for record in records {
            let role = role_of(record.kind.as_str());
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
                }
                if role == Some(Role::Group) {
                    let anchor = one_link(record, "Anchor", targets, Role::View);
                    graph.anchors.insert(id.clone(), anchor);
                }
            }
        }
        graph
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
    ctx: &'a DecodeContext<'ctx>,
    record: &'a DrawingRecord,
    owned: &'a [&'a PropertyRecord],
    /// The properties a typed member states, and those that state nothing.
    consumed: BTreeSet<&'a str>,
    /// What the record cannot state.
    unstated: Vec<String>,
    /// A list or a link of the record names more than the record states.
    members_left_out: bool,
}

impl<'a> Reader<'a, '_> {
    fn sheet(
        &mut self,
        targets: &LinkTargets,
        graph: &Graph<'_>,
        placements: &HashMap<&str, Placement>,
    ) -> Result<Sheet, CodecError> {
        Ok(Sheet {
            revision: None,
            size: None,
            template: self.link("Template", targets, Role::Template),
            items: self.items(Role::Sheet, targets, &graph.inside, placements),
            scale: self.scale()?,
            projection: self.projection(&["First angle", "Third angle"])?,
        })
    }

    fn template(&mut self) -> Result<Template, CodecError> {
        self.consumed.insert("EditableTexts");
        Ok(Template {
            size: self.size()?,
            ..Template::default()
        })
    }

    fn group(
        &mut self,
        targets: &LinkTargets,
        placements: &HashMap<&str, Placement>,
    ) -> Result<ProjectionGroup, CodecError> {
        let items = self.items(Role::Group, targets, &BTreeSet::new(), placements);
        let mut anchor = self.link("Anchor", targets, Role::View);
        if let Some(named) = &anchor {
            if !items.iter().any(|item| &item.drawing == named) {
                self.leave_out(format!("Anchor {named}, which the group does not list"));
                anchor = None;
            }
        }
        Ok(ProjectionGroup {
            items,
            anchor,
            shows: self.shows()?,
            scale: self.scale()?,
            scale_from: self.scale_from()?,
            projection: self.projection(&["Default", "First angle", "Third angle"])?,
        })
    }

    fn clip(
        &mut self,
        targets: &LinkTargets,
        placements: &HashMap<&str, Placement>,
    ) -> Result<Clip, CodecError> {
        Ok(Clip {
            items: self.items(Role::Clip, targets, &BTreeSet::new(), placements),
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
        self.consumed.extend(
            self.owned
                .iter()
                .filter(|property| super::content::is_curve_list(property))
                .map(|property| property.name.as_str()),
        );
        let direction = vector_property(self.ctx, self.owned, "Direction")?
            .and_then(NonzeroVector::from_finite);
        if direction.is_some() {
            self.consumed.insert("Direction");
        }
        let x_direction = self.normal("XDirection")?;
        if x_direction.is_none()
            && sole_named_property("drawing", self.owned, "XDirection")?.is_some()
        {
            self.consumed.insert("XDirection");
            losses.push(FreecadLossCode::DrawingViewAxisNotTransferred.note(format!(
                "{}: XDirection has no admitted finite nonzero model axis",
                self.record.object
            )));
        }
        // A group's item takes the group's scale: its own scale source is
        // not read.
        let in_group = self.record.kind.as_str() == "TechDraw::DrawProjGroupItem";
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
            if let Some(drawn) = self.flag(name)? {
                edge_classes.insert(class, drawn);
            }
        }
        let iso_count = self
            .stored("IsoCount")?
            .and_then(|property| attribute(property, "Integer"))
            .and_then(|text| text.parse().ok());
        if iso_count.is_some() {
            self.consumed.insert("IsoCount");
        }
        let scale = self.scale()?;
        Ok(View {
            derivation: self.derivation(id, targets, graph)?,
            shows: self.shows()?,
            scale,
            scale_from: if in_group { None } else { self.scale_from()? },
            direction,
            x_direction,
            origin: None,
            perspective: self.perspective(scale)?,
            hidden_line: self.flag("CoarseView")?.map(|coarse| {
                if coarse {
                    HiddenLineMethod::Polygonal
                } else {
                    HiddenLineMethod::Exact
                }
            }),
            edge_classes,
            iso_count,
            caption: self.text("Caption")?,
            curves: Vec::new(),
        })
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
                    mark: self.text("SectionSymbol")?,
                    origin: self.vector("SectionOrigin")?.and_then(point),
                    normal: self.normal("SectionNormal")?,
                })
            }
            // A complex section cuts along a profile, not a plane.
            "TechDraw::DrawComplexSection" | "TechDraw::DrawComplexSectionPython" => {
                Some(ViewDerivation::Section {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.text("SectionSymbol")?,
                    origin: None,
                    normal: None,
                })
            }
            "TechDraw::DrawViewDetail" | "TechDraw::DrawViewDetailPython" => {
                let center = match self.vector("AnchorPoint")?.map(FiniteVector::get) {
                    Some([x, y, 0.0]) => FiniteVector::new([x, y]),
                    Some(_) => {
                        self.consumed.remove("AnchorPoint");
                        None
                    }
                    None => None,
                };
                Some(ViewDerivation::Detail {
                    of: self.link("BaseView", targets, Role::View),
                    mark: self.text("Reference")?,
                    center,
                    radius: self.length("Radius")?,
                })
            }
            _ => None,
        })
    }

    /// The listed records, each placed. A repeated link lists its record
    /// once.
    fn items(
        &mut self,
        role: Role,
        targets: &LinkTargets,
        inside: &BTreeSet<DrawingId>,
        placements: &HashMap<&str, Placement>,
    ) -> Vec<Placed> {
        let mut items = Vec::<Placed>::new();
        let mut left_out = Vec::new();
        let links = self.record.relationships.get("Views");
        for link in links.into_iter().flatten().flatten() {
            match targets.drawing(link) {
                Some((id, listed)) if role.lists(*listed) => {
                    if inside.contains(id) || items.iter().any(|item| &item.drawing == id) {
                        continue;
                    }
                    let placed = link.object().and_then(|object| placements.get(object));
                    items.push(Placed {
                        drawing: id.clone(),
                        position: placed.and_then(|placed| placed.position),
                        rotation: placed.and_then(|placed| placed.rotation),
                    });
                }
                _ => left_out.push(link_text(link)),
            }
        }
        if links.is_some() {
            self.consumed.insert("Views");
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
        self.consumed.insert(name);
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
        self.unstated.push(what);
    }

    fn shows(&mut self) -> Result<Vec<InstanceTarget<PmiTarget>>, CodecError> {
        let mut shows = Vec::new();
        for name in ["Source", "XSource", "Sources"] {
            for link in source_links(self.owned, name)?.iter().flatten() {
                let target = match (link.document_name(), link.object()) {
                    (Some(document), Some(object)) if link.subelements().is_empty() => {
                        NonBlankString::new(document.to_owned())
                            .zip(NonBlankString::new(object.to_owned()))
                            .map(|(document, object)| {
                                vec![PmiTarget::External { document, object }]
                            })
                    }
                    (None, Some(_)) => Some(
                        link_names(link)
                            .into_iter()
                            .filter_map(NonBlankString::new)
                            .map(|name| PmiTarget::unresolved(cadmpeg_ir::codec_id!("fcstd"), name))
                            .collect(),
                    ),
                    _ => None,
                };
                match target {
                    Some(targets) => shows.extend(targets.into_iter().map(InstanceTarget::new)),
                    None => self.leave_out(format!("{name} {}", link_text(link))),
                }
            }
            if self.stored(name)?.is_some() {
                self.consumed.insert(name);
            }
        }
        Ok(shows)
    }

    fn assets(&mut self) -> Result<Vec<Identity>, CodecError> {
        self.consumed.extend(
            self.owned
                .iter()
                .filter(|property| {
                    property.type_name == "App::PropertyFileIncluded"
                        || !property.side_entries().is_empty()
                })
                .map(|property| property.name.as_str()),
        );
        self.record
            .side_entries
            .iter()
            .map(|name| {
                Identity::try_from(crate::native::native_id("entry", name))
                    .map_err(CodecError::malformed)
            })
            .collect()
    }

    fn scale(&mut self) -> Result<Option<PositiveReal>, CodecError> {
        let scale = scale(self.ctx, self.owned)?;
        if scale.is_some() {
            self.consumed.insert("Scale");
        }
        Ok(scale)
    }

    fn scale_from(&mut self) -> Result<Option<ScaleFrom>, CodecError> {
        let selected = enumeration_property(self.ctx, self.owned, "ScaleType")?;
        let from = match enumeration_entry(selected.as_ref(), &["Page", "Automatic", "Custom"]) {
            Some("Page") => ScaleFrom::Sheet,
            Some("Automatic") => ScaleFrom::Fit,
            Some("Custom") => ScaleFrom::Own,
            _ => return Ok(None),
        };
        self.consumed.insert("ScaleType");
        Ok(Some(from))
    }

    /// The projection angle. `Default` is the page's, which a group states
    /// by stating none.
    fn projection(&mut self, built_in: &[&str]) -> Result<Option<ProjectionAngle>, CodecError> {
        let selected = enumeration_property(self.ctx, self.owned, "ProjectionType")?;
        let angle = match enumeration_entry(selected.as_ref(), built_in) {
            Some("First angle") => Some(ProjectionAngle::First),
            Some("Third angle") => Some(ProjectionAngle::Third),
            Some("Default") => None,
            _ => return Ok(None),
        };
        self.consumed.insert("ProjectionType");
        Ok(angle)
    }

    /// `Focus` is the distance from the view plane to the eye of the scaled
    /// shape. It means something where `Perspective` is on.
    fn perspective(
        &mut self,
        scale: Option<PositiveReal>,
    ) -> Result<Option<PositiveLength>, CodecError> {
        let perspective = bool_property(self.ctx, self.owned, "Perspective")?;
        let focus = optional_scalar_property(
            self.ctx,
            self.owned,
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
                self.consumed.extend(["Perspective", "Focus"]);
                Ok(Some(distance))
            }
            (Some(false), _) => {
                self.consumed.insert("Perspective");
                Ok(None)
            }
            _ => Ok(None),
        }
    }

    fn size(&mut self) -> Result<Option<SheetSize>, CodecError> {
        let size = self
            .peek_length("Width")?
            .zip(self.peek_length("Height")?)
            .map(|(width, height)| SheetSize { width, height });
        if size.is_some() {
            self.consumed.extend(["Width", "Height"]);
        }
        Ok(size)
    }

    fn stored(&self, name: &str) -> Result<Option<&'a PropertyRecord>, CodecError> {
        sole_named_property("drawing", self.owned, name)
    }

    fn peek_length(&self, name: &str) -> Result<Option<PositiveLength>, CodecError> {
        Ok(self
            .stored(name)?
            .and_then(|property| attribute(property, "Float"))
            .and_then(|text| text.parse().ok())
            .and_then(PositiveLength::new))
    }

    fn length(&mut self, name: &'static str) -> Result<Option<PositiveLength>, CodecError> {
        let length = self.peek_length(name)?;
        if length.is_some() {
            self.consumed.insert(name);
        }
        Ok(length)
    }

    fn flag(&mut self, name: &'static str) -> Result<Option<bool>, CodecError> {
        let flag = bool_property(self.ctx, self.owned, name)?;
        if flag.is_some() {
            self.consumed.insert(name);
        }
        Ok(flag)
    }

    /// A string property, where it states a text. An empty one states none.
    fn text(&mut self, name: &'static str) -> Result<Option<NonBlankString>, CodecError> {
        let Some(text) = self
            .stored(name)?
            .and_then(|property| attribute(property, "String"))
        else {
            return Ok(None);
        };
        let stated = NonBlankString::new(text.to_owned());
        if stated.is_some() || text.is_empty() {
            self.consumed.insert(name);
        }
        Ok(stated)
    }

    fn vector(&mut self, name: &'static str) -> Result<Option<FiniteVector<3>>, CodecError> {
        let vector = self
            .stored(name)?
            .filter(|property| property.type_name == "App::PropertyVector")
            .and_then(|property| property.values().first())
            .and_then(vector_value);
        if vector.is_some() {
            self.consumed.insert(name);
        }
        Ok(vector)
    }

    fn normal(&mut self, name: &'static str) -> Result<Option<NonzeroVector<3>>, CodecError> {
        let vector = self.vector(name)?;
        let nonzero = vector.and_then(NonzeroVector::from_finite);
        if nonzero.is_none() {
            self.consumed.remove(name);
        }
        Ok(nonzero)
    }

    /// States every property no member states under its own name, or names
    /// it as unstated.
    fn rest(&mut self, drawing: &mut Drawing) {
        for property in self.owned {
            let name = property.name.as_str();
            if self.consumed.contains(name) || property.is_transient() || states_nothing(property) {
                continue;
            }
            let key = CodecName::new(&cadmpeg_ir::codec_id!("fcstd"), name);
            match key.zip(option(property)) {
                Some((key, value)) => {
                    let map = if SETTINGS.contains(&name) {
                        &mut drawing.source_settings
                    } else {
                        &mut drawing.native_options
                    };
                    map.insert(key, value);
                }
                None => self.unstated.push(name.to_owned()),
            }
        }
    }
}

/// An expression table with no expression.
fn states_nothing(property: &PropertyRecord) -> bool {
    property.type_name == "App::PropertyExpressionEngine"
        && property
            .values()
            .iter()
            .all(|value| value.tag != "Expression")
}

fn point(vector: FiniteVector<3>) -> Option<FinitePoint3> {
    let [x, y, z] = vector.get();
    FinitePoint3::new(cadmpeg_ir::math::Point3 { x, y, z })
}

/// The `value` attribute of a property's one value element `tag`.
fn attribute<'a>(property: &'a PropertyRecord, tag: &str) -> Option<&'a str> {
    property
        .values()
        .first()
        .filter(|value| value.tag == tag)?
        .attributes
        .get("value")
        .map(String::as_str)
}

/// The object a link names, then each sub-element it selects after it and a
/// `.`.
fn link_names(link: &LinkTarget) -> Vec<String> {
    let object = id_key(link.object().unwrap_or_default());
    if link.subelements().is_empty() {
        return vec![object.to_owned()];
    }
    link.subelements()
        .iter()
        .map(|subelement| format!("{object}.{subelement}"))
        .collect()
}

fn link_text(link: &LinkTarget) -> String {
    let names = link_names(link).join(", ");
    match link.document_name() {
        Some(document) => format!("{document}#{names}"),
        None => names,
    }
}

fn text_option(text: &str) -> Option<NativeOption> {
    match NonBlankString::new(text.to_owned()) {
        Some(text) => Some(NativeOption::Text(Dimension::Literal(text))),
        None => BlankText::new(text.to_owned()).map(NativeOption::Blank),
    }
}

/// The value of a property whose meaning no member has. A length is in
/// millimetres and an angle, which the source stores in degrees, in radians.
/// A link is a list of object names. `Symbol` is a picture, not a text.
fn option(property: &PropertyRecord) -> Option<NativeOption> {
    let kind = property.type_name.as_str();
    if kind.starts_with("App::PropertyLink") || kind.starts_with("App::PropertyXLink") {
        let mut names = Vec::new();
        for link in property.links().iter().flatten() {
            if link.document_name().is_some() {
                return None;
            }
            for name in link_names(link) {
                names.push(text_option(&name)?);
            }
        }
        return Some(NativeOption::List(names));
    }
    let integer = |text: &str| {
        Some(NativeOption::Integer(Dimension::Literal(
            text.parse().ok()?,
        )))
    };
    let real = |text: &str| {
        Some(NativeOption::Real(Dimension::Literal(FiniteReal::new(
            text.parse().ok()?,
        )?)))
    };
    let items = |tag: &str, of: &dyn Fn(&str) -> Option<NativeOption>| {
        let (root, values) = property.values().split_first()?;
        let count: usize = root.attributes.get("count")?.parse().ok()?;
        let items = values
            .iter()
            .filter(|value| value.tag == tag)
            .map(|value| of(value.attributes.get("value")?))
            .collect::<Option<Vec<_>>>()?;
        (items.len() == count).then_some(NativeOption::List(items))
    };
    match kind {
        "App::PropertyBool" => Some(NativeOption::Bool(Dimension::Literal(
            crate::native::parse_bool(attribute(property, "Bool")?)?,
        ))),
        "App::PropertyEnumeration"
        | "App::PropertyInteger"
        | "App::PropertyIntegerConstraint"
        | "App::PropertyPercent" => integer(attribute(property, "Integer")?),
        "App::PropertyLength" | "App::PropertyDistance" => Some(NativeOption::Length(
            Dimension::Literal(Length::new(attribute(property, "Float")?.parse().ok()?)?),
        )),
        "App::PropertyAngle" => Some(NativeOption::Angle(Dimension::Literal(Angle::new(
            attribute(property, "Float")?
                .parse::<f64>()
                .ok()?
                .to_radians(),
        )?))),
        "App::PropertyFloat" | "App::PropertyFloatConstraint" | "App::PropertyPrecision" => {
            real(attribute(property, "Float")?)
        }
        "App::PropertyString" | "App::PropertyFont" | "App::PropertyUUID"
            if property.name != "Symbol" =>
        {
            let tag = property.values().first()?.tag.as_str();
            text_option(attribute(property, tag)?)
        }
        "App::PropertyFile" | "App::PropertyPath" => {
            let tag = property.values().first()?.tag.as_str();
            text_option(attribute(property, tag)?)
        }
        "App::PropertyVector" | "App::PropertyDirection" => {
            let vector = vector_value(property.values().first()?)?;
            let [x, y, z] = vector.get();
            FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z }).map(NativeOption::Vector)
        }
        "App::PropertyPosition" => {
            point(vector_value(property.values().first()?)?).map(NativeOption::Point)
        }
        "App::PropertyColor" => {
            let value = property.values().first()?;
            integer(value.attributes.get("value")?)
        }
        "App::PropertyStringList" => items("String", &text_option),
        "App::PropertyIntegerList" => items("I", &integer),
        _ => None,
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

/// What an annotation object loses. Its stored properties and links are on
/// its semantic annotation; an image has none, so the loss names the object.
fn annotation_losses(
    record: &DrawingRecord,
    owned: &[&PropertyRecord],
) -> Result<Vec<LossNote>, CodecError> {
    let mut losses = match record.kind.as_str() {
        "TechDraw::DrawViewImage" | "TechDraw::DrawViewImagePython" => {
            vec![FreecadLossCode::DrawingFactUnstated.note(format!(
                "{} {} is a picture on a page, which no record states",
                record.kind.as_str(),
                record.object
            ))]
        }
        "TechDraw::DrawViewAnnotation"
        | "TechDraw::DrawViewAnnotationPython"
        | "TechDraw::DrawRichAnno"
        | "TechDraw::DrawRichAnnoPython"
        | "TechDraw::DrawViewDimension"
        | "TechDraw::DrawViewDimExtent"
        | "TechDraw::LandmarkDimension"
        | "TechDraw::DrawViewBalloon" => {
            vec![FreecadLossCode::DrawingStyleNotTransferred.note(format!(
                "{}: untyped font properties, alignment, colour, line spacing, rich text, captions and dimension presentation remain native",
                record.object
            ))]
        }
        _ => Vec::new(),
    };
    if sole_named_property("drawing", owned, "Caption")?
        .and_then(|property| attribute(property, "String"))
        .is_some_and(|text| !text.is_empty())
    {
        losses.push(FreecadLossCode::CaptionNotTransferred.note(format!(
            "{}: caption has no normalized page position or physical style; text remains native",
            record.object
        )));
    }
    Ok(losses)
}
