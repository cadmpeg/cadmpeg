// SPDX-License-Identifier: Apache-2.0
//! Typed Siemens NX object-model records retained in the native namespace.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::native::unknown::UnknownRecord;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::AnnotationBuilder;

use crate::scan::Scan;

mod assembly_children;
pub(crate) use attach::expressions::expression_parameter_id;

pub(crate) mod assembly_placement;
mod attach;
pub(crate) mod catalogue;
pub(crate) mod display_jt;
pub(crate) mod features;
pub(crate) mod hex;
pub(crate) mod history;
pub(crate) mod main_line;
pub(crate) mod model;
pub(crate) mod om;
pub(crate) mod operation;
pub(crate) mod parasolid;
pub(crate) mod part_occurrences;
mod placed_parts;
pub(crate) mod rmfastload_storage;
pub(crate) mod segments;
pub(crate) mod structure;
pub(crate) mod substrate;
pub(crate) mod toggle;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypedNative {
    Available,
    ContainerOnly,
}

pub(crate) fn attach_annotations(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &mut CadIr,
    (model, scan): (&crate::native::model::NativeModel, &Scan),
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<
    (
        operation::History,
        Vec<cadmpeg_ir::unknown::part::GivenUpPart>,
    ),
    CodecError,
> {
    attach::attach(ctx, token, ir, (model, scan), annotations, unknowns, losses)
}

pub(crate) use attach::attach_container_layer;

pub(super) struct Utf16CodeUnits<'a>(pub(super) &'a str);

impl serde::Serialize for Utf16CodeUnits<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeSeq;
        let mut sequence = serializer.serialize_seq(Some(self.0.encode_utf16().count()))?;
        for unit in self.0.encode_utf16() {
            sequence.serialize_element(&unit)?;
        }
        sequence.end()
    }
}

/// Zero-sized marker asserting a constant `u8` field on wire round-trips.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ConstU8<const V: u8>;

impl<const V: u8> serde::Serialize for ConstU8<V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(V)
    }
}

impl<'de, const V: u8> serde::Deserialize<'de> for ConstU8<V> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        cadmpeg_core::absent_key::deserialize_admitted(deserializer, |value: u8| {
            (value == V)
                .then_some(Self)
                .ok_or_else(|| format!("expected constant marker {V}, got {value}"))
        })
    }
}

pub(crate) fn admit_construction_records(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
) -> Result<(), cadmpeg_ir::native::NativeConvertError> {
    for record in namespace
        .arena_iter_as_for_decode::<features::operation_record::FeatureOperationRecord>(
            ctx,
            "feature_operation_records",
        )
    {
        record?;
    }
    let named_targets = namespace
        .arena_iter_as_for_decode::<features::named_target::FeatureConstructionNamedTarget>(
            ctx,
            "feature_construction_named_targets",
        )
        .collect::<Result<Vec<_>, _>>()?;
    if !named_targets.is_empty() {
        let index = features::named_target::NamedTargetIndex::new(namespace)?;
        for record in named_targets {
            record.validate_links(&index)?;
        }
    }
    for record in namespace
        .arena_iter_as_for_decode::<features::swp104_branch::FeatureSwp104LeadingBranch>(
            ctx,
            "feature_swp104_leading_branches",
        )
    {
        record?;
    }
    for record in namespace
        .arena_iter_as_for_decode::<features::enlarge::FeatureEnlargeConstructionEnvelope>(
            ctx,
            "feature_enlarge_construction_envelopes",
        )
    {
        record?;
    }
    for record in namespace
        .arena_iter_as_for_decode::<features::extract_face::FeatureExtractFaceConstructionEnvelope>(
            ctx,
            "feature_extract_face_construction_envelopes",
        )
    {
        record?;
    }
    for record in namespace.arena_iter_as_for_decode::<features::holes::FeatureSymbolicThread>(
        ctx,
        "feature_symbolic_threads",
    ) {
        record?;
    }
    for arena in [
        "feature_operation_body_writes",
        "feature_unlabeled_operation_body_writes",
    ] {
        for record in
            namespace.arena_iter_as_for_decode::<features::FeatureOperationBodyWrite>(ctx, arena)
        {
            record?;
        }
    }
    features::surface_allocation::admit_surface_allocations(ctx, namespace)
}

pub(crate) fn admit_deltas_records(
    ctx: &DecodeContext<'_>,
    namespace: &cadmpeg_ir::native::NativeNamespace,
    source: Option<&cadmpeg_ir::SourceFidelity>,
) -> Result<Vec<cadmpeg_ir::report::check::Finding>, cadmpeg_ir::native::NativeConvertError> {
    parasolid::deltas_instance::admit(ctx, namespace)?;
    parasolid::deltas_metadata::admit(ctx, namespace)?;
    parasolid::deltas_source::verify(ctx, namespace, source)
}

#[cfg(test)]
pub(crate) mod attach_failure {
    use cadmpeg_core::CodecError;
    use std::cell::Cell;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Point {
        Entry,
        Exit,
    }

    type Injection = (Point, fn() -> CodecError);

    std::thread_local! {
        static INJECTED: Cell<Option<Injection>> = const { Cell::new(None) };
    }

    pub(crate) struct Injected(());

    impl Drop for Injected {
        fn drop(&mut self) {
            INJECTED.set(None);
        }
    }

    pub(crate) fn inject(point: Point, error: fn() -> CodecError) -> Injected {
        INJECTED.set(Some((point, error)));
        Injected(())
    }

    pub(super) fn check(point: Point) -> Result<(), CodecError> {
        match INJECTED.get() {
            Some((injected, error)) if injected == point => Err(error()),
            _ => Ok(()),
        }
    }
}
