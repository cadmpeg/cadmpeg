// SPDX-License-Identifier: Apache-2.0
//! The colour and the visibility of the current records of a document outside
//! a placed instance (§4, D19, D20), read from one index per document.

use std::collections::{HashMap, HashSet};

use crate::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use crate::ids::Identity;
use crate::index::FastBuildHasher;
use crate::presentation::{hidden_layers, PresentationItem};
use crate::references::InstanceTarget;
use crate::tessellation::Meshed;
use crate::topology::Color;
use crate::CadIr;

#[cfg(test)]
mod tests;

type ById<'a, V> = HashMap<&'a Identity, V, FastBuildHasher>;

/// The statement that colours a record.
#[derive(Debug, Clone, Copy)]
pub struct Look<'a> {
    /// The record that states it: the coloured record, the body that holds
    /// it, or the definition that owns it.
    pub on: &'a Identity,
    /// The colour shown; `None` where the appearance states no base colour.
    pub color: Option<Color>,
    /// The appearance behind the colour: that of the first binding on the
    /// record, or, where the record states the colour itself, that of the
    /// first binding whose base colour is this one, opacity aside.
    pub appearance: Option<&'a Appearance>,
}

/// What a record states of its own display, and what it inherits from.
#[derive(Debug, Clone, Copy, Default)]
struct Displayed<'a> {
    color: Option<Color>,
    visible: Option<bool>,
    body: Option<&'a Identity>,
    definition: Option<&'a Identity>,
}

/// The display of the bodies, faces, meshes, point clouds and cages of a
/// document in its current state, outside a placed instance.
///
/// It answers as [`CadIr::effective_display_color`] and
/// [`CadIr::effective_visibility`] do for a target with no path and no state.
/// A binding or a layer item that names a path or a state holds nowhere here.
/// For an edge or a vertex the index answers what is stated on it, without
/// what it inherits from its body.
#[derive(Debug)]
pub struct DisplayIndex<'a> {
    records: ById<'a, Displayed<'a>>,
    bindings: ById<'a, Vec<&'a AppearanceBinding>>,
    appearances: ById<'a, &'a Appearance>,
    on_hidden_layer: HashSet<&'a Identity, FastBuildHasher>,
}

impl<'a> DisplayIndex<'a> {
    /// Indexes what `ir` states of the display of its records.
    #[must_use]
    pub fn of(ir: &'a CadIr) -> Self {
        let mut bindings: ById<'a, Vec<&'a AppearanceBinding>> = HashMap::default();
        for binding in &ir.model.appearance_bindings {
            if let Some(target) = outside_instances(&binding.target).and_then(target_record) {
                bindings.entry(target).or_default().push(binding);
            }
        }
        let mut appearances: ById<'a, &'a Appearance> = HashMap::default();
        for appearance in &ir.model.appearances {
            appearances
                .entry(appearance.id.as_ref())
                .or_insert(appearance);
        }
        let hidden = hidden_layers(&ir.model.presentation_layers);
        let on_hidden_layer = ir
            .model
            .presentation_layers
            .iter()
            .filter(|layer| hidden.contains(&layer.id))
            .flat_map(|layer| &layer.items)
            .filter_map(|item| outside_instances(item).and_then(item_record))
            .collect();
        Self {
            records: records(ir),
            bindings,
            appearances,
            on_hidden_layer,
        }
    }

    /// The bindings on the record `id` that hold here, in arena order.
    pub fn bindings(&self, id: &impl AsRef<Identity>) -> &[&'a AppearanceBinding] {
        self.bindings.get(id.as_ref()).map_or(&[], Vec::as_slice)
    }

