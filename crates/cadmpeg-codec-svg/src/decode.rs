// SPDX-License-Identifier: Apache-2.0
//! W3C SVG inspection, dialect classification, and CADIR v11 lowering.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, DecodeDepth, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{CodecError, ContainerEntry};
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::design::construction::{Construction, FrameValue};
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId, SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, Sketch,
    SketchEntity, SketchLoop, SketchOrigin, SketchPlane, SketchSolve, SketchText, TextAlign,
    TextContent, TextHorizontalBox, TextLayout,
};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::BoundaryUse;
use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, LineCurve};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CurveId, EdgeId, LayerId, PointId,
    ProductDefinitionId, RegionId, ShellId, VertexId,
};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::scalar::{
    Angle, FinitePoint2, FinitePoint3, Length, ParameterInterval, PositiveLength, UnitVector2,
    UnitVector3,
};
use cadmpeg_ir::topology::{
    Body, BodyKind, Color, Edge, EdgeCarrier, EdgeEnds, Point, Region, Shell, Vertex,
};
use cadmpeg_ir::{
    CadIr, ContainerKind, ContainerSummary, ExternalDocument, SourceFidelity, SourceMeta,
};

use crate::css::{ResolvedAppearance, Rgba, TextAnchor};
use crate::dialect;
use crate::loops::LoopRole;
use crate::parse::{self, LoweredCurve, ParsedSvg, SvgGroup};

const TOP_ELEMENT_LIMIT: usize = 12;

