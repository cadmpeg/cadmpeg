// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::parameter::DesignParameter;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::Tolerances;

use super::{driver, of_assembly};
use crate::assembly::{read, Assembly, Constraint};

fn assembly(half: &str, value: &str) -> Assembly {
    let text = format!(
        "DATA;\
         #1=DESIGNASSEMBLY($,(),$,$,$,$,$,$,$,$,$,$,$,$,$,$,$,$,$,$,(),(#40,#50,#60),(),(),$,(),$);\
         #2=PARAMETERTABLE((#10));\
         #10=DOUBLEPARAMETER('Gap','',$,'',0,0,'',$,.F.,.F.,.F.,0.75,0);\
         #11=DOUBLEPARAMETER('Half','{half}',$,'',0,0,'{half}',$,.F.,.F.,.F.,{value},0);\
         #12=ANGLEPARAMETER('Turn','',$,'',0,1,'',$,.F.,.F.,.F.,#13,0);\
         #13=ANGLEUV(0.5);\
         #20=OPERATIONTARGETPROXY(#21,#22,0,0,3,0);\
         #21=DESIGNMEMBER();\
         #22=TOPOLOGYSIGNATURE('datum');\
         #40=DESIGNMATING('First',#41);\
         #41=DISTANCEMATEOPERATION((),#20,(#20),.F.,.T.,.F.,.F.,2,.F.,#10,.F.,2,$);\
         #50=DESIGNMATING('Second',#51);\
         #51=DISTANCEMATEOPERATION((),#20,(#20),.F.,.T.,.F.,.F.,2,.F.,#11,.F.,2,$);\
         #60=DESIGNMATING('Third',#61);\
         #61=ANGLEMATEOPERATION((),#20,(#20),.T.,.T.,.F.,.F.,8,.F.,#12,$,2,$);\
         ENDSEC;"
    );
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    read(&crate::part21::parse(&ctx, text.as_bytes()).unwrap()).unwrap()
}

fn root() -> ProductDefinitionId {
    ProductDefinitionId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "model", "product-definition"),
        cadmpeg_ir::identity_key!("root"),
    )
}

fn joint(constraint: &Constraint) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("alibre", "design", "feature"),
        constraint.id,
    )
}

fn project(
    model: &Assembly,
    joint: impl Fn(&Constraint) -> Option<FeatureId>,
) -> (Vec<DesignParameter>, Vec<LossNote>) {
    let mut losses = Vec::new();
    let parameters =
        of_assembly(model, &root(), joint, &Tolerances::default(), &mut losses).unwrap();
    (parameters, losses)
}

#[test]
fn a_repeated_name_without_an_owner_takes_the_record_number() {
    let mut model = assembly("", "0.375");
    model.parameters[1].name = "Gap".to_owned();
    let (parameters, _) = project(&model, |_| None);
    let names: Vec<_> = parameters
        .iter()
        .map(|parameter| parameter.name.as_ref().map(NonBlankString::as_str))
        .collect();
    assert_eq!(names, [Some("Gap"), Some("Gap#11"), Some("Turn")]);
    assert!(parameters.iter().all(|parameter| parameter.owner.is_none()));
    assert!(parameters[1]
        .source_settings
        .contains_key(&cadmpeg_ir::codec_name!("alibre:parameter-name")));
    let (owned, _) = project(&model, |constraint| Some(joint(constraint)));
    assert!(owned
        .iter()
        .all(|parameter| parameter.source_settings.is_empty()));
    model.parameters[2].name = String::new();
    let (blank, _) = project(&model, |constraint| Some(joint(constraint)));
    assert_eq!(
        blank[2].name.as_ref().map(NonBlankString::as_str),
        Some("#12")
    );
}

#[test]
fn a_parameter_of_another_quantity_drives_no_constraint() {
    let mut model = assembly("", "0.375");
    model.parameters[0].kind = crate::units::ParameterKind::Real;
    assert_eq!(driver(&model, &model.constraints[0]), None);
    assert!(driver(&model, &model.constraints[1]).is_some());
}

#[test]
fn a_numbered_name_does_not_collide_with_an_existing_suffixed_name() {
    let mut model = assembly("", "0.375");
    model.parameters[0].name = "D1".to_owned();
    model.parameters[1].name = "D1".to_owned();
    model.parameters[2].name = "D1#11".to_owned();
    let (parameters, _) = project(&model, |_| None);
    let names: Vec<_> = parameters
        .iter()
        .map(|parameter| parameter.name.as_ref().map(NonBlankString::as_str))
        .collect();
    let unique: std::collections::BTreeSet<_> = names.iter().copied().collect();
    assert_eq!(
        unique.len(),
        names.len(),
        "duplicate parameter names emitted: {names:?}"
    );
    assert_eq!(names[2], Some("D1#11"));
}
