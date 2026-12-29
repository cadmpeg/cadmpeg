// SPDX-License-Identifier: Apache-2.0
//! The walk over the route records.

use crate::design::route::{CableRoute, RouteAnchor};

walk_fields! {
    struct CableRoute, scoped { id: _, scope: _, name: _, section: _, anchors, span_lengths: _, installed: _, native_options, source_settings, native_ref: _ }
    struct RouteAnchor { path: _, point: _, bend_radius: _, rounded: _, sliding: _, direction: _, face_normal: _, native_options }
}
