// SPDX-License-Identifier: Apache-2.0
//! Neutral PMI from the stored annotation objects.
//!
//! A dimension object is two annotations: the dimension, with what it
//! measures, and the presentation that depicts it. Every other object is one
//! presentation.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::num::NonZeroU32;
use std::ops::ControlFlow;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::graph::follow;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{Deviations, Tolerance};
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, ScaleFrom};
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::display::LineDirections;
use cadmpeg_ir::pmi::{
    AngleSelection, DimensionDisplay, MeasuredAlong, MeasuredIn, Placement, PmiAnnotation,
    PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation,
    PresentationForm, TextAnchor, TextStyle, ViewElementRef,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveReal};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::FiniteVector;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::{AnnotationBuilder, Annotations, CadIr};

use super::hosts::{Frame, Host, Hosts, On};
use super::{
    bool_property, dimension_type, number_format, optional_scalar_property,
    optional_vector_property, texts, DimensionType,
};
use crate::drawing::{LinkTargets, Role};
use crate::drawing_content::Measurement;
use crate::facts::{codec_name, link_targets, link_text, Facts};
use crate::loss::FreecadLossCode;
use crate::native::{
    model_id, parse_bool, AnnotationRuntimeType, PropertyRecord, SemanticAnnotationRecord,
};

/// The stored properties that state how the application edits and draws an
/// annotation.
const SETTINGS: &[&str] = &[
    "AnnoText",
    "AreaLeaderPoint",
    "BoxCorners",
    "BubbleShape",
    "EndSymbol",
    "EndType",
    "EndTypeScale",
    "ExtensionAngle",
    "FormatSpecOverTolerance",
    "FormatSpecUnderTolerance",
    "Height",
    "KinkLength",
    "LineAngle",
    "LineSpace",
    "LockPosition",
    "MaxWidth",
    "Scale",
    "ScaleType",
    "ShapeScale",
    "ShowFrame",
    "StartSymbol",
    "TextColor",
    "TextStyle",
    "TextWrapLen",
    "UseAreaLeaderPoint",
    "Width",
];

/// The options of a dimension object that its presentation holds.
const DISPLAY_OPTIONS: &[&str] = &[
    "AngleOverride",
    "Arbitrary",
    "Caption",
    "FormatSpec",
    "Rotation",
    "ShowUnits",
    "X",
    "Y",
];

/// The types of a stored deviation that `FreeCAD` restores.
const TOLERANCE_TYPES: &[&str] = &[
    "App::PropertyQuantityConstraint",
    "App::PropertyQuantity",
    "App::PropertyFloat",
];

pub(crate) struct Sources<'a> {
    pub(crate) records: &'a [SemanticAnnotationRecord],
    pub(crate) properties: &'a [PropertyRecord],
    pub(crate) entries: &'a BTreeMap<String, View<'a>>,
    pub(crate) targets: &'a LinkTargets,
    pub(crate) hosts: &'a Hosts,
    pub(crate) measurements: &'a BTreeMap<String, Measurement>,
    pub(crate) gui: &'a crate::gui::Graph,
    pub(crate) program_version: Option<&'a str>,
}

/// The records the annotation objects state.
#[derive(Default)]
struct Stated {
    annotations: Vec<PmiAnnotation>,
    assets: BTreeMap<AssetId, Asset>,
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    sources: &Sources<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in sources.properties {
        by_owner.entry(&property.owner).or_default().push(property);
    }
    let frames = Frames::new(&ir.model.drawings);
    let pixel_leaders = pixel_leaders(sources.gui);
    let program = sources
        .program_version
        .and_then(crate::design::freecad_program_version);
    let since_1_0 = program.is_some_and(|program| program >= (1, 0));
    let em_heights = program.is_some_and(|program| program < (0, 21));
    let mut turned = HashSet::new();
    for record in sources.records {
        if let Some(owned) = by_owner.get(record.object.as_str()) {
            if turns_whole(record.kind)
                && Facts::new(ctx, owned)
                    .real("Rotation")?
                    .is_some_and(|rotation| rotation.get() != 0.0)
            {
                turned.insert(record.object.as_str());
            }
        }
    }
    let mut stated = Stated::default();
    let assets = std::mem::take(&mut ir.model.assets);
    stated.assets = assets
        .into_iter()
        .map(|asset| (asset.id.clone(), asset))
        .collect();
    for record in sources.records {
        let owned = by_owner
            .get(record.object.as_str())
            .map_or(&[][..], Vec::as_slice);
        let reader = Reader {
            facts: Facts::new(ctx, owned),
            record,
            sources,
            frames: &frames,
            pixel_leaders: &pixel_leaders,
            since_1_0,
            em_heights,
            turned: &turned,
            host: sources.hosts.of(&record.object),
            members_left_out: false,
            options: BTreeMap::new(),
        };
        reader.annotation(&mut stated, losses)?;
    }
    let mut builder = AnnotationBuilder::resume(std::mem::take(annotations));
    for annotation in &stated.annotations {
        if let PmiDefinition::Dimension(dimension) = &annotation.definition {
            if dimension.nominal.is_some() {
                builder.derived_field(
                    &annotation.id,
                    cadmpeg_ir::field_name!("definition.nominal"),
                );
            }
        }
    }
    *annotations = builder.build();
    ir.model.pmi.extend(stated.annotations);
    ir.model.assets.extend(stated.assets.into_values());
    Ok(())
}

