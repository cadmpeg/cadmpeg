// SPDX-License-Identifier: Apache-2.0
//! A drawing is a structure: a set of sheets, a sheet, a template, a view,
//! a projection group, a clip, or a record whose meaning has no arm.
//!
//! Positions live on the record that lists an item. A view states what it
//! shows and how it was derived. Lengths are millimetres. Angles are
//! radians. A direction is not a unit vector.

use crate::math::portable::Portable;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_derive::DeserializeName;
#[cfg(feature = "schema")]
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::assets::AssetId;
use crate::design::options::NativeOptions;
use crate::geometry::pcurve::PcurveNurbs;
use crate::ids::Identity;
use crate::math::Vector3;
use crate::pmi::PmiTarget;
use crate::references::InstanceTarget;
use crate::scalar::{Angle, PositiveLength, PositiveReal};
use crate::units::FinitePoint3;
use crate::units::{FiniteVector, NonzeroVector, UnitVector2, UnitVector3};

crate::ids::id_type!(
    /// Stable identity of one neutral drawing record.
    DrawingId, compose
);

/// What one drawing record is.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum DrawingDefinition {
    /// One revision of a drawing and the sheets issued with it.
    Set(DrawingSet),
    /// One sheet. Its frame has its origin at the lower-left corner, x to
    /// the right, y up, in millimetres.
    Sheet(Sheet),
    /// A border and title block a sheet names.
    Template(Template),
    /// One view. Its view frame has its origin at the view's origin, x to
    /// the right and y up, in millimetres before `scale` and before the
    /// rotation of the listing that places it.
    View(Box<View>),
    /// Views issued together, each placed from the group's origin. Its
    /// sheet frame has its origin there, in sheet millimetres. The listing
    /// that places the group turns it, with its views.
    ProjectionGroup(ProjectionGroup),
    /// A window on a sheet. Its sheet frame has its origin at the clip's
    /// origin, in sheet millimetres. The listing that places the clip turns
    /// it, with what it holds.
    Clip(Clip),
    /// A drawing record whose meaning has no arm, or the stand-in of a
    /// record the reader gave up.
    Native {
        /// The source's name of the record's type. Absent on a stand-in and
        /// when the source names no type.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_native_type"
        )]
        native_type: Option<NonBlankString>,
    },
}

/// One revision of a drawing: the sheets issued together.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct DrawingSet {
    /// The drawing number, as the source spells it. Absent when the source
    /// states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_number"
    )]
    pub number: Option<NonBlankString>,
    /// The drawing type, as the source spells it. Absent when the source
    /// states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_drawing_type"
    )]
    pub drawing_type: Option<NonBlankString>,
    /// This revision's identifier, as the source spells it. Absent when the
    /// source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_revision"
    )]
    pub revision: Option<NonBlankString>,
    /// The scale the drawing is meant for, as the source's text. It is not
    /// the scale of any view. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_intended_scale"
    )]
    pub intended_scale: Option<NonBlankString>,
    /// The sheets of this revision, in source order, or in identity order
    /// where the source's list is a set.
    pub sheets: Vec<SetSheet>,
}

/// One sheet of a drawing revision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SetSheet {
    /// The sheet record.
    pub sheet: DrawingId,
    /// The sheet's number in the set, as the source spells it. Absent when
    /// the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_number"
    )]
    pub number: Option<NonBlankString>,
}

/// One sheet.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Sheet {
    /// The identifier of this sheet's own revision, as the source spells it.
    /// Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_revision"
    )]
    pub revision: Option<NonBlankString>,
    /// Width and height in the sheet frame, millimetres. Absent when the
    /// source states no size. A sheet that names a template which states a
    /// size states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_sheet_size"
    )]
    pub size: Option<SheetSize>,
    /// The template this sheet uses. Absent when the source names none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_template"
    )]
    pub template: Option<DrawingId>,
    /// The views, groups, and clips the source places on the sheet itself,
    /// in source order, or in identity order where the source's list is a
    /// set. An item a group or a clip of the sheet lists is not listed here.
    pub items: Vec<Placed>,
    /// The scale a view of this sheet takes when its `scale_from` is
    /// `Sheet`: sheet length over view-frame length, with no unit. Absent
    /// when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale"
    )]
    pub scale: Option<PositiveReal>,
    /// The sheet's projection angle. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_projection"
    )]
    pub projection: Option<ProjectionAngle>,
}

/// Width and height on a sheet, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct SheetSize {
    /// Positive width in millimetres.
    pub width: PositiveLength,
    /// Positive height in millimetres.
    pub height: PositiveLength,
}

/// A view, group, or clip placed on the sheet, group, or clip that lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Placed {
    /// The listed view, group, or clip.
    pub drawing: DrawingId,
    /// The item's origin in the lister's sheet frame, millimetres. Absent
    /// when the source states no position.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub position: Option<FiniteVector<2>>,
    /// Counterclockwise rotation of the item about its origin, radians. A
    /// point of a listed group's or clip's sheet frame, or of a listed
    /// view's view frame after the view's scale, reaches the lister's sheet
    /// frame by this rotation, then `position`. Absent when the source
    /// states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_rotation"
    )]
    pub rotation: Option<Angle>,
}

/// A border and title block.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Template {
    /// The size of a sheet that names this template, millimetres. Absent
    /// when the source states no size.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_sheet_size"
    )]
    pub size: Option<SheetSize>,
    /// Title-block fields, in the order the source stores them. A name
    /// occurs once.
    pub fields: Vec<TitleBlockField>,
    /// Border curves and text in the frame of the sheet that names the
    /// template, millimetres. Absent when the reader reads none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_template_geometry"
    )]
    pub geometry: Option<TemplateGeometry>,
}

