//! Inferred host contracts and structural validation.

use lamlet::embed::*;
use std::sync::Arc;

fn check(source: &str) -> Document {
    Engine::new().check(SourceFile::new("contract.lam", source)).unwrap()
}

#[test]
fn contracts_are_self_contained_and_display_inferred_constraints() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<HostContract>();

    let doc = check(
        "$[Import* std]\n\
         $[# {render data} {++ {.prefix data} {.name data}}]\n\
         $[# answer 42]\n",
    );
    let contract = doc.contract("render").unwrap();
    assert_eq!(contract.name(), "render");
    assert_eq!(
        contract.to_string(),
        "render : forall a. a has .name : String, a has .prefix : String => Fn([a], String)"
    );
    let schemes: Vec<String> = contract.scheme().vars().iter().map(|v| format!("{:?}", v.kind)).collect();
    assert_eq!(schemes, ["Forall"]);
    assert_eq!(doc.contract("answer").unwrap().to_string(), "answer : Int");
    let names: Vec<String> = doc.contracts().into_iter().map(|c| c.name().to_string()).collect();
    assert_eq!(names, ["answer", "render"]);
    assert!(doc.contract("absent").is_err());
}

#[test]
fn validates_nested_requirements_and_reports_paths() {
    let doc = check(
        "$[Import* std]\n\
         $[# {render data}\n\
            {++ {.name {head {.members {head {.classes data}}}}} \"!\"}]\n",
    );
    let contract = doc.contract("render").unwrap();
    let good = Value::record(vec![(
        "classes".into(),
        Value::List(List::from_vec(vec![Value::record(vec![(
            "members".into(),
            Value::List(List::from_vec(vec![Value::record(vec![("name".into(), Value::str("A"))])])),
        )])])),
    )]);
    contract.validate(&good).unwrap();

    let bad = Value::record(vec![(
        "classes".into(),
        Value::List(List::from_vec(vec![Value::record(vec![(
            "members".into(),
            Value::List(List::from_vec(vec![Value::record(vec![("name".into(), Value::Int(1))])])),
        )])])),
    )]);
    let error = contract.validate(&bad).unwrap_err();
    assert_eq!(error.path, "value.classes[0].members[0].name");
    assert_eq!(error.expected, "String");
    assert_eq!(error.received, "Int");
    let origin = error.required_by.unwrap();
    assert_eq!(origin.file, "contract.lam");
    assert_eq!(origin.line, 3);
}

#[test]
fn open_records_accept_extra_fields_and_closed_records_do_not() {
    let doc = check(
        "$[Import* std]\n\
         $[# {open data} {.name data}]\n\
         $[# Config [% {Struct {' {Field \"name\" String}}}] ]\n\
         $[# close {: {^ {data} {.name data}} {Fn {' Config} String}}]\n",
    );
    let open = doc.contract("open").unwrap();
    let close = doc.contract("close").unwrap();
    let extra = Value::record(vec![("name".into(), Value::str("A")), ("id".into(), Value::Int(1))]);
    open.validate(&extra).unwrap();
    let err = close.validate(&extra).unwrap_err();
    assert_eq!(err.path, "value.id");
    assert!(err.required_by.is_none());
    assert!(err.message.unwrap().contains("closed record"));
    let err = close.validate(&Value::record(vec![("name".into(), Value::Int(1))])).unwrap_err();
    assert_eq!(err.path, "value.name");
    assert!(err.required_by.is_none());
    close.validate(&Value::record(vec![("name".into(), Value::str("A"))])).unwrap();
    let missing = open.validate(&Value::record(vec![("id".into(), Value::Int(1))])).unwrap_err();
    assert_eq!(missing.path, "value.name");
    assert_eq!(missing.received, "missing");
}