/// The leader objects whose view provider reads the way points as the pixels
/// that `FreeCAD` before 1.0 stored.
fn pixel_leaders(gui: &crate::gui::Graph) -> HashSet<&str> {
    let pixels = gui
        .properties
        .iter()
        .filter(|property| {
            property.name == "UseOldCoords"
                && property
                    .values
                    .first()
                    .and_then(|value| parse_bool(value.attributes.get("value")?))
                    == Some(true)
        })
        .map(|property| property.owner.as_str())
        .collect::<HashSet<_>>();
    gui.providers
        .iter()
        .filter(|provider| pixels.contains(provider.id.as_str()))
        .filter_map(|provider| provider.object.as_ref().map(NonBlankString::as_str))
        .collect()
}

/// The scale and the rotation of the drawing records that hold annotations.
struct Frames<'a> {
    drawings: HashMap<&'a DrawingId, &'a Drawing>,
    listed: HashMap<&'a DrawingId, (&'a DrawingId, Option<Angle>)>,
    sheet_scales: HashMap<&'a DrawingId, Option<PositiveReal>>,
}

impl<'a> Frames<'a> {
    fn new(drawings: &'a [Drawing]) -> Self {
        let mut listed = HashMap::new();
        for drawing in drawings {
            let items = match &drawing.definition {
                DrawingDefinition::Sheet(sheet) => &sheet.items,
                DrawingDefinition::ProjectionGroup(group) => &group.items,
                DrawingDefinition::Clip(clip) => &clip.items,
                _ => continue,
            };
            for item in items {
                listed
                    .entry(&item.drawing)
                    .or_insert((&drawing.id, item.rotation));
            }
        }
        let by_id = drawings
            .iter()
            .map(|drawing| (&drawing.id, drawing))
            .collect::<HashMap<_, _>>();
        let mut sheet_scales = HashMap::new();
        for drawing in drawings {
            follow(&drawing.id, &mut sheet_scales, |id| {
                let Some((lister, _)) = listed.get(id) else {
                    return ControlFlow::Break(None);
                };
                match by_id.get(lister).map(|drawing| &drawing.definition) {
                    Some(DrawingDefinition::Sheet(sheet)) => ControlFlow::Break(sheet.scale),
                    _ => ControlFlow::Continue(*lister),
                }
            });
        }
        Self {
            drawings: by_id,
            listed,
            sheet_scales,
        }
    }

    /// The scale in force: the record's own, or that of the group that lists
    /// it, or the page's where the record takes it from there.
    fn scale(&self, id: &DrawingId) -> Option<PositiveReal> {
        let (own, from) = match &self.drawings.get(id)?.definition {
            DrawingDefinition::View(view) => {
                let group = self.listed.get(id).and_then(|(lister, _)| {
                    let lister = self.drawings.get(lister)?;
                    matches!(lister.definition, DrawingDefinition::ProjectionGroup(_))
                        .then_some(&lister.id)
                });
                let of_group = || self.scale(group?);
                (view.scale.or_else(of_group), view.scale_from)
            }
            DrawingDefinition::ProjectionGroup(group) => (group.scale, group.scale_from),
            _ => return None,
        };
        own.or_else(|| {
            from.filter(|from| *from == ScaleFrom::Sheet)?;
            self.sheet_scales.get(id).copied().flatten()
        })
    }

    /// Whether the record that lists `id` does not turn it.
    fn is_upright(&self, id: &DrawingId) -> bool {
        self.listed
            .get(id)
            .is_some_and(|(_, rotation)| rotation.is_none_or(|angle| angle.get() == 0.0))
    }

    fn rotation(&self, id: &DrawingId) -> Option<f64> {
        self.listed
            .get(id)
            .and_then(|(_, rotation)| *rotation)
            .map(Angle::get)
    }
}

/// Reads one annotation object.
struct Reader<'a, 'ctx> {
    facts: Facts<'a, 'ctx>,
    record: &'a SemanticAnnotationRecord,
    sources: &'a Sources<'a>,
    frames: &'a Frames<'a>,
    pixel_leaders: &'a HashSet<&'a str>,
    /// The program that wrote the document turns a balloon's tip with its
    /// view, a picture and a symbol without what lies on them, and moves a
    /// weld symbol to its position.
    since_1_0: bool,
    /// The program that wrote the document draws a text with the stored size
    /// as its em.
    em_heights: bool,
    /// The pictures and the symbols that have a rotation.
    turned: &'a HashSet<&'a str>,
    host: Option<&'a Host>,
    /// A link of the object names more than the annotation's targets state.
    members_left_out: bool,
    /// The values of the properties whose type gives them no option.
    options: BTreeMap<&'static str, NativeOption>,
}

