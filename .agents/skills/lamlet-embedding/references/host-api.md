# Embedding Lamlet (Rust host API) and the CLI

## CLI (`crates/lamlet-cli`, binary `lamlet`)

```sh
cargo build --release
./target/release/lamlet eval FILE.lam                  # check then evaluate; JSON on stdout
./target/release/lamlet check FILE.lam                 # types and stages only
./target/release/lamlet FILE.lam                       # the document, each region's value filled in
./target/release/lamlet build FILE.lam --to ir --prepared   # the IR before evaluation: static values, runtime holes
./target/release/lamlet call FILE.lam area 3 4         # call a static top-level function with JSON arguments
./target/release/lamlet test PATH...                   # run each file's `_tests` and expect: lines; exit 1 on failure
./target/release/lamlet batch REQUEST.json             # several documents/packages in one request
./target/release/lamlet fmt FILE.lam... [--check]      # lay out the code (format::format_document); --check lists, exit 1
#   options: --package NAME=PATH   --input KEY=JSON   --require-linked   --max-instructions N
```

JSON encoding of values:

| Lamlet value | JSON |
|---|---|
| Records | objects |
| Variants | `{"tag": label, "value": payload}` |
| Lists | arrays |
| Unit | `null` |
| Functions | their display string |

Exit codes are nonzero on failure, and diagnostics go to stderr.

## Embedding surface (`lamlet::embed`)

The supported API for hosts. Everything a host needs is re-exported from this one module.

```rust
use lamlet::embed::*;

let mut engine = Engine::new();                               // std package + std natives
engine.natives_mut().register_fn("host.counts/leaves", vec![TypeDesc::String], TypeDesc::Int,
    Availability::Pure, |_ctx, args| Ok(Value::Int(42)))?;     // Pure: callable during preparation
let doc = engine.check(SourceFile::new("story.md", text).at(40, 1))?; // diagnostics point at line 40+

for part in doc.parts() {                                      // Text, Comment, Declaration, Region
    if let Part::Region { region, value } = part { /* value: None = residual (runtime) */ }
}
let prose = doc.render(text)?;                                 // values spliced in; declaration-only lines dropped
let mut inst = engine.instance(&doc)?;
inst.set_input("clock", 1.25)?;                                // inputs persist between calls
let prose = doc.render_with(&mut inst, text)?;                 // evaluates residual regions first
let bounded = doc.render_with_text(&mut inst, 1 << 20)?;       // bounded plain text; strings are borrowed
let curve = doc.binding("ease")?;                              // static top-level binding
let y: f64 = inst.call_typed(&curve, (0.5,))?;                 // args checked against the binding's type
let data = Data::from_value(&value)?;                          // plain, Send + Sync; no functions/opaques
```

- **Static or residual.** A region is computed during the check when it is `$name` (a static binding) or
  `$[% e]`. A `${...}` region is an application and is evaluated at runtime, even with no inputs.
- **Errors.** One `Error` type with `kind()` (`Check`, `Link`, `Runtime`, `Value`, `Registry`, `Internal`),
  `diagnostics()`, `locations()`, and `Display`. `Internal` means a caught panic (a bug in Lamlet or in a
  host native). The instance it happened in is unusable, so create a new one. The default panic hook still prints
  the panic to stderr.
- **Hostile input.** No document can crash the host: types are limited to 100 levels and 100,000 parts, and
  budgets bound evaluation and macro expansion. The slowest input found while fuzzing takes about 1.2 seconds
  (release build) to reach the macro size budget. Hosts that accept untrusted documents should also cap their
  byte size.
- **Conversions.** `IntoLamlet`/`FromLamlet` for `()`, `bool`, `i64`, `f64` (finite only), `String`, `Vec<T>`,
  `Option<T>` (std's `<none, some>`), `(A, B)` (std's `{first, second}`), `Value`, and `Data`. Records:
  `record().field("x", 1i64).build()?`.
- **Rendering limits.** `render_text` and `render_with_text` render plain scalars under a cumulative text
  budget that includes literal document text. They borrow string values while checking the budget and report a
  value without a text form by its type alone. Exceeding the budget is an `ErrorKind::Runtime` error with a
  `limit` diagnostic.