pub(crate) fn classify(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<DialectLayers, CodecError> {
    let parsed = parse::parse_svg(ctx, root, true)?;
    let (_, layers) = dialect::classify(
        parsed.metadata.version_attr.as_deref(),
        parsed.metadata.base_profile.as_deref(),
        parsed.metadata.doctype.as_deref(),
    );
    Ok(layers)
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let parsed = parse::parse_svg(ctx, root, false)?;
    let (version, layers) = dialect::classify(
        parsed.metadata.version_attr.as_deref(),
        parsed.metadata.base_profile.as_deref(),
        parsed.metadata.doctype.as_deref(),
    );
    let losses = parse::collect_losses(&parsed, version.is_none());

    let mut root_attrs = BTreeMap::new();
    if let Some(v) = version {
        root_attrs.insert("svg_version".to_owned(), v.label().to_owned());
    }
    if let Some(w) = &parsed.metadata.width_raw {
        root_attrs.insert("width".to_owned(), w.clone());
    }
    if let Some(h) = &parsed.metadata.height_raw {
        root_attrs.insert("height".to_owned(), h.clone());
    }
    if let Some(vb) = parsed.metadata.view_box {
        root_attrs.insert(
            "view_box".to_owned(),
            format!("{} {} {} {}", vb.min_x, vb.min_y, vb.width, vb.height),
        );
    }
    root_attrs.insert(
        "curve_count".to_owned(),
        parsed.root_group.total_curves().to_string(),
    );
    root_attrs.insert(
        "loop_count".to_owned(),
        parsed.root_group.total_loops().to_string(),
    );
    root_attrs.insert(
        "group_count".to_owned(),
        parsed.root_group.total_groups().to_string(),
    );
    let top = top_elements(&parsed.counts.element_counts);
    if !top.is_empty() {
        root_attrs.insert("top_elements".to_owned(), top);
    }

    let entries = vec![ContainerEntry {
        name: "svg".to_owned(),
        role: ContainerRole::Document,
        storage: EntryStorage::unreported(VerbatimLabel::None),
        attributes: root_attrs,
    }];

    let notes = vec![format!(
        "dialect {}; {} curve(s), {} closed loop(s)",
        layers.primary().dialect(),
        parsed.root_group.total_curves(),
        parsed.root_group.total_loops(),
    )];

    Ok(ContainerSummary::new(
        layers,
        ContainerKind::Flat,
        entries,
        losses,
        notes,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let parsed = parse::parse_svg(ctx, root, ctx.container_only())?;
    let (version, layers) = dialect::classify(
        parsed.metadata.version_attr.as_deref(),
        parsed.metadata.base_profile.as_deref(),
        parsed.metadata.doctype.as_deref(),
    );
    let losses = parse::collect_losses(&parsed, version.is_none());

    let mut attributes: BTreeMap<NonBlankString, String> = BTreeMap::new();
    populate_attributes(&parsed, version, &mut attributes);

    let mut ir = CadIr::empty();
    let mut transferred = false;

    if !ctx.container_only() {
        let emit_design = ctx.depth() == DecodeDepth::Design;
        transferred = lower_to_cadir(ctx, &parsed, emit_design, &mut ir)?;
    }

    ir.source = Some(SourceMeta::classified(layers, attributes));
    let source_fidelity = SourceFidelity::for_root(root);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), transferred));
    body.losses = losses;
    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn populate_attributes(
    parsed: &ParsedSvg,
    version: Option<dialect::SvgVersion>,
    attributes: &mut BTreeMap<NonBlankString, String>,
) {
    attributes.insert(
        cadmpeg_core::nonblank_const!("container_kind"),
        ContainerKind::Flat.as_str().to_owned(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("svg.coordinate_convention"),
        "y-flipped-to-cad-xy".to_owned(),
    );
    if let Some(v) = version {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.version"),
            v.label().to_owned(),
        );
    }
    if let Some(profile) = &parsed.metadata.base_profile {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.base_profile"),
            profile.clone(),
        );
    }
    if let Some(title) = &parsed.metadata.title {
        attributes.insert(cadmpeg_core::nonblank_const!("svg.title"), title.clone());
    }
    if let Some(desc) = &parsed.metadata.description {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.description"),
            desc.clone(),
        );
    }
    if let Some(w) = &parsed.metadata.width_raw {
        attributes.insert(cadmpeg_core::nonblank_const!("svg.width"), w.clone());
    }
    if let Some(h) = &parsed.metadata.height_raw {
        attributes.insert(cadmpeg_core::nonblank_const!("svg.height"), h.clone());
    }
    if let Some(w_mm) = parsed.metadata.width_mm {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.width_mm"),
            format!("{w_mm:.6}"),
        );
    }
    if let Some(h_mm) = parsed.metadata.height_mm {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.height_mm"),
            format!("{h_mm:.6}"),
        );
    }
    if let Some(vb) = parsed.metadata.view_box {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.view_box"),
            format!("{} {} {} {}", vb.min_x, vb.min_y, vb.width, vb.height),
        );
    }
    if let Some(unit) = parsed.metadata.unit_label {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.declared_unit"),
            unit.to_owned(),
        );
    }
    attributes.insert(
        cadmpeg_core::nonblank_const!("svg.curve_count"),
        parsed.root_group.total_curves().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("svg.loop_count"),
        parsed.root_group.total_loops().to_string(),
    );
    attributes.insert(
        cadmpeg_core::nonblank_const!("svg.group_count"),
        parsed.root_group.total_groups().to_string(),
    );
    let text_count = parsed.root_group.total_texts();
    if text_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.text_count"),
            text_count.to_string(),
        );
    }
    let outer_loops = parsed.root_group.total_loop_role(LoopRole::Outer);
    let hole_loops = parsed.root_group.total_loop_role(LoopRole::Hole);
    if outer_loops > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.outer_loop_count"),
            outer_loops.to_string(),
        );
    }
    if hole_loops > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.hole_loop_count"),
            hole_loops.to_string(),
        );
    }
    if parsed.counts.use_expansions > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.use_expansions"),
            parsed.counts.use_expansions.to_string(),
        );
    }
    if parsed.counts.defs_count > 0 {
        attributes.insert(
            cadmpeg_core::nonblank_const!("svg.defs_count"),
            parsed.counts.defs_count.to_string(),
        );
    }
    let top = top_elements(&parsed.counts.element_counts);
    if !top.is_empty() {
        attributes.insert(cadmpeg_core::nonblank_const!("svg.top_elements"), top);
    }
}

struct LowerState<'a> {
    ctx: &'a DecodeContext<'a>,
    ir: &'a mut CadIr,
    emit_design: bool,
    body_ids: Vec<BodyId>,
    appearances: BTreeMap<Rgba, AppearanceId>,
    next_body: usize,
    next_curve: usize,
    next_vertex: usize,
    next_container: usize,
    next_feature: usize,
    next_sketch: usize,
    next_entity: usize,
    next_binding: usize,
    next_layer: usize,
}

