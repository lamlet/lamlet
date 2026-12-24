import pytest

from lamlet import CheckError, EvalError, LinkError, ValueMismatchError, compile


def test_type_error_has_structured_location() -> None:
    source = '$[Import* std]\n$[# x 1]\n${+ x "oops"}\n'
    with pytest.raises(CheckError) as raised:
        compile(source, filename="typo.lam")
    error = raised.value
    assert error.kind == "check"
    assert len(error.diagnostics) == 1
    diagnostic = error.diagnostics[0]
    assert diagnostic.kind == "type"
    assert diagnostic.location is not None
    assert diagnostic.location.file == "typo.lam"
    assert diagnostic.location.line == 3
    assert diagnostic.location.column == 7
    assert str(error).startswith("typo.lam:3:7: type error:")


def test_default_filename_is_used() -> None:
    with pytest.raises(CheckError) as raised:
        compile('$[# x "unfinished\n')
    assert raised.value.diagnostics[0].location is not None
    assert raised.value.diagnostics[0].location.file == "<python>"


def test_ground_signature_errors_are_value_mismatches() -> None:
    source = "$[Import* std]\n$[# {double n} {* n 2}]\n"
    instance = compile(source).instance()
    with pytest.raises(ValueMismatchError) as missing:
        instance.call("missing")
    assert missing.value.kind == "value"
    assert missing.value.diagnostics[0].location is None
    with pytest.raises(ValueMismatchError) as arity:
        instance.call("double")
    assert arity.value.kind == "value"
    with pytest.raises(ValueMismatchError) as kind:
        instance.call("double", "not an integer")
    assert kind.value.kind == "value"


def test_generic_signature_errors_are_runtime_errors() -> None:
    source = '$[Import* std]\n$[# {emit name n} f"{const $name = ${+ n 1};}"]\n'
    instance = compile(source).instance()
    with pytest.raises(EvalError) as raised:
        instance.call("emit", "X")
    assert raised.value.kind == "runtime"


def test_missing_import_is_a_check_error() -> None:
    with pytest.raises(CheckError) as raised:
        compile("$[Import* absent_package]\n")
    assert raised.value.diagnostics[0].kind == "package"


def test_unlinked_native_is_a_link_error() -> None:
    source = '$[Import* std]\n$[Native foo {Fn {\'} Int} "test.foo/x" Runtime]\n'
    with pytest.raises(LinkError) as raised:
        compile(source).instance()
    assert raised.value.kind == "link"
