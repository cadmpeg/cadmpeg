// SPDX-License-Identifier: Apache-2.0
//! Presentations: callouts, annotation occurrences, and what they depict.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::DrawingId;
use cadmpeg_ir::ids::{CurveId, PmiId, ProductDefinitionId};
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiDefinition, PmiTarget, Presentation, PresentationForm,
    TextAnchor, TextStyle, VerticalAnchor, ViewElementRef,
};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Meshed, TessellationId};
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;

use super::super::geometry::GeometryData;
use super::super::{decode_text, named_parameter, representation, RecordExt, ValueExt};
use super::annotations::{AnnotationDraft, Annotations};
use super::aspects::{unresolved, Aspects};
use super::frames::{self, FlatPlacement};
use super::{introduced, is_presentation_annotation, pmi_id, references};
use crate::ids::{self, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord, Value};

/// What the presentation pass reads.
pub(super) struct Source<'a> {
    pub(super) exchange: &'a Exchange,
    pub(super) geometry: &'a GeometryData,
    pub(super) products: &'a BTreeMap<u64, ProductDefinitionId>,
    pub(super) hidden: &'a BTreeSet<u64>,
}

/// What later passes need of the presentations.
#[derive(Default)]
pub(in crate::reader) struct Outcome {
    /// Each annotation occurrence and the callout it is part of.
    pub(in crate::reader) folded: BTreeMap<u64, u64>,
    pub(in crate::reader) flat: Vec<FlatPlacement>,
}

impl Outcome {
    /// The callouts and occurrences of the presentations that a drawing places.
    pub(in crate::reader) fn flat_items(&self) -> BTreeSet<u64> {
        let items = self.flat.iter().flat_map(|flat| flat.items.iter());
        items.copied().collect()
    }
}

/// A `DRAUGHTING_MODEL_ITEM_ASSOCIATION` and what its definition names.
struct Link {
    id: u64,
    meaning: Meaning,
}

#[derive(Clone)]
enum Meaning {
    Semantic(PmiId),
    Targets(Vec<InstanceTarget<PmiTarget>>),
    /// A definition that the document states no annotation or target for.
    Unstated,
}

/// An `ANNOTATION_PLANE` and the plane or planar box it states.
struct Plane {
    id: u64,
    name: Option<String>,
    transform: Transform,
}

/// One text literal or symbol and the placement of its own.
struct Carrier {
    id: u64,
    text: Option<(String, Option<String>)>,
    /// The point of the text that lies at the placement.
    anchor: Option<TextAnchor>,
    placement: Option<Located>,
}

#[derive(Clone, Copy)]
struct Located {
    /// The placement record.
    id: u64,
    transform: Transform,
    /// Whether the placement is two-dimensional, in the plane z = 0.
    flat: bool,
    /// Whether a two-dimensional placement states its x axis.
    turned: bool,
}

/// The records of one presentation: a callout with its member occurrences, or
/// one occurrence.
struct Unit {
    id: u64,
    members: Vec<u64>,
}

impl Unit {
    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        let members = self.members.iter().copied();
        std::iter::once(self.id).chain(members.filter(|member| *member != self.id))
    }
}

/// The curves that the occurrences of a presentation draw, and each leader
/// among those occurrences with its curves.
struct Drawn {
    curves: Vec<CurveId>,
    leaders: Vec<(u64, Vec<CurveId>)>,
    /// The occurrences that draw something else also.
    partly: BTreeSet<u64>,
}

/// What one tessellated occurrence of the presentation `unit` draws.
struct TessellatedWalk<'a> {
    unit: u64,
    name: Option<&'a str>,
    curves: Vec<CurveId>,
    /// Each item reached, and whether the presentation holds all that it draws.
    visited: BTreeMap<u64, bool>,
}

