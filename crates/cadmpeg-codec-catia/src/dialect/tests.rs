// SPDX-License-Identifier: Apache-2.0
//! The registry is the oracle for the pinned ids, so the test reads it rather
//! than a second copy of the list. The witnesses are the registry's own: each
//! row cites a golden fixture, and the matrix below scans those bytes.

use super::registry_ids::FORMAT;
use super::{
    classify, dialect_loss, matched, DECLARED_BUILD_DATE, DECLARED_HOT_FIX, DECLARED_RELEASE,
    DECLARED_SERVICE_PACK, DECLARED_VERSION,
};
use crate::test_support::test_container::{
    outer_body_catpart, outer_container_catpart, outer_package_catpart, summary_preview_segment,
    summary_property_sets,
};
use crate::variant::Variant;
use cadmpeg_core::dialect::Admission;
use std::collections::BTreeSet;
use std::path::PathBuf;

#[test]
fn enum_and_registry_rows_are_closed_bidirectionally() -> Result<(), Box<dyn std::error::Error>> {
    cadmpeg_test_support::assert_dialect_rows_closed(&Variant::ALL.map(Variant::id), FORMAT)?;
    Ok(())
}

/// One registry row: the fixture that has its form and the id it must classify
/// into.
struct Witness {
    /// Fixture basename under `tests/golden/fixtures`, or the name of the
    /// synthetic container of a row that cites the specification.
    fixture: &'static str,
    /// The `id` of the row this fixture witnesses.
    id: &'static str,
    /// Whether the row's declared strategy was the one applied.
    admitted: bool,
}

/// The witness of every `catia:` row, in registry order.
const WITNESSES: &[Witness] = &[
    Witness {
        fixture: "standard_part.catpart",
        id: "catia:standard-nested",
        admitted: true,
    },
    Witness {
        fixture: "fbb_only_fallthrough.catpart",
        id: "catia:fbb-only",
        admitted: true,
    },
    Witness {
        fixture: "e5_circle.catpart",
        id: "catia:e5-stream",
        admitted: true,
    },
    Witness {
        fixture: "zero_entity_cylinder.catpart",
        id: "catia:zero-entity",
        admitted: true,
    },
    Witness {
        fixture: "freeform_b5_topology.catpart",
        id: "catia:float-packed-inner-no-fbb",
        admitted: true,
    },
    Witness {
        fixture: "inner_no_directory_b2_cylinder.catpart",
        id: "catia:inner-no-directory",
        admitted: true,
    },
    Witness {
        fixture: DECLARED_CONTAINERS,
        id: "catia:no-geometry-store",
        admitted: true,
    },
    Witness {
        fixture: "outer_directory_only.catpart",
        id: "catia:unknown",
        admitted: false,
    },
];

/// The synthetic container that declares a part and stores no geometry.
const DECLARED_CONTAINERS: &str = "declared containers";

/// The bytes of one witness.
fn fixture_bytes(name: &str) -> Vec<u8> {
    if name == DECLARED_CONTAINERS {
        return outer_container_catpart(b"design records").0;
    }
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/fixtures")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn classify_service(
    scan: &crate::container::ContainerScan<'_>,
) -> cadmpeg_core::dialect::DialectMatch {
    classify(scan).expect("classify the dialect")
}

#[test]
fn every_registry_row_is_witnessed_by_the_fixture_it_cites() {
    let mut seen = BTreeSet::new();
    for witness in WITNESSES {
        let bytes = fixture_bytes(witness.fixture);
        let scan = crate::test_support::scan_service(bytes.as_slice());
        let matched = classify_service(&scan);

        assert_eq!(matched.format(), FORMAT, "{}", witness.fixture);
        assert_eq!(
            matched.dialect().as_str(),
            witness.id,
            "{} must witness its own row",
            witness.fixture
        );
        seen.insert(witness.id.to_owned());
    }
    assert_eq!(
        seen,
        cadmpeg_test_support::registry_ids("catia").expect("identity registry parses"),
        "every catia row needs a witness fixture in this matrix"
    );
}

