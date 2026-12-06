// SPDX-License-Identifier: Apache-2.0
//! Drawing sets, sheets and views.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::drawings::{
    Drawing, DrawingDefinition, DrawingId, DrawingSet, Placed, ScaleFrom, Sheet, SheetSize,
    Template, View,
};
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{Angle, PositiveReal};
use cadmpeg_ir::validate::PmiContexts;
use cadmpeg_ir::CadIr;

use super::pmi::{listed, literal, occurrence};
use super::Builder;
use crate::geometry;
use crate::loss::StepLossCode;
use crate::options::StepSchema;
use crate::writer::{refs, string, Emitter, Ref};

mod camera;
mod curves;
mod extent;

use extent::Extents;

/// The drawings that are written and where each frame is in the file.
#[derive(Default)]
pub(super) struct Plan<'a> {
    sets: Vec<(&'a Drawing, &'a DrawingSet)>,
    sheets: Vec<PlannedSheet<'a>>,
    views: BTreeMap<&'a str, PlannedView<'a>>,
    /// The frame of each sheet, view, group and clip. `None` is a frame that is
    /// at more than one place or at none.
    frames: BTreeMap<&'a str, Option<Frame<'a>>>,
    charges: Charges<'a>,
}

struct PlannedSheet<'a> {
    drawing: &'a Drawing,
    sheet: &'a Sheet,
    size: SheetSize,
    template: Option<&'a Drawing>,
    listings: Vec<Listing<'a>>,
}

struct PlannedView<'a> {
    drawing: &'a Drawing,
    view: &'a View,
    scale: Option<PositiveReal>,
    /// What the group that lists the view shows.
    group: &'a [InstanceTarget<PmiTarget>],
}

/// One place of a view on a sheet.
struct Listing<'a> {
    view: &'a str,
    position: Option<[f64; 2]>,
    rotation: Option<f64>,
}

/// A frame in the coordinates of the items of a sheet or a view.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Frame<'a> {
    area: &'a str,
    origin: [f64; 2],
    turn: f64,
}

impl Frame<'_> {
    /// The point `at` and the rotation `rotation` of the frame in the area.
    pub(super) fn place(&self, at: [f64; 2], rotation: Option<Angle>) -> ([f64; 2], Option<f64>) {
        let [x, y] = turned(at, self.turn);
        let rotation = match rotation {
            Some(rotation) => Some(rotation.get() + self.turn),
            None => (self.turn != 0.0).then_some(self.turn),
        };
        ([self.origin[0] + x, self.origin[1] + y], rotation)
    }
}

/// A presentation that is written as an item of a sheet or a view.
pub(super) struct Placement<'a> {
    pub(super) area: &'a str,
    pub(super) item: Ref,
    pub(super) definitions: Vec<Ref>,
    pub(super) annotation: &'a str,
}

fn turned([x, y]: [f64; 2], turn: f64) -> [f64; 2] {
    let (sin, cos) = turn.portable_sin_cos();
    [cos * x - sin * y, sin * x + cos * y]
}

/// Where a list of placed items is on its sheet, and what a view in it takes
/// from the group and the sheet that list it.
#[derive(Clone, Copy)]
struct Base<'a> {
    position: Option<[f64; 2]>,
    rotation: Option<f64>,
    sheet_scale: Option<PositiveReal>,
    scale: Option<PositiveReal>,
    scale_from: Option<ScaleFrom>,
    shows: &'a [InstanceTarget<PmiTarget>],
}

impl Base<'_> {
    /// The scale in force for `view`.
    fn scale_of(&self, view: &View) -> Option<PositiveReal> {
        let from_sheet = [view.scale_from, self.scale_from].contains(&Some(ScaleFrom::Sheet));
        let sheet = self.sheet_scale.filter(|_| from_sheet);
        view.scale.or(self.scale).or(sheet)
    }
}

/// The drawings that the writer drops or reduces, by what is lost.
#[derive(Default)]
struct Charges<'a> {
    by_code: BTreeMap<(StepLossCode, &'static str), BTreeSet<&'a str>>,
}

