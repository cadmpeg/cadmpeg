// SPDX-License-Identifier: Apache-2.0
//! The camera that a view shows the model through.

use std::collections::BTreeMap;

use cadmpeg_ir::design::refs::{Member, Position};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::drawings::{EdgeClass, View, ViewDerivation};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::pmi::PmiTarget;
use cadmpeg_ir::products::ProductDefinition;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::{Edge, EdgeCarrier};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{OrthonormalFrame3, UnitVector3};

use super::{curves, PlannedView, Writer};
use crate::geometry;
use crate::writer::{refs, Emitter, Ref};

/// The pieces of a circumscribed polygon that stands for a circle.
const PIECES: u32 = 64;

/// The classes that `camera_model_d3_with_hlhsr` removes.
const HIDDEN: [EdgeClass; 4] = [
    EdgeClass::HiddenHard,
    EdgeClass::HiddenSmooth,
    EdgeClass::HiddenSeam,
    EdgeClass::HiddenIso,
];

const NO_AXES: &str = "its camera, of which the document does not state the axes";
const NO_SHOWN: &str = "its camera; the document does not state what it shows";
const NO_SHAPE: &str = "its camera; the shape that it shows was not written";
const NO_EXTENT: &str = "its camera; the extent of what it shows is not known";
const NO_SCALE: &str = "its camera; the document does not state its scale";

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
        let scale = planned.scale.ok_or(NO_SCALE)?.get();
        let shows = self.shows(planned, views);
        if shows.is_empty() {
            return Err(NO_SHOWN);
        }
        let definition = self.definition(shows);
        let shape = match definition {
            Some(definition) if !self.b.definition_shapes.is_empty() => {
                let shapes = &self.b.definition_shapes;
                shapes.get(definition.id.as_str()).copied()
            }
            _ => self.b.default_product_definition_shape,
        };
        let representation = shape.and_then(|shape| self.b.shape_representations.get(&shape));
        let representation = *representation.ok_or(NO_SHAPE)?;
        let window = self.window(planned, axes, shows, views).ok_or(NO_EXTENT)?;
        let whole = definition.is_some_and(|definition| {
            let product = PmiTarget::Product {
                product: definition.id.clone(),
            };
            *shows == [InstanceTarget::new(product)]
        });
        if !whole {
            let what = "the part of a product that it shows; its camera shows the whole product";
            self.charges.reduced(planned.drawing, what);
        }
        let what = "window and planes of its camera";
        self.charges.assumed(planned.drawing, what);
        if window.assumed {
            let what = "model point at its origin";
            self.charges.assumed(planned.drawing, what);
        }
        let volume = self.view_volume(view, &window);
        let camera = self
            .camera_model(planned, axes, &window, volume, removes_hidden)
            .ok_or(NO_AXES)?;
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
        planned: &PlannedView<'a>,
        [x, _, z]: [Vector3; 3],
        window: &Window,
        volume: Ref,
        removes_hidden: bool,
    ) -> Option<Ref> {
        let e = &mut self.b.emitter;
        let (x, z) = (UnitVector3::new(x)?, UnitVector3::new(z)?);
        let system = geometry::placement(e, window.origin, z, x);
        let clipping = match &planned.view.derivation {
            Some(ViewDerivation::Section { origin, normal, .. }) => {
                let plane = (*origin).zip(*normal).and_then(|(origin, removed)| {
                    // The clipping keeps the side that its normal points to.
                    let kept = Vector3::from(*removed.as_raw()).unit()?.scale(-1.0);
                    let kept = UnitVector3::new(kept)?;
                    let point = geometry::point(e, origin.get());
                    let axis = geometry::direction(e, kept.into());
                    let placement = e.emit("AXIS2_PLACEMENT_3D", &format!("'',{point},{axis},$"));
                    Some(e.emit("PLANE", &format!("'',{placement}")))
                });
                if plane.is_none() {
                    let what = "its section, of which the document does not state the plane";
                    self.charges.reduced(planned.drawing, what);
                }
                plane
            }
            _ => None,
        };
        let base = format!("{system},{volume}");
        Some(match (removes_hidden, clipping) {
            (false, None) => e.emit("CAMERA_MODEL_D3", &format!("'',{base}")),
            (true, None) => e.emit("CAMERA_MODEL_D3_WITH_HLHSR", &format!("'',{base},.T.")),
            (false, Some(plane)) => e.emit(
                "CAMERA_MODEL_D3_MULTI_CLIPPING",
                &format!("'',{base},{}", refs(&[plane])),
            ),
            (true, Some(plane)) => e.emit_raw(
                "CAMERA_MODEL_D3",
                &format!(
                    "(CAMERA_MODEL() CAMERA_MODEL_D3({base}) CAMERA_MODEL_D3_MULTI_CLIPPING({}) CAMERA_MODEL_D3_WITH_HLHSR(.T.) GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM(''))",
                    refs(&[plane])
                ),
            ),
        })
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
        let definitions = &self.b.ir.model.product_definitions;
        let mut named = shows.iter().map(|shown| self.contexts.of_target(shown));
        let first = named.next().flatten();
        let one = first.filter(|first| named.all(|other| other == Some(*first)));
        match one {
            Some(id) => definitions
                .iter()
                .find(|definition| definition.id.as_str() == id),
            None => definitions.iter().find(|definition| definition.is_root()),
        }
    }

    /// The part of the view frame that holds what the view shows. A model point
    /// at the origin that the document does not state is the centre of what
    /// the view shows.
    fn window(
        &self,
        planned: &PlannedView<'a>,
        axes: [Vector3; 3],
        shows: &[InstanceTarget<PmiTarget>],
        views: &BTreeMap<&'a str, PlannedView<'a>>,
    ) -> Option<Window> {
        let view = planned.view;
        let along = |point: Point3| {
            let vector = Vector3::new(point.x, point.y, point.z);
            axes.map(|axis| axis.dot(vector))
        };
        let shown = self.points(shows).filter(|points| !points.is_empty());
        let shown = shown.map(|points| {
            points.iter().fold(
                [[f64::INFINITY, f64::NEG_INFINITY]; 3],
                |mut extents, point| {
                    for (extent, value) in extents.iter_mut().zip(along(*point)) {
                        *extent = [extent[0].min(value), extent[1].max(value)];
                    }
                    extents
                },
            )
        });
        if let Some(ViewDerivation::Detail {
            of: Some(parent),
            center: Some(center),
            radius: Some(radius),
            ..
        }) = &view.derivation
        {
            let parent = views.get(parent.as_str())?;
            let detailed = matches!(parent.view.derivation, Some(ViewDerivation::Detail { .. }));
            let [x, y, _] = parent.view.axes().filter(|_| !detailed)?;
            let whole = self.window(parent, parent.view.axes()?, shows, views)?;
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
        let origin = match (view.origin, shown) {
            (Some(origin), _) => origin.get(),
            (None, Some(extents)) => {
                let mut at = Point3::new(0.0, 0.0, 0.0);
                for (axis, [low, high]) in axes.into_iter().zip(extents) {
                    at = at.translated(axis, f64::midpoint(low, high));
                }
                at
            }
            (None, None) => return None,
        };
        let base = along(origin);
        let extents = shown.map(|extents| {
            let [x, y, z] = extents;
            [
                x.map(|value| value - base[0]),
                y.map(|value| value - base[1]),
                z.map(|value| value - base[2]),
            ]
        });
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

    /// Points whose hull holds what `shows` names. `None` where it is not known.
    fn points(&self, shows: &[InstanceTarget<PmiTarget>]) -> Option<Vec<Point3>> {
        let mut points = Vec::new();
        for shown in shows {
            let placement = match &shown.path {
                Some(path) => self.path(path)?,
                None => Transform::identity(),
            };
            match &shown.entity {
                PmiTarget::Body { body } => self.body(body.as_str(), placement, &mut points)?,
                PmiTarget::Product { product } => {
                    self.product(product.as_str(), placement, &mut Vec::new(), &mut points)?;
                }
                PmiTarget::Occurrence { occurrence } => {
                    let mut path = Vec::new();
                    self.occurrence(occurrence, placement, &mut path, &mut points)?;
                }
                PmiTarget::Feature { feature } => {
                    let after = Position::After(Member::Feature(feature.clone()));
                    let scopes = &self.b.ir.design.scopes;
                    let mut states = scopes
                        .iter()
                        .flat_map(|scope| &scope.current)
                        .filter(|state| state.at == after);
                    for body in &states.next()?.bodies {
                        self.body(body.as_str(), placement, &mut points)?;
                    }
                }
                _ => return None,
            }
        }
        Some(points)
    }

    fn placed(&self, id: &OccurrenceId) -> Option<&'a cadmpeg_ir::products::Occurrence> {
        let occurrences = &self.b.ir.model.occurrences;
        occurrences.iter().find(|occurrence| occurrence.id == *id)
    }

    fn path(&self, path: &OccurrencePath) -> Option<Transform> {
        path.0
            .iter()
            .try_fold(Transform::identity(), |placement, step| {
                let StepRef::Occurrence(occurrence) = &step.occurrence else {
                    return None;
                };
                placement.compose(self.placed(occurrence)?.transform?).ok()
            })
    }

    fn occurrence(
        &self,
        id: &OccurrenceId,
        placement: Transform,
        path: &mut Vec<&'a str>,
        points: &mut Vec<Point3>,
    ) -> Option<()> {
        let occurrence = self.placed(id)?;
        if occurrence.suppressed == Some(true) {
            return Some(());
        }
        let placement = placement.compose(occurrence.transform?).ok()?;
        self.product(occurrence.prototype.as_str(), placement, path, points)
    }

    fn product(
        &self,
        id: &str,
        placement: Transform,
        path: &mut Vec<&'a str>,
        points: &mut Vec<Point3>,
    ) -> Option<()> {
        let definitions = &self.b.ir.model.product_definitions;
        let definition = definitions
            .iter()
            .find(|definition| definition.id.as_str() == id)
            .filter(|definition| !path.contains(&definition.id.as_str()))?;
        for body in &definition.bodies {
            self.body(body.as_str(), placement, points)?;
        }
        path.push(definition.id.as_str());
        for occurrence in &definition.occurrences {
            self.occurrence(occurrence, placement, path, points)?;
        }
        path.pop();
        Some(())
    }

    /// Adds points whose hull holds a body: its vertices, its edges, and the
    /// surfaces that reach over the edges of their faces.
    fn body(&self, id: &str, placement: Transform, points: &mut Vec<Point3>) -> Option<()> {
        let body = self.b.bodies.get(id).copied()?;
        let placement = match body.transform {
            Some(own) => placement.compose(own).ok()?,
            None => placement,
        };
        let mut hull = Vec::new();
        for region in self.b.children.complete_body_regions(&body.id)? {
            for shell in self.b.children.complete_shells(region)? {
                let shell = self.b.shells.get(shell.as_str()).copied()?;
                if shell.subds().next().is_some() {
                    return None;
                }
                for edge in shell.wire_edges() {
                    self.edge(edge.as_str(), &mut hull)?;
                }
                for vertex in shell.free_vertices() {
                    self.vertex(vertex.as_str(), &mut hull)?;
                }
                for face in self.b.children.complete_shell_faces(&shell.id)? {
                    let surface = self.b.surfaces.get(face.surface.as_str())?;
                    surface_points(surface.geometry.solved()?, &mut hull)?;
                    for id in face.loops.stated() {
                        let boundary = self.b.loops.get(id.as_str())?;
                        for vertex in boundary.vertices() {
                            self.vertex(vertex.as_str(), &mut hull)?;
                        }
                        for coedge in boundary.coedges() {
                            let coedge = self.b.coedges.get(coedge.as_str())?;
                            self.edge(coedge.edge.as_str(), &mut hull)?;
                        }
                    }
                }
            }
        }
        for point in hull {
            points.push(placement.apply_point(point)?.get());
        }
        Some(())
    }

    fn vertex(&self, id: &str, hull: &mut Vec<Point3>) -> Option<()> {
        let vertex = self.b.vertices.get(id)?;
        let point = self.b.points.get(vertex.point.as_str())?;
        hull.push(point.position().get());
        Some(())
    }

    fn edge(&self, id: &str, hull: &mut Vec<Point3>) -> Option<()> {
        let edge = self.b.edges.get(id).copied()?;
        for vertex in edge.vertices() {
            self.vertex(vertex.as_str(), hull)?;
        }
        match edge.curve() {
            Some(curve) => {
                let curve = self.b.curves.get(curve.as_str())?;
                curve_points(edge, curve.geometry.solved()?, hull)
            }
            None => Some(()),
        }
    }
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

fn curve_points(edge: &Edge, curve: &SolvedCurveGeometry, hull: &mut Vec<Point3>) -> Option<()> {
    let range = match &edge.carrier {
        EdgeCarrier::Bounded(..) => edge.param_range().map(|range| *range.as_raw()),
        _ => None,
    };
    match curve {
        SolvedCurveGeometry::Line(_) | SolvedCurveGeometry::Degenerate(_) => {}
        SolvedCurveGeometry::Circle(circle) => {
            let radius = circle.radius().get();
            conic(
                circle.center().get(),
                circle.frame(),
                [radius; 2],
                range,
                hull,
            );
        }
        SolvedCurveGeometry::Ellipse(ellipse) => {
            let radii = [ellipse.major_radius().get(), ellipse.minor_radius().get()];
            conic(ellipse.center().get(), ellipse.frame(), radii, range, hull);
        }
        SolvedCurveGeometry::Nurbs(nurbs) => {
            hull.extend(nurbs.control_points().into_iter().map(FinitePoint3::get));
        }
        SolvedCurveGeometry::Polyline(polyline) => {
            hull.extend(polyline.points().map(FinitePoint3::get));
        }
        _ => return None,
    }
    Some(())
}

/// The corners of a polygon about an arc of a circle or an ellipse.
fn conic(
    center: Point3,
    frame: &OrthonormalFrame3,
    [across, up]: [f64; 2],
    range: Option<[f64; 2]>,
    hull: &mut Vec<Point3>,
) {
    let turn = std::f64::consts::TAU;
    let [start, end] = range
        .filter(|[start, end]| (end - start).abs() <= turn)
        .unwrap_or([0.0, turn]);
    let piece = (end - start) / f64::from(PIECES);
    let outer = 1.0 / (piece / 2.0).portable_cos();
    let x = Vector3::from(*frame.reference());
    let y = Vector3::from(*frame.axis()).cross(x);
    let (x, y) = (x.scale(across), y.scale(up));
    hull.extend((0..PIECES).map(|index| {
        let (sin, cos) = (start + piece * (f64::from(index) + 0.5)).portable_sin_cos();
        center.translated(x.scale(cos) + y.scale(sin), outer)
    }));
}

/// Adds points whose hull holds what of a face is not in the hull of its edges.
fn surface_points(surface: &SolvedSurfaceGeometry, hull: &mut Vec<Point3>) -> Option<()> {
    let mut cube = |center: Point3, frame: &OrthonormalFrame3, across: f64, up: f64| {
        let z = Vector3::from(*frame.axis());
        let x = Vector3::from(*frame.reference());
        let y = z.cross(x);
        for corner in 0..8_u8 {
            let side = |bit: u8, reach: f64| if corner & bit == 0 { reach } else { -reach };
            let offset = x.scale(side(1, across)) + y.scale(side(2, across)) + z.scale(side(4, up));
            hull.push(center.translated(offset, 1.0));
        }
    };
    match surface {
        SolvedSurfaceGeometry::Plane(_)
        | SolvedSurfaceGeometry::Cylinder(_)
        | SolvedSurfaceGeometry::Cone(_) => {}
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let radius = sphere.radius().get().abs();
            cube(sphere.center().get(), sphere.frame(), radius, radius);
        }
        SolvedSurfaceGeometry::Torus(torus) => {
            let tube = torus.minor_radius().get().abs();
            let across = torus.major_radius().get() + tube;
            cube(torus.center().get(), torus.frame(), across, tube);
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => {
            hull.extend(nurbs.poles().into_iter().map(FinitePoint3::get));
        }
        SolvedSurfaceGeometry::Polygonal(mesh) => {
            hull.extend(mesh.vertices().iter().map(|vertex| vertex.get()));
        }
        _ => return None,
    }
    Some(())
}
