# Native backends and preparation inputs

This note records the design decisions for native interfaces implemented outside Lamlet, initially by
`lamlet-python`.

## Contract and implementation

A `[Native ...]` declaration is the authoritative contract: name, API id, parameter types, result type,
availability, and documentation. A backend supplies only an implementation for that API id, together with its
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
- Callbacks run under the GIL on the owning thread. Re-entering an engine or document is allowed only when its
  state is not borrowed; re-entering the same instance is an error, not a panic.
- Snapshots isolate compiled documents from later registrations. A document keeps the implementations and
  compile inputs it was checked with.

## Tooling

The interface is ordinary `.lam` source. A checker or language server can read the declarations, types, docs,
and imports without a Python runtime. Static native values need the backend when they are prepared. In the
Python binding, `Engine.compile_interface` is the interface-only check; it is also available from the CLI as
`lamlet check` and from Rust as `Engine::check_interface`.
