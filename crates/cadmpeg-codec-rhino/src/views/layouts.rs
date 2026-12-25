// SPDX-License-Identifier: Apache-2.0
//! Page views and detail views as sheets and views of a drawing.

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, DrawingId, Placed, Sheet, SheetSize, View};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::ids::{Identity, IdentityKey};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{MeasuredAlong, Placement};
use cadmpeg_ir::scalar::{Angle, FiniteReal, PositiveLength, PositiveReal};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FiniteVector, NonzeroVector};

use super::{ViewListKind, ViewRecord, ViewTables, Viewport};
use crate::history::v11::options::Options;
use crate::objects::AttributeState;
use crate::settings::{MillimeterScale, Plane};
use crate::wire::Uuid;

/// `ON::page_view_type`.
const PAGE_VIEW: i32 = 1;
const PARALLEL: i32 = 1;
const PERSPECTIVE: i32 = 2;
/// The largest deviation of a unit axis from the axis it is taken for.
const ALIGNED: f64 = 1.0e-9;
/// The largest relative difference of the two ratios of a detail's border and
/// its frustum that one scale explains.
const SAME_ASPECT: f64 = 1.0e-6;

/// The space the coordinates of an object lie in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    Model,
    /// The page that the viewport names, where it names one.
    Page(Uuid),
    /// The object's attributes do not read.
    Unknown,
}

impl Space {
    pub(crate) fn of(attributes: &AttributeState) -> Self {
        match attributes {
            AttributeState::Missing => Self::Model,
            AttributeState::Degraded => Self::Unknown,
            AttributeState::Parsed(attributes) if attributes.model_space => Self::Model,
            AttributeState::Parsed(attributes) => Self::Page(attributes.viewport_id),
        }
    }
}

struct Page {
    id: DrawingId,
    viewport: String,
    name: String,
    size: Option<SheetSize>,
    number: Option<i32>,
    native_ref: String,
    items: Vec<Placed>,
}

/// A detail view that the document holds.
#[derive(Debug, Clone)]
pub(crate) struct DetailView {
    pub(crate) id: DrawingId,
    /// The model directions of the view's x and y axes.
    axes: Option<[[f64; 3]; 2]>,
}

/// The pages and the detail views of a file.
pub(crate) struct Layouts {
    page_scale: Option<MillimeterScale>,
    pages: Vec<Page>,
    /// The page of each viewport. More than one page with it are none.
    viewports: BTreeMap<String, Option<usize>>,
    details: BTreeMap<usize, DetailView>,
    stated: bool,
}

impl Layouts {
    pub(crate) fn read(
        views: &ViewTables,
        page_scale: Option<MillimeterScale>,
    ) -> Result<Self, CodecError> {
        let mut layouts = Self {
            page_scale,
            pages: Vec::new(),
            viewports: BTreeMap::new(),
            details: BTreeMap::new(),
            stated: false,
        };
        for view in &views.views {
            layouts.pages.extend(page(view)?);
        }
        layouts.index_pages();
        Ok(layouts)
    }

    fn index_pages(&mut self) {
        self.viewports.clear();
        for (index, page) in self.pages.iter().enumerate() {
            self.viewports
                .entry(page.viewport.clone())
                .and_modify(|page| *page = None)
                .or_insert(Some(index));
        }
    }

    /// The layouts of a file in millimetres that has model space only.
    pub(crate) fn without_pages() -> Self {
        Self {
            page_scale: Some(MillimeterScale::IDENTITY),
            pages: Vec::new(),
            viewports: BTreeMap::new(),
            details: BTreeMap::new(),
            stated: false,
        }
    }

    /// The scale to millimetres of the coordinates that lie in `space`.
    pub(crate) fn scale(
        &self,
        space: Space,
        model: Option<MillimeterScale>,
    ) -> Option<MillimeterScale> {
        match space {
            Space::Model => model,
            Space::Page(_) => self.page_scale,
            // A length whose unit is not known has no millimetre value.
            Space::Unknown => model.filter(|_| self.one_unit(model)),
        }
    }

