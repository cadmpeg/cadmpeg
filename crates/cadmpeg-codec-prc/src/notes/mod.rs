// SPDX-License-Identifier: Apache-2.0
//! Markups and leaders as neutral PMI: kind, text, drawing, targets, and the
//! datums, dimensions and geometric tolerances whose text has a fixed form.
//!
//! Every markup and every leader without a markup gives one presentation
//! annotation. Run this after product definitions, topology, and saved views
//! are in the document.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod drawing;
mod fonts;
mod kinds;
mod links;
mod semantic;
#[cfg(test)]
mod tests;
mod text;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{CurveId, PmiId, SavedViewId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, GeometricToleranceKind, Placement, PmiAnnotation, PmiDefinition,
    PmiDimensionKind, PmiTarget, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, PositiveLength};
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, Meshed, Tessellation, TessellationMesh,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;

use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::{ReferenceData, ReferenceOnPrcBase};
use crate::model::tess::TessItem;
use crate::model::PrcStreamModel;
use crate::product::ProductTree;
use crate::read::tess::markup::MarkupBlockMode;

use self::drawing::{resolve_drawing, Drawing, DrawnText, DrawnTriangle};
use self::fonts::{flatten_fonts, FontEntry};
use self::kinds::{
    MarkupKind, MarkupSubtype, GRAPHICS_REMOVED, GRAPHICS_SHOW, MARKUP_TESS_HAS_FRAME,
    MARKUP_TESS_IS_HIDDEN,
};
use self::links::{Index, Key, Links, Owner, Placed};
use self::semantic::{parse_semantic, precedence_from_index, ParsedGdtSegment, ParsedSemantic};

/// Problems counted over one stream, so the report carries one note for each.
#[derive(Default)]
struct Tally {
    unresolved_links: usize,
    faces_by_order: usize,
    screen_space: usize,
    unsupported: usize,
    text_only: usize,
    lengths_omitted: usize,
    view_items: usize,
    /// Linked items whose markup or leader follows its target.
    following: BTreeSet<Key>,
}

/// One drawing emitted into the document.
#[derive(Default)]
struct Emitted {
    curves: Vec<CurveId>,
    triangles: Vec<DrawnTriangle>,
    texts: Vec<DrawnText>,
    screen_space: usize,
    unsupported: usize,
    behavior: Option<u8>,
}

/// A geometric tolerance that waits until every datum is known.
struct PendingTolerance {
    owner: Owner,
    item: usize,
    presentation: PmiId,
    /// Where `presentation` stands among the annotations of the document.
    presentation_at: usize,
    name: Option<String>,
    targets: Vec<InstanceTarget<PmiTarget>>,
    markups: Vec<Key>,
    segments: Vec<ParsedGdtSegment>,
}

/// Adds to a count of records; a count of records in memory cannot overflow.
fn add(count: &mut usize, by: usize) {
    if let Some(next) = count.checked_add(by) {
        *count = next;
    }
}

struct Lowering<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    stream: usize,
    model: &'a PrcStreamModel,
    mm_per_unit: f64,
    tree: &'a ProductTree,
    index: Index<'a>,
    fonts: Vec<Vec<FontEntry>>,
    tally: Tally,
    /// Datum annotations by owner and letter.
    datums: BTreeMap<(Owner, String), PmiId>,
    dimensions: BTreeMap<Key, PmiId>,
    view_settings: BTreeMap<Key, (Vec<SavedViewId>, Vec<SavedViewId>)>,
}