impl Reader<'_, '_> {
    fn annotation(
        mut self,
        stated: &mut Stated,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        use AnnotationRuntimeType as Kind;
        let text = texts(self.facts.ctx, self.facts.owned, self.record.kind)?;
        let name = self.facts.text("Label")?.map(NonBlankString::into_string);
        let visible = self.facts.flag("Visibility")?;
        if self.record.kind.is_dimension() {
            return self.dimension(name, visible, stated, losses);
        }
        let mut presentation = Presentation::new(None, None, Vec::new());
        presentation.text_style = self.text_style()?;
        match self.record.kind {
            Kind::Annotation | Kind::AnnotationLabel => {
                presentation.form = Some(PresentationForm::Note);
                presentation.text = self.lines("LabelText", text);
                presentation.placement = self.model_point()?.map(Placement::Point);
            }
            Kind::DrawViewAnnotation | Kind::DrawViewAnnotationPython => {
                presentation.form = Some(PresentationForm::Note);
                let text =
                    text.map(|lines| lines.iter().map(|line| super::text::line(line)).collect());
                presentation.text = self.lines("Text", text);
                presentation.placement = self.placement(losses, Self::offset)?;
                presentation.anchor = centered(presentation.placement.as_ref());
                self.rotation(&mut presentation.placement)?;
            }
            Kind::DrawRichAnno | Kind::DrawRichAnnoPython => {
                presentation.form = Some(PresentationForm::Note);
                presentation.text = self.rich_text(text);
                presentation.placement = self.placement(losses, |reader| {
                    match bool_property(reader.facts.ctx, reader.facts.owned, "OriginCentered")? {
                        Some(false) => Ok(None),
                        _ => {
                            reader
                                .facts
                                .consume_typed(&["OriginCentered"], "App::PropertyBool");
                            reader.offset()
                        }
                    }
                })?;
                presentation.anchor = centered(presentation.placement.as_ref());
            }
            Kind::DrawViewSymbol
            | Kind::DrawViewSymbolPython
            | Kind::DrawViewImage
            | Kind::DrawViewImagePython => {
                presentation.form = Some(match self.record.kind {
                    Kind::DrawViewImage | Kind::DrawViewImagePython => PresentationForm::Image,
                    _ => PresentationForm::Symbol,
                });
                presentation.placement = self.placement(losses, Self::offset)?;
                presentation.anchor = centered(presentation.placement.as_ref());
                self.rotation(&mut presentation.placement)?;
            }
            Kind::DrawWeldSymbol | Kind::DrawWeldSymbolPython => {
                presentation.form = Some(PresentationForm::Symbol);
                presentation.text = self.lines("TailText", text);
                presentation.placement = self.placement(losses, |reader| {
                    if reader.since_1_0 {
                        reader.offset()
                    } else {
                        Ok(None)
                    }
                })?;
            }
            Kind::DrawViewBalloon => {
                presentation.text = self.lines("Text", text);
                presentation.placement = self.placement(losses, Self::balloon_at)?;
                presentation.anchor = centered(presentation.placement.as_ref());
                presentation.form = Some(PresentationForm::Balloon { tip: self.tip()? });
            }
            Kind::DrawLeaderLine | Kind::DrawLeaderLinePython => {
                let mut path = Vec::new();
                presentation.placement = self.placement(losses, |reader| {
                    let (at, points) = reader.leader()?;
                    path = points;
                    Ok(at)
                })?;
                presentation.form = Some(PresentationForm::Leader { path });
            }
            Kind::DrawViewDimension | Kind::DrawViewDimExtent | Kind::LandmarkDimension => {}
        }
        presentation.assets = self
            .facts
            .assets(self.sources.entries, &mut stated.assets)?;
        let mut annotation = PmiAnnotation::new(
            annotation_id(&self.record.object, "presentation")?,
            Vec::new(),
            PmiDefinition::Presentation(presentation),
        );
        annotation.name = name;
        annotation.visible = visible;
        self.finish(annotation, None, false, stated, losses);
        Ok(())
    }

