// SPDX-License-Identifier: Apache-2.0
//! Typed native records, pure resolution/edit helpers, delivery-integrity
//! checks, and invariant validation for AP242 configuration control,
//! revisions, serial-number effectivity, scoped access classifications,
//! interface connector versions, person qualifications, approval scopes, and
//! risk consequences (`#5567`).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::ids::{Identity, IdentityKey};
use serde::{Deserialize, Serialize};

use crate::ids::{self, kind};

cadmpeg_core::named_optional_field!(
    deserialize_derived_from_revision,
    String,
    "derived_from_revision"
);
cadmpeg_core::named_optional_field!(deserialize_release_status, String, "release_status");
cadmpeg_core::named_optional_field!(deserialize_transform, [f64; 16], "transform");
cadmpeg_core::named_optional_field!(deserialize_product_id, String, "product_id");
cadmpeg_core::named_optional_field!(deserialize_start_serial, u64, "start_serial");
cadmpeg_core::named_optional_field!(deserialize_end_serial, u64, "end_serial");
cadmpeg_core::named_optional_field!(deserialize_raw_interval, String, "raw_interval");
cadmpeg_core::named_optional_field!(deserialize_config_item_id, String, "config_item_id");
cadmpeg_core::named_optional_field!(
    deserialize_resolved_formation_key,
    String,
    "resolved_formation_key"
);
cadmpeg_core::named_optional_field!(
    deserialize_resolved_revision_id,
    String,
    "resolved_revision_id"
);
cadmpeg_core::named_optional_field!(
    deserialize_reference_designator,
    String,
    "reference_designator"
);
cadmpeg_core::named_optional_field!(deserialize_physical_item_id, String, "physical_item_id");
cadmpeg_core::named_optional_field!(deserialize_revision, String, "revision");
cadmpeg_core::named_optional_field!(deserialize_method_id, String, "method_id");
cadmpeg_core::named_optional_field!(deserialize_formation_key, String, "formation_key");
cadmpeg_core::named_optional_field!(deserialize_revision_id, String, "revision_id");
cadmpeg_core::named_optional_field!(deserialize_occurrence_id, String, "occurrence_id");
cadmpeg_core::named_optional_field!(deserialize_responsible_role, String, "responsible_role");
cadmpeg_core::named_optional_field!(
    deserialize_responsible_actor_id,
    String,
    "responsible_actor_id"
);
cadmpeg_core::named_optional_field!(deserialize_lost_scope_note, String, "lost_scope_note");
cadmpeg_core::named_optional_field!(deserialize_actual_sha256, String, "actual_sha256");
cadmpeg_core::named_optional_field!(deserialize_origin_package_id, String, "origin_package_id");
cadmpeg_core::named_optional_field!(deserialize_position, [f64; 3], "position");
cadmpeg_core::named_optional_field!(deserialize_organization_id, String, "organization_id");
cadmpeg_core::named_optional_field!(deserialize_actor_id, String, "actor_id");
cadmpeg_core::named_optional_field!(deserialize_date, String, "date");
cadmpeg_core::named_optional_field!(deserialize_owner_id, String, "owner_id");
cadmpeg_core::named_optional_field!(deserialize_derived_from, String, "derived_from");

fn sanitize_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        out.push_str("item");
    }
    out
}

/// Stable identity constructor for a `native.step.configuration_control` record.
pub(crate) fn config_control_identity(scope: &str) -> Identity {
    ids::data(
        kind!("configuration-control"),
        IdentityKey::encode_segment(&sanitize_key(scope)),
    )
}

/// Pure FIPS 180-4 SHA-256 digest returned as lowercase hexadecimal.
pub(crate) fn sha256_hex(data: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut hash: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];
    // wrapping-exception: FIPS 180-4 SHA-256 bit length is encoded modulo 2^64
    let bit_len = u64::try_from(data.len()).unwrap_or(0).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut schedule = [0_u32; 64];
    for chunk in padded.chunks_exact(64) {
        for (idx, word) in schedule.iter_mut().take(16).enumerate() {
            let offset = idx * 4;
            // endian-exception: reconstructed-scalar
            *word = u32::from_be_bytes([
                chunk[offset],
                chunk[offset + 1],
                chunk[offset + 2],
                chunk[offset + 3],
            ]);
        }
        for idx in 16..64 {
            let s0 = schedule[idx - 15].rotate_right(7)
                ^ schedule[idx - 15].rotate_right(18)
                ^ (schedule[idx - 15] >> 3);
            let s1 = schedule[idx - 2].rotate_right(17)
                ^ schedule[idx - 2].rotate_right(19)
                ^ (schedule[idx - 2] >> 10);
            schedule[idx] = schedule[idx - 16]
                // wrapping-exception: FIPS 180-4 SHA-256 message schedule uses modular 2^32 addition
                .wrapping_add(s0)
                // wrapping-exception: FIPS 180-4 SHA-256 message schedule uses modular 2^32 addition
                .wrapping_add(schedule[idx - 7])
                // wrapping-exception: FIPS 180-4 SHA-256 message schedule uses modular 2^32 addition
                .wrapping_add(s1);
        }
        let [mut va, mut vb, mut vc, mut vd, mut ve, mut vf, mut vg, mut vh] = hash;
        for idx in 0..64 {
            let s1 = ve.rotate_right(6) ^ ve.rotate_right(11) ^ ve.rotate_right(25);
            let ch = (ve & vf) ^ ((!ve) & vg);
            let temp1 = vh
                // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
                .wrapping_add(s1)
                // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
                .wrapping_add(ch)
                // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
                .wrapping_add(K[idx])
                // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
                .wrapping_add(schedule[idx]);
            let s0 = va.rotate_right(2) ^ va.rotate_right(13) ^ va.rotate_right(22);
            let maj = (va & vb) ^ (va & vc) ^ (vb & vc);
            // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
            let temp2 = s0.wrapping_add(maj);

            vh = vg;
            vg = vf;
            vf = ve;
            // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
            ve = vd.wrapping_add(temp1);
            vd = vc;
            vc = vb;
            vb = va;
            // wrapping-exception: FIPS 180-4 SHA-256 compression uses modular 2^32 addition
            va = temp1.wrapping_add(temp2);
        }
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[0] = hash[0].wrapping_add(va);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[1] = hash[1].wrapping_add(vb);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[2] = hash[2].wrapping_add(vc);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[3] = hash[3].wrapping_add(vd);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[4] = hash[4].wrapping_add(ve);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[5] = hash[5].wrapping_add(vf);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[6] = hash[6].wrapping_add(vg);
        // wrapping-exception: FIPS 180-4 SHA-256 state update uses modular 2^32 addition
        hash[7] = hash[7].wrapping_add(vh);
    }

    let mut out = String::with_capacity(64);
    for word in hash {
        for byte in word.to_be_bytes() {
            out.push(char::from(HEX[usize::from(byte >> 4)]));
            out.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    out
}

/// Distinct 6-way identity snapshot preventing conflation across layers.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepIdentityTuple {
    pub(crate) product: String,
    pub(crate) version: String,
    pub(crate) view: String,
    pub(crate) configuration: Option<String>,
    pub(crate) occurrence: Option<String>,
    pub(crate) physical_item: Option<String>,
}

