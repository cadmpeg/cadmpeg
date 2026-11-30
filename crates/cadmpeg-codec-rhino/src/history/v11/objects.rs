// SPDX-License-Identifier: Apache-2.0
//! The native features of objects whose construction has no neutral form
//! (`docs/formats/rhino_3dm.md`, Native feature options).

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;

use super::options::{
    codec_name, index, length, real, transform_option, value_count, weighted, Options, Space,
};
use crate::cage::Cage;
use crate::hatch::{Hatch, LoopKind};
use crate::morph::{Control, Morph};
use crate::polyedge::PersistentPolyEdge;
use crate::settings::{MillimeterScale, Plane, Xform};
use crate::wire::Uuid;

/// The native feature of one object of the object table, or of one insert of
/// it. The design states it at commit, where the producers of the objects it
/// picks are known.
pub(crate) struct PendingNative {
    pub(crate) id: FeatureId,
    pub(super) name: Option<String>,
    pub(super) kind: CodecName,
    pub(super) native_options: NativeOptions,
    /// The objects each option of this feature picks.
    pub(super) picks: BTreeMap<CodecName, Vec<Uuid>>,
    pub(super) unstated: Option<Unstated>,
    pub(super) native_ref: String,
}

impl PendingNative {
    /// The stored values the feature copies.
    pub(crate) fn value_count(&self) -> usize {
        let options = self.native_options.values().map(value_count);
        options.chain(self.picks.values().map(Vec::len)).sum()
    }
}

/// The object a native feature states.
pub(crate) struct NativeObject<'c, 'd> {
    pub(crate) ctx: &'c DecodeContext<'d>,
    pub(crate) key: IdentityKey,
    pub(crate) name: Option<String>,
    pub(crate) native_ref: String,
    /// The placement of the insert that states the object, in millimetres.
    pub(crate) placement: Option<Transform>,
}

impl<'c, 'd> NativeObject<'c, 'd> {
    fn options(&self) -> Options<'c, 'd> {
        Options::new(self.ctx)
    }

    fn placed(&self, point: FinitePoint3) -> Result<FinitePoint3, CodecError> {
        match self.placement {
            Some(placement) => placement.apply_point(point.get()).ok_or_else(|| {
                CodecError::NotImplemented(
                    "a placed Rhino native position exceeds the representable range".to_owned(),
                )
            }),
            None => Ok(point),
        }
    }

    fn state(
        self,
        id: FeatureId,
        kind: &str,
        options: Options<'_, '_>,
        picks: BTreeMap<CodecName, Vec<Uuid>>,
        unstated: Option<Unstated>,
    ) -> Result<PendingNative, CodecError> {
        Ok(PendingNative {
            id,
            name: self.name,
            kind: codec_name(kind)?,
            native_options: options.into_map(),
            picks,
            unstated,
            native_ref: self.native_ref,
        })
    }

