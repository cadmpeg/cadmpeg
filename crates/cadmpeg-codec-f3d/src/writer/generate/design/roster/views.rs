// SPDX-License-Identifier: Apache-2.0
//! The view records of a Base Feature design: `AssetSettings` (record 0),
//! the named-view list and its four views (records 163 to 171), and the
//! lighting environment (record 172) (f3d.md §3.1, "Named views",
//! "`AssetSettings`", "Lighting environment").

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_ir::up_axis::UpAxis;

use super::super::frames::{Bind, DesignRecords};
use super::values::BodyBox;
use super::{Context, ASSET_SETTINGS, LIGHTING, NAMED_VIEWS, ZERO_RECORD};
use crate::design::decode::up_axis::{stored_pair, SCENE_SCALE_VALUE, Z_UP_PAIR};
use crate::layout;

const FIXED_EXTENT: f64 = 0.4;
const HEIGHT_MARGIN: f64 = 1.095;
const WIDTH_MARGIN: f64 = 1.08;
const EYE_DISTANCE: f64 = 2.5;
const RADIUS_MARGIN: f64 = 1.0023;
const FRONT: [f64; 3] = Z_UP_PAIR.0;
const UP: [f64; 3] = Z_UP_PAIR.1;

/// `v`, a Z-up direction or offset, as the document of `axis` stores it: the
/// Y-up form is the Z-up form turned by -90 degrees about X,
/// `(x, y, z) -> (x, z, -y)`.
fn oriented(axis: Option<UpAxis>, v: [f64; 3]) -> [f64; 3] {
    match axis {
        Some(UpAxis::Y) => [v[0], v[2], 0.0 - v[1]],
        Some(UpAxis::Z) | None => v,
    }
}
const UNIT_BOX: BodyBox = BodyBox {
    min: [0.0; 3],
    max: [1.0; 3],
};

pub(super) struct View {
    pub(super) extents: [f64; 2],
    pub(super) eye: [f64; 3],
    pub(super) target: [f64; 3],
    pub(super) up: [f64; 3],
}

impl View {
    pub(super) fn home(fitted: &BodyBox, axis: Option<UpAxis>) -> Self {
        const CORNER_BITS: [u8; 3] = [1, 2, 4];
        let sqrt3 = 3f64.sqrt();
        let normal = oriented(axis, [1.0 / sqrt3, -1.0 / sqrt3, 1.0 / sqrt3]);
        let sqrt6 = 6f64.sqrt();
        let up = oriented(axis, [-1.0 / sqrt6, 1.0 / sqrt6, 2.0 / sqrt6]);
        let right = oriented(axis, [1.0 / 2f64.sqrt(), 1.0 / 2f64.sqrt(), 0.0]);
        let corners = (0..8).map(|corner: u8| {
            [0, 1, 2].map(|axis| {
                if corner & CORNER_BITS[axis] == 0 {
                    fitted.min[axis]
                } else {
                    fitted.max[axis]
                }
            })
        });
        let span = |direction: [f64; 3]| {
            let (low, high) = corners
                .clone()
                .map(|corner| dot(corner, direction))
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
                    (low.min(value), high.max(value))
                });
            high - low
        };
        let extents = [HEIGHT_MARGIN * span(up), WIDTH_MARGIN * span(right)];
        let distance = EYE_DISTANCE * extents[0].max(extents[1]);
        let target = fitted.centre();
        Self {
            extents,
            eye: [0, 1, 2].map(|axis| target[axis] + distance * normal[axis]),
            target,
            up: oriented(axis, UP),
        }
    }
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub(super) fn fitted_box(ctx: &Context<'_>) -> Option<BodyBox> {
    ctx.values
        .boxes
        .iter()
        .flatten()
        .copied()
        .reduce(|union, next| union.union(&next))
}

