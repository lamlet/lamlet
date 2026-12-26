//! Polymorphic native declarations under the safe result-ground policy.

use lamlet::embed::*;
use std::rc::Rc;

const DESCRIBE_HEADER: &str = r#"$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
"#;

fn describe_engine() -> Engine {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    engine
}

fn check_error(engine: &Engine, name: &str, source: &str) -> String {
    match engine.check(SourceFile::new(name, source)) {
        Ok(_) => panic!("expected `{}` to fail", name),
        Err(err) => err.to_string(),
    }
}

#[test]
fn type_parameter_heads_instantiate_and_emit_ascii_contracts() {
    let engine = describe_engine();
    let mut source = String::from(DESCRIBE_HEADER);
    source.push_str("$[# {one} {describe 1}]\n$[# {text} {describe \"x\"}]\n");
    let doc = engine.check(SourceFile::new("poly.lam", source)).unwrap();

    let contract = doc.contract("describe").unwrap();
    assert_eq!(contract.to_string(), "describe : forall a. Fn([a], String)");
    assert_eq!(contract.scheme().vars().len(), 1);

    let mut instance = engine.instance(&doc).unwrap();
    assert_eq!(
        instance
            .call_typed::<_, String>(&doc.binding("one").unwrap(), ())
            .unwrap(),
        "ok"
    );
    assert_eq!(
        instance
            .call_typed::<_, String>(&doc.binding("text").unwrap(), ())
            .unwrap(),
        "ok"
    );
}

#[test]
fn multiple_type_parameters_instantiate_independently() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.poly/both", "1", vec![], |_, _| {
            Ok(Value::str("both"))
        })
        .unwrap();
    let source = r#"$[Import* std]
