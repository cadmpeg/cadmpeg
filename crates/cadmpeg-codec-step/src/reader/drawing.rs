// SPDX-License-Identifier: Apache-2.0
//! STEP drawing sets, sheets, and views.
//!
//! A record this stage does not state in full stays unclaimed, and the
//! decode keeps it as a named opaque record.

use crate::ids::kind;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingId, DrawingSet, EdgeClass, Placed, SetSheet, Sheet,
    SheetSize, View, ViewDerivation,
};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, PositiveLength, PositiveReal};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};
use cadmpeg_ir::unknown::part::Cause;

use crate::ids;
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

use super::geometry::GeometryData;
use super::reference::references;
use super::{decode_text, named_parameter, representation, RecordExt, StageOutcome, ValueExt};

pub(super) mod curves;

/// The attributes a sheet revision or a view takes from `REPRESENTATION`.
struct Area<'a> {
    name: &'a Value,
    items: Option<&'a [Value]>,
    context: Option<u64>,
}

fn area<'a>(record: &'a RawRecord, entity: &str) -> Option<Area<'a>> {
    let parameters = record
        .partial(entity)
        .map(|partial| partial.parameters.as_slice())
        .filter(|parameters| parameters.len() >= 3)
        .or_else(|| representation::parameters(record).filter(|values| values.len() >= 3))?;
    Some(Area {
        name: parameters.first()?,
        items: parameters.get(1).and_then(ValueExt::list),
        context: parameters.get(2).and_then(ValueExt::reference),
    })
}

/// The record's identifier of the sheet revision: the last attribute of the
/// simple instance, or the own attribute of the complex one.
fn sheet_revision_value(record: &RawRecord) -> Option<&Value> {
    record
        .partial("DRAWING_SHEET_REVISION")
        .map(|partial| partial.parameters.as_slice())
        .and_then(|parameters| match parameters {
            [own] | [_, _, _, own, ..] => Some(own),
            _ => None,
        })
}

fn area_entity(record: &RawRecord) -> Option<&'static str> {
    ["DRAWING_SHEET_REVISION", "PRESENTATION_VIEW"]
        .into_iter()
        .find(|entity| record.partial(entity).is_some())
}

/// Whether the record becomes a drawing that states its own visibility.
pub(super) fn is_supported_invisibility_target(record: &RawRecord) -> bool {
    area_entity(record).is_some_and(|entity| is_readable(record, entity))
}

fn is_readable(record: &RawRecord, entity: &str) -> bool {
    area(record, entity).is_some()
        && (entity != "DRAWING_SHEET_REVISION" || sheet_revision_value(record).is_some())
}

/// A placement on a plane: its origin in millimetres and its x axis.
#[derive(Clone, Copy)]
struct Placement2 {
    origin: [f64; 2],
    x_axis: [f64; 2],
}

impl Placement2 {
    /// Whether these are the axes of the frame itself.
    fn is_frame(self) -> bool {
        self.origin == [0.0, 0.0] && self.x_axis == [1.0, 0.0]
    }
}

/// What later passes need of the drawings.
#[derive(Default)]
pub(super) struct Outcome {
    /// Mapped items whose claim by the product stage is withdrawn, because no
    /// drawing states where they are.
    pub(super) released: BTreeSet<u64>,
    /// The lower-left corner of each sheet in the coordinates of its items, in
    /// millimetres, where it is read.
    pub(super) corners: BTreeMap<u64, [f64; 2]>,
    /// The view and the curve in it that each annotation occurrence states.
    pub(super) strokes: BTreeMap<u64, (DrawingId, u32)>,
}

/// A relationship of a sheet to a view.
struct Related {
    id: u64,
    view: u64,
    /// Whether the relationship has a name or a description.
    states_more: bool,
}

struct Reader<'a> {
    exchange: &'a Exchange,
    geometry: &'a GeometryData,
    products: &'a BTreeMap<u64, ProductDefinitionId>,
    ctx: &'a DecodeContext<'a>,
    /// The annotations whose presentations state the drawing they are on.
    annotations: &'a BTreeSet<u64>,
    claims: HashSet<u64>,
    outcome: Outcome,
    losses: Vec<LossNote>,
    /// The products that each shape representation is the shape of.
    shapes: BTreeMap<u64, BTreeSet<ProductDefinitionId>>,
    hidden: BTreeSet<u64>,
    /// Each `PRESENTATION_SIZE` of a sheet revision or view and the box it
    /// names.
    sizes: BTreeMap<u64, Vec<(u64, Option<u64>)>>,
    /// The mapping origins of each representation.
    origins: BTreeSet<(u64, u64)>,
    /// The relationships of each sheet revision to a view.
    related: BTreeMap<u64, Vec<Related>>,
}