#[cfg(test)]
impl StepIdentityTuple {
    /// Returns `true` when every present identity string is pairwise distinct.
    pub(crate) fn all_distinct(&self) -> bool {
        let mut seen = BTreeSet::new();
        for value in [
            Some(self.product.as_str()),
            Some(self.version.as_str()),
            Some(self.view.as_str()),
            self.configuration.as_deref(),
            self.occurrence.as_deref(),
            self.physical_item.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if !seen.insert(value) {
                return false;
            }
        }
        true
    }
}

/// Machine-readable diagnostic attached to a configuration-control record.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) struct StepConfigDiagnostic {
    pub(crate) code: String,
    pub(crate) message: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) affected: Vec<String>,
}

impl StepConfigDiagnostic {
    pub(crate) fn new(
        code: impl Into<String>,
        message: impl Into<String>,
        affected: Vec<String>,
    ) -> Self {
        let mut affected = affected;
        affected.sort();
        affected.dedup();
        Self {
            code: code.into(),
            message: message.into(),
            affected,
        }
    }
}

/// Product identity record (`PRODUCT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepManagedProduct {
    pub(crate) product_id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) description: String,
}

/// Product version / revision identity (`PRODUCT_DEFINITION_FORMATION`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepProductVersion {
    pub(crate) formation_key: String,
    pub(crate) product_id: String,
    pub(crate) revision_id: String,
    #[serde(default)]
    pub(crate) description: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_derived_from_revision"
    )]
    pub(crate) derived_from_revision: Option<String>,
    /// Supplied release status carried verbatim without granting any approval.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_release_status"
    )]
    pub(crate) release_status: Option<String>,
    /// Explicit approval flag; stays `false` unless backed by an approval binding.
    #[serde(default)]
    pub(crate) has_explicit_approval: bool,
}

/// Product definition view identity (`PRODUCT_DEFINITION`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepProductView {
    pub(crate) view_key: String,
    pub(crate) formation_key: String,
    pub(crate) product_id: String,
    pub(crate) revision_id: String,
    #[serde(default)]
    pub(crate) context_name: String,
    #[serde(default)]
    pub(crate) lifecycle_stage: String,
    #[serde(default)]
    pub(crate) description: String,
}

/// Configuration item (`CONFIGURATION_ITEM`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepConfigurationItem {
    pub(crate) item_id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) purpose: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_product_id"
    )]
    pub(crate) product_id: Option<String>,
}

/// Configuration design link (`CONFIGURATION_DESIGN`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepConfigurationDesign {
    pub(crate) design_key: String,
    pub(crate) config_item_id: String,
    pub(crate) formation_key: String,
    pub(crate) revision_id: String,
    pub(crate) product_id: String,
}

/// Target kind of an applied effectivity assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepEffectivityTargetKind {
    Formation,
    View,
    Occurrence,
    ConfigurationDesign,
    Missing,
    Other,
}

/// Serial-numbered or dated effectivity interval (`SERIAL_NUMBERED_EFFECTIVITY`,
/// `CONFIGURATION_EFFECTIVITY`, `APPLIED_EFFECTIVITY_ASSIGNMENT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepSerialEffectivity {
    pub(crate) effectivity_id: String,
    pub(crate) effectivity_kind: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_start_serial"
    )]
    pub(crate) start_serial: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_end_serial"
    )]
    pub(crate) end_serial: Option<u64>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_raw_interval"
    )]
    pub(crate) raw_interval: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_config_item_id"
    )]
    pub(crate) config_item_id: Option<String>,
    pub(crate) target_kind: StepEffectivityTargetKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) target_refs: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved_formation_key"
    )]
    pub(crate) resolved_formation_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_resolved_revision_id"
    )]
    pub(crate) resolved_revision_id: Option<String>,
    #[serde(default)]
    pub(crate) is_missing_target: bool,
}

#[cfg(test)]
impl StepSerialEffectivity {
    /// Returns `true` when `serial` lies inside the inclusive `[start, end]` range.
    pub(crate) fn matches_serial(&self, serial: u64) -> bool {
        if self.is_missing_target {
            return false;
        }
        let lower_ok = self.start_serial.is_none_or(|start| serial >= start);
        let upper_ok = self.end_serial.is_none_or(|end| serial <= end);
        (self.start_serial.is_some() || self.end_serial.is_some()) && lower_ok && upper_ok
    }
}

