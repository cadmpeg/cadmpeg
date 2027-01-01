// SPDX-License-Identifier: Apache-2.0
//! `.pvz` dialect identity: which registry row a package is, and how it was
//! admitted.
//!
//! The discriminant is the generation that the package's one `.pvs`
//! structure member declares: by its binary signature, or by the `version`
//! attribute of its XML root. [`id`] pins one registry row per
//! [`Generation`], and the match is exhaustive, so a new generation cannot be
//! added without a row. A structure member that declares no known generation
//! is `pvz:unknown`, charged [`PvzLossCode::SourceDialectUnverified`]: another
//! four-digit declaration is read with the `0305` grammar, and a member without
//! one is admitted on the residual path.
//!
//! The `.ol` signature is a property of each geometry member, not of the
//! package. Inspection reports it per member.

use cadmpeg_core::decode::View;
use cadmpeg_core::dialect::{DialectId, DialectMatch, Grammar};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::PvzLossCode;
use crate::pvs::{self, Form, Generation};

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    PVZ_PVS_0301, PVZ_PVS_0302, PVZ_PVS_0303, PVZ_PVS_0304, PVZ_PVS_0305, PVZ_UNKNOWN,
};

const DECLARED_PVS_SIGNATURE: &str = "pvs_signature";
const DECLARED_PVS_XML_VERSION: &str = "pvs_xml_version";

const fn id(generation: Generation) -> DialectId {
    match generation {
        Generation::Pvs0301 => PVZ_PVS_0301,
        Generation::Pvs0302 => PVZ_PVS_0302,
        Generation::Pvs0303 => PVZ_PVS_0303,
        Generation::Pvs0304 => PVZ_PVS_0304,
        Generation::Pvs0305 => PVZ_PVS_0305,
    }
}

fn declared_key(form: Form) -> NonBlankString {
    match form {
        Form::Binary => cadmpeg_core::nonblank_const!(DECLARED_PVS_SIGNATURE),
        Form::Xml => cadmpeg_core::nonblank_const!(DECLARED_PVS_XML_VERSION),
    }
}

pub(crate) fn classify(structure: View<'_>) -> (DialectMatch, Option<LossNote>) {
    let Some(declared) = pvs::declared(structure) else {
        if let Some((form, text)) = pvs::unknown_declaration(structure) {
            let matched =
                DialectMatch::unverified(PVZ_UNKNOWN, Grammar::of(&id(Generation::Pvs0305)))
                    .with_declared_entry(declared_key(form), text);
            return (
                matched,
                Some(PvzLossCode::SourceDialectUnverified.note(format!(
                    "the .pvs structure member declares {text}; it was read with the PVS0305 \
                     grammar"
                ))),
            );
        }
        return (
            DialectMatch::residual(PVZ_UNKNOWN),
            Some(PvzLossCode::SourceDialectUnverified.note(
                "the .pvs structure member declares no known signature or XML version; the \
                 package was read without a declared structure grammar",
            )),
        );
    };
    let matched = DialectMatch::admitted(id(declared.generation))
        .with_declared_entry(declared_key(declared.form), declared.text());
    (matched, None)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::dialect::Admission;

    use super::classify;
    use super::registry_ids::{
        PVZ_PVS_0301, PVZ_PVS_0302, PVZ_PVS_0303, PVZ_PVS_0304, PVZ_PVS_0305,
    };

    #[test]
    fn known_xml_versions_are_admitted_with_their_declared_version() {
        for (dialect, version) in [
            (PVZ_PVS_0301, "0301"),
            (PVZ_PVS_0302, "0302"),
            (PVZ_PVS_0303, "0303"),
            (PVZ_PVS_0304, "0304"),
            (PVZ_PVS_0305, "0305"),
        ] {
            let member = format!("<PV_FILE type=\"PVS\" version=\"{version}\"></PV_FILE>");
            let (matched, loss) = classify(View::over_retained(member.as_bytes()));
            assert!(loss.is_none());
            assert_eq!(matched.dialect(), &dialect);
            assert_eq!(matched.admission(), &Admission::Admitted);
            assert_eq!(
                matched
                    .declared()
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect::<Vec<_>>(),
                [("pvs_xml_version", version)]
            );
        }
    }

    #[test]
    fn a_later_signature_is_read_unverified_with_the_latest_grammar() {
        for (member, key, declared) in [
            (&b"PV-PVS0306\0body"[..], "pvs_signature", "PV-PVS0306"),
            (
                b"<PV_FILE type=\"PVS\" version=\"0306\"></PV_FILE>",
                "pvs_xml_version",
                "0306",
            ),
        ] {
            let (matched, loss) = classify(View::over_retained(member));
            assert!(loss.is_some());
            assert!(matches!(matched.admission(), Admission::Unverified { .. }));
            assert_eq!(
                matched
                    .declared()
                    .iter()
                    .map(|(key, value)| (key.as_str(), value.as_str()))
                    .collect::<Vec<_>>(),
                [(key, declared)]
            );
        }
    }
}
