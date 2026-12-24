// SPDX-License-Identifier: Apache-2.0
//! Direct identity walks for native record fields.

use super::{
    DesignDraftFlags, DesignDraftOperation, DesignDraftParting, DesignDraftTwoSided,
    DesignModifyOperation, DesignMoveForm, DesignMoveLeading, DesignMoveOperation,
    DesignMovePrefix, DesignMoveReference, DesignOffsetFacesOperation, DesignShellOperation,
    DesignShellOutsideWall, DesignShellPrefixFlag, DesignShellWallSlots, DesignThickenBoolean,
    DesignThickenBooleanOperation, DesignThickenOperation,
};

rewrite_native_record!(DesignDraftOperation, []; {angle, angle_record_index, angle_offset, opposite_angle_record_index, opposite_angle_offset, opposite_angle, flags});
rewrite_native_record!(DesignDraftFlags, []; {flipped, tangent_chain, two_sided, parting});
rewrite_native_record!(DesignDraftParting, []; {form, mode, prefix_scalars, boundary_flag, fixed_edges, pull, tool, faces});
rewrite_native_scalar!(DesignDraftTwoSided);
rewrite_native_scalar!(DesignMoveForm);
rewrite_native_record!(DesignMoveOperation, []; {transform, transform_offset, transform_record_index, form, form_offset, transform_reference_offset, prefix, face_group});
rewrite_native_record!(DesignMovePrefix, []; {references, codes, matrix_omitted, leading});
rewrite_native_record!(DesignMoveLeading, []; {scalar, references});
rewrite_native_enum!(DesignMoveReference, []; {Null, Local {record_index}, Typed {record_index, type_guid}});
rewrite_native_record!(DesignModifyOperation, []; {motion, body_group_record_indices, body_count_offset});
rewrite_native_record!(DesignOffsetFacesOperation, []; {distance, distance_record_index, distance_offset});
rewrite_native_record!(DesignShellOperation, []; {thickness, thickness_record_index, thickness_offset, outward, outward_offset, wall_slots, prefix_flag, group_record_index, auxiliary_references});
rewrite_native_record!(DesignShellPrefixFlag, []; {value, offset});
rewrite_native_record!(DesignShellOutsideWall, []; {thickness, thickness_record_index, thickness_offset});
rewrite_native_record!(DesignShellWallSlots, []; {tangent_chain, rounded_corners, outside});
rewrite_native_record!(DesignThickenOperation, []; {signed_thickness, symmetric, tangent_chain, rounded_corners, thickness_record_index, thickness_offset, group_record_indices, identity_record_indices, boolean});
rewrite_native_record!(DesignThickenBoolean, []; {operation, operation_offset, target_group_record_index});
rewrite_native_scalar!(DesignThickenBooleanOperation);
