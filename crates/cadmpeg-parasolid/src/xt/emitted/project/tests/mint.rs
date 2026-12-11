// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the policy-driven identity mint.

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::Identity;

use crate::xmt::NonNullXmt;
use crate::xt::emitted::project::mint;
use crate::xt::identity::{
    ParasolidAnnotationProfile, ParasolidIdentityProfile, XtIdScope, XtIdentityKind, XtProfiles,
    XtScopeRole,
};
use crate::xt::policy::{EmittedProjectionHost, IdentityCandidate, XtKeySources, XtProjectionSite};

const PARASOLID: ParasolidIdentityProfile<'static> = ParasolidIdentityProfile::new("nx");

fn policy() -> crate::xt::policy::ParasolidProjectionPolicy<'static> {
    crate::xt::policy::ParasolidProjectionPolicy::new(XtProfiles::new(
        &PARASOLID,
        &ParasolidAnnotationProfile,
    ))
}

fn xmt(value: u32) -> NonNullXmt {
    NonNullXmt::try_from(value).expect("a non-null xmt")
}

#[test]
fn the_default_policy_mints_the_record_attr_key() {
    let candidate = IdentityCandidate {
        node: Some(xmt(7)),
        ordinal: 3,
        ..IdentityCandidate::default()
    };
    let id = mint::<Identity>(
        &policy(),
        XtScopeRole::Stream(0),
        XtIdentityKind::Face,
        XtProjectionSite::Face,
        &candidate,
    )
    .expect("the record attr admits");
    assert_eq!(id.as_str(), "nx:s0:face#7");
}

#[test]
fn the_default_policy_mints_the_ordinal_key_where_the_site_states_it() {
    let candidate = IdentityCandidate {
        node: Some(xmt(7)),
        ordinal: 3,
        ..IdentityCandidate::default()
    };
    let id = mint::<Identity>(
        &policy(),
        XtScopeRole::Derived,
        XtIdentityKind::Face,
        XtProjectionSite::RetainedStream,
        &candidate,
    )
    .expect("the ordinal admits");
    assert_eq!(id.as_str(), "nx:derived:face#3");
}

struct OwnerPolicy;

impl EmittedProjectionHost for OwnerPolicy {
    fn profiles(&self) -> XtProfiles<'_> {
        XtProfiles::new(&PARASOLID, &ParasolidAnnotationProfile)
    }

    fn identity_key(
        &self,
        _site: XtProjectionSite,
        _candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        XtKeySources::OwnerAttr
    }

    fn identity_tail(&self, _site: XtProjectionSite, site_key: Option<&str>) -> Option<String> {
        site_key.map(|key| format!("@{key}"))
    }
}

#[test]
fn a_policy_state_of_the_owner_attr_reads_the_owner_xmt_and_the_site_tail() {
    let candidate = IdentityCandidate {
        owner: Some(xmt(9)),
        site_key: Some("7"),
        ..IdentityCandidate::default()
    };
    let id = mint::<Identity>(
        &OwnerPolicy,
        XtScopeRole::Stream(0),
        XtIdentityKind::Surface,
        XtProjectionSite::Surface,
        &candidate,
    )
    .expect("the owner attr admits");
    assert_eq!(id.as_str(), "nx:s0:surf#9@7");
}

struct HostPolicy;

impl EmittedProjectionHost for HostPolicy {
    fn profiles(&self) -> XtProfiles<'_> {
        XtProfiles::new(&PARASOLID, &ParasolidAnnotationProfile)
    }

    fn identity_scope(&self, _role: XtScopeRole) -> Result<XtIdScope, CodecError> {
        XtIdScope::new("sldprt", "brep")
    }

    fn identity_kind(&self, _kind: XtIdentityKind) -> &'static str {
        "00_0e"
    }

    fn identity_tail(&self, _site: XtProjectionSite, site_key: Option<&str>) -> Option<String> {
        site_key.map(|key| format!("@{key}"))
    }
}

#[test]
fn a_host_scope_mints_the_host_identity_text() {
    let candidate = IdentityCandidate {
        node: Some(xmt(7)),
        site_key: Some("3"),
        ..IdentityCandidate::default()
    };
    let id = mint::<Identity>(
        &HostPolicy,
        XtScopeRole::Stream(0),
        XtIdentityKind::Face,
        XtProjectionSite::Face,
        &candidate,
    )
    .expect("the host scope admits");
    assert_eq!(id.as_str(), "sldprt:brep:00_0e#7@3");
}

#[test]
fn a_site_without_its_stated_candidate_refuses_the_mint() {
    let candidate = IdentityCandidate::default();
    let error = mint::<Identity>(
        &policy(),
        XtScopeRole::Stream(0),
        XtIdentityKind::Face,
        XtProjectionSite::Face,
        &candidate,
    )
    .expect_err("no node states no key");
    assert!(matches!(error, CodecError::Malformed(_)));
}

struct CompositePolicy;

impl EmittedProjectionHost for CompositePolicy {
    fn profiles(&self) -> XtProfiles<'_> {
        XtProfiles::new(&PARASOLID, &ParasolidAnnotationProfile)
    }

    fn identity_key(
        &self,
        _site: XtProjectionSite,
        _candidate: &IdentityCandidate<'_>,
    ) -> XtKeySources {
        XtKeySources::Composite
    }
}

#[test]
fn a_composite_key_site_mints_the_supplied_composite_key() {
    let id = mint::<Identity>(
        &CompositePolicy,
        XtScopeRole::Stream(0),
        XtIdentityKind::Face,
        XtProjectionSite::Face,
        &IdentityCandidate {
            composite: Some("composite-31"),
            ..IdentityCandidate::default()
        },
    )
    .expect("the composite key admits");
    assert_eq!(id.as_str(), "nx:s0:face#composite-31");
}

#[test]
fn a_composite_key_site_without_a_composite_key_refuses_the_mint() {
    let error = mint::<Identity>(
        &CompositePolicy,
        XtScopeRole::Stream(0),
        XtIdentityKind::Face,
        XtProjectionSite::Face,
        &IdentityCandidate::default(),
    )
    .expect_err("no composite key states no key");
    assert!(matches!(error, CodecError::Malformed(_)));
}
