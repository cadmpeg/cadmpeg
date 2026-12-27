// SPDX-License-Identifier: Apache-2.0
//! Fluent in-code [`SkpModel`] builder for unit and integration tests.

use std::num::NonZeroU64;

use super::{
    ArcParams, AttrValue, Curve, CurveKind, DefBehaviour, DefIdx, Definition, DefinitionKind,
    Dimension, DrawFlags, Edge, EdgeIdx, EdgeUse, EntityRef, Face, FaceIdx, Font, FontIdx,
    GuideLine, GuideLineIdx, GuidePoint, GuidePointIdx, Instance, InstanceIdx, InstanceKind, Layer,
    LayerIdx, Loop, Material, MaterialIdx, ModelMetadata, OptionsProvider, Rgba, Scene, SceneIdx,
    SectionPlane, SectionPlaneIdx, SkpFamily, SkpModel, SkpTransform, Span, Style, StyleIdx, Text,
    TextIdx, Vertex, VertexIdx,
};

/// Test builder producing a populated [`SkpModel`] without reading any file.
pub(crate) struct ModelBuilder {
    model: SkpModel,
}

impl ModelBuilder {
    /// Starts a model with an empty root definition (`DefIdx::ROOT`).
    pub(crate) fn new(family: SkpFamily, version: &str) -> Self {
        Self {
            model: SkpModel::new(ModelMetadata::new(family, version)),
        }
    }

    /// Mutable access to metadata.
    pub(crate) fn metadata_mut(&mut self) -> &mut ModelMetadata {
        &mut self.model.metadata
    }

    /// Adds a non-root definition (component, group, or image).
    pub(crate) fn add_definition(
        &mut self,
        entity_id: u64,
        kind: DefinitionKind,
        name: &str,
    ) -> DefIdx {
        let idx = DefIdx::from_usize(self.model.definitions.len()).expect("def idx fits u32");
        self.model
            .definitions
            .push(Definition::new(entity_id, kind, name));
        self.model
            .index_entity(entity_id, EntityRef::Definition(idx));
        idx
    }

    /// Sets behaviour flags on one definition.
    pub(crate) fn set_definition_behaviour(&mut self, def: DefIdx, behaviour: DefBehaviour) {
        self.model.definitions[def.index()].behaviour = behaviour;
    }

    /// Adds a vertex to `def`.
    pub(crate) fn add_vertex(&mut self, def: DefIdx, entity_id: u64, pos: [f64; 3]) -> VertexIdx {
        let target = &mut self.model.definitions[def.index()];
        let idx = VertexIdx::from_usize(target.vertices.len()).expect("vertex idx fits u32");
        target.vertices.push(Vertex {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            pos,
        });
        self.model
            .index_entity(entity_id, EntityRef::Vertex(def, idx));
        idx
    }

    /// Adds an edge to `def`.
    pub(crate) fn add_edge(
        &mut self,
        def: DefIdx,
        entity_id: u64,
        start: VertexIdx,
        end: VertexIdx,
        flags: DrawFlags,
        layer: Option<LayerIdx>,
    ) -> EdgeIdx {
        let target = &mut self.model.definitions[def.index()];
        let idx = EdgeIdx::from_usize(target.edges.len()).expect("edge idx fits u32");
        target.edges.push(Edge {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            start,
            end,
            curve: None,
            material: None,
            layer,
            flags,
            attr_dicts: Span::EMPTY,
        });
        self.model
            .index_entity(entity_id, EntityRef::Edge(def, idx));
        idx
    }

    /// Adds a face to `def` from loops of `(edge, reversed)` pairs.
    /// Loop `0` is marked outer; loops `1..` are inner holes.
    /// `materials` is `[front_material, back_material]`.
    pub(crate) fn add_face(
        &mut self,
        def: DefIdx,
        entity_id: u64,
        plane: [f64; 4],
        loops: &[&[(EdgeIdx, bool)]],
        materials: [Option<MaterialIdx>; 2],
        layer: Option<LayerIdx>,
    ) -> FaceIdx {
        let [front_material, back_material] = materials;
        let target = &mut self.model.definitions[def.index()];
        let loop_start = target.loops.len();
        for (ordinal, raw_loop) in loops.iter().enumerate() {
            let eu_start = target.edge_uses.len();
            for &(edge, reversed) in *raw_loop {
                target.edge_uses.push(EdgeUse { edge, reversed });
            }
            let eu_span = Span::from_usize(eu_start, raw_loop.len()).expect("edge_use span");
            target.loops.push(Loop {
                edge_uses: eu_span,
                is_outer: ordinal == 0,
            });
        }
        let loop_span = Span::from_usize(loop_start, loops.len()).expect("loop span");
        let idx = FaceIdx::from_usize(target.faces.len()).expect("face idx fits u32");
        target.faces.push(Face {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            plane,
            loops: loop_span,
            front_material,
            back_material,
            front_uv: None,
            back_uv: None,
            layer,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        });
        self.model
            .index_entity(entity_id, EntityRef::Face(def, idx));
        idx
    }

