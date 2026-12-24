// SPDX-License-Identifier: Apache-2.0
//! Direct identity walks for native record fields.

use super::{
    DesignChamferCornerType, DesignChamferScope, DesignChamferSet, DesignChamferSetList,
    DesignChamferSetListForm, DesignChamferSetSpec, DesignChamferSpecification,
};

rewrite_native_record!(DesignChamferScope, []; {fixed, sets, specification});
rewrite_native_record!(DesignChamferSpecification, []; {spec, group_record_indices});
rewrite_native_record!(DesignChamferSetList, []; {form, corner_type, entry_keys, sets});
rewrite_native_scalar!(DesignChamferSetListForm);
rewrite_native_scalar!(DesignChamferCornerType);
rewrite_native_record!(DesignChamferSet, []; {record_index, byte_offset, frame_length, group_record_index, face_group_record_index, spec, auxiliary_record_index, entry_count, tangent_chain, distance_reversed});
rewrite_native_enum!(DesignChamferSetSpec, []; {
    EqualDistance {distance_owner_record_index},
    TwoDistances {first_owner_record_index, second_owner_record_index},
    DistanceAngle {distance_owner_record_index, angle_owner_record_index},
});
