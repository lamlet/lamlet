"""Python bindings for Lamlet."""

from . import _native
from ._native import (
    CheckError,
    Diagnostic,
    Document,
    Engine,
    EvalError,
    InternalError,
    Instance,
    LamletError,
    Limits,
    LinkError,
    NativeContext,
    RegistryError,
    SourceLocation,
    ThreadError,
    ValueMismatchError,
    Variant,
    compile,
    render,
)

__version__ = _native.__version__

__all__ = [
    "CheckError",
    "Diagnostic",
    "Document",
    "Engine",
    "EvalError",
    "InternalError",
    "Instance",
    "LamletError",
    "Limits",
    "LinkError",
    "NativeContext",
    "RegistryError",
    "SourceLocation",
    "ThreadError",
    "ValueMismatchError",
    "Variant",
    "compile",
    "render",
]