/// One view of a model.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct View {
    /// How the view is derived from another view. Absent when the source
    /// states no derivation.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_derivation"
    )]
    pub derivation: Option<ViewDerivation>,
    /// What the view shows, in source order, or in identity order where the
    /// source's list is a set. Its entries stand in place of its group's. A
    /// view with no entry shows what its group shows, and, where that has
    /// none, what the view it is derived from shows. A feature here is the
    /// shape that results from it. An entry is not a view element.
    pub shows: Vec<InstanceTarget<PmiTarget>>,
    /// The scale in force, whatever `scale_from` says: sheet length over
    /// view-frame length, with no unit. A point of the view frame reaches
    /// the lister's sheet frame by this scale, then the listing's rotation,
    /// then its position. Absent, the scale in force is that of the group
    /// that lists the view, and otherwise, where `scale_from` is `Sheet`, the
    /// sheet's.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale"
    )]
    pub scale: Option<PositiveReal>,
    /// Where the source takes `scale` from. Absent when the source does not
    /// state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale_from"
    )]
    pub scale_from: Option<ScaleFrom>,
    /// Direction from the model toward the viewer, in model space: the
    /// coordinates of the one definition in which the entries that the view
    /// shows are, and otherwise of the root definition. The components have
    /// no unit and need not be a unit vector. Absent when the source states
    /// no direction.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_direction"
    )]
    pub direction: Option<NonzeroVector<3>>,
    /// A vector in model space. Its part across `direction` is the view
    /// frame's x axis, and y is `direction` cross x. It is not parallel to
    /// `direction`. The components have no unit and need not be a unit
    /// vector. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_x_direction"
    )]
    pub x_direction: Option<NonzeroVector<3>>,
    /// The model point at the view frame's origin, in model space,
    /// millimetres. The view plane passes through it, across `direction`.
    /// Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_origin"
    )]
    pub origin: Option<FinitePoint3>,
    /// The distance of a perspective view's eye from the view plane, in
    /// view-frame millimetres: before `scale`. The eye lies over the view
    /// frame's origin, along `direction`. Absent for a parallel view and
    /// when the source states no such eye.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_perspective"
    )]
    pub perspective: Option<PositiveLength>,
    /// How the source computes the view's curves. Absent when the source
    /// states no method.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_hidden_line"
    )]
    pub hidden_line: Option<HiddenLineMethod>,
    /// For each class the source states, whether the view draws its edges.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub edge_classes: BTreeMap<EdgeClass, bool>,
    /// How many iso-parameter curves the view draws of each face in each
    /// parameter direction. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_iso_count"
    )]
    pub iso_count: Option<u32>,
    /// The text the source shows under the view. Absent when the source
    /// states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_caption"
    )]
    pub caption: Option<NonBlankString>,
    /// The view's curves, in source order, or in identity order where the
    /// source's list is a set. An annotation names one by its index here.
    pub curves: Vec<DrawingCurve>,
}

impl View {
    /// The unit x, y, and z axes of the view frame in model space, z toward
    /// the viewer. `None` where `direction` or `x_direction` is absent, and
    /// where the two are parallel.
    #[must_use]
    pub fn axes(&self) -> Option<[Vector3; 3]> {
        let z = Vector3::from(*self.direction?.as_raw()).unit()?;
        let x = Vector3::from(*self.x_direction?.as_raw()).unit()?;
        let across = x - z.scale(z.dot(x));
        if across.norm() <= EPS_PARALLEL_VIEW_AXES {
            return None;
        }
        let x = *UnitVector3::normalized(z)?
            .perpendicular_direction(x)?
            .as_raw();
        Some([x, z.cross(x), z])
    }

    /// Whether `direction` and `x_direction` are parallel.
    #[must_use]
    pub fn has_parallel_axes(&self) -> bool {
        self.direction.is_some() && self.x_direction.is_some() && self.axes().is_none()
    }
}

const EPS_PARALLEL_VIEW_AXES: f64 = 1.0e-9;

/// How a view is derived from another. An arm with no `of` is a view whose
/// parent the source does not name or the document does not hold.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ViewDerivation {
    /// Projected from another view.
    Projected {
        /// The view this one is projected from.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_of"
        )]
        of: Option<DrawingId>,
    },
    /// A section.
    Section {
        /// The view this section is cut from.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_of"
        )]
        of: Option<DrawingId>,
        /// The section mark the source stores. Absent when it stores none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_mark"
        )]
        mark: Option<NonBlankString>,
        /// A point on the section plane, model space, millimetres. Absent
        /// when the source states no plane.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_origin"
        )]
        origin: Option<FinitePoint3>,
        /// The normal of the section plane, in model space. It points to
        /// the side whose material the section removes. The components have
        /// no unit and need not be a unit vector. Absent when the source
        /// states no plane.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_normal"
        )]
        normal: Option<NonzeroVector<3>>,
    },
    /// An enlarged detail of a circle in the parent view.
    Detail {
        /// The view this detail enlarges.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_of"
        )]
        of: Option<DrawingId>,
        /// The detail mark the source stores. Absent when it stores none.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_mark"
        )]
        mark: Option<NonBlankString>,
        /// Centre of the detail circle in the parent's view frame,
        /// millimetres before the parent's scale and rotation. Absent when
        /// the source states no centre.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_center"
        )]
        center: Option<FiniteVector<2>>,
        /// Radius of the detail circle in the parent's view frame,
        /// millimetres before the parent's scale. Absent when the source
        /// states no radius.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_radius"
        )]
        radius: Option<PositiveLength>,
    },
}

