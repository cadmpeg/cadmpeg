// SPDX-License-Identifier: Apache-2.0
//! eDrawings dialect identity: which registry row a package is, and how it
//! was admitted.
//!
//! The discriminant is the stream version that the `eModel` comment line
//! declares (docs/formats/edrawings.md section 2). [`classify`] pins one
//! registry row per known version. A version outside the table is
//! `edrawings:unknown`, and its stream is walked with the rules of
//! `edrawings:hsf-19-10` (open item EDR-04). An `eModel` member whose comment
//! line does not read is `edrawings:unknown` without rules. Both are charged
//! [`EdrawingsLossCode::SourceDialectUnverified`].

use cadmpeg_core::dialect::{self, DialectMatch};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::EdrawingsLossCode;
use crate::stream::StreamVersion;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    EDRAWINGS_HSF_18_00, EDRAWINGS_HSF_19_00, EDRAWINGS_HSF_19_10, EDRAWINGS_UNKNOWN,
};

/// Key of the stream version in [`DialectMatch::declared`].
const DECLARED_HSF_VERSION: &str = "hsf_version";
/// The stream version of `edrawings:hsf-19-10`.
const VERSION_19_10: &str = "19.10";

/// The version of `edrawings:hsf-18-00`.
const VERSION_18_00: &str = "18.00";
/// The version of `edrawings:hsf-19-00`.
const VERSION_19_00: &str = "19.00";

/// The record rules a stream is walked with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Grammar {
    /// Streams re-saved by the eDrawings viewer (`edrawings:hsf-19-10`).
    Resaved,
    /// Streams written directly by `SolidWorks` (`edrawings:hsf-18-00`). The
    /// version, and not the writer, selects the rules (open item EDR-10).
    SolidWorks,
    /// Streams written by `SolidWorks` with version 19.00
    /// (`edrawings:hsf-19-00`): the layout and tree of `SolidWorks`, the
    /// image object header of `Resaved`.
    SolidWorksLate,
}

impl Grammar {
    /// Whether the header block, the `V` forms, the texture record `t`, and
    /// the bare line style run follow the `SolidWorks` layout.
    pub(crate) const fn solidworks_layout(self) -> bool {
        matches!(self, Self::SolidWorks | Self::SolidWorksLate)
    }

    /// Whether an image object has the one byte header.
    pub(crate) const fn short_image_header(self) -> bool {
        matches!(self, Self::SolidWorks)
    }
}

/// The registry row of a package and the record rules of its stream.
pub(crate) struct Classification {
    /// The row, and how the package was admitted.
    pub(crate) matched: DialectMatch,
    /// The record rules of the stream.
    pub(crate) grammar: Grammar,
    /// The loss of a package whose version no row declares.
    pub(crate) loss: Option<LossNote>,
}

/// Classifies a package from the stream version of its `eModel` member, when
/// the comment line read. The single construction path for a
/// [`DialectMatch`] in this codec.
pub(crate) fn classify(version: Option<&StreamVersion>) -> Classification {
    let Some(version) = version else {
        return Classification {
            matched: DialectMatch::residual(EDRAWINGS_UNKNOWN),
            grammar: Grammar::Resaved,
            loss: Some(EdrawingsLossCode::SourceDialectUnverified.note(
                "the eModel member declares no readable stream version; the package was read \
                 without a declared stream grammar",
            )),
        };
    };
    let known = match version.text() {
        VERSION_19_10 => Some((EDRAWINGS_HSF_19_10, Grammar::Resaved)),
        VERSION_18_00 => Some((EDRAWINGS_HSF_18_00, Grammar::SolidWorks)),
        VERSION_19_00 => Some((EDRAWINGS_HSF_19_00, Grammar::SolidWorksLate)),
        _ => None,
    };
    let (matched, grammar, loss) = match known {
        Some((row, grammar)) => (DialectMatch::admitted(row), grammar, None),
        None => (
            DialectMatch::unverified(
                EDRAWINGS_UNKNOWN,
                dialect::Grammar::of(&EDRAWINGS_HSF_19_10),
            ),
            Grammar::Resaved,
            Some(EdrawingsLossCode::SourceDialectUnverified.note(format!(
                "the eModel member declares the unknown stream version {}; its stream is read \
                 with the rules of version {VERSION_19_10}",
                version.text()
            ))),
        ),
    };
    Classification {
        matched: matched.with_declared_entry(
            cadmpeg_core::nonblank_const!(DECLARED_HSF_VERSION),
            version.text(),
        ),
        grammar,
        loss,
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::dialect::{Admission, DialectId};

    use super::registry_ids::{
        EDRAWINGS_HSF_18_00, EDRAWINGS_HSF_19_00, EDRAWINGS_HSF_19_10, EDRAWINGS_UNKNOWN,
    };
    use super::{classify, Grammar};
    use crate::loss::EdrawingsLossCode;
    use crate::stream::read_wrapper;
    use crate::test_support::emodel_with;

    fn version(text: &str) -> crate::stream::StreamVersion {
        let member = emodel_with(text, &[], &[], &[]);
        read_wrapper(View::over_retained(&member)).unwrap().version
    }

    /// Asserts that `text` is admitted without loss as `dialect` under its
    /// declared version, and returns the grammar that reads it.
    #[track_caller]
    fn admitted(text: &str, dialect: &DialectId) -> Grammar {
        let version = version(text);
        let classification = classify(Some(&version));
        assert!(classification.loss.is_none(), "version {text}");
        let matched = classification.matched;
        assert_eq!(matched.dialect(), dialect);
        assert_eq!(matched.admission(), &Admission::Admitted);
        assert_eq!(matched.declared().values().collect::<Vec<_>>(), [text]);
        classification.grammar
    }

    #[test]
    fn the_observed_version_is_admitted_with_its_declared_version() {
        admitted("19.10", &EDRAWINGS_HSF_19_10);
    }

    #[test]
    fn the_solidworks_version_is_admitted_with_its_grammar() {
        let grammar = admitted("18.00", &EDRAWINGS_HSF_18_00);
        assert_eq!(grammar, Grammar::SolidWorks);
    }

    #[test]
    fn the_late_solidworks_version_is_admitted_with_its_grammar() {
        let grammar = admitted("19.00", &EDRAWINGS_HSF_19_00);
        assert_eq!(grammar, Grammar::SolidWorksLate);
    }

    #[test]
    fn another_version_or_no_version_is_unknown_and_charged() {
        let other = version("20.00");
        let borrowed = Admission::Unverified {
            using: cadmpeg_core::dialect::Grammar::of(&EDRAWINGS_HSF_19_10),
        };
        for (version, admission, text) in [
            (Some(&other), borrowed, "with the rules of version 19.10"),
            (
                None,
                Admission::Residual,
                "without a declared stream grammar",
            ),
        ] {
            let classification = classify(version);
            let loss = classification.loss.expect("an unknown version is charged");
            assert_eq!(loss.code, EdrawingsLossCode::SourceDialectUnverified.kind());
            assert!(loss.message.ends_with(text), "{}", loss.message);
            assert_eq!(classification.matched.dialect(), &EDRAWINGS_UNKNOWN);
            assert_eq!(classification.matched.admission(), &admission);
        }
    }
}