    /// A trivariate NURBS cage. The positions of a cage of another dimension
    /// than three have no placed form.
    pub(crate) fn cage(self, cage: &Cage) -> Result<PendingNative, CodecError> {
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "cage", "feature"),
            self.key.clone(),
        );
        let mut options = self.options();
        let stated = cage_options(&mut options, "", cage, |point| match point {
            [x, y, z] => self
                .placed(FinitePoint3::from_coordinates(*x, *y, *z))
                .map(|point| Some(NativeOption::Point(point))),
            _ if self.placement.is_some() => Ok(None),
            coordinates => Ok(Some(coordinate_list(coordinates))),
        })?;
        self.state(
            id,
            "nurbs_cage",
            options,
            BTreeMap::new(),
            (!stated).then_some(Unstated::Members),
        )
    }

    /// A morph control. An insert of a morph control states no position: the
    /// deformation of a placed control has no stated form.
    pub(crate) fn morph(self, morph: &Morph) -> Result<PendingNative, CodecError> {
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "morph", "feature"),
            self.key.clone(),
        );
        let mut options = self.options();
        options.text(
            "variant",
            match &morph.control {
                Control::Curve { .. } => "curve",
                Control::Surface { .. } => "surface",
                Control::Cage { .. } => "cage",
            },
        )?;
        if let Some(settings) = &morph.settings {
            options.bool("quick_preview", settings.quick_preview)?;
            options.bool("preserve_structure", settings.preserve_structure)?;
        }
        if self.placement.is_none() {
            morph_positions(&mut options, morph)?;
        }
        let mut picks = BTreeMap::new();
        let captives = morph
            .captive_ids
            .iter()
            .copied()
            .filter(|captive| !captive.is_nil())
            .collect::<Vec<_>>();
        if !captives.is_empty() {
            picks.insert(codec_name("captives")?, captives);
        }
        let unstated = self.placement.map(|_| Unstated::Members);
        self.state(id, "morph_control", options, picks, unstated)
    }

    /// A hatch of a document whose unit is `scale`.
    pub(crate) fn hatch(
        self,
        hatch: &Hatch,
        scale: MillimeterScale,
        loops: &[(LoopKind, String)],
    ) -> Result<PendingNative, CodecError> {
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "hatch", "feature"),
            self.key.clone(),
        );
        let mut options = self.options();
        options.integer("pattern_index", hatch.pattern_index)?;
        options.scalar("pattern_scale", hatch.pattern_scale.get())?;
        options.angle("pattern_rotation", hatch.pattern_rotation)?;
        options.set("plane", self.plane(&hatch.plane, scale)?)?;
        if let Some([x, y]) = hatch.basepoint {
            options.length("basepoint.x", x)?;
            options.length("basepoint.y", y)?;
        }
        if let Some(gradient) = &hatch.gradient {
            options.integer("gradient.type", gradient.kind.value())?;
            for (key, point) in [
                ("gradient.start", gradient.start),
                ("gradient.end", gradient.end),
            ] {
                if let Some([x, y, z]) = point {
                    let point = self.placed(FinitePoint3::from_coordinates(x, y, z))?;
                    options.set(key, NativeOption::Point(point))?;
                }
            }
            options.scalar("gradient.repeat", gradient.repeat.get())?;
            options.count("gradient.stop.count", gradient.colors.len())?;
            for (index, stop) in gradient.colors.iter().enumerate() {
                options.set(
                    &format!("gradient.stop.{index}.color"),
                    super::color(stop.color),
                )?;
                options.scalar(
                    &format!("gradient.stop.{index}.position"),
                    stop.position.get(),
                )?;
            }
        }
        options.count("loop.count", loops.len())?;
        for (index, (kind, curve)) in loops.iter().enumerate() {
            options.text(
                &format!("loop.{index}.role"),
                match kind {
                    LoopKind::Outer => "outer",
                    LoopKind::Inner => "inner",
                },
            )?;
            options.carrier(&format!("loop.{index}.curve"), curve)?;
        }
        self.state(id, "hatch", options, BTreeMap::new(), None)
    }

    /// The transform from the coordinates of a stored plane to the model, in
    /// millimetres on both sides.
    fn plane(&self, plane: &Plane, scale: MillimeterScale) -> Result<NativeOption, CodecError> {
        let out_of_range = || {
            CodecError::NotImplemented(
                "a Rhino hatch plane exceeds the representable range".to_owned(),
            )
        };
        let ([ox, oy, oz], [xx, xy, xz], [yx, yy, yz], [zx, zy, zz]) = (
            plane.origin.get(),
            plane.xaxis.get(),
            plane.yaxis.get(),
            plane.zaxis.get(),
        );
        let mut stated = FiniteVector::new([
            xx, yx, zx, ox, xy, yy, zy, oy, xz, yz, zz, oz, 0.0, 0.0, 0.0, 1.0,
        ])
        .and_then(|stored| Xform(stored).to_millimetres(scale))
        .ok_or_else(out_of_range)?;
        if let Some(placement) = self.placement {
            let m = stated.0.get();
            let rows = [
                [m[0], m[1], m[2], m[3]],
                [m[4], m[5], m[6], m[7]],
                [m[8], m[9], m[10], m[11]],
            ];
            stated = Transform::affine(rows)
                .and_then(|plane| placement.compose(plane).ok())
                .and_then(|placed| <[f64; 16]>::try_from(placed.rows().concat()).ok())
                .and_then(FiniteVector::new)
                .map(Xform)
                .ok_or_else(out_of_range)?;
        }
        Ok(transform_option(&stated))
    }

    /// A polyedge of persistent references to curves and edges.
    pub(crate) fn polyedge(self, value: &PersistentPolyEdge) -> Result<PendingNative, CodecError> {
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "polyedge", "feature"),
            self.key.clone(),
        );
        let mut options = self.options();
        let mut picks = BTreeMap::new();
        options.set(
            "parameters",
            NativeOption::List(value.parameters.iter().copied().map(real).collect()),
        )?;
        options.count("segment.count", value.segments.len())?;
        for (index, segment) in value.segments.iter().enumerate() {
            let prefix = format!("segment.{index}");
            let reference = &segment.reference;
            if !reference.object_id.is_nil() {
                picks.insert(
                    codec_name(&format!("{prefix}.object"))?,
                    vec![reference.object_id],
                );
            }
            options.component(&prefix, reference.component)?;
            options.bool(&format!("{prefix}.reversed"), segment.reversed)?;
            for (key, domain) in [
                ("domain", segment.domain),
                ("proxy_domain", segment.proxy_domain),
                ("edge_domain", reference.domains.edge),
                ("trim_domain", reference.domains.trim),
            ] {
                options.interval(&format!("{prefix}.{key}"), domain.get())?;
            }
        }
        self.state(id, "polyedge_reference", options, picks, None)
    }

    /// A detail view. `boundary` names the boundary curve.
    pub(crate) fn detail(
        self,
        page_per_model_ratio: Option<f64>,
        boundary: &str,
    ) -> Result<PendingNative, CodecError> {
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "detail", "feature"),
            self.key.clone(),
        );
        let mut options = self.options();
        options.carrier("boundary", boundary)?;
        if let Some(ratio) = page_per_model_ratio {
            options.scalar("page_per_model_ratio", ratio)?;
        }
        self.state(id, "detail_view", options, BTreeMap::new(), None)
    }

    /// A curve on a surface: each of its carriers under its role.
    pub(crate) fn curve_on_surface(
        self,
        carriers: &[(&str, String)],
    ) -> Result<PendingNative, CodecError> {
        let id = FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("rhino", "curve-on-surface", "feature"),
            self.key.clone(),
        );
        let mut options = self.options();
        for (role, carrier) in carriers {
            options.carrier(role, carrier)?;
        }
        self.state(id, "curve_on_surface", options, BTreeMap::new(), None)
    }
}