impl View {
    /// The scale in force where `group` lists the view, or no group does, on a
    /// sheet of scale `sheet`.
    #[must_use]
    pub fn scale_in_force(
        &self,
        group: Option<&ProjectionGroup>,
        sheet: Option<PositiveReal>,
    ) -> Option<PositiveReal> {
        let of_group = group.and_then(|group| group.scale);
        let of_sheet = || {
            [self.scale_from, group.and_then(|group| group.scale_from)]
                .contains(&Some(ScaleFrom::Sheet))
                .then_some(sheet)?
        };
        self.scale.or(of_group).or_else(of_sheet)
    }
}

/// Views projected together.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct ProjectionGroup {
    /// The views of the group, placed from its origin, in source order.
    pub items: Vec<Placed>,
    /// The view the other items are projected from, one of `items`. Absent
    /// when the source names none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_anchor"
    )]
    pub anchor: Option<DrawingId>,
    /// What every view of the group shows, where the source states it for
    /// the group. Empty when the source names nothing here.
    pub shows: Vec<InstanceTarget<PmiTarget>>,
    /// The scale in force for each view of the group that states none:
    /// sheet length over view-frame length, with no unit. Absent, the scale
    /// in force is the sheet's where `scale_from` is `Sheet`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale"
    )]
    pub scale: Option<PositiveReal>,
    /// Where the source takes `scale` from. Absent when the source does not
    /// state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_scale_from"
    )]
    pub scale_from: Option<ScaleFrom>,
    /// The group's projection angle. Absent when the source states none, or
    /// states that the group takes its sheet's.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_projection"
    )]
    pub projection: Option<ProjectionAngle>,
}

/// A clip window.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Clip {
    /// The views, groups, and clips inside the clip, placed from its origin,
    /// in source order.
    pub items: Vec<Placed>,
    /// Width and height of the window, millimetres. The window is centred
    /// on the clip's origin. Absent when the source states no size.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_sheet_size"
    )]
    pub size: Option<SheetSize>,
}

/// A class of model edge that a view draws or omits. Visible hard edges are
/// always drawn and have no class.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum EdgeClass {
    /// A visible edge at which the surfaces meet with tangent planes.
    VisibleSmooth,
    /// A visible seam of one surface.
    VisibleSeam,
    /// A visible iso-parameter curve.
    VisibleIso,
    /// A hidden edge at which the tangent plane breaks.
    HiddenHard,
    /// A hidden smooth edge.
    HiddenSmooth,
    /// A hidden seam.
    HiddenSeam,
    /// A hidden iso-parameter curve.
    HiddenIso,
}

impl std::fmt::Display for EdgeClass {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::VisibleSmooth => "visible_smooth",
            Self::VisibleSeam => "visible_seam",
            Self::VisibleIso => "visible_iso",
            Self::HiddenHard => "hidden_hard",
            Self::HiddenSmooth => "hidden_smooth",
            Self::HiddenSeam => "hidden_seam",
            Self::HiddenIso => "hidden_iso",
        })
    }
}

/// Where the source takes a scale from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ScaleFrom {
    /// The sheet's scale.
    Sheet,
    /// A scale computed so that the view fits the sheet.
    Fit,
    /// A scale of the view's or the group's own.
    Own,
}

/// A projection angle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum ProjectionAngle {
    /// First-angle projection.
    First,
    /// Third-angle projection.
    Third,
}

/// How a hidden-line projection computes its curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum HiddenLineMethod {
    /// From the exact geometry.
    Exact,
    /// From the shape's triangulation: every curve is a chain of line
    /// segments.
    Polygonal,
}

/// One drawing record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct Drawing {
    /// Stable drawing identity.
    pub id: DrawingId,
    /// The source's display name. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name"
    )]
    pub name: Option<String>,
    /// Whether the source shows this record. Absent when the source does
    /// not state it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visible"
    )]
    pub visible: Option<bool>,
    /// What this record is.
    pub definition: DrawingDefinition,
    /// The files the source record names, in source order: a template's
    /// file, a section's hatch patterns.
    pub assets: Vec<AssetId>,
    /// The native record this drawing was read from. Absent when the
    /// document holds none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_native_ref"
    )]
    pub native_ref: Option<Identity>,
    /// The source lists or links more than this record states. Absent when
    /// the record states every such member.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_unstated"
    )]
    pub unstated: Option<crate::topology::Unstated>,
    /// Source facts whose meaning is not established, keyed `codec:name`.
    /// Each value states its own unit.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub native_options: NativeOptions,
    /// Source facts with no design meaning, keyed `codec:name`. Each value
    /// states its own unit.
    #[serde(deserialize_with = "cadmpeg_core::distinct_keys::btree_map")]
    pub source_settings: NativeOptions,
}

entity_schema!(Drawing, Drawing);

impl Drawing {
    /// A record that states its definition and nothing else.
    #[must_use]
    pub fn new(id: DrawingId, definition: DrawingDefinition) -> Self {
        Self {
            id,
            name: None,
            visible: None,
            definition,
            assets: Vec::new(),
            native_ref: None,
            unstated: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        }
    }

    /// Whether the record is a sheet, or a record of unread kind.
    #[must_use]
    pub fn accepts_sheet(&self) -> bool {
        matches!(
            self.definition,
            DrawingDefinition::Sheet(_) | DrawingDefinition::Native { .. }
        )
    }