$[Native {describeBoth a b} {std::Fn {' a b} std::String} "host.poly/both" Pure]
$[# {one} {describeBoth 1 "x"}]
$[# {two} {describeBoth "y" 2}]
"#;
    let doc = engine.check(SourceFile::new("multi.lam", source)).unwrap();
    assert_eq!(
        doc.contract("describeBoth").unwrap().to_string(),
        "describeBoth : forall a b. Fn([a, b], String)"
    );
    let mut instance = engine.instance(&doc).unwrap();
    assert_eq!(
        instance
            .call_typed::<_, String>(&doc.binding("one").unwrap(), ())
            .unwrap(),
        "both"
    );
    assert_eq!(
        instance
            .call_typed::<_, String>(&doc.binding("two").unwrap(), ())
            .unwrap(),
        "both"
    );
}

#[test]
fn macro_generated_type_parameters_do_not_collide_with_native_names() {
    let engine = Engine::new();
    let source = r#"$[Import* std]
$[Macro !mk {{n} {^ {}
  [Native {n a} {Fn {' a} String} "host.poly/m" Pure]
  n}}]
$[# f {!mk a}]
"#;
    engine.check(SourceFile::new("hygiene.lam", source)).unwrap();
}

#[test]
fn native_requirements_record_declared_schemes() {
    let resolver = lamlet::MemoryResolver::new().into_rc();
    let natives = Rc::new(lamlet::NativeRegistry::empty());
    let doc = lamlet::check_document(
        "poly.lam",
        DESCRIBE_HEADER,
        resolver,
        natives,
        &lamlet::Options::default(),
    )
    .unwrap();
    let requirement = doc
        .program
        .native_requirements
        .iter()
        .find(|r| r.api_id == "host.poly/describe")
        .expect("host poly native requirement");
    assert_eq!(requirement.availability, Availability::Pure);
    match &requirement.signature {
        lamlet::NativeSignature::Scheme {
            scheme,
            arity,
            opaque_types,
        } => {
            assert_eq!(*arity, 1);
            assert_eq!(scheme.vars().len(), 1);
            assert_eq!(scheme.to_string(), "forall a. Fn([a], String)");
            assert!(opaque_types.is_empty());
        }
        other => panic!("expected a scheme requirement, got {:?}", other),
    }
}

#[test]
fn result_type_variables_are_rejected() {
    let engine = Engine::new();
    let identity = r#"$[Import* std]
$[Native {identity a} {std::Fn {' a} a} "host.poly/identity" Pure]
"#;
    let err = check_error(&engine, "identity.lam", identity);
    assert!(
        err.contains("result type may not contain the type parameter `a`"),
        "{}",
        err
    );

    let result_only = r#"$[Import* std]
$[Native {constant a} {std::Fn {'} a} "host.poly/constant" Pure]
"#;
    let err = check_error(&engine, "constant.lam", result_only);
    assert!(
        err.contains("result type may not contain the type parameter `a`"),
        "{}",
        err
    );

    let nested = r#"$[Import* std]
$[Native {nested a} {std::Fn {' {std::List a}} {std::List a}} "host.poly/nested" Pure]
"#;
    let err = check_error(&engine, "nested.lam", nested);
    assert!(
        err.contains("result type may not contain the type parameter `a`"),
        "{}",
        err
    );
}

#[test]
fn type_parameters_must_be_unique_and_used() {
    let engine = Engine::new();
    let duplicate = r#"$[Import* std]
$[Native {dup a a} {std::Fn {' a} std::String} "host.poly/dup" Pure]
"#;
    let err = check_error(&engine, "duplicate.lam", duplicate);
    assert!(err.contains("named twice in the head"), "{}", err);

    let duplicate_name = r#"$[Import* std]
$[Native {dup dup} {std::Fn {' dup} std::String} "host.poly/dup-name" Pure]
"#;
    let err = check_error(&engine, "duplicate-name.lam", duplicate_name);
    assert!(err.contains("named twice in the head"), "{}", err);

    let unused = r#"$[Import* std]
$[Native {unused a} {std::Fn {' std::Int} std::String} "host.poly/unused" Pure]
"#;
    let err = check_error(&engine, "unused.lam", unused);
    assert!(
        err.contains("type parameter `a` of native `unused` is not used"),
        "{}",
        err
    );

    let not_a_function = r#"$[Import* std]
$[Native {notFn a} std::Int "host.poly/not-fn" Pure]
"#;
    let err = check_error(&engine, "not-fn.lam", not_a_function);
    assert!(err.contains("needs a function type"), "{}", err);
}

#[test]
fn native_type_variables_cannot_instantiate_functions_or_recursive_types() {
    let engine = Engine::new();

    let lambda = format!("{DESCRIBE_HEADER}$[# bad {{describe {{^ {{y}} y}}}}]\n");
    let err = check_error(&engine, "lambda.lam", &lambda);
    assert!(
        err.contains("function-typed native arguments/results"),
        "{}",
        err
    );

    let record = format!("{DESCRIBE_HEADER}$[# bad {{describe {{. f {{^ {{y}} y}}}}}}]\n");
    let err = check_error(&engine, "record.lam", &record);
    assert!(
        err.contains("function-typed native arguments/results"),
        "{}",
        err
    );

    let recursive = r#"$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
$[Type Nat rollNat unrollNat {Option Nat}]
$[# bad {describe {rollNat none}}]
"#;
    let err = check_error(&engine, "recursive.lam", recursive);
    assert!(
        err.contains("recursive types in native arguments/results"),
        "{}",
        err
    );

    let nested_list = r#"$[Import* std]
$[Native {describe a} {std::Fn {' {std::List a}} std::String} "host.poly/describe" Pure]
$[# bad {describe {' {^ {y} y}}}]
"#;
    let err = check_error(&engine, "nested-list.lam", nested_list);
    assert!(
        err.contains("function-typed native arguments/results"),
        "{}",
        err
    );
}

#[test]
fn native_representability_survives_generalization() {
    let engine = Engine::new();
    let mut source = String::from(DESCRIBE_HEADER);
    source.push_str("$[# {wrap x} {describe x}]\n$[# bad {wrap {^ {y} y}}]\n");
    let err = check_error(&engine, "wrapper.lam", &source);
    assert!(
        err.contains("function-typed native arguments/results"),
        "{}",
        err
    );

    let mut good = String::from(DESCRIBE_HEADER);
    good.push_str("$[# {wrap x} {describe x}]\n$[# one {wrap 1}]\n");
    assert!(engine
        .check(SourceFile::new("wrapper-good.lam", good))
        .is_ok());
}

#[test]
fn native_type_variables_reject_handler_records() {
    let engine = Engine::new();
    let source = r#"$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
$[# {bad v h} {. result {K::match v h} described {describe h}}]
"#;
    let err = check_error(&engine, "handler.lam", source);
    assert!(
        err.contains("a handler record (a record of functions) cannot be passed through a native"),
        "{}",
        err
    );
}

#[test]
fn native_type_parameters_do_not_capture_enclosing_type_parameters() {
    let engine = Engine::new();
    let source = r#"$[Import* std]
$[Type {T a} rollT unrollT {{^ {} [Native {f b} {std::Fn {' a b} std::String} "host.poly/f" Pure] {List a}}}]
"#;
    let err = check_error(&engine, "outer-param.lam", source);
    assert!(
        err.contains("type parameter of an enclosing declaration"),
        "{}",
        err
    );
}

#[test]
fn native_type_variables_respect_opaque_type_registration() {
    fn opaque_engine(register: bool) -> Engine {
        let mut engine = Engine::new();
        if register {
            engine
                .natives_mut()
                .register_type("host.poly/thing", "1")
                .unwrap();
        }
        engine
            .natives_mut()
            .implement("host.poly/mk", "1", vec![], |_, _| {
                Ok(opaque("host.poly/thing", 0u8, None))
            })
            .unwrap();
        engine
            .natives_mut()
            .implement("host.poly/describe", "1", vec![], |_, _| {
                Ok(Value::str("ok"))
            })
            .unwrap();
        engine
    }

    let source = r#"$[Import* std]
$[NativeType Thing "host.poly/thing"]
$[Native mk {std::Fn {'} Thing} "host.poly/mk" Pure]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
$[# {both} {describe {mk}}]
"#;

    let unregistered = opaque_engine(false);
    let err = check_error(&unregistered, "unregistered-opaque.lam", source);
    assert!(
        err.contains("native type \"host.poly/thing\" is not registered"),
        "{}",
        err
    );

    let registered = opaque_engine(true);
    let doc = registered
        .check(SourceFile::new("registered-opaque.lam", source))
        .unwrap();
    let mut instance = registered.instance(&doc).unwrap();
    assert_eq!(
        instance
            .call_typed::<_, String>(&doc.binding("both").unwrap(), ())
            .unwrap(),
        "ok"
    );
}

#[test]
fn opaque_types_reached_through_type_variables_are_required_at_link() {
    let source = r#"$[Import* std]
$[NativeType Thing "host.poly/thing"]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
$[# {run t} {describe {: t Thing}}]
"#;

    let mut checked = Engine::new();
    checked
        .natives_mut()
        .register_type("host.poly/thing", "1")
        .unwrap();
    checked
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    let doc = checked
        .check(SourceFile::new("link-opaque.lam", source))
        .unwrap();

    let mut missing = Engine::new();
    missing
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    let err = missing.instance(&doc).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Link);
    assert!(err.to_string().contains("host.poly/thing"), "{}", err);

    let mut present = Engine::new();
    present
        .natives_mut()
        .register_type("host.poly/thing", "1")
        .unwrap();
    present
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    present.instance(&doc).unwrap();
}

#[test]
fn explicit_opaque_types_in_polymorphic_schemes_are_checked_at_link() {
    let source = r#"$[Import* std]
$[NativeType Thing "host.poly/thing"]
$[Native {describe a} {std::Fn {' a Thing} std::String} "host.poly/describe" Pure]
"#;

    let mut checked = Engine::new();
    checked
        .natives_mut()
        .register_type("host.poly/thing", "1")
        .unwrap();
    checked
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    let doc = checked
        .check(SourceFile::new("scheme-opaque.lam", source))
        .unwrap();

    let mut missing = Engine::new();
    missing
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    let err = missing.instance(&doc).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Link);
    assert!(err.to_string().contains("host.poly/thing"), "{}", err);
}

#[test]
fn preloaded_native_opaque_uses_are_deferred_until_std_is_imported() {
    let custom_std = r#"$[NativeType Thing "host.poly/thing"]
$[Native {describe a} {K::functionType {' a} K::stringType} "host.poly/describe" Pure]
$[# {run t} {describe {: t Thing}}]
"#;

    let mut engine = Engine::new();
    engine
        .natives_mut()
        .register_type("host.poly/thing", "1")
        .unwrap();
    engine
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| {
            Ok(Value::str("ok"))
        })
        .unwrap();
    let mut resolver = MemoryResolver::new();
    resolver.add("std", custom_std, Exports::All);
    engine.set_resolver(resolver);

    let empty = engine
        .check(SourceFile::new("empty.lam", "${K::add 1 2}"))
        .unwrap();
    assert!(empty.internal().program.native_requirements.is_empty());
    assert!(empty.internal().program.native_opaque_types.is_empty());
    let receiver = Engine::new();
    receiver.instance(&empty).unwrap();

    let imported = engine
        .check(SourceFile::new("imported.lam", "$[Import* std]"))
        .unwrap();
    assert!(
        imported
            .internal()
            .program
            .native_opaque_types
            .iter()
            .any(|id| id.as_ref() == "host.poly/thing")
    );
    assert!(
        imported
            .internal()
            .program
            .native_requirements
            .iter()
            .any(|requirement| requirement.api_id == "host.poly/describe")
    );
}

#[test]
fn vm_checks_the_ground_result_of_a_polymorphic_native() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("host.poly/describe", "1", vec![], |_, _| Ok(Value::Int(7)))
        .unwrap();
    let mut source = String::from(DESCRIBE_HEADER);
    source.push_str("$[# {bad} {describe 1}]\n");
    let doc = engine
        .check(SourceFile::new("bad-result.lam", source))
        .unwrap();
    let mut instance = engine.instance(&doc).unwrap();
    let err = instance
        .call_typed::<_, String>(&doc.binding("bad").unwrap(), ())
        .unwrap_err();
    assert!(
        err.to_string()
            .contains("returned a value that does not conform to String"),
        "{}",
        err
    );
    assert_eq!(err.kind(), ErrorKind::Runtime);
}

#[test]
fn ground_registry_metadata_conflicts_with_a_polymorphic_declaration() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .function("host.poly/describe", |_, (n,): (i64,)| Ok(format!("{}", n)))
        .register()
        .unwrap();
    let err = check_error(&engine, "conflict.lam", DESCRIBE_HEADER);
    assert!(
        err.contains("monomorphic contract and cannot be declared polymorphic"),
        "{}",
        err
    );
}

#[test]
fn polymorphic_native_availability_is_preserved() {
    let engine = describe_engine();
    let runtime = r#"$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Runtime]
$[# {describeOne} {describe 1}]
"#;
    let doc = engine
        .check(SourceFile::new("runtime.lam", runtime))
        .unwrap();
    assert_eq!(
        doc.contract("describe").unwrap().to_string(),
        "describe : forall a. Fn([a], String) !Runtime"
    );

    let static_call = r#"$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Runtime]
$[# value [% {describe 1}]]
"#;
    let err = check_error(&engine, "static-call.lam", static_call);
    assert!(
        err.contains("requires Runtime capabilities and cannot be evaluated during preparation"),
        "{}",
        err
    );
}

#[test]
fn require_linked_checks_polymorphic_declarations() {
    let mut engine = Engine::new();
    engine.options_mut().require_linked = true;
    let err = check_error(&engine, "missing.lam", DESCRIBE_HEADER);
    assert!(
        err.contains("native API `host.poly/describe` is not registered"),
        "{}",
        err
    );

    let mut implemented = describe_engine();
    implemented.options_mut().require_linked = true;
    implemented
        .check(SourceFile::new("present.lam", DESCRIBE_HEADER))
        .unwrap();
}

#[test]
fn one_api_id_can_have_aliases_but_not_conflicting_schemes() {
    let engine = Engine::new();
    let aliases = r#"$[Import* std]
$[Native {a x} {std::Fn {' x} std::String} "host.poly/alias" Pure]
$[Native {b x} {std::Fn {' x} std::String} "host.poly/alias" Pure]
"#;
    engine.check(SourceFile::new("alias.lam", aliases)).unwrap();

    let conflict = r#"$[Import* std]
$[Native {a x} {std::Fn {' x} std::String} "host.poly/alias" Pure]
$[Native {b x} {std::Fn {' {std::List x}} std::String} "host.poly/alias" Pure]
"#;
    let err = check_error(&engine, "alias-conflict.lam", conflict);
    assert!(err.contains("two different contracts"), "{}", err);
}
