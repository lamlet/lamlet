import pytest

import lamlet


PACKAGE_ONE = "$[Import* std]\n$[# {helper x} {+ x 1}]\n"
PACKAGE_TWO = "$[Import* std]\n$[# {helper x} {+ x 10}]\n"
WORK_SOURCE = (
    "$[Import* std]\n"
    "$[# {work n} {!if {= n 0} 0 {+ 1 {work {- n 1}}}}]\n"
    "$[% {work 100}]\n"
)
WORK_CALL = (
    "$[Import* std]\n"
    "$[# {work n} {!if {= n 0} 0 {+ 1 {work {- n 1}}}}]\n"
)


def test_packages_are_snapshotted_per_compilation() -> None:
    engine = lamlet.Engine()
    engine.add_package("math_pkg", PACKAGE_ONE)
    old = engine.compile('$[Import* math_pkg]\n${helper 4}\n')
    assert old.render() == "5\n"
    engine.add_package("math_pkg", PACKAGE_TWO)
    assert old.render() == "5\n"
    assert engine.compile('$[Import* math_pkg]\n${helper 4}\n').render() == "14\n"


def test_package_exports_are_enforced() -> None:
    engine = lamlet.Engine()
    engine.add_package(
        "math_pkg",
        "$[Import* std]\n$[# {helper x} {+ x 1}]\n$[# other 1]\n",
        exports=["helper"],
    )
    with pytest.raises(lamlet.CheckError):
        engine.compile("$[Import* math_pkg]\n${other}\n")


def test_package_names_and_exports_are_validated() -> None:
    engine = lamlet.Engine()
    for name in ["", "1bad", "bad-name"]:
        with pytest.raises(TypeError):
            engine.add_package(name, "")
    with pytest.raises(TypeError):
        engine.add_package("pkg", "", exports="helper")
    with pytest.raises(TypeError):
        engine.add_package("pkg", "", exports=[1])


def test_package_exports_generator_can_reenter_the_engine() -> None:
    engine = lamlet.Engine()

    def exports():
        engine.compile("")
        yield "helper"

    engine.add_package("math_pkg", PACKAGE_ONE, exports=exports())
    doc = engine.compile("$[Import* math_pkg]\n${helper 4}\n")
    assert doc.render() == "5\n"


def test_missing_package_is_a_check_error() -> None:
    with pytest.raises(lamlet.CheckError):
        lamlet.Engine().compile("$[Import* absent_package]\n")


def test_static_limits_apply_to_new_compilations() -> None:
    engine = lamlet.Engine()
    old = engine.compile(WORK_SOURCE)
    engine.set_static_limits(lamlet.Limits(max_instructions=1000))
    with pytest.raises(lamlet.CheckError) as raised:
        engine.compile(WORK_SOURCE)
    assert raised.value.diagnostics[0].kind == "limit"
    assert old.render() == "100\n"


def test_default_limits_apply_to_new_instances() -> None:
    engine = lamlet.Engine()
    old = engine.compile(WORK_CALL).instance()
    engine.set_default_limits(lamlet.Limits(max_instructions=1000))
    new = engine.compile(WORK_CALL).instance()
    assert old.call("work", 1000) == 1000
    with pytest.raises(lamlet.EvalError) as raised:
        new.call("work", 1000)
    assert raised.value.diagnostics[0].kind == "limit"


def test_limits_defaults_and_overrides() -> None:
    default = lamlet.Limits()
    assert default.max_instructions == 50_000_000
    assert lamlet.Limits.preparation().max_instructions == 10_000_000
    custom = lamlet.Limits(max_instructions=7, max_frames=8)
    assert custom.max_instructions == 7
    assert custom.max_frames == 8