impl<'a> Charges<'a> {
    fn not_written(&mut self, drawing: &'a Drawing, why: &'static str) {
        self.add(
            StepLossCode::DrawingPresentationRecordsOmitted,
            drawing,
            why,
        );
    }

    fn reduced(&mut self, drawing: &'a Drawing, what: &'static str) {
        self.add(StepLossCode::DrawingReduced, drawing, what);
    }

    fn assumed(&mut self, drawing: &'a Drawing, what: &'static str) {
        self.add(StepLossCode::DrawingCameraAssumed, drawing, what);
    }

    fn add(&mut self, code: StepLossCode, drawing: &'a Drawing, what: &'static str) {
        let ids = self.by_code.entry((code, what)).or_default();
        ids.insert(drawing.id.as_str());
    }

    fn notes(&self) -> Vec<(StepLossCode, String)> {
        let notes = self.by_code.iter().map(|((code, what), ids)| {
            let verb = match code {
                StepLossCode::DrawingReduced => "were written to STEP without",
                StepLossCode::DrawingCameraAssumed => "were written to STEP with an assumed",
                _ => "were not written to STEP;",
            };
            let message = format!(
                "{} drawing(s) {verb} {what}: {}",
                ids.len(),
                listed(ids.iter().copied())
            );
            (*code, message)
        });
        notes.collect()
    }
}

impl<'a> Plan<'a> {
    pub(super) fn of(ir: &'a CadIr, schema: StepSchema) -> Self {
        let mut plan = Self::default();
        let drawings = &ir.model.drawings;
        // The flat texts and their links are PMI, and no camera can satisfy the
        // rules of the older schemas.
        if !schema.supports_semantic_pmi() {
            for drawing in drawings {
                plan.charges
                    .not_written(drawing, "drawings are written to AP242 only");
            }
            return plan;
        }
        let by_id = drawings
            .iter()
            .map(|drawing| (&drawing.id, drawing))
            .collect::<BTreeMap<_, _>>();
        for drawing in drawings {
            let sheet = match &drawing.definition {
                DrawingDefinition::Sheet(sheet) => sheet,
                DrawingDefinition::Set(set) => {
                    plan.sets.push((drawing, set));
                    continue;
                }
                _ => continue,
            };
            let template = sheet
                .template
                .as_ref()
                .and_then(|id| by_id.get(id).copied());
            let size = sheet.size.or_else(|| match &template?.definition {
                DrawingDefinition::Template(template) => template.size,
                _ => None,
            });
            let Some(size) = size else {
                let why = "a sheet states no size, and STEP requires one";
                plan.charges.not_written(drawing, why);
                continue;
            };
            let id = drawing.id.as_str();
            plan.frame(
                id,
                Some(Frame {
                    area: id,
                    origin: [0.0; 2],
                    turn: 0.0,
                }),
            );
            let mut listings = Vec::new();
            let base = Base {
                position: Some([0.0; 2]),
                rotation: None,
                sheet_scale: sheet.scale,
                scale: None,
                scale_from: None,
                shows: &[],
            };
            plan.flatten(
                drawing,
                &sheet.items,
                base,
                &by_id,
                &mut Vec::new(),
                &mut listings,
            );
            plan.sheets.push(PlannedSheet {
                drawing,
                sheet,
                size,
                template,
                listings,
            });
        }
        for drawing in drawings {
            plan.charge(drawing);
        }
        plan
    }

    /// The place of a point of `on` in the items of a sheet or a view that is
    /// written.
    pub(super) fn place(
        &self,
        on: &DrawingId,
        at: [f64; 2],
        rotation: Option<Angle>,
    ) -> Option<(&'a str, [f64; 2], Option<f64>)> {
        let frame = (*self.frames.get(on.as_str())?)?;
        let (at, rotation) = frame.place(at, rotation);
        Some((frame.area, at, rotation))
    }

    fn frame(&mut self, id: &'a str, frame: Option<Frame<'a>>) {
        self.frames
            .entry(id)
            .and_modify(|known| {
                if *known != frame {
                    *known = None;
                }
            })
            .or_insert(frame);
    }