    /// Whether page lengths and model lengths have one unit.
    pub(crate) fn one_unit(&self, model: Option<MillimeterScale>) -> bool {
        self.page_scale == model
    }

    /// The one page whose viewport is `viewport`.
    fn page(&self, viewport: Uuid) -> Option<usize> {
        if viewport.is_nil() {
            return None;
        }
        *self.viewports.get(&format!("{viewport}"))?
    }

    /// The detail view that object `source_order` states.
    pub(crate) fn detail(&self, source_order: usize) -> Option<&DetailView> {
        self.details.get(&source_order)
    }

    pub(crate) fn add_detail(&mut self, source_order: usize, space: Space, stated: &StatedDetail) {
        self.details.insert(
            source_order,
            DetailView {
                id: stated.drawing.id.clone(),
                axes: stated.axes,
            },
        );
        let Space::Page(viewport) = space else {
            return;
        };
        if let Some(index) = self.page(viewport) {
            self.pages[index].items.push(Placed {
                drawing: stated.drawing.id.clone(),
                position: stated.position,
                rotation: None,
            });
        }
    }

    /// The point `at` on the page whose viewport is `viewport`.
    pub(crate) fn on_page(&self, viewport: Uuid, at: [f64; 2]) -> Option<Placement> {
        Some(Placement::Drawing {
            on: self.pages[self.page(viewport)?].id.clone(),
            at: FiniteVector::new(at),
            rotation: None,
        })
    }

    /// Forgets a page whose sheet the document does not hold.
    pub(crate) fn remove_page(&mut self, sheet: &DrawingId) {
        self.pages.retain(|page| page.id != *sheet);
        self.index_pages();
    }

    /// Starts to state the sheets and the views. `false` where they are
    /// stated.
    pub(crate) fn begin_stating(&mut self) -> bool {
        !std::mem::replace(&mut self.stated, true)
    }

    /// The sheets, each with the views it lists.
    pub(crate) fn sheets(&self, ctx: &DecodeContext<'_>) -> Result<Vec<Drawing>, CodecError> {
        let mut sheets = Vec::new();
        for page in &self.pages {
            let mut options = Options::new(ctx);
            if let Some(number) = page.number {
                options.integer("page_number", number)?;
            }
            let mut sheet = Drawing::new(
                page.id.clone(),
                DrawingDefinition::Sheet(Sheet {
                    size: page.size,
                    items: page.items.clone(),
                    ..Sheet::default()
                }),
            );
            sheet.name = named(&page.name);
            sheet.native_ref = Some(native_ref(&page.native_ref)?);
            sheet.native_options = options.into_map();
            sheets.push(sheet);
        }
        Ok(sheets)
    }

    /// The frame that the points of `plane` lie in, where it is stated.
    pub(crate) fn frame(&self, space: Space, plane: &Plane) -> Option<Frame> {
        let origin = plane.origin.get();
        let [x, y, z] = [plane.xaxis.get(), plane.yaxis.get(), plane.zaxis.get()];
        match space {
            Space::Model => Transform::affine(std::array::from_fn(|row| {
                [x[row], y[row], z[row], origin[row]]
            }))
            .filter(Transform::is_proper_rigid)
            .map(Frame::Plane),
            Space::Page(viewport) => {
                let on = self.pages[self.page(viewport)?].id.clone();
                (z[0].abs() <= ALIGNED
                    && z[1].abs() <= ALIGNED
                    && (z[2].abs() - 1.0).abs() <= ALIGNED)
                    .then(|| Frame::Sheet {
                        on,
                        rows: std::array::from_fn(|row| [x[row], y[row], origin[row]]),
                        mirrored: z[2] < 0.0,
                    })
            }
            Space::Unknown => None,
        }
    }
}

