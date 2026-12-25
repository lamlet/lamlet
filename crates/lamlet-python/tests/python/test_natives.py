from pathlib import Path

import pytest

import lamlet


STATIC_SOURCE = """$[Import* std]
$[Native limit {Fn {'} Int} "app.config/limit" Static]
$[# LIMIT [% {limit}]]
The limit is $LIMIT.
"""


def test_static_native_reads_compile_inputs() -> None:
    engine = lamlet.Engine()
    engine.add_native("app.config/limit", lambda ctx: ctx.input("limit"))
    doc = engine.compile(STATIC_SOURCE, compile_inputs={"limit": 41})
    assert doc.render() == "The limit is 41.\n"


def test_compile_inputs_are_snapshotted() -> None:
    engine = lamlet.Engine()
    engine.add_native("app.config/limit", lambda ctx: ctx.input("limit"))
    inputs = {"limit": 41}
    doc = engine.compile(STATIC_SOURCE, compile_inputs=inputs)
    inputs["limit"] = 99
    assert doc.render() == "The limit is 41.\n"


def test_nested_compile_inputs_arrive_as_python_values() -> None:
    engine = lamlet.Engine()
    engine.add_native(
        "app.config/size",
        lambda ctx: ctx.input("config")["size"],
    )
    source = """$[Import* std]
$[Native size {Fn {'} Int} "app.config/size" Static]
$[# SIZE [% {size}]]
Size: $SIZE.
"""
    doc = engine.compile(source, compile_inputs={"config": {"size": 3}})
    assert doc.render() == "Size: 3.\n"


def test_runtime_native_calls() -> None:
    engine = lamlet.Engine()

    def leaves(ctx: lamlet.NativeContext, name: str) -> int:
        if name == "oak":
            return 42
        raise ValueError(f"no tree named {name!r}")

    engine.add_native("garden.count/leaves", leaves)
    source = """$[Import* std]
$[Native leaves {Fn {' String} Int} "garden.count/leaves" Pure]
$[# {countLeaves name} {leaves name}]
"""
    instance = engine.compile(source).instance()
    assert instance.call("countLeaves", "oak") == 42
    with pytest.raises(lamlet.EvalError, match="no tree named 'fir'"):
        instance.call("countLeaves", "fir")


def test_native_values_convert_at_the_boundary() -> None:
    engine = lamlet.Engine()
    seen = []
    engine.add_native("conv.sum", lambda ctx, xs: seen.append(xs) or sum(xs))
    engine.add_native("conv.maybe", lambda ctx: lamlet.Variant("some", "x"))
    engine.add_native("conv.rec", lambda ctx: {"a": 1, "b": "x"})
    source = """$[Import* std]
$[Native sum {Fn {' {List Int}} Int} "conv.sum" Pure]
$[Native maybe {Fn {'} {Option String}} "conv.maybe" Pure]
$[Native rec {Fn {'} {Struct {' {Field "a" Int} {Field "b" String}}}} "conv.rec" Pure]
$[# {listSum} {sum {' 1 2 3}}]
$[# {aMaybe} {maybe}]
$[# {aRecord} {rec}]
"""
    instance = engine.compile(source).instance()
    assert instance.call("listSum") == 6
    assert seen == [[1, 2, 3]]
    maybe = instance.call("aMaybe")
    assert isinstance(maybe, lamlet.Variant)
    assert (maybe.tag, maybe.payload) == ("some", "x")
    assert instance.call("aRecord") == {"a": 1, "b": "x"}


def test_native_context_reports_stage_and_inputs() -> None:
    engine = lamlet.Engine()
    seen = []

    def probe(ctx: lamlet.NativeContext, value: int) -> int:
        assert isinstance(ctx, lamlet.NativeContext)
        seen.append(
            (
                ctx.stage,
                ctx.api_id,
                ctx.has_input("settings"),
                ctx.input("settings") if ctx.has_input("settings") else None,
                tuple(sorted(ctx.capabilities)),
            )
        )
        return value

    engine.add_native("probe", probe)
    source = """$[Import* std]
$[Native probe {Fn {' Int} Int} "probe" Pure]
$[# static [% {probe 1}]]
$[# runtime {^ {value} {probe value}}]
"""
    doc = engine.compile(source, compile_inputs={"settings": 7})
    assert seen == [("static", "probe", True, 7, ())]
    instance = doc.instance()
    instance.set_input("settings", 8)
    assert instance.call("runtime", 2) == 2
    assert seen[-1] == ("runtime", "probe", True, 8, ())