- **Typed natives.** The signature comes from the closure's Rust types; arguments arrive as a tuple:

  ```rust
  struct Tree { name: String }
  impl NativeType for Tree { const TYPE_ID: &'static str = "host.garden/tree"; }

  let r = engine.natives_mut();
  r.opaque::<Tree>()?;                                          // register the opaque type first
  r.function("host.counts/leaves", |_, (name,): (String,)| Ok(42i64)).pure().doc("Fn([String], Int). ...").register()?;
  r.function("host.garden/plant", |_, (name,): (String,)| Ok(Opaque::new(Tree { name }))).register()?; // Runtime
  r.function("host.clock/now", |ctx, ()| ctx.input_as::<f64>("clock")).capability("clock").register()?;
  let package = r.declarations("host")?;                        // Lamlet source: [NativeType]/[Native] stubs with docs
  ```

  Add `package` to a `MemoryResolver` (`resolver.add("host", &package, Exports::All)`), and documents use
  `[Import* host]`. Names come from the id's last segment (`make-widget` → `makeWidget`, type `widget` →
  `Widget`). `Opaque<T>` derefs to `&T`; `T`'s `Drop` runs when the last handle is gone.
  The builder registers a full monomorphic `NativeEntry`; for a polymorphic declaration, write the source
  declaration by hand and register only an implementation with `implement` (below).
- **Build-time check.** `engine.check_interface(file)` checks declarations and native metadata without calling
  implementations. A `[% ...]` that calls a native fails it, because preparation needs the implementation.
- **Inferred contracts.** `doc.contract("name")` / `doc.contracts()` return self-contained `HostContract`s for
  the document's own top-level values. Display one with `println!("{contract}")`; validate with
  `contract.validate(&value)` (one argument of a one-argument function, or a plain value),
  `contract.validate_args(&[value, ...])`, or `contract.validate_value(&value)`. `ValidationError` has `path`,
  `expected`, `received`, `message`, and `required_by`; contracts are `Send + Sync`. Validation is structural,
  not a ground-type reconstruction, and does not validate function-typed arguments.

## Library internals (`crates/lamlet`, no dependencies)

The functions below are what `lamlet::embed` is built on. They are not covered by the stability promise.


```rust
use lamlet::*;                       // check_document, Instance, NativeRegistry, MemoryResolver, HostContext, Limits, Value, Exports
use lamlet::value::{display, List};  // display(&Value) -> String
use lamlet::types::TypeDesc;
use lamlet::syntax::Availability;    // Pure | Static | Runtime
use std::rc::Rc;

let mut resolver = MemoryResolver::new();                 // std is always available
resolver.add("mylib", "$[Import* std] $[# {twice x} {* 2 x}]", Exports::All); // `_names` stay private

let mut natives = NativeRegistry::new();                  // includes std.time/now
natives.register_fn("app.clock/now", vec![], TypeDesc::Float, Availability::Runtime,
    |ctx, _args| ctx.input("clock"))?;                    // natives read only explicit inputs
let natives = Rc::new(natives);

let doc = check_document("doc.lam", source, resolver.into_rc(), natives.clone(), &Options::default())
    .map_err(|f| f.render())?;                            // types, stages; [% ...] already ran
let mut inst = Instance::new(doc.program.clone(), natives).map_err(|d| d.render(&doc.sources))?;

let ctx = HostContext::default().with_input("clock", Value::Float(1.5)).with_time(1_700_000_000).grant("cap");
let regions: Vec<(u32, Value)> = inst.evaluate(ctx.clone(), Limits::default())?;   // every expression region
let f = doc.static_binding("twice").unwrap().clone();                               // static top-level values
let v = inst.call(&f, vec![Value::Int(21)], ctx, Limits::default())?;              // call any function value
```

### Facts to rely on

- **Compile once, run many times.** `Document`/`Program` are immutable. An `Instance` can evaluate or call any
  number of times, and two instances can share one program. A failed evaluation does not corrupt the next one.
- **Static bindings.** `doc.static_bindings` gives each binding's name, type string, `ty_desc`, value, and doc.
  Use it to check that a document defines what the host expects.
- **Prepared output.** `lamlet::embed`'s `Document::parts()` gives the prose, comments, declarations, and
  regions in order, each region with its prepared value (or none, when it is evaluated at runtime).
- **Constructing values in Rust.** Use `Value::record(vec![(Rc::from("x"), v)])` (fields are sorted
  automatically), `Value::variant("some", v)`, `Value::str("s")`, and
  `Value::List(List::from_vec(...))`.