impl StepSerialEffectivity {
    /// Returns `true` when two serial effectivity intervals overlap.
    pub(crate) fn overlaps(&self, other: &Self) -> bool {
        if self.is_missing_target || other.is_missing_target {
            return false;
        }
        if (self.start_serial.is_none() && self.end_serial.is_none())
            || (other.start_serial.is_none() && other.end_serial.is_none())
        {
            return false;
        }
        let a_le_b_end = match (self.start_serial, other.end_serial) {
            (Some(s), Some(e)) => s <= e,
            _ => true,
        };
        let b_le_a_end = match (other.start_serial, self.end_serial) {
            (Some(s), Some(e)) => s <= e,
            _ => true,
        };
        a_le_b_end && b_le_a_end
    }
}

/// Result of resolving a configuration control record for an explicit serial
/// selection (or no selection).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum StepSerialResolution {
    /// Caller made no selection; all product definitions remain available.
    Unfiltered { available_formations: Vec<String> },
    /// Exactly one applicable revision matched the requested serial.
    Unique {
        formation_key: String,
        revision_id: String,
        effectivity_id: String,
    },
    /// Multiple overlapping effectivities matched; never picks the latest.
    Ambiguous {
        serial: u64,
        candidates: Vec<String>,
    },
    /// No valid effectivity matched the requested serial.
    Missing { serial: u64 },
}

/// Managed assembly occurrence (`NEXT_ASSEMBLY_USAGE_OCCURRENCE`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepManagedOccurrence {
    pub(crate) occurrence_id: String,
    pub(crate) parent_view_key: String,
    pub(crate) related_view_key: String,
    #[serde(default)]
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_reference_designator"
    )]
    pub(crate) reference_designator: Option<String>,
    #[serde(default)]
    pub(crate) part_number: String,
    /// Row-major 4x4 homogeneous placement in millimetres, where the usage
    /// has a resolved one.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_transform"
    )]
    pub(crate) transform: Option<[f64; 16]>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_physical_item_id"
    )]
    pub(crate) physical_item_id: Option<String>,
}

/// Feature tolerance tied strictly to one product revision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepRevisionTolerance {
    pub(crate) tolerance_id: String,
    pub(crate) feature_name: String,
    pub(crate) formation_key: String,
    pub(crate) revision_id: String,
    pub(crate) tolerance_kind: String,
    pub(crate) value_mm: f64,
}

/// Document reference bound strictly to specific formations/views.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepLinkedDocument {
    pub(crate) doc_id: String,
    pub(crate) doc_kind: String,
    pub(crate) name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_revision"
    )]
    pub(crate) revision: Option<String>,
    #[serde(default)]
    pub(crate) is_released: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) bound_formation_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) bound_view_keys: Vec<String>,
}

/// Executed or defined inspection action bound to one revision/occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepInspectionBinding {
    pub(crate) inspection_id: String,
    pub(crate) name: String,
    pub(crate) is_executed: bool,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_method_id"
    )]
    pub(crate) method_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_formation_key"
    )]
    pub(crate) formation_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_revision_id"
    )]
    pub(crate) revision_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_id"
    )]
    pub(crate) occurrence_id: Option<String>,
    #[serde(default)]
    pub(crate) result_summary: String,
}

/// Scope kind of a security classification / access restriction assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepClassificationScope {
    Product,
    Formation,
    View,
    Occurrence,
    Document,
    Action,
    Unknown,
}

/// Scoped security classification preserving occurrence vs product-wide scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepScopedClassification {
    pub(crate) classification_id: String,
    pub(crate) name: String,
    #[serde(default)]
    pub(crate) purpose: String,
    pub(crate) level: String,
    pub(crate) scope_kind: StepClassificationScope,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) target_ids: Vec<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_responsible_role"
    )]
    pub(crate) responsible_role: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_responsible_actor_id"
    )]
    pub(crate) responsible_actor_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_lost_scope_note"
    )]
    pub(crate) lost_scope_note: Option<String>,
}

/// Integrity state of one packaged delivery member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepMemberIntegrityStatus {
    Verified,
    Changed,
    Missing,
    Unverified,
}

/// Expected identity and integrity record for one delivery member.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepPackageMember {
    pub(crate) name: String,
    pub(crate) expected_sha256: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_actual_sha256"
    )]
    pub(crate) actual_sha256: Option<String>,
    pub(crate) size_bytes: u64,
    #[serde(default)]
    pub(crate) is_original_reference: bool,
    pub(crate) status: StepMemberIntegrityStatus,
}

/// Caller-owned verification verdict for a Part 21 `SIGNATURE` section.
/// Decode always emits `Indeterminate`; edited derivatives are never `Valid`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepSignatureVerdict {
    Indeterminate,
    Invalid,
    Valid,
}

/// Preserved source `SIGNATURE;` record and exact byte range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepSourceSignatureRecord {
    pub(crate) signature_id: String,
    pub(crate) byte_start: u64,
    pub(crate) byte_end: u64,
    pub(crate) cms_digest_hex: String,
    pub(crate) cms_byte_len: usize,
    pub(crate) belongs_to_package: String,
    pub(crate) is_derivative: bool,
    pub(crate) caller_verdict: StepSignatureVerdict,
}

/// Packaged delivery manifest linking revision A/B packages independently.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepDeliveryManifest {
    pub(crate) package_id: String,
    pub(crate) revision_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_origin_package_id"
    )]
    pub(crate) origin_package_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) members: Vec<StepPackageMember>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) signatures: Vec<StepSourceSignatureRecord>,
}

/// Outcome of verifying a delivery manifest solely from supplied member bytes.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StepDeliveryVerification {
    pub(crate) package_id: String,
    pub(crate) members: Vec<StepPackageMember>,
    pub(crate) changed_members: Vec<String>,
    pub(crate) missing_members: Vec<String>,
    pub(crate) missing_original: bool,
    pub(crate) signature_count: usize,
    pub(crate) derivative_unverified: bool,
}

/// Lifecycle version kind of an AP242 interface connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepConnectorVersionKind {
    Design,
    Planned,
    Realized,
}

