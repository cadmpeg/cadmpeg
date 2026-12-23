// SPDX-License-Identifier: Apache-2.0
//! Direct identity walks for native record fields.

use super::{
    DesignThreadConstruction, DesignThreadDiameters, DesignThreadNominalSize, DesignThreadOwners,
};

rewrite_native_record!(DesignThreadConstruction, []; {designation_offset, designation, nominal_size, profile, diameters, pitch, hole, owners, face_group_record_indices});
rewrite_native_scalar!(DesignThreadDiameters);
rewrite_native_scalar!(DesignThreadOwners);
rewrite_native_record!(DesignThreadNominalSize, []; (field0));
