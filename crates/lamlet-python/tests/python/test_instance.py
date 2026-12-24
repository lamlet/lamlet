import pytest

import lamlet


TIME_SOURCE = "$[Import* std]\n${std::time}\n"
WORK_SOURCE = (
    "$[Import* std]\n"
    "$[# {work n} {!if {= n 0} 0 {+ 1 {work {- n 1}}}}]\n"
)
SPIN_SOURCE = "$[Import* std]\n$[# spin {^ spin {n} {spin n}}]\n"


def test_time_input_renders_and_survives_reset() -> None:
    doc = lamlet.compile(TIME_SOURCE)
    instance = doc.instance()
    instance.set_time(123)
    assert instance.render() == "123\n"
    instance.reset()
    assert instance.render() == "123\n"
    instance.set_input("std.time", 456)
    assert instance.render() == "456\n"
    instance.remove_input("std.time")
    with pytest.raises(lamlet.EvalError):
        instance.render()


def test_document_render_uses_a_fresh_instance() -> None:
    doc = lamlet.compile(TIME_SOURCE)
    instance = doc.instance()
    instance.set_time(123)
    assert instance.render() == "123\n"
    with pytest.raises(lamlet.EvalError):
        doc.render()
    assert instance.render() == "123\n"


def test_evaluate_returns_indexed_region_values() -> None:
    doc = lamlet.compile("$[Import* std]\n${+ 1 2}\n$[# {two} {+ 1 1}]\n${two}\n")
    assert doc.instance().evaluate() == [(1, 3), (3, 2)]


def test_evaluate_rejects_a_value_without_python_form() -> None:
    instance = lamlet.compile("$[Import* std]\n$[# {theType} Int]\n${theType}\n").instance()
    with pytest.raises(TypeError, match="region"):
        instance.evaluate()


def test_render_error_does_not_display_the_value() -> None:
    doc = lamlet.compile("$[Import* std]\n$[# r {' \"SECRET\" \"SECRET\"}]\n$r\n")
    with pytest.raises(lamlet.ValueMismatchError, match="has no text form") as document:
        doc.render()
    assert "SECRET" not in str(document.value)
    instance = doc.instance()
    with pytest.raises(lamlet.ValueMismatchError, match="has no text form") as evaluated:
        instance.render()
    assert "SECRET" not in str(evaluated.value)


def test_render_output_is_bounded() -> None:
    chunk = "a" * (512 * 1024)
    source = f'$[Import* std]\n$[# chunk "{chunk}"]\n' + "$chunk" * 129
    document = lamlet.compile(source)
    for render in (document.render, document.instance().render):
        with pytest.raises(
            lamlet.EvalError, match="rendered output exceeds the 67108864-byte limit"
        ) as raised:
            render()
        assert raised.value.kind == "runtime"
        assert raised.value.diagnostics[0].kind == "limit"
    with pytest.raises(lamlet.EvalError, match="rendered output exceeds"):
        lamlet.render(source)


def test_input_conversion_names_the_input() -> None:
    instance = lamlet.compile(TIME_SOURCE).instance()
    with pytest.raises(TypeError, match="input `std.time`"):
        instance.set_input("std.time", object())


def test_runtime_limits_and_a_failed_call() -> None:
    instance = lamlet.compile(WORK_SOURCE).instance()
    assert instance.call("work", 1000) == 1000
    instance.set_limits(lamlet.Limits(max_instructions=1000))
    with pytest.raises(lamlet.EvalError) as raised:
        instance.call("work", 1000)
    assert raised.value.diagnostics[0].kind == "limit"
    instance.reset()
    with pytest.raises(lamlet.EvalError):
        instance.call("work", 1000)
