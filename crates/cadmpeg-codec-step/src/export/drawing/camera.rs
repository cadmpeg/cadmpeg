// SPDX-License-Identifier: Apache-2.0
//! The camera that a view shows the model through.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::drawings::{EdgeClass, View, ViewDerivation};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::units::UnitVector3;

use super::extent::Bounds;
use super::{curves, PlannedView, Writer};
use crate::geometry;
use crate::writer::{refs, string, Emitter, Ref};

/// The classes that `camera_model_d3_with_hlhsr` removes.
const HIDDEN: [EdgeClass; 4] = [
    EdgeClass::HiddenHard,
    EdgeClass::HiddenSmooth,
    EdgeClass::HiddenSeam,
    EdgeClass::HiddenIso,
];

/// The name of a camera whose model point at the view origin is made up.
const ORIGIN_ASSUMED: &str = "origin assumed";

const NO_AXES: &str = "its camera, of which the document does not state the axes";
const NO_SHOWN: &str = "its camera; the document does not state what it shows";
const NO_SHAPE: &str = "its camera; the shape that it shows has no items of its own in the file";
const NO_EXTENT: &str = "its camera; the extent of what it shows is not known";
const NO_SCALE: &str = "its camera; the document does not state its scale";
const NO_PLANE: &str = "its camera; the document does not state the plane of its section";

