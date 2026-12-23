import gc
import queue
import threading

import lamlet


def test_probe_shares_state_and_survives_parent_deletion() -> None:
    probe = lamlet._native.Probe(1)
    child = probe.child()
    child.set(2)
    assert probe.get() == 2
    del probe
    assert child.get() == 2


def test_probe_rejects_another_thread() -> None:
    probe = lamlet._native.Probe(1)
    errors: list[BaseException] = []

    def use() -> None:
        try:
            probe.get()
        except BaseException as error:  # noqa: BLE001
            errors.append(error)

    thread = threading.Thread(target=use)
    thread.start()
    thread.join()
    assert len(errors) == 1
    assert isinstance(errors[0], lamlet.ThreadError)


def test_probe_can_be_created_and_used_on_workers() -> None:
    results: list[int] = []

    def work() -> None:
        probe = lamlet._native.Probe(7)
        probe.set(probe.get() + 1)
        results.append(probe.get())

    threads = [threading.Thread(target=work) for _ in range(4)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert results == [8, 8, 8, 8]


def test_probe_dropped_on_another_thread_does_not_crash() -> None:
    refs: queue.Queue[object] = queue.Queue()
    probe = lamlet._native.Probe(3)
    refs.put(probe)
    del probe

    def drop() -> None:
        ref = refs.get()
        del ref
        gc.collect()

    thread = threading.Thread(target=drop)
    thread.start()
    thread.join()
    assert not thread.is_alive()
