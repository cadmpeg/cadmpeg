// SPDX-License-Identifier: Apache-2.0
//! The walk over the motion records.

use crate::design::motion::{
    ConfigurationKey, ContactMembers, ContactSet, JointTrack, MotionKey, MotionStudy, MotionTrace,
    ParameterKey, TracedMotion,
};

walk_fields! {
    struct MotionStudy, scoped { id, scope: _, name: _, steps: _, step_duration: _, joints, configurations, parameters, native_options, native_ref: _ }
    struct JointTrack { joint, axis: _, keys, segments: _ }
    struct MotionKey { step: _, value: _, expression }
    struct ConfigurationKey { step: _, configuration }
    struct ParameterKey { step: _, parameter, value }
    struct MotionTrace, scoped { id: _, scope: _, sketch, curve: _, path: _, point, motion, samples: _, positions: _, native_options, native_ref: _ }
    enum TracedMotion { Joint { joint, axis: _, from: _, to: _ }, Study { study } }
    struct ContactSet, scoped { id: _, scope: _, name: _, purpose: _, members, active: _, reason: _, native_options, native_ref: _ }
    enum ContactMembers { All, Selected(f0) }
}
