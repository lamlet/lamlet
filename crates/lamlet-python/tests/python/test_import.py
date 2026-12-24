import lamlet


def test_import_and_version() -> None:
    assert lamlet.__version__ == "0.4.4"
    assert issubclass(lamlet.ThreadError, lamlet.LamletError)
