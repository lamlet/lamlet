# Embedding Lamlet in a Rust program

This guide is for a Rust program (a *host*) that uses Lamlet documents: it checks them, fills in their
computed values, calls their functions, and gives them functions of its own. Everything here is in one module,
`lamlet::embed`. The rest of the crate is internal and may change between minor versions.

The Python binding in `crates/lamlet-python/` exposes this embedding surface to Python; see
[python.md](python.md).

Four complete programs accompany this guide in `crates/lamlet/examples/`. They check their own output and run
in CI:

| Example | What the host does |
|---|---|
| [`host_text.rs`](../crates/lamlet/examples/host_text.rs) | Prepares a text: computed values, a host function, a picture the host turns into markup |
| [`host_build_check.rs`](../crates/lamlet/examples/host_build_check.rs) | Checks the Lamlet blocks of a Markdown file at build time, with errors at Markdown lines |
| [`host_curve.rs`](../crates/lamlet/examples/host_curve.rs) | Calls animation curves once per frame, with the time and other inputs passed in |
| [`host_threads.rs`](../crates/lamlet/examples/host_threads.rs) | Prepares documents on worker threads and collects the results |

Run one with `cargo run -p lamlet --example host_text`.

## 1. The shape of a host

```rust
use lamlet::embed::*;

let engine = Engine::new();                                       // std, plus the standard natives
let doc = engine.check(SourceFile::new("room.txt", source))?;     // 1. check: types, and static values
let text = doc.render(text)?;                                     // 2. use the prepared values
let mut instance = engine.instance(&doc)?;                        // 3. run what needs the runtime
let area = doc.binding("area")?;
let a: f64 = instance.call_typed(&area, (3.0, 4.0))?;
```