    fn flatten(
        &mut self,
        sheet: &'a Drawing,
        items: &'a [Placed],
        base: Base<'a>,
        by_id: &BTreeMap<&'a DrawingId, &'a Drawing>,
        path: &mut Vec<&'a DrawingId>,
        listings: &mut Vec<Listing<'a>>,
    ) {
        for placed in items {
            let Some(drawing) = by_id.get(&placed.drawing).copied() else {
                continue;
            };
            let id = drawing.id.as_str();
            let position = base.position.zip(placed.position).map(|(base_at, at)| {
                let [x, y] = turned(*at.as_raw(), base.rotation.unwrap_or(0.0));
                [base_at[0] + x, base_at[1] + y]
            });
            let own = placed.rotation.map(Angle::get);
            let rotation = match (base.rotation, own) {
                (Some(base), Some(own)) => Some(base + own),
                (base, own) => base.or(own),
            };
            let inner = Base {
                position,
                rotation,
                ..base
            };
            let (items, base) = match &drawing.definition {
                DrawingDefinition::View(view) => {
                    let scale = base.scale_of(view);
                    let planned = self.views.entry(id).or_insert(PlannedView {
                        drawing,
                        view,
                        scale,
                        group: base.shows,
                    });
                    if planned.scale != scale {
                        let what = "its scale where it is listed again";
                        self.charges.reduced(drawing, what);
                    }
                    self.frame(
                        id,
                        Some(Frame {
                            area: id,
                            origin: [0.0; 2],
                            turn: -own.unwrap_or(0.0),
                        }),
                    );
                    listings.push(Listing {
                        view: id,
                        position,
                        rotation,
                    });
                    continue;
                }
                DrawingDefinition::ProjectionGroup(group) => (
                    &group.items,
                    Base {
                        scale: group.scale,
                        scale_from: group.scale_from,
                        shows: &group.shows,
                        ..inner
                    },
                ),
                DrawingDefinition::Clip(clip) => (&clip.items, inner),
                _ => {
                    let what = "an item that is a drawing record of unread kind";
                    self.charges.reduced(sheet, what);
                    continue;
                }
            };
            if path.contains(&&drawing.id) {
                continue;
            }
            self.frame(
                id,
                position.map(|origin| Frame {
                    area: sheet.id.as_str(),
                    origin,
                    turn: rotation.unwrap_or(0.0),
                }),
            );
            path.push(&drawing.id);
            self.flatten(sheet, items, base, by_id, path, listings);
            path.pop();
        }
    }

    fn charge(&mut self, drawing: &'a Drawing) {
        let id = drawing.id.as_str();
        match &drawing.definition {
            DrawingDefinition::View(_) if !self.views.contains_key(id) => {
                let why = "a view is on no sheet that was written";
                return self.charges.not_written(drawing, why);
            }
            DrawingDefinition::ProjectionGroup(_) if self.frames.contains_key(id) => {
                let why = "STEP has no projection group; its views are on the sheet";
                return self.charges.not_written(drawing, why);
            }
            DrawingDefinition::Clip(_) if self.frames.contains_key(id) => {
                let why = "STEP has no clip; its views are on the sheet";
                return self.charges.not_written(drawing, why);
            }
            DrawingDefinition::ProjectionGroup(_) | DrawingDefinition::Clip(_) => {
                let why = "a group or a clip is on no sheet that was written";
                return self.charges.not_written(drawing, why);
            }
            DrawingDefinition::Template(_) => {
                let used = self.sheets.iter().any(|sheet| {
                    sheet
                        .template
                        .is_some_and(|template| template.id == drawing.id)
                });
                let why = if used {
                    "STEP has no template; its curves and texts are on the sheet, without its fields and the heights of its texts"
                } else {
                    "a template is of no sheet that was written"
                };
                return self.charges.not_written(drawing, why);
            }
            DrawingDefinition::Native { .. } => {
                let why = "the kind of a drawing record is not known";
                return self.charges.not_written(drawing, why);
            }
            DrawingDefinition::Sheet(_) if !self.frames.contains_key(id) => return,
            DrawingDefinition::Set(_)
            | DrawingDefinition::Sheet(_)
            | DrawingDefinition::View(_) => {}
        }
        let dropped = [
            (!drawing.assets.is_empty()).then_some("its assets"),
            drawing
                .unstated
                .is_some()
                .then_some("the mark that its source states more than it does"),
            (!drawing.native_options.is_empty() || !drawing.source_settings.is_empty())
                .then_some("its source options and settings"),
        ];
        for what in dropped.into_iter().flatten() {
            self.charges.reduced(drawing, what);
        }
    }
}

