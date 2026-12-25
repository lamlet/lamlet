//! Preparation inputs for static natives, and their separation from runtime inputs.

use lamlet::embed::*;

fn config_engine() -> Engine {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("test.prep/value", "1", vec![], |ctx, _| ctx.input("value"))
        .unwrap();
    let mut resolver = MemoryResolver::new();
    resolver.add(
        "std",
        r#"$[# Int K::intType]
$[# Fn K::functionType]
$[Native value {Fn {'} Int} "test.prep/value" Static]
$[# VALUE [% {value}]]
"#,
        Exports::All,
    );
    engine.set_resolver(resolver);
    engine
}

fn inputs(value: i64) -> CompileInputs {
    CompileInputs::new().with_input("value", Value::Int(value)).unwrap()
}

#[test]
fn static_natives_read_preparation_inputs() {
    let engine = config_engine();
    let source = "$[Import* std]\n$VALUE\n";
    let one = engine.check_with(SourceFile::new("value.lam", source), &inputs(1)).unwrap();
    let two = engine.check_with(SourceFile::new("value.lam", source), &inputs(2)).unwrap();
    assert_eq!(one.render_text(1024).unwrap(), "1\n");
    assert_eq!(two.render_text(1024).unwrap(), "2\n");
    assert_ne!(one.fingerprint(), two.fingerprint());
}

#[test]
fn cached_std_preparation_does_not_cross_input_sets() {
    let engine = config_engine();
    let source = "$[Import* std]\n$VALUE\n";
    for value in [3, 4, 3] {
        let doc = engine.check_with(SourceFile::new("value.lam", source), &inputs(value)).unwrap();
        assert_eq!(doc.render_text(1024).unwrap(), format!("{value}\n"));
    }
}

#[test]
fn a_missing_preparation_input_is_a_check_error() {
    let engine = config_engine();
    let source = "$[Import* std]\n$VALUE\n";
    let err = engine
        .check_with(SourceFile::new("value.lam", source), &CompileInputs::new())
        .expect_err("missing input");
    assert!(err.to_string().contains("host input \"value\" is not provided"), "{}", err);
}

#[test]
fn runtime_inputs_are_separate_from_preparation_inputs() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("test.prep/read", "1", vec![], |ctx, _| ctx.input("value"))
        .unwrap();
    let source = r#"$[Import* std]
$[Native read {Fn {'} Int} "test.prep/read" Pure]
$[# at {^ {} {read}}]
$[# prepared [% {read}]]
"#;
    let doc = engine.check_with(SourceFile::new("read.lam", source), &inputs(5)).unwrap();
    assert_eq!(doc.render_text(1024).unwrap(), "");
    let at = doc.binding("at").unwrap();
    let prepared = doc.binding("prepared").unwrap();
    assert_eq!(display(&prepared.value), "5");

    let mut instance = engine.instance(&doc).unwrap();
    assert!(instance.call_typed::<_, i64>(&at, ()).unwrap_err().to_string().contains("host input \"value\" is not provided"));
    instance.set_input("value", Value::Int(9)).unwrap();
    assert_eq!(instance.call_typed::<_, i64>(&at, ()).unwrap(), 9);
}

#[test]
fn preparation_inputs_must_be_plain_data() {
    let mut inputs = CompileInputs::new();
    let opaque = opaque("test.prep/opaque", 1u8, None);
    assert!(inputs.set_input("value", opaque).unwrap_err().contains("must be plain data"));
}

#[test]
fn preparation_inputs_are_canonicalized() {
    let mut negative = CompileInputs::new();
    negative.set_input("x", Value::Float(-0.0)).unwrap();
    match negative.input("x") {
        Some(Value::Float(value)) => assert_eq!(value.to_bits(), 0.0f64.to_bits()),
        other => panic!("unexpected input {other:?}"),
    }
    let positive = CompileInputs::new().with_input("x", Value::Float(0.0)).unwrap();
    assert_eq!(negative.fingerprint(), positive.fingerprint());
}

#[test]
fn preparation_inputs_respect_the_data_depth_limit() {
    let mut value = Value::Unit;
    for _ in 0..=MAX_TYPE_DEPTH {
        value = Value::List(List::from_vec(vec![value]));
    }
    let mut inputs = CompileInputs::new();
    let err = inputs.set_input("deep", value).unwrap_err();
    assert!(err.contains("must be plain data"), "{err}");
}

#[test]
fn preparation_grants_no_capabilities() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("test.prep/secret", "1", vec!["vault".into()], |_, _| {
            Ok(Value::Int(1))
        })
        .unwrap();
    let source = r#"$[Import* std]
$[Native read {Fn {'} Int} "test.prep/secret" Static]
$[# VALUE [% {read}]]
"#;
    let err = engine
        .check_with(SourceFile::new("secret.lam", source), &CompileInputs::new())
        .expect_err("static capability");
    assert!(err.to_string().contains("capability \"vault\""), "{}", err);
}

#[test]
fn preparation_fingerprint_includes_keys_and_values() {
    let one = CompileInputs::new()
        .with_input("a", Value::Int(1))
        .unwrap()
        .with_input("b", Value::Int(2))
        .unwrap();
    let two = CompileInputs::new()
        .with_input("a", Value::Int(2))
        .unwrap()
        .with_input("b", Value::Int(1))
        .unwrap();
    let three = CompileInputs::new()
        .with_input("a", Value::Int(1))
        .unwrap()
        .with_input("c", Value::Int(2))
        .unwrap();
    assert_ne!(one.fingerprint(), two.fingerprint());
    assert_ne!(one.fingerprint(), three.fingerprint());
    assert_eq!(one.fingerprint(), CompileInputs::new().with_input("a", Value::Int(1)).unwrap().with_input("b", Value::Int(2)).unwrap().fingerprint());
}

#[test]
fn recursive_type_bodies_are_part_of_preparation_input_identity() {
    let recursive = |body: TypeData| {
        Data::Type(TypeData::Recursive {
            name: "Schema".into(),
            params: vec![],
            body: Box::new(body),
            args: vec![],
        })
        .to_value()
        .unwrap()
    };
    let int_schema = CompileInputs::new()
        .with_input("value", recursive(TypeData::Int))
        .unwrap();
    let string_schema = CompileInputs::new()
        .with_input("value", recursive(TypeData::String))
        .unwrap();
    assert_ne!(int_schema.fingerprint(), string_schema.fingerprint());
}

#[test]
fn recursive_type_names_are_part_of_preparation_input_identity() {
    let recursive = |name: &str| {
        Data::Type(TypeData::Recursive {
            name: name.into(),
            params: vec![],
            body: Box::new(TypeData::Int),
            args: vec![],
        })
        .to_value()
        .unwrap()
    };
    let first = CompileInputs::new()
        .with_input("value", recursive("SchemaA"))
        .unwrap();
    let second = CompileInputs::new()
        .with_input("value", recursive("SchemaB"))
        .unwrap();
    assert_ne!(first.fingerprint(), second.fingerprint());
}

#[test]
fn recursive_type_inputs_do_not_reuse_stale_std_preparation() {
    let mut engine = Engine::new();
    engine
        .natives_mut()
        .implement("test.prep/type", "1", vec![], |ctx, _| {
            let value = ctx.input("value")?;
            let Value::Type(ty) = &value else {
                return Err("bad type".into());
            };
            let tag = match &**ty {
                TypeDesc::Mu(definition, _) if matches!(&definition.body, TypeDesc::Int) => 1,
                TypeDesc::Mu(definition, _) if matches!(&definition.body, TypeDesc::String) => 2,
                _ => 0,
            };
            Ok(Value::Int(tag))
        })
        .unwrap();
    let mut resolver = MemoryResolver::new();
    resolver.add(
        "std",
        r#"$[# Int K::intType]
$[# Fn K::functionType]
$[Native value {Fn {'} Int} "test.prep/type" Static]
$[# VALUE [% {value}]]
"#,
        Exports::All,
    );
    engine.set_resolver(resolver);
    let recursive = |body: TypeData| {
        CompileInputs::new()
            .with_input(
                "value",
                Data::Type(TypeData::Recursive {
                    name: "Schema".into(),
                    params: vec![],
                    body: Box::new(body),
                    args: vec![],
                })
                .to_value()
                .unwrap(),
            )
            .unwrap()
    };
    let source = "$[Import* std]\n$VALUE\n";
    let int_doc = engine
        .check_with(SourceFile::new("schema.lam", source), &recursive(TypeData::Int))
        .unwrap();
    let string_doc = engine
        .check_with(SourceFile::new("schema.lam", source), &recursive(TypeData::String))
        .unwrap();
    assert_eq!(int_doc.render_text(1024).unwrap(), "1\n");
    assert_eq!(string_doc.render_text(1024).unwrap(), "2\n");
    assert_ne!(int_doc.fingerprint(), string_doc.fingerprint());
}

#[test]
fn bulk_input_construction_matches_incremental_construction() {
    let bulk = CompileInputs::from_inputs(vec![
        ("a".into(), Value::Int(1)),
        ("b".into(), Value::Int(2)),
    ])
    .unwrap();
    let incremental = CompileInputs::new()
        .with_input("a", Value::Int(1))
        .unwrap()
        .with_input("b", Value::Int(2))
        .unwrap();
    assert_eq!(bulk.fingerprint(), incremental.fingerprint());
}

#[test]
fn fingerprint_cache_invalidates_on_mutation() {
    let mut inputs = CompileInputs::new();
    inputs.set_input("a", Value::Int(1)).unwrap();
    let first = inputs.fingerprint();
    inputs.set_input("a", Value::Int(2)).unwrap();
    let second = inputs.fingerprint();
    assert_ne!(first, second);
    inputs.remove_input("a").unwrap();
    assert_ne!(second, inputs.fingerprint());
}