/// Decode the drawing structure.
pub(super) fn decode(
    exchange: &Exchange,
    geometry: &GeometryData,
    products: &BTreeMap<u64, ProductDefinitionId>,
    annotations: &BTreeSet<u64>,
    ir: &mut CadIr,
    ctx: &DecodeContext<'_>,
) -> Result<StageOutcome<Outcome>, CodecError> {
    let mut reader = Reader {
        exchange,
        geometry,
        products,
        ctx,
        annotations,
        claims: HashSet::new(),
        outcome: Outcome::default(),
        losses: Vec::new(),
        shapes: BTreeMap::new(),
        hidden: BTreeSet::new(),
        sizes: BTreeMap::new(),
        origins: BTreeSet::new(),
        related: BTreeMap::new(),
    };
    let has_areas = exchange
        .entities_any(&["DRAWING_SHEET_REVISION", "PRESENTATION_VIEW"])
        .next()
        .is_some();
    if has_areas {
        reader.shapes = reader.shape_representations();
        reader.hidden = reader.hidden_areas()?;
        reader.sizes = reader.sheet_sizes();
        reader.origins = reader.mapping_origins();
        reader.related = reader.related_views();
    }
    let mut drawings = Vec::new();
    for (id, record) in exchange.entities("PRESENTATION_VIEW") {
        if record.partial("PRESENTATION_VIEW").is_none() || !reader.readable(id, record) {
            continue;
        }
        drawings.push((record.span.start, reader.view(id, record)?));
    }
    for (id, record) in exchange.entities("DRAWING_SHEET_REVISION") {
        if record.partial("DRAWING_SHEET_REVISION").is_none() || !reader.readable(id, record) {
            continue;
        }
        drawings.push((record.span.start, reader.sheet(id, record)?));
    }
    for (offset, set) in reader.sets() {
        drawings.push((offset, set));
    }
    drawings.sort_by_key(|(offset, _)| *offset);
    ir.model
        .drawings
        .extend(drawings.into_iter().map(|(_, drawing)| drawing));
    Ok(StageOutcome {
        value: reader.outcome,
        claims: reader.claims,
        losses: reader.losses,
        notes: Vec::new(),
    })
}

