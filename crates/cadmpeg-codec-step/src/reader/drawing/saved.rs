// SPDX-License-Identifier: Apache-2.0
//! The saved views of a model. A saved view is a `MODEL_GEOMETRIC_VIEW`, or a
//! draughting model that no such record names and that lists a camera of its
//! own.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::CodecError;
use cadmpeg_ir::declared_measures::{
    CountSubject, DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, View};
use cadmpeg_ir::ids::{
    BodyId, DeclaredMeasureId, IdentityKey, OccurrenceId, PmiId, ProductDefinitionId,
};
use cadmpeg_ir::pmi::{PmiDefinition, PmiTarget};
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;

use super::super::geometry::placement_transform;
use super::super::pmi::{is_supported_invisibility_target as is_annotation, pmi_id};
use super::super::product::{mapped_item_definition, mapped_item_transform};
use super::super::reference;
use super::{
    area, drawing_id, named_parameter, representation, Projection, Reader, RecordExt, ValueExt,
    ORIGIN_ASSUMED,
};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

const MODEL: &str = "DRAUGHTING_MODEL";
const VIEW: &str = "MODEL_GEOMETRIC_VIEW";
const DEFAULT_VIEW: &str = "DEFAULT_MODEL_GEOMETRIC_VIEW";

pub(super) const TYPES: [&str; 3] = [MODEL, VIEW, DEFAULT_VIEW];

const VIEW_COUNT: &str = "number of views";

const PLACEMENT_LENGTH_TOLERANCE: f64 = 1.0e-6;
const PLACEMENT_AXIS_TOLERANCE: f64 = 1.0e-9;

struct Statement<'a> {
    id: u64,
    entity: &'static str,
    offset: usize,
    name: Option<&'a Value>,
    /// Whether the record states a description, which has no neutral member.
    described: bool,
    item: Option<u64>,
    model: Option<u64>,
}

struct Context<'i> {
    /// The cameras that a view on a sheet uses.
    on_sheets: BTreeSet<u64>,
    /// The cameras that a `MODEL_GEOMETRIC_VIEW` names.
    named: BTreeSet<u64>,
    /// What each presentation depicts.
    depicted: BTreeMap<&'i str, &'i [PmiId]>,
    /// The number of presentations of each dimension.
    dimensions: BTreeMap<&'i str, usize>,
    occurrences: &'i [Occurrence],
}

#[derive(Default)]
struct Shown {
    products: BTreeSet<ProductDefinitionId>,
    occurrences: BTreeSet<OccurrenceId>,
    bodies: BTreeSet<BodyId>,
    annotations: BTreeSet<u64>,
}

