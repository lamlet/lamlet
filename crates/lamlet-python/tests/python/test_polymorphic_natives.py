import pytest

import lamlet


DESCRIBE_SOURCE = """$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
$[# {one} {describe 1}]
$[# {text} {describe "x"}]
"""

IDENTITY_SOURCE = """$[Import* std]
$[Native {identity a} {std::Fn {' a} a} "host.poly/identity" Pure]
"""


def test_polymorphic_native_instantiates_at_multiple_types() -> None:
    engine = lamlet.Engine()
    seen = []

    def describe(ctx: lamlet.NativeContext, value: object) -> str:
        seen.append(value)
        return f"{type(value).__name__}:{value}"

    engine.add_native("host.poly/describe", describe)
    instance = engine.compile(DESCRIBE_SOURCE).instance()
    assert instance.call("one") == "int:1"
    assert instance.call("text") == "str:x"
    assert seen == [1, "x"]


def test_polymorphic_native_contract_prints_forall() -> None:
    engine = lamlet.Engine()
    engine.add_native("host.poly/describe", lambda ctx, value: "described")
    contract = engine.compile(DESCRIBE_SOURCE).contract("describe")
    assert contract.signature == "forall a. Fn([a], String)"
    assert str(contract) == "describe : forall a. Fn([a], String)"


def test_result_polymorphic_native_is_rejected() -> None:
    engine = lamlet.Engine()
    engine.add_native("host.poly/identity", lambda ctx, value: value)
    with pytest.raises(lamlet.CheckError, match="result type") as raised:
        engine.compile(IDENTITY_SOURCE)
    assert "type parameter" in str(raised.value)