    /// Adds a curve or arc curve to `def` and links its member edges.
    pub(crate) fn add_curve(
        &mut self,
        def: DefIdx,
        entity_id: u64,
        kind: CurveKind,
        edges: &[EdgeIdx],
        closed: bool,
        arc: Option<ArcParams>,
    ) -> super::CurveIdx {
        let target = &mut self.model.definitions[def.index()];
        let start = target.curve_edges.len();
        target.curve_edges.extend_from_slice(edges);
        let span = Span::from_usize(start, edges.len()).expect("curve edge span");
        let idx = super::CurveIdx::from_usize(target.curves.len()).expect("curve idx fits u32");
        for &edge in edges {
            target.edges[edge.index()].curve = Some(idx);
        }
        let count = u32::try_from(edges.len()).expect("edge count fits u32");
        target.curves.push(Curve {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            kind,
            edges: span,
            first_edge: edges.first().copied(),
            last_edge: edges.last().copied(),
            edge_count: count,
            closed,
            arc,
            attr_dicts: Span::EMPTY,
        });
        self.model
            .index_entity(entity_id, EntityRef::Curve(def, idx));
        idx
    }

    /// Adds a component instance, group, or image placement to `owner`.
    /// `appearance` is `(name, material, layer)`.
    pub(crate) fn add_instance(
        &mut self,
        owner: DefIdx,
        entity_id: u64,
        kind: InstanceKind,
        definition: DefIdx,
        transform: SkpTransform,
        appearance: (Option<&str>, Option<MaterialIdx>, Option<LayerIdx>),
    ) -> InstanceIdx {
        let (name, material, layer) = appearance;
        let raw_def_entity_id = self
            .model
            .definitions
            .get(definition.index())
            .map(|d| d.entity_id);
        let target = &mut self.model.definitions[owner.index()];
        let idx = InstanceIdx::from_usize(target.instances.len()).expect("instance idx fits u32");
        target.instances.push(Instance {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            kind,
            definition,
            raw_def_entity_id,
            transform,
            name: name.map(str::to_owned),
            guid: None,
            material,
            layer,
            flags: DrawFlags::default(),
            attr_dicts: Span::EMPTY,
        });
        self.model
            .index_entity(entity_id, EntityRef::Instance(owner, idx));
        idx
    }

    /// Adds a tag (layer).
    pub(crate) fn add_layer(
        &mut self,
        entity_id: u64,
        name: &str,
        visible: bool,
        color: Option<Rgba>,
    ) -> LayerIdx {
        let idx = LayerIdx::from_usize(self.model.layers.len()).expect("layer idx fits u32");
        self.model.layers.push(Layer {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            name: name.to_owned(),
            visible,
            color,
            material: None,
            line_style: None,
            folder: None,
            attr_dicts: Span::EMPTY,
        });
        self.model.index_entity(entity_id, EntityRef::Layer(idx));
        idx
    }

    /// Adds a solid-color material.
    pub(crate) fn add_material(&mut self, entity_id: u64, name: &str, color: Rgba) -> MaterialIdx {
        let idx = MaterialIdx::from_usize(self.model.materials.len()).expect("mat idx fits u32");
        self.model.materials.push(Material {
            entity_id,
            persistent_id: NonZeroU64::new(entity_id),
            name: name.to_owned(),
            display_name: None,
            color: Some(color),
            avg_color: None,
            kind: Some(0),
            use_alpha: color.a < 255,
            alpha: Some(f64::from(color.a) / 255.0),
            colorized: false,
            colorize_type: None,
            texture: None,
            member_dir: None,
            xml: None,
            pbr: None,
            attr_dicts: Span::EMPTY,
        });
        self.model.index_entity(entity_id, EntityRef::Material(idx));
        idx
    }