fn owners(definitions: &[ProductDefinition]) -> HashMap<&str, Option<&str>> {
    let mut owners = HashMap::new();
    for definition in definitions {
        for body in &definition.bodies {
            owners.insert(body.as_str(), Some(definition.id.as_str()));
        }
        for body in definition.instance_bodies.iter().flat_map(|of| &of.bodies) {
            owners.insert(body.as_str(), None);
        }
    }
    owners
}

fn states(ir: &CadIr) -> HashMap<&str, &[BodyId]> {
    let states = ir.design.scopes.iter().flat_map(|scope| &scope.current);
    states
        .filter_map(|state| match &state.at {
            Position::After(Member::Feature(feature)) => {
                Some((feature.as_str(), state.bodies.as_slice()))
            }
            _ => None,
        })
        .collect()
}

struct Writer<'b, 'a> {
    b: &'b mut Builder<'a>,
    /// The context of the model, and that of the sheets and the views.
    model: Ref,
    flat: Ref,
    charges: Charges<'a>,
    contexts: PmiContexts<'a>,
    by_id: BTreeMap<&'a str, &'a Drawing>,
    areas: HashMap<&'a str, Ref>,
    /// The cameras of each shape representation.
    cameras: BTreeMap<u64, Vec<Ref>>,
    extents: Extents<'a>,
    root: Option<&'a ProductDefinition>,
    /// The definition that lists each body, or `None` where an instance does.
    owners: HashMap<&'a str, Option<&'a str>>,
    /// The bodies that result from each feature.
    states: HashMap<&'a str, &'a [BodyId]>,
    /// The shape representations of some bodies of a product.
    parts: HashMap<Vec<u64>, Ref>,
    hidden: Vec<Ref>,
}

/// A written view, and the map by which a sheet places it.
struct Mapped {
    origin: Ref,
    view: Ref,
    map: Option<Ref>,
}

impl<'a> Builder<'a> {
    /// Writes the drawings that `plan` holds, with `placements` as items.
    pub(super) fn emit_drawings(
        &mut self,
        plan: Plan<'a>,
        placements: &[Placement<'a>],
        model: Ref,
    ) {
        let Plan {
            sets,
            sheets,
            views,
            charges,
            ..
        } = plan;
        let ir = self.ir;
        if sheets.is_empty() && sets.is_empty() {
            return self.charge_drawings(&charges);
        }
        let flat = if sheets.is_empty() {
            model
        } else {
            self.emit_flat_context()
        };
        let mut items = BTreeMap::<&str, Vec<Ref>>::new();
        for placement in placements {
            items
                .entry(placement.area)
                .or_default()
                .push(placement.item);
        }
        let mut writer = Writer {
            model,
            flat,
            charges,
            contexts: PmiContexts::new(ir),
            by_id: ir
                .model
                .drawings
                .iter()
                .map(|drawing| (drawing.id.as_str(), drawing))
                .collect(),
            areas: HashMap::new(),
            cameras: BTreeMap::new(),
            extents: Extents::new(&ir.model.product_definitions, &ir.model.occurrences),
            root: ir
                .model
                .product_definitions
                .iter()
                .find(|definition| definition.is_root()),
            owners: owners(&ir.model.product_definitions),
            states: states(ir),
            parts: HashMap::new(),
            hidden: Vec::new(),
            b: self,
        };
        let mut maps = HashMap::new();
        for (id, view) in &views {
            let texts = items.remove(id).unwrap_or_default();
            maps.insert(*id, writer.view(view, &views, texts));
        }
        for sheet in &sheets {
            let texts = items.remove(sheet.drawing.id.as_str());
            writer.sheet(sheet, texts.unwrap_or_default(), &mut maps);
        }
        writer.sets(&sets);
        writer.finish(placements);
    }

    fn charge_drawings(&mut self, charges: &Charges<'_>) {
        for (code, message) in charges.notes() {
            self.loss(code, message);
        }
    }

    /// The context of the sheets and the views: a plane in millimetres and
    /// radians.
    fn emit_flat_context(&mut self) -> Ref {
        let length = self.emit_length_unit();
        let angle = self.emit_angle_unit();
        self.emitter.emit_raw(
            "GEOMETRIC_REPRESENTATION_CONTEXT",
            &format!(
                "( GEOMETRIC_REPRESENTATION_CONTEXT(2) \
                 GLOBAL_UNIT_ASSIGNED_CONTEXT(({length},{angle})) \
                 REPRESENTATION_CONTEXT('','2D') )"
            ),
        )
    }
}

impl<'a> Writer<'_, 'a> {
    fn placement(&mut self, at: [f64; 2], rotation: Option<f64>) -> Ref {
        flat_placement(&mut self.b.emitter, at, rotation)
    }