- **Reading values in Rust.** Use `v.field("x")`, and match on `Value::Variant(x)` to get `(&x.0, &x.1)`.
- **Limits.** `Limits` caps instructions, frames, stack, allocation, string size, and native calls. Runtime
  defaults are in `Limits::default()`; preparation uses `Limits::static_default()`.
- **Cancellation.** `inst.cancel_flag()` returns an `Arc<AtomicBool>` that stops a running evaluation.
- **Native contracts.** A native is declared in source as
  `[Native name {Fn {' A B} R} "api-id" Pure|Static|Runtime]`, or with a type-parameter head
  `[Native {name a b} {Fn {' a b} String} "api-id" Pure|Static|Runtime]`. The declaration supplies the
  contract. If the registry also has metadata for the id it must match (types and availability). A backend may
  supply only an implementation with `natives.implement(api_id, version, capabilities, callback)` (or
  `register_implementation`), or a full `NativeEntry`. Full metadata is monomorphic; a full entry for an id
  declared polymorphic is rejected, and `declarations()` writes only monomorphic declarations.
  In a type-parameter head, the parameters are unconstrained and must be unique and used in parameter
  positions; the result must be ground (`identity`, `reverse`, and `first` are rejected), and the parameters
  cannot instantiate to function types, recursive types, unregistered opaque types, or handler records (nor
  types containing them). At runtime, ground parameter positions and the ground result are checked; a
  type-variable position is not reconstructed, so direct host calls to generic bindings must satisfy those
  positions themselves. Native bindings have host contracts like other top-level bindings; a polymorphic one
  prints e.g. `describe : forall a. Fn([a], String)`.
  Linking requires an implementation for every declared native API; it also requires every explicit opaque type
  id in the declared signature, and every opaque type id in `Program::native_opaque_types` (reached through
  type-variable instantiations during checking), to be registered with `register_type`. `set_implementation`
  replaces an implementation while keeping registered metadata.
  Function-typed native arguments are not supported in v1. Opaque host types are declared with
  `[NativeType T "type-id"]` plus `NativeRegistry::register_type`.
- **Native requirements.** `Program::native_requirements` holds one `NativeRequirement { api_id, availability,
  signature }` per declared native API id. `NativeSignature` is `Ground { params, ret }` for a bare-name
  declaration or `Scheme { scheme, arity, opaque_types }` for a type-parameter head; `scheme` is the
  `TypeScheme` printed by contracts, `arity` is the number of outer function arguments, and `opaque_types`
  lists the opaque type ids named explicitly in the declared signature. `Program::native_opaque_types` lists
  the opaque type ids reached through native type-variable instantiations during checking; `Instance` linking
  requires those, and the explicit ids in ground or `Scheme` signatures, to be registered (a missing id is a
  `Link` error). The VM checks only ground parameter positions and the ground result.
- **Native values.** `lamlet::value::NativeFn` carries `name`, `api_id`, `arity`,
  `param_checks: Vec<Option<TypeDesc>>`, `ret`, and `availability`. A `None` entry in `param_checks` marks a
  parameter position that mentions a type parameter and is not reconstructed at runtime; a ground position
  carries its `TypeDesc`.
- **Preparation inputs.** `CompileInputs::set_input` stores plain data (validated and canonicalized through
  `Data`); `engine.check_with(file, &inputs)` exposes it to `Static`/`Pure` natives through `ctx.input` during
  checking. Inputs are separate from instance inputs, are part of the document fingerprint, and key the cached
  `std` preparation. Preparation grants no capabilities. `check_document_with`, `check_source_with`, and
  `Prelude::with_inputs` are the low-level forms.
- **Document snapshots.** A checked `embed::Document` records the `Rc<NativeRegistry>` it was checked with and
  its fingerprint. `engine.instance(&doc)` links against the receiving engine's current registry, but requires
  that it provide the same implementation versions and capabilities for every native the document uses; a
  document checked without an implementation must be rechecked. Interface checks retain the full engine registry
  as of the check, so an interface-checked document can link when implementations already existed, and its
  fingerprint includes that registry's implementation versions and capabilities.
- **Interface-only checking.** `natives.interface_only()` keeps the metadata without implementations.
  `Options { require_linked: true, .. }` fails checking on unregistered natives.
