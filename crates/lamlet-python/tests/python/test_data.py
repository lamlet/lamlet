import gc
import weakref

import pytest

import lamlet


SOURCE = "$[Import* std]\n$[# {echo x} x]\n"


def make_instance():
    return lamlet.compile(SOURCE).instance()


def test_lists_records_and_variants_round_trip() -> None:
    instance = make_instance()
    assert instance.call("echo", [1, "two", None]) == [1, "two", None]
    assert instance.call("echo", {"a": [1, 2], "b": True}) == {"a": [1, 2], "b": True}
    value = instance.call("echo", lamlet.Variant("some", [1, {"a": 2}]))
    assert isinstance(value, lamlet.Variant)
    assert value.tag == "some"
    assert value.payload == [1, {"a": 2}]


def test_empty_collections_and_unicode() -> None:
    instance = make_instance()
    assert instance.call("echo", []) == []
    assert instance.call("echo", {}) == {}
    assert instance.call("echo", {"Ω": ["héllo"]}) == {"Ω": ["héllo"]}


def test_records_come_back_sorted_by_label() -> None:
    instance = make_instance()
    result = instance.call("echo", {"b": 2, "a": 1})
    assert list(result) == ["a", "b"]


def test_shared_containers_are_not_cycles() -> None:
    instance = make_instance()
    shared = [1]
    result = instance.call("echo", [shared, shared])
    assert result == [[1], [1]]
    assert result[0] is not result[1]


def test_cycles_are_rejected_with_a_path() -> None:
    instance = make_instance()
    cycle: list[object] = []
    cycle.append(cycle)
    with pytest.raises(TypeError, match=r"argument 1\[0\].*contains itself"):
        instance.call("echo", cycle)
    record: dict[str, object] = {}
    record["self"] = record
    with pytest.raises(TypeError, match=r'argument 1\["self"\].*contains itself'):
        instance.call("echo", record)
    payload: list[object] = []
    variant = lamlet.Variant("some", payload)
    payload.append(variant)
    with pytest.raises(TypeError, match="argument 1#some"):
        instance.call("echo", variant)


def test_excessive_nesting_is_rejected() -> None:
    instance = make_instance()
    value: object = 1
    for _ in range(101):
        value = [value]
    with pytest.raises(TypeError, match="nesting exceeds"):
        instance.call("echo", value)


def test_bad_keys_and_labels_are_rejected() -> None:
    instance = make_instance()
    with pytest.raises(TypeError, match="dictionary keys must be strings"):
        instance.call("echo", {1: 2})
    with pytest.raises(TypeError, match="not a valid record field label"):
        instance.call("echo", {"bad key": 1})
    with pytest.raises(TypeError, match="not a valid variant alternative label"):
        instance.call("echo", lamlet.Variant("bad label", 1))
    with pytest.raises(TypeError, match=r'argument 1\[0\]\["bad key"\]'):
        instance.call("echo", [{"bad key": 1}])
    with pytest.raises(TypeError, match=r"argument 1\[0\]"):
        instance.call("echo", [lamlet.Variant("bad label", 1)])


def test_shared_expansion_hits_the_conversion_budget() -> None:
    instance = make_instance()
    value: object = 0
    for _ in range(30):
        value = [value, value]
    with pytest.raises(TypeError, match="conversion exceeds"):
        instance.call("echo", value)


def test_shared_lamlet_value_hits_the_conversion_budget() -> None:
    lines = ["$[Import* std]", "$[# a0 1]"]
    for index in range(1, 21):
        lines.append(f"$[# a{index} {{' a{index - 1} a{index - 1}}}]")
    lines.append("$[# {get ignored} a20]")
    instance = lamlet.compile("\n".join(lines) + "\n").instance()
    with pytest.raises(TypeError, match="conversion exceeds"):
        instance.call("get", None)


def test_deep_lamlet_result_is_rejected() -> None:
    source = (
        "$[Import* std]\n"
        "$[# {nest n} {!if {= n 0} {toData 1} {toData {' {nest {- n 1}}}}}]\n"
    )
    instance = lamlet.compile(source).instance()
    with pytest.raises(TypeError, match="nesting exceeds") as raised:
        instance.call("nest", 200)
    assert "result of `nest`" in str(raised.value)


def test_long_labels_are_bounded_in_conversion_errors() -> None:
    instance = make_instance()
    label = "a" * 100_000 + " "
    with pytest.raises(TypeError, match="not a valid record field label") as raised:
        instance.call("echo", {label: 1})
    message = str(raised.value)
    assert len(message) < 1_000
    assert "a" * 1_000 not in message


def test_long_valid_labels_round_trip() -> None:
    instance = make_instance()
    label = "a" * 100_000 + "b"
    assert instance.call("echo", {label: 2}) == {label: 2}
    result = instance.call("echo", lamlet.Variant(label, 1))
    assert result.tag == label
    assert result.payload == 1


def test_variant_cycle_is_visible_to_the_collector() -> None:
    class Marker:
        pass

    marker = Marker()
    marker_ref = weakref.ref(marker)
    payload = [marker]
    variant = lamlet.Variant("some", payload)
    payload.append(variant)
    del variant, payload, marker
    gc.collect()
    assert marker_ref() is None
