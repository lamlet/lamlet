# Python bindings

The package in `crates/lamlet-python/` exposes Lamlet's embedding surface to Python: check a document, prepare it,
create instances, call its functions, implement natives, and pass plain data. It uses the public
`lamlet::embed` API described in [embedding.md](embedding.md).

The package is not published to PyPI. Build it locally from this repository.

## Install

Requirements: CPython 3.11 or newer, Rust, and [Maturin](https://maturin.rs/).

```sh
cd crates/lamlet-python
maturin build --release --out dist
python -m pip install dist/lamlet-*.whl
```

The wheel is an `abi3` CPython wheel and needs neither Rust nor the Lamlet CLI at install or import time. A source
distribution builds the matching `lamlet` crate from the bundled source:

```sh
maturin sdist --out dist
python -m pip install dist/lamlet-*.tar.gz
```

An active virtual environment can instead install the extension in place with `maturin develop --release`.

## Checking and calling

```python
import lamlet

source = """$[Import* std]
$[# {emit name n} f"{const $name = ${+ n 1};}"]
${emit "SIZE" 3}
"""
doc = lamlet.compile(source, filename="constants.lam")
assert doc.render() == "const SIZE = 4;\n"

instance = doc.instance()
assert instance.call("emit", "LIMIT", 41) == "const LIMIT = 42;"
assert instance.call("emit", "SIZE", 255) == "const SIZE = 256;"
```

`filename` is used in diagnostics; it defaults to `<python>`. `lamlet.render(source, *, filename=None,
compile_inputs=None)` checks and renders in one call.

## Contracts

`Document.contract(name)` returns the host contract for one of the document's own top-level bindings
(inferred for ordinary bindings, declared for natives), and `Document.contracts()` returns all of them in name
order. A contract is a self-contained, read-only object; it needs no instance and can validate host data.

```python
SOURCE = """$[Import* std]
$[# {render data} {++ {.prefix data} {.name data}}]
"""
doc = lamlet.compile(SOURCE, filename="template.lam")
contract = doc.contract("render")
print(contract)
# render : forall a. a has .name : String, a has .prefix : String => Fn([a], String)
contract.validate({"prefix": "WBE", "name": "Box", "extra": True})  # extra fields are accepted

try:
    contract.validate({"prefix": "WBE", "name": 3})
except lamlet.ContractError as error:
    print(error.path)         # value.name
    print(error.expected)     # String
    print(error.received)     # Int
    print(error.required_by)  # template.lam:2:39 when known
```

`Contract` has:

| Member | Meaning |
|---|---|
| `name` | The binding's name |
| `doc` | The binding's doc string, when it has one |
| `signature` | The type and constraints (inferred, or declared for a native), without the binding name |
| `str(contract)` | The full signature, `name : ...` |
| `validate(*args)` | For a function, validate the call arguments. For a non-function, validate one value. |

A native binding's contract is emitted like any other top-level binding's. A polymorphic native declaration with
a type-parameter head (see [Natives](#natives)) yields a quantified signature, for example
`describe : forall a. Fn([a], String)`.

Contract validation checks required record fields, variant alternatives, and `Num`, `Ord`, `Eq`, and `Scalar`
constraints. A variable kept open accepts extra fields; an inferred closed record requires its exact field
set. The error is a `ContractError` (a `ValueMismatchError`, and therefore a `LamletError`) with `.path`, `.expected`, `.received`, `.message`, and
`.required_by` (a `SourceLocation` when the requirement has one; requirements in a closed record or an
explicitly ascribed type have no separate origin). Validation is structural: it does not reconstruct full
ground types, and it does not replace checking a document or the typed boundary of a native. It descends host
data at most 100 levels, matching the value-nesting limit of Python-to-Lamlet conversion.
See [embedding.md](embedding.md) for the matching Rust API.

## Natives

A native's contract is a Lamlet declaration; Python supplies only the implementation for its API id:

```python
SOURCE = """$[Import* std]
$[Native limit {Fn {'} Int} "app.config/limit" Static]
$[# LIMIT [% {limit}]]
The limit is $LIMIT.
"""

engine = lamlet.Engine()
engine.add_native("app.config/limit", lambda ctx: ctx.input("limit"))
doc = engine.compile(SOURCE, compile_inputs={"limit": 41})
assert doc.render() == "The limit is 41.\n"
```

`add_native(api_id, function, *, version="1", capabilities=None)` registers or replaces an implementation.
Later compilations see the change; documents already compiled keep their snapshot. The callback receives a
`NativeContext` followed by the declared Lamlet arguments. Arguments and the result use the value conversions
below; the declaration in Lamlet supplies the types. The callback cannot change the declared availability.

`add_native` registers an implementation by API id, which is also how a polymorphic native is implemented. A
polymorphic declaration uses a type-parameter head:

```python
SOURCE = """$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
$[# {one} {describe 1}]
$[# {text} {describe "x"}]
"""

engine = lamlet.Engine()
engine.add_native("host.poly/describe", lambda ctx, value: f"{type(value).__name__}:{value}")
doc = engine.compile(SOURCE)
assert doc.instance().call("text") == "str:x"
assert str(doc.contract("describe")) == "describe : forall a. Fn([a], String)"
```

The type parameter is unconstrained and may occur only in parameter positions; the result must be ground, so
declarations such as `identity : Fn([a], a)`, `reverse`, and `first` are rejected. A type parameter cannot
instantiate to a function type, a recursive type, an unregistered opaque type, a handler record (a record of
functions), or a type containing one. At runtime, ground argument positions and the ground result are checked;
a position that mentions a type parameter is not reconstructed, so the callback receives the converted value
as the program supplies it. Direct calls to generic bindings must satisfy their type-variable argument
positions in host code; those positions are not rechecked. No type-parameter constraints are available in this
version.

`NativeContext` has:

| Member | Meaning |
|---|---|
| `stage` | `"static"` during checking, `"runtime"` while executing |
| `api_id` | The id from the `[Native ...]` declaration |
| `capabilities` | A `frozenset` of capabilities granted to this evaluation |
| `input(key)` | A host input converted to Python; raises `KeyError` when absent |
| `has_input(key)` | Whether that input is present |

`compile_inputs` are the preparation inputs read by `Static` and `Pure` natives while checking. They are
snapshotted for the compilation and must be plain data; runtime inputs set with `Instance.set_input` are
separate. A `Runtime` native sees runtime inputs. Compilation inputs and each native's `version` are part of
the document fingerprint, so change the version when an implementation's observable static behaviour changes.

`engine.set_require_linked(True)` makes a missing implementation a `CheckError` at compile time. Otherwise
compiling still succeeds, and creating an instance fails with `LinkError`. `Instance.grant(name)` grants a
capability required by a native registered with `capabilities=[...]`; without it a call fails with an
`EvalError`. Preparation grants no capabilities, so a `Static` native, or a `Pure` native used during checking,
that requires one fails with a capability diagnostic.

Python does not expose opaque native types. A document whose native signatures use `[NativeType ...]` cannot be
linked from this binding; `set_require_linked(True)` reports the missing type registration while checking.

Python exceptions raised by a callback become native-call diagnostics: a `CheckError` during preparation or an
`EvalError` at runtime. Python `BaseException` subclasses that are not `Exception` subclasses, such as
`KeyboardInterrupt`, are re-raised to the Python caller. A callback may call back into the engine or a document,
but re-entering the same instance whose call is in progress raises a native error reporting that it is already
being evaluated; it does not panic.

An interruption belongs to the Python operation whose Lamlet call raised it. A nested operation on the same
thread consumes only its own interruption and leaves the outer operation's pending exception intact.

A `Static` or `Pure` callback may run more than once during one check (for example when preparing `std` falls
back to a fresh check). It must be deterministic and free of side effects.

`Engine.compile_interface(source, *, filename=None)` checks against native declarations without requiring or
calling implementations. It is the build-time and language-server path: a static native call still fails there,
because preparing it needs the implementation. A `Document` produced this way can be turned into an instance when
the engine already has the implementations; the document keeps the snapshot taken at the interface check.

## Engines, documents, and instances

An `Engine` owns the package, options, and budget configuration shared by the documents it checks. Creating an
engine is optional: `lamlet.compile` and `lamlet.render` use a per-thread default engine.

```python
engine = lamlet.Engine()
engine.add_package(
    "math_pkg",
    '$[Import* std]\n$[# {double x} {* x 2}]\n',
    exports=["double"],
)
doc = engine.compile('$[Import* math_pkg]\n${double 21}\n')
assert doc.render() == "42\n"
```

`add_package(name, source, *, exports=None)` supplies a package in memory; the binding never reads files.
`exports=None` exports every public top-level name, and an iterable exports those names explicitly. The source must
import `std` itself when it uses `std`.

Compiling captures an engine snapshot. Later `add_package`, `add_native`, `set_require_linked`,
`set_static_limits`, or `set_default_limits` calls affect only later compilations; existing documents keep their
snapshot and continue to create instances from it. Deleting the Python `Engine` does not invalidate its
documents.

A `Document` is immutable. `Document.render()` creates a fresh instance on every call; `Document.instance()`
returns an instance that can be reused for calls and for its own rendering.

`Instance` methods:

| Method | Meaning |
|---|---|
| `call(name, *args)` | Look up a static top-level binding and call it |
| `render()` | Evaluate and render this instance's document with the plain-text formatter |
| `evaluate()` | Evaluate every expression region; returns `(region index, value)` pairs |
| `set_input(key, value)` | Set a host input value |
| `remove_input(key)` | Remove a host input value |
| `set_time(unix_seconds)` | Set the `std.time` input |
| `grant(capability)` | Grant a capability required by native implementations |
| `reset()` | Release package and execution state; the next call reinitializes packages |
| `set_limits(limits)` | Set this instance's runtime budgets |

Inputs, time, and limits persist across calls and across `reset()`. `reset()` clears package and execution state,
not inputs. Setting an input only has an effect when a registered native reads that key. The built-in native
that reads an input is `std.time` (also set by `set_time`). The embedding guide's `set_input` behavior is
otherwise the same.

`Document.render()` always uses a fresh instance, so it has no inputs. Use `instance.render()` when the document
reads `std.time` or another input.

## Values

| Python value | Lamlet value |
|---|---|
| `None` | `Unit` |
| `bool` | `Bool` |
| `int` | `Int`, signed 64-bit |
| `float` | finite `Float` |
| `str` | `String` |
| `list` | `List` |
| `dict` with string keys | `Record` |
| `lamlet.Variant(tag, payload)` | variant `#tag` with its payload |

Records are converted at the boundary; returned record dictionaries are ordered by label because Lamlet records
are kept sorted by label. A `Variant` is a distinct class, never a dictionary; its `tag` and `payload` attributes
read its parts. `None` is the payload of a variant whose payload is `Unit`.

Python values are checked before conversion. `bool` is checked before `int` (Python's `bool` is an `int`
subclass), and out-of-range integers raise `OverflowError`. Non-finite floats, lone-surrogate strings, cycles,
nesting deeper than Lamlet's 100-level limit, unsupported Python values, invalid record labels, and invalid
variant labels raise `TypeError`; the message names the argument index and, where there is one, the field or list
path. Shared containers are not cycles and are converted separately. Conversion paths are bounded: a label in an
error shows at most 128 bytes and the whole path at most 512 bytes, with `...` marking a truncated part.

Each boundary operation bounds conversion work and size: at most 1,000,000 nodes and 64 MiB of string and label
bytes per call, input, or `evaluate()` operation. Shared Python containers and shared Lamlet values count every
time they are expanded, so an exponentially shared value raises `TypeError` instead of exhausting the process.

Lamlet functions, opaque native values, and `Type` values have no Python representation in this release and raise
`TypeError` when returned. `evaluate()` reports the same error with the region as its path. `render()` uses
Lamlet's plain-text formatter for scalar values, so a region whose value has no text form is a
`ValueMismatchError` from Lamlet rather than a Python conversion error. That error names the unsupported type
without displaying the value. Rendering has a cumulative 64 MiB text budget per call, covering literal
document text and the formatted text of every region; exceeding it raises `EvalError` with a `limit`
diagnostic, and string regions are not copied while the budget is checked.

## Errors

Every Lamlet failure is a `LamletError`:

| `lamlet::embed::ErrorKind` | Exception |
|---|---|
| `Check` | `CheckError` |
| `Link` | `LinkError` |
| `Runtime` | `EvalError` |
| `Value` | `ValueMismatchError` |
| `Registry` | `RegistryError` |
| `Internal` | `InternalError` |

`ThreadError` is raised for a handle used from a thread other than the one that created it. Invalid Python values
and integer overflow raise Python's builtin `TypeError` and `OverflowError`, not `LamletError`.

`str(error)` is Lamlet's rendered diagnostics. `error.kind` is the error kind string (`"check"`, `"link"`,
`"runtime"`, `"value"`, `"registry"`, `"internal"`, or `"thread"`). `error.diagnostics` is a list of `Diagnostic`
objects with `message`, `kind` (Lamlet's diagnostic kind, such as `"type"`, `"name"`, `"package"`, or `"limit"`),
and `location`. A `location` is `None` or a `SourceLocation` with `file`, `line`, `column`, `end_line`,
`end_column`, `start`, and `end`. An `InternalError` leaves its instance unusable; create a new one.

The missing binding, wrong arity, and wrong argument type for a concrete function signature are
`ValueMismatchError`. A generic function's signature is checked at runtime, so those failures can appear as
`EvalError`.

## Threads and the GIL

`Engine`, `Document`, and `Instance` handles belong to the Python thread that created them. Using one from another
thread raises `ThreadError` before its state is touched. Create separate engines and documents on each worker
thread instead; worker threads can each use the per-thread default engine. The binding does not release the GIL
while Lamlet runs, so a long check or call blocks other Python threads. Native callbacks run with the GIL held on
the owning thread. A callback may call back into the engine or a document; re-entering the same instance while
its call is in progress is reported instead of panicking. A callback cannot start another check with the same
engine while that engine is checking; use a different engine. Callbacks are stored in Rust-side snapshots, not
in CPython's cycle collector: a callback that captures its own `Engine`, `Document`, or `Instance` forms a
reference cycle that is not collected. Keep callbacks free of handle captures.

The wheel targets GIL-enabled CPython. Free-threaded CPython is not supported yet. Keep handles on their owner
thread: if the last Python reference is released on another thread, the binding leaks the native state rather
than running a non-`Send` destructor on the wrong thread.

## Limits

`lamlet.Limits` has `max_instructions`, `max_frames`, `max_stack`, `max_alloc_bytes`, `max_string_bytes`, and
`max_native_calls`. `Limits()` starts from Lamlet's runtime defaults; `Limits.preparation()` starts from the
static-preparation defaults. `Engine.set_static_limits(limits)` sets preparation budgets and
`Engine.set_default_limits(limits)` sets the runtime budget of instances created later;
`Instance.set_limits(limits)` sets one instance's budget. Limits persist across `reset()`.

Exhausting a preparation budget raises `CheckError` with a `limit` diagnostic; exhausting a runtime budget raises
`EvalError` with a `limit` diagnostic. `max_string_bytes` also bounds the standard `debug` formatter
(`K::debugString`): it stops with `EvalError` rather than building text past the limit.

## Benchmarks

`benchmarks/bench.py` measures the generator fixture from `tests/fixtures/generator.lam`. It reports cold compile
(a fresh Python process, compile only, including `std` preload), warm compile (a new document on an existing
engine), and repeated calls on one instance. If the `lamlet` CLI is on `PATH` (or passed with `--lamlet`), it also
reports the `lamlet batch` end-to-end time per call, which includes process and JSON overhead. It prints the
method, versions, and platform; timings are not gated.

## Not in this release

Function handles, opaque host objects, type descriptors, custom formatters, a Lamlet source builder,
cancellation, GIL release, sharing a document between threads, and free-threaded CPython are not part of this
release. The binding adds no Python feature to Lamlet itself; host functionality remains a native registered
through `lamlet::embed::NativeRegistry`.