pub(super) fn write(ctx: &Context<'_>, out: &mut DesignRecords) -> Result<(), CodecError> {
    const VIEW_PAIRS: [(u32, u32); 4] = [(164, 165), (166, 167), (168, 169), (170, 171)];
    let fitted = fitted_box(ctx).unwrap_or(UNIT_BOX);
    let axis = ctx.values.up_axis;
    let home = View::home(&fitted, axis);
    let fixed = |target: [f64; 3], up: [f64; 3]| View {
        extents: [FIXED_EXTENT; 2],
        eye: [0.0; 3],
        target: oriented(axis, target),
        up: oriented(axis, up),
    };
    let views = [
        ("TOP", fixed([-0.0, -0.0, -1.0], FRONT)),
        ("FRONT", fixed(FRONT, UP)),
        ("RIGHT", fixed([-1.0, 0.0, 0.0], UP)),
        ("HOME", home),
    ];
    let names = VIEW_PAIRS.map(|(_, view_name)| view_name);
    ctx.templated(
        out,
        NAMED_VIEWS,
        &layout::base_feature_named_view_list::TEMPLATE,
        &layout::base_feature_named_view_list::UNSTATED,
        &[
            (
                layout::base_feature_named_view_list::TOP,
                Bind::Ref(names[0]),
            ),
            (
                layout::base_feature_named_view_list::FRONT,
                Bind::Ref(names[1]),
            ),
            (
                layout::base_feature_named_view_list::RIGHT,
                Bind::Ref(names[2]),
            ),
            (
                layout::base_feature_named_view_list::HOME,
                Bind::Ref(names[3]),
            ),
        ],
    )?;
    for ((name, view), (camera, view_name)) in views.iter().zip(VIEW_PAIRS) {
        ctx.templated(
            out,
            camera,
            &layout::base_feature_camera::TEMPLATE,
            &layout::base_feature_camera::UNSTATED,
            &[
                (
                    layout::base_feature_camera::EXTENT_0,
                    Bind::F64(view.extents[0]),
                ),
                (
                    layout::base_feature_camera::EXTENT_1,
                    Bind::F64(view.extents[1]),
                ),
                (layout::base_feature_camera::EYE, Bind::F64s(&view.eye)),
                (
                    layout::base_feature_camera::TARGET,
                    Bind::F64s(&view.target),
                ),
                (layout::base_feature_camera::UP, Bind::F64s(&view.up)),
            ],
        )?;
        ctx.templated(
            out,
            view_name,
            &layout::base_feature_view_name_prefix::TEMPLATE,
            &layout::base_feature_view_name_prefix::UNSTATED,
            &[],
        )?;
        out.lp_utf16(name)?.reference(camera).reference(NAMED_VIEWS);
    }
    let [_, _, _, (_, home)] = &views;
    let diagonal = (0..3)
        .map(|axis| (fitted.max[axis] - fitted.min[axis]).powi(2))
        .sum::<f64>()
        .sqrt();
    let radius = RADIUS_MARGIN * diagonal / 2.0;
    let settings = |block: usize| -> Result<[(usize, Bind<'_>); 5], CodecError> {
        let offset = |delta: usize| {
            block
                .checked_add(delta)
                .ok_or_else(|| CodecError::NotImplemented("AssetSettings offset overflow".into()))
        };
        Ok([
            (block, Bind::F64(home.extents[0])),
            (offset(8)?, Bind::F64(home.extents[1])),
            (offset(16)?, Bind::F64s(&home.eye)),
            (offset(44)?, Bind::F64s(&home.target)),
            (offset(68)?, Bind::F64s(&home.up)),
        ])
    };
    let pair = stored_pair(ctx.values.up_axis);
    let mut binds = vec![(
        layout::base_feature_asset_settings::UNIT_SYSTEM,
        Bind::Ref(ctx.values.unit_system),
    )];
    binds.extend(settings(
        layout::base_feature_asset_settings::VIEW_A_EXTENT_0,
    )?);
    binds.extend(settings(
        layout::base_feature_asset_settings::VIEW_B_EXTENT_0,
    )?);
    binds.extend([
        (
            layout::base_feature_asset_settings::FRONT_A,
            Bind::F64s(&pair.0),
        ),
        (
            layout::base_feature_asset_settings::UP_A,
            Bind::F64s(&pair.1),
        ),
        (
            layout::base_feature_asset_settings::NAMED_VIEWS,
            Bind::Ref(NAMED_VIEWS),
        ),
        (
            layout::base_feature_asset_settings::LIGHTING,
            Bind::Ref(LIGHTING),
        ),
        (
            layout::base_feature_asset_settings::SCENE_CENTRE,
            Bind::F64s(&home.target),
        ),
        (
            layout::base_feature_asset_settings::SCENE_SCALE,
            Bind::F64s(&SCENE_SCALE_VALUE),
        ),
        (
            layout::base_feature_asset_settings::SCENE_RADIUS,
            Bind::F64(radius),
        ),
        (
            layout::base_feature_asset_settings::FRONT_B,
            Bind::F64s(&pair.0),
        ),
        (
            layout::base_feature_asset_settings::UP_B,
            Bind::F64s(&pair.1),
        ),
        (
            layout::base_feature_asset_settings::RECORD_2,
            Bind::Ref(ZERO_RECORD),
        ),
    ]);
    ctx.templated(
        out,
        ASSET_SETTINGS,
        &layout::base_feature_asset_settings::TEMPLATE,
        &layout::base_feature_asset_settings::UNSTATED,
        &binds,
    )?;
    let grey = [178.0f32 / 255.0; 3];
    ctx.templated(
        out,
        LIGHTING,
        &layout::base_feature_lighting_environment::TEMPLATE,
        &layout::base_feature_lighting_environment::UNSTATED,
        &[
            (
                layout::base_feature_lighting_environment::NAME,
                Bind::Utf16("Sharp Highlights"),
            ),
            (
                layout::base_feature_lighting_environment::COLOUR,
                Bind::F32s(&grey),
            ),
            (
                layout::base_feature_lighting_environment::RECORD_0,
                Bind::Ref(ASSET_SETTINGS),
            ),
            (
                layout::base_feature_lighting_environment::ENVIRONMENT,
                Bind::Utf16("Studio1"),
            ),
            (
                layout::base_feature_lighting_environment::ENTRY_175,
                Bind::Ref(175),
            ),
            (
                layout::base_feature_lighting_environment::ENTRY_176,
                Bind::Ref(176),
            ),
            (
                layout::base_feature_lighting_environment::ENTRY_173,
                Bind::Ref(173),
            ),
            (
                layout::base_feature_lighting_environment::ENTRY_174,
                Bind::Ref(174),
            ),
        ],
    )?;
    Ok(())
}
