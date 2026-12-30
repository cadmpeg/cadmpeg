// SPDX-License-Identifier: Apache-2.0
//! Type-table registrations shared between Design readers and the writer.

use cadmpeg_f3d_native::records::entity_header::SegmentTypeData;

/// The base type of every data model object, as the writer spells it. Readers
/// compare type GUIDs without regard to case.
pub(crate) const DATA_MODEL_BASE_TYPE: &str = "CB844AB6-240D-4fc9-9C9F-3679DC896D6F";
/// The type of a record that owns a result.
pub(crate) const RESULT_OWNER_TYPE: &str = "493A89BA-E146-498D-9033-2783FE727AF4";
/// The type of a record that a tracking reference names.
pub(crate) const TRACKED_RECORD_TYPE: &str = "C46D3EEB-40E1-43FA-83DC-9CB204335417";

#[derive(Clone, Copy)]
pub(crate) struct Registration {
    pub(crate) guid: &'static str,
    pub(crate) base: &'static str,
    pub(crate) version: u32,
    pub(crate) module: &'static str,
}

impl Registration {
    pub(crate) fn matches(&self, row: &SegmentTypeData) -> bool {
        row.is_registered_as((self.guid, self.version, self.module)) && row.has_base(self.base)
    }
}

pub(crate) const TRACKED_RESULTS_TABLE: Registration = Registration {
    guid: "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA",
    base: DATA_MODEL_BASE_TYPE,
    version: 2,
    module: "Fusion",
};

pub(crate) const TRACKING_WRAPPER: Registration = Registration {
    guid: "335CC7BD-BBE5-40AA-9E8C-5EC99D427A3A",
    base: "5C069ACB-169F-4555-9792-815B4671DDA0",
    version: 0,
    module: "EntityTracking",
};

pub(crate) const TRACKING_CARRIER: Registration = Registration {
    guid: "2DEE34BE-FA70-4D54-979C-164D86FDA786",
    base: "70F5E801-1E8E-436E-8A09-36487F8A2859",
    version: 2,
    module: "EntityTracking",
};

pub(crate) const PLACEMENT_TRACKING_FLAG: Registration = Registration {
    guid: "2DF7DA30-A4E4-4260-AFD1-D9C7154CB44B",
    base: "872045B4-F653-4691-9752-ABC7684834BF",
    version: 0,
    module: "EntityTracking",
};