    fn dimension(
        mut self,
        name: Option<String>,
        visible: Option<bool>,
        stated: &mut Stated,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let ctx = self.facts.ctx;
        let owned = self.facts.owned;
        let kind = dimension_type(ctx, owned)?;
        let measurement = self.sources.measurements.get(&self.record.object);
        if self
            .facts
            .stored("SavedGeometry")?
            .is_some_and(|saved| saved.type_name == "Part::PropertyTopoShapeList")
        {
            self.facts.consumed.insert("SavedGeometry");
        }
        let mut dimension = PmiDimension::new(self.kind(&kind)?);
        let angular = dimension.dimension.is_angular();
        let inverted = self.facts.flag("Inverted")?;
        dimension.nominal = measurement
            .and_then(|measurement| measurement.value)
            .and_then(|value| match inverted {
                Some(true) if angular => FiniteReal::new(std::f64::consts::TAU - value.get()),
                _ => Some(value),
            })
            .zip(dimension.dimension.quantity())
            .map(|(value, quantity)| Dimension::Literal(PmiValue::from_parts(value, quantity)));
        dimension.measured = self.measured()?;
        dimension.along = self.along(&kind, dimension.measured.as_ref())?;
        let arbitrary_tolerances = self.tolerance(&mut dimension)?;
        if angular {
            dimension.angle_selection = inverted.map(|inverted| {
                if inverted {
                    AngleSelection::Large
                } else {
                    AngleSelection::Small
                }
            });
        }
        let targets = self.targets(&dimension.dimension);
        // Each of two references is a side.
        if targets.len() == 2 && !self.members_left_out && dimension.dimension.admits_first_side() {
            dimension.first_side = Some(NonZeroU32::MIN);
        }

        let arbitrary = bool_property(ctx, owned, "Arbitrary")?;
        let format = self.facts.peek("FormatSpec", "String")?;
        let mut number = None;
        let mut text = None;
        if arbitrary == Some(true) {
            text = format
                .filter(|text| !text.trim().is_empty())
                .map(str::to_owned);
            if text.is_some() {
                self.facts.consumed.extend(["Arbitrary", "FormatSpec"]);
            }
        } else {
            self.facts
                .consume_typed(&["Arbitrary"], "App::PropertyBool");
            number = format.and_then(number_format);
            if let Some(number) = &mut number {
                self.facts.consumed.insert("FormatSpec");
                number.unit_shown = self.facts.flag("ShowUnits")?;
            }
        }
        let placement = self.placement(losses, Self::offset)?;
        let in_view = self.view().is_some();
        let display = DimensionDisplay {
            number_format: number,
            negated: inverted.filter(|_| !angular),
            line_directions: self.line_directions(placement.is_some() && !angular)?,
            anchors: measurement
                .filter(|_| in_view)
                .map(|measurement| measurement.anchors.clone())
                .unwrap_or_default(),
            line_at: None,
        };
        let id = annotation_id(&self.record.object, "dimension")?;
        let mut presentation = Presentation::new(text, placement, vec![id.clone()]);
        presentation.anchor = centered(presentation.placement.as_ref());
        presentation.form = Some(PresentationForm::Dimension(display));
        presentation.text_style = self.text_style()?;
        presentation.assets = self
            .facts
            .assets(self.sources.entries, &mut stated.assets)?;

        let mut semantic = PmiAnnotation::new(id, targets, PmiDefinition::Dimension(dimension));
        semantic.name = name;
        if self.members_left_out {
            semantic.unstated = Some(Unstated::Members);
        }
        let mut depicted = PmiAnnotation::new(
            annotation_id(&self.record.object, "presentation")?,
            Vec::new(),
            PmiDefinition::Presentation(presentation),
        );
        depicted.visible = visible;
        self.finish(
            depicted,
            Some(semantic),
            arbitrary_tolerances,
            stated,
            losses,
        );
        Ok(())
    }

    /// States the remaining properties, and charges what is unstated. The
    /// shown tolerance texts are display facts, unless they are the
    /// tolerance.
    fn finish(
        mut self,
        mut presentation: PmiAnnotation,
        mut semantic: Option<PmiAnnotation>,
        tolerance_texts: bool,
        stated: &mut Stated,
        losses: &mut Vec<LossNote>,
    ) {
        let mut place = |name: &str, key, value| {
            let setting =
                SETTINGS.contains(&name) && !(tolerance_texts && name.starts_with("FormatSpec"));
            let map = if setting {
                &mut presentation.source_settings
            } else {
                match &mut semantic {
                    Some(semantic) if !DISPLAY_OPTIONS.contains(&name) => {
                        &mut semantic.native_options
                    }
                    _ => &mut presentation.native_options,
                }
            };
            map.insert(key, value);
        };
        for (name, value) in std::mem::take(&mut self.options) {
            if let Some(key) = codec_name(name) {
                self.facts.consumed.insert(name);
                place(name, key, value);
            }
        }
        for name in ["BoxCorners", "WayPoints"] {
            if self.facts.consumed.contains(name) {
                continue;
            }
            if let Some((key, points)) = codec_name(name).zip(self.points(name)) {
                let points = points.into_iter().map(|point| {
                    let [x, y, z] = point.get();
                    FiniteVector3::new(cadmpeg_ir::math::Vector3 { x, y, z })
                        .map(NativeOption::Vector)
                });
                if let Some(points) = points.collect() {
                    self.facts.consumed.insert(name);
                    place(name, key, NativeOption::List(points));
                }
            }
        }
        self.facts.rest(place);
        let native_ref = cadmpeg_ir::native::native_record_id(self.record.object.clone());
        presentation.native_ref.clone_from(&native_ref);
        let charged = semantic.as_ref().unwrap_or(&presentation);
        if !self.facts.unstated.is_empty() {
            losses.push(FreecadLossCode::DrawingFactUnstated.note(format!(
                "annotation {} does not state {}",
                charged.id,
                self.facts.unstated.join(", ")
            )));
        }
        if let Some(mut semantic) = semantic {
            semantic.native_ref = native_ref;
            stated.annotations.push(semantic);
        }
        stated.annotations.push(presentation);
    }