/// Interface connector version instance (`INTERFACE_CONNECTOR_DESIGN` etc.).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepInterfaceConnector {
    pub(crate) connector_id: String,
    pub(crate) label: String,
    pub(crate) version_kind: StepConnectorVersionKind,
    pub(crate) product_id: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_formation_key"
    )]
    pub(crate) formation_key: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_occurrence_id"
    )]
    pub(crate) occurrence_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_position"
    )]
    pub(crate) position: Option<[f64; 3]>,
}

/// Directed link kind between interface connector versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepConnectorLinkKind {
    DesignToPlanned,
    DesignToRealized,
    PlannedToRealized,
}

/// Directed relationship between two connector versions on the same product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepInterfaceVersionLink {
    pub(crate) link_id: String,
    pub(crate) relation_kind: StepConnectorLinkKind,
    pub(crate) source_connector_id: String,
    pub(crate) target_connector_id: String,
}

/// Person record identified strictly by `person_id`, never display label.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepQualifiedPerson {
    pub(crate) person_id: String,
    pub(crate) display_label: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_organization_id"
    )]
    pub(crate) organization_id: Option<String>,
    /// True only when explicitly bound as a signer; distinct from qualification.
    #[serde(default)]
    pub(crate) is_signer: bool,
}

/// E4 qualification assignment (`QUALIFICATION_TYPE`, `QUALIFICATION_TYPE_ROLE`,
/// `APPLIED_QUALIFICATION_TYPE_ASSIGNMENT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepQualificationAssignment {
    pub(crate) assignment_id: String,
    pub(crate) person_id: String,
    pub(crate) qualification_type: String,
    pub(crate) qualification_role: String,
    /// Must be `"PERSON"` (or `"PERSON_AND_ORGANIZATION"`) to satisfy permitted target.
    pub(crate) target_kind: String,
}

/// Target entity category of an approval assignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepApprovalTargetKind {
    ExecutedAction,
    ActionMethod,
    Formation,
    View,
    Document,
    Other,
}

/// Scoped approval assignment (`APPLIED_APPROVAL_ASSIGNMENT`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepScopedApproval {
    pub(crate) approval_id: String,
    pub(crate) status: String,
    pub(crate) role: String,
    pub(crate) decision: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_actor_id"
    )]
    pub(crate) actor_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_date"
    )]
    pub(crate) date: Option<String>,
    pub(crate) target_kind: StepApprovalTargetKind,
    pub(crate) target_id: String,
}

/// Applicability scope of an E4 risk record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepRiskScopeKind {
    Formation,
    Product,
    Occurrence,
    Other,
}

/// Disposition state of a risk assessment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepRiskDisposition {
    Pending,
    Accepted,
    Mitigated,
    Rejected,
}

/// E4 risk consequence / perception / assessment record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepRiskRecord {
    pub(crate) risk_id: String,
    pub(crate) level: String,
    pub(crate) evidence: String,
    pub(crate) label: String,
    pub(crate) scope_kind: StepRiskScopeKind,
    pub(crate) target_id: String,
    pub(crate) disposition: StepRiskDisposition,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_owner_id"
    )]
    pub(crate) owner_id: Option<String>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_derived_from"
    )]
    pub(crate) derived_from: Option<String>,
}

/// Retained opaque recovery record distinct from typed configuration control.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct StepOpaqueConfigRecord {
    pub(crate) entity_id: String,
    pub(crate) entity_name: String,
    pub(crate) raw_reason: String,
}

/// Complete native record stored in `native.step.configuration_control`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct StepConfigurationControlRecord {
    pub(crate) id: Identity,
    pub(crate) scope: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) products: Vec<StepManagedProduct>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) versions: Vec<StepProductVersion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) views: Vec<StepProductView>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) configuration_items: Vec<StepConfigurationItem>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) configuration_designs: Vec<StepConfigurationDesign>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) effectivities: Vec<StepSerialEffectivity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) occurrences: Vec<StepManagedOccurrence>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) bore_tolerances: Vec<StepRevisionTolerance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) documents: Vec<StepLinkedDocument>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) inspections: Vec<StepInspectionBinding>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) security_classifications: Vec<StepScopedClassification>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) delivery_packages: Vec<StepDeliveryManifest>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) interface_connectors: Vec<StepInterfaceConnector>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) interface_links: Vec<StepInterfaceVersionLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) people: Vec<StepQualifiedPerson>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) qualification_assignments: Vec<StepQualificationAssignment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) approvals: Vec<StepScopedApproval>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) risk_assessments: Vec<StepRiskRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) opaque_records: Vec<StepOpaqueConfigRecord>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) diagnostics: Vec<StepConfigDiagnostic>,
}

impl StepConfigurationControlRecord {
    /// Returns `true` when this record carries E4 governance entities
    /// (`QUALIFICATION_TYPE*`, `RISK_*`, or interface connector version links).
    pub(crate) fn has_e4_governance_links(&self) -> bool {
        !self.qualification_assignments.is_empty()
            || !self.risk_assessments.is_empty()
            || !self.interface_links.is_empty()
    }

    /// Returns `true` when this record carries explicit applied configuration
    /// assignments (`APPLIED_*_ASSIGNMENT` / `SERIAL_NUMBERED_EFFECTIVITY` /
    /// `CONFIGURATION_ITEM` / `CONFIGURATION_DESIGN`).
    pub(crate) fn has_applied_configuration_assignments(&self) -> bool {
        !self.configuration_items.is_empty()
            || !self.configuration_designs.is_empty()
            || !self.effectivities.is_empty()
            || !self.security_classifications.is_empty()
            || !self.approvals.is_empty()
    }