/// Leaves the curve of each occurrence in `strokes` to the view that draws it.
/// A presentation that states no more than that curve is removed, and another
/// one names the curve.
pub(in crate::reader) fn settle_strokes(strokes: &BTreeMap<u64, (DrawingId, u32)>, ir: &mut CadIr) {
    let strokes = strokes
        .iter()
        .map(|(id, curve)| (pmi_id(*id), curve))
        .collect::<BTreeMap<_, _>>();
    let layers = ir.model.presentation_layers.iter();
    let layered = layers
        .flat_map(|layer| &layer.items)
        .filter_map(|item| match &item.entity {
            PresentationItem::Pmi { annotation } => Some(annotation.clone()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let nothing = PmiDefinition::Presentation(Presentation::new(None, None, Vec::new()));
    ir.model.pmi.retain_mut(|annotation| {
        let Some((view, index)) = strokes.get(&annotation.id) else {
            return true;
        };
        let more = annotation.definition != nothing
            || annotation.name.is_some()
            || annotation.visible.is_some()
            || annotation.unstated.is_some()
            || !annotation.targets.is_empty()
            || layered.contains(&annotation.id);
        if more {
            let element = PmiTarget::ViewElement {
                view: view.clone(),
                element: Some(ViewElementRef::Curve(*index)),
            };
            annotation.targets.push(InstanceTarget::new(element));
        }
        more
    });
}

struct Reader<'a, 'b> {
    source: Source<'a>,
    ir: &'b mut CadIr,
    annotations: &'b mut Annotations,
    links: BTreeMap<u64, Vec<Link>>,
    planes: BTreeMap<u64, Vec<Plane>>,
    meshes: BTreeMap<TessellationId, usize>,
    curves: &'b BTreeMap<u64, Vec<CurveId>>,
    typed: &'b mut HashSet<u64>,
    losses: &'b mut Vec<LossNote>,
    charged: BTreeSet<(u64, String)>,
    outcome: Outcome,
}

/// Reads one presentation for each callout and one for each annotation
/// occurrence that is in no callout.
pub(super) fn read(
    source: Source<'_>,
    ir: &mut CadIr,
    annotations: &mut Annotations,
    aspects: &mut Aspects<'_>,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Outcome, CodecError> {
    let links = read_links(&source, annotations, aspects, losses, ctx)?;
    let planes = read_planes(&source, losses);
    let exchange = source.exchange;
    let mut units = Vec::new();
    let mut in_callout = BTreeSet::new();
    for id in exchange.matching_entity_ids(is_callout_name) {
        let Some(record) = exchange.records().get(id) else {
            continue;
        };
        let members = contents(record)
            .into_iter()
            .filter(|member| exchange.records().contains_key(*member))
            .collect::<Vec<_>>();
        in_callout.extend(members.iter().copied());
        units.push(Unit { id, members });
    }
    for id in exchange.matching_entity_ids(is_presentation_annotation) {
        if !in_callout.contains(&id)
            && exchange
                .records()
                .get(id)
                .is_some_and(|record| !is_callout(record))
        {
            units.push(Unit {
                id,
                members: vec![id],
            });
        }
    }
    let meshes = ir
        .model
        .tessellations
        .iter()
        .enumerate()
        .map(|(index, mesh)| (mesh.id.clone(), index))
        .collect();
    let mut reader = Reader {
        source,
        ir,
        annotations,
        links,
        planes,
        meshes,
        curves: &aspects.carriers.curves,
        typed,
        losses,
        charged: BTreeSet::new(),
        outcome: Outcome::default(),
    };
    for unit in &units {
        reader.unit(unit, ctx)?;
    }
    reader.claim_models();
    Ok(reader.outcome)
}

impl Reader<'_, '_> {
    fn record(&self, id: u64) -> Option<&RawRecord> {
        self.source.exchange.records().get(id)
    }

    fn unit(&mut self, unit: &Unit, ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
        let exchange = self.source.exchange;
        let Some(record) = exchange.records().get(unit.id) else {
            return Ok(());
        };
        let mut name = self.name(unit.id);
        if name.is_none() {
            if let [member] = unit.members[..] {
                name = self.name(member);
            }
        }
        let mut carriers = Vec::new();
        for &member in &unit.members {
            let Some(occurrence) = self.record(member) else {
                continue;
            };
            let Some(item) = occurrence_item(occurrence) else {
                continue;
            };
            if unit.members.len() > 1 && is_terminator(occurrence) {
                continue;
            }
            let mut visited = BTreeSet::new();
            let mut own = Vec::new();
            self.carriers(item, None, &mut visited, &mut own, ctx)?;
            let texts = own.iter().filter(|carrier| carrier.text.is_some()).count();
            if texts > 1 {
                self.losses.push(StepLossCode::PresentationAnnotationTextUnordered.note(format!(
                    "presentation annotation #{member} has {texts} reachable text carriers with no ordered composition"
                )));
                for carrier in &mut own {
                    carrier.text = None;
                }
            }
            carriers.push((member, own));
        }
        let texts = carriers
            .iter()
            .filter(|(_, own)| own.iter().any(|carrier| carrier.text.is_some()))
            .map(|(member, _)| *member)
            .collect::<Vec<_>>();
        let links = self.links_of(unit.ids());
        let apart = texts.len() > 1;
        if apart {
            self.losses.push(StepLossCode::CalloutTextApart.note(format!(
                "callout #{} has {} text occurrences in no order; each is a presentation of its own",
                unit.id,
                texts.len()
            )));
            let (text_carriers, rest) = carriers
                .into_iter()
                .partition::<Vec<_>, _>(|(member, _)| texts.contains(member));
            carriers = rest;
            for (member, own) in text_carriers {
                let single = Unit {
                    id: member,
                    members: vec![member],
                };
                let member_name = self.name(member);
                let planes = [unit.id, member];
                self.push(&single, member_name.as_deref(), &planes, &own, &links, ctx)?;
            }
        }
        let remaining = Unit {
            id: unit.id,
            members: if apart {
                let members = unit.members.iter().copied();
                members.filter(|member| !texts.contains(member)).collect()
            } else {
                unit.members.clone()
            },
        };
        let planes = remaining.ids().collect::<Vec<_>>();
        let carriers = carriers
            .into_iter()
            .flat_map(|(_, own)| own)
            .collect::<Vec<_>>();
        self.push(&remaining, name.as_deref(), &planes, &carriers, &links, ctx)?;
        if is_callout(record) {
            for &member in &remaining.members {
                let occurrence = self.record(member).is_some_and(is_occurrence);
                if occurrence && self.annotations.get(member).is_none() {
                    self.outcome.folded.entry(member).or_insert(unit.id);
                }
            }
        }
        Ok(())
    }

    /// Adds the presentation of `unit`.
    fn push(
        &mut self,
        unit: &Unit,
        name: Option<&str>,
        planes: &[u64],
        carriers: &[Carrier],
        links: &[(u64, Meaning)],
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        let mut presentation = Presentation::new(None, None, Vec::new());
        let mut targets = Vec::new();
        let mut unstated = false;
        for (id, meaning) in links {
            match meaning {
                Meaning::Semantic(semantic) if !presentation.semantics.contains(semantic) => {
                    presentation.semantics.push(semantic.clone());
                }
                Meaning::Semantic(_) => {}
                Meaning::Targets(stated) => {
                    for target in stated {
                        if !targets.contains(target) {
                            targets.push(target.clone());
                        }
                    }
                }
                Meaning::Unstated => {
                    unstated = true;
                    continue;
                }
            }
            let record = self.record(*id);
            if record.is_some_and(|record| {
                record
                    .partial("DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER")
                    .is_none()
            }) {
                self.typed.insert(*id);
            }
        }
        for carrier in carriers {
            if let Some((text, font)) = &carrier.text {
                presentation.text = Some(text.clone());
                presentation.text_style = font.clone().map(|font| TextStyle {
                    height: None,
                    font_family: Some(font),
                });
                presentation.anchor = carrier.anchor;
                self.typed.insert(carrier.id);
            }
        }
        presentation.placement = self.placement(unit, name, planes, carriers);
        let Drawn {
            curves,
            leaders,
            partly,
        } = self.curves(unit, name, ctx)?;
        presentation.curves = curves;
        presentation.form = self.form(unit, &leaders, &mut presentation);
        let visible = self.visible(unit);
        let index = self.annotations.push(
            self.ir,
            unit.id,
            AnnotationDraft {
                name: name.map(str::to_owned),
                targets,
                visible,
                definition: PmiDefinition::Presentation(presentation),
            },
        );
        if unstated {
            self.ir.model.pmi[index.get()].unstated = Some(Unstated::Members);
        }
        self.typed.insert(unit.id);
        for &member in &unit.members {
            let own = self.name(member);
            let named = own.is_none() || own.as_deref() == name;
            if let Some(own) = own.filter(|_| !named) {
                self.charge(
                    member,
                    &format!("is named {own:?}, and its presentation has another name"),
                );
            }
            if named && !partly.contains(&member) && self.record(member).is_some_and(is_read) {
                self.typed.insert(member);
            } else if member == unit.id {
                self.typed.remove(&member);
            }
        }
        Ok(())
    }

    /// Charges, once for each fact of a record, what no member of a presentation
    /// holds.
    fn charge(&mut self, id: u64, what: &str) {
        if self.charged.insert((id, what.to_owned())) {
            let name = self.record(id).and_then(RawRecord::simple_name);
            let name = name.unwrap_or("record").to_owned();
            self.losses.push(
                StepLossCode::PmiPresentationElementOmitted.note(format!("{name} #{id} {what}")),
            );
        }
    }

    fn name(&mut self, id: u64) -> Option<String> {
        let exchange = self.source.exchange;
        let record = exchange.records().get(id)?;
        let value = named_parameter(record, "REPRESENTATION_ITEM", 0).or_else(|| {
            record
                .simple_name()
                .filter(|name| is_presentation_annotation(name) || is_callout_name(name))
                .and_then(|_| record.parameter(0))
        })?;
        decode_text(
            exchange,
            value,
            self.losses,
            id,
            "presentation annotation name",
            StepLossCode::MetadataStringInvalid,
        )
        .filter(|name| !name.is_empty())
    }

    fn links_of(&self, ids: impl Iterator<Item = u64>) -> Vec<(u64, Meaning)> {
        let mut links = BTreeMap::new();
        for id in ids {
            for link in self.links.get(&id).into_iter().flatten() {
                links.insert(link.id, link.meaning.clone());
            }
        }
        links.into_iter().collect()
    }

    /// The visibility of a callout is that of the callout itself or of all its
    /// occurrences that draw something. A placeholder draws nothing.
    fn visible(&mut self, unit: &Unit) -> Option<bool> {
        let hidden = self.source.hidden;
        let drawing = unit
            .members
            .iter()
            .filter(|id| !self.record(**id).is_some_and(is_placeholder));
        let mut drawing = drawing.copied().collect::<Vec<_>>();
        if drawing.is_empty() {
            drawing.clone_from(&unit.members);
        }
        let count = drawing.iter().filter(|id| hidden.contains(id)).count();
        if hidden.contains(&unit.id) || count > 0 && count == drawing.len() {
            return Some(false);
        }
        if count > 0 {
            self.losses
                .push(StepLossCode::CalloutVisibilityMixed.note(format!(
                "callout #{} has {count} of {} occurrences hidden; its visibility is not stated",
                unit.id,
                drawing.len()
            )));
        }
        None
    }

    /// Collects the text literals, the glyphs and the symbols that `item`
    /// draws. `within` places the mapped item that holds `item`.
    fn carriers(
        &mut self,
        item: u64,
        within: Option<Located>,
        visited: &mut BTreeSet<u64>,
        carriers: &mut Vec<Carrier>,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), CodecError> {
        if !visited.insert(item) {
            return Ok(());
        }
        let _depth = ctx.enter_nested("step_pmi_annotation_text_walk")?;
        let exchange = self.source.exchange;
        let Some(record) = exchange.records().get(item) else {
            return Ok(());
        };
        if let Some(literal) = text_literal(record) {
            let text = decode_text(
                exchange,
                literal.text,
                self.losses,
                item,
                "PMI annotation text",
                StepLossCode::MetadataStringInvalid,
            );
            let anchor = self.anchor(item, &literal);
            let font = self.font(literal.font);
            let placement = literal.placement.and_then(|id| self.located(id));
            carriers.push(Carrier {
                id: item,
                text: text.map(|text| (text, font)),
                anchor,
                placement: placed_within(within, placement),
            });
        } else if let Some(members) = composite_text(record) {
            for member in references(members, ctx) {
                self.carriers(member?, within, visited, carriers, ctx)?;
            }
        } else if let Some((map, target)) = annotation_map(record) {
            let symbol = exchange.records().get(target).and_then(symbol_placement);
            let target = self.located(symbol.unwrap_or(target));
            let origin = exchange.records().get(map).and_then(map_source);
            let Some((origin, mapped)) = origin else {
                return Ok(());
            };
            let placement = mapped_within(target, self.located(origin));
            let items = exchange
                .records()
                .get(mapped)
                .and_then(representation::items);
            let mut inside = Vec::new();
            for inner in items.into_iter().flatten() {
                let draws = exchange
                    .records()
                    .get(inner)
                    .is_some_and(|record| record.partial("GEOMETRIC_CURVE_SET").is_some());
                if draws || self.curves.contains_key(&inner) {
                    self.charge(
                        item,
                        "draws curves through a representation map, and its presentation does not hold them",
                    );
                }
                self.carriers(inner, placement.or(within), visited, &mut inside, ctx)?;
            }
            // A symbol lies at its own target. Its text does not move it.
            let symbol = record.partial("ANNOTATION_SYMBOL").is_some();
            if symbol {
                for carrier in &mut inside {
                    carrier.placement = None;
                }
            }
            if symbol || inside.is_empty() {
                inside.push(Carrier {
                    id: item,
                    text: None,
                    anchor: None,
                    placement: placed_within(within, target),
                });
            }
            carriers.append(&mut inside);
        } else if let Some(placement) = glyph_placement(exchange, record) {
            carriers.push(Carrier {
                id: item,
                text: None,
                anchor: None,
                placement: placed_within(within, self.located(placement)),
            });
        }
        Ok(())
    }

    fn located(&self, id: u64) -> Option<Located> {
        let record = self.record(id)?;
        if record.partial("AXIS2_PLACEMENT_2D").is_some() {
            let (transform, turned) =
                frames::flat_placement(self.source.exchange, self.source.geometry, id)?;
            return Some(Located {
                id,
                transform,
                flat: true,
                turned,
            });
        }
        let placement = *self.source.geometry.placements.get(&id)?;
        Some(Located {
            id,
            transform: super::super::geometry::placement_transform(placement)?,
            flat: false,
            turned: false,
        })
    }

    /// The point of the text that a text literal places. Charges another
    /// alignment, and a writing direction that is not to the right.
    fn anchor(&mut self, id: u64, literal: &TextLiteral<'_>) -> Option<TextAnchor> {
        let alignment = literal.alignment.and_then(|value| {
            decode_text(
                self.source.exchange,
                value,
                self.losses,
                id,
                "text alignment",
                StepLossCode::MetadataStringInvalid,
            )
        });
        let alignment = alignment.as_deref().map_or("", str::trim);
        let anchor = text_anchor(alignment);
        if anchor.is_none() && !alignment.is_empty()
            || literal.path.is_some_and(|path| path != "RIGHT")
        {
            self.losses
                .push(StepLossCode::PmiPresentationElementOmitted.note(format!(
                    "text literal #{id} states the alignment {alignment:?} and the path {:?}",
                    literal.path.unwrap_or_default()
                )));
        }
        anchor
    }

    /// The font family that a text literal names. A blank name names none.
    fn font(&mut self, id: Option<u64>) -> Option<String> {
        let id = id?;
        let exchange = self.source.exchange;
        let record = exchange.records().get(id)?;
        if !matches!(
            record.simple_name()?,
            "DRAUGHTING_PRE_DEFINED_TEXT_FONT"
                | "PRE_DEFINED_TEXT_FONT"
                | "EXTERNALLY_DEFINED_TEXT_FONT"
        ) {
            return None;
        }
        let value = match record.parameter(0)? {
            Value::Typed(_, value) => value.as_ref(),
            value => value,
        };
        let name = decode_text(
            exchange,
            value,
            self.losses,
            id,
            "text font",
            StepLossCode::MetadataStringInvalid,
        )?;
        self.typed.insert(id);
        (!name.trim().is_empty()).then_some(name)
    }

    /// The annotation plane that lists the presentation, at the height of its
    /// text. ISO 10303-46 makes the plane parallel to the annotation and not
    /// the plane that holds it.
    fn placement(
        &mut self,
        unit: &Unit,
        name: Option<&str>,
        ids: &[u64],
        carriers: &[Carrier],
    ) -> Option<Placement> {
        let planes = ids
            .iter()
            .flat_map(|id| self.planes.get(id).into_iter().flatten())
            .collect::<Vec<_>>();
        let first = planes.first().map(|plane| plane.transform);
        let plane = first.filter(|first| planes.iter().all(|plane| plane.transform == *first));
        let held = planes
            .iter()
            .filter(|plane| plane.name.is_none() || plane.name.as_deref() == name)
            .map(|plane| plane.id)
            .collect::<Vec<_>>();
        let outside = planes
            .iter()
            .filter(|plane| !held.contains(&plane.id))
            .map(|plane| (plane.id, plane.name.clone().unwrap_or_default()))
            .collect::<Vec<_>>();
        let count = planes.len();
        for (id, name) in outside {
            self.charge(
                id,
                &format!("is named {name:?}, and a presentation on it has another name"),
            );
        }
        if plane.is_none() && first.is_some() {
            self.losses.push(
                StepLossCode::PresentationAnnotationPlacementAmbiguous.note(format!(
                    "presentation annotation #{} is in {} annotation planes that differ",
                    unit.id, count
                )),
            );
        }
        let text = carriers.iter().filter(|carrier| carrier.text.is_some());
        let mut located = text
            .filter_map(|carrier| carrier.placement)
            .collect::<Vec<_>>();
        if located.is_empty() {
            located.extend(carriers.iter().filter_map(|carrier| carrier.placement));
        }
        located.sort_by_key(|placement| placement.id);
        located.dedup_by_key(|placement| placement.id);
        let carrier = match located[..] {
            [] => None,
            [carrier] => Some(carrier),
            _ => {
                if plane.is_none() {
                    self.losses.push(
                        StepLossCode::PresentationAnnotationPlacementAmbiguous.note(format!(
                            "presentation annotation #{} has {} reachable placement carriers with no unique placement",
                            unit.id,
                            located.len()
                        )),
                    );
                }
                None
            }
        };
        if let (Some(plane), None) = (plane, carrier) {
            self.typed.extend(held);
            return Some(Placement::plane(plane));
        }
        match (plane, carrier?) {
            (_, carrier) if carrier.flat => {
                self.outcome.flat.push(FlatPlacement {
                    annotation: pmi_id(unit.id),
                    items: unit.ids().collect(),
                    transform: carrier.transform,
                    turned: carrier.turned,
                });
                None
            }
            (Some(plane), carrier) => {
                let placement = frames::in_plane(plane, carrier.transform);
                if placement.is_some() {
                    self.typed.extend(held);
                } else {
                    for id in held {
                        self.charge(
                            id,
                            "has another normal than the annotation on it, whose plane the presentation states",
                        );
                    }
                }
                placement.or_else(|| Some(Placement::plane(carrier.transform)))
            }
            (None, carrier) => Some(Placement::plane(carrier.transform)),
        }
    }

    fn curves(
        &mut self,
        unit: &Unit,
        name: Option<&str>,
        ctx: &DecodeContext<'_>,
    ) -> Result<Drawn, CodecError> {
        let mut curves = Vec::new();
        let mut distinct = BTreeSet::new();
        let mut leaders = Vec::new();
        let mut partly = BTreeSet::new();
        for &member in &unit.members {
            let Some(record) = self.source.exchange.records().get(member) else {
                continue;
            };
            let Some(item) = drawn_item(record) else {
                continue;
            };
            let (drawn, complete) = if record
                .partial("TESSELLATED_ANNOTATION_OCCURRENCE")
                .is_some()
            {
                let mut walk = TessellatedWalk {
                    unit: unit.id,
                    name,
                    curves: Vec::new(),
                    visited: BTreeMap::new(),
                };
                let complete = self.tessellated(item, &mut walk, ctx)?;
                (walk.curves, complete)
            } else {
                self.drawn(item, name, ctx)?
            };
            if !complete {
                partly.insert(member);
            }
            if record.partial("ANNOTATION_FILL_AREA_OCCURRENCE").is_some() {
                self.charge(
                    member,
                    "fills an area; its presentation holds the curves around the area and no fill",
                );
            }
            if record.partial("LEADER_CURVE").is_some() {
                leaders.push((member, drawn.clone()));
            }
            for curve in drawn {
                if distinct.insert(curve.clone()) {
                    curves.push(curve);
                }
            }
        }
        Ok(Drawn {
            curves,
            leaders,
            partly,
        })
    }

    /// The curves that `item` draws, and whether they are all that it draws.
    fn drawn(
        &mut self,
        item: u64,
        name: Option<&str>,
        ctx: &DecodeContext<'_>,
    ) -> Result<(Vec<CurveId>, bool), CodecError> {
        if let Some(curves) = self.curves.get(&item) {
            return Ok((curves.clone(), true));
        }
        let Some(record) = self.source.exchange.records().get(item) else {
            return Ok((Vec::new(), true));
        };
        let elements = [
            "GEOMETRIC_CURVE_SET",
            "GEOMETRIC_SET",
            "ANNOTATION_FILL_AREA",
        ]
        .into_iter()
        .filter_map(|name| record.partial(name))
        .find_map(|partial| partial.parameters.last());
        let mut curves = Vec::new();
        let Some(elements) = elements else {
            return Ok((curves, true));
        };
        let named = self.holds_set_name(item, name);
        let mut complete = true;
        for element in references(elements, ctx) {
            let element = element?;
            let Some(drawn) = self.curves.get(&element) else {
                complete = false;
                self.losses
                    .push(StepLossCode::PmiPresentationElementOmitted.note(format!(
                        "curve set #{item} draws #{element}, which decodes as no curve"
                    )));
                continue;
            };
            curves.extend(drawn.iter().cloned());
        }
        if complete && named {
            self.typed.insert(item);
        }
        Ok((curves, complete))
    }

    /// Whether the presentation holds the name of a set that it draws, which is
    /// charged where it does not. The practices give a set the type of the
    /// presented PMI as its name, for which a presentation has no member.
    fn holds_set_name(&mut self, set: u64, presentation: Option<&str>) -> bool {
        let exchange = self.source.exchange;
        let name = exchange
            .records()
            .get(set)
            .and_then(|record| match record.simple_name() {
                Some(_) => record.parameter(0),
                None => named_parameter(record, "REPRESENTATION_ITEM", 0),
            });
        let name = name.and_then(|value| {
            decode_text(
                exchange,
                value,
                self.losses,
                set,
                "presented geometry name",
                StepLossCode::MetadataStringInvalid,
            )
        });
        match name.filter(|name| !name.is_empty() && presentation != Some(name.as_str())) {
            Some(name) => {
                self.charge(set, &format!("is named {name:?}, which no member holds"));
                false
            }
            None => true,
        }
    }

    /// Adds the curves that the tessellated `item` draws, and gives its meshes
    /// to the presentation. Returns whether they are all that it draws.
    fn tessellated(
        &mut self,
        item: u64,
        walk: &mut TessellatedWalk<'_>,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        if let Some(complete) = walk.visited.get(&item) {
            return Ok(*complete);
        }
        walk.visited.insert(item, true);
        let complete = self.tessellated_once(item, walk, ctx)?;
        walk.visited.insert(item, complete);
        Ok(complete)
    }

    fn tessellated_once(
        &mut self,
        item: u64,
        walk: &mut TessellatedWalk<'_>,
        ctx: &DecodeContext<'_>,
    ) -> Result<bool, CodecError> {
        let _depth = ctx.enter_nested("step_pmi_tessellated_walk")?;
        if let Some(drawn) = self.curves.get(&item) {
            if self.source.geometry.unplaced_curve_sets.contains(&item) {
                return Ok(false);
            }
            walk.curves.extend(drawn.iter().cloned());
            return Ok(true);
        }
        let exchange = self.source.exchange;
        let children = exchange
            .records()
            .get(item)
            .and_then(|set| set.partial("TESSELLATED_GEOMETRIC_SET"))
            .and_then(|partial| partial.parameters.last())
            .and_then(ValueExt::list);
        if let Some(children) = children {
            let mut read = self.holds_set_name(item, walk.name);
            let placement = exchange
                .records()
                .get(item)
                .and_then(|record| record.partial("REPOSITIONED_TESSELLATED_ITEM"))
                .map(|partial| partial.parameters.last().and_then(ValueExt::reference));
            if let Some(placement) = placement {
                read &=
                    placement.is_some_and(|id| self.source.geometry.placements.contains_key(&id));
            }
            let mut complete = true;
            for child in children.iter().filter_map(ValueExt::reference) {
                complete &= self.tessellated(child, walk, ctx)?;
            }
            if complete && read {
                self.typed.insert(item);
            }
            return Ok(complete);
        }
        let id = TessellationId::from(ids::tessellation(kind!("mesh"), item));
        let Some(&index) = self.meshes.get(&id) else {
            self.charge(
                item,
                "is drawn by a presentation and decodes as no curve or mesh",
            );
            return Ok(false);
        };
        Ok(self.mesh(item, index, walk.unit))
    }

    /// Gives a mesh to the presentation of `unit`, where nothing else has it.
    fn mesh(&mut self, item: u64, index: usize, unit: u64) -> bool {
        let mesh = &mut self.ir.model.tessellations[index];
        match &mesh.of {
            Meshed::Unresolved | Meshed::Display { .. } => {
                *mesh = mesh.clone().with_of(Meshed::Presentation {
                    presentation: pmi_id(unit),
                });
                true
            }
            Meshed::Presentation { presentation } if *presentation == pmi_id(unit) => true,
            Meshed::Presentation { .. } => {
                self.losses
                    .push(StepLossCode::PmiPresentationElementOmitted.note(format!(
                    "mesh #{item} is drawn by #{unit} and by another presentation, which holds it"
                )));
                false
            }
            Meshed::Body { .. } | Meshed::Definition { .. } => {
                self.losses
                    .push(StepLossCode::PmiPresentationElementOmitted.note(format!(
                    "mesh #{item} is drawn by presentation #{unit} and is geometry of the model"
                )));
                false
            }
        }
    }

    fn form(
        &mut self,
        unit: &Unit,
        leaders: &[(u64, Vec<CurveId>)],
        presentation: &mut Presentation,
    ) -> Option<PresentationForm> {
        let record = self.source.exchange.records().get(unit.id)?;
        if record
            .partials
            .iter()
            .any(|partial| is_dimension_callout(&partial.name))
        {
            return Some(PresentationForm::Dimension(frames::unstated_display()));
        }
        if let [(leader, curves)] = leaders {
            let path = frames::leader_path(self.ir, presentation.placement.as_ref(), curves);
            if let Some(path) = path {
                let path = self.tip_first(*leader, path, presentation.placement.as_ref());
                presentation.curves.retain(|curve| !curves.contains(curve));
                return Some(PresentationForm::Leader { path });
            }
            self.losses.push(StepLossCode::PmiLeaderPathUnplaced.note(format!(
                "leader curve #{leader} has no polyline in the plane of presentation #{}; it stays a drawn curve",
                unit.id
            )));
        }
        if !leaders.is_empty() || record.partial("LEADER_DIRECTED_CALLOUT").is_some() {
            return Some(PresentationForm::Leader { path: Vec::new() });
        }
        let [member] = unit.members[..] else {
            return None;
        };
        self.record(member)?
            .partial("ANNOTATION_SYMBOL_OCCURRENCE")
            .map(|_| PresentationForm::Symbol)
    }

    /// `path` from its tip, the end at which a terminator of `leader` lies. A
    /// leader with no terminator keeps the sense of its curve.
    fn tip_first(
        &self,
        leader: u64,
        mut path: Vec<cadmpeg_ir::units::FiniteVector<2>>,
        placement: Option<&Placement>,
    ) -> Vec<cadmpeg_ir::units::FiniteVector<2>> {
        let exchange = self.source.exchange;
        let terminators = exchange.entities_any(&["LEADER_TERMINATOR", "TERMINATOR_SYMBOL"]);
        for (_, record) in terminators {
            let annotated = introduced(record, "LEADER_TERMINATOR", 3, 0)
                .or_else(|| introduced(record, "TERMINATOR_SYMBOL", 3, 0));
            if annotated.and_then(ValueExt::reference) != Some(leader) {
                continue;
            }
            let target = occurrence_item(record)
                .and_then(|item| exchange.records().get(item))
                .and_then(annotation_map)
                .and_then(|(_, target)| exchange.records().get(target))
                .and_then(symbol_placement)
                .and_then(|id| self.located(id));
            if let Some(target) = target {
                if frames::nearer_to_end(&path, placement, target.transform) {
                    path.reverse();
                }
                break;
            }
        }
        path
    }

    /// A draughting model that states nothing but a list of presentations is
    /// read by reading them.
    fn claim_models(&mut self) {
        let exchange = self.source.exchange;
        for (id, record) in exchange.entities("DRAUGHTING_MODEL") {
            let named = record
                .parameter(0)
                .is_none_or(|name| !matches!(name, Value::String(text) if text.is_empty()));
            let items = representation::item_values(record)
                .or_else(|| record.parameter(1).and_then(ValueExt::list));
            let read = items.unwrap_or_default().iter().all(|item| {
                item.reference().is_some_and(|item| {
                    self.typed.contains(&item)
                        || self
                            .record(item)
                            .is_some_and(|record| record.partial("AXIS2_PLACEMENT_3D").is_some())
                })
            });
            if record.simple_name().is_some() && !named && read {
                self.typed.insert(id);
            }
        }
    }
}

fn read_links(
    source: &Source<'_>,
    annotations: &Annotations,
    aspects: &mut Aspects<'_>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u64, Vec<Link>>, CodecError> {
    let exchange = source.exchange;
    let mut links = BTreeMap::<u64, Vec<Link>>::new();
    let associations = exchange.entities_any(&[
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
        "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER",
    ]);
    for (id, record) in associations {
        let Some(parameters) = [
            "ITEM_IDENTIFIED_REPRESENTATION_USAGE",
            "DRAUGHTING_MODEL_ITEM_ASSOCIATION",
            "DRAUGHTING_MODEL_ITEM_ASSOCIATION_WITH_PLACEHOLDER",
        ]
        .into_iter()
        .filter_map(|name| record.partial(name))
        .map(|partial| partial.parameters.as_slice())
        .find(|parameters| parameters.len() >= 5) else {
            continue;
        };
        let Some(definition) = parameters[2].reference() else {
            continue;
        };
        let semantic = |id| annotations.get(id).map(|_| Meaning::Semantic(pmi_id(id)));
        let meaning = if let Some(meaning) =
            semantic(definition).or_else(|| semantic(aspects.datum_of(definition)?))
        {
            meaning
        } else if let Some(product) = source.products.get(&definition) {
            Meaning::Targets(vec![InstanceTarget::new(PmiTarget::Product {
                product: product.clone(),
            })])
        } else if aspects.is_aspect(definition) {
            Meaning::Targets(aspects.resolve(definition, ctx)?)
        } else if exchange
            .records()
            .get(definition)
            .is_some_and(|record| record.partial("PRODUCT_DEFINITION_SHAPE").is_some())
        {
            losses.push(StepLossCode::PmiProductTargetUnresolved.note(format!(
                "association #{id} names PRODUCT_DEFINITION_SHAPE #{definition}, which is no decoded product"
            )));
            Meaning::Targets(vec![InstanceTarget::new(unresolved(definition))])
        } else {
            Meaning::Unstated
        };
        for item in references(&parameters[4], ctx) {
            let rows = links.entry(item?).or_default();
            rows.push(Link {
                id,
                meaning: meaning.clone(),
            });
        }
    }
    Ok(links)
}

fn read_planes(source: &Source<'_>, losses: &mut Vec<LossNote>) -> BTreeMap<u64, Vec<Plane>> {
    let mut planes = BTreeMap::<u64, Vec<Plane>>::new();
    for (id, record) in source.exchange.entities("ANNOTATION_PLANE") {
        let simple = record.simple_name().is_some();
        let elements = if simple {
            record.parameter(3)
        } else {
            named_parameter(record, "ANNOTATION_PLANE", 0)
        };
        let transform = occurrence_item(record)
            .and_then(|item| source.exchange.records().get(item))
            .and_then(|item| {
                let position = match item.simple_name() {
                    Some("PLANE") => item.parameter(1),
                    Some("PLANAR_BOX") => item.parameter(3),
                    Some(_) => None,
                    None => named_parameter(item, "ELEMENTARY_SURFACE", 0)
                        .or_else(|| named_parameter(item, "PLANAR_BOX", 0)),
                };
                source.geometry.placements.get(&position?.reference()?)
            })
            .and_then(|placement| super::super::geometry::placement_transform(*placement));
        let Some(transform) = transform else {
            continue;
        };
        let name = named_parameter(record, "REPRESENTATION_ITEM", 0)
            .or_else(|| record.parameter(0).filter(|_| simple))
            .and_then(|value| {
                decode_text(
                    source.exchange,
                    value,
                    losses,
                    id,
                    "annotation plane name",
                    StepLossCode::MetadataStringInvalid,
                )
            })
            .filter(|name| !name.is_empty());
        for element in elements.and_then(ValueExt::list).unwrap_or_default() {
            if let Some(element) = element.reference() {
                let rows = planes.entry(element).or_default();
                rows.push(Plane {
                    id,
                    name: name.clone(),
                    transform,
                });
            }
        }
    }
    planes
}

/// ISO 10303-101 `draughting_callout` and its subtypes.
pub(in crate::reader) fn is_callout_name(name: &str) -> bool {
    matches!(
        name,
        "DRAUGHTING_CALLOUT"
            | "DRAUGHTING_ELEMENTS"
            | "LEADER_DIRECTED_CALLOUT"
            | "PROJECTION_DIRECTED_CALLOUT"
            | "SURFACE_CONDITION_CALLOUT"
            | "DATUM_FEATURE_CALLOUT"
            | "DATUM_TARGET_CALLOUT"
            | "GEOMETRICAL_TOLERANCE_CALLOUT"
    ) || is_dimension_callout(name)
}

fn is_dimension_callout(name: &str) -> bool {
    matches!(
        name,
        "DIMENSION_CALLOUT"
            | "LINEAR_DIMENSION"
            | "ANGULAR_DIMENSION"
            | "RADIUS_DIMENSION"
            | "DIAMETER_DIMENSION"
            | "CURVE_DIMENSION"
            | "ORDINATE_DIMENSION"
            | "DIMENSION_CURVE_DIRECTED_CALLOUT"
            | "STRUCTURED_DIMENSION_CALLOUT"
            | "LEADER_DIRECTED_DIMENSION"
    )
}

fn is_callout(record: &RawRecord) -> bool {
    let mut partials = record.partials.iter();
    partials.any(|partial| is_callout_name(&partial.name))
}

fn contents(record: &RawRecord) -> Vec<u64> {
    let partial = record
        .partial("DRAUGHTING_CALLOUT")
        .or_else(|| record.simple_name().and_then(|name| record.partial(name)));
    let contents = partial
        .and_then(|partial| partial.parameters.last())
        .and_then(ValueExt::list);
    let mut ids = Vec::new();
    for id in contents
        .unwrap_or_default()
        .iter()
        .filter_map(ValueExt::reference)
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// `styled_item.item` of an annotation occurrence.
pub(in crate::reader) fn occurrence_item(record: &RawRecord) -> Option<u64> {
    match record.partial("STYLED_ITEM") {
        Some(partial) => partial.parameters.last()?.reference(),
        None => record.parameter(2)?.reference(),
    }
}

/// Whether the presentation holds what the occurrence draws. No member of it
/// holds a fill area or the symbol of a terminator.
fn is_read(record: &RawRecord) -> bool {
    let mut partials = record.partials.iter();
    partials.any(|partial| is_presentation_annotation(&partial.name))
        && record.partial("ANNOTATION_FILL_AREA_OCCURRENCE").is_none()
}

fn is_occurrence(record: &RawRecord) -> bool {
    let mut partials = record.partials.iter();
    partials.any(|partial| is_presentation_annotation(&partial.name))
        || is_terminator(record)
        || drawn_item(record).is_some()
}

fn is_placeholder(record: &RawRecord) -> bool {
    let mut partials = record.partials.iter();
    partials.any(|partial| {
        partial
            .name
            .starts_with("ANNOTATION_PLACEHOLDER_OCCURRENCE")
    })
}

/// A symbol at an end of the curve that it annotates.
fn is_terminator(record: &RawRecord) -> bool {
    let mut partials = record.partials.iter();
    partials.any(|partial| {
        matches!(
            partial.name.as_str(),
            "TERMINATOR_SYMBOL" | "LEADER_TERMINATOR" | "DIMENSION_CURVE_TERMINATOR"
        )
    })
}

/// The item of an annotation occurrence that curves draw.
pub(in crate::reader) fn drawn_item(record: &RawRecord) -> Option<u64> {
    let by_curves = record.partials.iter().any(|partial| {
        matches!(
            partial.name.as_str(),
            "ANNOTATION_CURVE_OCCURRENCE"
                | "ANNOTATION_FILL_AREA_OCCURRENCE"
                | "TESSELLATED_ANNOTATION_OCCURRENCE"
                | "LEADER_CURVE"
                | "DIMENSION_CURVE"
                | "PROJECTION_CURVE"
        )
    }) || matches!(
        record.simple_name(),
        Some("ANNOTATION_OCCURRENCE" | "DRAUGHTING_ANNOTATION_OCCURRENCE")
    );
    by_curves.then(|| occurrence_item(record))?
}

struct TextLiteral<'a> {
    text: &'a Value,
    placement: Option<u64>,
    alignment: Option<&'a Value>,
    path: Option<&'a str>,
    font: Option<u64>,
}

/// The point that an alignment of two words states.
fn text_anchor(alignment: &str) -> Option<TextAnchor> {
    let (vertical, horizontal) = alignment.split_once(' ')?;
    Some(TextAnchor {
        horizontal: match horizontal {
            "left" => HorizontalAnchor::Left,
            "centre" | "center" => HorizontalAnchor::Center,
            "right" => HorizontalAnchor::Right,
            _ => return None,
        },
        vertical: match vertical {
            "top" => VerticalAnchor::Top,
            "middle" => VerticalAnchor::Middle,
            "baseline" => VerticalAnchor::Baseline,
            "bottom" => VerticalAnchor::Bottom,
            _ => return None,
        },
    })
}

/// The attributes of a text literal. A simple instance states the name of the
/// representation item before them; some writers leave it out.
fn text_literal(record: &RawRecord) -> Option<TextLiteral<'_>> {
    let partial = record
        .partials
        .iter()
        .find(|partial| partial.name == "TEXT_LITERAL")
        .or_else(|| {
            record.partials.iter().find(|partial| {
                partial.name.starts_with("TEXT_LITERAL_WITH_")
                    || partial.name == "DRAUGHTING_TEXT_LITERAL_WITH_DELINEATION"
            })
        })?;
    let named = record.simple_name().is_some()
        && matches!(partial.parameters.get(1), Some(Value::String(_)));
    let parameters = partial.parameters.get(usize::from(named)..)?;
    Some(TextLiteral {
        text: parameters.first()?,
        placement: parameters.get(1).and_then(ValueExt::reference),
        alignment: parameters.get(2),
        path: parameters.get(3).and_then(ValueExt::enumeration),
        font: parameters.get(4).and_then(ValueExt::reference),
    })
}

fn composite_text(record: &RawRecord) -> Option<&Value> {
    if record.simple_name().is_some() {
        let name = record.simple_name()?;
        return name
            .starts_with("COMPOSITE_TEXT")
            .then(|| record.parameter(1))?;
    }
    named_parameter(record, "COMPOSITE_TEXT", 0)
}

/// The mapping source and target of an annotation text or symbol.
fn annotation_map(record: &RawRecord) -> Option<(u64, u64)> {
    record.partials.iter().find(|partial| {
        partial.name == "ANNOTATION_SYMBOL" || partial.name.starts_with("ANNOTATION_TEXT")
    })?;
    let parameters = match record.simple_name() {
        Some(_) => record.parameters().get(1..)?,
        None => &record.partial("MAPPED_ITEM")?.parameters,
    };
    Some((
        parameters.first()?.reference()?,
        parameters.get(1)?.reference()?,
    ))
}

/// The origin and the representation of a representation map.
fn map_source(record: &RawRecord) -> Option<(u64, u64)> {
    let parameters = match record.partial("REPRESENTATION_MAP") {
        Some(partial) => partial.parameters.as_slice(),
        None => record.parameters(),
    };
    Some((
        parameters.first()?.reference()?,
        parameters.get(1)?.reference()?,
    ))
}

fn symbol_placement(record: &RawRecord) -> Option<u64> {
    let simple = record.simple_name().is_some();
    named_parameter(record, "SYMBOL_TARGET", usize::from(simple))?.reference()
}

/// The placement of a glyph, of a defined symbol, or of an annotation
/// placeholder.
fn glyph_placement(exchange: &Exchange, record: &RawRecord) -> Option<u64> {
    let simple = usize::from(record.simple_name().is_some());
    if let Some(value) = named_parameter(record, "DEFINED_CHARACTER_GLYPH", simple + 1) {
        return value.reference();
    }
    if let Some(value) = named_parameter(record, "DEFINED_SYMBOL", simple + 1) {
        return symbol_placement(exchange.records().get(value.reference()?)?);
    }
    let elements = named_parameter(record, "GEOMETRIC_SET", simple).and_then(ValueExt::list)?;
    let mut placements = elements
        .iter()
        .filter_map(ValueExt::reference)
        .filter(|id| {
            let record = exchange.records().get(*id);
            record.is_some_and(|record| record.partial("AXIS2_PLACEMENT_3D").is_some())
        });
    let placement = placements.next()?;
    placements.next().is_none().then_some(placement)
}

fn placed_within(within: Option<Located>, own: Option<Located>) -> Option<Located> {
    match (within, own) {
        (Some(within), Some(own)) => {
            let transform = within.transform.compose(own.transform).ok()?;
            Some(Located {
                transform,
                turned: within.turned || own.turned,
                ..within
            })
        }
        (within, own) => own.or(within),
    }
}

/// The transform of mapped items to the coordinates that hold the target.
fn mapped_within(target: Option<Located>, origin: Option<Located>) -> Option<Located> {
    let target = target?;
    let origin = origin?;
    let inverse = origin.transform.try_inverse_affine().ok()?;
    let transform = target.transform.compose(inverse).ok()?;
    Some(Located {
        transform,
        turned: target.turned || origin.turned,
        ..target
    })
}
