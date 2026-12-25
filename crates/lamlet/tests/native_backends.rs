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
fn one_api_id_may_have_several_local_names() {
    let engine = double_engine("1");
    let source = r#"$[Import* std]
$[Native a {Fn {' Int} Int} "host.impl/double" Runtime]
$[Native b {Fn {' Int} Int} "host.impl/double" Runtime]
$[# {both x} {+ {a x} {b x}}]
"#;
    let doc = engine.check(SourceFile::new("alias.lam", source)).unwrap();
    let mut instance = engine.instance(&doc).unwrap();
    assert_eq!(
        instance
            .call_typed::<_, i64>(&doc.binding("both").unwrap(), (3,))
            .unwrap(),
        12
    );
}

#[test]
fn availability_is_part_of_the_native_contract() {
    let engine = double_engine("1");
    let source = r#"$[Import* std]
$[Native a {Fn {' Int} Int} "host.impl/double" Runtime]
$[Native b {Fn {' Int} Int} "host.impl/double" Pure]
"#;
    let err = engine
        .check(SourceFile::new("availability.lam", source))
        .expect_err("conflicting availability");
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
fn instances_require_the_receiver_to_match_the_checked_implementation() {
    let source = r#"$[Import* std]
$[Native value {Fn {'} Int} "host.snapshot/value" Pure]
$[# ST [% {value}]]
$[# readValue {^ {} {value}}]
"#;
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.snapshot/value", "1", vec![], |_, _| {
            Ok(Value::Int(1))
        })
        .unwrap();
    let one = engine.check(SourceFile::new("snapshot.lam", source)).unwrap();
    assert_eq!(display(&one.binding("ST").unwrap().value), "1");

    engine
        .natives_mut()
        .set_implementation(NativeImplementation {
            api_id: "host.snapshot/value".into(),
            version: "2".into(),
            capabilities: vec![],
            callback: Rc::new(|_, _| Ok(Value::Int(2))),
        })
        .unwrap();
    let err = engine.instance(&one).expect_err("changed implementation version");
    assert!(err.to_string().contains("recheck the document"), "{}", err);

    let two = engine.check(SourceFile::new("snapshot.lam", source)).unwrap();
    assert_eq!(display(&two.binding("ST").unwrap().value), "2");
    let mut new_instance = engine.instance(&two).unwrap();
    assert_eq!(
        new_instance
            .call_typed::<_, i64>(&two.binding("readValue").unwrap(), ())
            .unwrap(),
        2
    );
}

#[test]
fn the_receiving_engine_controls_the_native_implementations_that_run() {
    let source = r#"$[Import* std]
$[Native value {Fn {'} Int} "host.iface/value" Runtime]
$[# readValue {^ {} {value}}]
"#;
    let mut provider = Engine::new();
    provider
        .natives_mut()
        .implement("host.iface/value", "1", vec![], |_, _| {
            Ok(Value::Int(1))
        })
        .unwrap();
    let doc = provider.check(SourceFile::new("iface.lam", source)).unwrap();

    let empty = Engine::new();
    let err = empty.instance(&doc).expect_err("receiver has no implementation");
    assert!(err.to_string().contains("host.iface/value"), "{}", err);

    let mut receiver = Engine::new();
    receiver
        .natives_mut()
        .implement("host.iface/value", "1", vec![], |_, _| {
            Ok(Value::Int(5))
        })
        .unwrap();
    let mut instance = receiver.instance(&doc).unwrap();
    assert_eq!(
        instance
            .call_typed::<_, i64>(&doc.binding("readValue").unwrap(), ())
            .unwrap(),
        5
    );

    let mut wrong_version = Engine::new();
    wrong_version
        .natives_mut()
        .implement("host.iface/value", "2", vec![], |_, _| {
            Ok(Value::Int(5))
        })
        .unwrap();
    let err = wrong_version.instance(&doc).expect_err("receiver version mismatch");
    assert!(err.to_string().contains("checked with version `1`"), "{}", err);

    let mut different_requirements = Engine::new();
    different_requirements
        .natives_mut()
        .implement("host.iface/value", "1", vec!["vault".into()], |_, _| {
            Ok(Value::Int(5))
        })
        .unwrap();
    let err = different_requirements
        .instance(&doc)
        .expect_err("receiver capability mismatch");
    assert!(err.to_string().contains("different capabilities"), "{}", err);

    let unchecked = Engine::new()
        .check(SourceFile::new("iface.lam", source))
        .unwrap();
    let err = receiver.instance(&unchecked).expect_err("document had no implementation at check");
    assert!(err.to_string().contains("checked without an implementation"), "{}", err);
}

#[test]
fn interface_checked_fingerprints_include_the_link_registry() {
    let source = r#"$[Import* std]
$[Native value {Fn {'} Int} "host.iface/value" Runtime]
$[# readValue {^ {} {value}}]
"#;
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.iface/value", "1", vec![], |_, _| {
            Ok(Value::Int(1))
        })
        .unwrap();
    let one = engine
        .check_interface(SourceFile::new("iface.lam", source))
        .unwrap();
    let absent = Engine::new()
        .check_interface(SourceFile::new("iface.lam", source))
        .unwrap();
    assert_ne!(one.fingerprint(), absent.fingerprint());
    let mut one_instance = engine.instance(&one).unwrap();
    engine
        .natives_mut()
        .set_implementation(NativeImplementation {
            api_id: "host.iface/value".into(),
            version: "2".into(),
            capabilities: vec![],
            callback: Rc::new(|_, _| Ok(Value::Int(2))),
        })
        .unwrap();
    let two = engine
        .check_interface(SourceFile::new("iface.lam", source))
        .unwrap();
    assert_ne!(one.fingerprint(), two.fingerprint());
    let mut two_instance = engine.instance(&two).unwrap();
    assert_eq!(
        one_instance
            .call_typed::<_, i64>(&one.binding("readValue").unwrap(), ())
            .unwrap(),
        1
    );
    assert_eq!(
        two_instance
            .call_typed::<_, i64>(&two.binding("readValue").unwrap(), ())
            .unwrap(),
        2
    );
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
fn replace_is_atomic_and_metadata_can_follow_an_implementation() {
    let mut registry = NativeRegistry::empty();
    registry
        .implement("host.impl/one", "1", vec![], |_, _| Ok(Value::Unit))
        .unwrap();
    registry
        .register(NativeEntry {
            api_id: "host.impl/one".into(),
            version: "1".into(),
            params: vec![],
            ret: TypeDesc::Unit,
            availability: Availability::Runtime,
            capabilities: vec![],
            callback: None,
            doc: Some("one".into()),
        })
        .unwrap();
    assert!(registry.entries.contains_key("host.impl/one"));
    assert!(registry.has_implementation("host.impl/one"));

    let invalid = NativeEntry {
        api_id: "host.impl/one".into(),
        version: "2".into(),
        params: vec![TypeDesc::Func(vec![], Rc::new(TypeDesc::Int))],
        ret: TypeDesc::Unit,
        availability: Availability::Runtime,
        capabilities: vec![],
        callback: None,
        doc: Some("invalid".into()),
    };
    assert!(registry.replace(invalid).is_err());
    assert_eq!(
        registry.entries["host.impl/one"].doc.as_deref(),
        Some("one")
    );
    assert!(registry.has_implementation("host.impl/one"));

    registry
        .replace(NativeEntry {
            api_id: "host.impl/one".into(),
            version: "3".into(),
            params: vec![],
            ret: TypeDesc::Unit,
            availability: Availability::Runtime,
            capabilities: vec![],
            callback: Some(Rc::new(|_, _| Ok(Value::Unit))),
            doc: Some("replaced".into()),
        })
        .unwrap();
    assert_eq!(
        registry.entries["host.impl/one"].doc.as_deref(),
        Some("replaced")
    );
    assert!(!registry.implementations.contains_key("host.impl/one"));
    assert!(registry.has_implementation("host.impl/one"));
}

#[test]
fn native_signatures_cannot_contain_function_types() {
    let engine = Engine::new();
    let source = r#"$[Import* std]
$[Native apply {Fn {' {Fn {' Int} Int}} Int} "host.impl/apply" Runtime]
"#;
    let err = engine
        .check(SourceFile::new("apply.lam", source))
        .expect_err("function-typed native signature");
    assert!(err.to_string().contains("function-typed"), "{}", err);
}

#[test]
fn metadata_less_implementations_need_registered_opaque_types() {
    let source = r#"$[Import* std]
$[NativeType Secret "host.secret/type"]
$[Native read {Fn {'} Secret} "host.impl/read" Runtime]
"#;
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.impl/read", "1", vec![], |_, _| {
            Ok(Value::Unit)
        })
        .unwrap();
    let doc = engine.check(SourceFile::new("secret.lam", source)).unwrap();
    let err = engine.instance(&doc).expect_err("unregistered opaque type");
    assert_eq!(err.kind(), ErrorKind::Link);
    assert!(err.to_string().contains("host.secret/type"), "{}", err);

    engine
        .natives_mut()
        .register_type("host.secret/type", "1")
        .unwrap();
    let doc = engine.check(SourceFile::new("secret.lam", source)).unwrap();
    assert!(engine.instance(&doc).is_ok());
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