fn coordinate_list(coordinates: &[FiniteReal]) -> NativeOption {
    NativeOption::List(coordinates.iter().copied().map(length).collect())
}

/// The fields of a cage under `prefix`. `false` where `position` states no
/// position of a control point, and the control points have no key.
fn cage_options(
    options: &mut Options<'_, '_>,
    prefix: &str,
    cage: &Cage,
    position: impl Fn(&[FiniteReal]) -> Result<Option<NativeOption>, CodecError>,
) -> Result<bool, CodecError> {
    let key = |name: &str| {
        if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}.{name}")
        }
    };
    options.count(&key("dimension"), cage.dimension)?;
    for (name, values) in [("orders", &cage.orders), ("counts", &cage.counts)] {
        let values = values
            .iter()
            .map(|value| index(*value))
            .collect::<Result<Vec<_>, _>>()?;
        options.set(&key(name), NativeOption::List(values))?;
    }
    for (axis, knots) in ["u_knots", "v_knots", "w_knots"].iter().zip(&cage.knots) {
        options.set(
            &key(axis),
            NativeOption::List(knots.iter().copied().map(real).collect()),
        )?;
    }
    let points = cage
        .control_points
        .iter()
        .map(|point| position(point))
        .collect::<Result<Option<Vec<_>>, _>>()?;
    let Some(points) = points else {
        return Ok(false);
    };
    match &cage.weights {
        Some(weights) => options.set(
            &key("weighted_control_points"),
            NativeOption::List(
                points
                    .into_iter()
                    .zip(weights)
                    .map(|(point, weight)| weighted(point, FiniteReal::from(*weight)))
                    .collect(),
            ),
        )?,
        None => options.set(&key("control_points"), NativeOption::List(points))?,
    }
    Ok(true)
}

fn morph_positions(options: &mut Options<'_, '_>, morph: &Morph) -> Result<(), CodecError> {
    match &morph.control {
        Control::Curve { start, end } => {
            options.nurbs_curve("start", start, Space::Model)?;
            options.nurbs_curve("end", end, Space::Model)?;
        }
        Control::Surface { start, end } => {
            options.nurbs_surface("start", start)?;
            options.nurbs_surface("end", end)?;
        }
        Control::Cage {
            start_transform,
            end,
        } => {
            options.set("start_transform", transform_option(start_transform))?;
            cage_options(options, "end", end, |point| {
                Ok(Some(match point {
                    [x, y, z] => NativeOption::Point(FinitePoint3::from_coordinates(*x, *y, *z)),
                    coordinates => coordinate_list(coordinates),
                }))
            })?;
        }
    }
    if let Some(settings) = &morph.settings {
        options.length("tolerance", settings.tolerance.into())?;
    }
    options.count("localizer.count", morph.localizers.len())?;
    for (index, localizer) in morph.localizers.iter().enumerate() {
        let prefix = format!("localizer.{index}");
        options.integer(&format!("{prefix}.type"), localizer.kind.0)?;
        options.set(
            &format!("{prefix}.point"),
            NativeOption::Point(FinitePoint3::from(localizer.point)),
        )?;
        options.set(&format!("{prefix}.vector"), super::vector(localizer.vector))?;
        options.extent(&format!("{prefix}.interval"), localizer.interval.get())?;
        if let Some(curve) = &localizer.curve {
            options.nurbs_curve(&format!("{prefix}.curve"), curve, Space::Model)?;
        }
        if let Some(surface) = &localizer.surface {
            options.nurbs_surface(&format!("{prefix}.surface"), surface)?;
        }
    }
    Ok(())
}
