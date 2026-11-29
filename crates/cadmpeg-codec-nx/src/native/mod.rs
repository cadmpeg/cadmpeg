// SPDX-License-Identifier: Apache-2.0
//! Typed Siemens NX object-model records retained in the native namespace.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::UnknownRecord;
use cadmpeg_ir::AnnotationBuilder;

use crate::decode::Scan;

pub(crate) use attach::expressions::expression_parameter_id;

pub(crate) mod assembly_placement;
mod attach;
pub(crate) mod catalogue;
pub(crate) mod display_jt;
mod features;
pub(crate) mod hex;
pub(crate) mod history;
pub(crate) mod model;
pub(crate) mod om;
pub(crate) mod parasolid;
pub(crate) mod rmfastload_storage;
pub(crate) mod segments;
pub(crate) mod structure;
pub(crate) mod substrate;
pub(crate) mod toggle;

/// One operation's consumption of one expression.
pub(crate) struct StatedParameterUse {
    /// Identity of the `feature_parameter_uses` row.
    pub(crate) id: String,
    /// Feature identity of the consuming operation.
    pub(crate) consumer: String,
    /// Expression record the use names.
    pub(crate) expression: String,
}

/// The parameter uses of `namespace`. Each consumer is the feature identity
/// of the use's operation.
pub(crate) fn stated_parameter_uses(
    namespace: &cadmpeg_ir::native::NativeNamespace,
) -> Result<Vec<StatedParameterUse>, cadmpeg_ir::native::NativeConvertError> {
    Ok(namespace
        .arena_as::<features::FeatureParameterUse>("feature_parameter_uses")?
        .into_iter()
        .map(|parameter_use| StatedParameterUse {
            consumer: attach::feature_projection::parameter_consumer_identity(
                &parameter_use.operation_label,
            ),
            id: parameter_use.id,
            expression: parameter_use.expression,
        })
        .collect())
}

/// Availability of typed native records during container retention.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TypedNative {
    /// Typed native extraction is available.
    Available,
    /// Only container records are retained.
    ContainerOnly,
}

/// Attach a pre-extracted [`crate::native::model::NativeModel`] to `ir`: annotations, namespace arenas,
/// and semantic islands. Build the model with [`crate::native::model::NativeModel::extract`].
pub(crate) fn attach_annotations(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    model: &crate::native::model::NativeModel,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<cadmpeg_ir::unknown::part::GivenUpPart>, CodecError> {
    attach::attach(ctx, ir, model, scan, annotations, unknowns, losses)
}

/// Preserve container-layer records without extracting typed native entities.
pub(crate) fn attach_container_layer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    scan: &Scan,
    annotations: &mut AnnotationBuilder,
    unknowns: &mut Vec<UnknownRecord>,
    typed_native: TypedNative,
) -> Result<(), CodecError> {
    attach::attach_container_layer(ctx, ir, scan, annotations, unknowns, typed_native)
}

/// Admit construction target byte contracts and complete surface allocations.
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
    for record in namespace
        .arena_iter_as_for_decode::<features::named_target::FeatureConstructionNamedTarget>(
            ctx,
            "feature_construction_named_targets",
        )
    {
        record?.validate_links(namespace)?;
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

/// Failure injection into [`attach_annotations`] for decode tests.
#[cfg(test)]
pub(crate) mod attach_failure {
    use cadmpeg_core::CodecError;
    use std::cell::Cell;

    /// Where the injected failure occurs.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum Point {
        /// Before attachment writes anything.
        Entry,
        /// After attachment has written everything.
        Exit,
    }

    /// An injected failure: where it occurs and the error it returns.
    type Injection = (Point, fn() -> CodecError);

    std::thread_local! {
        static INJECTED: Cell<Option<Injection>> = const { Cell::new(None) };
    }

    /// Clears the injected failure when dropped.
    pub(crate) struct Injected(());

    impl Drop for Injected {
        fn drop(&mut self) {
            INJECTED.set(None);
        }
    }

    /// Fail attachment on this thread at `point` while the guard lives.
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