    /// The first binding on the target of `binding`, which is the one that
    /// colours it. `None` where `binding` does not hold here, or targets no
    /// record as a whole.
    #[must_use]
    pub fn first_on_target(&self, binding: &AppearanceBinding) -> Option<&'a AppearanceBinding> {
        let target = outside_instances(&binding.target).and_then(target_record)?;
        self.bindings(target).first().copied()
    }

    /// The appearance that `binding` assigns, where the document holds it.
    #[must_use]
    pub fn appearance(&self, binding: &AppearanceBinding) -> Option<&'a Appearance> {
        self.appearances.get(binding.appearance.as_ref()).copied()
    }

    /// The body that holds the face or the cage `id`.
    pub fn body(&self, id: &impl AsRef<Identity>) -> Option<&'a Identity> {
        self.record(id.as_ref()).body
    }

    /// What the record `id` and the bindings on it state, without what it
    /// inherits: the colour of the record, else the first binding.
    pub fn stated(&self, id: &impl AsRef<Identity>) -> Option<Look<'a>> {
        self.stated_on(id.as_ref(), self.record(id.as_ref()).color)
    }

    /// The statement that colours the record `id`: the one on the record, else
    /// the one on its body, else the one on the definition that owns it.
    pub fn look(&self, id: &impl AsRef<Identity>) -> Option<Look<'a>> {
        let record = self.record(id.as_ref());
        self.stated_on(id.as_ref(), record.color)
            .or_else(|| {
                let body = record.body?;
                self.stated_on(body, self.record(body).color)
            })
            .or_else(|| self.stated_on(record.definition?, None))
    }

    /// The colour that the record `id` shows.
    pub fn color(&self, id: &impl AsRef<Identity>) -> Option<Color> {
        self.look(id).and_then(|look| look.color)
    }

    /// Whether the bound appearance states a base colour, and the target of
    /// `binding` shows it here.
    #[must_use]
    pub fn shows(&self, binding: &AppearanceBinding) -> bool {
        let base = self
            .appearance(binding)
            .and_then(|appearance| appearance.base_color);
        base.is_some()
            && outside_instances(&binding.target)
                .and_then(target_record)
                .is_some_and(|target| self.color(target) == base)
    }

    /// Whether the record `id` is shown: no gate on it or on its body hides
    /// it, whether its own flag, a binding, or a layer. The flag of an
    /// occurrence resolves through the configurations of its scope (§5.11)
    /// and is not one of these gates.
    pub fn is_shown(&self, id: &impl AsRef<Identity>) -> bool {
        let shown = |id: &Identity, record: Displayed<'a>| {
            record.visible != Some(false)
                && !self.on_hidden_layer.contains(id)
                && self
                    .bindings
                    .get(id)
                    .is_none_or(|bound| bound.iter().all(|binding| binding.visible != Some(false)))
        };
        let record = self.record(id.as_ref());
        shown(id.as_ref(), record)
            && record
                .body
                .is_none_or(|body| shown(body, self.record(body)))
    }

    fn record(&self, id: &Identity) -> Displayed<'a> {
        self.records.get(id).copied().unwrap_or_default()
    }

    fn stated_on(&self, id: &Identity, own: Option<Color>) -> Option<Look<'a>> {
        let bound = self.bindings.get_key_value(id);
        let Some(shown) = own else {
            let (&on, bound) = bound?;
            let appearance = self.appearance(bound.first()?);
            return Some(Look {
                on,
                color: appearance.and_then(|appearance| appearance.base_color),
                appearance,
            });
        };
        let (&on, _) = self.records.get_key_value(id)?;
        let appearance = bound.and_then(|(_, bound)| {
            bound
                .iter()
                .filter_map(|binding| self.appearance(binding))
                .find(|appearance| {
                    appearance
                        .base_color
                        .is_some_and(|base| (base.r, base.g, base.b) == (shown.r, shown.g, shown.b))
                })
        });
        Some(Look {
            on,
            color: own,
            appearance,
        })
    }
}

/// `ir` with the display of its bodies and faces in their own fields: the
/// colour of a body is the one it shows, the colour of a face is the one
/// stated on the face, and a body that any gate hides has the flag `false`
/// ([`DisplayIndex`]). A face that takes its colour from its body keeps no
/// colour. A writer that derives new records from these, with other ids, takes
/// this document, because a derived record keeps the fields and no binding.
/// The document is a copy, so any other writer asks the index. `None` where
/// the fields state this already.
#[must_use]
pub fn with_own_display(ir: &CadIr) -> Option<CadIr> {
    let model = &ir.model;
    if model.appearance_bindings.is_empty() && model.presentation_layers.is_empty() {
        return None;
    }
    let display = DisplayIndex::of(ir);
    let bodies: Vec<_> = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .filter_map(|(at, body)| {
            let color = display.color(&body.id);
            let visible = if display.is_shown(&body.id) {
                body.visible
            } else {
                Some(false)
            };
            ((color, visible) != (body.color, body.visible)).then_some((at, color, visible))
        })
        .collect();
    let faces: Vec<_> = ir
        .geometry
        .faces
        .iter()
        .enumerate()
        .filter(|(_, face)| face.color.is_none())
        .filter_map(|(at, face)| Some((at, display.stated(&face.id)?.color?)))
        .collect();
    if bodies.is_empty() && faces.is_empty() {
        return None;
    }
    let mut out = ir.clone();
    for (at, color, visible) in bodies {
        let body = &mut out.geometry.bodies[at];
        body.color = color;
        body.visible = visible;
    }
    for (at, color) in faces {
        out.geometry.faces[at].color = Some(color);
    }
    Some(out)
}

