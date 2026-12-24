import gc
import queue
import threading

import lamlet


SOURCE = """$[Import* std]
$[# {emit name n} f"{const $name = ${+ n 1};}"]
${emit "SIZE" 3}
"""


def thread_error(action) -> BaseException:
    errors: list[BaseException] = []

    def run() -> None:
        try:
            action()
        except BaseException as error:  # noqa: BLE001
            errors.append(error)

    thread = threading.Thread(target=run)
    thread.start()
    thread.join()
    assert len(errors) == 1
    return errors[0]


def test_engine_document_and_instance_stay_on_their_owner_thread() -> None:
    engine = lamlet.Engine()
    doc = engine.compile(SOURCE)
    instance = doc.instance()
    for action in (
        lambda: engine.compile(SOURCE),
        lambda: doc.render(),
        lambda: doc.instance(),
        lambda: instance.call("emit", "X", 1),
    ):
        error = thread_error(action)
        assert isinstance(error, lamlet.ThreadError)
        assert error.kind == "thread"
        assert error.diagnostics == []


def test_workers_can_compile_independently() -> None:
    results: list[str] = []

    def work(index: int) -> None:
        doc = lamlet.compile(SOURCE)
        results.append(doc.instance().call("emit", f"N{index}", index))

    threads = [threading.Thread(target=work, args=(index,)) for index in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert sorted(results) == [f"const N{index} = {index + 1};" for index in range(4)]


def test_parent_deletion_leaves_children_usable() -> None:
    doc = lamlet.compile(SOURCE)
    instance = doc.instance()
    del doc
    assert instance.call("emit", "A", 1) == "const A = 2;"

    doc = lamlet.compile(SOURCE)
    instance = doc.instance()
    del instance
    assert doc.render() == "const SIZE = 4;\n"

    engine = lamlet.Engine()
    doc = engine.compile(SOURCE)
    del engine
    assert doc.render() == "const SIZE = 4;\n"


def test_dropping_a_document_on_another_thread_does_not_crash() -> None:
    refs: queue.Queue[object] = queue.Queue()
    doc = lamlet.compile(SOURCE)
    refs.put(doc)
    del doc

    def drop() -> None:
        ref = refs.get()
        del ref
        gc.collect()

    thread = threading.Thread(target=drop)
    thread.start()
    thread.join()
    assert not thread.is_alive()