    /// Returns `true` when this record holds any non-empty configuration data
    /// worth storing in `native.step.configuration_control`.
    pub(crate) fn has_material_content(&self) -> bool {
        !self.configuration_items.is_empty()
            || !self.configuration_designs.is_empty()
            || !self.effectivities.is_empty()
            || !self.bore_tolerances.is_empty()
            || !self.security_classifications.is_empty()
            || !self.delivery_packages.is_empty()
            || !self.interface_connectors.is_empty()
            || !self.interface_links.is_empty()
            || !self.qualification_assignments.is_empty()
            || !self.risk_assessments.is_empty()
            || !self.inspections.is_empty()
            || !self.approvals.is_empty()
            || !self.opaque_records.is_empty()
            || !self.diagnostics.is_empty()
    }
}

/// Canonicalizes every collection by logical identity so physical Part 21
/// record ordering never affects semantic equality or export determinism.
pub(crate) fn canonicalize_record(record: &mut StepConfigurationControlRecord) {
    record
        .products
        .sort_by(|a, b| a.product_id.cmp(&b.product_id));
    record.versions.sort_by(|a, b| {
        (
            a.product_id.as_str(),
            a.revision_id.as_str(),
            a.formation_key.as_str(),
        )
            .cmp(&(
                b.product_id.as_str(),
                b.revision_id.as_str(),
                b.formation_key.as_str(),
            ))
    });
    record.views.sort_by(|a, b| a.view_key.cmp(&b.view_key));
    record
        .configuration_items
        .sort_by(|a, b| a.item_id.cmp(&b.item_id));
    record
        .configuration_designs
        .sort_by(|a, b| a.design_key.cmp(&b.design_key));
    for eff in &mut record.effectivities {
        eff.target_refs.sort();
        eff.target_refs.dedup();
    }
    record
        .effectivities
        .sort_by(|a, b| a.effectivity_id.cmp(&b.effectivity_id));
    record
        .occurrences
        .sort_by(|a, b| a.occurrence_id.cmp(&b.occurrence_id));
    record.bore_tolerances.sort_by(|a, b| {
        (
            a.revision_id.as_str(),
            a.feature_name.as_str(),
            a.tolerance_id.as_str(),
        )
            .cmp(&(
                b.revision_id.as_str(),
                b.feature_name.as_str(),
                b.tolerance_id.as_str(),
            ))
    });
    for doc in &mut record.documents {
        doc.bound_formation_keys.sort();
        doc.bound_formation_keys.dedup();
        doc.bound_view_keys.sort();
        doc.bound_view_keys.dedup();
    }
    record.documents.sort_by(|a, b| a.doc_id.cmp(&b.doc_id));
    record
        .inspections
        .sort_by(|a, b| a.inspection_id.cmp(&b.inspection_id));
    for cls in &mut record.security_classifications {
        cls.target_ids.sort();
        cls.target_ids.dedup();
    }
    record
        .security_classifications
        .sort_by(|a, b| a.classification_id.cmp(&b.classification_id));
    for pkg in &mut record.delivery_packages {
        pkg.members.sort_by(|a, b| a.name.cmp(&b.name));
        pkg.signatures
            .sort_by(|a, b| a.signature_id.cmp(&b.signature_id));
    }
    record
        .delivery_packages
        .sort_by(|a, b| a.package_id.cmp(&b.package_id));
    record
        .interface_connectors
        .sort_by(|a, b| a.connector_id.cmp(&b.connector_id));
    record
        .interface_links
        .sort_by(|a, b| a.link_id.cmp(&b.link_id));
    record.people.sort_by(|a, b| a.person_id.cmp(&b.person_id));
    record
        .qualification_assignments
        .sort_by(|a, b| a.assignment_id.cmp(&b.assignment_id));
    record
        .approvals
        .sort_by(|a, b| a.approval_id.cmp(&b.approval_id));
    record
        .risk_assessments
        .sort_by(|a, b| a.risk_id.cmp(&b.risk_id));
    record
        .opaque_records
        .sort_by(|a, b| a.entity_id.cmp(&b.entity_id));
    record.diagnostics.sort();
    record.diagnostics.dedup();
}

/// Resolves product revision applicability for an explicit caller serial
/// selection. When `serial` is `None`, keeps all product formations available.
/// Never silently selects the latest revision on overlap or missing target.
#[cfg(test)]
pub(crate) fn resolve_configuration_for_serial(
    record: &StepConfigurationControlRecord,
    serial: Option<u64>,
) -> StepSerialResolution {
    let Some(target_serial) = serial else {
        let mut available_formations: Vec<String> = record
            .versions
            .iter()
            .map(|v| format!("{}:{}", v.product_id, v.revision_id))
            .collect();
        available_formations.sort();
        available_formations.dedup();
        return StepSerialResolution::Unfiltered {
            available_formations,
        };
    };

    let known_formations: BTreeMap<&str, &StepProductVersion> = record
        .versions
        .iter()
        .map(|v| (v.formation_key.as_str(), v))
        .collect();

    let mut matches: Vec<(String, String, String)> = Vec::new();
    for eff in &record.effectivities {
        if !eff.matches_serial(target_serial) {
            continue;
        }
        let Some(formation_key) = eff.resolved_formation_key.as_deref() else {
            continue;
        };
        let Some(version) = known_formations.get(formation_key) else {
            continue;
        };
        matches.push((
            version.formation_key.clone(),
            version.revision_id.clone(),
            eff.effectivity_id.clone(),
        ));
    }

    matches.sort();
    match matches.len() {
        0 => StepSerialResolution::Missing {
            serial: target_serial,
        },
        1 => {
            let (formation_key, revision_id, effectivity_id) = matches.remove(0);
            StepSerialResolution::Unique {
                formation_key,
                revision_id,
                effectivity_id,
            }
        }
        _ => StepSerialResolution::Ambiguous {
            serial: target_serial,
            candidates: matches
                .into_iter()
                .map(|(fk, rev, eff)| format!("{eff}->{fk}({rev})"))
                .collect(),
        },
    }
}