    /// Whether the record is a template, or a record of unread kind.
    #[must_use]
    pub fn accepts_template(&self) -> bool {
        matches!(
            self.definition,
            DrawingDefinition::Template(_) | DrawingDefinition::Native { .. }
        )
    }

    /// Whether the record is a view, or a record of unread kind.
    #[must_use]
    pub fn accepts_view(&self) -> bool {
        matches!(
            self.definition,
            DrawingDefinition::View(_) | DrawingDefinition::Native { .. }
        )
    }

    /// Whether a sheet or a clip can list the record: a view, a projection
    /// group, a clip, or a record of unread kind.
    #[must_use]
    pub fn accepts_listing(&self) -> bool {
        matches!(
            self.definition,
            DrawingDefinition::View(_)
                | DrawingDefinition::ProjectionGroup(_)
                | DrawingDefinition::Clip(_)
                | DrawingDefinition::Native { .. }
        )
    }

    /// Whether the record has a frame to place in: a sheet or a record a
    /// sheet can list.
    #[must_use]
    pub fn accepts_placement(&self) -> bool {
        self.accepts_sheet() || self.accepts_listing()
    }

    /// Whether the record has a curve at `index`. A record of unread kind
    /// may have any.
    #[must_use]
    pub fn accepts_curve(&self, index: u32) -> bool {
        match &self.definition {
            DrawingDefinition::View(view) => {
                usize::try_from(index).is_ok_and(|index| index < view.curves.len())
            }
            DrawingDefinition::Native { .. } => true,
            _ => false,
        }
    }

    /// Curves of a view. Another record has none.
    #[must_use]
    pub fn curves(&self) -> &[DrawingCurve] {
        match &self.definition {
            DrawingDefinition::View(view) => view.curves.as_slice(),
            _ => &[],
        }
    }

    /// What a view or a group shows. Another record shows nothing here.
    #[must_use]
    pub fn shows(&self) -> &[InstanceTarget<PmiTarget>] {
        match &self.definition {
            DrawingDefinition::View(view) => view.shows.as_slice(),
            DrawingDefinition::ProjectionGroup(group) => group.shows.as_slice(),
            _ => &[],
        }
    }

    /// The `shows` list of a view or a group.
    pub fn shows_mut(&mut self) -> Option<&mut Vec<InstanceTarget<PmiTarget>>> {
        match &mut self.definition {
            DrawingDefinition::View(view) => Some(&mut view.shows),
            DrawingDefinition::ProjectionGroup(group) => Some(&mut group.shows),
            _ => None,
        }
    }

    /// Drawing ids this record lists.
    #[must_use]
    pub fn listed(&self) -> Vec<&DrawingId> {
        match &self.definition {
            DrawingDefinition::Set(set) => set.sheets.iter().map(|sheet| &sheet.sheet).collect(),
            DrawingDefinition::Sheet(sheet) => {
                sheet.items.iter().map(|placed| &placed.drawing).collect()
            }
            DrawingDefinition::ProjectionGroup(group) => {
                group.items.iter().map(|placed| &placed.drawing).collect()
            }
            DrawingDefinition::Clip(clip) => {
                clip.items.iter().map(|placed| &placed.drawing).collect()
            }
            DrawingDefinition::Template(_)
            | DrawingDefinition::View(_)
            | DrawingDefinition::Native { .. } => Vec::new(),
        }
    }

    /// The view a derivation names, when it names one.
    #[must_use]
    pub fn derivation_of(&self) -> Option<&DrawingId> {
        let DrawingDefinition::View(view) = &self.definition else {
            return None;
        };
        match &view.derivation {
            Some(
                ViewDerivation::Projected { of }
                | ViewDerivation::Section { of, .. }
                | ViewDerivation::Detail { of, .. },
            ) => of.as_ref(),
            None => None,
        }
    }
}

/// One editable title-block field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TitleBlockField {
    /// Field name.
    pub name: NonBlankString,
    /// Field value, including an empty value.
    pub value: String,
}

/// Hidden-line classification, independent of presentation style.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum CurveVisibility {
    /// Visible geometry.
    Visible,
    /// Geometry behind a model face.
    Hidden,
}

/// Curve origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, DeserializeName)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum CurveSource {
    /// Added drawing geometry.
    Cosmetic,
    /// Center line.
    CenterLine,
}

/// One curve of a view, in the view frame.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct DrawingCurve {
    /// Geometry in the view frame, millimetres before scale and rotation.
    pub geometry: DrawingCurveGeometry,
    /// Hidden-line class. Absent when the source states none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_visibility"
    )]
    pub visibility: Option<CurveVisibility>,
    /// Whether the source draws the curve. Absent when the source does not
    /// state it. Separate from the hidden-line class.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_displayed"
    )]
    pub displayed: Option<bool>,
    /// Where the curve comes from. Absent when the source states no source.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_curve_source"
    )]
    pub source: Option<CurveSource>,
}