impl<'a> Reader<'a> {
    fn record(&self, id: u64) -> Option<&'a RawRecord> {
        self.exchange.records().get(&id)
    }

    /// Whether the record states every attribute of its type. One that does
    /// not is given up.
    fn readable(&self, id: u64, record: &RawRecord) -> bool {
        let Some(entity) = area_entity(record) else {
            return false;
        };
        let readable = is_readable(record, entity);
        if !readable {
            self.too_few(id, entity);
        }
        readable
    }

    fn too_few(&self, id: u64, entity: &str) {
        self.exchange.lost().give_up(
            id,
            Cause::Unreadable,
            format!("STEP drawing record #{id} has too few {entity} parameters"),
        );
    }

    fn text(&mut self, id: u64, value: &Value, field: &str) -> Option<NonBlankString> {
        decode_text(
            self.exchange,
            value,
            &mut self.losses,
            id,
            field,
            StepLossCode::MetadataStringInvalid,
        )
        .and_then(NonBlankString::new)
    }

    fn name(&mut self, id: u64, value: &Value) -> Option<String> {
        self.text(id, value, "drawing name")
            .map(|name| name.as_str().to_owned())
    }

    /// Millimetres per length unit of a representation context.
    fn length_unit(&self, context: Option<u64>) -> Result<PositiveReal, CodecError> {
        let stated = match context {
            Some(context) => {
                super::geometry::context_unit_scales(context, self.exchange, self.ctx)?.0
            }
            None => None,
        };
        Ok(stated.unwrap_or_else(|| self.geometry.units.length([])))
    }

    /// Radians per plane-angle unit of a representation context.
    fn angle_unit(&self, context: Option<u64>) -> Result<PositiveReal, CodecError> {
        let stated = match context {
            Some(context) => {
                super::geometry::context_unit_scales(context, self.exchange, self.ctx)?.1
            }
            None => None,
        };
        Ok(stated.unwrap_or_else(|| self.geometry.units.angle([])))
    }

    /// The products of each shape representation: of the one that a
    /// `SHAPE_DEFINITION_REPRESENTATION` uses, and of those joined to it
    /// without a transformation.
    fn shape_representations(&self) -> BTreeMap<u64, BTreeSet<ProductDefinitionId>> {
        let related = representation::related(self.exchange);
        let mut shapes = BTreeMap::<u64, BTreeSet<ProductDefinitionId>>::new();
        for (_, record) in self.exchange.entities("SHAPE_DEFINITION_REPRESENTATION") {
            let parameter = |index: usize| {
                record
                    .partial("SHAPE_DEFINITION_REPRESENTATION")
                    .and_then(|partial| partial.parameters.get(index))
                    .and_then(ValueExt::reference)
            };
            if let (Some(shape), Some(representation)) = (parameter(0), parameter(1)) {
                if let Some(product) = self.products.get(&shape) {
                    for joined in representation::joined(representation, &related) {
                        shapes.entry(joined).or_default().insert(product.clone());
                    }
                }
            }
        }
        shapes
    }

    fn sheet_sizes(&self) -> BTreeMap<u64, Vec<(u64, Option<u64>)>> {
        let mut sizes = BTreeMap::<u64, Vec<(u64, Option<u64>)>>::new();
        for (size, record) in self.exchange.entities("PRESENTATION_SIZE") {
            let parameter = |index: usize| {
                record
                    .partial("PRESENTATION_SIZE")
                    .and_then(|partial| partial.parameters.get(index))
                    .and_then(ValueExt::reference)
            };
            let Some(unit) = parameter(0) else {
                continue;
            };
            let sheet = self
                .record(unit)
                .and_then(usage_parts)
                .map_or(unit, |(sheet, _, _)| sheet);
            sizes.entry(sheet).or_default().push((size, parameter(1)));
        }
        sizes
    }

    /// Each representation with an item that a map takes as its origin.
    fn mapping_origins(&self) -> BTreeSet<(u64, u64)> {
        let maps = self.exchange.entities("REPRESENTATION_MAP");
        maps.filter_map(|(_, record)| {
            let parameter = |index| named_parameter(record, "REPRESENTATION_MAP", index);
            Some((parameter(1)?.reference()?, parameter(0)?.reference()?))
        })
        .collect()
    }

    /// The views that a `REPRESENTATION_RELATIONSHIP` with no transformation
    /// relates to each sheet.
    fn related_views(&self) -> BTreeMap<u64, Vec<Related>> {
        let mut related = BTreeMap::<u64, Vec<Related>>::new();
        for (id, record) in self.exchange.entities("REPRESENTATION_RELATIONSHIP") {
            let parameter = |index| named_parameter(record, "REPRESENTATION_RELATIONSHIP", index);
            let reference = |index| parameter(index).and_then(ValueExt::reference);
            if let (Some(_), Some(sheet), Some(view)) =
                (record.simple_name(), reference(2), reference(3))
            {
                let states_more = ![0, 1].into_iter().all(|index| match parameter(index) {
                    Some(Value::String(text)) => text.is_empty(),
                    Some(Value::Omitted) | None => true,
                    Some(_) => false,
                });
                related.entry(sheet).or_default().push(Related {
                    id,
                    view,
                    states_more,
                });
            }
        }
        related
    }

    fn hidden_areas(&self) -> Result<BTreeSet<u64>, CodecError> {
        let mut hidden = BTreeSet::new();
        for (_, record) in self.exchange.entities("INVISIBILITY") {
            let Some(items) = record
                .partial("INVISIBILITY")
                .and_then(|partial| partial.parameters.first())
            else {
                continue;
            };
            for item in references(items, self.ctx) {
                hidden.insert(item?);
            }
        }
        Ok(hidden)
    }

    /// The drawing of one sheet revision or view, and a loss that names what
    /// the source lists in it and the drawing does not state.
    fn area_drawing(
        &mut self,
        id: u64,
        entity: &str,
        area: &Area<'_>,
        definition: DrawingDefinition,
        unstated: &[String],
    ) -> Drawing {
        if !unstated.is_empty() {
            self.losses
                .push(StepLossCode::DrawingFactUnstated.note(format!(
                    "STEP drawing #{id} {entity} does not state {}",
                    unstated.join(", ")
                )));
        }
        Drawing {
            name: self.name(id, area.name),
            visible: self.hidden.contains(&id).then_some(false),
            unstated: (!unstated.is_empty()).then_some(Unstated::Members),
            ..Drawing::new(drawing_id(id, entity), definition)
        }
    }

    fn view(&mut self, id: u64, record: &'a RawRecord) -> Result<Drawing, CodecError> {
        const ENTITY: &str = "PRESENTATION_VIEW";
        let Some(area) = area(record, ENTITY) else {
            return Err(CodecError::malformed("STEP view has no attributes"));
        };
        let Some(items) = area.items else {
            return Ok(self.area_drawing(id, ENTITY, &area, native(ENTITY), &[]));
        };
        let unit = self.length_unit(area.context)?;
        let mut unstated: Vec<_> = self
            .sizes
            .get(&id)
            .into_iter()
            .flatten()
            .map(|(size, _)| format!("size #{size}"))
            .collect();
        let mut cameras = Vec::new();
        let mut strokes = Vec::new();
        for item in items.iter().filter_map(ValueExt::reference) {
            if self.annotations.contains(&item) {
                continue;
            }
            let Some(record) = self.record(item) else {
                unstated.push(format!("item #{item}"));
                continue;
            };
            let axes = placement2(self.exchange, item, unit.get());
            if self.origins.contains(&(id, item)) || axes.is_some_and(Placement2::is_frame) {
                // The origin of the view's own map is where its listing puts
                // it, and the axes of the frame state no more than the frame.
            } else if is_camera_image(record) {
                cameras.push(item);
            } else if record.partial("ANNOTATION_CURVE_OCCURRENCE").is_some() {
                strokes.push(item);
            } else {
                if record.partial("MAPPED_ITEM").is_some() {
                    self.outcome.released.insert(item);
                }
                unstated.push(format!("item #{item}"));
            }
        }
        cameras.sort_unstable();
        strokes.sort_unstable();
        let mut view = View::default();
        match cameras.as_slice() {
            [] => {}
            [camera] => self.camera(*camera, unit, &mut view, &mut unstated)?,
            _ => unstated.extend(cameras.iter().map(|camera| format!("camera #{camera}"))),
        }
        let scale = view.scale.map_or(1.0, PositiveReal::get);
        let angle = self.angle_unit(area.context)?.get();
        // Without a scale the view frame is the sheet's, so the strokes are
        // stored at scale one.
        if view.scale.is_none() && !strokes.is_empty() && cameras.is_empty() {
            view.scale = Some(PositiveReal::ONE);
        }
        for stroke in strokes {
            let curve = (view.scale.is_some())
                .then(|| {
                    let unit = unit.get() / scale;
                    curves::stroke(self.exchange, stroke, unit, angle, &mut self.losses)
                })
                .flatten();
            match curve {
                Some((curve, sources)) => {
                    if let Ok(index) = u32::try_from(view.curves.len()) {
                        let view = drawing_id(id, ENTITY);
                        self.outcome.strokes.insert(stroke, (view, index));
                    }
                    view.curves.push(curve);
                    self.claims.extend(sources);
                }
                None => unstated.push(format!("curve #{stroke}")),
            }
        }
        self.claims.insert(id);
        Ok(self.area_drawing(
            id,
            ENTITY,
            &area,
            DrawingDefinition::View(Box::new(view)),
            &unstated,
        ))
    }

    /// The projection a camera image states. The camera records stay
    /// unclaimed: the extents of the window and of the image, and the front
    /// and back planes of the view volume, have no member.
    fn camera(
        &mut self,
        image: u64,
        unit: PositiveReal,
        view: &mut View,
        unstated: &mut Vec<String>,
    ) -> Result<(), CodecError> {
        let Some(camera) = Camera::read(self.exchange, image) else {
            unstated.push(format!("camera #{image}"));
            return Ok(());
        };
        let shown = self.record(camera.representation);
        let model_unit =
            self.length_unit(shown.and_then(super::geometry::representation_context))?;
        match self.shapes.get(&camera.representation) {
            Some(products) => view.shows.extend(products.iter().map(|product| {
                InstanceTarget::new(PmiTarget::Product {
                    product: product.clone(),
                })
            })),
            None => unstated.push(format!("shown representation #{}", camera.representation)),
        }
        view.scale = camera
            .scale()
            .and_then(|ratio| PositiveReal::new(ratio * unit.get() / model_unit.get()));
        if view.scale.is_none() {
            unstated.push(format!("camera scale #{image}"));
        }
        let Some(projection) = camera.projection else {
            return Ok(());
        };
        let centres = camera
            .window
            .and_then(|window| self.box_centre(window, model_unit))
            .zip(self.box_centre(camera.image, unit));
        self.frame(&projection, model_unit, centres, view, unstated);
        if projection.removes_hidden {
            view.edge_classes = [
                EdgeClass::HiddenHard,
                EdgeClass::HiddenSmooth,
                EdgeClass::HiddenSeam,
                EdgeClass::HiddenIso,
            ]
            .into_iter()
            .map(|class| (class, false))
            .collect();
        }
        match projection.clipping.as_slice() {
            [] => {}
            clipping => view.derivation = Some(self.section(clipping, unstated)),
        }
        Ok(())
    }

    /// The frame and the eye of a three-dimensional camera. `centres` are
    /// the centre of its window in the view reference system and of its image
    /// in the view, where the boxes are parallel to the axes there.
    fn frame(
        &self,
        projection: &Projection,
        unit: PositiveReal,
        centres: Option<([f64; 2], [f64; 2])>,
        view: &mut View,
        unstated: &mut Vec<String>,
    ) {
        const RELATIVE_TOLERANCE: f64 = 1.0e-6;
        let camera = || format!("camera #{}", projection.model);
        let eye = projection
            .eye
            .and_then(|eye| self.geometry.points.get(&eye))
            .map(|eye| eye.get());
        let plane = projection.plane.map(|plane| plane * unit.get());
        // The eye lies in front of the plane or behind it, so the z axis
        // points to the viewer or away from them. The y axis is up.
        let from_plane = eye.zip(plane).and_then(|(eye, plane)| {
            let distance = eye.z - plane;
            let least = RELATIVE_TOLERANCE * eye.z.abs().max(plane.abs());
            (distance.abs() > least).then_some(distance)
        });
        let (Some((at, z_axis, x_axis)), Some(eye), Some(plane), Some(from_plane)) = (
            self.geometry.placements.get(&projection.system),
            eye,
            plane,
            from_plane,
        ) else {
            unstated.push(camera());
            return;
        };
        let side = from_plane.signum();
        let (z, x) = (*z_axis.as_raw(), *x_axis.as_raw());
        let turned =
            |axis: Vector3| NonzeroVector::new([axis.x * side, axis.y * side, axis.z * side]);
        view.direction = turned(z);
        let Some((window, image)) = centres else {
            unstated.push(camera());
            return;
        };
        view.x_direction = turned(x);
        // The image's centre shows the window's.
        let stated = view.scale.filter(|_| !projection.origin_assumed);
        view.origin = stated.and_then(|scale| {
            let (y, at) = (z.cross(x), at.get());
            let across = window[0] - side * image[0] / scale.get();
            let up = window[1] - image[1] / scale.get();
            FinitePoint3::new(Point3::new(
                at.x + across * x.x + up * y.x + plane * z.x,
                at.y + across * x.y + up * y.y + plane * z.y,
                at.z + across * x.z + up * y.z + plane * z.z,
            ))
        });
        let near = |left: [f64; 2], right: [f64; 2]| {
            let offset = (left[0] - right[0]).portable_hypot(left[1] - right[1]);
            offset <= RELATIVE_TOLERANCE * from_plane.abs()
        };
        let centred = near([eye.x, eye.y], window);
        if projection.central && centred && near(image, [0.0; 2]) {
            view.perspective = PositiveLength::new(from_plane.abs());
        } else if projection.central || !centred {
            unstated.push(format!("projection point of camera #{}", projection.model));
        }
    }

    /// The centre of a box in millimetres, where it is parallel to the axes
    /// of the frame it lies in.
    fn box_centre(&self, planar: PlanarBox, unit: PositiveReal) -> Option<[f64; 2]> {
        let corner = match self.geometry.placements.get(&planar.placement) {
            Some((at, z_axis, x_axis)) => {
                let (at, z, x) = (at.get(), z_axis.as_raw(), x_axis.as_raw());
                (is_first_axis([z.z, z.x.portable_hypot(z.y)])
                    && is_first_axis([x.x, x.y.portable_hypot(x.z)]))
                .then_some([at.x, at.y])?
            }
            None => {
                let placement = placement2(self.exchange, planar.placement, unit.get())?;
                is_first_axis(placement.x_axis).then_some(placement.origin)?
            }
        };
        Some([
            corner[0] + planar.width * unit.get() / 2.0,
            corner[1] + planar.height * unit.get() / 2.0,
        ])
    }

    /// A section by the one plane that clips the model. The clipping keeps
    /// the side the record's normal points to.
    fn section(&self, clipping: &[u64], unstated: &mut Vec<String>) -> ViewDerivation {
        let plane = match clipping {
            [plane] => self
                .record(*plane)
                .and_then(|record| record.partial("PLANE"))
                .and_then(|partial| partial.parameters.get(1))
                .and_then(ValueExt::reference)
                .and_then(|placement| self.geometry.placements.get(&placement))
                .and_then(|(origin, kept, _)| {
                    let kept = kept.as_raw();
                    let removed = NonzeroVector::new([-kept.x, -kept.y, -kept.z])?;
                    Some((*origin, removed))
                }),
            _ => None,
        };
        if plane.is_none() {
            unstated.extend(clipping.iter().map(|id| format!("clipping #{id}")));
        }
        ViewDerivation::Section {
            of: None,
            mark: None,
            origin: plane.map(|(origin, _)| origin),
            normal: plane.map(|(_, normal)| normal),
        }
    }

    fn sheet(&mut self, id: u64, record: &'a RawRecord) -> Result<Drawing, CodecError> {
        const ENTITY: &str = "DRAWING_SHEET_REVISION";
        let Some(area) = area(record, ENTITY) else {
            return Err(CodecError::malformed("STEP sheet has no attributes"));
        };
        let Some(items) = area.items else {
            return Ok(self.area_drawing(id, ENTITY, &area, native(ENTITY), &[]));
        };
        let unit = self.length_unit(area.context)?;
        let mut unstated = Vec::new();
        let size = self.sheet_size(id, unit, &mut unstated);
        // Positions are from the sheet's lower-left corner: the area's origin
        // where no size is assigned, and unread where an assigned size is.
        let corner = match size {
            Some((_, corner)) => Some(corner),
            None => (!self.sizes.contains_key(&id)).then_some([0.0; 2]),
        };
        self.outcome
            .corners
            .extend(corner.map(|corner| (id, corner)));
        let mut placed = Vec::new();
        let boxes = self.sizes.get(&id).into_iter().flatten();
        let boxes = boxes.filter_map(|(_, size)| *size).collect::<BTreeSet<_>>();
        for item in items.iter().filter_map(ValueExt::reference) {
            if self.annotations.contains(&item) || size.is_some() && boxes.contains(&item) {
                continue;
            }
            if let Some(view) = self.view_id(item) {
                placed.push((
                    item,
                    Placed {
                        drawing: view,
                        position: None,
                        rotation: None,
                    },
                ));
                continue;
            }
            match self.placed_view(item, unit, corner)? {
                Some(listed) => {
                    if listed.position.is_none() {
                        self.outcome.released.insert(item);
                        unstated.push(format!("position of item #{item}"));
                    } else {
                        self.claims.insert(item);
                    }
                    placed.push((item, listed));
                }
                None => {
                    let mapped = self
                        .record(item)
                        .and_then(|item| item.partial("MAPPED_ITEM"));
                    if mapped.is_some() {
                        self.outcome.released.insert(item);
                    }
                    unstated.push(format!("item #{item}"));
                }
            }
        }
        let mut listed = placed
            .iter()
            .map(|(_, placed)| placed.drawing.clone())
            .collect::<BTreeSet<_>>();
        for related in self.related.get(&id).into_iter().flatten() {
            let Some(drawing) = self.view_id(related.view) else {
                continue;
            };
            if !related.states_more {
                self.claims.insert(related.id);
            }
            if listed.insert(drawing.clone()) {
                placed.push((
                    related.id,
                    Placed {
                        drawing,
                        position: None,
                        rotation: None,
                    },
                ));
            }
        }
        placed.sort_by(|(left_item, left), (right_item, right)| {
            (&left.drawing, left_item).cmp(&(&right.drawing, right_item))
        });
        let revision = sheet_revision_value(record)
            .and_then(|value| self.text(id, value, "drawing sheet revision"));
        self.claims.insert(id);
        let sheet = Sheet {
            revision,
            size: size.map(|(size, _)| size),
            items: placed.into_iter().map(|(_, placed)| placed).collect(),
            ..Sheet::default()
        };
        Ok(self.area_drawing(
            id,
            ENTITY,
            &area,
            DrawingDefinition::Sheet(sheet),
            &unstated,
        ))
    }

    /// The drawing of a readable `PRESENTATION_VIEW`.
    fn view_id(&self, id: u64) -> Option<DrawingId> {
        let record = self.record(id)?;
        (record.partial("PRESENTATION_VIEW").is_some() && is_readable(record, "PRESENTATION_VIEW"))
            .then(|| drawing_id(id, "PRESENTATION_VIEW"))
    }

    /// A mapped view and where the mapping puts it on the sheet.
    fn placed_view(
        &self,
        item: u64,
        unit: PositiveReal,
        corner: Option<[f64; 2]>,
    ) -> Result<Option<Placed>, CodecError> {
        let parameter = |id: u64, entity: &str, index: usize| {
            self.record(id)
                .and_then(|record| record.partial(entity))
                .and_then(|partial| partial.parameters.get(index))
                .and_then(ValueExt::reference)
        };
        let Some(map) = parameter(item, "MAPPED_ITEM", 1) else {
            return Ok(None);
        };
        let Some(view) = parameter(map, "REPRESENTATION_MAP", 1) else {
            return Ok(None);
        };
        let Some(drawing) = self.view_id(view) else {
            return Ok(None);
        };
        let context = self
            .record(view)
            .and_then(|record| area(record, "PRESENTATION_VIEW"))
            .and_then(|area| area.context);
        let view_unit = self.length_unit(context)?;
        let origin = parameter(map, "REPRESENTATION_MAP", 0)
            .and_then(|id| placement2(self.exchange, id, view_unit.get()));
        let target = parameter(item, "MAPPED_ITEM", 2)
            .and_then(|id| placement2(self.exchange, id, unit.get()));
        let (position, rotation) = match origin.zip(target).zip(corner) {
            Some(((origin, target), corner)) => {
                let [tx, ty] = target.x_axis;
                let [ox, oy] = origin.x_axis;
                // The rotation that carries the origin's x axis onto the
                // target's, and the view's own origin under the mapping.
                let (cos, sin) = (tx * ox + ty * oy, ty * ox - tx * oy);
                let [x, y] = origin.origin;
                let position = FiniteVector::new([
                    target.origin[0] - (cos * x - sin * y) - corner[0],
                    target.origin[1] - (sin * x + cos * y) - corner[1],
                ]);
                (position, Angle::new(curves::atan2(sin, cos)))
            }
            None => (None, None),
        };
        Ok(Some(Placed {
            drawing,
            rotation: rotation.filter(|_| position.is_some()),
            position,
        }))
    }

    /// The size a `PRESENTATION_SIZE` assigns to the sheet, or to one use of
    /// it, and the box's lower-left corner in the area's millimetres.
    fn sheet_size(
        &mut self,
        id: u64,
        unit: PositiveReal,
        unstated: &mut Vec<String>,
    ) -> Option<(SheetSize, [f64; 2])> {
        let assigned = self.sizes.get(&id)?.clone();
        let read: Vec<_> = assigned
            .iter()
            .filter_map(|&(size, extent)| {
                let planar = PlanarBox::read(self.exchange, extent?)?;
                let placement = placement2(self.exchange, planar.placement, unit.get())?;
                let size_mm = SheetSize {
                    width: PositiveLength::new(planar.width * unit.get())?,
                    height: PositiveLength::new(planar.height * unit.get())?,
                };
                is_first_axis(placement.x_axis).then_some((size, size_mm, placement.origin))
            })
            .collect();
        let first = read.first().copied();
        let agreed = read.len() == assigned.len()
            && read
                .iter()
                .all(|read| first.is_some_and(|first| (read.1, read.2) == (first.1, first.2)));
        if !agreed {
            unstated.extend(assigned.iter().map(|(size, _)| format!("size #{size}")));
            return None;
        }
        let (_, size, corner) = first?;
        for (assignment, _) in assigned {
            self.claims.insert(assignment);
        }
        Some((size, corner))
    }

    /// One set per drawing revision, and one per definition that has none.
    fn sets(&mut self) -> Vec<(usize, Drawing)> {
        let mut sheets = BTreeMap::<u64, Vec<(u64, u64, &'a Value)>>::new();
        for (usage, record) in self.exchange.entities("DRAWING_SHEET_REVISION_USAGE") {
            match usage_parts(record) {
                Some((sheet, revision, number)) => {
                    sheets
                        .entry(revision)
                        .or_default()
                        .push((usage, sheet, number));
                }
                None => self.too_few(usage, "DRAWING_SHEET_REVISION_USAGE"),
            }
        }
        let mut definitions = BTreeMap::new();
        for (id, record) in self.exchange.entities("DRAWING_DEFINITION") {
            match record
                .partial("DRAWING_DEFINITION")
                .map(|partial| partial.parameters.as_slice())
            {
                Some([number, drawing_type, ..]) => {
                    let set = DrawingSet {
                        number: self.text(id, number, "drawing number"),
                        drawing_type: self.text(id, drawing_type, "drawing type"),
                        ..DrawingSet::default()
                    };
                    self.claims.insert(id);
                    definitions.insert(id, (record.span.start, set, false));
                }
                Some(_) => self.too_few(id, "DRAWING_DEFINITION"),
                None => {}
            }
        }
        let mut sets = Vec::new();
        for (id, record) in self.exchange.entities("DRAWING_REVISION") {
            let parameters = record
                .partial("DRAWING_REVISION")
                .map(|partial| partial.parameters.as_slice());
            let Some([revision, definition, intended_scale, ..]) = parameters else {
                if parameters.is_some() {
                    self.too_few(id, "DRAWING_REVISION");
                }
                continue;
            };
            let mut unstated = Vec::new();
            let stated = definition
                .reference()
                .and_then(|definition| definitions.get_mut(&definition));
            let mut set = match stated {
                Some((_, set, used)) => {
                    *used = true;
                    set.clone()
                }
                None => {
                    unstated.push("its drawing definition".to_owned());
                    DrawingSet::default()
                }
            };
            set.revision = self.text(id, revision, "drawing revision");
            set.intended_scale = self.text(id, intended_scale, "drawing intended scale");
            for (usage, sheet, number) in sheets.remove(&id).unwrap_or_default() {
                let readable = self
                    .record(sheet)
                    .filter(|record| record.partial("DRAWING_SHEET_REVISION").is_some())
                    .is_some_and(|record| is_readable(record, "DRAWING_SHEET_REVISION"));
                if !readable {
                    unstated.push(format!("sheet #{sheet}"));
                    continue;
                }
                set.sheets.push(SetSheet {
                    sheet: drawing_id(sheet, "DRAWING_SHEET_REVISION"),
                    number: self.text(usage, number, "drawing sheet number"),
                });
                self.claims.insert(usage);
            }
            let key = |sheet: &SetSheet| (sheet.sheet.clone(), sheet.number.clone());
            set.sheets.sort_by_key(key);
            if !unstated.is_empty() {
                self.losses
                    .push(StepLossCode::DrawingFactUnstated.note(format!(
                        "STEP drawing #{id} DRAWING_REVISION does not state {}",
                        unstated.join(", ")
                    )));
            }
            self.claims.insert(id);
            sets.push((
                record.span.start,
                Drawing {
                    unstated: (!unstated.is_empty()).then_some(Unstated::Members),
                    ..Drawing::new(
                        drawing_id(id, "DRAWING_REVISION"),
                        DrawingDefinition::Set(set),
                    )
                },
            ));
        }
        for (id, (offset, set, used)) in definitions {
            if !used {
                sets.push((
                    offset,
                    Drawing::new(
                        drawing_id(id, "DRAWING_DEFINITION"),
                        DrawingDefinition::Set(set),
                    ),
                ));
            }
        }
        sets
    }
}

