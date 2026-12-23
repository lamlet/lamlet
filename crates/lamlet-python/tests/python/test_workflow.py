from lamlet import Engine, compile, render


SOURCE = """$[Import* std]
$[# {emit name n} f"{const $name = ${+ n 1};}"]
${emit "SIZE" 3}
"""


def test_target_workflow_from_proposal() -> None:
    doc = compile(SOURCE, filename="constants.lam")
    assert doc.render() == "const SIZE = 4;\n"
    instance = doc.instance()
    assert instance.call("emit", "LIMIT", 41) == "const LIMIT = 42;"
    assert instance.call("emit", "SIZE", 255) == "const SIZE = 256;"


def test_one_shot_render_and_engine_compile() -> None:
    assert render(SOURCE) == "const SIZE = 4;\n"
    assert Engine().compile(SOURCE).render() == "const SIZE = 4;\n"


def test_repeated_calls_reuse_one_instance() -> None:
    instance = compile(SOURCE).instance()
    for i in range(100):
        assert instance.call("emit", "VALUE", i) == f"const VALUE = {i + 1};"


def test_document_instances_are_independent() -> None:
    doc = compile(SOURCE)
    first = doc.instance()
    second = doc.instance()
    assert first.call("emit", "A", 1) == "const A = 2;"
    assert second.call("emit", "B", 2) == "const B = 3;"
