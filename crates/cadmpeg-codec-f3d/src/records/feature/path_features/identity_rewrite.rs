// SPDX-License-Identifier: Apache-2.0
//! Direct identity walks for native record fields.

use super::{
    DesignLoftConstruction, DesignLoftEndCondition, DesignPipeConstruction,
    DesignPipePointSelection, DesignPipeSection, DesignRevolveConstruction, DesignStoredFlag,
    DesignSweepConstruction, DesignSweepOrientation, DesignSweepProfileScaling,
};

rewrite_native_record!(DesignLoftConstruction, []; {operation, operation_offset, reference_target, section_records, rail_groups, closed_flag, solid_flag, merge_flag, first_condition, last_condition});
rewrite_native_record!(DesignPipeConstruction, []; {operation, operation_offset, is_hollow, is_hollow_offset, opaque_post_operation, opaque_post_operation_offset, record_indexes, point_selection, section});
rewrite_native_scalar!(DesignPipeSection);
rewrite_native_record!(DesignPipePointSelection, []; {prefix_reference_offset, point_data});
rewrite_native_scalar!(DesignRevolveConstruction);
rewrite_native_record!(DesignSweepConstruction, []; {operation, operation_offset, values, record_indexes, value_offsets, orientation, profile_scaling, solid_flag});
rewrite_native_scalar!(DesignSweepOrientation);
rewrite_native_scalar!(DesignSweepProfileScaling);
rewrite_native_scalar!(DesignLoftEndCondition);
rewrite_native_scalar!(DesignStoredFlag);