/// Sheet, drawing revision, and sheet number of a sheet's use in a set.
fn usage_parts(record: &RawRecord) -> Option<(u64, u64, &Value)> {
    let partial = record.partial("DRAWING_SHEET_REVISION_USAGE")?;
    match partial.parameters.as_slice() {
        [area, set, number, ..] => Some((area.reference()?, set.reference()?, number)),
        _ => None,
    }
}

fn drawing_id(id: u64, entity: &str) -> DrawingId {
    let kind = match entity {
        "DRAWING_DEFINITION" => kind!("drawing_definition"),
        "DRAWING_REVISION" => kind!("drawing_revision"),
        "DRAWING_SHEET_REVISION" => kind!("drawing_sheet_revision"),
        _ => kind!("presentation_view"),
    };
    DrawingId::from(ids::drawing(kind, id))
}

fn native(entity: &str) -> DrawingDefinition {
    DrawingDefinition::Native {
        native_type: NonBlankString::new(entity),
    }
}

fn is_camera_image(record: &RawRecord) -> bool {
    [
        "CAMERA_IMAGE",
        "CAMERA_IMAGE_2D_WITH_SCALE",
        "CAMERA_IMAGE_3D_WITH_SCALE",
    ]
    .iter()
    .any(|name| record.partial(name).is_some())
}