/// Where the points of an annotation's plane lie.
#[derive(Debug, Clone)]
pub(crate) enum Frame {
    /// In a plane of model space.
    Plane(Transform),
    /// On a page: `rows` takes a point of the plane to the sheet.
    Sheet {
        on: DrawingId,
        rows: [[f64; 3]; 2],
        mirrored: bool,
    },
}

impl Frame {
    /// The point that has the coordinates `point` in the annotation's plane.
    pub(crate) fn point(&self, point: [f64; 2]) -> Option<FiniteVector<2>> {
        match self {
            Self::Plane(_) => FiniteVector::new(point),
            Self::Sheet { rows, .. } => FiniteVector::new(std::array::from_fn(|row| {
                rows[row][0] * point[0] + rows[row][1] * point[1] + rows[row][2]
            })),
        }
    }

    /// The annotation's placement, at `at` of its plane and turned by
    /// `rotation` in it.
    pub(crate) fn placement(
        &self,
        at: Option<[f64; 2]>,
        rotation: Option<FiniteReal>,
    ) -> Placement {
        let rotation = rotation.map(FiniteReal::get);
        let at = at.and_then(|at| self.point(at));
        match self {
            Self::Plane(plane) => Placement::Plane {
                plane: *plane,
                at,
                rotation: rotation.and_then(Angle::new),
            },
            Self::Sheet { on, rows, mirrored } => Placement::Drawing {
                on: on.clone(),
                at,
                rotation: (!mirrored)
                    .then(|| {
                        let axis = rows[1][0].portable_atan2(rows[0][0]);
                        Angle::new(axis + rotation.unwrap_or(0.0))
                    })
                    .flatten(),
            },
        }
    }

    /// The direction that a length along `axis` of the annotation's plane is
    /// measured along, in the view `detail` where the plane lies on a page.
    pub(crate) fn along(
        &self,
        axis: [f64; 2],
        detail: Option<&DetailView>,
    ) -> Option<MeasuredAlong> {
        match self {
            Self::Plane(plane) => {
                let rows = plane.affine_rows();
                NonzeroVector::new(std::array::from_fn(|row| {
                    rows[row][0] * axis[0] + rows[row][1] * axis[1]
                }))
                .map(MeasuredAlong::Direction)
            }
            Self::Sheet { rows, .. } => {
                let [x, y]: [f64; 2] =
                    std::array::from_fn(|row| rows[row][0] * axis[0] + rows[row][1] * axis[1]);
                if y.abs() <= ALIGNED {
                    Some(MeasuredAlong::SheetX)
                } else if x.abs() <= ALIGNED {
                    Some(MeasuredAlong::SheetY)
                } else {
                    let [right, up] = detail?.axes?;
                    NonzeroVector::new(std::array::from_fn(|index| {
                        right[index] * x + up[index] * y
                    }))
                    .map(MeasuredAlong::Direction)
                }
            }
        }
    }
}

fn named(name: &str) -> Option<String> {
    (!name.trim().is_empty()).then(|| name.to_owned())
}

fn native_ref(record: &str) -> Result<Identity, CodecError> {
    Identity::try_from(record).map_err(|error| CodecError::malformed(error.to_string()))
}