/// Analytic two-dimensional geometry in the frame specified by its owner.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub enum DrawingCurveGeometry {
    /// Finite line segment.
    Line {
        /// Start point.
        start: FiniteVector<2>,
        /// End point.
        end: FiniteVector<2>,
    },
    /// Complete circle.
    Circle {
        /// Center point.
        center: FiniteVector<2>,
        /// Positive radius in millimetres.
        radius: PositiveLength,
    },
    /// Circular arc from start through middle to end, with distinct points.
    Arc {
        /// Center point.
        center: FiniteVector<2>,
        /// Positive radius in millimetres.
        radius: PositiveLength,
        /// Start point.
        start: FiniteVector<2>,
        /// Interior point selecting the sweep.
        middle: FiniteVector<2>,
        /// End point.
        end: FiniteVector<2>,
    },
    /// Line segments that join three or more points in order. Two points
    /// are a `Line`.
    Polyline {
        /// The points, in order.
        points: Vec<FiniteVector<2>>,
    },
    /// An ellipse, or an arc of one. Its point at the parameter `t` is
    /// `center` plus `radii[0]` times `cos t` along `major`, plus `radii[1]`
    /// times `sin t` along `major` turned a quarter counterclockwise.
    Ellipse {
        /// Center point.
        center: FiniteVector<2>,
        /// Direction of the major axis.
        major: UnitVector2,
        /// Major and minor radius in millimetres. The major one is not the
        /// smaller.
        radii: [PositiveLength; 2],
        /// The parameters at which the arc starts and ends, radians, at most
        /// a turn apart. The arc runs through the parameters between them;
        /// from a greater to a smaller one it is clockwise. Absent for the
        /// complete ellipse.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_ellipse_range"
        )]
        range: Option<[Angle; 2]>,
    },
    /// A complete NURBS curve. Its poles are in millimetres.
    Nurbs {
        /// Checked plane NURBS payload.
        #[serde(flatten)]
        #[cfg_attr(feature = "schema", schemars(flatten))]
        nurbs: PcurveNurbs,
    },
}

const CURVE_RADIAL_RELATIVE_TOLERANCE: f64 = 1e-9;
const TURN_RELATIVE_TOLERANCE: f64 = 1e-12;

impl DrawingCurve {
    /// Check numeric and arc-form invariants.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.geometry.is_valid()
    }
}

impl DrawingCurveGeometry {
    /// The circle or the ellipse of `radii`, or the piece of it that `range`
    /// states. `major` and `range` are as in [`Self::Ellipse`]. Equal radii make
    /// a circle, and a range of a complete turn the complete curve. `None` where
    /// a coordinate is not finite.
    #[must_use]
    pub fn conic_piece(
        center: FiniteVector<2>,
        major: UnitVector2,
        radii: [PositiveLength; 2],
        range: Option<[f64; 2]>,
    ) -> Option<Self> {
        let complete = std::f64::consts::TAU * (1.0 - TURN_RELATIVE_TOLERANCE);
        let range = range.filter(|[start, end]| {
            let turned = (end - start).abs() >= complete;
            !turned
        });
        let [radius, minor] = radii;
        if radius != minor {
            let range = match range {
                Some([start, end]) => Some([Angle::new(start)?, Angle::new(end)?]),
                None => None,
            };
            return Some(Self::Ellipse {
                center,
                major,
                radii,
                range,
            });
        }
        let Some([start, end]) = range else {
            return Some(Self::Circle { center, radius });
        };
        let at = |parameter: f64| {
            let (sin, cos) = parameter.portable_sin_cos();
            let ([x, y], [cx, cy]) = (major.get(), center.get());
            let [along, across] = [radius.get() * cos, radius.get() * sin];
            FiniteVector::new([cx + along * x - across * y, cy + along * y + across * x])
        };
        Some(Self::Arc {
            center,
            radius,
            start: at(start)?,
            middle: at(f64::midpoint(start, end))?,
            end: at(end)?,
        })
    }

    /// Check finite geometry and circular arc form in the caller's frame.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let finite = |point: FiniteVector<2>| point.get().iter().all(|value| value.is_finite());
        let positive = |radius: PositiveLength| radius.get().is_finite() && radius.get() > 0.0;
        match *self {
            DrawingCurveGeometry::Polyline { ref points } => points.len() > 2,
            DrawingCurveGeometry::Ellipse { radii, range, .. } => {
                radii[0].get() >= radii[1].get()
                    && range.is_none_or(|[start, end]| {
                        let sweep = (end.get() - start.get()).abs();
                        sweep > 0.0
                            && sweep <= std::f64::consts::TAU * (1.0 + TURN_RELATIVE_TOLERANCE)
                    })
            }
            DrawingCurveGeometry::Nurbs { .. } => true,
            DrawingCurveGeometry::Line { start, end } => finite(start) && finite(end),
            DrawingCurveGeometry::Circle { center, radius } => finite(center) && positive(radius),
            DrawingCurveGeometry::Arc {
                center,
                radius,
                start,
                middle,
                end,
            } => {
                finite(center)
                    && positive(radius)
                    && finite(start)
                    && finite(middle)
                    && finite(end)
                    && start != middle
                    && middle != end
                    && start != end
                    && [start, middle, end].iter().all(|point| {
                        let [x, y] = point.get();
                        let [cx, cy] = center.get();
                        ((x - cx).portable_hypot(y - cy) - radius.get()).abs()
                            <= CURVE_RADIAL_RELATIVE_TOLERANCE * radius.get()
                    })
            }
        }
    }
}

/// Ordered template geometry and baseline-positioned text in sheet millimetres.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TemplateGeometry {
    /// Curves in source order, in the sheet frame.
    pub curves: Vec<DrawingCurveGeometry>,
    /// Text in source order.
    pub texts: Vec<TemplateText>,
}

impl TemplateGeometry {
    /// Shared admission gate for curve populations.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.curves.iter().all(DrawingCurveGeometry::is_valid)
    }
}