    /// Where the annotation lies, with the position `at` reads where the
    /// stored one is measured from there. A position read in the listing
    /// frame carries the loss that names that frame.
    fn placement(
        &mut self,
        losses: &mut Vec<LossNote>,
        at: impl FnOnce(&mut Self) -> Result<Option<FiniteVector<2>>, CodecError>,
    ) -> Result<Option<Placement>, CodecError> {
        let Some(host) = self.host else {
            return Ok(None);
        };
        for name in [
            "Owner",
            "AnnoParent",
            "LeaderParent",
            "Leader",
            "SourceView",
        ] {
            let named = self
                .record
                .references
                .get(name)
                .is_some_and(|links| matches!(links.as_slice(), [None]));
            if host.reads_link || named {
                self.facts.consume_links(&[name]);
            }
        }
        // FreeCAD before 1.0 turns a picture or a symbol about the centre of
        // all that lies on it, which is not stored.
        let moved = match &host.on {
            On::Annotation { object } => !self.since_1_0 && self.turned.contains(object.as_str()),
            On::Drawing { .. } => false,
        };
        let at = if host.positions() && !moved {
            at(self)?
        } else {
            None
        };
        if at.is_some() && host.frame == Frame::Listing {
            let reason = if self.record.kind.is_dimension() {
                "no view anchors the dimension"
            } else {
                "its parent link names no page, clip, view, group, or annotation"
            };
            losses.push(
                FreecadLossCode::DrawingAnnotationPositionFrameAssumed.note(format!(
                    "{}: X/Y read in the listing page or clip frame, since {reason}",
                    self.record.object
                )),
            );
        }
        Ok(Some(match &host.on {
            On::Drawing { id, .. } => Placement::Drawing {
                on: id.clone(),
                at,
                rotation: None,
            },
            On::Annotation { object } => Placement::Annotation {
                on: annotation_id(object, "presentation")?,
                at,
                rotation: None,
            },
        }))
    }

    /// The stored position, millimetres on the sheet from what the
    /// annotation lies on.
    fn offset(&mut self) -> Result<Option<FiniteVector<2>>, CodecError> {
        let position = self.position()?;
        if position.is_some() {
            self.facts.consumed.extend(["X", "Y"]);
        }
        Ok(position)
    }

    fn position(&self) -> Result<Option<FiniteVector<2>>, CodecError> {
        let coordinate = |name| -> Result<Option<f64>, CodecError> {
            Ok(self
                .facts
                .peek(name, "Float")?
                .and_then(|text| text.parse().ok()))
        };
        Ok(coordinate("X")?
            .zip(coordinate("Y")?)
            .and_then(|(x, y)| FiniteVector::new([x, y])))
    }

    /// A picture, a symbol, and a note turn about their position.
    fn rotation(&mut self, placement: &mut Option<Placement>) -> Result<(), CodecError> {
        if !self.host.is_some_and(Host::positions) {
            return Ok(());
        }
        let degrees = self.facts.real("Rotation")?;
        let angle = degrees.and_then(|degrees| Angle::new(degrees.get().to_radians()));
        if let Some(Placement::Drawing { rotation, .. } | Placement::Annotation { rotation, .. }) =
            placement
        {
            *rotation = angle;
        }
        Ok(())
    }

    /// The view the annotation is placed on and measured from.
    fn view(&self) -> Option<&DrawingId> {
        match self.host {
            Some(Host {
                on:
                    On::Drawing {
                        id,
                        role: Role::View | Role::Native,
                    },
                frame: Frame::Host,
                ..
            }) => Some(id),
            _ => None,
        }
    }

    /// `FreeCAD` scales a balloon's position by its view.
    fn balloon_at(&mut self) -> Result<Option<FiniteVector<2>>, CodecError> {
        let Some(scale) = self.view().and_then(|view| self.frames.scale(view)) else {
            return Ok(None);
        };
        let at = self.position()?.and_then(|position| {
            let [x, y] = position.get();
            FiniteVector::new([x * scale.get(), y * scale.get()])
        });
        if at.is_some() {
            self.facts.consumed.extend(["X", "Y"]);
        }
        Ok(at)
    }

    /// What a balloon points at, in the frame of its view. `FreeCAD` before
    /// 1.0 turns a view and not the tips in it.
    fn tip(&mut self) -> Result<Option<FiniteVector<2>>, CodecError> {
        let framed = self
            .view()
            .is_some_and(|view| self.since_1_0 || self.frames.is_upright(view));
        if !framed {
            return Ok(None);
        }
        let x = self.facts.peek("OriginX", "Float")?;
        let y = self.facts.peek("OriginY", "Float")?;
        let tip = x
            .zip(y)
            .and_then(|(x, y)| FiniteVector::new([x.parse().ok()?, y.parse().ok()?]));
        if tip.is_some() {
            self.facts.consumed.extend(["OriginX", "OriginY"]);
        }
        Ok(tip)
    }