def test_native_capabilities_are_checked_and_exposed() -> None:
    engine = lamlet.Engine()
    engine.add_native(
        "vault.read",
        lambda ctx: len(ctx.capabilities),
        capabilities=["vault"],
    )
    source = """$[Import* std]
$[Native read {Fn {'} Int} "vault.read" Runtime]
$[# peek {^ {} {read}}]
"""
    instance = engine.compile(source).instance()
    with pytest.raises(lamlet.EvalError, match='capability "vault"'):
        instance.call("peek")
    instance.grant("vault")
    assert instance.call("peek") == 1


def test_static_natives_cannot_require_capabilities() -> None:
    engine = lamlet.Engine()
    engine.add_native(
        "vault.static",
        lambda ctx: 1,
        capabilities=["vault"],
    )
    source = """$[Import* std]
$[Native read {Fn {'} Int} "vault.static" Static]
$[# VALUE [% {read}]]
"""
    with pytest.raises(lamlet.CheckError, match='capability "vault"'):
        engine.compile(source)


def test_missing_implementations_and_require_linked() -> None:
    source = """$[Import* std]
$[Native read {Fn {'} Int} "missing.read" Runtime]
"""
    engine = lamlet.Engine()
    engine.set_require_linked(True)
    with pytest.raises(lamlet.CheckError, match="not registered"):
        engine.compile(source)

    engine.add_native("missing.read", lambda ctx: 1)
    assert engine.compile(source).instance() is not None

    engine = lamlet.Engine()
    doc = engine.compile(source)
    with pytest.raises(lamlet.LinkError, match="not registered"):
        doc.render()


def test_python_exceptions_become_native_errors() -> None:
    engine = lamlet.Engine()
    engine.add_native(
        "errors.value",
        lambda ctx: (_ for _ in ()).throw(ValueError("bad value")),
    )
    static_source = """$[Import* std]
$[Native value {Fn {'} Int} "errors.value" Static]
$[# VALUE [% {value}]]
"""
    with pytest.raises(lamlet.CheckError, match="bad value"):
        engine.compile(static_source)

    runtime_source = """$[Import* std]
$[Native value {Fn {'} Int} "errors.value" Runtime]
$[# getValue {^ {} {value}}]
"""
    instance = engine.compile(runtime_source).instance()
    with pytest.raises(lamlet.EvalError, match="bad value"):
        instance.call("getValue")


def test_a_callback_result_is_checked_against_the_declaration() -> None:
    engine = lamlet.Engine()
    engine.add_native("errors.type", lambda ctx: "not an Int")
    source = """$[Import* std]
$[Native value {Fn {'} Int} "errors.type" Runtime]
$[# getValue {^ {} {value}}]
"""
    instance = engine.compile(source).instance()
    with pytest.raises(lamlet.EvalError, match="does not conform"):
        instance.call("getValue")


def test_python_base_exceptions_propagate() -> None:
    class StopNow(BaseException):
        pass

    engine = lamlet.Engine()

    def stop(ctx: lamlet.NativeContext) -> int:
        raise StopNow("stop now")

    engine.add_native("errors.stop", stop)
    static_source = """$[Import* std]
$[Native stop {Fn {'} Int} "errors.stop" Static]
$[# VALUE [% {stop}]]
"""
    with pytest.raises(StopNow, match="stop now"):
        engine.compile(static_source)

    runtime_source = """$[Import* std]
$[Native stop {Fn {'} Int} "errors.stop" Runtime]
$[# stopIt {^ {} {stop}}]
"""
    instance = engine.compile(runtime_source).instance()
    with pytest.raises(StopNow, match="stop now"):
        instance.call("stopIt")


def test_first_base_exception_during_prelude_retry_is_preserved() -> None:
    class First(BaseException):
        pass

    class Second(BaseException):
        pass

    engine = lamlet.Engine()
    engine.add_package(
        "std",
        """$[# Int K::intType]
$[# Fn K::functionType]
$[Native value {Fn {'} Int} "std.value" Static]
$[# VALUE [% {value}]]
""",
    )
    calls = []

    def boom(ctx: lamlet.NativeContext) -> int:
        calls.append(len(calls) + 1)
        if len(calls) == 1:
            raise First("first")
        raise Second("second")

    engine.add_native("std.value", boom)
    with pytest.raises(First, match="first"):
        engine.compile("$[Import* std]\nThe value is $VALUE.\n")
    assert calls == [1, 2]


