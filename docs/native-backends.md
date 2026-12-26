# Native backends and preparation inputs

This note records the design decisions for native interfaces implemented outside Lamlet, initially by
`lamlet-python`.

## Contract and implementation

A `[Native ...]` declaration is the authoritative contract for its API id: parameter types, result type, and
availability. The local name and documentation belong to the declaring scope, so the same API id may have
different local names or docs. A backend supplies only an implementation for that API id, together with its
version and runtime capabilities. It cannot change the contract.

- One API id has one contract throughout a check. Two declarations that disagree on parameters, result,
  availability, or type-parameter structure are an error. Type-parameter names are local, so declarations that
  differ only in those names agree.
- A registered native with full metadata keeps working as before. Where metadata and a declaration are both
  present they must still agree exactly. Full metadata remains monomorphic and cannot declare a polymorphic
  native.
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

## Polymorphic declarations

A declaration head may bind type parameters, for example
`[Native {describe a} {Fn {' a} String} "host.poly/describe" Pure]`. A bare name is a monomorphic declaration.
The type parameters are unconstrained and local to the declaration:

- They must be distinct from each other and from the binding name, and each must occur in the signature.
- They may occur in parameter positions but not in the result. The result must be ground, so
  result-polymorphic declarations such as `identity` (`Fn([a], a)`) and `Fn([], a)` are rejected, as are
  `reverse` and `first`. A declaration such as `describe : Fn([a], String)` is accepted even if its
  implementation always returns the same string.
- A type parameter can instantiate only to a type the native boundary can carry: not a function type,
  recursive type, handler record (a record of functions), or unregistered opaque type, nor a type containing
  one. Opaque types reached through the signature or through an instantiation still need registration: a
  scheme's `opaque_types` lists the explicit ids, `Program::native_opaque_types` lists the ids reached through
  instantiations, and linking checks both.
- The boundary checks ground parameter positions and the ground result. A parameter position that mentions a
  type parameter is not reconstructed at runtime. The checker enforces it at checked Lamlet calls; a host that
  calls a generic binding directly must satisfy the generic argument contract itself (for example, it must
  pass a list, not an `Int`, for a `List a` parameter) because that runtime check is skipped. The
  implementation receives the value the program supplies.
- A polymorphic native is registered with an implementation only: `NativeRegistry::implement` or
  `register_implementation` in Rust, `add_native` in Python. A full `NativeEntry` is rejected for an id
  declared polymorphic, and `NativeRegistry::declarations` writes only monomorphic declarations.
- A native binding has a host contract like any other top-level binding; a polymorphic one prints with ASCII
  `forall` and `=>`, for example `describe : forall a. Fn([a], String)`. `NativeRequirement::signature` carries
  either a ground signature or a scheme.
- Availability is part of the contract and is unchanged for type-parameter heads: a `Runtime` polymorphic
  native is not callable during preparation, and its contract carries `!Runtime`.

Constraints on type parameters are not part of this milestone.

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