    /// The attach point and the path of a leader, both from its view's origin
    /// in sheet millimetres. The stored attach point is scaled and turned with
    /// the view. The stored points run from the attach point with y down, and
    /// `Scalable` and `RotatesWithParent` state what they follow.
    /// `AutoHorizontal` lays the last segment along the sheet's x axis: where
    /// the view turns too, releases differ on the outcome, which is unstated.
    /// Releases that store no `RotatesWithParent` store the points in pixels.
    fn leader(&mut self) -> Result<(Option<FiniteVector<2>>, Vec<FiniteVector<2>>), CodecError> {
        let nothing = (None, Vec::new());
        let Some((view, scale)) = self
            .view()
            .and_then(|view| Some((view, self.frames.scale(view)?.get())))
        else {
            return Ok(nothing);
        };
        let Some(rotation) = self.frames.rotation(view) else {
            return Ok(nothing);
        };
        let flag = |name| bool_property(self.facts.ctx, self.facts.owned, name);
        let rotates = flag("RotatesWithParent")?;
        let scalable = flag("Scalable")? == Some(true);
        let horizontal = flag("AutoHorizontal")? == Some(true);
        let turned = rotation != 0.0;
        if turned && rotates.is_none() {
            return Ok(nothing);
        }
        let turn = |[x, y]: [f64; 2], angle: f64| {
            let (sin, cos) = angle.sin_cos();
            [x * cos - y * sin, x * sin + y * cos]
        };
        let Some(attach) = self.position()?.map(|position| {
            let [x, y] = position.get();
            turn([x * scale, y * scale], rotation)
        }) else {
            return Ok(nothing);
        };
        self.facts.consumed.extend(["X", "Y"]);
        let at = FiniteVector::new(attach);
        let pixels = rotates.is_none() || self.pixel_leaders.contains(self.record.object.as_str());
        let Some(points) = self
            .points("WayPoints")
            .filter(|_| !(pixels || turned && horizontal))
        else {
            return Ok((at, Vec::new()));
        };
        let angle = if rotates == Some(true) { rotation } else { 0.0 };
        let size = if scalable { scale } else { 1.0 };
        let mut path = points
            .into_iter()
            .map(|point| {
                let [x, y, _] = point.get();
                turn([x * size, -y * size], angle)
            })
            .collect::<Vec<_>>();
        if let (true, [.., before, last]) = (horizontal, path.as_mut_slice()) {
            let [x, y] = [last[0] - before[0], last[1] - before[1]];
            let length = x.hypot(y);
            *last = [
                before[0] + if x < 0.0 { -length } else { length },
                before[1],
            ];
        }
        let path = path
            .into_iter()
            .map(|[x, y]| FiniteVector::new([attach[0] + x, attach[1] + y]))
            .collect::<Option<Vec<_>>>();
        let Some(path) = path else {
            return Ok((at, Vec::new()));
        };
        self.facts.consumed.insert("WayPoints");
        self.facts.consume_typed(
            &["Scalable", "RotatesWithParent", "AutoHorizontal"],
            "App::PropertyBool",
        );
        Ok((at, path))
    }

    /// The points of a vector list, where its side entry reads.
    fn points(&self, name: &str) -> Option<Vec<FiniteVector<3>>> {
        let property = self.facts.stored(name).ok()??;
        crate::product::parse_vector_list(property, self.sources.entries).ok()
    }

    /// Where a model-space annotation's text is. A label's text position is
    /// measured from its base, where its line starts.
    fn model_point(&mut self) -> Result<Option<FinitePoint3>, CodecError> {
        let vector = |reader: &Self, name| {
            let vector = optional_vector_property(
                reader.facts.ctx,
                reader.facts.owned,
                name,
                &["App::PropertyVector"],
            )?;
            if vector.is_some_and(|vector| vector.iter().any(|value| !value.is_finite())) {
                return Err(CodecError::Malformed(
                    "annotation position contains a non-finite coordinate".into(),
                ));
            }
            Ok(vector)
        };
        let [x, y, z] = if self.record.kind == AnnotationRuntimeType::Annotation {
            let Some(position) = vector(self, "Position")? else {
                return Ok(None);
            };
            self.facts.consumed.insert("Position");
            position
        } else {
            let base = vector(self, "BasePosition")?.unwrap_or_default();
            let Some(text) = vector(self, "TextPosition")? else {
                return Ok(None);
            };
            self.facts.consumed.insert("TextPosition");
            [base[0] + text[0], base[1] + text[1], base[2] + text[2]]
        };
        Ok(FinitePoint3::new(cadmpeg_ir::math::Point3 { x, y, z }))
    }

    fn lines(&mut self, name: &'static str, lines: Option<Vec<String>>) -> Option<String> {
        let text = lines?.join("\n");
        self.facts.consumed.insert(name);
        (!text.is_empty()).then_some(text)
    }

    /// A rich annotation is HTML. Where it marks its characters up, the
    /// source text stays a setting.
    fn rich_text(&mut self, text: Option<Vec<String>>) -> Option<String> {
        let stored = text?.join("\n");
        let shown = super::text::plain(&stored);
        if shown == stored {
            self.facts.consumed.insert("AnnoText");
        }
        (!shown.trim().is_empty()).then_some(shown)
    }

    fn text_style(&mut self) -> Result<Option<TextStyle>, CodecError> {
        let sized = self
            .facts
            .stored("TextSize")?
            .is_some_and(|property| property.type_name == "App::PropertyLength");
        let height = if sized && !self.em_heights {
            self.facts.length("TextSize")?
        } else {
            None
        };
        let written = self
            .facts
            .stored("Font")?
            .is_some_and(|property| property.type_name == "App::PropertyFont");
        let font_family = if written {
            self.facts.text("Font")?.map(NonBlankString::into_string)
        } else {
            None
        };
        let style = TextStyle {
            height,
            font_family,
        };
        Ok((!style.is_empty()).then_some(style))
    }

