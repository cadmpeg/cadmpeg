// SPDX-License-Identifier: Apache-2.0
//! The saved views of a model: views that no drawing record lists.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::drawings::Drawing;
use cadmpeg_ir::ids::{BodyId, PmiId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};
use cadmpeg_ir::products::{Occurrence, ProductDefinition};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::transform::Transform;

use super::camera::{section_plane, window};
use super::{Placement, PlannedView, Writer};
use crate::geometry;
use crate::reader::ORIGIN_ASSUMED;
use crate::writer::{refs, string, Ref};

pub(super) const DEFAULT_VIEW: &str = "step:default_view";

const NO_AXES: &str =
    "a saved view needs a camera in STEP, and the document does not state the axes of the view";
const NO_EXTENT: &str =
    "a saved view needs a camera in STEP, and the extent of what the view shows is not known";
const NO_PLANE: &str = "its section, of which the document does not state one plane";
const NOT_SHOWN: &str = "an entity that it shows and that a draughting model cannot list";
const NOT_LINKED: &str = "its link to the shape of a product";

const ORIGIN: Point3 = Point3 {
    x: 0.0,
    y: 0.0,
    z: 0.0,
};
const PLACEMENT_LENGTH_TOLERANCE: f64 = 1.0e-6;
const PLACEMENT_AXIS_TOLERANCE: f64 = 1.0e-9;

struct Presentations<'a> {
    /// The presentations in model space, with the dimensions that each depicts.
    depicts: BTreeMap<&'a str, BTreeSet<&'a PmiId>>,
    /// The presentations in model space of each dimension.
    of: BTreeMap<&'a PmiId, Vec<&'a str>>,
}

