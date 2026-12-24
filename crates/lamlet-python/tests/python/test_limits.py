import pytest

import lamlet


TREE = '''$[Type {Tree a} rollTree unrollTree {Variant {' {Field "leaf" Unit} {Field "node" {Struct {' {Field "l" Tree} {Field "v" a} {Field "r" Tree}}}}}}]'''

DEBUG_SOURCE = (
    "$[Import* std]\n"
    + TREE
    + "\n"
    "$[# {dbl n} {fold {range 0 n} {rollTree {#leaf unit}} {^ {acc i} {rollTree {#node {. l acc v i r acc}}}}}]\n"
    "$[# {show n} {debug {dbl n}}]\n"
)

CHAIN_SOURCE = (
    "$[Import* std]\n"
    + TREE
    + "\n"
    "$[# {chain n} {fold {range 0 n} {rollTree {#leaf unit}} {^ {acc i} {rollTree {#node {. l acc v i r {rollTree {#leaf unit}}}}}}}]\n"
    "${chain 50000}\n"
)


def test_debug_string_stops_at_the_string_budget() -> None:
    instance = lamlet.compile(DEBUG_SOURCE).instance()
    instance.set_limits(lamlet.Limits(max_string_bytes=1024))
    with pytest.raises(lamlet.EvalError, match="debugString output exceeds the 1024-byte limit"):
        instance.call("show", 30)


def test_deep_variant_chain_is_released_at_the_boundary() -> None:
    instance = lamlet.compile(CHAIN_SOURCE).instance()
    with pytest.raises(TypeError, match="nesting exceeds"):
        instance.call("chain", 50000)
    with pytest.raises(TypeError, match="nesting exceeds"):
        instance.evaluate()