    /// Adds a display style.
    pub(crate) fn add_style(&mut self, style: Style) -> StyleIdx {
        let eid = style.entity_id;
        let idx = StyleIdx::from_usize(self.model.styles.len()).expect("style idx fits u32");
        self.model.styles.push(style);
        self.model.index_entity(eid, EntityRef::Style(idx));
        idx
    }

    /// Adds a font entry.
    pub(crate) fn add_font(&mut self, font: Font) -> FontIdx {
        let eid = font.entity_id;
        let idx = FontIdx::from_usize(self.model.fonts.len()).expect("font idx fits u32");
        self.model.fonts.push(font);
        self.model.index_entity(eid, EntityRef::Font(idx));
        idx
    }

    /// Adds a text note to `def`.
    pub(crate) fn add_text(&mut self, def: DefIdx, text: Text) -> TextIdx {
        let eid = text.entity_id;
        let target = &mut self.model.definitions[def.index()];
        let idx = TextIdx::from_usize(target.texts.len()).expect("text idx fits u32");
        target.texts.push(text);
        self.model.index_entity(eid, EntityRef::Text(def, idx));
        idx
    }

    /// Adds a dimension to `def`.
    pub(crate) fn add_dimension(&mut self, def: DefIdx, dim: Dimension) -> super::DimIdx {
        let eid = dim.entity_id;
        let target = &mut self.model.definitions[def.index()];
        let idx = super::DimIdx::from_usize(target.dimensions.len()).expect("dim idx fits u32");
        target.dimensions.push(dim);
        self.model.index_entity(eid, EntityRef::Dimension(def, idx));
        idx
    }

    /// Adds a guide line to `def`.
    pub(crate) fn add_guide_line(&mut self, def: DefIdx, guide: GuideLine) -> GuideLineIdx {
        let eid = guide.entity_id;
        let target = &mut self.model.definitions[def.index()];
        let idx = GuideLineIdx::from_usize(target.guide_lines.len()).expect("guide line idx");
        target.guide_lines.push(guide);
        self.model.index_entity(eid, EntityRef::GuideLine(def, idx));
        idx
    }

    /// Adds a guide point to `def`.
    pub(crate) fn add_guide_point(&mut self, def: DefIdx, guide: GuidePoint) -> GuidePointIdx {
        let eid = guide.entity_id;
        let target = &mut self.model.definitions[def.index()];
        let idx = GuidePointIdx::from_usize(target.guide_points.len()).expect("guide point idx");
        target.guide_points.push(guide);
        self.model
            .index_entity(eid, EntityRef::GuidePoint(def, idx));
        idx
    }

    /// Adds a section plane to `def`.
    pub(crate) fn add_section_plane(
        &mut self,
        def: DefIdx,
        plane: SectionPlane,
    ) -> SectionPlaneIdx {
        let eid = plane.entity_id;
        let target = &mut self.model.definitions[def.index()];
        let idx = SectionPlaneIdx::from_usize(target.section_planes.len()).expect("section idx");
        target.section_planes.push(plane);
        self.model
            .index_entity(eid, EntityRef::SectionPlane(def, idx));
        idx
    }

    /// Adds a scene (page).
    pub(crate) fn add_scene(&mut self, scene: Scene) -> SceneIdx {
        let eid = scene.entity_id;
        let idx = SceneIdx::from_usize(self.model.scenes.len()).expect("scene idx fits u32");
        self.model.scenes.push(scene);
        self.model.index_entity(eid, EntityRef::Scene(idx));
        idx
    }

    /// Adds a named options provider.
    pub(crate) fn add_options_provider(&mut self, provider: OptionsProvider) {
        self.model.options.push(provider);
    }

    /// Pushes attribute dictionaries into the global arena.
    pub(crate) fn push_attrs(&mut self, dicts: Vec<(String, Vec<(String, AttrValue)>)>) -> Span {
        self.model.push_attr_dicts(dicts)
    }

    /// Assigns document-level attribute dictionaries.
    pub(crate) fn set_model_attrs(&mut self, span: Span) {
        self.model.model_attr_dicts = span;
    }

    /// Finishes and returns the constructed [`SkpModel`].
    pub(crate) fn build(self) -> SkpModel {
        self.model
    }
}