def test_catching_an_inner_base_exception_leaves_no_pending_error() -> None:
    class Inner(BaseException):
        pass

    inner = lamlet.Engine()

    def raise_inner(ctx: lamlet.NativeContext) -> int:
        raise Inner("inner")

    inner.add_native("inner.value", raise_inner)
    inner_source = """$[Import* std]
$[Native value {Fn {'} Int} "inner.value" Static]
$[# VALUE [% {value}]]
"""
    outer = lamlet.Engine()
    errors = []

    def read(ctx: lamlet.NativeContext) -> int:
        try:
            inner.compile(inner_source)
        except Inner as error:
            errors.append(str(error))
        return 1

    outer.add_native("outer.value", read)
    source = """$[Import* std]
$[Native value {Fn {'} Int} "outer.value" Static]
$[# VALUE [% {value}]]
The value is $VALUE.
"""
    doc = outer.compile(source)
    assert doc.render() == "The value is 1.\n"
    assert errors == ["inner"]


def test_a_nested_operation_cannot_consume_an_outer_interrupt() -> None:
    class First(BaseException):
        pass

    inner = lamlet.Engine()
    outer = lamlet.Engine()
    outer.add_package(
        "std",
        """$[# Int K::intType]
$[# Fn K::functionType]
$[Native value {Fn {'} Int} "std.value" Static]
$[# VALUE [% {value}]]
""",
    )
    calls = []
    completed = []

    def boom(ctx: lamlet.NativeContext) -> int:
        calls.append(len(calls) + 1)
        if len(calls) == 1:
            raise First("outer")
        inner.compile("The nested engine works.\n")
        completed.append("inner")
        return 1

    outer.add_native("std.value", boom)
    with pytest.raises(First, match="outer"):
        outer.compile("$[Import* std]\nThe value is $VALUE.\n")
    assert calls == [1, 2]
    assert completed == ["inner"]


def test_reentering_the_same_instance_is_reported() -> None:
    engine = lamlet.Engine()
    box = {}

    def reenter(ctx: lamlet.NativeContext) -> int:
        return box["instance"].call("f")

    engine.add_native("reenter", reenter)
    source = """$[Import* std]
$[Native reenter {Fn {'} Int} "reenter" Pure]
$[# f {^ {} {reenter}}]
"""
    instance = engine.compile(source).instance()
    box["instance"] = instance
    with pytest.raises(lamlet.EvalError, match="already being evaluated"):
        instance.call("f")


def test_a_callback_cannot_reenter_the_engine_while_it_is_checking() -> None:
    engine = lamlet.Engine()
    errors = []

    def reenter(ctx: lamlet.NativeContext) -> int:
        try:
            engine.compile("plain text\n")
        except lamlet.CheckError as error:
            errors.append(str(error))
        return 1

    engine.add_native("reenter.static", reenter)
    source = """$[Import* std]
$[Native read {Fn {'} Int} "reenter.static" Static]
$[# VALUE [% {read}]]
The value is $VALUE.
"""
    doc = engine.compile(source)
    assert doc.render() == "The value is 1.\n"
    assert len(errors) == 1
    assert "already checking" in errors[0]


def test_reentry_during_std_preparation_is_an_error_not_a_panic() -> None:
    engine = lamlet.Engine()
    engine.add_package(
        "std",
        """$[# Int K::intType]
$[# Fn K::functionType]
$[Native value {Fn {'} Int} "std.value" Static]
$[# VALUE [% {value}]]
""",
    )

    def reenter(ctx: lamlet.NativeContext) -> int:
        engine.compile("plain text\n")
        return 1

    engine.add_native("std.value", reenter)
    with pytest.raises(lamlet.CheckError, match="already checking"):
        engine.compile("$[Import* std]\nThe value is $VALUE.\n")


def test_reentry_guard_survives_a_snapshot_invalidation() -> None:
    engine = lamlet.Engine()
    engine.add_package(
        "std",
        """$[# Int K::intType]
$[# Fn K::functionType]
$[Native value {Fn {'} Int} "std.value" Static]
$[# VALUE [% {value}]]
""",
    )
    errors = []

    def reenter(ctx: lamlet.NativeContext) -> int:
        engine.add_native("dummy.value", lambda ctx: 1)
        try:
            engine.compile("plain text\n")
        except lamlet.CheckError as error:
            errors.append(str(error))
        return 1

    engine.add_native("std.value", reenter)
    doc = engine.compile("$[Import* std]\nThe value is $VALUE.\n")
    assert doc.render() == "The value is 1.\n"
    assert len(errors) == 1
    assert "already checking" in errors[0]