fn lower_to_cadir(
    ctx: &DecodeContext<'_>,
    parsed: &ParsedSvg,
    emit_design: bool,
    ir: &mut CadIr,
) -> Result<bool, CodecError> {
    if parsed.root_group.is_empty_recursive() && !parsed.root_group.has_layers_recursive() {
        return Ok(false);
    }

    let root_def_id = ProductDefinitionId::mint("svg:model:product-definition#root")
        .map_err(|e| CodecError::malformed(format!("invalid root product definition id: {e}")))?;

    let mut state = LowerState {
        ctx,
        ir,
        emit_design,
        body_ids: Vec::new(),
        appearances: BTreeMap::new(),
        next_body: 0,
        next_curve: 0,
        next_vertex: 0,
        next_container: 0,
        next_feature: 0,
        next_sketch: 0,
        next_entity: 0,
        next_binding: 0,
        next_layer: 0,
    };

    let mut root_items = BTreeSet::new();
    let root_members = state.lower_group(&parsed.root_group, true, None, &mut root_items)?;

    if state.body_ids.is_empty()
        && root_members.is_empty()
        && state.ir.model.presentation_layers.is_empty()
    {
        return Ok(false);
    }

    ctx.charge_entities(1, "SVG root product definition")?;
    let body_ids = state.body_ids.clone();
    let mut root_def = ProductDefinition::root(root_def_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Part);
    root_def.title.clone_from(&parsed.metadata.title);
    root_def
        .description
        .clone_from(&parsed.metadata.description);
    root_def.bodies.clone_from(&body_ids);
    state.ir.model.product_definitions.push(root_def);

    if emit_design && !root_members.is_empty() {
        let timeline_id = ContainerId::mint("svg:design:container#root")
            .map_err(|e| CodecError::malformed(format!("invalid container id: {e}")))?;
        ctx.charge_entities(2, "SVG root design scope and timeline")?;
        state.ir.design.containers.push(Container::Ordered {
            id: timeline_id.clone(),
            name: parsed.metadata.title.clone(),
            kind: OrderedKind::Timeline,
            members: root_members,
            folders: Vec::new(),
            rollback: Some(Rollback::End),
            placement: None,
        });
        let mut scope = DesignScope {
            roots: vec![timeline_id],
            ..DesignScope::new(root_def_id)
        };
        scope.unproduced = body_ids.into_iter().collect();
        state.ir.design.scopes.push(scope);
    }

    Ok(true)
}