/// What a camera shows.
enum Shown<'a> {
    /// All that a product, or a document with none, holds.
    Whole(Option<&'a ProductDefinition>),
    /// Some of the bodies of a product.
    Bodies(BTreeSet<&'a str>),
}

/// The part of the view frame that a camera shows.
struct Window {
    /// The model point at the origin of the view frame.
    origin: Point3,
    /// Whether the document does not state `origin`.
    assumed: bool,
    /// Half the extent along each axis of the view plane.
    half: [f64; 2],
    /// The least and the greatest height over the view plane.
    heights: Option<[f64; 2]>,
}

/// A section plane: a point on it, and the side that is kept.
type Plane = (Point3, UnitVector3);

impl<'a> Writer<'_, 'a> {
    /// The image of a view's camera, or what the view is written without.
    pub(super) fn camera(
        &mut self,
        planned: &PlannedView<'a>,
        views: &BTreeMap<&'a str, PlannedView<'a>>,
    ) -> Result<Ref, &'static str> {
        let view = planned.view;
        let lost = match &view.derivation {
            Some(ViewDerivation::Projected { .. }) => Some("the fact that it is projected"),
            Some(ViewDerivation::Detail { .. }) => Some("the fact that it is a detail"),
            Some(ViewDerivation::Section { of, mark, .. }) => (of.is_some() || mark.is_some())
                .then_some("the view that its section is cut from, and its section mark"),
            None => None,
        };
        if let Some(what) = lost {
            self.charges.reduced(planned.drawing, what);
        }
        let removes_hidden = HIDDEN
            .iter()
            .all(|class| view.edge_classes.get(class) == Some(&false));
        if !(view.edge_classes.is_empty() || removes_hidden && view.edge_classes.len() == 4) {
            let what = "a class of edges that it draws or omits";
            self.charges.reduced(planned.drawing, what);
        }
        let axes = view.axes().ok_or(NO_AXES)?;
        let [x, _, z] = axes;
        let frame = UnitVector3::new(x).zip(UnitVector3::new(z));
        let (x, z) = frame.ok_or(NO_AXES)?;
        let scale = planned.scale.ok_or(NO_SCALE)?.get();
        let plane = section_plane(view)?;
        let shows = self.shows(planned, views);
        if shows.is_empty() {
            return Err(NO_SHOWN);
        }
        let shown = self.shown(shows).ok_or(NO_SHAPE)?;
        let whole = match &shown {
            Shown::Whole(definition) => Some(self.representation(*definition).ok_or(NO_SHAPE)?),
            Shown::Bodies(_) => None,
        };
        let bounds = match &shown {
            Shown::Whole(Some(definition)) => {
                self.extents.of_definition(self.b, definition.id.as_str())
            }
            Shown::Whole(None) => {
                let bodies = self.b.ir.geometry.bodies.iter();
                self.extents
                    .of_bodies(self.b, bodies.map(|body| body.id.as_str()))
            }
            Shown::Bodies(bodies) => self.extents.of_bodies(self.b, bodies.iter().copied()),
        };
        let bounds = bounds.filter(|bounds| !bounds.hull.is_empty());
        let window = window(planned, axes, bounds, views).ok_or(NO_EXTENT)?;
        let representation = match (whole, &shown) {
            (Some(representation), _) => representation,
            (None, Shown::Bodies(bodies)) => {
                let what = "the product of what it shows; its camera shows the bodies alone";
                self.charges.reduced(planned.drawing, what);
                self.bodies_alone(bodies)
            }
            (None, Shown::Whole(_)) => return Err(NO_SHAPE),
        };
        let what = "window and planes of its camera";
        self.charges.assumed(planned.drawing, what);
        if window.assumed {
            let what = "model point at its origin";
            self.charges.assumed(planned.drawing, what);
        }
        let volume = self.view_volume(view, &window);
        let camera = self.camera_model([x, z], &window, plane, volume, removes_hidden);
        let cameras = self.cameras.entry(representation.0).or_default();
        cameras.push(camera);
        let e = &mut self.b.emitter;
        let usage = e.emit("CAMERA_USAGE", &format!("{camera},{representation}"));
        let [across, up] = window.half.map(|half| half * scale);
        let corner = geometry::placement2(e, Point2::new(-across, -up), None);
        let image = e.emit("PLANAR_BOX", &planar_box(across, up, corner));
        Ok(e.emit_raw(
            "CAMERA_IMAGE_3D_WITH_SCALE",
            &format!(
                "(CAMERA_IMAGE() CAMERA_IMAGE_3D_WITH_SCALE() GEOMETRIC_REPRESENTATION_ITEM() MAPPED_ITEM({usage},{image}) REPRESENTATION_ITEM(''))"
            ),
        ))
    }

    /// The shape representation of a product.
    fn representation(&self, definition: Option<&ProductDefinition>) -> Option<Ref> {
        let shape = match definition {
            Some(definition) => self
                .b
                .definition_shapes
                .get(definition.id.as_str())
                .copied(),
            None => self.b.default_product_definition_shape,
        };
        self.b.shape_representations.get(&shape?).copied()
    }

    /// A shape representation of `bodies`. It is in no relationship to the
    /// product, which holds the same items.
    fn bodies_alone(&mut self, bodies: &BTreeSet<&'a str>) -> Ref {
        let items = bodies
            .iter()
            .filter_map(|body| self.b.body_item_refs.get(*body))
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        let key = items.iter().map(|item| item.0).collect::<Vec<_>>();
        if let Some(representation) = self.parts.get(&key) {
            return *representation;
        }
        let representation = self.b.emitter.emit(
            "SHAPE_REPRESENTATION",
            &format!("'',{},{}", refs(&items), self.model),
        );
        self.parts.insert(key, representation);
        representation
    }

    fn view_volume(&mut self, view: &View, window: &Window) -> Ref {
        let [across, up] = window.half;
        let reach = 2.0 * across.max(up);
        let [low, high] = window
            .heights
            .map_or([-1000.0 * reach, 1000.0 * reach], |[low, high]| {
                [low - reach, high + reach]
            });
        let (projection, eye, front) = match view.perspective {
            Some(distance) => {
                let distance = distance.get();
                (".CENTRAL.", distance, high.min(0.999 * distance))
            }
            None => (".PARALLEL.", high.max(0.0) + reach, high),
        };
        let e = &mut self.b.emitter;
        let eye = geometry::point(e, Point3::new(0.0, 0.0, eye));
        let corner = geometry::placement(
            e,
            Point3::new(-across, -up, 0.0),
            UnitVector3::Z_AXIS,
            UnitVector3::X_AXIS,
        );
        let window = e.emit("PLANAR_BOX", &planar_box(across, up, corner));
        // ISO 10303-46 camera_image_3d_with_scale WR3: the front plane and the
        // sides of the volume clip.
        e.emit(
            "VIEW_VOLUME",
            &format!(
                "{projection},{eye},0.,{},.T.,{},.F.,.T.,{window}",
                Emitter::real(front),
                Emitter::real(low)
            ),
        )
    }

    fn camera_model(
        &mut self,
        [x, z]: [UnitVector3; 2],
        window: &Window,
        plane: Option<Plane>,
        volume: Ref,
        removes_hidden: bool,
    ) -> Ref {
        let e = &mut self.b.emitter;
        let system = geometry::placement(e, window.origin, z, x);
        let clipping = plane.map(|(point, kept)| {
            let point = geometry::point(e, point);
            let axis = geometry::direction(e, kept.into());
            let placement = e.emit("AXIS2_PLACEMENT_3D", &format!("'',{point},{axis},$"));
            let plane = e.emit("PLANE", &format!("'',{placement}"));
            refs(&[plane])
        });
        let base = format!("{system},{volume}");
        let name = string(if window.assumed { ORIGIN_ASSUMED } else { "" });
        match (removes_hidden, clipping) {
            (false, None) => e.emit("CAMERA_MODEL_D3", &format!("{name},{base}")),
            (true, None) => e.emit(
                "CAMERA_MODEL_D3_WITH_HLHSR",
                &format!("{name},{base},.T."),
            ),
            (false, Some(clipping)) => e.emit(
                "CAMERA_MODEL_D3_MULTI_CLIPPING",
                &format!("{name},{base},{clipping}"),
            ),
            (true, Some(clipping)) => e.emit_raw(
                "CAMERA_MODEL_D3",
                &format!(
                    "(CAMERA_MODEL() CAMERA_MODEL_D3({base}) CAMERA_MODEL_D3_MULTI_CLIPPING({clipping}) CAMERA_MODEL_D3_WITH_HLHSR(.T.) GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM({name}))"
                ),
            ),
        }
    }

    /// What a view shows: its own entries, or those of its group, or those of
    /// the view that it is derived from.
    fn shows(
        &self,
        planned: &PlannedView<'a>,
        views: &BTreeMap<&'a str, PlannedView<'a>>,
    ) -> &'a [InstanceTarget<PmiTarget>] {
        let mut seen = Vec::new();
        let (mut drawing, mut group) = (planned.drawing, planned.group);
        loop {
            let own = drawing.shows();
            let shows = if own.is_empty() { group } else { own };
            let id = drawing.id.as_str();
            if !shows.is_empty() || seen.contains(&id) {
                return shows;
            }
            seen.push(id);
            let Some(parent) = drawing.derivation_of() else {
                return shows;
            };
            let Some(next) = self.by_id.get(parent.as_str()).copied() else {
                return shows;
            };
            drawing = next;
            group = views.get(parent.as_str()).map_or(&[], |view| view.group);
        }
    }

    /// The definition in whose coordinates the entries of `shows` are: the one
    /// that they name, and otherwise the root.
    fn definition(&self, shows: &[InstanceTarget<PmiTarget>]) -> Option<&'a ProductDefinition> {
        let mut named = shows.iter().map(|shown| self.contexts.of_target(shown));
        let first = named.next().flatten();
        match first.filter(|first| named.all(|other| other == Some(*first))) {
            Some(id) => self.extents.definition(id),
            None => self.root,
        }
    }

    /// What `shows` names, where its items are in the shape representation of
    /// one product. An occurrence, and what is in one, has none there.
    fn shown(&self, shows: &'a [InstanceTarget<PmiTarget>]) -> Option<Shown<'a>> {
        let definition = self.definition(shows);
        let product = definition.filter(|_| !self.b.definition_shapes.is_empty());
        let mut bodies = BTreeSet::new();
        for shown in shows {
            let here = shown.path.is_none();
            match &shown.entity {
                PmiTarget::Product { product: id } if here => {
                    let own = definition.is_some_and(|definition| definition.id == *id);
                    return own.then_some(Shown::Whole(product));
                }
                PmiTarget::Body { body } if here => {
                    bodies.insert(body.as_str());
                }
                PmiTarget::Feature { feature } if here => {
                    let state = self.states.get(feature.as_str())?;
                    bodies.extend(state.iter().map(BodyId::as_str));
                }
                _ => return None,
            }
        }
        let written = |id: &str| self.b.body_item_refs.contains_key(id);
        let owner = definition.map(|definition| definition.id.as_str());
        let own = |id: &str| match self.owners.get(id) {
            Some(known) => known.is_some() && *known == owner,
            None => true,
        };
        if bodies.is_empty() || !bodies.iter().all(|id| written(id) && own(id)) {
            return None;
        }
        let all = match product {
            Some(product) => {
                let mut content = product.bodies.iter().map(BodyId::as_str);
                product.occurrences.is_empty()
                    && content.all(|id| bodies.contains(id) || !written(id))
                    && bodies.iter().all(|id| self.owners.contains_key(id))
            }
            None => {
                let mut content = self.b.ir.geometry.bodies.iter();
                content.all(|body| bodies.contains(body.id.as_str()) || !written(body.id.as_str()))
            }
        };
        Some(if all {
            Shown::Whole(product)
        } else {
            Shown::Bodies(bodies)
        })
    }
}