    fn area(&mut self, drawing: &'a Drawing, area: Ref) {
        self.areas.insert(drawing.id.as_str(), area);
        if drawing.visible == Some(false) {
            self.hidden.push(area);
        }
    }

    fn view(
        &mut self,
        planned: &PlannedView<'a>,
        views: &BTreeMap<&'a str, PlannedView<'a>>,
        texts: Vec<Ref>,
    ) -> Mapped {
        let origin = self.placement([0.0; 2], None);
        let mut items = vec![origin];
        match self.camera(planned, views) {
            Ok(camera) => items.push(camera),
            Err(why) => {
                self.charges.reduced(planned.drawing, why);
                if planned.scale.is_some() {
                    let what = "its scale, which a camera states";
                    self.charges.reduced(planned.drawing, what);
                }
            }
        }
        items.extend(self.curves(planned));
        items.extend(texts);
        let view = planned.view;
        let dropped = [
            view.scale_from
                .is_some()
                .then_some("where its scale is taken from"),
            view.hidden_line
                .is_some()
                .then_some("how its curves are computed"),
            view.iso_count
                .is_some()
                .then_some("its number of iso-parameter curves"),
            view.caption.is_some().then_some("its caption"),
        ];
        for what in dropped.into_iter().flatten() {
            self.charges.reduced(planned.drawing, what);
        }
        let name = planned.drawing.name.as_deref().unwrap_or("");
        let reference = self.b.emitter.emit(
            "PRESENTATION_VIEW",
            &format!("{},{},{}", string(name), refs(&items), self.flat),
        );
        self.area(planned.drawing, reference);
        Mapped {
            origin,
            view: reference,
            map: None,
        }
    }

    fn sheet(
        &mut self,
        planned: &PlannedSheet<'a>,
        texts: Vec<Ref>,
        maps: &mut HashMap<&'a str, Mapped>,
    ) {
        let corner = self.placement([0.0; 2], None);
        let size = self.b.emitter.emit(
            "PLANAR_BOX",
            &format!(
                "'',{},{},{corner}",
                Emitter::real(planned.size.width.get()),
                Emitter::real(planned.size.height.get())
            ),
        );
        let mut items = vec![size];
        let mut unplaced = Vec::new();
        for listing in &planned.listings {
            let Some(mapped) = maps.get_mut(listing.view) else {
                continue;
            };
            match listing.position {
                Some(position) => {
                    let target = self.placement(position, listing.rotation);
                    let map = *mapped.map.get_or_insert_with(|| {
                        let (origin, view) = (mapped.origin, mapped.view);
                        let emitter = &mut self.b.emitter;
                        emitter.emit("REPRESENTATION_MAP", &format!("{origin},{view}"))
                    });
                    items.push(
                        self.b
                            .emitter
                            .emit("MAPPED_ITEM", &format!("'',{map},{target}")),
                    );
                }
                None => {
                    unplaced.push(mapped.view);
                    if listing.rotation.is_some() {
                        let what = "the rotation of a view that has no position";
                        self.charges.reduced(planned.drawing, what);
                    }
                }
            }
        }
        items.extend(self.template(planned));
        items.extend(texts);
        let drawing = planned.drawing;
        let sheet = planned.sheet;
        let dropped = [
            sheet.scale.is_some().then_some("its scale"),
            sheet.projection.is_some().then_some("its projection angle"),
        ];
        for what in dropped.into_iter().flatten() {
            self.charges.reduced(drawing, what);
        }
        let reference = self.b.emitter.emit(
            "DRAWING_SHEET_REVISION",
            &format!(
                "{},{},{},{}",
                string(drawing.name.as_deref().unwrap_or("")),
                refs(&items),
                self.flat,
                string(sheet.revision.as_ref().map_or("", |text| text.as_str()))
            ),
        );
        self.b
            .emitter
            .emit("PRESENTATION_SIZE", &format!("{reference},{size}"));
        for view in unplaced {
            self.b.emitter.emit(
                "REPRESENTATION_RELATIONSHIP",
                &format!("'','',{reference},{view}"),
            );
        }
        self.area(drawing, reference);
    }