impl LowerState<'_> {
    fn lower_group(
        &mut self,
        group: &SvgGroup,
        is_root: bool,
        parent_layer: Option<&LayerId>,
        parent_items: &mut BTreeSet<InstanceTarget<PresentationItem>>,
    ) -> Result<Vec<Member>, CodecError> {
        let mut members = Vec::new();
        let mut own_layer_items: BTreeSet<InstanceTarget<PresentationItem>> = BTreeSet::new();

        let my_layer_id = if !is_root && group.is_layer {
            Some(self.mint_layer_id()?)
        } else {
            None
        };
        let active_layer = my_layer_id.as_ref().or(parent_layer);
        let active_items = if my_layer_id.is_some() {
            &mut own_layer_items
        } else {
            parent_items
        };

        if !group.curves.is_empty() {
            if let Some(body_id) = self.emit_wire_body(group)? {
                active_items.insert(InstanceTarget::new(PresentationItem::Body {
                    body: body_id,
                }));
            }
            if self.emit_design {
                let feature_id = self.emit_planar_sketch(group)?;
                members.push(Member::Feature(feature_id));
            }
        } else if self.emit_design && !group.texts.is_empty() {
            let feature_id = self.emit_planar_sketch(group)?;
            members.push(Member::Feature(feature_id));
        }

        for child in &group.children {
            if child.is_empty_recursive() && !child.has_layers_recursive() {
                continue;
            }
            if !self.emit_design {
                // Geometry-only depth still lowers nested groups as wire bodies and layers.
                // discarded-value: design container members are omitted at Geometry depth
                let _ = self.lower_group(child, false, active_layer, active_items)?;
                continue;
            }
            let child_members = self.lower_group(child, false, active_layer, active_items)?;
            if child_members.is_empty() {
                continue;
            }
            if child_members.len() == 1 && child.children.is_empty() && !is_root {
                members.extend(child_members);
            } else {
                let container_id = self.mint_container_id()?;
                self.ctx.charge_entities(1, "SVG group container")?;
                self.ir.design.containers.push(Container::Unordered {
                    id: container_id.clone(),
                    name: child.name.clone(),
                    kind: UnorderedKind::Group,
                    members: child_members.into_iter().collect(),
                });
                members.push(Member::Container(container_id));
            }
        }

        if let Some(layer_id) = my_layer_id {
            let name = group
                .name
                .clone()
                .unwrap_or_else(|| format!("layer-{}", self.next_layer));
            self.ctx.charge_entities(1, "SVG presentation layer")?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                parent: parent_layer.cloned(),
                visible: Some(group.visible),
                items: own_layer_items,
                ..PresentationLayer::new(layer_id, name)
            });
        }

        Ok(members)
    }

    fn emit_wire_body(&mut self, group: &SvgGroup) -> Result<Option<BodyId>, CodecError> {
        let body_num = self.next_body;
        self.next_body = self
            .next_body
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG body count overflow"))?;

        let mut wire_edges = Vec::new();
        let mut edge_styles = Vec::new();
        for (idx, curve) in group.curves.iter().enumerate() {
            if let Some(edge_id) = self.emit_wire_edge(curve)? {
                let style = group.curve_styles.get(idx).copied().unwrap_or_default();
                wire_edges.push(edge_id);
                edge_styles.push(style);
            }
        }
        if wire_edges.is_empty() {
            return Ok(None);
        }

        let body_id = BodyId::mint(format!("svg:geometry:body#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid body id: {e}")))?;
        let region_id = RegionId::mint(format!("svg:geometry:region#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid region id: {e}")))?;
        let shell_id = ShellId::mint(format!("svg:geometry:shell#{body_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid shell id: {e}")))?;

        self.ctx.charge_entities(3, "SVG wire body topology")?;
        self.ir.geometry.bodies.push(Body {
            name: group.name.clone(),
            ..Body::new(body_id.clone(), BodyKind::Wire)
        });
        self.ir.geometry.regions.push(Region::new(
            region_id.clone(),
            body_id.clone(),
            vec![shell_id.clone()],
        ));
        self.ir.geometry.shells.push(Shell::with_members(
            shell_id,
            region_id,
            wire_edges.clone(),
            Vec::new(),
        ));
        self.body_ids.push(body_id.clone());

        self.emit_appearances_for_body(&body_id, &wire_edges, &edge_styles)?;
        Ok(Some(body_id))
    }

    fn emit_appearances_for_body(
        &mut self,
        body_id: &BodyId,
        edges: &[EdgeId],
        styles: &[ResolvedAppearance],
    ) -> Result<(), CodecError> {
        let Some(&first) = styles.first() else {
            return Ok(());
        };
        let all_same = styles.iter().all(|s| *s == first);
        if all_same {
            if let Some(rgba) = first.color {
                let app_id = self.ensure_appearance(rgba)?;
                self.emit_binding(
                    AppearanceTarget::Body(body_id.clone()),
                    app_id,
                    first.visible,
                )?;
            }
        } else {
            for (edge_id, style) in edges.iter().zip(styles) {
                if let Some(rgba) = style.color {
                    let app_id = self.ensure_appearance(rgba)?;
                    self.emit_binding(
                        AppearanceTarget::Edge(edge_id.clone()),
                        app_id,
                        style.visible,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn ensure_appearance(&mut self, rgba: Rgba) -> Result<AppearanceId, CodecError> {
        if let Some(existing) = self.appearances.get(&rgba) {
            return Ok(existing.clone());
        }
        let id = AppearanceId::mint(format!(
            "svg:model:appearance#rgba-{:02x}{:02x}{:02x}{:02x}",
            rgba.r, rgba.g, rgba.b, rgba.a
        ))
        .map_err(|e| CodecError::malformed(format!("invalid appearance id: {e}")))?;
        let color = Color::from_rgba8(rgba.r, rgba.g, rgba.b, rgba.a);
        let mut app = Appearance::of_color(id.clone(), "svg.css", color);
        app.name = if rgba.a == 255 {
            Some(format!("#{:02x}{:02x}{:02x}", rgba.r, rgba.g, rgba.b))
        } else {
            Some(format!(
                "#{:02x}{:02x}{:02x}{:02x}",
                rgba.r, rgba.g, rgba.b, rgba.a
            ))
        };
        self.ctx.charge_entities(1, "SVG appearance asset")?;
        self.ir.model.appearances.push(app);
        self.appearances.insert(rgba, id.clone());
        Ok(id)
    }

    fn emit_binding(
        &mut self,
        target: AppearanceTarget,
        appearance: AppearanceId,
        visible: bool,
    ) -> Result<(), CodecError> {
        let num = self.next_binding;
        self.next_binding = self
            .next_binding
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG appearance binding count overflow"))?;
        let id = AppearanceBindingId::mint(format!("svg:model:appearance-binding#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid appearance binding id: {e}")))?;
        self.ctx.charge_entities(1, "SVG appearance binding")?;
        self.ir.model.appearance_bindings.push(AppearanceBinding {
            visible: (!visible).then_some(false),
            ..AppearanceBinding::new(id, target, appearance)
        });
        Ok(())
    }

    fn emit_wire_edge(&mut self, curve: &LoweredCurve) -> Result<Option<EdgeId>, CodecError> {
        let curve_num = self.next_curve;
        self.next_curve = self
            .next_curve
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG curve count overflow"))?;

        let curve_id = CurveId::mint(format!("svg:geometry:curve#{curve_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid curve id: {e}")))?;
        let edge_id = EdgeId::mint(format!("svg:geometry:edge#{curve_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid edge id: {e}")))?;

        let (solved, range, endpoints) = match *curve {
            LoweredCurve::Line { start, end } => {
                let dx = end[0] - start[0];
                let dy = end[1] - start[1];
                let len = dx.portable_hypot(dy);
                let Ok(line) = LineCurve::try_new(
                    Point3::new(start[0], start[1], 0.0),
                    Vector3::new(dx / len, dy / len, 0.0),
                ) else {
                    return Ok(None);
                };
                (
                    SolvedCurveGeometry::Line(line),
                    Some([0.0, len]),
                    Some((start, end)),
                )
            }
            LoweredCurve::Circle { center, radius } => {
                let Ok(circle) = CircleCurve::try_new(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                ) else {
                    return Ok(None);
                };
                (SolvedCurveGeometry::Circle(circle), None, None)
            }
            LoweredCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let Ok(circle) = CircleCurve::try_new(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    radius,
                ) else {
                    return Ok(None);
                };
                let t0 = f64::rem_euclid(start, TAU);
                let span = f64::rem_euclid(end - start, TAU);
                let t1 = t0 + if span > 0.0 { span } else { TAU };
                let (s0, c0) = t0.portable_sin_cos();
                let (s1, c1) = t1.portable_sin_cos();
                let p0 = [center[0] + radius * c0, center[1] + radius * s0];
                let p1 = [center[0] + radius * c1, center[1] + radius * s1];
                (
                    SolvedCurveGeometry::Circle(circle),
                    Some([t0, t1]),
                    Some((p0, p1)),
                )
            }
            LoweredCurve::Ellipse {
                center,
                major,
                radii,
                range,
            } => {
                let Ok(ellipse) = EllipseCurve::try_new(
                    Point3::new(center[0], center[1], 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(major[0], major[1], 0.0),
                    radii[0],
                    radii[1],
                ) else {
                    return Ok(None);
                };
                match range {
                    None => (SolvedCurveGeometry::Ellipse(ellipse), None, None),
                    Some([a, b]) => {
                        let t0 = f64::rem_euclid(a, TAU);
                        let span = f64::rem_euclid(b - a, TAU);
                        let t1 = t0 + if span > 0.0 { span } else { TAU };
                        let minor = [-major[1], major[0]];
                        let (s0, c0) = t0.portable_sin_cos();
                        let (s1, c1) = t1.portable_sin_cos();
                        let p0 = [
                            center[0] + radii[0] * c0 * major[0] + radii[1] * s0 * minor[0],
                            center[1] + radii[0] * c0 * major[1] + radii[1] * s0 * minor[1],
                        ];
                        let p1 = [
                            center[0] + radii[0] * c1 * major[0] + radii[1] * s1 * minor[0],
                            center[1] + radii[0] * c1 * major[1] + radii[1] * s1 * minor[1],
                        ];
                        (
                            SolvedCurveGeometry::Ellipse(ellipse),
                            Some([t0, t1]),
                            Some((p0, p1)),
                        )
                    }
                }
            }
            LoweredCurve::QuadraticBezier { poles } => {
                let pts3 = poles
                    .into_iter()
                    .map(|[u, v]| Point3::new(u, v, 0.0))
                    .collect();
                let Ok(nurbs) = NurbsCurve::from_lanes(
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    pts3,
                    None,
                    false,
                ) else {
                    return Ok(None);
                };
                (
                    SolvedCurveGeometry::Nurbs(nurbs),
                    Some([0.0, 1.0]),
                    Some((poles[0], poles[2])),
                )
            }
            LoweredCurve::CubicBezier { poles } => {
                let pts3 = poles
                    .into_iter()
                    .map(|[u, v]| Point3::new(u, v, 0.0))
                    .collect();
                let Ok(nurbs) = NurbsCurve::from_lanes(
                    3,
                    vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                    pts3,
                    None,
                    false,
                ) else {
                    return Ok(None);
                };
                (
                    SolvedCurveGeometry::Nurbs(nurbs),
                    Some([0.0, 1.0]),
                    Some((poles[0], poles[3])),
                )
            }
        };

        let carrier = match range {
            Some(bounds) => {
                let Ok(interval) = ParameterInterval::new(bounds) else {
                    return Ok(None);
                };
                EdgeCarrier::Bounded(curve_id.clone(), interval)
            }
            None => EdgeCarrier::unbounded(Some(curve_id.clone())),
        };

        let ends = match endpoints {
            Some((p0, p1)) => {
                let v0 = self.emit_vertex(p0)?;
                let v1 = self.emit_vertex(p1)?;
                Some(EdgeEnds::new(v0, v1))
            }
            None => None,
        };

        self.ctx.charge_entities(2, "SVG wire curve and edge")?;
        self.ir
            .geometry
            .curves
            .push(Curve::new(curve_id, CurveGeometry::Solved(solved)));
        self.ir.geometry.edges.push(Edge {
            ends,
            ..Edge::new(edge_id.clone(), carrier)
        });
        Ok(Some(edge_id))
    }

    fn emit_vertex(&mut self, p: [f64; 2]) -> Result<VertexId, CodecError> {
        let num = self.next_vertex;
        self.next_vertex = self
            .next_vertex
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG vertex count overflow"))?;
        let point_id = PointId::mint(format!("svg:geometry:point#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid point id: {e}")))?;
        let vertex_id = VertexId::mint(format!("svg:geometry:vertex#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid vertex id: {e}")))?;
        let finite = FinitePoint3::new(Point3::new(p[0], p[1], 0.0))
            .ok_or_else(|| CodecError::malformed("non-finite SVG vertex coordinate"))?;
        self.ctx.charge_entities(2, "SVG wire vertex and point")?;
        self.ir
            .geometry
            .points
            .push(Point::new(point_id.clone(), finite, None));
        self.ir
            .geometry
            .vertices
            .push(Vertex::new(vertex_id.clone(), point_id));
        Ok(vertex_id)
    }

    fn emit_planar_sketch(&mut self, group: &SvgGroup) -> Result<FeatureId, CodecError> {
        let sketch_num = self.next_sketch;
        self.next_sketch = self
            .next_sketch
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG sketch count overflow"))?;
        let feature_num = self.next_feature;
        self.next_feature = self
            .next_feature
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG feature count overflow"))?;

        let feature_id = FeatureId::mint(format!("svg:design:feature#{feature_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid feature id: {e}")))?;
        let sketch_id = SketchId::mint(format!("svg:design:sketch#{sketch_num}"))
            .map_err(|e| CodecError::malformed(format!("invalid sketch id: {e}")))?;

        let mut entity_ids: Vec<Option<SketchEntityId>> = Vec::new();
        for curve in &group.curves {
            let Some(planar) = to_planar_curve(curve) else {
                entity_ids.push(None);
                continue;
            };
            let entity_id = self.mint_entity_id()?;
            self.ctx.charge_entities(1, "SVG planar sketch entity")?;
            self.ir.design.sketch_entities.push(SketchEntity::new(
                entity_id.clone(),
                sketch_id.clone(),
                EntityDefinition::Free(planar),
            ));
            entity_ids.push(Some(entity_id));
        }

        for text in &group.texts {
            let Some(content) = NonBlankString::new(text.content.clone()) else {
                continue;
            };
            let Some(anchor) = FinitePoint2::new(Point2::new(text.anchor[0], text.anchor[1]))
            else {
                continue;
            };

            let layout = if let Some(tp) = &text.text_path {
                let existing = group
                    .curve_ids
                    .get(&tp.ref_id)
                    .and_then(|&idx| entity_ids.get(idx))
                    .and_then(Option::as_ref)
                    .cloned();
                let curve_entity_id = match existing {
                    Some(id) => id,
                    None => {
                        let Some(planar) = to_planar_curve(&tp.curve) else {
                            continue;
                        };
                        let guide_id = self.mint_entity_id()?;
                        self.ctx
                            .charge_entities(1, "SVG textPath construction guide curve")?;
                        self.ir.design.sketch_entities.push(SketchEntity {
                            construction: Some(true),
                            ..SketchEntity::new(
                                guide_id.clone(),
                                sketch_id.clone(),
                                EntityDefinition::Free(planar),
                            )
                        });
                        guide_id
                    }
                };
                Some(TextLayout::Path {
                    curve: curve_entity_id,
                    reversed: tp.reversed,
                })
            } else {
                None
            };

            let text_id = self.mint_entity_id()?;
            let anchor_id = self.mint_entity_id()?;
            let font = text.font.clone().and_then(NonBlankString::new);
            let height = text
                .height_mm
                .and_then(PositiveLength::new)
                .map(|h| Dimension::Literal(Length::from(h)));
            let angle = text.angle_rad.and_then(Angle::new).map(Dimension::Literal);
            let horizontal = match text.horizontal {
                TextAnchor::Start => TextAlign::Start,
                TextAnchor::Middle => TextAlign::Center,
                TextAnchor::End => TextAlign::End,
            };
            let sketch_text = SketchText {
                layout,
                ..SketchText::<Planar>::new(TextContent {
                    font,
                    height,
                    angle,
                    horizontal: Some(horizontal),
                    horizontal_box: Some(TextHorizontalBox::Pen),
                    ..TextContent::new(content)
                })
            };
            self.ctx.charge_entities(2, "SVG sketch text and anchor")?;
            self.ir.design.sketch_entities.push(SketchEntity::new(
                text_id.clone(),
                sketch_id.clone(),
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Text(Box::new(sketch_text))),
                    solved: None,
                },
            ));
            self.ir.design.sketch_entities.push(SketchEntity {
                construction: Some(true),
                roles: vec![EntityRole {
                    of: text_id,
                    role: DefiningRole::Anchor,
                }],
                ..SketchEntity::new(
                    anchor_id,
                    sketch_id.clone(),
                    EntityDefinition::Free(PlanarCurve::Point(anchor)),
                )
            });
        }

        let mut sketch_loops = Vec::new();
        for lp in &group.loops {
            let mut uses = Vec::new();
            for edge in &lp.edges {
                if let Some(Some(entity_id)) = entity_ids.get(edge.curve_index) {
                    let boundary_use = if edge.reversed {
                        BoundaryUse {
                            reversed: Some(true),
                            ..BoundaryUse::whole(entity_id.clone())
                        }
                    } else {
                        BoundaryUse::whole(entity_id.clone())
                    };
                    uses.push(boundary_use);
                }
            }
            if !uses.is_empty() {
                sketch_loops.push(SketchLoop::Boundary(uses));
            }
        }

        let xy_origin = FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
            .ok_or_else(|| CodecError::malformed("XY sketch origin must be finite"))?;
        let xy_frame = FrameValue {
            origin: xy_origin,
            x_axis: UnitVector3::X_AXIS,
            y_axis: UnitVector3::Y_AXIS,
            z_axis: UnitVector3::Z_AXIS,
        };

        self.ctx
            .charge_entities(u64_from_index(2), "SVG planar sketch and feature")?;
        self.ir.design.sketches.push(Sketch {
            origin: Some(SketchOrigin::Stored),
            loops: sketch_loops,
            ..Sketch::new(
                sketch_id.clone(),
                feature_id.clone(),
                SketchPlane::Placed(Box::new(Construction::new(Vec::new(), Some(xy_frame)))),
                SketchSolve::new(EvaluationStatus::Current),
            )
        });
        self.ir.design.features.push(Feature {
            name: group.name.clone(),
            ..Feature::new(
                feature_id.clone(),
                FeatureDefinition::new(FeatureOperation::Sketch(sketch_id)),
            )
        });
        Ok(feature_id)
    }

    fn mint_container_id(&mut self) -> Result<ContainerId, CodecError> {
        let num = self.next_container;
        self.next_container = self
            .next_container
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG container count overflow"))?;
        ContainerId::mint(format!("svg:design:container#g{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid container id: {e}")))
    }

    fn mint_entity_id(&mut self) -> Result<SketchEntityId, CodecError> {
        let num = self.next_entity;
        self.next_entity = self
            .next_entity
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG sketch entity count overflow"))?;
        SketchEntityId::mint(format!("svg:design:sketch-entity#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid sketch entity id: {e}")))
    }

    fn mint_layer_id(&mut self) -> Result<LayerId, CodecError> {
        let num = self.next_layer;
        self.next_layer = self
            .next_layer
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("SVG presentation layer count overflow"))?;
        LayerId::mint(format!("svg:model:layer#{num}"))
            .map_err(|e| CodecError::malformed(format!("invalid layer id: {e}")))
    }
}