/// Plain template text with resolved editable content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, cadmpeg_derive::New)]
#[cfg_attr(feature = "schema", derive(JsonSchema))]
#[serde(deny_unknown_fields)]
#[derive(cadmpeg_derive::Identities)]
pub struct TemplateText {
    /// Resolved Unicode string.
    pub text: String,
    /// Left baseline position in the sheet frame, millimetres.
    pub position: FiniteVector<2>,
    /// Font em size in millimetres, when the source states one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_template_text_height"
    )]
    pub height: Option<PositiveLength>,
    /// The name of the title-block field of this template whose value the
    /// text shows. Absent for a text that shows no field.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_template_text_field"
    )]
    pub field: Option<NonBlankString>,
}

cadmpeg_core::named_optional_field!(deserialize_name, String, "name");
cadmpeg_core::named_optional_field!(deserialize_visible, bool, "visible");
cadmpeg_core::named_optional_field!(deserialize_native_ref, Identity, "native_ref");
cadmpeg_core::named_optional_field!(deserialize_unstated, crate::topology::Unstated, "unstated");
cadmpeg_core::named_optional_field!(deserialize_native_type, NonBlankString, "native_type");
cadmpeg_core::named_optional_field!(deserialize_number, NonBlankString, "number");
cadmpeg_core::named_optional_field!(deserialize_drawing_type, NonBlankString, "drawing_type");
cadmpeg_core::named_optional_field!(deserialize_revision, NonBlankString, "revision");
cadmpeg_core::named_optional_field!(deserialize_intended_scale, NonBlankString, "intended_scale");
cadmpeg_core::named_optional_field!(deserialize_sheet_size, SheetSize, "size");
cadmpeg_core::named_optional_field!(deserialize_template, DrawingId, "template");
cadmpeg_core::named_optional_field!(deserialize_scale, PositiveReal, "scale");
cadmpeg_core::named_optional_field!(deserialize_projection, ProjectionAngle, "projection");
cadmpeg_core::named_optional_field!(deserialize_position, FiniteVector<2>, "position");
cadmpeg_core::named_optional_field!(deserialize_rotation, Angle, "rotation");
cadmpeg_core::named_optional_field!(deserialize_template_geometry, TemplateGeometry, "geometry");
cadmpeg_core::named_optional_field!(deserialize_derivation, ViewDerivation, "derivation");
cadmpeg_core::named_optional_field!(deserialize_scale_from, ScaleFrom, "scale_from");
cadmpeg_core::named_optional_field!(deserialize_direction, NonzeroVector<3>, "direction");
cadmpeg_core::named_optional_field!(deserialize_x_direction, NonzeroVector<3>, "x_direction");
cadmpeg_core::named_optional_field!(deserialize_perspective, PositiveLength, "perspective");
cadmpeg_core::named_optional_field!(deserialize_hidden_line, HiddenLineMethod, "hidden_line");
cadmpeg_core::named_optional_field!(deserialize_iso_count, u32, "iso_count");
cadmpeg_core::named_optional_field!(deserialize_caption, NonBlankString, "caption");
cadmpeg_core::named_optional_field!(deserialize_of, DrawingId, "of");
cadmpeg_core::named_optional_field!(deserialize_mark, NonBlankString, "mark");
cadmpeg_core::named_optional_field!(deserialize_origin, FinitePoint3, "origin");
cadmpeg_core::named_optional_field!(deserialize_normal, NonzeroVector<3>, "normal");
cadmpeg_core::named_optional_field!(deserialize_center, FiniteVector<2>, "center");
cadmpeg_core::named_optional_field!(deserialize_radius, PositiveLength, "radius");
cadmpeg_core::named_optional_field!(deserialize_ellipse_range, [Angle; 2], "range");
cadmpeg_core::named_optional_field!(deserialize_anchor, DrawingId, "anchor");
cadmpeg_core::named_optional_field!(deserialize_visibility, CurveVisibility, "visibility");
cadmpeg_core::named_optional_field!(deserialize_displayed, bool, "displayed");
cadmpeg_core::named_optional_field!(deserialize_curve_source, CurveSource, "source");
cadmpeg_core::named_optional_field!(deserialize_template_text_height, PositiveLength, "height");
cadmpeg_core::named_optional_field!(deserialize_template_text_field, NonBlankString, "field");

#[cfg(test)]
mod tests {
    use super::{Drawing, DrawingDefinition, DrawingId};
    use cadmpeg_core::serde_erase::json;

    fn record(definition: &serde_json::Value) -> serde_json::Value {
        cadmpeg_core::json!({
            "id": "synthetic:test:drawing#record",
            "definition": definition,
            "assets": [],
            "native_options": {},
            "source_settings": {}
        })
    }

    #[test]
    fn each_curve_arm_reads_back_and_states_its_own_conditions() {
        let valid = |wire: &serde_json::Value| {
            let curve: super::DrawingCurveGeometry = json::from_value(wire.clone()).unwrap();
            assert_eq!(json::to_value(&curve).unwrap(), *wire);
            curve.is_valid()
        };
        let polyline =
            |points: &[[f64; 2]]| cadmpeg_core::json!({"kind": "polyline", "points": points});
        assert!(valid(&polyline(&[[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]])));
        assert!(!valid(&polyline(&[[0.0, 0.0], [1.0, 0.0]])));
        let ellipse = |radii: [f64; 2], range: Option<[f64; 2]>| {
            let mut wire = cadmpeg_core::json!({
                "kind": "ellipse", "center": [1.0, 2.0], "major": [0.0, 1.0], "radii": radii
            });
            if let Some(range) = range {
                wire["range"] = cadmpeg_core::json!(range);
            }
            wire
        };
        assert!(valid(&ellipse([4.0, 3.0], None)));
        assert!(valid(&ellipse([4.0, 3.0], Some([1.0, -1.0]))));
        assert!(!valid(&ellipse([3.0, 4.0], None)));
        assert!(!valid(&ellipse([4.0, 3.0], Some([1.0, 1.0]))));
        assert!(!valid(&ellipse([4.0, 3.0], Some([0.0, 7.0]))));
        assert!(valid(&cadmpeg_core::json!({
            "kind": "nurbs",
            "degree": 1,
            "knots": [0.0, 0.0, 1.0, 1.0],
            "poles": {"kind": "polynomial", "points": [
                {"u": 0.0, "v": 0.0}, {"u": 1.0, "v": 2.0}
            ]},
            "periodic": false
        })));
    }

