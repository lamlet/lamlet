//! Inferred host contracts and structural validation.

use lamlet::embed::*;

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
        "render : ∀a. a has .name : String, a has .prefix : String ⇒ Fn([a], String)"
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
    assert!(contract.to_string().starts_with("describe : ∀a b."));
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
    assert_eq!(contract.to_string(), "size : ∀a. Fn([Tree(a)], Int)");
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
        "render : ∀a. a has .name : String ⇒ Fn([a], String)"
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