fn to_planar_curve(curve: &LoweredCurve) -> Option<PlanarCurve> {
    match *curve {
        LoweredCurve::Line { start, end } => Some(PlanarCurve::Line {
            start: FinitePoint2::new(Point2::new(start[0], start[1]))?,
            end: FinitePoint2::new(Point2::new(end[0], end[1]))?,
        }),
        LoweredCurve::Circle { center, radius } => Some(PlanarCurve::Circle {
            center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
            radius: PositiveLength::new(radius)?,
        }),
        LoweredCurve::Arc {
            center,
            radius,
            start,
            end,
        } => Some(PlanarCurve::Arc {
            center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
            radius: PositiveLength::new(radius)?,
            start: Angle::new(start)?,
            end: Angle::new(end)?,
        }),
        LoweredCurve::Ellipse {
            center,
            major,
            radii,
            range,
        } => {
            let range = match range {
                Some([a, b]) => Some([Angle::new(a)?, Angle::new(b)?]),
                None => None,
            };
            Some(PlanarCurve::Ellipse {
                center: FinitePoint2::new(Point2::new(center[0], center[1]))?,
                major: UnitVector2::new(major)?,
                radii: [
                    PositiveLength::new(radii[0])?,
                    PositiveLength::new(radii[1])?,
                ],
                range,
            })
        }
        LoweredCurve::QuadraticBezier { poles } => {
            let pts = poles.into_iter().map(|[u, v]| Point2::new(u, v)).collect();
            let nurbs =
                PcurveNurbs::from_lanes(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], pts, None, false)
                    .ok()?;
            Some(PlanarCurve::Nurbs(nurbs))
        }
        LoweredCurve::CubicBezier { poles } => {
            let pts = poles.into_iter().map(|[u, v]| Point2::new(u, v)).collect();
            let nurbs = PcurveNurbs::from_lanes(
                3,
                vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
                pts,
                None,
                false,
            )
            .ok()?;
            Some(PlanarCurve::Nurbs(nurbs))
        }
    }
}

fn top_elements(counts: &BTreeMap<String, usize>) -> String {
    let mut ranked: Vec<(&str, usize)> = counts
        .iter()
        .map(|(name, &count)| (name.as_str(), count))
        .collect();
    ranked.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| left.0.cmp(right.0)));
    ranked.truncate(TOP_ELEMENT_LIMIT);
    ranked
        .into_iter()
        .map(|(name, count)| format!("{name}:{count}"))
        .collect::<Vec<_>>()
        .join(",")
}