/// Edits ONLY the transform of `occurrence_id` without moving siblings or
/// reassigning any revision's inspection result, document, or approval.
#[cfg(test)]
pub(crate) fn edit_occurrence_transform(
    record: &mut StepConfigurationControlRecord,
    occurrence_id: &str,
    new_transform: [f64; 16],
) -> Result<(), String> {
    let Some(occ) = record
        .occurrences
        .iter_mut()
        .find(|o| o.occurrence_id == occurrence_id)
    else {
        return Err(format!("occurrence '{occurrence_id}' not found"));
    };
    occ.transform = Some(new_transform);
    Ok(())
}

/// Verifies a packaged delivery strictly against caller-supplied member bytes.
/// Never reads host filesystem paths and never presents a changed or derivative
/// package as verified.
#[cfg(test)]
pub(crate) fn verify_delivery_members(
    manifest: &StepDeliveryManifest,
    packaged_members: &[(&str, &[u8])],
) -> StepDeliveryVerification {
    let by_name: BTreeMap<&str, &[u8]> = packaged_members.iter().copied().collect();
    let mut members = Vec::with_capacity(manifest.members.len());
    let mut changed_members = Vec::new();
    let mut missing_members = Vec::new();
    let mut missing_original = false;

    for expected in &manifest.members {
        let mut checked = expected.clone();
        match by_name.get(expected.name.as_str()) {
            None => {
                checked.actual_sha256 = None;
                checked.status = StepMemberIntegrityStatus::Missing;
                missing_members.push(expected.name.clone());
                if expected.is_original_reference {
                    missing_original = true;
                }
            }
            Some(bytes) => {
                let actual = sha256_hex(bytes);
                checked.size_bytes = u64::try_from(bytes.len()).unwrap_or(0);
                if actual == expected.expected_sha256 {
                    checked.status = StepMemberIntegrityStatus::Verified;
                } else {
                    checked.status = StepMemberIntegrityStatus::Changed;
                    changed_members.push(expected.name.clone());
                }
                checked.actual_sha256 = Some(actual);
            }
        }
        members.push(checked);
    }

    let derivative_unverified = manifest
        .signatures
        .iter()
        .any(|sig| sig.is_derivative || sig.caller_verdict != StepSignatureVerdict::Valid)
        || !changed_members.is_empty()
        || !missing_members.is_empty();

    StepDeliveryVerification {
        package_id: manifest.package_id.clone(),
        members,
        changed_members,
        missing_members,
        missing_original,
        signature_count: manifest.signatures.len(),
        derivative_unverified,
    }
}

/// Exchanges the qualification target `person_id` between two assignments
/// without altering any signer designation.
#[cfg(test)]
pub(crate) fn exchange_qualification_links(
    record: &mut StepConfigurationControlRecord,
    assignment_a: &str,
    assignment_b: &str,
) -> Result<(), String> {
    let idx_a = record
        .qualification_assignments
        .iter()
        .position(|q| q.assignment_id == assignment_a)
        .ok_or_else(|| format!("qualification assignment '{assignment_a}' not found"))?;
    let idx_b = record
        .qualification_assignments
        .iter()
        .position(|q| q.assignment_id == assignment_b)
        .ok_or_else(|| format!("qualification assignment '{assignment_b}' not found"))?;
    let person_a = record.qualification_assignments[idx_a].person_id.clone();
    let person_b = record.qualification_assignments[idx_b].person_id.clone();
    record.qualification_assignments[idx_a]
        .person_id
        .clone_from(&person_b);
    record.qualification_assignments[idx_b]
        .person_id
        .clone_from(&person_a);
    record.diagnostics.push(StepConfigDiagnostic::new(
        "configuration.qualification-changed",
        format!(
            "qualification links '{assignment_a}' and '{assignment_b}' were exchanged between '{person_a}' and '{person_b}'"
        ),
        vec![assignment_a.to_owned(), assignment_b.to_owned()],
    ));
    record.diagnostics = validate_configuration_control(record);
    canonicalize_record(record);
    Ok(())
}

/// Removes a person by exact `person_id` without reassigning any signature or
/// qualification by shared display label.
#[cfg(test)]
pub(crate) fn remove_person(
    record: &mut StepConfigurationControlRecord,
    person_id: &str,
) -> Result<(), String> {
    let before = record.people.len();
    record.people.retain(|p| p.person_id != person_id);
    if record.people.len() == before {
        return Err(format!("person '{person_id}' not found"));
    }
    record.diagnostics = validate_configuration_control(record);
    canonicalize_record(record);
    Ok(())
}

/// Redirects an interface link's target connector endpoint and refreshes
/// diagnostics so cross-product mismatches are caught even under identical
/// port labels and positions.
#[cfg(test)]
pub(crate) fn redirect_interface_endpoint(
    record: &mut StepConfigurationControlRecord,
    link_id: &str,
    new_target_connector_id: &str,
) -> Result<(), String> {
    let Some(link) = record
        .interface_links
        .iter_mut()
        .find(|l| l.link_id == link_id)
    else {
        return Err(format!("interface link '{link_id}' not found"));
    };
    new_target_connector_id.clone_into(&mut link.target_connector_id);
    record.diagnostics = validate_configuration_control(record);
    canonicalize_record(record);
    Ok(())
}

/// Derives a new risk record whose disposition always starts as `Pending`.
#[cfg(test)]
pub(crate) fn derive_risk_disposition(
    record: &mut StepConfigurationControlRecord,
    source_risk_id: &str,
    new_risk_id: &str,
    new_target_id: &str,
    new_scope: StepRiskScopeKind,
) -> Result<(), String> {
    let Some(source) = record
        .risk_assessments
        .iter()
        .find(|r| r.risk_id == source_risk_id)
        .cloned()
    else {
        return Err(format!("risk record '{source_risk_id}' not found"));
    };
    record.risk_assessments.push(StepRiskRecord {
        risk_id: new_risk_id.to_owned(),
        level: source.level,
        evidence: source.evidence,
        label: source.label,
        scope_kind: new_scope,
        target_id: new_target_id.to_owned(),
        disposition: StepRiskDisposition::Pending,
        owner_id: source.owner_id,
        derived_from: Some(source.risk_id),
    });
    record.diagnostics = validate_configuration_control(record);
    canonicalize_record(record);
    Ok(())
}