/// A camera image: the window of the camera and the box the image fills.
struct Camera {
    representation: u64,
    window: Option<PlanarBox>,
    image: PlanarBox,
    projection: Option<Projection>,
}

/// The projection of a three-dimensional camera.
struct Projection {
    model: u64,
    system: u64,
    /// Whether the name of the camera says that its writer made up the model
    /// point at the origin of the view.
    origin_assumed: bool,
    central: bool,
    eye: Option<u64>,
    plane: Option<f64>,
    removes_hidden: bool,
    clipping: Vec<u64>,
}

impl Camera {
    fn read(exchange: &Exchange, image: u64) -> Option<Self> {
        let reference = |id: u64, entity: &str, index: usize| {
            let record = exchange.records().get(&id)?;
            named_parameter(record, entity, index)?.reference()
        };
        let simple = exchange.records().get(&image)?.simple_name().is_some();
        let (usage, image) = if simple {
            let item = exchange.records().get(&image)?;
            let reference = |index| item.parameter(index)?.reference();
            (reference(1)?, reference(2)?)
        } else {
            (
                reference(image, "MAPPED_ITEM", 0)?,
                reference(image, "MAPPED_ITEM", 1)?,
            )
        };
        let image = PlanarBox::read(exchange, image)?;
        let model = reference(usage, "CAMERA_USAGE", 0)?;
        let representation = reference(usage, "CAMERA_USAGE", 1)?;
        let window = |id: u64| PlanarBox::read(exchange, id);
        if let Some(extent) = reference(model, "CAMERA_MODEL_D2", 1) {
            return Some(Self {
                representation,
                window: window(extent),
                image,
                projection: None,
            });
        }
        let model_record = exchange.records().get(&model)?;
        let simple = model_record.simple_name();
        let own = |entity: &str, index: usize| match simple {
            Some(name) => model_record.parameter(index).filter(|_| name == entity),
            None => named_parameter(model_record, entity, index - 3),
        };
        let removal = own("CAMERA_MODEL_D3_WITH_HLHSR", 3);
        let clipping = own("CAMERA_MODEL_D3_MULTI_CLIPPING", 3);
        let (system, volume) = match simple {
            Some(
                "CAMERA_MODEL_D3" | "CAMERA_MODEL_D3_WITH_HLHSR" | "CAMERA_MODEL_D3_MULTI_CLIPPING",
            ) => (model_record.parameter(1)?, model_record.parameter(2)?),
            Some(_) => return None,
            None => {
                let parameter = |index| named_parameter(model_record, "CAMERA_MODEL_D3", index);
                (parameter(0)?, parameter(1)?)
            }
        };
        let volume = exchange.records().get(&volume.reference()?)?;
        if volume.simple_name() != Some("VIEW_VOLUME") {
            return None;
        }
        let volume = volume.parameters();
        Some(Self {
            representation,
            window: window(volume.get(8)?.reference()?),
            image,
            projection: Some(Projection {
                model,
                origin_assumed: matches!(
                    match simple {
                        Some(_) => model_record.parameter(0),
                        None => named_parameter(model_record, "REPRESENTATION_ITEM", 0),
                    },
                    Some(Value::String(name)) if name.as_slice() == b"origin assumed"
                ),
                system: system.reference()?,
                central: volume.first()?.enumeration() == Some("CENTRAL"),
                eye: volume.get(1)?.reference(),
                plane: volume.get(2)?.typed_number(),
                removes_hidden: removal.and_then(ValueExt::logical) == Some(true),
                clipping: clipping
                    .and_then(ValueExt::list)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(ValueExt::reference)
                    .collect(),
            }),
        })
    }