    /// The curves and the texts of the template of a sheet.
    fn template(&mut self, planned: &PlannedSheet<'a>) -> Vec<Ref> {
        let Some(DrawingDefinition::Template(Template {
            geometry: Some(geometry),
            ..
        })) = planned.template.map(|template| &template.definition)
        else {
            return Vec::new();
        };
        let mut items = Vec::new();
        for curve in &geometry.curves {
            match curves::curve(&mut self.b.emitter, curve, 1.0) {
                Some(curve) => items.push(curves::occurrence(&mut self.b.emitter, curve)),
                None => self
                    .charges
                    .reduced(planned.drawing, "a curve of its template"),
            }
        }
        for text in &geometry.texts {
            let at = self.placement(*text.position.as_raw(), None);
            let literal = literal(&mut self.b.emitter, &text.text, at, "baseline left", None);
            items.push(occurrence(
                &mut self.b.emitter,
                "ANNOTATION_TEXT_OCCURRENCE",
                "",
                literal,
            ));
        }
        items
    }

    fn sets(&mut self, sets: &[(&'a Drawing, &'a DrawingSet)]) {
        let mut definitions = HashMap::<(String, String), Vec<(Ref, BTreeSet<&str>)>>::new();
        for &(drawing, set) in sets {
            let stated =
                |text: &'a Option<NonBlankString>| text.as_ref().map(NonBlankString::as_str);
            let optional = |text| stated(text).map_or_else(|| "$".to_owned(), string);
            let revision = stated(&set.revision).unwrap_or("");
            let key = (
                string(stated(&set.number).unwrap_or("")),
                optional(&set.drawing_type),
            );
            let known = definitions.entry(key.clone()).or_default();
            // ISO 10303-101 drawing_revision UR1: an identifier names one
            // revision of a drawing.
            let free = known
                .iter_mut()
                .find(|(_, revisions)| !revisions.contains(revision));
            let definition = match free {
                Some((definition, revisions)) => {
                    revisions.insert(revision);
                    *definition
                }
                None => {
                    let definition = self
                        .b
                        .emitter
                        .emit("DRAWING_DEFINITION", &format!("{},{}", key.0, key.1));
                    known.push((definition, BTreeSet::from([revision])));
                    definition
                }
            };
            if drawing.name.is_some() {
                self.charges.reduced(drawing, "the name of a set");
            }
            if drawing.visible.is_some() {
                self.charges.reduced(drawing, "the visibility of a set");
            }
            // ISO 10303-101 drawing_sheet_revision_usage UR1: a number names
            // one sheet of a drawing revision.
            let mut numbers = set
                .sheets
                .iter()
                .filter_map(|sheet| stated(&sheet.number))
                .map(|number| (number.to_owned(), false))
                .collect::<BTreeMap<_, _>>();
            let mut next = 1_usize;
            let mut unnumbered = false;
            let mut sheets = Vec::new();
            for sheet in &set.sheets {
                let Some(area) = self.areas.get(sheet.sheet.as_str()).copied() else {
                    self.charges
                        .reduced(drawing, "a sheet of it that was not written");
                    continue;
                };
                let own = stated(&sheet.number)
                    .filter(|number| numbers.get(*number) == Some(&false))
                    .map(str::to_owned);
                // One sheet can have the identifier that states nothing.
                let blank = (sheet.number.is_none() && !unnumbered).then(String::new);
                unnumbered |= blank.is_some();
                let number = own.or(blank).unwrap_or_else(|| {
                    self.charges.reduced(
                        drawing,
                        "the number of a sheet; a made-up number is written",
                    );
                    while numbers.contains_key(&next.to_string()) {
                        next += 1;
                    }
                    next.to_string()
                });
                numbers.insert(number.clone(), true);
                sheets.push((area, number));
            }
            if sheets.is_empty() {
                if !revision.is_empty() || set.intended_scale.is_some() {
                    let what = "the revision and the scale of a set that has no written sheet";
                    self.charges.reduced(drawing, what);
                }
                continue;
            }
            let reference = self.b.emitter.emit(
                "DRAWING_REVISION",
                &format!(
                    "{},{definition},{}",
                    string(revision),
                    optional(&set.intended_scale)
                ),
            );
            for (area, number) in sheets {
                self.b.emitter.emit(
                    "DRAWING_SHEET_REVISION_USAGE",
                    &format!("{area},{reference},{}", string(&number)),
                );
            }
        }
    }