/// Each record that states its own display or inherits one.
fn records(ir: &CadIr) -> ById<'_, Displayed<'_>> {
    let mut records: ById<'_, Displayed<'_>> = HashMap::default();
    for definition in &ir.model.product_definitions {
        for body in &definition.bodies {
            records
                .entry(body.as_ref())
                .or_default()
                .definition
                .get_or_insert(definition.id.as_ref());
        }
    }
    for body in ir.geometry.bodies.iter().rev() {
        let record = records.entry(body.id.as_ref()).or_default();
        record.color = body.color;
        record.visible = body.visible;
    }
    let mut regions: ById<'_, &Identity> = HashMap::default();
    for region in &ir.geometry.regions {
        regions
            .entry(region.id.as_ref())
            .or_insert(region.body.as_ref());
    }
    let mut shells: ById<'_, Displayed<'_>> = HashMap::default();
    for shell in &ir.geometry.shells {
        let body = regions.get(shell.region.as_ref()).copied();
        let inherited = Displayed {
            body,
            definition: body
                .and_then(|body| records.get(body))
                .and_then(|body| body.definition),
            ..Displayed::default()
        };
        shells.entry(shell.id.as_ref()).or_insert(inherited);
        for subd in shell.subds() {
            records.entry(subd.as_ref()).or_insert(inherited);
        }
    }
    records.reserve(ir.geometry.faces.len());
    for face in &ir.geometry.faces {
        let inherited = shells.get(face.shell.as_ref()).copied().unwrap_or_default();
        records.entry(face.id.as_ref()).or_insert(Displayed {
            color: face.color,
            ..inherited
        });
    }
    for mesh in &ir.model.tessellations {
        if let Meshed::Definition {
            definition,
            color,
            visible,
            ..
        } = &mesh.of
        {
            records.entry(mesh.id.as_ref()).or_insert(Displayed {
                color: *color,
                visible: *visible,
                body: None,
                definition: Some(definition.as_ref()),
            });
        }
    }
    for cloud in &ir.model.point_clouds {
        records.entry(cloud.id.as_ref()).or_insert(Displayed {
            color: cloud.color,
            visible: cloud.visible,
            body: None,
            definition: Some(cloud.definition.as_ref()),
        });
    }
    records
}

fn outside_instances<T>(target: &InstanceTarget<T>) -> Option<&T> {
    (target.path.is_none() && target.state.is_none()).then_some(&target.entity)
}

/// The record that `entity` names as a whole, where it names one.
pub(crate) fn target_record(entity: &AppearanceTarget) -> Option<&Identity> {
    Some(match entity {
        AppearanceTarget::Body(id) => id.as_ref(),
        AppearanceTarget::Occurrence(id) => id.as_ref(),
        AppearanceTarget::Definition(id) => id.as_ref(),
        AppearanceTarget::Face(id) => id.as_ref(),
        AppearanceTarget::Edge(id) => id.as_ref(),
        AppearanceTarget::Vertex(id) => id.as_ref(),
        AppearanceTarget::Surface(id) => id.as_ref(),
        AppearanceTarget::Curve(id) => id.as_ref(),
        AppearanceTarget::Point(id) => id.as_ref(),
        AppearanceTarget::Tessellation(id) => id.as_ref(),
        AppearanceTarget::Record { id, .. } => id,
        AppearanceTarget::TriangleGroup { .. } | AppearanceTarget::Unresolved => return None,
    })
}

/// The record that a layer item names, where an appearance can name it too.
pub(crate) fn item_record(item: &PresentationItem) -> Option<&Identity> {
    Some(match item {
        PresentationItem::Body { body } => body.as_ref(),
        PresentationItem::Face { face } => face.as_ref(),
        PresentationItem::Edge { edge } => edge.as_ref(),
        PresentationItem::Vertex { vertex } => vertex.as_ref(),
        PresentationItem::Point { point } => point.as_ref(),
        PresentationItem::Curve { curve } => curve.as_ref(),
        PresentationItem::Surface { surface } => surface.as_ref(),
        PresentationItem::Tessellation { tessellation } => tessellation.as_ref(),
        PresentationItem::PointCloud { point_cloud } => point_cloud.as_ref(),
        PresentationItem::Occurrence { occurrence } => occurrence.as_ref(),
        PresentationItem::Product { .. }
        | PresentationItem::Pmi { .. }
        | PresentationItem::Source { .. } => return None,
    })
}