/// Lowers the markups and leaders of one stream into `ir`.
pub(crate) fn lower_notes(
    ctx: &DecodeContext<'_>,
    stream: usize,
    model: &PrcStreamModel,
    tree: &ProductTree,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mm_per_unit = tree.unit_mm;
    if !mm_per_unit.is_finite() || mm_per_unit <= 0.0 {
        return Err(CodecError::malformed(
            "PRC model unit must be a positive number of millimetres",
        ));
    }
    let mut lowering = Lowering {
        ctx,
        stream,
        model,
        mm_per_unit,
        tree,
        index: Index::new(model, ir),
        fonts: model
            .file_structures
            .iter()
            .map(|fs| flatten_fonts(fs.globals.as_ref()))
            .collect(),
        tally: Tally::default(),
        datums: BTreeMap::new(),
        dimensions: BTreeMap::new(),
        view_settings: BTreeMap::new(),
    };
    lowering.collect_views(ir)?;

    let mut markups: Vec<(Key, Owner, usize)> = lowering
        .index
        .markups
        .iter()
        .map(|(key, placed)| (*key, placed.owner, placed.item))
        .collect();
    markups.sort_by_key(|(_, owner, item)| (*owner, *item));

    let mut drawn_leaders = BTreeSet::new();
    let mut tolerances = Vec::new();
    for (key, _, _) in markups {
        lowering.markup(key, ir, &mut drawn_leaders, &mut tolerances, losses)?;
    }
    for tolerance in tolerances {
        lowering.tolerance(tolerance, ir, losses)?;
    }
    let standalone: Vec<Key> = lowering
        .index
        .leaders
        .keys()
        .filter(|key| !drawn_leaders.contains(*key))
        .copied()
        .collect();
    for key in standalone {
        lowering.leader(key, ir, losses)?;
    }
    lowering.report(losses);
    Ok(())
}

impl Lowering<'_, '_> {
    /// Records, for each markup, the saved views that show or hide it.
    fn collect_views(&mut self, ir: &CadIr) -> Result<(), CodecError> {
        let views: BTreeSet<&SavedViewId> = ir.model.saved_views.iter().map(|v| &v.id).collect();
        for (fs, structure) in self.model.file_structures.iter().enumerate() {
            let Some(tree) = structure.tree.as_ref() else {
                continue;
            };
            let parts = tree
                .parts
                .iter()
                .enumerate()
                .map(|(i, part)| ("part", i, &part.views));
            let products = tree
                .products
                .iter()
                .enumerate()
                .map(|(i, product)| ("occ", i, &product.views));
            for (kind, position, owned) in parts.chain(products) {
                for (number, view) in owned.iter().enumerate() {
                    let Ok(id) = ids::saved_view_id(self.stream, fs, kind, position, number) else {
                        continue;
                    };
                    let mut shown = BTreeSet::new();
                    let mut hidden = BTreeSet::new();
                    let mut walked = BTreeSet::new();
                    for reference in view.annotations.iter().chain(&view.linked_items) {
                        let key = self.index.key(fs, reference);
                        let Some(item) = self.index.linked_item(key) else {
                            let before = shown.len();
                            self.index.annotated_markups(key, &mut walked, &mut shown);
                            if shown.len() == before {
                                add(&mut self.tally.view_items, 1);
                            }
                            continue;
                        };
                        match item.reference.as_ref() {
                            Some(ReferenceData::PrcBase(base))
                                if base.target_type
                                    == crate::model::common::prc_type::MKP_MARKUP =>
                            {
                                let markup = self.index.key(key.file_structure, base);
                                if visible(item.base.graphics.behavior_bit_field, None) {
                                    shown.insert(markup);
                                } else {
                                    hidden.insert(markup);
                                }
                            }
                            // Visibility of parts and geometry in a view.
                            _ => add(&mut self.tally.view_items, 1),
                        }
                    }
                    if !views.contains(&id) {
                        continue;
                    }
                    // A view repeats the markups of a set it names.
                    for listed in [shown.len(), hidden.len()] {
                        self.ctx
                            .charge_entities(u64_from_index(listed), "PRC view markup")?;
                    }
                    for markup in shown.difference(&hidden) {
                        self.view_settings
                            .entry(*markup)
                            .or_default()
                            .0
                            .push(id.clone());
                    }
                    for markup in &hidden {
                        self.view_settings
                            .entry(*markup)
                            .or_default()
                            .1
                            .push(id.clone());
                    }
                }
            }
        }
        Ok(())
    }