impl<'a> Reader<'a> {
    pub(super) fn saved_views(&mut self, ir: &CadIr) -> Result<Vec<(usize, Drawing)>, CodecError> {
        let on_sheets = on_sheets(self.exchange);
        let statements = self.statements(&on_sheets);
        let mut dimensions: BTreeMap<&str, usize> = BTreeMap::new();
        for annotation in &ir.model.pmi {
            if matches!(annotation.definition, PmiDefinition::Dimension(_)) {
                dimensions.insert(annotation.id.as_str(), 0_usize);
            }
        }
        let mut depicted = BTreeMap::new();
        for annotation in &ir.model.pmi {
            let PmiDefinition::Presentation(presentation) = &annotation.definition else {
                continue;
            };
            for semantic in &presentation.semantics {
                if let Some(count) = dimensions.get_mut(semantic.as_str()) {
                    *count = count.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("saved view dimension count overflow")
                    })?;
                }
            }
            depicted.insert(annotation.id.as_str(), presentation.semantics.as_slice());
        }
        let context = Context {
            on_sheets,
            named: statements
                .iter()
                .filter(|statement| statement.entity != MODEL)
                .filter_map(|statement| statement.item)
                .collect(),
            depicted,
            dimensions,
            occurrences: &ir.model.occurrences,
        };
        let mut views = Vec::new();
        for statement in &statements {
            views.push((statement.offset, self.saved_view(statement, &context)?));
        }
        self.saved = views.len();
        Ok(views)
    }

    fn statements(&self, on_sheets: &BTreeSet<u64>) -> Vec<Statement<'a>> {
        let exchange = self.exchange;
        let mut statements = Vec::new();
        let mut modelled = BTreeSet::new();
        for (id, record) in exchange.entities_any(&[VIEW, DEFAULT_VIEW]) {
            let entity = if record.partial(DEFAULT_VIEW).is_some() {
                DEFAULT_VIEW
            } else {
                VIEW
            };
            let attribute = |index: usize| view_attribute(record, index);
            let Some(model) = attribute(3) else {
                self.too_few(id, entity);
                continue;
            };
            let model = model.reference();
            modelled.extend(model);
            statements.push(Statement {
                id,
                entity,
                offset: record.span.start,
                name: attribute(0),
                described: attribute(1).is_some_and(
                    |value| matches!(value, Value::String(text) if !text.trim_ascii().is_empty()),
                ),
                item: attribute(2).and_then(ValueExt::reference),
                model,
            });
        }
        for (id, record) in exchange.entities(MODEL) {
            let items = area(record, MODEL).and_then(|area| area.items);
            let mut items = items
                .unwrap_or_default()
                .iter()
                .filter_map(ValueExt::reference);
            let own = items.any(|item| !on_sheets.contains(&item) && self.is_camera(item));
            if own && !modelled.contains(&id) {
                statements.push(Statement {
                    id,
                    entity: MODEL,
                    offset: record.span.start,
                    name: None,
                    described: false,
                    item: None,
                    model: Some(id),
                });
            }
        }
        statements
    }

    fn is_camera(&self, id: u64) -> bool {
        self.record(id).is_some_and(is_camera)
    }

    fn saved_view(
        &mut self,
        statement: &Statement<'a>,
        context: &Context<'_>,
    ) -> Result<Drawing, CodecError> {
        let mut unstated = Vec::new();
        let model = statement
            .model
            .and_then(|id| Some((id, self.record(id)?)))
            .filter(|(_, record)| record.partial(MODEL).is_some())
            .and_then(|(id, record)| Some((id, area(record, MODEL)?)));
        if model.is_none() {
            unstated.push("a draughting model".to_owned());
        }
        let unit = self
            .context_units(model.as_ref().and_then(|(_, area)| area.context))?
            .0;
        let values = model.as_ref().and_then(|(_, area)| area.items);
        if let Some((id, _)) = model.as_ref().filter(|_| values.is_none()) {
            unstated.push(format!("the items of draughting model #{id}"));
        }
        let values = values.unwrap_or_default();
        let items = values
            .iter()
            .filter_map(ValueExt::reference)
            .collect::<BTreeSet<_>>();
        if values.iter().any(|value| value.reference().is_none()) {
            unstated.push("an item that is no reference".to_owned());
        }
        let camera = self.saved_camera(statement, &items, context, &mut unstated);
        let mut view = View::default();
        if let Some(camera) = camera {
            match Projection::read(self.exchange, camera) {
                Some((projection, window)) => {
                    let centres = window
                        .and_then(|window| self.box_centre(window, unit))
                        .map(|centre| (centre, [0.0; 2]));
                    let scale = Some(PositiveReal::ONE);
                    self.project(&projection, unit, scale, centres, &mut view, &mut unstated);
                }
                None => unstated.push(format!("camera #{camera}")),
            }
        }
        let shown = self.shown(&items, context, &mut unstated);
        let (dimensions, unnamed) = context.name(&shown.annotations);
        view.shows = shown.targets(dimensions);
        if unnamed > 0 {
            self.losses
                .push(StepLossCode::ViewAnnotationsUnnamed.note(format!(
                "saved view #{} {} shows {unnamed} annotation(s) that a view cannot name, of {}",
                statement.id,
                statement.entity,
                shown.annotations.len()
            )));
        }
        self.charge_unstated(statement.id, statement.entity, &unstated);
        let model_id = model.as_ref().map(|(id, _)| *id);
        if statement.entity == VIEW
            && !statement.described
            && model_id.is_some()
            && camera.is_some()
            && camera == statement.item
        {
            self.claims.insert(statement.id);
        }
        let hidden = [Some(statement.id), model_id]
            .into_iter()
            .flatten()
            .any(|id| self.hidden.contains(&id));
        let mut drawing = Drawing {
            name: self.saved_name(statement, camera, model.map(|(id, area)| (id, area.name))),
            visible: hidden.then_some(false),
            unstated: (unnamed > 0 || !unstated.is_empty()).then_some(Unstated::Members),
            ..Drawing::new(
                drawing_id(statement.id, statement.entity),
                DrawingDefinition::View(Box::new(view)),
            )
        };
        if statement.entity == DEFAULT_VIEW {
            drawing.source_settings.insert(
                cadmpeg_ir::codec_name!("step:default_view"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
            self.losses
                .push(StepLossCode::DefaultViewUnstated.note(format!(
                    "saved view #{} is the default view of its model, for which a view has no \
                     neutral member; the source setting `step:default_view` states it",
                    statement.id
                )));
        }
        Ok(drawing)
    }

    /// The one camera of a view. A camera that a `MODEL_GEOMETRIC_VIEW` names
    /// is that of its view, where its draughting model lists that camera or
    /// lists none.
    fn saved_camera(
        &self,
        statement: &Statement<'a>,
        items: &BTreeSet<u64>,
        context: &Context<'_>,
        unstated: &mut Vec<String>,
    ) -> Option<u64> {
        let named = statement.item.filter(|item| self.is_camera(*item));
        if let Some(item) = statement.item.filter(|_| named.is_none()) {
            unstated.push(format!("item #{item}, which is no camera"));
        }
        let listed = items
            .iter()
            .copied()
            .filter(|item| self.is_camera(*item))
            .filter(|item| Some(*item) == named || !context.on_sheets.contains(item))
            .collect::<Vec<_>>();
        let (camera, others) = match (named, listed.as_slice()) {
            (Some(named), listed) if listed.is_empty() || listed.contains(&named) => {
                let others = listed.iter().copied();
                let others = others.filter(|other| *other != named);
                let others = others.filter(|other| !context.named.contains(other));
                (Some(named), others.collect::<Vec<_>>())
            }
            (Some(named), listed) => {
                let mut others = listed.to_vec();
                others.insert(0, named);
                (None, others)
            }
            (None, [camera]) => (Some(*camera), Vec::new()),
            (None, []) => {
                unstated.push("a camera".to_owned());
                (None, Vec::new())
            }
            (None, listed) => (None, listed.to_vec()),
        };
        unstated.extend(others.iter().map(|camera| format!("camera #{camera}")));
        camera
    }

    /// The name of the `MODEL_GEOMETRIC_VIEW`, else of the camera, else of
    /// the draughting model.
    fn saved_name(
        &mut self,
        statement: &Statement<'a>,
        camera: Option<u64>,
        model: Option<(u64, &'a Value)>,
    ) -> Option<String> {
        let own = statement
            .name
            .and_then(|name| self.name(statement.id, name));
        if own.is_some() {
            return own;
        }
        let camera = camera.and_then(|id| {
            let record = self.record(id)?;
            let name = match record.simple_name() {
                Some(_) => record.parameter(0),
                None => named_parameter(record, "REPRESENTATION_ITEM", 0),
            };
            Some((id, name?))
        });
        let of_camera = camera
            .and_then(|(id, name)| self.name(id, name))
            .filter(|name| name.trim() != ORIGIN_ASSUMED);
        if of_camera.is_some() {
            return of_camera;
        }
        let (id, name) = model?;
        self.name(id, name)
    }

    fn shown(
        &self,
        items: &BTreeSet<u64>,
        context: &Context<'_>,
        unstated: &mut Vec<String>,
    ) -> Shown {
        let mut shown = Shown::default();
        let presentation = |id: u64| self.items.folded.get(&id).copied().unwrap_or(id);
        for &item in items {
            let Some(record) = self.record(item) else {
                unstated.push(format!("item #{item}"));
                continue;
            };
            if is_camera(record) || is_placement(record) {
                continue;
            }
            let read = if record.partial("ANNOTATION_PLANE").is_some() {
                let elements = match record.simple_name() {
                    Some(_) => record.parameter(3),
                    None => named_parameter(record, "ANNOTATION_PLANE", 0),
                };
                elements.and_then(reference::list).map(|elements| {
                    let elements = elements.iter().filter_map(ValueExt::reference);
                    let elements =
                        elements.filter(|element| self.record(*element).is_some_and(is_annotation));
                    shown.annotations.extend(elements.map(presentation));
                })
            } else if is_annotation(record) {
                shown.annotations.insert(presentation(item));
                Some(())
            } else if record.partial("MAPPED_ITEM").is_some() {
                self.mapped(record, context, &mut shown)
            } else {
                let bodies = self.items.bodies.get(&styled(record).unwrap_or(item));
                bodies.map(|bodies| shown.bodies.extend(bodies.iter().cloned()))
            };
            if read.is_none() {
                unstated.push(format!("item #{item}"));
            }
        }
        shown
    }

    /// Adds what a `MAPPED_ITEM` of a draughting model shows. A representation
    /// that is mapped onto itself is shown in place; one that is mapped
    /// elsewhere is the occurrence that has this placement.
    fn mapped(&self, item: &RawRecord, context: &Context<'_>, shown: &mut Shown) -> Option<()> {
        let (representation, origin, target) = mapped_item_definition(item, self.exchange)?;
        let placement = if self.is_camera(origin) {
            placement_transform(*self.geometry.placements.get(&target)?)?
        } else {
            mapped_item_transform(origin, target, self.geometry).ok()??
        };
        let is_at = |other: Transform| {
            let length = PLACEMENT_LENGTH_TOLERANCE;
            placement.agrees_with(other, length, PLACEMENT_AXIS_TOLERANCE)
        };
        let in_place = is_at(Transform::identity());
        if let Some(products) = self.shapes.get(&representation) {
            if in_place {
                shown.products.extend(products.iter().cloned());
                return Some(());
            }
            let mut placed = context.occurrences.iter().filter(|occurrence| {
                products.contains(&occurrence.prototype) && occurrence.transform.is_some_and(is_at)
            });
            let occurrence = placed.next().filter(|_| placed.next().is_none())?;
            shown.occurrences.insert(occurrence.id.clone());
            return Some(());
        }
        if !in_place {
            return None;
        }
        let mut bodies = Vec::new();
        for id in representation::items(self.record(representation)?)? {
            if !self.record(id).is_some_and(is_placement) {
                bodies.extend(self.items.bodies.get(&id)?.iter().cloned());
            }
        }
        if bodies.is_empty() {
            return None;
        }
        shown.bodies.extend(bodies);
        Some(())
    }

    /// Compares the `number of views` that validation properties state with
    /// the number of saved views. Properties of several definitions add up.
    pub(super) fn check_view_count(&mut self, ir: &mut CadIr) {
        let exchange = self.exchange;
        let mut counts = BTreeMap::new();
        for (id, record) in exchange.entities("INTEGER_REPRESENTATION_ITEM") {
            let name = match record.simple_name() {
                Some(_) => record.parameter(0),
                None => named_parameter(record, "REPRESENTATION_ITEM", 0),
            };
            let name = name.and_then(|name| match name {
                Value::String(bytes) => exchange.decode_string(bytes).ok(),
                _ => None,
            });
            if name.is_none_or(|name| !name.trim().eq_ignore_ascii_case(VIEW_COUNT)) {
                continue;
            }
            let value =
                representation::item_value(record, "INTEGER_REPRESENTATION_ITEM", &["INT_LITERAL"]);
            if let Some(value) = value.and_then(ValueExt::typed_number) {
                counts.insert(id, value);
            }
        }
        if counts.is_empty() {
            return;
        }
        let mut stated = BTreeMap::<Option<u64>, Vec<f64>>::new();
        let mut declared = BTreeMap::<DeclaredMeasureId, DeclaredMeasure>::new();
        for (property, relations) in representation::of_properties(exchange) {
            let definition = self
                .record(property)
                .and_then(|record| named_parameter(record, "PROPERTY_DEFINITION", 2))
                .and_then(ValueExt::reference);
            let representations = relations.iter().filter_map(|(_, id)| self.record((*id)?));
            for item in representations.filter_map(representation::items).flatten() {
                if let Some(count) = counts.get(&item) {
                    stated.entry(definition).or_default().push(*count);
                    if let Some(product_def) =
                        definition.and_then(|def_id| self.products.get(&def_id))
                    {
                        if let Some(whole) = cadmpeg_core::convert::truncate_f64_to_i64(*count)
                            .filter(|_| count.fract() == 0.0 && *count >= 0.0)
                            .and_then(|value| u64::try_from(value).ok())
                        {
                            let id = DeclaredMeasureId::from(crate::ids::data(
                                crate::ids::kind!("declared_measure"),
                                IdentityKey::from(property).dash(item),
                            ));
                            let measure = DeclaredMeasure::new(
                                id.clone(),
                                DeclaredTarget::Definition {
                                    definition: product_def.clone(),
                                },
                                DeclaredQuantity::Count {
                                    subject: CountSubject::Views,
                                    value: whole,
                                },
                            )
                            .with_basis(MeasureBasis::Validation)
                            .with_label(VIEW_COUNT);
                            declared.insert(id, measure);
                        }
                    }
                }
            }
        }
        if !declared.is_empty() {
            let existing: BTreeSet<DeclaredMeasureId> = ir
                .model
                .declared_measures
                .iter()
                .map(|m| m.id.clone())
                .collect();
            for (id, measure) in declared {
                if !existing.contains(&id) {
                    ir.model.declared_measures.push(measure);
                }
            }
            ir.model
                .declared_measures
                .sort_by(|left, right| left.id.cmp(&right.id));
        }
        if stated.is_empty() {
            return;
        }
        let read = self.saved;
        let agreed = stated
            .values()
            .map(|counts| {
                let first = counts.first().copied()?;
                counts.iter().all(|count| *count == first).then_some(first)
            })
            .sum::<Option<f64>>();
        let message = match agreed {
            Some(stated) if Some(stated) == f64_from_index(read) => return,
            Some(stated) => format!("the file states {stated} saved view(s) and holds {read}"),
            None => format!("the file states two numbers of saved views and holds {read}"),
        };
        self.losses
            .push(StepLossCode::ViewCountDiffers.note(message));
    }
}

impl Context<'_> {
    /// The dimensions that `annotations` depict, and the number of
    /// annotations that no one dimension stands for.
    fn name(&self, annotations: &BTreeSet<u64>) -> (BTreeSet<PmiId>, usize) {
        let mut dimensions = BTreeSet::new();
        let mut unnamed: usize = 0;
        for annotation in annotations {
            let id = pmi_id(*annotation);
            let depicted = self.depicted.get(id.as_str()).copied().unwrap_or_default();
            let named = depicted
                .iter()
                .filter(|semantic| self.dimensions.contains_key(semantic.as_str()));
            dimensions.extend(named.cloned());
            let stands = match depicted {
                [one] => self.dimensions.get(one.as_str()) == Some(&1),
                _ => false,
            };
            if !stands {
                unnamed = unnamed.checked_add(1).unwrap_or(unnamed);
            }
        }
        (dimensions, unnamed)
    }
}

impl Shown {
    fn targets(&self, dimensions: BTreeSet<PmiId>) -> Vec<InstanceTarget<PmiTarget>> {
        let products = self.products.iter().cloned();
        let occurrences = self.occurrences.iter().cloned();
        let bodies = self.bodies.iter().cloned();
        products
            .map(|product| PmiTarget::Product { product })
            .chain(occurrences.map(|occurrence| PmiTarget::Occurrence { occurrence }))
            .chain(bodies.map(|body| PmiTarget::Body { body }))
            .chain(
                dimensions
                    .into_iter()
                    .map(|annotation| PmiTarget::Annotation { annotation }),
            )
            .map(InstanceTarget::new)
            .collect()
    }
}

/// Whether a record is a draughting model that is read as a saved view.
pub(in crate::reader) fn is_saved_view(id: u64, exchange: &Exchange) -> bool {
    let Some(record) = exchange.records().get(id) else {
        return false;
    };
    if record.partial(MODEL).is_none() {
        return false;
    }
    let mut named = exchange
        .entities_any(&[VIEW, DEFAULT_VIEW])
        .filter_map(|(_, view)| view_attribute(view, 3)?.reference());
    let on_sheets = on_sheets(exchange);
    let is_own = |item: u64| {
        let item_record = exchange.records().get(item);
        !on_sheets.contains(&item) && item_record.is_some_and(is_camera)
    };
    let items = area(record, MODEL).and_then(|area| area.items);
    let items = items.unwrap_or_default().iter();
    let mut items = items.filter_map(ValueExt::reference);
    named.any(|model| model == id) || items.any(is_own)
}

fn on_sheets(exchange: &Exchange) -> BTreeSet<u64> {
    exchange
        .entities("CAMERA_USAGE")
        .filter_map(|(_, usage)| named_parameter(usage, "CAMERA_USAGE", 0)?.reference())
        .collect()
}

/// An attribute of a `MODEL_GEOMETRIC_VIEW`: name, description, item, and
/// representation.
fn view_attribute(record: &RawRecord, index: usize) -> Option<&Value> {
    if record.simple_name().is_some() {
        return record.parameter(index);
    }
    match index {
        0 | 1 => named_parameter(record, "CHARACTERIZED_OBJECT", index),
        _ => named_parameter(
            record,
            "CHARACTERIZED_ITEM_WITHIN_REPRESENTATION",
            index.checked_sub(2)?,
        ),
    }
}

fn is_camera(record: &RawRecord) -> bool {
    [
        "CAMERA_MODEL",
        "CAMERA_MODEL_D2",
        "CAMERA_MODEL_D3",
        "CAMERA_MODEL_D3_WITH_HLHSR",
        "CAMERA_MODEL_D3_MULTI_CLIPPING",
    ]
    .iter()
    .any(|name| record.partial(name).is_some())
}

fn is_placement(record: &RawRecord) -> bool {
    record.partial("AXIS2_PLACEMENT_3D").is_some()
}

fn styled(record: &RawRecord) -> Option<u64> {
    match record.simple_name() {
        Some("STYLED_ITEM" | "OVER_RIDING_STYLED_ITEM") => record.parameter(2),
        Some(_) => None,
        None => named_parameter(record, "STYLED_ITEM", 1),
    }?
    .reference()
}
