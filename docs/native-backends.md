# Native backends and preparation inputs

This note records the design decisions for native interfaces implemented outside Lamlet, initially by
`lamlet-python`.

## Contract and implementation

A `[Native ...]` declaration is the authoritative contract for its API id: parameter types, result type, and
availability. The local name and documentation belong to the declaring scope, so the same API id may have
different local names or docs. A backend supplies only an implementation for that API id, together with its
version and runtime capabilities. It cannot change the contract.

- One API id has one contract throughout a check. Two declarations that disagree on parameters, result, or
  availability are an error.
- A registered native with full metadata keeps working as before. Where metadata and a declaration are both
  present they must still agree exactly.
- A backend may register an implementation without contract metadata. The declaration is then the only contract.
- Linking requires an implementation for every native API the program declares. `require_linked` controls
  whether checking requires it already.
- Interface-only checking accepts declarations without implementations and never calls them. A static region
  that calls a native still fails there, because preparing it requires the implementation.
- Capabilities stay host metadata for now; they do not require a syntax change. A future declaration annotation
  can move them into the contract if an interface needs to expose them.
- Preparation grants no capabilities. A `Static` native, or a `Pure` native used while checking, that requires
  a capability fails with a capability diagnostic; capabilities are granted per runtime instance.
- An implementation's version is part of the fingerprint. Hosts must change it when the observable behaviour, or
  the data captured by a static implementation, changes.

## Compile-time inputs

Compile-time parameters are explicit preparation inputs, separate from runtime inputs.

- They are plain data: they must be copyable as `Data`, so functions and opaque host values cannot be
  preparation inputs.
- A `Static` native reads them through its context during checking; a `Runtime` native reads the instance's
  runtime inputs. A `Pure` native sees whichever context applies at the stage being run.
- The input set is frozen for one check and is part of the document fingerprint. Cached `std` preparation must
  not cross different input sets.
- They do not change the language syntax. `[% {parameter}]` uses an ordinary `Static` native declaration.

## Python

Python is one backend:

```python
engine.add_native("app.config/size", lambda ctx: ctx.input("size"), version="1")
engine.compile(source, compile_inputs={"size": 41})
```

- The callback receives a `NativeContext` and the declared Lamlet arguments.
- The declaration decides availability; the backend cannot make a function callable at a different stage.
- Core checking still validates stage, argument and result conformance, capabilities, and budgets. Python
  exceptions become native-call diagnostics, not panics.
- Callback interruptions are scoped to the Python operation that entered Lamlet; a nested operation consumes
  only its own interruption.
- A `Static` or `Pure` callback may run more than once during a check (for example when preparing `std` falls
  back to a fresh check). Such callbacks must be deterministic and free of side effects.
- Callbacks run under the GIL on the owning thread. A callback may call back into the engine or a document, but
  it cannot start another check with the same engine while that engine is already checking; re-entering the
  same instance is an error, not a panic.
- Callbacks are held in Rust-side snapshots that are not part of CPython's cycle collector. A callback that
  captures its own `Engine`, `Document`, or `Instance` creates a reference cycle that Python cannot collect;
  avoid capturing handles in callbacks.
- Snapshots isolate compiled documents from later registrations. A document records the implementations and
  compile inputs it was checked with. Linking still uses the receiving engine's registry, but requires the
  recorded implementation versions and capabilities for every native the document uses; a document checked
  without an implementation must be rechecked. An interface check keeps the full engine native snapshot, while
  checking itself does not call implementations.

## Tooling

The interface is ordinary `.lam` source. A checker or language server can read the declarations, types, docs,
and imports without a Python runtime. Static native values need the backend when they are prepared. In the
Python binding, `Engine.compile_interface` is the interface-only check; in Rust it is
`Engine::check_interface`.