#[test]
fn validates_constraints_and_argument_counts() {
    let doc = check(
        "$[Import* std]\n\
         $[# {addPair a b} {+ a b}]\n",
    );
    let contract = doc.contract("addPair").unwrap();
    contract.validate_args(&[Value::Int(1), Value::Int(2)]).unwrap();
    let bad = contract.validate_args(&[Value::Int(1), Value::str("x")]).unwrap_err();
    assert_eq!(bad.path, "argument[1]");
    assert_eq!(bad.expected, "Num");
    assert_eq!(bad.received, "String");
    let arity = contract.validate_args(&[Value::Int(1)]).unwrap_err();
    assert_eq!(arity.path, "arguments");
    let one = contract.validate(&Value::Int(1)).unwrap_err();
    assert!(one.message.unwrap().contains("validate_args"));
}

#[test]
fn validates_variant_alternatives() {
    let doc = check(
        "$[Import* std]\n\
         $[# {describe v}\n\
            {!case v\n\
              {some x {++ \"some:\" {str x}}}\n\
              {none u \"none\"}}]\n",
    );
    let contract = doc.contract("describe").unwrap();
    assert!(contract.to_string().starts_with("describe : forall a b."));
    contract.validate(&Value::variant("some", Value::Int(2))).unwrap();
    contract.validate(&Value::variant("none", Value::Unit)).unwrap();
    let error = contract.validate(&Value::variant("other", Value::Unit)).unwrap_err();
    assert!(error.message.unwrap().contains("no alternative"));
    assert!(error.expected.contains("<none:"));
}

