// SPDX-License-Identifier: Apache-2.0
//! Seed selections of rectangular, circular, and Mirror pattern scopes.

/// Seed kinds of the distribution block of a rectangular pattern.
pub(crate) const FACE_SEED: u32 = 0;
pub(crate) const FEATURE_SEED: u32 = 1;
pub(crate) const BODY_SEED: u32 = 2;

/// How the payload of a rectangular pattern breaks the rules of its
/// distribution block or disagrees with seeds of `seed_kind`.
pub(crate) fn payload_conflicts(
    distribution: &crate::records::feature::patterns::DesignRectangularPatternDistribution,
    seed_kind: Option<u32>,
) -> Option<String> {
    let name = |kind: u32| match kind {
        FACE_SEED => "faces",
        FEATURE_SEED => "features",
        _ => "bodies",
    };
    let stored = distribution.seed_kind.value;
    let mut conflicts = Vec::new();
    if stored > BODY_SEED {
        conflicts.push(format!(
            "stores seed kind {stored} at byte {}, above the last seed kind {BODY_SEED}",
            distribution.seed_kind.offset
        ));
    }
    if let Some(kind) = seed_kind.filter(|kind| *kind != stored) {
        conflicts.push(format!(
            "stores seed kind {stored} at byte {} where its seeds are {}",
            distribution.seed_kind.offset,
            name(kind)
        ));
    }
    let face_or_body = stored != FEATURE_SEED || seed_kind.is_some_and(|kind| kind != FEATURE_SEED);
    if face_or_body && distribution.body_references.value != 0 {
        conflicts.push(format!(
            "stores {} body references at byte {} with a face or body seed",
            distribution.body_references.value, distribution.body_references.offset
        ));
    }
    if distribution.untyped_body_references != 0 {
        conflicts.push(format!(
            "names {} records of a type other than the body browser node type among its {} body references",
            distribution.untyped_body_references, distribution.body_references.value
        ));
    }
    (!conflicts.is_empty()).then(|| conflicts.join(", and "))
}
