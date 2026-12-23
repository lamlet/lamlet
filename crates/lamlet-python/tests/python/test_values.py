import pytest

from lamlet import compile


def make_instance():
    return compile("$[Import* std]\n$[# {echo x} x]\n").instance()


def test_scalar_round_trip() -> None:
    instance = make_instance()
    assert instance.call("echo", None) is None
    assert instance.call("echo", True) is True
    assert instance.call("echo", 42) == 42
    assert instance.call("echo", 1.5) == 1.5
    assert instance.call("echo", "héllo") == "héllo"


def test_integer_bounds_and_overflow() -> None:
    instance = make_instance()
    assert instance.call("echo", 2**63 - 1) == 2**63 - 1
    assert instance.call("echo", -(2**63)) == -(2**63)
    with pytest.raises(OverflowError, match="argument 1"):
        instance.call("echo", 2**63)
    with pytest.raises(OverflowError, match="argument 1"):
        instance.call("echo", -(2**63) - 1)


def test_invalid_python_values_raise_type_errors() -> None:
    instance = make_instance()
    for value in [float("nan"), float("inf"), float("-inf")]:
        with pytest.raises(TypeError, match="argument 1"):
            instance.call("echo", value)
    with pytest.raises(TypeError, match="argument 1"):
        instance.call("echo", "\ud800")
    with pytest.raises(TypeError, match="argument 1"):
        instance.call("echo", [1, 2])
    with pytest.raises(TypeError, match="argument 1"):
        instance.call("echo", object())


def test_unsupported_result_is_not_displayed() -> None:
    instance = compile("$[Import* std]\n$[# {items} {' 1 2}]\n").instance()
    with pytest.raises(TypeError, match="result of `items`") as raised:
        instance.call("items")
    assert "List" in str(raised.value)


def test_arguments_are_numbered_in_conversion_errors() -> None:
    source = '$[Import* std]\n$[# {emit name n} f"{const $name = ${+ n 1};}"]\n'
    instance = compile(source).instance()
    with pytest.raises(TypeError, match="argument 2"):
        instance.call("emit", "X", object())