    #[test]
    fn a_view_round_trips_and_a_curve_omits_what_the_source_does_not_state() {
        let wire = record(&cadmpeg_core::json!({
            "kind": "view",
            "shows": [],
            "edge_classes": {"hidden_hard": false},
            "curves": [{
                "geometry": {"kind": "line", "start": [0.0, 1.0], "end": [2.0, 3.0]}
            }]
        }));
        let drawing: Drawing = json::from_value(wire.clone()).unwrap();
        assert!(drawing.curves().iter().all(super::DrawingCurve::is_valid));
        assert_eq!(json::to_value(&drawing).unwrap(), wire);
        let mut stated_wire = wire.clone();
        stated_wire["definition"]["curves"][0]["visibility"] = cadmpeg_core::json!("hidden");
        stated_wire["definition"]["curves"][0]["source"] = cadmpeg_core::json!("cosmetic");
        let stated: Drawing = json::from_value(stated_wire.clone()).unwrap();
        assert_eq!(json::to_value(&stated).unwrap(), stated_wire);
        let mut rejected = wire;
        rejected["definition"]["curves"][0]["visibility"] = serde_json::Value::Null;
        let error = json::from_value::<Drawing>(rejected).unwrap_err();
        assert!(error.to_string().contains("visibility"), "{error}");
    }

