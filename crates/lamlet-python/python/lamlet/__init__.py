"""Python bindings for Lamlet."""

from . import _native
from ._native import (
    CheckError,
    EvalError,
    InternalError,
    LamletError,
    LinkError,
    RegistryError,
    ThreadError,
    ValueMismatchError,
)

__version__ = _native.__version__

__all__ = [
    "CheckError",
    "EvalError",
    "InternalError",
    "LamletError",
    "LinkError",
    "RegistryError",
    "ThreadError",
    "ValueMismatchError",
]