    /// The kind of what a dimension measures. The selection of a horizontal
    /// or vertical distance, and that of an extent, is `along`.
    fn kind(&mut self, kind: &DimensionType) -> Result<PmiDimensionKind, CodecError> {
        if self.record.kind == AnnotationRuntimeType::DrawViewDimExtent {
            return Ok(PmiDimensionKind::Extent);
        }
        if !matches!(kind, DimensionType::DistanceX | DimensionType::DistanceY) {
            self.facts
                .consume_typed(&["Type"], "App::PropertyEnumeration");
        }
        Ok(match kind {
            DimensionType::Distance | DimensionType::DistanceX | DimensionType::DistanceY => {
                PmiDimensionKind::Linear
            }
            DimensionType::Radius => PmiDimensionKind::Radius,
            DimensionType::Diameter => PmiDimensionKind::Diameter,
            DimensionType::Angle | DimensionType::Angle3Pt => PmiDimensionKind::Angular,
            DimensionType::Area => PmiDimensionKind::Area {
                holes_excluded: self.facts.flag("UseActualArea")?,
            },
            DimensionType::Other(value) => PmiDimensionKind::Native(NativeName {
                codec: cadmpeg_ir::codec_id!("fcstd"),
                value: value.clone(),
            }),
        })
    }

    fn measured(&mut self) -> Result<Option<MeasuredIn>, CodecError> {
        let measured = match self
            .facts
            .peek_selection("MeasureType", &["True", "Projected"])?
        {
            Some("True") => Some(MeasuredIn::Model),
            Some("Projected") => self.view().cloned().map(MeasuredIn::View),
            _ => None,
        };
        if measured.is_some() {
            self.facts.consumed.insert("MeasureType");
        }
        Ok(measured)
    }

    /// The sheet axis of a value measured in a view. `FreeCAD` measures the
    /// full length in the model.
    fn along(
        &mut self,
        kind: &DimensionType,
        measured: Option<&MeasuredIn>,
    ) -> Result<Option<MeasuredAlong>, CodecError> {
        if !matches!(measured, Some(MeasuredIn::View(_))) {
            return Ok(None);
        }
        if self.record.kind == AnnotationRuntimeType::DrawViewDimExtent {
            let along = match self.facts.peek("DirExtent", "Integer")? {
                Some("0") => MeasuredAlong::SheetX,
                Some("1") => MeasuredAlong::SheetY,
                _ => return Ok(None),
            };
            self.facts.consumed.insert("DirExtent");
            return Ok(Some(along));
        }
        let along = match kind {
            DimensionType::DistanceX => MeasuredAlong::SheetX,
            DimensionType::DistanceY => MeasuredAlong::SheetY,
            _ => return Ok(None),
        };
        self.facts.consumed.insert("Type");
        Ok(Some(along))
    }

    /// States the tolerance, and whether the tolerance texts are the
    /// tolerance. Stored deviations that the dimension does not show stay
    /// options.
    fn tolerance(&mut self, dimension: &mut PmiDimension) -> Result<bool, CodecError> {
        let basic = self.facts.flag("TheoreticalExact")? == Some(true);
        let ctx = self.facts.ctx;
        let owned = self.facts.owned;
        let texts = bool_property(ctx, owned, "ArbitraryTolerances")?;
        if texts == Some(false) {
            self.facts.consumed.insert("ArbitraryTolerances");
        }
        let texts = texts == Some(true);
        let equal = bool_property(ctx, owned, "EqualTolerance")? == Some(true);
        let quantity = dimension.dimension.quantity();
        let deviation = |name| -> Result<Option<f64>, CodecError> {
            let value = optional_scalar_property(ctx, owned, name, TOLERANCE_TYPES)?;
            let value = value.map(|value| {
                if quantity == Some(PmiQuantity::Angle) {
                    value.to_radians()
                } else {
                    value
                }
            });
            if value.is_some_and(|value| !value.is_finite()) {
                return Err(CodecError::malformed("dimension tolerance must be finite"));
            }
            Ok(value)
        };
        let over = deviation("OverTolerance")?;
        let under = deviation("UnderTolerance")?;
        let upper = over;
        let lower = if equal { over.map(|over| -over) } else { under };
        // A deviation the source does not store is zero in the application.
        let limits = (upper.unwrap_or(0.0), lower.unwrap_or(0.0));
        let shown = over.is_some() || under.is_some();
        if basic {
            dimension.tolerance = Some(Tolerance::Basic);
        } else if !texts && quantity.is_some() && limits.0 > limits.1 {
            if let Some((lower, upper)) = FiniteReal::new(limits.1).zip(FiniteReal::new(limits.0)) {
                dimension.tolerance = Some(Tolerance::Deviations(Deviations { lower, upper }));
            }
        }
        let stated = matches!(dimension.tolerance, Some(Tolerance::Deviations(_)));
        for (name, stored, limit) in [
            ("OverTolerance", over, upper),
            ("UnderTolerance", under, lower),
        ] {
            let Some(value) = stored else { continue };
            if value == 0.0 || stated && limit == Some(value) {
                self.facts.consumed.insert(name);
            } else if let Some(option) = quantity_option(value, quantity) {
                self.options.insert(name, option);
            }
        }
        if stated || !shown || limits == (0.0, 0.0) {
            self.facts
                .consume_typed(&["EqualTolerance"], "App::PropertyBool");
        }
        Ok(texts)
    }