impl<'a> Writer<'_, 'a> {
    /// Writes each saved view as a camera in a draughting model that a
    /// `MODEL_GEOMETRIC_VIEW` names.
    pub(super) fn saved_views(
        &mut self,
        saved: &BTreeMap<&'a str, PlannedView<'a>>,
        placements: &[Placement<'a>],
    ) {
        if saved.is_empty() {
            return;
        }
        let presentations = self.presentations(placements);
        let mut names = BTreeSet::new();
        let mut defaults = BTreeSet::new();
        let mut view_counts = BTreeMap::<u64, usize>::new();
        for planned in saved.values() {
            let written = self.saved_view(
                planned,
                saved,
                &presentations,
                &mut names,
                &mut defaults,
                &mut view_counts,
            );
            if let Err(why) = written {
                self.charges.not_written(planned.drawing, why);
            }
        }
        for (shape, count) in view_counts {
            self.b.emit_view_count(Ref(shape), self.model, count);
        }
    }

    fn saved_view(
        &mut self,
        planned: &PlannedView<'a>,
        saved: &BTreeMap<&'a str, PlannedView<'a>>,
        presentations: &Presentations<'a>,
        names: &mut BTreeSet<String>,
        defaults: &mut BTreeSet<u64>,
        view_counts: &mut BTreeMap<u64, usize>,
    ) -> Result<(), &'static str> {
        let (drawing, view) = (planned.drawing, planned.view);
        let axes = view.axes().ok_or(NO_AXES)?;
        let [x, _, z] = axes;
        let frame = UnitVector3::new(x).zip(UnitVector3::new(z));
        let (x, z) = frame.ok_or(NO_AXES)?;
        let definition = self.definition(self.shows(planned, saved));
        let definition = definition.filter(|_| !self.b.definition_shapes.is_empty());
        let bounds = match definition {
            Some(definition) => self.extents.of_definition(self.b, definition.id.as_str()),
            None => {
                let bodies = self.b.ir.geometry.bodies.iter();
                self.extents
                    .of_bodies(self.b, bodies.map(|body| body.id.as_str()))
            }
        };
        let bounds = bounds.filter(|bounds| !bounds.hull.is_empty());
        let window = window(planned, axes, bounds, saved).ok_or(NO_EXTENT)?;
        let volume = self.view_volume(view, &window)?;
        self.charges
            .assumed(drawing, "window and planes of its camera");
        if window.assumed {
            self.charges.assumed(drawing, "model point at its origin");
        }
        let plane = section_plane(view).unwrap_or_else(|_| {
            self.charges.reduced(drawing, NO_PLANE);
            None
        });
        let removes_hidden = self.projection(planned);
        self.charge_view(planned);
        if view.scale.is_some() {
            self.charges.reduced(drawing, "its scale");
        }
        if !view.curves.is_empty() {
            self.charges.reduced(drawing, "its curves");
        }
        let own = drawing.name.as_deref().unwrap_or("");
        let name = match own {
            _ if window.assumed => ORIGIN_ASSUMED,
            own if own.trim() == ORIGIN_ASSUMED => "",
            own => own,
        };
        let camera = self.camera_model([x, z], &window, plane, volume, removes_hidden, name);
        let mut items = vec![camera];
        items.extend(self.items(planned, saved, definition, presentations));
        if own.trim().is_empty() {
            let what = "the absence of a name; a made-up name is written";
            self.charges.reduced(drawing, what);
        }
        let title = string(&unique_name(own, names));
        let model = self.b.emitter.emit(
            "DRAUGHTING_MODEL",
            &format!("{title},{},{}", refs(&items), self.model),
        );
        match self.representation(definition) {
            Some(shape) => {
                self.b.emitter.emit(
                    "MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP",
                    &format!("'','',{shape},{model}"),
                );
            }
            None => self.charges.reduced(drawing, NOT_LINKED),
        }
        let own = string(own);
        let shape = match definition {
            Some(definition) => {
                let shapes = &self.b.definition_shapes;
                shapes.get(definition.id.as_str()).copied()
            }
            None => self.b.default_product_definition_shape,
        };
        let shape = shape.filter(|shape| is_default(drawing) && defaults.insert(shape.0));
        match shape {
            Some(shape) => self.b.emitter.emit(
                "DEFAULT_MODEL_GEOMETRIC_VIEW",
                &format!("{own},$,{camera},{model},{own},$,{shape},*"),
            ),
            None => self.b.emitter.emit(
                "MODEL_GEOMETRIC_VIEW",
                &format!("{own},'',{camera},{model}"),
            ),
        };
        let mut settings = drawing.source_settings.keys();
        let stated = settings.any(|key| key.as_str() == DEFAULT_VIEW);
        if stated && shape.is_none() {
            let what = "the setting that states whether it is the default view";
            self.charges.reduced(drawing, what);
        }
        let target_shape = match definition {
            Some(definition) => self
                .b
                .definition_shapes
                .get(definition.id.as_str())
                .copied(),
            None => self.b.default_product_definition_shape,
        };
        if let Some(target_shape) = target_shape {
            *view_counts.entry(target_shape.0).or_default() += 1;
        }
        self.area(drawing, model);
        Ok(())
    }

    /// The items of the draughting model of a view, without its camera.
    fn items(
        &mut self,
        planned: &PlannedView<'a>,
        saved: &BTreeMap<&'a str, PlannedView<'a>>,
        definition: Option<&ProductDefinition>,
        presentations: &Presentations<'a>,
    ) -> Vec<Ref> {
        let shows = self.shows(planned, saved);
        let whole = shows.iter().filter(|shown| shown.current().is_some());
        let dimensions = whole.filter_map(|shown| match &shown.entity {
            PmiTarget::Annotation { annotation } => Some(annotation),
            _ => None,
        });
        let dimensions = dimensions.collect::<BTreeSet<_>>();
        let mut annotations = BTreeSet::new();
        let mut bodies = BTreeSet::new();
        let mut mapped = Vec::new();
        for shown in shows {
            let here = shown.current().is_some();
            let written = match &shown.entity {
                PmiTarget::Annotation { annotation } if here => {
                    let presentation = presentations.one_of(annotation, &dimensions);
                    let item = presentation.and_then(|id| self.b.pmi_step_refs.get(id));
                    item.map(|item| {
                        annotations.insert(item.0);
                    })
                }
                PmiTarget::Product { product }
                    if here && self.definition(shows).is_some_and(|own| own.id == *product) =>
                {
                    self.representation(definition)
                        .map(|shape| mapped.push((shape, None)))
                }
                PmiTarget::Occurrence { occurrence } if here => self
                    .extents
                    .occurrence(occurrence.as_str())
                    .and_then(|occurrence| self.placed(occurrence, definition))
                    .map(|(shape, placement)| mapped.push((shape, Some(placement)))),
                PmiTarget::Body { body } if here => {
                    let own = self.is_own(body.as_str(), definition);
                    own.then(|| {
                        bodies.insert(body.as_str());
                    })
                }
                PmiTarget::Feature { feature } if here => {
                    let state = self.states.get(feature.as_str()).copied();
                    let state = state.filter(|state| {
                        let mut ids = state.iter().map(BodyId::as_str);
                        !state.is_empty() && ids.all(|id| self.is_own(id, definition))
                    });
                    state.map(|state| bodies.extend(state.iter().map(BodyId::as_str)))
                }
                _ => None,
            };
            if written.is_none() {
                self.charges.reduced(planned.drawing, NOT_SHOWN);
            }
        }
        if !bodies.is_empty() {
            mapped.push((self.bodies_alone(&bodies), None));
        }
        let mut items = Vec::new();
        if !mapped.is_empty() {
            let e = &mut self.b.emitter;
            let origin = geometry::placement(e, ORIGIN, UnitVector3::Z_AXIS, UnitVector3::X_AXIS);
            items.push(origin);
            for (shape, placement) in mapped {
                let target =
                    placement.map_or(origin, |(at, z, x)| geometry::placement(e, at, z, x));
                let map = e.emit("REPRESENTATION_MAP", &format!("{origin},{shape}"));
                items.push(e.emit("MAPPED_ITEM", &format!("'',{map},{target}")));
            }
        }
        items.extend(annotations.into_iter().map(Ref));
        items
    }

    /// Whether a body has items in the file and is in the coordinates of
    /// `definition`.
    fn is_own(&self, body: &str, definition: Option<&ProductDefinition>) -> bool {
        let owner = definition.map(|definition| definition.id.as_str());
        let own = match self.owners.get(body) {
            Some(known) => owner.is_none() || *known == owner,
            None => true,
        };
        own && self.b.body_item_refs.contains_key(body)
    }

    /// The shape of the prototype of an occurrence in `definition`, and the
    /// placement of the occurrence. An occurrence in place is read as its
    /// product, thus it has no item of its own.
    fn placed(
        &self,
        occurrence: &Occurrence,
        definition: Option<&ProductDefinition>,
    ) -> Option<(Ref, (Point3, UnitVector3, UnitVector3))> {
        let parent = definition?;
        if !parent.occurrences.contains(&occurrence.id) {
            return None;
        }
        self.b.occurrence_step_refs.get(occurrence.id.as_str())?;
        let transform = occurrence.transform?;
        let length = PLACEMENT_LENGTH_TOLERANCE;
        if transform.agrees_with(Transform::identity(), length, PLACEMENT_AXIS_TOLERANCE) {
            return None;
        }
        let frame = transform.proper_rigid_frame()?;
        let shape = self
            .b
            .definition_shapes
            .get(occurrence.prototype.as_str())?;
        let shape = self.b.shape_representations.get(shape).copied()?;
        let at = transform.apply_point(ORIGIN)?.get();
        Some((shape, (at, *frame.axis(), *frame.reference())))
    }

    fn presentations(&self, placements: &[Placement<'a>]) -> Presentations<'a> {
        let on_sheets = placements
            .iter()
            .map(|placement| placement.annotation)
            .collect::<BTreeSet<_>>();
        let annotations = &self.b.ir.model.pmi;
        let dimensions = annotations
            .iter()
            .filter(|annotation| matches!(annotation.definition, PmiDefinition::Dimension(_)))
            .map(|annotation| &annotation.id)
            .collect::<BTreeSet<_>>();
        let mut depicts = BTreeMap::new();
        let mut of = BTreeMap::<_, Vec<_>>::new();
        for annotation in annotations {
            let id = annotation.id.as_str();
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            if on_sheets.contains(id) {
                continue;
            }
            let semantics = presentation.semantics.iter();
            let depicted = semantics
                .filter(|semantic| dimensions.contains(semantic))
                .collect::<BTreeSet<_>>();
            for dimension in &depicted {
                of.entry(*dimension).or_default().push(id);
            }
            depicts.insert(id, depicted);
        }
        Presentations { depicts, of }
    }
}

impl<'a> Presentations<'a> {
    /// The only presentation of `dimension`, where a view that shows
    /// `dimensions` shows all that the presentation depicts.
    fn one_of(&self, dimension: &PmiId, dimensions: &BTreeSet<&PmiId>) -> Option<&'a str> {
        let [one] = self.of.get(dimension)?.as_slice() else {
            return None;
        };
        let mut depicted = self.depicts.get(one)?.iter();
        depicted
            .all(|other| dimensions.contains(*other))
            .then_some(*one)
    }
}

fn is_default(drawing: &Drawing) -> bool {
    drawing.source_settings.iter().any(|(key, value)| {
        key.as_str() == DEFAULT_VIEW
            && matches!(value, NativeOption::Bool(Dimension::Literal(true)))
    })
}

/// A name of a draughting model that no other has. ISO 10303-101
/// `draughting_model` UR1 makes the name unique in the file. Numbers and
/// `cameras N` are the names of the other draughting models of the writer.
fn unique_name(own: &str, names: &mut BTreeSet<String>) -> String {
    let own = own.trim();
    let taken = own.bytes().all(|byte| byte.is_ascii_digit()) || own.starts_with("cameras ");
    if !taken && names.insert(own.to_owned()) {
        return own.to_owned();
    }
    let mut number = if own.is_empty() { 1_usize } else { 2 };
    loop {
        let name = if own.is_empty() {
            format!("unnamed view {number}")
        } else {
            format!("{own} ({number})")
        };
        if names.insert(name.clone()) {
            return name;
        }
        number += 1;
    }
}