1. **Check.** `engine.check` parses the document and checks its types. It also computes everything that does not
   depend on the runtime (§2). A failure is an [`Error`](#7-errors) listing diagnostics.
2. **Use prepared values.** A checked `Document` lists its prose and regions in order, with the values computed
   so far.
3. **Run.** An `Instance` evaluates the rest and calls the document's functions, any number of times.

An engine is set up once and checks any number of documents. It checks `std` the first time it is needed,
and starts every later check from that state. A small document that imports `std` then checks in about
0.13 ms instead of 1.1 ms, with the same result as checking from scratch. Changing the engine's resolver, natives, or options makes it
check `std` again. A document can have any number of instances.

## 2. Documents

A document is prose with active regions. `doc.parts()` returns them in order:

| `Part` | Meaning |
|---|---|
| `Text { text, at }` | Prose (with `$$` already turned into `$`) |
| `Region { region, value }` | An expression region. `value` is `Some` if it was computed during the check. |
| `Declaration { region }` | A `$[# ...]`, import, macro, or native declaration. It has no value. |
| `Comment { text, at }` | A disabled region (`$;{...}`). Hosts normally skip it. |

Each `Region` has an `index` (its position among all regions), its type (`ty` as a `TypeDesc` when it is
ground, `type_text` always), and a `Location` with line, column, and byte offsets.

### Which regions are computed during the check

| Region | Computed during the check? |
|---|---|
| `$name`, naming a static binding | Yes |
| `$[% expr]` | Yes. The expression must not need runtime input. |
| `${f a b}` | No: it is a call, and calls run in an instance, even when they need no input |

A binding is static when it is a literal, a lambda, a `[% ...]`, or built from static parts (spec §5). So
`$[# total [% {fold xs 0 +}]]` followed by `$total` is prepared; `${fold xs 0 +}` is not.

### Rendering

`doc.render(format)` gives the prose with each region replaced by `format(region, value)`. A line that held
only declarations, comments, and spaces is removed, so the declarations at the top of a document leave no
blank lines. `text` is the formatter for plain text. It writes strings as they are, numbers and booleans in
their usual form, and fails on anything else.

```rust
let prose = doc.render(text)?;                          // fails if a region needs the runtime
let prose = doc.render_with(&mut instance, text)?;      // evaluates the document first
```

`doc.render_text(max_bytes)` and `doc.render_with_text(&mut instance, max_bytes)` render the
plain-text form of each region under a cumulative text budget. The budget covers literal document text as
well as formatted regions; exceeding it is an `ErrorKind::Runtime` error with a `limit` diagnostic. String
values are borrowed while the limit is checked, and a value without a text form is reported by its type
alone.

The formatter is where the host decides what values mean. A document can describe a picture as
`$[% {#picture {. file "garden.png" caption "Spring"}}]`, and the host's formatter turns that variant into an
image tag, a typesetter command, or a pause in speech. `host_text.rs` does this.

### Documents inside other files

When the Lamlet text comes from a larger file, such as a block in Markdown, give its starting position:

```rust
engine.check(SourceFile::new("chapter.md", block_text).at(40, 1))?;
```

Every location and diagnostic then names the line in `chapter.md`, not in the block.

### What else a document tells the host

- `doc.binding("name")` returns a static top-level binding: its value, type, and doc comment.
  `doc.bindings()` lists them all.
- `doc.contract("name")` returns the host contract of one of the document's own top-level value bindings
  (inferred for ordinary bindings, declared for natives); `doc.contracts()` lists them all. Contracts are
  described below.
- `doc.doc("name")` returns the doc comment of any name in scope.
- `doc.dependencies()` lists the packages the document loaded.
- `doc.fingerprint()` identifies the compiled program (source, packages, versions, natives, and the native
  registry snapshot used when checking), for caches.
- A checked `Document` records the native registry snapshot it was checked with, and its fingerprint includes
  it. `Engine::instance` links against the receiving engine's current registry, but rejects the document unless
  that registry provides the same implementation version and capabilities for every native the document uses.
  A document checked without an implementation must be rechecked. An interface check retains the engine's full
  snapshot even though checking itself uses metadata-only natives.

### Inferred host contracts

A contract is a self-contained description of the data a binding accepts. For an ordinary binding it is
inferred from the same `has` constraints as the function type; for a native declaration it is the declared
signature. It is not a ground `TypeDesc`: it keeps variables, constraints, resolved capability effects, and,
when known, the source locations of field requirements, and can be inspected without the checker or an
instance.

```rust
let doc = engine.check(SourceFile::new(
    "template.lam",
    "$[Import* std]\n$[# {render data} {++ {.prefix data} {.name data}}]\n",
))?;
let contract = doc.contract("render")?;
println!("{contract}");
// render : forall a. a has .name : String, a has .prefix : String => Fn([a], String)
```

A native binding's contract is emitted like any other top-level binding's. A declaration with a type-parameter
head yields a quantified contract, for example `describe : forall a. Fn([a], String)`; a monomorphic
declaration yields its ground signature.

The host can validate values before a call:

```rust
let data = record().field("prefix", "WBE").field("name", "Box").build()?;
contract.validate(&data)?;
contract.validate_args(&[data])?;                 // explicit call-argument form
```

- `validate(value)` checks one argument of a one-argument function, or a value of a non-function binding.
- `validate_args(&[value, ...])` checks function arguments and their count.
- `validate_value(value)` checks a value against the binding's full type.
- `contract.scheme()` returns the inspectable `TypeScheme`: variables, constraints, and type terms. To build
  tooling on contracts, use these values rather than parsing the printed signature.
- Validation returns a `ValidationError` with `.path`, `.expected`, `.received`, `.message`, and, when the
  requirement is attached to an inferred variable, `.required_by`. `Display` formats them like a diagnostic.
  A variable that the checker resolves to a closed record, or an explicitly ascribed function type, does not
  carry separate field provenance; `required_by` is then `None`.
  A nested failure looks like:

  ```text
  value.classes[3].members[2].name
    Expected String
    Received Int
    Required by template.lam:42:17
  ```

A variable with field constraints is an open record and accepts additional fields. A record that was inferred
or ascribed as a closed record accepts exactly its fields. Variables with no shape constraints accept any
value. Contracts are moved by value and are `Send + Sync`; they can be shared with worker threads.

Validation is structural, not a reconstruction of a ground type. It checks every required field, alternative,
and primitive constraint (`Num`, `Ord`, `Eq`, `Scalar`) against the supplied value. A function-typed position
accepts any callable value without checking its signature or arity, and a handler record must be a record whose
fields are callable. For a known closed variant, a full match must supply exactly its handler alternatives,
while a partial (`matchElse`) handler record may omit handlers but must not add alternatives the variant does
not have. It does not prove that two occurrences of the same variable have identical complete
concrete types: an empty list has no element type, a variant value does not expose all its alternatives, and
`Data` erases type structure. Validation descends through supplied data at most 100 levels, the same
value-nesting limit as `Data` conversion; unfolding a recursive type for that data does not consume additional
levels, and type-only unfolding has its own bound. Use contracts as a preflight for host data, not as a
replacement for checking a document or for a typed native call boundary.

Effects in a contract are the `Static`/`Runtime` capabilities resolved when the document was checked. Resolved
effects inside recursive type bodies are retained, and repeated uses of a recursive definition share one
thread-safe representation. The contract does not preserve an effect variable for a higher-order function
parameter, so a capability that depends on a supplied function is not shown. Derived equality of the exposed
types is syntactic: it includes variable indices, recursive-type names, provenance, and (for `HostContract`) the
binding name and documentation. Use a semantic comparison, not `==`, if you are implementing template
compatibility checking.

## 3. Instances

```rust
let mut instance = engine.instance(&doc)?;
instance.set_input("clock", 1.25)?;             // read by natives; stays until changed
instance.set_time(1_700_000_000);               // what std's `time` returns
instance.grant("network");                      // a capability natives may require
instance.set_limits(Limits { max_instructions: 1_000_000, ..Limits::default() });

let all: Vec<(u32, Value)> = instance.evaluate()?;           // every expression region, by index
let y: f64 = instance.call_typed(&curve, (0.5,))?;           // Rust arguments as a tuple, Rust result
let v: Value = instance.call(&curve, vec![Value::Float(0.5)])?;
```

- **Inputs live on the instance** and stay set between calls. A program calling a curve every frame changes
  one input and calls again; nothing is rebuilt.
- **`call_typed`** converts the arguments, checks them against the function's type, and converts the result. A
  wrong type is an error, never a wrong value.
- **Budgets** (`Limits`) bound every evaluation and call: instructions, call depth, stack, allocation, string
  size, and native calls. A failure returns nothing partial, and the instance stays usable.
- **Cancellation.** `instance.cancel_flag()` returns an `Arc<AtomicBool>`. Setting it from any thread stops the
  running call.

Calls are cheap. `host_curve.rs` measures about half a microsecond for a small curve in a release build.

### Running a document's tests

`lamlet::embed::testing` runs the tests a document binds to `_tests` (std's `!tests`, quick start §10) in any
host, with the host's natives, which `lamlet test` cannot register:

```rust
use lamlet::embed::testing::*;

let doc = engine.check(SourceFile::new("curves.test.lam", source))?;
let mut instance = engine.instance(&doc)?;
for report in run_tests(&doc, &mut instance, DEFAULT_TESTS)? {
    if !report.outcome.passed() {
        eprintln!("{}: {:?}", report.name, report.outcome);
    }
}
// Or the documents' `expect:` / `expect-error:` lines:
let problems: Vec<String> = check_expectations(&engine, SourceFile::new("page.lam", page));
```

- **Each test is one call** (`run_test`), under the instance's limits, with its own budget. A runtime error or
  an exhausted budget is that test's `Outcome::Errored`; the instance stays usable for the next test.
- **`Outcome`** is `Passed { checks }`, `Failed { checks, failures }` (the position and message of each failed
  check), `Errored(Error)`, `FailedAsExpected { message }`, or `ExpectedError { expected, got }` for a
  `!testFails` test whose body returned or failed differently. `passed()` is true for the first and fourth.
- **`tests(&doc, name)`** reads the list without running it, for a host that schedules tests itself.

## 4. Host functions

A host gives documents functions of its own, called *natives*. The Lamlet type comes from the Rust types:

```rust
let natives = engine.natives_mut();
natives
    .function("garden.count/leaves", |_ctx, (tree,): (String,)| Ok(tree.len() as i64))
    .pure()
    .doc("Fn([String], Int). Leaves on one of the garden's trees.")
    .register()?;
natives.function("garden.calendar/today", |ctx, ()| ctx.input_as::<i64>("day")).register()?;
```

The closure gets the native context and its arguments as one tuple (`()` for none). It returns
`Result<T, String>`, where an `Err` becomes a diagnostic naming the function and the calling line. When the
function may run is set on the builder:

A native callback may call back into the host, including the engine. It cannot start another check with the same
`Engine` while that engine is already checking a document; use a separate `Engine` for that.

| Builder | Callable | Use it for |
|---|---|---|
| `.pure()` | During the check (`[% ...]`) and at runtime | Deterministic functions: lookups, measurements |
| `.runtime()` (the default) | At runtime only | Anything that reads inputs or the outside world |
| `.static_()` | During the check only | Values fixed when the document is prepared |

`.capability("name")` additionally requires the instance to grant `name`.

### Declarations

A document has to declare the natives it uses. For natives registered with full metadata, the registry writes
those declarations:

```rust
let package = engine.natives().declarations("garden")?;   // Lamlet source, one declaration per native
let mut packages = MemoryResolver::new();
packages.add("garden", &package, Exports::All);
engine.set_resolver(packages);
// Documents write `$[Import* garden]` and call `{leaves "oak"}`.
```

Names come from the last part of the id: `garden.count/leaves` is `leaves`, and `make-widget` would be
`makeWidget`. Two natives with the same name are an error. The writer only emits full `NativeEntry` metadata,
which is monomorphic; a polymorphic declaration is written in source (see below).

### Implementations without metadata

A backend may supply only the implementation for an API id. The `[Native ...]` declaration in Lamlet source is
then the contract:

```rust
let mut natives = NativeRegistry::new();
natives.implement("garden.count/double", "1", vec![], |_, args| match &args[0] {
    Value::Int(n) => Ok(Value::Int(n * 2)),
    _ => Err("bad argument".into()),
})?;
```

A document declares `$[Native double {Fn {' Int} Int} "garden.count/double" Runtime]`. The declaration's
parameter, result, and availability types are used for checking and at the boundary; the implementation cannot
change them. The implementation's version and capabilities contribute to the fingerprint. Registering a full
`NativeEntry` still works and its metadata is checked against the declaration.

### Polymorphic declarations

A native may bind type parameters in its declaration head. The head's type parameters are unconstrained and
must be unique and used in the signature; they may occur in parameter positions only, and the result must be
ground:

```text
$[Import* std]
$[Native {describe a} {std::Fn {' a} std::String} "host.poly/describe" Pure]
```

The host registers only an implementation for the API id:

```rust
engine
    .natives_mut()
    .implement("host.poly/describe", "1", vec![], |_, _| Ok(Value::str("ok")))
    .expect("register native implementation");
```

A document can call `{describe 1}` or `{describe "x"}`, and `doc.contract("describe")` prints
`describe : forall a. Fn([a], String)`.

- Type parameters may not appear in the result. `identity : Fn([a], a)` and `Fn([], a)` are rejected;
  `reverse` and `first` are not expressible yet. No type-parameter constraints or constraint syntax are
  available in this version.
- A type parameter can instantiate only to a type the native boundary can carry: not a function type,
  recursive type, unregistered opaque type, or handler record (a record of functions), nor a type containing
  one. Opaque types reached through the signature or through an instantiation must be registered; linking
  checks the explicit signature ids and those recorded for instantiations.
- Register only an implementation (`implement` or `register_implementation`). Full metadata entries
  (`NativeEntry`) remain monomorphic; registering one for an id declared polymorphic is rejected, and
  `NativeRegistry::declarations` does not generate polymorphic declarations.
- At runtime, ground parameter positions and the ground result are checked. A parameter position that
  mentions a type parameter is not reconstructed; the callback receives the value the program supplies. A
  host that calls a generic binding directly must satisfy its generic argument positions itself; those calls
  are not rechecked against the scheme.
- Availability is unchanged: a `Runtime` polymorphic native is callable only at runtime, and its contract
  carries `!Runtime`.
- The crate-level compiled program (`lamlet::Program`) records one requirement per native API id in its
  `native_requirements`; each `NativeRequirement` carries a crate-root `NativeSignature`, either
  `Ground { params, ret }` or `Scheme { scheme, arity, opaque_types }` (where `opaque_types` lists the explicit
  opaque ids in the signature). It also has `native_opaque_types: Vec<Rc<str>>`, the opaque type ids reached
  through native type-variable instantiations during checking; linking an `Instance` requires both sets of ids
  to be registered (a missing id is a `Link` error). The embedding `Document` exposes contracts and the
  fingerprint, not the program; use the crate-level API if you need to inspect requirements.

`check_interface` accepts declarations without implementations. Linking an instance requires an implementation
for every declared native API and registration of every opaque type id the program records (explicit and
instantiation-reached); `Options::require_linked` makes the implementation requirement apply during checking as
well.
`NativeRegistry::set_implementation` replaces an implementation while keeping any registered contract metadata.

### Host objects

A Rust value can live inside Lamlet values as an opaque handle. Lamlet can store it and pass it back, but not
look inside it.

```rust
struct Tree { name: String }
impl NativeType for Tree { const TYPE_ID: &'static str = "garden.tree"; }

natives.opaque::<Tree>()?;
natives.function("garden.tree/plant", |_, (name,): (String,)| Ok(Opaque::new(Tree { name }))).register()?;
natives.function("garden.tree/name", |_, (t,): (Opaque<Tree>,)| Ok(t.name.clone())).register()?;
```

`Opaque<T>` derefs to `T`. The value is dropped when the last handle, in Rust or in Lamlet, is gone.

### Preparation inputs

A `Static` or `Pure` native may need explicit data while checking. `CompileInputs` supplies it for one check:

```rust
let mut inputs = CompileInputs::new();
inputs.set_input("limit", Value::Int(41)).unwrap();
let doc = engine.check_with(SourceFile::new("config.lam", source), &inputs)?;
```

The native reads the value with `ctx.input("limit")` during static preparation. Preparation inputs must be
plain data: functions and opaque host values are rejected. They are separate from the runtime inputs of an
instance, and they are part of the document's fingerprint and of the cache key for prepared `std` state.
`CompileInputs::from_inputs` builds several inputs in one step. `Engine::check` is the same as checking with no
preparation inputs. `check_source_with` and
`Prelude::with_inputs` are the corresponding low-level entry points. Preparation grants no capabilities, so a
preparation-stage native that requires one fails.

## 5. Checking at build time

`engine.check_interface(file)` checks a document against the natives' declarations only, and never calls them.
A build script or CI job can use it without the host's runtime (no device, no window, no network).
`host_build_check.rs` checks the blocks of a Markdown file this way.

One limit: a `[% ...]` that calls a native needs the native to run, so `check_interface` reports it as an
error.

## 6. Values

Lamlet values cross the boundary as `Value`, or as `Data`, a plain copy:

| | `Value` | `Data` |
|---|---|---|
| Holds functions and host objects | Yes | No (converting one is an error naming where it is) |
| Can be sent to another thread | No | Yes (`Send + Sync`) |
| Pattern matching in Rust | `Value::Record`, `Value::Variant`, `v.field("x")` | `Data::Record(BTreeMap)`, `Data::Variant(tag, payload)` |

`Data::from_value(&v)` and `data.to_value()` convert. Rust values convert directly where `call_typed` and
natives need them:

| Rust | Lamlet |
|---|---|
| `()`, `bool`, `i64`, `f64`, `String` | `Unit`, `Bool`, `Int`, `Float` (finite), `String` |
| `Vec<T>` | `List(T)` |
| `Option<T>` | `<none: Unit, some: T>` (std's option) |
| `(A, B)` | `{first: A, second: B}` (std's pair) |
| `Opaque<T>` | `Native("T::TYPE_ID")` |

Records are built with `record().field("name", "oak").field("height", 12.5).build()?`.

## 7. Errors

Every function returns `lamlet::embed::Error`. It displays as rendered diagnostics, implements
`std::error::Error`, and tells what went wrong:

| `err.kind()` | Meaning |
|---|---|
| `Check` | The document did not check: syntax, names, types, stages, packages, or a failure while preparing |
| `Link` | An instance could not be made: a native the document declares is not registered, or differs |
| `Runtime` | Evaluation or a call failed: a runtime error, an exhausted budget, or cancellation |
| `Value` | A value crossing the boundary had the wrong type (an argument, a result, a region for `render`) |
| `Registry` | A native or host type could not be registered |
| `Internal` | A bug: Lamlet or a native panicked. The panic was caught. |

`err.diagnostics()` gives the details, and `err.locations()` gives each diagnostic's file, line, and column.
After an `Internal` error, the instance it happened in is unusable; create a new one. (Rust's default panic hook
still prints the panic message to stderr.)

## 8. Threads

`Engine`, `Document`, and `Instance` stay on the thread that created them. To prepare documents in parallel,
give each worker thread its own engine, built by one shared function. Send results back as plain values:
rendered `String`s, `Data`, or your own types. `host_threads.rs` shows this. A `HostContract` is independent of
the document and is `Send + Sync`, so contracts can be moved or shared separately from the document.

Sharing one checked document between threads is not yet available (section 10).

## 9. Untrusted documents

A document cannot crash the host or run forever:

- **Evaluation** is bounded by `Limits`, and preparation by `Options::static_limits`.
- **Checking** is bounded by limits on source nesting, expression nesting, macro expansion, and type size and
  depth (spec §7.1). Exceeding one is a `limit` diagnostic.
- **Panics** are caught (`Internal`). A fuzzer in `cargo test` looks for inputs that panic.

The slowest input found so far takes about 1.2 seconds (release build) to reach the macro expansion budget.
Hosts that accept documents from untrusted sources should also cap their size, and can run checks on a worker
thread.

## 10. Not yet available

- Sharing documents between threads, and storing compiled documents so they need no rechecking.
- More than one diagnostic per check, and stable error codes.
- JSON conversion in the library. The CLI's JSON encoding is not yet exposed.
