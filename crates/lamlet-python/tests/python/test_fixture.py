from pathlib import Path

import lamlet


FIXTURE = (Path(__file__).resolve().parents[1] / "fixtures" / "generator.lam").read_text(encoding="utf-8")


def make_instance():
    return lamlet.compile(FIXTURE, filename="generator.lam").instance()


def test_generator_fixture() -> None:
    instance = make_instance()
    rows = [{"name": "A", "value": 1}, {"name": "B", "value": 2}]
    assert instance.call("file", rows) == "const A = 1;\nconst B = 2;\n"


def test_two_files_from_one_checked_document() -> None:
    instance = make_instance()
    first = [{"name": "A", "value": 1}]
    second = [{"name": "B", "value": 2}]
    assert instance.call("file", first) == "const A = 1;\n"
    assert instance.call("file", second) == "const B = 2;\n"


def test_generator_fixture_unicode_and_empty_input() -> None:
    instance = make_instance()
    assert instance.call("file", []) == ""
    assert instance.call("file", [{"name": "Ω", "value": -1}]) == "const Ω = -1;\n"