def test_native_registration_is_validated() -> None:
    engine = lamlet.Engine()
    with pytest.raises(TypeError):
        engine.add_native("", lambda ctx: 1)
    with pytest.raises(TypeError):
        engine.add_native("ok", 1)
    with pytest.raises(TypeError):
        engine.add_native("ok", lambda ctx: 1, capabilities="vault")
    with pytest.raises(TypeError):
        engine.add_native("ok", lambda ctx: 1, capabilities=[1])


def test_compile_inputs_are_validated() -> None:
    engine = lamlet.Engine()
    with pytest.raises(TypeError):
        engine.compile("", compile_inputs={1: 2})
    with pytest.raises(TypeError):
        engine.compile("", compile_inputs={"value": {1, 2}})


def test_engine_snapshots_isolate_native_registrations() -> None:
    engine = lamlet.Engine()
    engine.add_native("snapshot.value", lambda ctx: 1)
    source = """$[Import* std]
$[Native value {Fn {'} Int} "snapshot.value" Static]
$[# VALUE [% {value}]]
The value is $VALUE.
"""
    one = engine.compile(source)
    engine.add_native("snapshot.value", lambda ctx: 2)
    two = engine.compile(source)
    assert one.render() == "The value is 1.\n"
    assert two.render() == "The value is 2.\n"


def test_compile_inputs_with_the_default_engine_are_accepted() -> None:
    doc = lamlet.compile(
        "$[# answer 1]\nThe answer is $answer.\n",
        compile_inputs={"unused": 1},
    )
    assert doc.render() == "The answer is 1.\n"

    rendered = lamlet.render(
        "$[# answer 2]\nThe answer is $answer.\n",
        compile_inputs={"unused": 2},
    )
    assert rendered == "The answer is 2.\n"


def test_compile_interface_checks_without_implementations() -> None:
    source = """$[Import* std]
$[Native read {Fn {'} Int} "iface.read" Runtime]
$[# readIt {^ {} {read}}]
"""
    engine = lamlet.Engine()
    engine.set_require_linked(True)
    doc = engine.compile_interface(source)
    with pytest.raises(lamlet.LinkError):
        doc.instance()

    engine.add_native("iface.read", lambda ctx: 3)
    with pytest.raises(lamlet.LinkError):
        doc.instance()
    doc = engine.compile_interface(source)
    assert doc.instance().call("readIt") == 3


def test_python_does_not_link_opaque_native_types() -> None:
    source = """$[Import* std]
$[NativeType Secret "host.secret/type"]
$[Native read {Fn {'} Secret} "host.secret/read" Runtime]
"""
    engine = lamlet.Engine()
    engine.add_native("host.secret/read", lambda ctx: None)
    doc = engine.compile(source)
    with pytest.raises(lamlet.LinkError, match="host.secret/type"):
        doc.instance()

    engine.set_require_linked(True)
    with pytest.raises(lamlet.CheckError, match="host.secret/type"):
        engine.compile(source)


def test_interface_check_does_not_evaluate_static_natives() -> None:
    source = """$[Import* std]
$[Native value {Fn {'} Int} "iface.value" Static]
$[# VALUE [% {value}]]
"""
    engine = lamlet.Engine()
    engine.add_native("iface.value", lambda ctx: 3)
    with pytest.raises(lamlet.CheckError):
        engine.compile_interface(source)


def test_example_interface_checks_without_a_backend() -> None:
    interface = (
        Path(__file__).resolve().parents[2] / "examples" / "native_interface.lam"
    ).read_text()
    engine = lamlet.Engine()
    doc = engine.compile_interface(interface)
    assert doc is not None


def test_replacing_a_native_allows_its_finalizer_to_reenter_the_engine() -> None:
    engine = lamlet.Engine()
    events = []

    class Reentrant:
        def __call__(self, ctx: lamlet.NativeContext) -> int:
            return 1

        def __del__(self) -> None:
            events.append("dropped")
            engine.compile("The engine still works.\n")

    implementation = Reentrant()
    engine.add_native("finalizer.value", implementation)
    del implementation
    engine.add_native("finalizer.value", lambda ctx: 2)
    assert events == ["dropped"]