    /// Image length over window length, where both extents agree on it.
    fn scale(&self) -> Option<f64> {
        const RELATIVE_TOLERANCE: f64 = 1.0e-6;
        let window = self.window?;
        let across = self.image.width / window.width;
        let up = self.image.height / window.height;
        ((across - up).abs() <= RELATIVE_TOLERANCE * across.abs()).then_some(across)
    }
}

/// Extents and placement of a `PLANAR_BOX`, in its own units.
#[derive(Clone, Copy)]
struct PlanarBox {
    width: f64,
    height: f64,
    placement: u64,
}

impl PlanarBox {
    fn read(exchange: &Exchange, id: u64) -> Option<Self> {
        let partial = exchange.records().get(&id)?.partial("PLANAR_BOX")?;
        match partial.parameters.as_slice() {
            [_, width, height, placement, ..] => Some(Self {
                width: width.typed_number()?,
                height: height.typed_number()?,
                placement: placement.reference()?,
            }),
            _ => None,
        }
    }
}

/// Whether a unit direction is the first axis of its frame, up to rounding.
fn is_first_axis([along, off]: [f64; 2]) -> bool {
    const TOLERANCE: f64 = 1.0e-9;
    along > 0.0 && off.abs() <= TOLERANCE
}

/// An `AXIS2_PLACEMENT_2D` with its origin scaled by `unit`.
fn placement2(exchange: &Exchange, id: u64, unit: f64) -> Option<Placement2> {
    let partial = exchange.records().get(&id)?.partial("AXIS2_PLACEMENT_2D")?;
    let origin = curves::point(exchange, partial.parameters.get(1)?.reference()?, unit)?;
    let x_axis = match partial.parameters.get(2) {
        Some(Value::Omitted) | None => [1.0, 0.0],
        Some(value) => curves::direction(exchange, value.reference()?)?,
    };
    Some(Placement2 { origin, x_axis })
}

#[cfg(test)]
mod tests;