    /// Adds the drawing that tessellation `biased` of file structure `fs`
    /// holds to `emitted`, with curve identities made from `label`.
    fn draw(
        &mut self,
        fs: usize,
        biased: u32,
        label: &str,
        emitted: &mut Emitted,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let Some(position) = biased.checked_sub(1) else {
            return Ok(());
        };
        let Some(structure) = self.model.file_structures.get(fs) else {
            return Ok(());
        };
        let item = structure
            .tessellation
            .as_ref()
            .and_then(|section| section.items.get(usize::try_from(position).ok()?));
        let Some(TessItem::Markup(tess)) = item else {
            losses.push(PrcLossCode::MarkupTessIncomplete.note(format!(
                "PRC {label} names tessellation {position}, which is not a markup drawing that was read"
            )));
            return Ok(());
        };
        let colors = structure
            .globals
            .as_ref()
            .map_or(&[][..], |g| g.colors.as_slice());
        let fonts = self.fonts.get(fs).map_or(&[][..], Vec::as_slice);
        let Some(drawing) = resolve_drawing(self.ctx, tess, colors, fonts, label, losses)? else {
            return Ok(());
        };
        let Drawing {
            polylines,
            triangles,
            texts,
            screen_space,
            unsupported,
            behavior,
        } = drawing;
        for stored in polylines {
            let points: Vec<FinitePoint3> = stored
                .iter()
                .filter_map(|&point| self.point(point))
                .collect();
            // A stroke that loses a point, or holds no segment, is a
            // primitive that is not transferred.
            if points.len() < stored.len() || points.len() < 2 {
                add(&mut emitted.unsupported, 1);
            }
            if points.len() < 2 {
                continue;
            }
            let Ok(members) = NonEmptyMembers::try_from(points) else {
                continue;
            };
            let Ok(polyline) = PolylineCurve::from_checked_samples(
                PolylineSamples::Unparameterized { points: members },
                None,
            ) else {
                add(&mut emitted.unsupported, 1);
                continue;
            };
            let id = CurveId::mint(format!(
                "prc:model:curve#s{}-{label}-p{}",
                self.stream,
                emitted.curves.len()
            ))
            .map_err(|e| CodecError::malformed(format_args!("prc markup curve id: {e}")))?;
            self.ctx.charge_entities(1, "PRC markup curve")?;
            ir.geometry.curves.push(Curve::new(
                id.clone(),
                CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)),
            ));
            emitted.curves.push(id);
        }
        for triangle in triangles {
            if triangle
                .corners
                .iter()
                .all(|&corner| self.point(corner).is_some())
            {
                emitted.triangles.push(triangle);
            } else {
                add(&mut emitted.unsupported, 1);
            }
        }
        emitted.texts.extend(texts);
        add(&mut emitted.screen_space, screen_space);
        add(&mut emitted.unsupported, unsupported);
        emitted.behavior.get_or_insert(behavior);
        Ok(())
    }

    fn point(&self, point: [f64; 3]) -> Option<FinitePoint3> {
        FinitePoint3::new(Point3 {
            x: point[0] * self.mm_per_unit,
            y: point[1] * self.mm_per_unit,
            z: point[2] * self.mm_per_unit,
        })
    }

    fn mesh(
        &self,
        label: &str,
        presentation: &PmiId,
        drawn: &[DrawnTriangle],
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        let mut vertices = Vec::new();
        let mut triangles = Vec::new();
        let mut colors = Vec::new();
        let mut colored = false;
        for triangle in drawn {
            let corners = triangle.corners.map(|corner| self.point(corner));
            let ([Some(a), Some(b), Some(c)], Ok(base)) = (corners, u32::try_from(vertices.len()))
            else {
                continue;
            };
            let (Some(second), Some(third)) = (base.checked_add(1), base.checked_add(2)) else {
                break;
            };
            let color = triangle.color.and_then(|c| Color::new(c.r, c.g, c.b, 1.0));
            colored |= color.is_some();
            colors.extend(color.or_else(|| Color::new(0.0, 0.0, 0.0, 1.0)));
            vertices.extend([a, b, c]);
            triangles.push([base, second, third]);
        }
        if triangles.is_empty() {
            return Ok(());
        }
        let id = TessellationId::mint(format!("prc:model:tessellation#s{}-{label}", self.stream))
            .map_err(|e| CodecError::malformed(format_args!("prc markup mesh id: {e}")))?;
        let mut mesh = Tessellation::from_parts(
            id,
            TessellationMesh::List {
                vertices,
                triangles,
            },
            Vec::new(),
        )
        .map_err(|e| CodecError::malformed(format_args!("prc markup mesh: {e}")))?
        .with_of(Meshed::Presentation {
            presentation: presentation.clone(),
        });
        if colored {
            let mut values = MeshColors::new(ColorAddressing::Triangle);
            values.values = colors;
            mesh = mesh
                .with_colors(Some(values))
                .map_err(|e| CodecError::malformed(format_args!("prc markup mesh colors: {e}")))?;
        }
        self.ctx.charge_entities(1, "PRC markup mesh")?;
        ir.model.tessellations.push(mesh);
        Ok(())
    }

    fn id(&self, owner: Owner, kind: &str, item: usize) -> Result<PmiId, CodecError> {
        ids::pmi_id(
            self.stream,
            owner.file_structure,
            owner.kind,
            owner.index,
            kind,
            item,
        )
    }

    /// The product definition whose coordinates the records of `owner` use.
    fn definition(&self, owner: Owner) -> Option<String> {
        let id = if owner.kind == "part" {
            ids::product_def_part_id(self.stream, owner.file_structure, owner.index).ok()?
        } else {
            self.tree
                .occurrence_definitions
                .get(&(owner.file_structure, owner.index))?
                .clone()
        };
        self.index
            .has_definition(&id)
            .then(|| id.as_str().to_owned())
    }

    fn annotation(
        &self,
        id: PmiId,
        name: Option<String>,
        targets: Vec<InstanceTarget<PmiTarget>>,
        definition: PmiDefinition,
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        for count in [targets.len(), 1] {
            self.ctx
                .charge_entities(u64_from_index(count), "PRC PMI annotation")?;
        }
        let mut annotation = PmiAnnotation::new(id, targets, definition);
        annotation.name = name;
        ir.model.pmi.push(annotation);
        Ok(())
    }

    fn markup(
        &mut self,
        key: Key,
        ir: &mut CadIr,
        drawn_leaders: &mut BTreeSet<Key>,
        tolerances: &mut Vec<PendingTolerance>,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let Some(&Placed {
            owner,
            item,
            record: markup,
        }) = self.index.markups.get(&key)
        else {
            return Ok(());
        };
        let fs = owner.file_structure;
        let label = format!("f{fs}-{}-{}-mkp-{item}", owner.kind, owner.index);
        let kind = MarkupKind::from_raw(markup.kind);
        let subtype = MarkupSubtype::from_raw(kind, markup.subtype);

        let mut links = Links::default();
        for reference in &markup.linked_items {
            let linked = self.index.key(fs, reference);
            if self
                .index
                .linked_item(linked)
                .is_some_and(|item| item.markup_follows_target)
            {
                self.tally.following.insert(linked);
            }
            self.index
                .resolve((self.stream, fs), self.tree, reference, &mut links);
        }
        let mut emitted = Emitted::default();
        self.draw(
            fs,
            markup.biased_index_tessellation,
            &label,
            &mut emitted,
            ir,
            losses,
        )?;
        for reference in &markup.leaders {
            let leader_key = self.index.key(fs, reference);
            let Some(&Placed { record: leader, .. }) = self.index.leaders.get(&leader_key) else {
                add(&mut self.tally.unresolved_links, 1);
                continue;
            };
            drawn_leaders.insert(leader_key);
            let leader_fs = leader_key.file_structure;
            for end in [&leader.first_linked_item, &leader.second_linked_item]
                .into_iter()
                .flatten()
            {
                self.note_leader_link(leader_fs, end);
                self.index
                    .resolve((self.stream, leader_fs), self.tree, end, &mut links);
            }
            self.draw(
                leader_fs,
                leader.biased_index_tessellation,
                &label,
                &mut emitted,
                ir,
                losses,
            )?;
        }

        let presentation_id = self.id(owner, "mkp", item)?;
        self.mesh(&label, &presentation_id, &emitted.triangles, ir)?;

        let name = non_empty(&markup.base.ref_base.base.name);
        let lines = text::lines(&emitted.texts);
        let shown = text::join_lines(&lines);
        let words: Vec<String> = lines.into_iter().flatten().collect();
        let targets: Vec<InstanceTarget<PmiTarget>> = links
            .targets
            .iter()
            .cloned()
            .map(InstanceTarget::new)
            .collect();
        add(&mut self.tally.unresolved_links, links.unresolved);
        add(&mut self.tally.faces_by_order, links.faces_by_order);
        add(
            &mut self.tally.screen_space,
            usize::from(emitted.screen_space > 0),
        );
        add(
            &mut self.tally.unsupported,
            usize::from(emitted.unsupported > 0),
        );

        let mut semantics = Vec::new();
        let mut states_data = false;
        match parse_semantic(kind, subtype, &words) {
            Some(ParsedSemantic::Datum { identification }) => {
                let id = self.id(owner, "datum", item)?;
                self.datums
                    .entry((owner, identification.as_str().to_owned()))
                    .or_insert_with(|| id.clone());
                self.annotation(
                    id.clone(),
                    name.clone(),
                    targets.clone(),
                    PmiDefinition::Datum {
                        identification: Some(identification),
                    },
                    ir,
                )?;
                semantics.push(id);
                states_data = true;
            }
            Some(ParsedSemantic::Dimension(dimension)) => {
                let id = self.id(owner, "dim", item)?;
                if dimension.dimension != PmiDimensionKind::Angular {
                    add(&mut self.tally.lengths_omitted, 1);
                }
                self.annotation(
                    id.clone(),
                    name.clone(),
                    targets.clone(),
                    PmiDefinition::Dimension(*dimension),
                    ir,
                )?;
                self.dimensions.insert(key, id.clone());
                semantics.push(id);
                states_data = true;
            }
            Some(ParsedSemantic::GeometricTolerance(segments)) => {
                tolerances.push(PendingTolerance {
                    owner,
                    item,
                    presentation: presentation_id.clone(),
                    presentation_at: 0,
                    name: name.clone(),
                    targets: targets.clone(),
                    markups: links.markups.clone(),
                    segments,
                });
                states_data = true;
            }
            None => {
                if matches!(
                    kind,
                    MarkupKind::Dimension | MarkupKind::Gdt | MarkupKind::Datum
                ) && !words.is_empty()
                {
                    add(&mut self.tally.text_only, 1);
                }
            }
        }

        let (placement, text_style) = self.text_placement(&emitted.texts);
        let mut presentation =
            Presentation::new((!shown.is_empty()).then_some(shown), placement, semantics);
        presentation.form = Some(form(kind));
        presentation.text_style = text_style;
        presentation.curves = emitted.curves;

        let mut settings = NativeOptions::new();
        settings.insert(
            cadmpeg_ir::codec_name!("prc:markup_type"),
            NativeOption::text(kind.as_str()),
        );
        settings.insert(
            cadmpeg_ir::codec_name!("prc:markup_type_raw"),
            NativeOption::unsigned(u64::from(markup.kind)),
        );
        settings.insert(
            cadmpeg_ir::codec_name!("prc:markup_subtype"),
            NativeOption::text(subtype.as_str()),
        );
        settings.insert(
            cadmpeg_ir::codec_name!("prc:markup_subtype_raw"),
            NativeOption::unsigned(u64::from(markup.subtype)),
        );
        settings.insert(
            cadmpeg_ir::codec_name!("prc:drawing_only"),
            NativeOption::Bool(Dimension::Literal(!states_data)),
        );
        if let Some(definition) = self.definition(owner) {
            settings.insert(
                cadmpeg_ir::codec_name!("prc:definition"),
                NativeOption::text(definition),
            );
        }
        if let Some(behavior) = emitted.behavior {
            if behavior & MARKUP_TESS_HAS_FRAME != 0 {
                settings.insert(
                    cadmpeg_ir::codec_name!("prc:markup_has_frame"),
                    NativeOption::Bool(Dimension::Literal(true)),
                );
            }
        }
        if let Some(font) = emitted.texts.iter().find_map(|t| t.font.as_ref()) {
            settings.insert(
                cadmpeg_ir::codec_name!("prc:font_charset"),
                NativeOption::text(font.charset_name()),
            );
            settings.insert(
                cadmpeg_ir::codec_name!("prc:font_size"),
                NativeOption::unsigned(u64::from(font.size)),
            );
            settings.insert(
                cadmpeg_ir::codec_name!("prc:font_attributes"),
                NativeOption::unsigned(u64::from(font.attributes)),
            );
        }
        if emitted
            .texts
            .first()
            .is_some_and(|t| t.mode == MarkupBlockMode::FaceView)
        {
            settings.insert(
                cadmpeg_ir::codec_name!("prc:face_view"),
                NativeOption::Bool(Dimension::Literal(true)),
            );
        }
        if let Some(sets) = self.index.sets_of.get(&key) {
            settings.insert(
                cadmpeg_ir::codec_name!("prc:annotation_sets"),
                NativeOption::List(sets.iter().map(NativeOption::text).collect()),
            );
        }
        if let Some((shown_in, hidden_in)) = self.view_settings.get(&key) {
            for (setting, views) in [
                (cadmpeg_ir::codec_name!("prc:shown_in_views"), shown_in),
                (cadmpeg_ir::codec_name!("prc:hidden_in_views"), hidden_in),
            ] {
                if !views.is_empty() {
                    settings.insert(
                        setting,
                        NativeOption::List(
                            views
                                .iter()
                                .map(|view| NativeOption::text(view.as_str()))
                                .collect(),
                        ),
                    );
                }
            }
        }

        self.ctx.charge_entities(1, "PRC markup presentation")?;
        if let Some(pending) = tolerances
            .last_mut()
            .filter(|pending| pending.presentation == presentation_id)
        {
            pending.presentation_at = ir.model.pmi.len();
        }
        let mut annotation = PmiAnnotation::new(
            presentation_id,
            targets,
            PmiDefinition::Presentation(presentation),
        );
        annotation.name = name;
        annotation.visible = Some(visible(
            markup.base.graphics.behavior_bit_field,
            emitted.behavior,
        ));
        annotation.source_settings = settings;
        ir.model.pmi.push(annotation);
        Ok(())
    }

    fn tolerance(
        &mut self,
        pending: PendingTolerance,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let PendingTolerance {
            owner,
            item,
            presentation,
            presentation_at,
            name,
            mut targets,
            markups,
            segments,
        } = pending;
        for annotation in markups.iter().filter_map(|key| self.dimensions.get(key)) {
            targets.push(InstanceTarget::new(PmiTarget::Annotation {
                annotation: annotation.clone(),
            }));
        }
        let mut emitted: Vec<PmiId> = Vec::new();
        let mut previous: Option<(GeometricToleranceKind, PmiId)> = None;
        for (number, segment) in segments.into_iter().enumerate() {
            let mut references = Vec::new();
            let mut complete = true;
            for (position, compartment) in segment.datum_compartments.iter().enumerate() {
                for (letter, modifiers) in compartment {
                    match (
                        precedence_from_index(position),
                        self.datums.get(&(owner, letter.clone())),
                    ) {
                        (Some(precedence), Some(datum)) => {
                            let mut reference = DatumReference::new(datum.clone(), precedence);
                            reference.modifiers.clone_from(modifiers);
                            references.push(reference);
                        }
                        _ => complete = false,
                    }
                }
            }
            if !complete {
                // A frame that names a datum without a datum record states
                // more than the neutral records can hold, so it stays text.
                losses.push(PrcLossCode::PmiSemanticsUnavailable.note(format!(
                    "PRC geometric tolerance {item} of file structure {} names a datum that no datum markup defines",
                    owner.file_structure
                )));
                continue;
            }
            let system = if references.is_empty() {
                None
            } else {
                let id = self.id(owner, &format!("ds-{number}"), item)?;
                self.annotation(
                    id.clone(),
                    None,
                    Vec::new(),
                    PmiDefinition::DatumSystem { references },
                    ir,
                )?;
                Some(id)
            };
            let zones = if segment.diameter_zone {
                vec![ToleranceZone::new(ToleranceZoneForm::CylindricalOrCircular)]
            } else {
                Vec::new()
            };
            let id = self.id(owner, &format!("gdt-{number}"), item)?;
            let kind = segment.kind.clone();
            self.annotation(
                id.clone(),
                name.clone(),
                targets.clone(),
                PmiDefinition::GeometricTolerance {
                    tolerance: segment.kind,
                    magnitude: None,
                    defined_unit: None,
                    defined_area_unit: None,
                    defined_area_second_unit: None,
                    datum_system: system,
                    modifiers: segment.modifiers,
                    displacement: None,
                    maximum_upper: None,
                    composite_of: previous
                        .as_ref()
                        .filter(|(earlier, _)| *earlier == kind)
                        .map(|(_, id)| id.clone()),
                    zones,
                },
                ir,
            )?;
            add(&mut self.tally.lengths_omitted, 1);
            previous = Some((kind, id.clone()));
            emitted.push(id);
        }
        if let Some(PmiAnnotation {
            definition: PmiDefinition::Presentation(shown),
            source_settings,
            ..
        }) = ir
            .model
            .pmi
            .get_mut(presentation_at)
            .filter(|a| a.id == presentation)
        {
            if emitted.is_empty() {
                source_settings.insert(
                    cadmpeg_ir::codec_name!("prc:drawing_only"),
                    NativeOption::Bool(Dimension::Literal(true)),
                );
            }
            shown.semantics.extend(emitted);
        }
        Ok(())
    }

    /// A leader that no markup of the stream lists.
    fn leader(
        &mut self,
        key: Key,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let Some(&Placed {
            owner,
            item,
            record: leader,
        }) = self.index.leaders.get(&key)
        else {
            return Ok(());
        };
        let fs = owner.file_structure;
        let label = format!("f{fs}-{}-{}-ldr-{item}", owner.kind, owner.index);
        let mut links = Links::default();
        for end in [&leader.first_linked_item, &leader.second_linked_item]
            .into_iter()
            .flatten()
        {
            self.note_leader_link(key.file_structure, end);
            self.index
                .resolve((self.stream, fs), self.tree, end, &mut links);
        }
        add(&mut self.tally.unresolved_links, links.unresolved);
        let mut emitted = Emitted::default();
        self.draw(
            fs,
            leader.biased_index_tessellation,
            &label,
            &mut emitted,
            ir,
            losses,
        )?;
        add(
            &mut self.tally.unsupported,
            usize::from(emitted.unsupported > 0),
        );
        let id = self.id(owner, "leader", item)?;
        self.mesh(&label, &id, &emitted.triangles, ir)?;
        let mut presentation = Presentation::new(None, None, Vec::new());
        presentation.form = Some(PresentationForm::Leader { path: Vec::new() });
        presentation.curves = emitted.curves;
        self.ctx.charge_entities(1, "PRC leader")?;
        let mut annotation = PmiAnnotation::new(
            id,
            links.targets.into_iter().map(InstanceTarget::new).collect(),
            PmiDefinition::Presentation(presentation),
        );
        annotation.name = non_empty(&leader.base.ref_base.base.name);
        annotation.visible = Some(visible(
            leader.base.graphics.behavior_bit_field,
            emitted.behavior,
        ));
        annotation.source_settings.insert(
            cadmpeg_ir::codec_name!("prc:drawing_only"),
            NativeOption::Bool(Dimension::Literal(true)),
        );
        ir.model.pmi.push(annotation);
        Ok(())
    }

    /// The plane and style of the first text run.
    fn text_placement(&self, texts: &[DrawnText]) -> (Option<Placement>, Option<TextStyle>) {
        let Some(first) = texts.first() else {
            return (None, None);
        };
        let m = &first.matrix;
        let scale = (m[4] * m[4] + m[5] * m[5] + m[6] * m[6]).sqrt();
        let style =
            PositiveLength::new(first.height * scale * self.mm_per_unit).map(|height| TextStyle {
                height: Some(height),
                font_family: first.font.as_ref().and_then(|font| non_empty(&font.name)),
                ..TextStyle::new()
            });
        if first.mode != MarkupBlockMode::None {
            return (self.point(first.block_origin).map(Placement::Point), style);
        }
        // Text scales along its own axes; the plane keeps their directions.
        let mut axes = [[m[0], m[1], m[2]], [m[4], m[5], m[6]], [m[8], m[9], m[10]]];
        for axis in &mut axes {
            let length = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
            if length > 0.0 {
                *axis = axis.map(|v| v / length);
            }
        }
        let Some(origin) = self.point([m[12], m[13], m[14]]) else {
            return (None, style);
        };
        let at = origin.get();
        let rows = [
            [axes[0][0], axes[1][0], axes[2][0], at.x],
            [axes[0][1], axes[1][1], axes[2][1], at.y],
            [axes[0][2], axes[1][2], axes[2][2], at.z],
        ];
        let plane = Transform::affine(rows).filter(Transform::is_proper_rigid);
        (
            Some(plane.map_or(Placement::Point(origin), Placement::plane)),
            style,
        )
    }

    fn note_leader_link(&mut self, fs: usize, reference: &ReferenceOnPrcBase) {
        let linked = self.index.key(fs, reference);
        if self
            .index
            .linked_item(linked)
            .is_some_and(|item| item.leader_follows_target)
        {
            self.tally.following.insert(linked);
        }
    }

    fn report(&self, losses: &mut Vec<LossNote>) {
        let tally = &self.tally;
        let mut note = |count: usize, code: PrcLossCode, text: &str| {
            if count > 0 {
                losses.push(code.note(format!("PRC: {count} {text}")));
            }
        };
        note(
            tally.unresolved_links,
            PrcLossCode::MarkupLinkUnresolved,
            "markup link(s) have no neutral target and keep the source identity only",
        );
        note(
            tally.faces_by_order,
            PrcLossCode::MarkupFaceOrderAssumed,
            "markup link(s) take the face index as the position of the face in its body",
        );
        note(
            tally.screen_space,
            PrcLossCode::MarkupScreenSpaceOnly,
            "markup(s) draw strokes in screen blocks, which have no place in model space",
        );
        note(
            tally.unsupported,
            PrcLossCode::MarkupPrimitiveUnsupported,
            "markup(s) draw symbols or other primitives that are not transferred",
        );
        note(
            tally.text_only,
            PrcLossCode::PmiSemanticsUnavailable,
            "dimension, datum, or tolerance markup(s) have text of no fixed form and stay text",
        );
        note(
            tally.lengths_omitted,
            PrcLossCode::MarkupValueUnitUnstated,
            "length value(s) stay in the markup text, whose unit the file does not state",
        );
        note(
            tally.view_items,
            PrcLossCode::ViewMetadataOmitted,
            "view item(s) show or hide model parts, which saved views cannot state",
        );
        note(
            tally.following.len(),
            PrcLossCode::MarkupFollowStateOmitted,
            "markup or leader link(s) hide or delete with their target, which is not transferred",
        );
    }
}

fn form(kind: MarkupKind) -> PresentationForm {
    match kind {
        MarkupKind::Balloon => PresentationForm::Balloon { tip: None },
        MarkupKind::CircleCenter => PresentationForm::CenterMark { radius: None },
        MarkupKind::Arrow => PresentationForm::Leader { path: Vec::new() },
        MarkupKind::Welding | MarkupKind::Fastener | MarkupKind::Locator => {
            PresentationForm::Symbol
        }
        _ => PresentationForm::Note,
    }
}

fn visible(graphics: u16, tessellation: Option<u8>) -> bool {
    graphics & GRAPHICS_SHOW != 0
        && graphics & GRAPHICS_REMOVED == 0
        && tessellation.is_none_or(|b| b & MARKUP_TESS_IS_HIDDEN == 0)
}

fn non_empty(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}