    /// The directions of a distance's lines, where the dimension has its own.
    fn line_directions(&mut self, admitted: bool) -> Result<Option<LineDirections>, CodecError> {
        match bool_property(self.facts.ctx, self.facts.owned, "AngleOverride")? {
            Some(true) if admitted => {}
            Some(false) => {
                self.facts.consumed.insert("AngleOverride");
                return Ok(None);
            }
            _ => return Ok(None),
        }
        let angle = |reader: &Self, name| -> Result<Option<Angle>, CodecError> {
            let degrees = optional_scalar_property(
                reader.facts.ctx,
                reader.facts.owned,
                name,
                &["App::PropertyAngle"],
            )?;
            Ok(degrees.and_then(|degrees| Angle::new(degrees.to_radians())))
        };
        let Some((dimension_line, extension_lines)) =
            angle(self, "LineAngle")?.zip(angle(self, "ExtensionAngle")?)
        else {
            return Ok(None);
        };
        self.facts
            .consumed
            .extend(["AngleOverride", "LineAngle", "ExtensionAngle"]);
        Ok(Some(LineDirections {
            dimension_line,
            extension_lines,
        }))
    }

    /// What a dimension measures: the model entities it references, and
    /// otherwise the elements of its view. The view itself is measured by an
    /// extent only.
    fn targets(&mut self, kind: &PmiDimensionKind) -> Vec<InstanceTarget<PmiTarget>> {
        let links = |name: &str| {
            self.record
                .references
                .get(name)
                .map_or(&[][..], Vec::as_slice)
        };
        let solid = links("References3D");
        let flat = links("References2D");
        let mut targets = Vec::new();
        let mut left_out = Vec::new();
        if solid.iter().flatten().next().is_some() {
            for link in solid.iter().flatten() {
                match link_targets(link) {
                    Some(named) => targets.extend(named),
                    None => left_out.push(format!("References3D {}", link_text(link))),
                }
            }
            self.facts.consume_links(&["References3D"]);
            // The first link is the view the dimension lies on.
            let unread = flat.iter().flatten().enumerate().any(|(index, link)| {
                index > 0 || link.subelements().iter().any(|name| !name.is_empty())
            });
            if !unread {
                self.facts.consume_links(&["References2D"]);
            }
        } else {
            self.facts.consume_links(&["References2D", "References3D"]);
            for (index, link) in flat.iter().flatten().enumerate() {
                let view = self
                    .sources
                    .targets
                    .drawing(link)
                    .filter(|(_, role)| matches!(role, Role::View | Role::Native));
                let Some((view, _)) = view else {
                    match link_targets(link) {
                        Some(named) => targets.extend(named),
                        None => left_out.push(format!("References2D {}", link_text(link))),
                    }
                    continue;
                };
                let elements = link
                    .subelements()
                    .iter()
                    .filter_map(|name| NonBlankString::new(name.clone()))
                    .collect::<Vec<_>>();
                if elements.is_empty() {
                    if *kind == PmiDimensionKind::Extent {
                        targets.push(PmiTarget::ViewElement {
                            view: view.clone(),
                            element: None,
                        });
                    } else if index > 0 {
                        left_out.push(format!("References2D {}", link_text(link)));
                    }
                }
                targets.extend(elements.into_iter().map(|name| PmiTarget::ViewElement {
                    view: view.clone(),
                    element: Some(ViewElementRef::Native(NativeName {
                        codec: cadmpeg_ir::codec_id!("fcstd"),
                        value: NativeNameValue::Text(name),
                    })),
                }));
            }
        }
        if !left_out.is_empty() {
            self.members_left_out = true;
            self.facts.unstated.extend(left_out);
        }
        targets.into_iter().map(InstanceTarget::new).collect()
    }
}

/// Whether `FreeCAD` before 1.0 turns the whole of an annotation of the kind
/// `kind`, with what lies on it.
fn turns_whole(kind: AnnotationRuntimeType) -> bool {
    use AnnotationRuntimeType as Kind;
    matches!(
        kind,
        Kind::DrawViewSymbol
            | Kind::DrawViewSymbolPython
            | Kind::DrawViewImage
            | Kind::DrawViewImagePython
    )
}

/// The point of what `FreeCAD` centres on a stored position.
fn centered(placement: Option<&Placement>) -> Option<TextAnchor> {
    match placement? {
        Placement::Drawing { at, .. } | Placement::Annotation { at, .. } => {
            at.map(|_| TextAnchor::CENTER)
        }
        Placement::Point(_) | Placement::Plane { .. } => None,
    }
}

fn annotation_id(object: &str, part: &str) -> Result<PmiId, CodecError> {
    PmiId::mint(model_id("pmi", object, part)).map_err(CodecError::malformed)
}

/// A deviation as an option, in the unit of the dimension's quantity.
fn quantity_option(value: f64, quantity: Option<PmiQuantity>) -> Option<NativeOption> {
    match quantity {
        Some(PmiQuantity::Length) => Some(NativeOption::Length(Dimension::Literal(Length::new(
            value,
        )?))),
        Some(PmiQuantity::Angle) => {
            Some(NativeOption::Angle(Dimension::Literal(Angle::new(value)?)))
        }
        _ => Some(NativeOption::Real(Dimension::Literal(FiniteReal::new(
            value,
        )?))),
    }
}

#[cfg(test)]
mod tests;