    fn finish(mut self, placements: &[Placement<'a>]) {
        if let Some(limit) = self.extents.refusal.take() {
            self.b.edge_split_error.get_or_insert(limit.into());
        }
        // ISO 10303-101 draughting_model UR1 makes the name unique in the file.
        let cameras = std::mem::take(&mut self.cameras);
        for ((representation, cameras), number) in cameras.into_iter().zip(1..) {
            let model = self.b.emitter.emit(
                "DRAUGHTING_MODEL",
                &format!("'cameras {number}',{},{}", refs(&cameras), self.model),
            );
            self.b.emitter.emit(
                "MECHANICAL_DESIGN_AND_DRAUGHTING_RELATIONSHIP",
                &format!("'','',{},{model}", Ref(representation)),
            );
        }
        self.associations(placements);
        if !self.hidden.is_empty() {
            self.b.emitter.emit("INVISIBILITY", &refs(&self.hidden));
        }
        self.b.charge_drawings(&self.charges);
    }

    /// Links each presentation to what it depicts. ISO 10303-43
    /// `item_identified_representation_usage` UR1 and UR2 admit an item and a
    /// definition once in a sheet or a view.
    fn associations(&mut self, placements: &[Placement<'a>]) {
        let mut links = BTreeSet::new();
        let mut lost = BTreeSet::new();
        for placement in placements {
            let Some(area) = self.areas.get(placement.area).copied() else {
                continue;
            };
            for definition in &placement.definitions {
                let used = [placement.item, *definition]
                    .iter()
                    .any(|end| links.contains(&(area.0, end.0)));
                if used {
                    lost.insert(placement.annotation);
                    continue;
                }
                links.extend([(area.0, placement.item.0), (area.0, definition.0)]);
                self.b.emitter.emit(
                    "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
                    &format!("'','',{definition},{area},{}", placement.item),
                );
            }
        }
        if !lost.is_empty() {
            let message = format!(
                "{} PMI annotation(s) were written to STEP without a further link of a presentation on a drawing: {}",
                lost.len(),
                listed(lost.iter().copied())
            );
            self.b.loss(StepLossCode::PmiAnnotationReduced, message);
        }
    }
}

/// An `AXIS2_PLACEMENT_2D`. A placement that states no rotation states no axis.
pub(super) fn flat_placement(e: &mut Emitter, at: [f64; 2], rotation: Option<f64>) -> Ref {
    let x_axis = rotation.map(|rotation| {
        let [x, y] = turned([1.0, 0.0], rotation);
        Point2::new(x, y)
    });
    geometry::placement2(e, Point2::new(at[0], at[1]), x_axis)
}