/// The sheet of a page view.
fn page(view: &ViewRecord) -> Result<Option<Page>, CodecError> {
    let Some(attributes) = view
        .attributes
        .as_ref()
        .filter(|attributes| attributes.view_type == PAGE_VIEW)
    else {
        return Ok(None);
    };
    if !matches!(view.list_kind, ViewListKind::Active) {
        return Ok(None);
    }
    let viewport = view
        .viewport
        .as_ref()
        .and_then(|viewport| viewport.source_uuid.clone());
    let key = format!("active-{:04}", view.list_index);
    let key =
        IdentityKey::try_new(key).map_err(|error| CodecError::malformed(error.to_string()))?;
    let settings = attributes.page_settings.as_ref();
    let size = |width: FiniteReal, height: FiniteReal| {
        Some(SheetSize {
            width: PositiveLength::new(width.get())?,
            height: PositiveLength::new(height.get())?,
        })
    };
    Ok(Some(Page {
        id: DrawingId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "layout", "drawing"),
            key,
        ),
        viewport: viewport.unwrap_or_default(),
        name: view.name.clone(),
        size: settings
            .and_then(|settings| size(settings.width_mm, settings.height_mm))
            .or_else(|| size(attributes.width, attributes.height)),
        number: settings.map(|settings| settings.page_number),
        native_ref: view.id.clone(),
        items: Vec::new(),
    }))
}

/// A detail object, as its record reads.
pub(crate) struct DetailObject<'a> {
    pub(crate) key: IdentityKey,
    pub(crate) name: &'a str,
    pub(crate) visible: Option<bool>,
    pub(crate) space: Space,
    /// The border on the page, in millimetres.
    pub(crate) boundary: &'a NurbsCurve,
    pub(crate) page_per_model_ratio: Option<PositiveReal>,
}

/// The view a detail object states.
pub(crate) struct StatedDetail {
    pub(crate) drawing: Drawing,
    position: Option<FiniteVector<2>>,
    axes: Option<[[f64; 3]; 2]>,
    /// The scale follows from the border and the frustum.
    pub(crate) derived_scale: bool,
    /// What the view does not state.
    pub(crate) unstated: Vec<&'static str>,
}

/// The camera of a viewport.
struct Camera {
    origin: Option<FinitePoint3>,
    direction: Option<NonzeroVector<3>>,
    x_direction: Option<NonzeroVector<3>>,
    perspective: Option<PositiveLength>,
    off_centre: bool,
    /// The width and the height of the frustum.
    window: [f64; 2],
    parallel: bool,
}

impl Camera {
    fn read(viewport: &Viewport) -> Option<Self> {
        if !viewport.validity.camera_valid || !viewport.validity.frustum_valid {
            return None;
        }
        let parallel = match viewport.projection {
            PARALLEL => true,
            PERSPECTIVE => false,
            _ => return None,
        };
        let [left, right, bottom, top, near, _] = viewport.frustum_mm.map(FiniteReal::get);
        let centre = [left + (right - left) / 2.0, bottom + (top - bottom) / 2.0];
        let location = viewport.camera_location_mm.map(FiniteReal::get);
        let [x, y, z] = [
            viewport.camera_x_axis,
            viewport.camera_y_axis,
            viewport.camera_z_axis,
        ]
        .map(|axis| axis.map(FiniteReal::get));
        // The view plane of a perspective camera is the near plane, on which
        // the frustum is given.
        let depth = if parallel { 0.0 } else { near };
        let origin: [f64; 3] = std::array::from_fn(|index| {
            location[index] + x[index] * centre[0] + y[index] * centre[1] - z[index] * depth
        });
        let off_centre = !parallel
            && centre
                .into_iter()
                .any(|offset| offset.abs() > ALIGNED * (right - left).abs());
        Some(Self {
            origin: FinitePoint3::new(Point3::from(origin)),
            direction: NonzeroVector::new(z),
            x_direction: NonzeroVector::new(x),
            perspective: (!parallel && !off_centre)
                .then(|| PositiveLength::new(near))
                .flatten(),
            off_centre,
            window: [right - left, top - bottom],
            parallel,
        })
    }

    /// The model directions of the sheet's axes.
    fn axes(&self) -> Option<[[f64; 3]; 2]> {
        let (z, x) = (self.direction?, self.x_direction?);
        let (z, x) = (Vector3::from(*z.as_raw()), Vector3::from(*x.as_raw()));
        Some([x.into(), z.cross(x).into()])
    }
}

