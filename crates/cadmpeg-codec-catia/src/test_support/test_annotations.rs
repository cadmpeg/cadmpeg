// SPDX-License-Identifier: Apache-2.0
//! Provenance checks shared by decode and integration suites.

use cadmpeg_ir::{Annotations, Exactness};

pub(crate) fn assert_source_annotations(annotations: &Annotations) {
    for (key, provenance) in &annotations.provenance {
        assert!(matches!(
            provenance.stream(),
            "catia:MainDataStream" | "catia:SurfacicReps"
        ));
        assert!(provenance.offset.is_some());
        assert!(!annotations
            .exactness()
            .get(key)
            .is_some_and(|note| note.entity() == Exactness::Derived));
    }
}