#[test]
fn admission_is_admitted_exactly_when_no_dialect_unverified_loss_is_charged() {
    for witness in WITNESSES {
        let bytes = fixture_bytes(witness.fixture);
        let scan = crate::test_support::scan_service(bytes.as_slice());
        let matched = classify_service(&scan);
        let charged = dialect_loss(&matched).is_some();

        assert_eq!(
            witness.admitted, !charged,
            "{}: the witness table and the charged loss disagree",
            witness.fixture
        );
        assert_eq!(
            matched.admission() == &Admission::Admitted,
            !charged,
            "{}: admission and the dialect-unverified loss must agree",
            witness.fixture
        );
    }
}

#[test]
fn the_totality_row_is_residual_without_a_substituted_grammar() {
    assert_eq!(
        matched(Variant::Unknown).admission(),
        &Admission::Residual,
        "no CATIA family's grammar is substituted for an unrecognized layout"
    );
    for variant in [
        Variant::StandardNested,
        Variant::FbbOnly,
        Variant::ZeroEntity,
        Variant::FloatPackedInnerNoFbb,
        Variant::E5Stream,
        Variant::InnerNoDirectory,
        Variant::NoGeometryStore,
        Variant::Unknown,
    ] {
        if variant != Variant::Unknown {
            assert_eq!(
                matched(variant).admission(),
                &Admission::Admitted,
                "{variant:?}"
            );
        }
    }
}

/// No golden fixture carries a `LastSaveVersion` tuple, so the declaration is
/// exercised against an outer `CATPropertySets` stream whose
/// `CATSummaryInformation` tags are `<Version>5`, `<Release>27`,
/// `<ServicePack>2`, `<HotFix>0`, and `<BuildDate>03-10-2017.22.00`.
///
/// The same container also states the declaration is evidence and not identity:
/// it carries a complete CATIA V5R27 stamp and still classifies as
/// `catia:unknown`, because no storage family's structural invariants hold in
/// it. A declaration cannot promote a file into a family.
#[test]
fn the_last_save_declaration_is_recorded_as_the_source_wrote_it() {
    let props = summary_property_sets(true);
    let bytes = outer_package_catpart(&[("CATPropertySets", &props)]);
    let scan = crate::test_support::scan_service(bytes.as_slice());
    let matched = classify_service(&scan);

    assert_eq!(matched.declared()[DECLARED_VERSION], "5");
    assert_eq!(matched.declared()[DECLARED_RELEASE], "27");
    assert_eq!(matched.declared()[DECLARED_SERVICE_PACK], "2");
    assert_eq!(matched.declared()[DECLARED_HOT_FIX], "0");
    assert_eq!(matched.declared()[DECLARED_BUILD_DATE], "03-10-2017.22.00");

    assert_eq!(matched.dialect().as_str(), "catia:unknown");
    assert_eq!(matched.admission(), &Admission::Residual);

    // A release tuple without `<HotFix>` omits `last_save_hot_fix`.
    let no_hf_props = summary_property_sets(false);
    let no_hf = outer_package_catpart(&[("CATPropertySets", &no_hf_props)]);
    let no_hf_matched = classify_service(&crate::test_support::scan_service(no_hf.as_slice()));
    assert_eq!(no_hf_matched.declared()[DECLARED_RELEASE], "12");
    assert!(!no_hf_matched.declared().contains_key(DECLARED_HOT_FIX));

    // A `FINJPL 0x01010003` segment without an outer `CATPropertySets` stream declares nothing.
    let finjpl_only = outer_body_catpart(&summary_preview_segment());
    let finjpl_matched =
        classify_service(&crate::test_support::scan_service(finjpl_only.as_slice()));
    assert!(finjpl_matched.declared().is_empty());
}

/// The declaration is evidence, never identity: a file with no
/// `LastSaveVersion` tuple still classifies into its structural row.
#[test]
fn an_absent_declaration_leaves_the_identity_intact() {
    for witness in WITNESSES {
        let bytes = fixture_bytes(witness.fixture);
        let scan = crate::test_support::scan_service(bytes.as_slice());
        let matched = classify_service(&scan);
        assert_eq!(
            matched.declared().is_empty(),
            scan.summary
                .as_ref()
                .and_then(|summary| summary.last_save_version.as_ref())
                .is_none(),
            "{}: declared keys track the tuple's presence",
            witness.fixture
        );
        assert!(
            !matched.dialect().as_str().is_empty(),
            "{}",
            witness.fixture
        );
    }
}
