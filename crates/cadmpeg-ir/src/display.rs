// SPDX-License-Identifier: Apache-2.0
//! The colour and the visibility of the current records of a document outside
//! a placed instance (§4, D19, D20), read from one index per document.

use std::collections::{HashMap, HashSet};

use crate::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use crate::identity_hash::FastBuildHasher;
use crate::ids::Identity;
use crate::presentation::{hidden_layers, PresentationItem};
use crate::tessellation::Meshed;
use crate::topology::Color;
use crate::CadIr;

#[cfg(test)]
mod tests;

type ById<'a, V> = HashMap<&'a Identity, V, FastBuildHasher>;

/// The statement that colours a record.
#[derive(Debug, Clone, Copy, cadmpeg_derive::New)]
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

/// The colour and visibility stated directly on a record.
pub type OwnDisplay = (Option<Color>, Option<bool>);

/// The owning definition id and directly stated display of a definition mesh.
#[must_use]
pub fn mesh_display(mesh: &crate::tessellation::Tessellation) -> Option<(&Identity, OwnDisplay)> {
    let Meshed::Definition {
        definition,
        color,
        visible,
        ..
    } = &mesh.of
    else {
        return None;
    };
    Some((definition.as_ref(), (*color, *visible)))
}

/// The colour and visibility stated directly on `entity`.
pub fn own_display<'m>(
    model: &'m crate::document::Model,
    topology: &crate::brep::Topology,
    entity: &AppearanceTarget,
    mesh: impl FnOnce(&crate::ids::TessellationId) -> Option<&'m crate::tessellation::Tessellation>,
) -> OwnDisplay {
    match entity {
        AppearanceTarget::Body(id) => topology
            .bodies
            .iter()
            .find(|r| &r.id == id)
            .map_or((None, None), |r| (r.color, r.visible)),
        AppearanceTarget::Face(id) => topology
            .faces
            .iter()
            .find(|r| &r.id == id)
            .map_or((None, None), |r| (r.color, None)),
        AppearanceTarget::Tessellation(id) => mesh(id)
            .and_then(mesh_display)
            .map_or((None, None), |(_, own)| own),
        AppearanceTarget::Record { arena, id } if arena.as_str() == "point_clouds" => model
            .point_clouds
            .iter()
            .find(|c| c.id.as_ref() == id)
            .map_or((None, None), |c| (c.color, c.visible)),
        _ => (None, None),
    }
}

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
        let mut bindings: ById<'a, Vec<&'a AppearanceBinding>> = HashMap::with_capacity_and_hasher(
            ir.model.appearance_bindings.len(),
            FastBuildHasher::default(),
        );
        for binding in &ir.model.appearance_bindings {
            if let Some(target) = binding.target.current().and_then(target_record) {
                bindings.entry(target).or_default().push(binding);
            }
        }
        let mut appearances: ById<'a, &'a Appearance> = HashMap::with_capacity_and_hasher(
            ir.model.appearances.len(),
            FastBuildHasher::default(),
        );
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
            .filter_map(|item| item.current().and_then(item_record))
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
        let target = binding.target.current().and_then(target_record)?;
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
        match self.records.get_key_value(id.as_ref()) {
            Some((&on, record)) => self.stated_on(on, record.color),
            None => self.stated_on_unbound(id.as_ref()),
        }
    }

    /// The statement that colours the record `id`: the one on the record, else
    /// the one on its body, else the one on the definition that owns it.
    pub fn look(&self, id: &impl AsRef<Identity>) -> Option<Look<'a>> {
        let Some((&on, record)) = self.records.get_key_value(id.as_ref()) else {
            return self.stated_on_unbound(id.as_ref());
        };
        self.stated_on(on, record.color)
            .or_else(|| {
                let body = record.body?;
                match self.records.get_key_value(body) {
                    Some((&body_on, body_record)) => self.stated_on(body_on, body_record.color),
                    None => self.stated_on_unbound(body),
                }
            })
            .or_else(|| self.stated_on_unbound(record.definition?))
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
            && binding
                .target
                .current()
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

    fn stated_on_unbound(&self, id: &Identity) -> Option<Look<'a>> {
        if self.bindings.is_empty() {
            return None;
        }
        let (&on, bound) = self.bindings.get_key_value(id)?;
        let appearance = self.appearance(bound.first()?);
        Some(Look {
            color: appearance.and_then(|appearance| appearance.base_color),
            appearance,
            ..Look::new(on)
        })
    }

    fn stated_on(&self, on: &'a Identity, own: Option<Color>) -> Option<Look<'a>> {
        let bound = (!self.bindings.is_empty())
            .then(|| self.bindings.get(on))
            .flatten();
        let Some(shown) = own else {
            let bound = bound?;
            let appearance = self.appearance(bound.first()?);
            return Some(Look {
                color: appearance.and_then(|appearance| appearance.base_color),
                appearance,
                ..Look::new(on)
            });
        };
        let appearance = bound.and_then(|bound| {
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
            color: own,
            appearance,
            ..Look::new(on)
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

fn records<'a>(ir: &'a CadIr) -> ById<'a, Displayed<'a>> {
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
    let owners = ir.geometry.body_owners();
    let inherit = |records: &ById<'a, Displayed<'a>>, body: Option<&'a Identity>| Displayed {
        body,
        definition: body
            .and_then(|body| records.get(body))
            .and_then(|body| body.definition),
        ..Displayed::default()
    };
    let mut shell_inherited: HashMap<&'a str, Displayed<'a>, FastBuildHasher> =
        HashMap::with_capacity_and_hasher(ir.geometry.shells.len(), FastBuildHasher::default());
    for shell in &ir.geometry.shells {
        let inherited = inherit(
            &records,
            owners.of_shell(&shell.id).map(AsRef::<Identity>::as_ref),
        );
        shell_inherited.insert(shell.id.as_str(), inherited);
        for subd in shell.subds() {
            records.entry(subd.as_ref()).or_insert(inherited);
        }
    }
    records.reserve(ir.geometry.faces.len());
    for face in &ir.geometry.faces {
        let inherited = shell_inherited
            .get(face.shell.as_str())
            .copied()
            .unwrap_or_else(|| {
                inherit(
                    &records,
                    owners.of_face(face).map(AsRef::<Identity>::as_ref),
                )
            });
        let color = face.color;
        records.insert(face.id.as_ref(), Displayed { color, ..inherited });
    }
    for mesh in &ir.model.tessellations {
        if let Some((definition, (color, visible))) = mesh_display(mesh) {
            records.entry(mesh.id.as_ref()).or_insert(Displayed {
                color,
                visible,
                body: None,
                definition: Some(definition),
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

/// The identity of the record that `entity` names. A triangle group and an
/// unresolved target name none.
#[must_use]
pub fn target_record(entity: &AppearanceTarget) -> Option<&Identity> {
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