/// The least and the greatest coordinates of the border's poles, which hold
/// the border.
fn border(boundary: &NurbsCurve) -> Option<[[f64; 2]; 2]> {
    let mut points = boundary
        .control_points()
        .into_iter()
        .map(|point| [point.x, point.y]);
    let first = points.next()?;
    Some(points.fold([first, first], |[low, high], point| {
        [
            std::array::from_fn(|axis| low[axis].min(point[axis])),
            std::array::from_fn(|axis| high[axis].max(point[axis])),
        ]
    }))
}

/// The view that a detail object and its view record state.
pub(crate) fn detail(
    ctx: &DecodeContext<'_>,
    object: &DetailObject<'_>,
    record: Option<&ViewRecord>,
    layouts: &Layouts,
) -> Result<StatedDetail, CodecError> {
    let mut unstated = Vec::new();
    let viewport = record.and_then(|record| record.viewport.as_ref());
    let camera = viewport.and_then(Camera::read);
    let border = border(object.boundary);
    let mut view = View::default();
    let mut derived_scale = false;
    if let Some(camera) = &camera {
        view.origin = camera.origin;
        view.direction = camera.direction;
        view.x_direction = camera.x_direction;
        if view.has_parallel_axes() {
            view.x_direction = None;
            unstated.push("the x axis of its camera");
        }
        view.perspective = camera.perspective;
        if camera.off_centre {
            unstated.push("the eye of its perspective");
        }
    } else {
        unstated.push("its camera");
    }
    let unscaled = viewport.is_some_and(|viewport| {
        viewport
            .view_scale
            .is_none_or(|scale| scale.iter().all(|factor| *factor == PositiveReal::ONE))
    });
    if let Some(camera) = camera.as_ref().filter(|_| unscaled) {
        view.scale = object.page_per_model_ratio.filter(|_| camera.parallel);
        if view.scale.is_none() {
            view.scale = border.and_then(|border| scale(border, camera.window));
            derived_scale = view.scale.is_some();
        }
    }
    if view.scale.is_none() {
        unstated.push("its scale");
    }
    let position = border.and_then(|[low, high]| {
        FiniteVector::new(std::array::from_fn(|axis| {
            low[axis] + (high[axis] - low[axis]) / 2.0
        }))
    });
    match object.space {
        Space::Page(viewport) if layouts.page(viewport).is_some() => {}
        _ => unstated.push("its page"),
    }
    let mut options = Options::new(ctx);
    let view_name = record.map_or("", |record| record.name.as_str());
    let name = named(object.name);
    if name.is_some() && !view_name.trim().is_empty() {
        options.text("view_name", view_name)?;
    }
    if let Some(ratio) = object
        .page_per_model_ratio
        .filter(|ratio| view.scale != Some(*ratio))
    {
        options.scalar("page_per_model_ratio", ratio.get())?;
    }
    let mut drawing = Drawing::new(
        DrawingId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "detail", "drawing"),
            object.key.clone(),
        ),
        DrawingDefinition::View(Box::new(view)),
    );
    drawing.name = name.or_else(|| named(view_name));
    drawing.visible = object.visible;
    drawing.native_ref = record.map(|record| native_ref(&record.id)).transpose()?;
    drawing.native_options = options.into_map();
    Ok(StatedDetail {
        axes: camera.as_ref().and_then(Camera::axes),
        drawing,
        position,
        derived_scale,
        unstated,
    })
}

/// The sheet length per view length that takes the frustum's window to the
/// border, where one does.
fn scale([low, high]: [[f64; 2]; 2], window: [f64; 2]) -> Option<PositiveReal> {
    let [x, y]: [f64; 2] = std::array::from_fn(|axis| (high[axis] - low[axis]) / window[axis]);
    ((x - y).abs() <= SAME_ASPECT * x.abs())
        .then(|| PositiveReal::new(x))
        .flatten()
}

#[cfg(test)]
mod tests;