    #[test]
    fn a_view_frame_is_perpendicular_for_the_near_parallel_pair() {
        use super::View;
        use crate::units::NonzeroVector;

        let s = 1.0 / 3.0_f64.sqrt();
        let axis = [s, s, s];
        let axes = |tilt: f64| {
            let view = View {
                direction: NonzeroVector::new(axis),
                x_direction: NonzeroVector::new([s + tilt, s, s]),
                ..View::default()
            };
            view.axes()
        };
        let mut failures = Vec::new();
        if axes(1.0e-12).is_some() {
            failures.push("the 1e-12 step was accepted".to_owned());
        }
        match axes(2.0e-9) {
            None => failures.push("the 2e-9 step was refused".to_owned()),
            Some([x, _, z]) => {
                let dot = z.dot(x).abs();
                if dot > 1.0e-15 {
                    failures.push(format!("2e-9 |dot| = {dot}"));
                }
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }

    #[test]
    fn a_stand_in_states_native_and_no_type() {
        let wire = record(&cadmpeg_core::json!({"kind": "native"}));
        let drawing: Drawing = json::from_value(wire.clone()).unwrap();
        assert!(matches!(
            drawing.definition,
            DrawingDefinition::Native { native_type: None }
        ));
        assert_eq!(json::to_value(drawing).unwrap(), wire);
        let typed =
            record(&cadmpeg_core::json!({"kind": "native", "native_type": "TechDraw::DrawHatch"}));
        let drawing: Drawing = json::from_value(typed.clone()).unwrap();
        assert_eq!(json::to_value(drawing).unwrap(), typed);
        let mut rejected = record(&cadmpeg_core::json!({"kind": "native"}));
        rejected["definition"]["native_type"] = serde_json::Value::Null;
        let error = json::from_value::<Drawing>(rejected).unwrap_err();
        assert!(error.to_string().contains("native_type"), "{error}");
    }

    #[test]
    fn a_parent_link_that_does_not_resolve_keeps_its_kind() {
        let wire = record(&cadmpeg_core::json!({
            "kind": "view",
            "derivation": {"kind": "detail", "center": [1.0, 2.0], "radius": 4.0},
            "shows": [],
            "edge_classes": {},
            "curves": []
        }));
        let drawing: Drawing = json::from_value(wire.clone()).unwrap();
        let DrawingDefinition::View(view) = &drawing.definition else {
            panic!("view");
        };
        let Some(super::ViewDerivation::Detail {
            of: None,
            center,
            radius,
            ..
        }) = view.derivation
        else {
            panic!("detail");
        };
        assert!(center.is_some() && radius.is_some());
        assert_eq!(json::to_value(drawing).unwrap(), wire);
    }

    #[test]
    fn optional_members_name_themselves_when_refused() {
        let wire = record(&cadmpeg_core::json!({
            "kind": "view",
            "shows": [],
            "scale": 0.5,
            "direction": [0.0, 0.0, 1.0],
            "edge_classes": {},
            "curves": []
        }));
        let mut with_ref = wire.clone();
        with_ref["native_ref"] = cadmpeg_core::json!("test:source:object#drawing");
        let drawing: Drawing = json::from_value(with_ref.clone()).unwrap();
        assert_eq!(
            drawing
                .native_ref
                .as_ref()
                .map(crate::ids::Identity::as_str),
            Some("test:source:object#drawing")
        );
        assert_eq!(json::to_value(drawing).unwrap(), with_ref);
        for (field, invalid) in [
            ("scale", cadmpeg_core::json!(0)),
            ("direction", cadmpeg_core::json!([0.0, 0.0, 0.0])),
            ("native_ref", cadmpeg_core::json!("not an identity")),
            ("native_ref", serde_json::Value::Null),
        ] {
            let mut rejected = wire.clone();
            if field == "native_ref" {
                rejected[field] = invalid;
            } else {
                rejected["definition"][field] = invalid;
            }
            let error = json::from_value::<Drawing>(rejected).unwrap_err();
            assert!(error.to_string().contains(field), "{field}: {error}");
        }
    }

    #[test]
    fn a_sheet_lists_an_item_at_its_position() {
        let wire = record(&cadmpeg_core::json!({
            "kind": "sheet",
            "template": "synthetic:test:drawing#border",
            "items": [{
                "drawing": "synthetic:test:drawing#front",
                "position": [20.0, 30.0],
                "rotation": 1.25
            }]
        }));
        let drawing: Drawing = json::from_value(wire.clone()).unwrap();
        assert_eq!(
            drawing.definition,
            json::from_value::<Drawing>(wire.clone())
                .unwrap()
                .definition
        );
        assert_eq!(json::to_value(drawing).unwrap(), wire);
        assert_eq!(
            DrawingId::mint("synthetic:test:drawing#front")
                .unwrap()
                .as_str(),
            "synthetic:test:drawing#front"
        );
    }

    #[test]
    fn template_text_round_trips_without_a_font_height() {
        let wire = cadmpeg_core::json!({"text": "label", "position": [10.0, 9.0]});
        let text: super::TemplateText = json::from_value(wire.clone()).unwrap();
        assert!(text.height.is_none());
        assert!(text.field.is_none());
        assert_eq!(json::to_value(text).unwrap(), wire);
        let mut of_field = wire.clone();
        of_field["field"] = cadmpeg_core::json!("Title");
        let text: super::TemplateText = json::from_value(of_field.clone()).unwrap();
        assert_eq!(json::to_value(text).unwrap(), of_field);
        of_field["field"] = cadmpeg_core::json!(" ");
        assert!(json::from_value::<super::TemplateText>(of_field).is_err());
        for invalid in [
            serde_json::Value::Null,
            cadmpeg_core::json!(0),
            cadmpeg_core::json!(-1),
        ] {
            let mut rejected = wire.clone();
            rejected["height"] = invalid;
            assert!(json::from_value::<super::TemplateText>(rejected).is_err());
        }
    }

    #[test]
    fn a_view_takes_its_own_scale_then_its_group_s_then_its_sheet_s() {
        use super::{ProjectionGroup, ScaleFrom, View};
        use crate::scalar::PositiveReal;

        let scale = |value: f64| PositiveReal::new(value);
        let view = |scale, scale_from| View {
            scale,
            scale_from,
            ..View::default()
        };
        let group = |scale, scale_from| ProjectionGroup {
            scale,
            scale_from,
            ..ProjectionGroup::default()
        };
        let [own, of_group, of_sheet] = [2.0, 3.0, 5.0].map(scale);
        let from_sheet = Some(ScaleFrom::Sheet);
        for (view, group, expected) in [
            (view(own, from_sheet), Some(group(of_group, None)), own),
            (
                view(None, from_sheet),
                Some(group(of_group, None)),
                of_group,
            ),
            (view(None, None), Some(group(None, from_sheet)), of_sheet),
            (view(None, from_sheet), Some(group(None, None)), of_sheet),
            (view(None, from_sheet), None, of_sheet),
            (
                view(None, Some(ScaleFrom::Own)),
                Some(group(None, None)),
                None,
            ),
            (view(None, None), None, None),
        ] {
            assert_eq!(view.scale_in_force(group.as_ref(), of_sheet), expected);
        }
    }

    #[test]
    fn a_piece_of_a_conic_is_complete_from_one_turn_on() {
        use super::DrawingCurveGeometry as Geometry;
        use crate::scalar::PositiveLength;
        use crate::units::{FiniteVector, UnitVector2};
        use std::f64::consts::{FRAC_PI_2, PI, TAU};

        let piece = |minor: f64, range| {
            let radii = [2.0, minor].map(|radius| PositiveLength::new(radius).unwrap());
            Geometry::conic_piece(
                FiniteVector::new([1.0, 1.0]).unwrap(),
                UnitVector2::new([0.0, 1.0]).unwrap(),
                radii,
                range,
            )
        };
        for range in [None, Some([0.0, TAU]), Some([0.7, 0.7 - TAU])] {
            assert!(matches!(piece(2.0, range), Some(Geometry::Circle { .. })));
            assert!(matches!(
                piece(1.0, range),
                Some(Geometry::Ellipse { range: None, .. })
            ));
        }
        let arc = piece(2.0, Some([0.0, -PI])).unwrap();
        assert!(arc.is_valid());
        let Geometry::Arc {
            start, middle, end, ..
        } = arc
        else {
            panic!("an arc: {arc:?}")
        };
        for (point, expected) in [
            (start, [1.0, 3.0]),
            (middle, [3.0, 1.0]),
            (end, [1.0, -1.0]),
        ] {
            let [x, y] = point.get();
            assert!((x - expected[0]).abs() < 1e-12 && (y - expected[1]).abs() < 1e-12);
        }
        let Some(Geometry::Ellipse {
            range: Some(range), ..
        }) = piece(1.0, Some([FRAC_PI_2, PI]))
        else {
            panic!("a piece of an ellipse")
        };
        assert_eq!(range.map(crate::scalar::Angle::get), [FRAC_PI_2, PI]);
        assert_eq!(piece(2.0, Some([0.0, f64::NAN])), None);
    }
}
