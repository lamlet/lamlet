//! Native contracts declared in Lamlet and implementations supplied by a backend without metadata.

use lamlet::embed::*;
use lamlet::syntax::Availability;
use std::rc::Rc;

fn double_engine(version: &str) -> Engine {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.impl/double", version, vec![], |_, args| {
            match &args[0] {
                Value::Int(n) => n
                    .checked_mul(2)
                    .map(Value::Int)
                    .ok_or_else(|| "Int overflow".into()),
                _ => Err("bad args".into()),
            }
        })
        .unwrap();
    engine
}

const DOUBLE_DOC: &str = r#"$[Import* std]
$[Native double {Fn {' Int} Int} "host.impl/double" Runtime]
$[# {twice x} {+ {double x} {double x}}]
"#;

#[test]
fn implementation_only_uses_the_declaration_as_contract() {
    let engine = double_engine("1");
    let doc = engine
        .check(SourceFile::new("double.lam", DOUBLE_DOC))
        .unwrap();
    let mut instance = engine.instance(&doc).unwrap();
    assert_eq!(
        instance
            .call_typed::<_, i64>(&doc.binding("twice").unwrap(), (21,))
            .unwrap(),
        84
    );
}

#[test]
fn require_linked_checks_for_an_implementation() {
    let src = r#"$[Import* std]
$[Native double {Fn {' Int} Int} "host.impl/double" Runtime]
$[# twice {^ {x} {+ {double x} {double x}}}]
"#;
    let mut missing = Engine::new();
    missing.options_mut().require_linked = true;
    let err = missing
        .check(SourceFile::new("double.lam", src))
        .expect_err("missing implementation");
    assert!(err.to_string().contains("is not registered"), "{}", err);

    let mut present = double_engine("1");
    present.options_mut().require_linked = true;
    let doc = present.check(SourceFile::new("double.lam", src)).unwrap();
    assert!(doc.binding("twice").is_ok());
}

#[test]
fn interface_checking_accepts_declarations_without_implementations() {
    let engine = Engine::new();
    let doc = engine
        .check_interface(SourceFile::new("double.lam", DOUBLE_DOC))
        .unwrap();
    assert!(doc.binding("twice").is_ok());
    assert!(engine.instance(&doc).is_err());
}

#[test]
fn the_same_api_id_cannot_have_two_contracts() {
    let engine = double_engine("1");
    let src = r#"$[Import* std]
$[Native a {Fn {' Int} Int} "host.impl/double" Runtime]
$[Native b {Fn {'} Int} "host.impl/double" Runtime]
"#;
    let err = engine
        .check(SourceFile::new("clash.lam", src))
        .expect_err("conflicting contracts");
    assert!(
        err.to_string().contains("two different contracts"),
        "{}",
        err
    );
}

#[test]
fn declarations_conflict_with_preloaded_package_requirements() {
    let mut engine = Engine::new();
    let mut resolver = MemoryResolver::new();
    resolver.add(
        "std",
        r#"$[# Int K::intType]
$[# Fn K::functionType]
$[# String K::stringType]
$[Native one {Fn {'} Int} "host.preloaded/one" Runtime]
"#,
        Exports::All,
    );
    engine.set_resolver(resolver);
    let source = r#"$[Import* std]
$[Native other {Fn {'} String} "host.preloaded/one" Runtime]
"#;
    let err = engine
        .check(SourceFile::new("clash.lam", source))
        .expect_err("conflicting preloaded contract");
    assert!(
        err.to_string().contains("two different contracts"),
        "{}",
        err
    );
}

#[test]
fn implementation_versions_are_part_of_the_fingerprint() {
    let doc_one = double_engine("1")
        .check(SourceFile::new("double.lam", DOUBLE_DOC))
        .unwrap();
    let doc_two = double_engine("2")
        .check(SourceFile::new("double.lam", DOUBLE_DOC))
        .unwrap();
    assert_ne!(doc_one.fingerprint(), doc_two.fingerprint());
}

#[test]
fn implementation_only_capabilities_are_enforced() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.impl/secret", "1", vec!["vault".into()], |_, _| {
            Ok(Value::str("s3cret"))
        })
        .unwrap();
    let src = r#"$[Import* std]
$[Native secret {Fn {'} String} "host.impl/secret" Runtime]
$[# peek {^ {} {secret}}]
"#;
    let doc = engine.check(SourceFile::new("secret.lam", src)).unwrap();
    let peek = doc.binding("peek").unwrap();
    let mut instance = engine.instance(&doc).unwrap();
    assert!(instance
        .call_typed::<_, String>(&peek, ())
        .unwrap_err()
        .to_string()
        .contains("capability \"vault\""));
    instance.grant("vault");
    assert_eq!(
        instance.call_typed::<_, String>(&peek, ()).unwrap(),
        "s3cret"
    );
}

#[test]
fn an_api_id_has_at_most_one_implementation() {
    let mut registry = NativeRegistry::empty();
    registry
        .implement("host.impl/one", "1", vec![], |_, _| Ok(Value::Unit))
        .unwrap();
    let err = registry
        .implement("host.impl/one", "2", vec![], |_, _| Ok(Value::Unit))
        .unwrap_err();
    assert!(err.contains("already has an implementation"), "{}", err);
}

#[test]
fn set_implementation_replaces_a_callback_but_keeps_its_contract() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .register_fn("host.impl/one", vec![], TypeDesc::Int, Availability::Pure, |_, _| {
            Ok(Value::Int(1))
        })
        .unwrap();
    engine
        .natives_mut()
        .set_implementation(NativeImplementation {
            api_id: "host.impl/one".into(),
            version: "2".into(),
            capabilities: vec![],
            callback: Rc::new(|_, _| Ok(Value::Int(2))),
        })
        .unwrap();
    let source = r#"$[Import* std]
$[Native one {Fn {'} Int} "host.impl/one" Pure]
$[# VALUE [% {one}]]
"#;
    let doc = engine.check(SourceFile::new("one.lam", source)).unwrap();
    assert_eq!(display(&doc.binding("VALUE").unwrap().value), "2");
    assert_eq!(engine.natives().entries["host.impl/one"].version, "2");
}