#[test]
fn validates_recursive_contracts() {
    let source = r#"$[Import* std]
$[Type {Tree a} rollTree unrollTree
  {Variant {' {Field "leaf" Unit}
              {Field "node" {Struct {' {Field "l" Tree} {Field "v" a} {Field "r" Tree}}}}}}]
$[# {size t} {!case {unrollTree t} {leaf u 0} {node n {+ {+ {size {.l n}} 1} {size {.r n}}}}}]
"#;
    let doc = check(source);
    let contract = doc.contract("size").unwrap();
    assert_eq!(contract.to_string(), "size : forall a. Fn([Tree(a)], Int)");
    let leaf = Value::variant("leaf", Value::Unit);
    contract.validate(&leaf).unwrap();
    let node = Value::variant(
        "node",
        Value::record(vec![
            ("l".into(), leaf.clone()),
            ("v".into(), Value::str("x")),
            ("r".into(), leaf.clone()),
        ]),
    );
    contract.validate(&node).unwrap();
    let bad = Value::variant("node", Value::record(vec![("l".into(), leaf.clone())]));
    let error = contract.validate(&bad).unwrap_err();
    assert!(error.path.starts_with("value#node"));
    assert_eq!(error.expected, "Tree(a)");
    assert_eq!(error.received, "missing");
}

#[test]
fn recursive_validation_counts_host_value_nesting() {
    let source = r#"$[Import* std]
$[Type {Tree a} rollTree unrollTree
  {Variant {' {Field "leaf" Unit}
              {Field "node" {Struct {' {Field "l" Tree} {Field "v" a} {Field "r" Tree}}}}}}]
$[# {size t} {!case {unrollTree t} {leaf u 0} {node n {+ {+ {size {.l n}} 1} {size {.r n}}}}}]
"#;
    let doc = check(source);
    let contract = doc.contract("size").unwrap();
    let leaf = Value::variant("leaf", Value::Unit);
    let mut value = leaf.clone();
    for _ in 0..40 {
        value = Value::variant(
            "node",
            Value::record(vec![
                ("l".into(), value),
                ("v".into(), Value::Int(1)),
                ("r".into(), leaf.clone()),
            ]),
        );
    }
    // Host data of this depth is valid: the contract must not count recursive type unfolding as extra nesting.
    contract.validate(&value).unwrap();
}

#[test]
fn field_origins_survive_generalization_and_reuse() {
    let doc = check(
        "$[Import* std]\n\
         $[# {named x} {.name x}]\n\
         $[# {render data} {++ {named data} \"!\"}]\n",
    );
    let contract = doc.contract("render").unwrap();
    assert_eq!(
        contract.to_string(),
        "render : forall a. a has .name : String => Fn([a], String)"
    );
    let error = contract.validate(&Value::record(vec![])).unwrap_err();
    assert_eq!(error.path, "value.name");
    let origin = error.required_by.unwrap();
    assert_eq!(origin.file, "contract.lam");
    assert_eq!(origin.line, 2);
}

#[test]
fn equality_constraints_reject_nested_non_values() {
    let doc = check(
        "$[Import* std]\n\
         $[# {same x} {= x x}]\n\
         $[# {twice x} {* x 2}]\n",
    );
    let contract = doc.contract("same").unwrap();
    assert!(contract.to_string().contains("a : Eq"));
    let function = doc.binding("twice").unwrap().value;
    let value = Value::List(List::from_vec(vec![Value::Int(1), function]));
    let error = contract.validate(&value).unwrap_err();
    assert_eq!(error.expected, "Eq");
    assert_eq!(error.received, "List");
}

#[test]
fn numeric_and_float_contracts_reject_non_finite_floats() {
    let doc = check(
        "$[Import* std]\n\
         $[# {double x} {+ x x}]\n\
         $[# ratio 3.0]\n",
    );
    let double = doc.contract("double").unwrap();
    assert!(double.to_string().contains("Num"));
    let error = double.validate(&Value::Float(f64::NAN)).unwrap_err();
    assert_eq!(error.expected, "Num");
    assert!(error.message.unwrap().contains("finite"));
    assert!(doc.contract("ratio").unwrap().validate(&Value::Float(f64::INFINITY)).is_err());
}

#[test]
fn recursive_unfolding_without_progress_is_rejected() {
    let doc = check(
        "$[Import* std]\n\
         $[Type {Id a} rollId unrollId a]\n\
         $[Type Loop rollLoop unrollLoop {Id Loop}]\n",
    );
    let contract = doc.contract("unrollLoop").unwrap();
    let error = contract.validate(&Value::Unit).unwrap_err();
    assert!(error.message.unwrap().contains("unfolds without consuming a value"));
}

#[test]
fn recursive_contracts_retain_resolved_effects() {
    let doc = check(
        "$[Import* std]\n\
         $[Type Thunk rollThunk unrollThunk {Fn {'} Int}]\n\
         $[Native tick {Fn {'} Int} \"test/tick\" Runtime]\n\
         $[# boxed [% {rollThunk tick}]]\n",
    );
    let contract = doc.contract("boxed").unwrap();
    let ContractType::Mu { def, .. } = contract.scheme().ty() else {
        panic!("boxed should have a recursive contract type");
    };
    let ContractType::Fn { effect, .. } = &def.body else {
        panic!("Thunk's body should be a function type");
    };
    assert!(effect.runtime);
}

#[test]
fn recursive_type_definitions_share_their_converted_bodies() {
    let doc = check(
        "$[Import* std]\n\
         $[Type T0 r0 u0 Int]\n\
         $[Type T1 r1 u1 {Struct {' {Field \"l\" T0} {Field \"r\" T0}}}]\n\
         $[Type T2 r2 u2 {Struct {' {Field \"l\" T1} {Field \"r\" T1}}}]\n",
    );
    let contract = doc.contract("r2").unwrap();
    let ContractType::Fn { params, .. } = contract.scheme().ty() else {
        panic!("r2 should be a function");
    };
    let ContractType::Record(fields) = &params[0] else {
        panic!("r2's unfolded parameter should be a record");
    };
    let defs: Vec<&Arc<ContractMu>> = fields
        .iter()
        .filter_map(|(_, ty)| match ty {
            ContractType::Mu { def, .. } => Some(def),
            _ => None,
        })
        .collect();
    assert_eq!(defs.len(), 2);
    assert!(Arc::ptr_eq(defs[0], defs[1]), "the two T1 references must share one converted definition");

    let r1 = doc.contract("r1").unwrap();
    let ContractType::Fn { ret, .. } = r1.scheme().ty() else {
        panic!("r1 should be a function");
    };
    let ContractType::Mu { def, .. } = &**ret else {
        panic!("r1 should return T1");
    };
    assert!(Arc::ptr_eq(defs[0], def), "contracts for different bindings must share recursive definitions");
}

#[test]
fn data_and_equality_walkers_enforce_value_depth() {
    let doc = check(
        "$[Import* std]\n\
         $[# {same x} {= x x}]\n\
         $[# useData {: {^ {data} data} {Fn {' Data} Data}}]\n",
    );
    let mut deep = Value::Unit;
    for _ in 0..110 {
        deep = Value::List(List::from_vec(vec![deep]));
    }
    let same_error = doc.contract("same").unwrap().validate(&deep).unwrap_err();
    assert!(same_error.message.unwrap().contains("nested deeper"));
    let data_error = doc.contract("useData").unwrap().validate(&deep).unwrap_err();
    assert!(data_error.message.unwrap().contains("nested deeper"));
}

#[test]
fn finite_nested_recursive_type_instantiations_validate() {
    let doc = check(
        "$[Import* std]\n\
         $[Type {Id a} rollId unrollId a]\n\
         $[# {f x} {+ 1 {unrollId {unrollId x}}}]
",
    );
    let contract = doc.contract("f").unwrap();
    assert!(contract.to_string().contains("Id(Id(Int))"));
    contract.validate(&Value::Int(3)).unwrap();
}

#[test]
fn handler_records_require_callable_fields() {
    let doc = check(
        "$[Import* std]\n\
         $[# {f v h} {match v h}]\n\
         $[# {inc x} {+ x 1}]\n",
    );
    let contract = doc.contract("f").unwrap();
    let variant = Value::variant("a", Value::Int(3));
    let bad = Value::record(vec![("a".into(), Value::Int(4))]);
    let error = contract.validate_args(&[variant.clone(), bad]).unwrap_err();
    assert_eq!(error.path, "argument[1].a");
    assert_eq!(error.expected, "a handler function");
    assert_eq!(error.received, "Int");
    assert!(error.message.unwrap().contains("callable"));

    let handler = doc.binding("inc").unwrap().value;
    let good = Value::record(vec![("a".into(), handler)]);
    contract.validate_args(&[variant, good]).unwrap();
}

#[test]
fn function_typed_positions_accept_any_callable() {
    let doc = check(
        "$[Import* std]\n\
         $[# {apply f} {f 1}]\n\
         $[# {inc x} {+ x 1}]\n",
    );
    let contract = doc.contract("apply").unwrap();
    let handler = doc.binding("inc").unwrap().value;
    contract.validate(&handler).unwrap();
    let error = contract.validate(&Value::Int(1)).unwrap_err();
    assert_eq!(error.expected, "Fn([Int], a)");
    assert_eq!(error.received, "Int");
    assert!(error.message.unwrap().contains("callable"));
}

#[test]
fn handler_records_must_cover_closed_variant_alternatives() {
    let doc = check(
        "$[Import* std]\n\
         $[# {f v h} {match {: v {Variant {' {Field \"a\" Int}}}} h}]\n\
         $[# {inc x} {+ x 1}]\n",
    );
    let contract = doc.contract("f").unwrap();
    let variant = Value::variant("a", Value::Int(3));
    let empty = Value::record(vec![]);
    let error = contract.validate_args(&[variant.clone(), empty]).unwrap_err();
    assert_eq!(error.path, "argument[1].a");
    assert_eq!(error.expected, "a handler function");
    assert_eq!(error.received, "missing");

    let inc = doc.binding("inc").unwrap().value;
    let handler = Value::record(vec![("a".into(), inc.clone())]);
    contract.validate_args(&[variant.clone(), handler]).unwrap();
    let extra = Value::record(vec![("a".into(), inc.clone()), ("b".into(), inc)]);
    let error = contract.validate_args(&[variant, extra]).unwrap_err();
    assert_eq!(error.path, "argument[1].b");
}

#[test]
fn partial_handler_records_may_omit_known_alternatives() {
    let doc = check(
        "$[Import* std]\n\
         $[# {f v h d} {matchElse {: v {Variant {' {Field \"a\" Int}}}} h d}]\n\
         $[# {inc x} {+ x 1}]\n",
    );
    let contract = doc.contract("f").unwrap();
    let variant = Value::variant("a", Value::Int(3));
    let empty = Value::record(vec![]);
    let default = doc.binding("inc").unwrap().value;
    contract.validate_args(&[variant, empty, default]).unwrap();
}