/// Drops the owner from a risk record without expanding its applicability scope.
#[cfg(test)]
pub(crate) fn drop_risk_owner(
    record: &mut StepConfigurationControlRecord,
    risk_id: &str,
) -> Result<(), String> {
    let Some(risk) = record
        .risk_assessments
        .iter_mut()
        .find(|r| r.risk_id == risk_id)
    else {
        return Err(format!("risk record '{risk_id}' not found"));
    };
    risk.owner_id = None;
    record.diagnostics = validate_configuration_control(record);
    canonicalize_record(record);
    Ok(())
}

/// Validates every configuration-control, effectivity, access-scope, delivery,
/// interface, qualification, approval-scope, and risk invariant purely from
/// `record`. Preserves previously recorded edit diagnostics like
/// `configuration.qualification-changed` and `configuration.scope-lost`.
pub(crate) fn validate_configuration_control(
    record: &StepConfigurationControlRecord,
) -> Vec<StepConfigDiagnostic> {
    let mut diags: Vec<StepConfigDiagnostic> = record
        .diagnostics
        .iter()
        .filter(|d| {
            matches!(
                d.code.as_str(),
                "configuration.qualification-changed"
                    | "configuration.scope-lost"
                    | "configuration.schema-mismatch"
            )
        })
        .cloned()
        .collect();

    let formation_keys: BTreeSet<&str> = record
        .versions
        .iter()
        .map(|v| v.formation_key.as_str())
        .collect();
    let revision_ids: BTreeSet<&str> = record
        .versions
        .iter()
        .map(|v| v.revision_id.as_str())
        .collect();

    // 1. Check effectivity missing targets & overlapping serial intervals.
    for eff in &record.effectivities {
        if eff.is_missing_target || eff.target_kind == StepEffectivityTargetKind::Missing {
            diags.push(StepConfigDiagnostic::new(
                "configuration.missing-target",
                format!(
                    "effectivity '{}' is missing a valid target reference",
                    eff.effectivity_id
                ),
                vec![eff.effectivity_id.clone()],
            ));
            continue;
        }
        if let Some(fk) = eff.resolved_formation_key.as_deref() {
            if !formation_keys.contains(fk) {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.missing-target",
                    format!(
                        "effectivity '{}' references unknown formation '{fk}'",
                        eff.effectivity_id
                    ),
                    vec![eff.effectivity_id.clone(), fk.to_owned()],
                ));
            }
        } else if let Some(rev) = eff.resolved_revision_id.as_deref() {
            if !revision_ids.contains(rev) {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.missing-target",
                    format!(
                        "effectivity '{}' references unknown revision '{rev}'",
                        eff.effectivity_id
                    ),
                    vec![eff.effectivity_id.clone(), rev.to_owned()],
                ));
            }
        }
    }
    for (idx, a) in record.effectivities.iter().enumerate() {
        for b in record.effectivities.iter().skip(idx + 1) {
            if a.overlaps(b) {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.effectivity-ambiguous",
                    format!(
                        "serial effectivity '{}' overlaps '{}' — refusing to choose the latest revision",
                        a.effectivity_id, b.effectivity_id
                    ),
                    vec![a.effectivity_id.clone(), b.effectivity_id.clone()],
                ));
            }
        }
    }

    // 2. Check security classification responsible role & lost scope notes.
    for cls in &record.security_classifications {
        if cls.responsible_role.is_none() {
            diags.push(StepConfigDiagnostic::new(
                "configuration.missing-responsible-role",
                format!(
                    "security classification '{}' omits responsible role association",
                    cls.classification_id
                ),
                vec![cls.classification_id.clone()],
            ));
        }
        if let Some(note) = &cls.lost_scope_note {
            diags.push(StepConfigDiagnostic::new(
                "configuration.scope-lost",
                format!(
                    "security classification '{}' scope loss: {note}",
                    cls.classification_id
                ),
                vec![cls.classification_id.clone()],
            ));
        }
    }

    // 3. Check delivery package member integrity & signature verification state.
    for pkg in &record.delivery_packages {
        for member in &pkg.members {
            if matches!(
                member.status,
                StepMemberIntegrityStatus::Changed
                    | StepMemberIntegrityStatus::Missing
                    | StepMemberIntegrityStatus::Unverified
            ) {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.delivery-unverified",
                    format!(
                        "delivery package '{}' member '{}' is {:?} (expected sha256 {})",
                        pkg.package_id, member.name, member.status, member.expected_sha256
                    ),
                    vec![pkg.package_id.clone(), member.name.clone()],
                ));
            }
        }
        for sig in &pkg.signatures {
            if sig.is_derivative {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.delivery-unverified",
                    format!(
                        "signature '{}' belongs to derivative package '{}' and cannot verify edited content",
                        sig.signature_id, pkg.package_id
                    ),
                    vec![pkg.package_id.clone(), sig.signature_id.clone()],
                ));
            }
        }
    }

    // 4. Check interface connector version links satisfy same-product constraint.
    let connectors: BTreeMap<&str, &StepInterfaceConnector> = record
        .interface_connectors
        .iter()
        .map(|c| (c.connector_id.as_str(), c))
        .collect();
    for link in &record.interface_links {
        let Some(src) = connectors.get(link.source_connector_id.as_str()) else {
            diags.push(StepConfigDiagnostic::new(
                "configuration.missing-target",
                format!(
                    "interface link '{}' references missing source connector '{}'",
                    link.link_id, link.source_connector_id
                ),
                vec![link.link_id.clone(), link.source_connector_id.clone()],
            ));
            continue;
        };
        let Some(dst) = connectors.get(link.target_connector_id.as_str()) else {
            diags.push(StepConfigDiagnostic::new(
                "configuration.missing-target",
                format!(
                    "interface link '{}' references missing target connector '{}'",
                    link.link_id, link.target_connector_id
                ),
                vec![link.link_id.clone(), link.target_connector_id.clone()],
            ));
            continue;
        };
        if src.product_id != dst.product_id {
            diags.push(StepConfigDiagnostic::new(
                "configuration.interface-product-mismatch",
                format!(
                    "interface link '{}' ({:?}) connects '{}' on product '{}' to '{}' on product '{}' (same-product constraint violated)",
                    link.link_id,
                    link.relation_kind,
                    src.connector_id,
                    src.product_id,
                    dst.connector_id,
                    dst.product_id
                ),
                vec![link.link_id.clone(), src.connector_id.clone(), dst.connector_id.clone()],
            ));
        }
        let expected_pair = match link.relation_kind {
            StepConnectorLinkKind::DesignToPlanned => (
                StepConnectorVersionKind::Design,
                StepConnectorVersionKind::Planned,
            ),
            StepConnectorLinkKind::DesignToRealized => (
                StepConnectorVersionKind::Design,
                StepConnectorVersionKind::Realized,
            ),
            StepConnectorLinkKind::PlannedToRealized => (
                StepConnectorVersionKind::Planned,
                StepConnectorVersionKind::Realized,
            ),
        };
        if (src.version_kind, dst.version_kind) != expected_pair {
            diags.push(StepConfigDiagnostic::new(
                "configuration.interface-product-mismatch",
                format!(
                    "interface link '{}' ({:?}) has wrong connector version endpoints ({:?} -> {:?})",
                    link.link_id, link.relation_kind, src.version_kind, dst.version_kind
                ),
                vec![link.link_id.clone()],
            ));
        }
    }

    // 5. Check qualification assignments reference an existing permitted person.
    let people_ids: BTreeSet<&str> = record.people.iter().map(|p| p.person_id.as_str()).collect();
    for qual in &record.qualification_assignments {
        let target_upper = qual.target_kind.to_ascii_uppercase();
        if !matches!(target_upper.as_str(), "PERSON" | "PERSON_AND_ORGANIZATION") {
            diags.push(StepConfigDiagnostic::new(
                "configuration.qualification-changed",
                format!(
                    "qualification assignment '{}' targets unsupported kind '{}' (expected PERSON or PERSON_AND_ORGANIZATION)",
                    qual.assignment_id, qual.target_kind
                ),
                vec![qual.assignment_id.clone(), qual.person_id.clone()],
            ));
        }
        if !people_ids.contains(qual.person_id.as_str()) {
            diags.push(StepConfigDiagnostic::new(
                "configuration.missing-target",
                format!(
                    "qualification assignment '{}' references missing person ID '{}'",
                    qual.assignment_id, qual.person_id
                ),
                vec![qual.assignment_id.clone(), qual.person_id.clone()],
            ));
        }
    }

    // 6. Check approval scope: ACTION_METHOD substituted for EXECUTED_ACTION is flagged.
    let inspections_by_id: BTreeMap<&str, &StepInspectionBinding> = record
        .inspections
        .iter()
        .map(|i| (i.inspection_id.as_str(), i))
        .collect();
    let method_ids: BTreeSet<&str> = record
        .inspections
        .iter()
        .filter_map(|i| i.method_id.as_deref())
        .collect();
    for approval in &record.approvals {
        if approval.target_kind == StepApprovalTargetKind::ActionMethod {
            diags.push(StepConfigDiagnostic::new(
                "configuration.approval-wrong-target-type",
                format!(
                    "approval '{}' targets ACTION_METHOD '{}' instead of an EXECUTED_ACTION",
                    approval.approval_id, approval.target_id
                ),
                vec![approval.approval_id.clone(), approval.target_id.clone()],
            ));
        } else if approval.target_kind == StepApprovalTargetKind::ExecutedAction
            && !inspections_by_id.contains_key(approval.target_id.as_str())
        {
            if method_ids.contains(approval.target_id.as_str()) {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.approval-wrong-target-type",
                    format!(
                        "approval '{}' target '{}' resolves to an ACTION_METHOD rather than an EXECUTED_ACTION",
                        approval.approval_id, approval.target_id
                    ),
                    vec![approval.approval_id.clone(), approval.target_id.clone()],
                ));
            } else {
                diags.push(StepConfigDiagnostic::new(
                    "configuration.missing-target",
                    format!(
                        "approval '{}' references missing executed action '{}'",
                        approval.approval_id, approval.target_id
                    ),
                    vec![approval.approval_id.clone(), approval.target_id.clone()],
                ));
            }
        }
    }

    // 7. Check risk records: missing owner never expands scope.
    for risk in &record.risk_assessments {
        if risk.owner_id.is_none() {
            diags.push(StepConfigDiagnostic::new(
                "configuration.missing-responsible-role",
                format!(
                    "risk record '{}' (scope {:?} -> '{}') is missing an owner; applicability remains strictly scoped",
                    risk.risk_id, risk.scope_kind, risk.target_id
                ),
                vec![risk.risk_id.clone(), risk.target_id.clone()],
            ));
        }
        if risk.scope_kind == StepRiskScopeKind::Formation
            && !formation_keys.is_empty()
            && !formation_keys.contains(risk.target_id.as_str())
            && !revision_ids.contains(risk.target_id.as_str())
        {
            diags.push(StepConfigDiagnostic::new(
                "configuration.risk-scope-violation",
                format!(
                    "risk record '{}' targets unknown formation '{}'",
                    risk.risk_id, risk.target_id
                ),
                vec![risk.risk_id.clone(), risk.target_id.clone()],
            ));
        }
    }

    diags.sort();
    diags.dedup();
    diags
}

#[cfg(test)]
mod tests {
    use super::sha256_hex;

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