/// The plane of a section, where the view is one.
fn section_plane(view: &View) -> Result<Option<Plane>, &'static str> {
    let Some(ViewDerivation::Section { origin, normal, .. }) = &view.derivation else {
        return Ok(None);
    };
    let plane = (*origin).zip(*normal).and_then(|(origin, removed)| {
        // The clipping keeps the side that its normal points to.
        let kept = Vector3::from(*removed.as_raw()).unit()?.scale(-1.0);
        Some((origin.get(), UnitVector3::new(kept)?))
    });
    plane.map(Some).ok_or(NO_PLANE)
}

/// The part of the view frame that holds what the view shows. A model point at
/// the origin that the document does not state is the centre of what the view
/// shows.
fn window(
    planned: &PlannedView<'_>,
    axes: [Vector3; 3],
    bounds: Option<Bounds>,
    views: &BTreeMap<&str, PlannedView<'_>>,
) -> Option<Window> {
    let view = planned.view;
    if let Some(ViewDerivation::Detail {
        of: Some(parent),
        center: Some(center),
        radius: Some(radius),
        ..
    }) = &view.derivation
    {
        let parent = views.get(parent.as_str())?;
        let detailed = matches!(parent.view.derivation, Some(ViewDerivation::Detail { .. }));
        let parent_axes = parent.view.axes().filter(|_| !detailed)?;
        let whole = window(parent, parent_axes, bounds, views)?;
        let [x, y, _] = parent_axes;
        let [u, v] = *center.as_raw();
        let offset = x.scale(u) + y.scale(v);
        return Some(Window {
            origin: view
                .origin
                .map_or_else(|| whole.origin.translated(offset, 1.0), FinitePoint3::get),
            assumed: view.origin.is_none(),
            half: [radius.get(); 2],
            heights: whole.heights,
        });
    }
    let origin = match (view.origin, bounds) {
        (Some(origin), _) => origin.get(),
        (None, Some(bounds)) if !bounds.part.is_empty() => bounds.part.centre(),
        (None, _) => return None,
    };
    let extents = bounds.map(|bounds| bounds.hull.along(origin, axes));
    let heights = extents.map(|[_, _, heights]| heights);
    // What is nearer to the eye than the view plane is drawn larger.
    let nearer = match (view.perspective, heights) {
        (Some(eye), Some([_, high])) if high > 0.0 && high < eye.get() => {
            eye.get() / (eye.get() - high)
        }
        _ => 1.0,
    };
    let mut half = [0.0_f64; 2];
    for point in curves::bounds(view.curves.iter().map(|curve| &curve.geometry)) {
        half = [half[0].max(point[0].abs()), half[1].max(point[1].abs())];
    }
    if let Some([x, y, _]) = extents {
        half = [
            half[0].max(reach(x) * nearer),
            half[1].max(reach(y) * nearer),
        ];
    }
    // A window has an extent along both axes.
    let least = half[0].max(half[1]);
    let half = half.map(|half| if half > 0.0 { half } else { least });
    (least > 0.0 && least.is_finite()).then_some(Window {
        origin,
        assumed: view.origin.is_none(),
        half,
        heights,
    })
}

/// The name, the extents and the placement of a box of twice the half extents.
fn planar_box(across: f64, up: f64, corner: Ref) -> String {
    format!(
        "'',{},{},{corner}",
        Emitter::real(2.0 * across),
        Emitter::real(2.0 * up)
    )
}

fn reach([low, high]: [f64; 2]) -> f64 {
    low.abs().max(high.abs())
}
