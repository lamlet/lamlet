# Design rationale

The governing question: what is the smallest coherent functional language that can compute a host's
descriptions (such as an animated, narrated presentation) without putting presentation semantics into the
language? Each decision below records the alternatives that were considered.

## D1. Every primitive is an ordinary value with an ordinary type

**Decision.** There are no special bindings. Every `K` primitive has an ordinary, possibly constrained, type
scheme. When an operation needs static information (a field name, an alternative, a recursion target), the
information is *syntax*:

- `.l`, `.l=`, `#l` for fields and alternatives
- `{. ...}` for record literals
- `{' ...}` for list literals
- `{^ self ...}` for recursion

The alternative is to put the requirement into a scheme as a constraint, as `K::match` does with its case
constraint.

**Why.** A function's meaning should not depend on how it is spelled at the call site. Wrapping a primitive in a
lambda, aliasing it, or passing it to a higher-order function must preserve its behavior and its type. Labels
are static by construction (they are tokens), so no "this argument must happen to be a compile-time constant"
rule is needed.

**Alternatives considered.**

- *Primitives that take static arguments, such as `{get r "field"}` with a String.* These become intrinsics that
  cannot be wrapped (`{^ {r k} {get r k}}` cannot be typed), and they need dependent typing in disguise.
- *Dependent function types.* That would be unrestricted dependent typing, which is out of scope.

## D2. No variadic functions; one list literal

**Decision.** Operators are binary, collection functions take Lists, and `{' ...}` is the only variable-length
form. Heterogeneous formatting is done by templates, `f"{...}"`, whose holes are typed one by one *because it is syntax*.

**Why.** A variadic calling convention needs a flag in function types, special unification between variadic and
fixed arities, and, for heterogeneous arguments, something like rank-2 argument vectors. Such a function cannot
be written by users, stored, or passed where a list function is expected.

**Alternatives considered.**

- *Record-based argument packs.* These need records with optional fields.
- *Implicit currying.* This changes exact-arity evaluation and error behavior.
- *Homogeneous variadics only.* These still need the calling-convention flag.

**Cost.** Code like `{+ 1 2 3}` must nest, or use `fold`.

## D3. Structural records and labeled variants

**Decision.**

- Records `{l: τ}` are closed in their literal type. Field access is row-polymorphic through constraints.
- Variants `<l: τ>` are eliminated by `K::match` with a record of handlers. Its typing relation is solved in
  whichever direction information arrives: from the variant, or from the handler record.
- Option, Pair, Never, and Latex are library definitions.

**Why.** Labeled variants allow two alternatives of the same type (`#left 1` versus `#right 1`), and they compose
with first-class functions.

**Alternatives considered.**

- *Unions indexed by type (`Union Int String`).* These cannot hold two alternatives of the same type, and they
  force injection and projection to take Type arguments. That is D1's problem again.
- *Nominal wrapper types with a tag registry.* They need global mutable registration, which makes type
  construction order-dependent.

**Limitation.** An unannotated top-level `#tag` defaults to the closed variant of what it has seen, just as `Num`
defaults to Int. *Abstract* types, with a hidden representation, would need module-private constructors; they
are future work.

## D4. Recursion is a binding form

**Decision.** `{^ name {params} body}` binds `name`, monomorphically, to the function itself. The compiler emits
a `SelfClosure` instruction, so the closure never captures itself.

**Why.**

- In a typed call-by-value calculus with exact arity, a generic fixpoint combinator cannot have an ordinary type
  over all arities.
- A builder-based `fix` needs a special typing rule, runs again on each use, and has an "used while being
  constructed" failure mode.
- Making a closure refer to itself through its frame keeps reference counting acyclic, at no cost.

**Sugar.** `[# {f x} body]` is `[# f {^ f {x} body}]`. The head declares `f`, so in the body `f` is the function
being defined, as with Scheme's `define` or Python's `def`, and recursion needs no second spelling of the name.
This differs from the plain form exactly when `f` shadows an outer binding: `[# {g x} {+ {g x} 1}]` calls
itself, while `[# g {^ {x} {+ {g x} 1}}]` wraps the outer `g`, because a plain binding's expression cannot see
the name it binds. Both are deliberate: the function form defines, and the plain form extends. It is pure
syntax: the reader produces the same lambda, and the checker has no rule for it. One `[# ...]` may also
hold several bindings (`[# a 1 b 2]`), which is the same as one declaration per binding; a function head's body
ends at its first expression, so the forms stay unambiguous without separators.

**Limitation.** There is no mutual recursion. It can be encoded by dispatching on a variant tag inside one
function. `letrec` groups are future work.

## D5. One eliminator per native data type; laziness only through lambdas

**Decision.**

- The eliminators are `K::caseBool`, `K::caseList`, and `K::match`; each takes handler functions.
- `!if`, `!and`, and `!or` are std macros over `K::caseBool`.
- `K::caseBool` applied to two literal thunks compiles to a jump. The compiler recognizes the primitive by the
  identity of the resolved constant, never by its name, and the optimization is unobservable.

**Why.** Uniform elimination means the optimization is a property of the eliminator rather than of one macro's
output, and laziness is always visible as a lambda.

## D6. Explicit, syntactic staging; types are ordinary data

**Decision.** A binding is static by a syntactic rule (spec §5), never because an optimizer could fold it. Type
values may be computed at any stage, because building a Type has no effect. Only the checker's *reading* of a
Type requires a static constant. The checker evaluates code to find one only at an explicit stage boundary:
`[% e]`, the type operand of an ascription `{: e T}`, a native's signature `[Native f T …]`, or the body of a
recursive type `[Type T roll unroll e]` (D15). Those operands
can only ever be static Types, so they are stage boundaries by their position, and `{: xs {List Int}}` and
`[Native f {Fn {' Int} Int} …]` need no `[% ...]`. The rule is still syntactic: `T`
may use only static bindings, exactly as inside `[% ...]`.

**Supported fragment.** Computed types are ground, first-order descriptors: no type variables (`{List a}` cannot
be written). The placeholders bound by a `[Type ...]` body or a `[Native ...]` head (D20) exist only while that
declaration's type operand is evaluated and are not general Type values. A descriptor may name a declared
recursive type (D15), but it is never cyclic. This keeps the checker free of dependent typing.

**Alternative considered.** *A separate type-expression sublanguage.* It would duplicate the expression language,
and lose computed types built by ordinary functions, which is the feature worth having.

## D7. No type-directed values

**Decision.** There are no polymorphic numeric constants and no type classes. Numeric polymorphism dispatches on
the runtime representation of operands, so it exists only where an operand exists. Folds take an explicit
initial value.

**Why.** A constant whose meaning depends on a type that is not known at runtime would make a value's meaning
depend on how a host chooses to look at it.

**Alternative considered.** *Type classes with dictionary passing.* That is a large feature, and it changes how
calls are elaborated.

## D8. Deterministic transcendental functions

**Decision.** `sin`, `cos`, `exp`, and `ln` are implemented with only IEEE `+ − × ÷` and exact scaling. `sqrt`
is IEEE, so it is correctly rounded.

**Why.** Deterministic replay and offline rendering should not depend on the platform's math library. The results
are pinned bit-for-bit in tests. They are accurate to a few ulps, not correctly rounded; for example, `exp 1.0`
is 1 ulp above e.

## D9. Pattern macros only

**Decision.** Macros are hygienic pattern macros, with budgets. There are no procedural macros.

**Why.** No use case needs them; computation over data uses `[% ...]`.

**Splice groups.** A template's `...` repeats one element, so producing flat pairs (`{. a fa b fb}` from
`{a fa} {b fb}`) once needed a recursive helper macro, one expansion level per pair, which ran into the depth
limit for large or nested uses. A splice group `{... t1 t2}` is instantiated in place, so `{... t1 t2} ...`
repeats several elements in one expansion. It reuses the reserved `...` in a position that had no meaning, so
no existing macro changes. Patterns do not accept it yet: matching a flat sequence in chunks (`{... k v} ...`
against `a 1 b 2`) is the natural extension, deferred until a macro needs it.

**Keywords.** A pattern identifier is a variable, so before keywords no clause could require a particular word:
`!case`'s `{else d}` would also have matched `{circle r}` (a clause missing its body), quietly reading it as a
default. A macro's keyword list (`[Macro !case [else] ...]`) makes those words match only themselves, as
`syntax-rules` literals do. They compare by name, not by binding, so a keyword works whatever is in scope.

**Limits.** Macro expansion depth (64), checker expression nesting (96), and reader nesting (200) are limited
deliberately. Together they bound the host stack, so even unoptimized builds report a `limit` diagnostic rather
than overflowing a 2 MiB thread stack.

## D10. Host boundary: descriptions, not effects

**Decision.**

- Presentation behavior is data: variants of actions, and curves as functions of time.
- Speech is a description, timed by host measurements.
- A host lowers the descriptions to its own timeline (render-lab, for example, to its `Timeline`), so the host
  remains the only scheduler.

**Why.** Replay, seeking, and offline rendering come for free, because both sides are pure functions of time.
Evaluation can never trigger playback.

**Alternative considered.** *Lamlet calling a host's APIs per frame through natives.* That couples the language
runtime to the frame loop, and makes determinism depend on native behavior.

## D11. `::` for modules, `.` for lexical call sugar

**Decision.** Module paths use `::`. A dot directly after a token is call sugar: `r.f` means `{f r}`, with `f`
resolved lexically.

**Why.** The sugar lets pipelines read left to right without adding semantics. Keeping module paths off the dot
means `p.name` cannot mean either "a package export" or "a call" depending on what `p` is, and a sentence-ending
dot in prose is never part of a name.

**Alternatives considered.**

- *Type-directed member functions.* The function would depend on the receiver's inferred type. That fails, or
  needs type classes, when the type is unknown, as in `{^ {x} {x.m}}`, and it would break D1's
  wrapping-preserves-meaning rule.
- *Falling back to a field when no function is in scope.* Then an unrelated definition elsewhere would change
  what `{p.name}` means.

**Objects.** Objects are records of functions. A prototype record plus `.f=` gives defaults and shared methods.
Values are reference counted, so instances share closures, and an update copies only the field table.

**Cost.** Whitespace is significant around the dot: `{x.f}` and `{x .f}` mean different things.

## D12. Semicolon-prefixed comments

**Decision.** Inside code, `;{...}` and `;[...]` remove a balanced form, and `;;` starts a line comment.
At document level, `$;{...}` and `$;[...]` disable a region. The marker must touch the opener; a lone `;`
inside code is an error. Strings and ordinary document prose retain literal semicolons.

**Why.** One prefix groups all comment forms. The next character selects a balanced comment or a line
comment, so the reader can distinguish them without interpreting the commented text as code. Balanced
comments keep braces/brackets balanced and Strings closed; their bodies otherwise remain raw text.

**Compatibility.** This replaces the former tilde-prefixed balanced comments and single-semicolon line
comments. Tilde remains available as an ordinary symbolic identifier. Comment text can still document the
following declaration.

## D13. One template form, `f"{...}"`; formulas are data

**Decision.** A template is `f"{text}"`: its text runs, exactly as written, to the first `}"` outside a hole,
and its holes are balanced code that may hold Strings. It is expanded during checking into String
concatenation, so it is a String; with only constant holes it folds to a constant. In a document, `$f"{...}"` is
a region. `[f "..."]` and `[latex "..."]` are retired. A formula is std's record `Latex = {latex: String}`, made
by `{latex s}`.

**Editor hints.** A tag such as `cpp` in `f"cpp{...}"` lets an editor choose a parser without coupling
Lamlet to a registry of languages. The tag is discarded when scanning the opener, so it cannot affect
macro matching, typing, escaping, or evaluation. In prose, `$f"cpp{` now starts a template where it
previously read the binding `f` followed by literal text. Write `$f"{$f}"` before the literal text
to keep that lookup separate.

**Why.** In `[f "..."]` a quote ended the template, so prose with quotes needed `\"`, and a hole could not
hold a String literal at all. Text without delimiters (`[f Hello, ${...}]`) would need balanced brackets and an
escape for a lone `]`. `}"` is a terminator that ordinary text almost never contains, and the one text it
excludes is still expressible without an escape character, as a hole: `${str "}\""}`. Two template forms with
different escaping would be two things to learn for one job, so the bracket form went.

`[latex "..."]` was a second template whose holes were typed differently (a Latex inserted as source, a String
escaped). With a template that has no escapes, LaTeX source is ordinary text, so a formula needs only a type and
a constructor, both plain std definitions. Escaping text into a formula became an explicit call
(`latexEscape`), written in Lamlet, which removed the `K::latexEscape` primitive that existed only as the
template's elaboration target.

**Alternatives.** `[f "{...}"]` would have kept templates in brackets, but `[f "{a} b"]` was already a valid
template whose text starts with a brace. `f"` was a syntax error before (a token must be followed by whitespace
or a delimiter), so no document meant anything by it.

**Cost.** Templates are atoms, an exception to "brackets are where the compiler acts on syntax" (§2.3),
justified as literals, like Strings and numbers. Documents using `[f "..."]` or `[latex "..."]` must be
rewritten. In prose, `$f"{` opens a region where it used to read the binding `f` followed by the text `"{`. A
LaTeX hole no longer escapes a String by itself: a formula that shows a name calls `latexEscape`.

## D14. A type-erased value for hosts: `Data`

**Decision.** `Data` is a ground type and `K::toData : ∀a:Eq. Fn([a], Data)` forgets a value's static type,
keeping the value. A `Data` value can be compared with `=` and handed to a host; nothing in Lamlet inspects it.

**Why.** Some lists are heterogeneous by nature: a document element's attributes (`content`'s `Attr`) pair keys
with values of different types, a number here, a record there. A List is homogeneous, Lamlet has no `Any`, no
polymorphic types, and no recursive types other than List, so such a value could only be written as a String,
which the author's code printed and the host parsed back, losing the types the author had checked. `Data` keeps
the value as it is, so the host reads it as data (`embed::Data`), and the host's own reader stays the one check
of what a key's value must be. `Eq` is the constraint because it excludes exactly what has no plain-data form:
functions and opaque values.

**Alternatives.** A variant of the scalar types plus lists and records cannot be written without a recursive
type. Making `Attr` polymorphic would make an attribute list homogeneous again. A JSON String keeps working but
moves the check to the host and the printing to every author.

**Cost.** One ground type and one primitive. A `Data` value cannot be taken apart in Lamlet, deliberately: code
that needs the value keeps it typed and erases it only where it is handed on.

## D15. Iso-recursive types, declared by `[Type ...]`

**Decision.** `[Type {T a...} roll unroll e]` declares `T(a...) = μT. e`. The body `e` is a static Type
expression in which `T` and the parameters are placeholder Types. The declaration binds the constructor `T`
and two ordinary functions, `roll : Fn([e[T/T]], T(a..))` and `unroll`, its inverse. A recursive type never
unifies with its unfolding; only `roll` and `unroll` convert, and they are the identity at run time. Identity is
structural: the arity and the body, not the name.

**Why.**

- *Iso, not equi.* Equi-recursive types make `μT. e` equal to its unfolding, so unification must compare
  infinite trees: cyclic inference types, or coinductive unification with its own termination argument. Iso-
  recursive types keep every inference type a finite tree, so the existing first-order unifier, the occurs check,
  and the type size and depth limits apply unchanged. The price is explicit `roll`/`unroll`, which fits a
  language whose staging, laziness, and recursion are already explicit.
- *A declaration, not a primitive.* HM cannot infer which `μ` a structure folds into, so `roll` has to name its
  type. A `K::roll` taking a Type argument would have a type that depends on a value (D1, D6). Binding `roll` and
  `unroll` per declaration gives them ordinary schemes; the checker gains one type form and no per-function
  rules. The user names them, so a declaration introduces no name the source does not spell, and scoping stays
  lexical.
- *Structural, not nominal.* D3 rejected nominal types because they need a registry. Comparing definitions keeps
  "equal structure means an equal type" and makes declarations order-independent.
- *The body is an ordinary Type computation.* It reuses computed types (D6): `Option`, `Pair`, `List`, and any
  user function that builds a Type work in a body. The type's name in its body is the recursive occurrence, as a
  recursive lambda's name is the function itself (D4). It is a Type, not a function, so every recursive type is
  regular: no `T(List(a))` inside `T(a)`. Regular types need no polymorphic recursion and keep unification
  syntactic.
- *Effects are carried.* A recursive type has one capability variable per function type in its body. Without
  them, rolling a value would forget what calling its functions requires (D10), and static code could reach a
  Runtime native through an unrolled stream.

**Alternatives considered.**

- *Auto-named `T::roll`.* `::` is for modules (D11), and no declaration creates one.
- *Roll and unroll as syntax with a Type operand* (`{roll T e}`). It would be a second ascription-like form, and
  not first-class: `{map xs rollTree}` would be impossible.
- *Unrolling in `match`.* Making `K::match` see through a recursive type is a type-directed rule (D7). A macro can
  write `{!case {unroll t} ...}`.

**Cost.** One type form, three descriptor forms (an applied type, a bound index for bodies, and a placeholder that
lives only while a body is evaluated), and three label functions. List stays built in for its literal syntax and
speed, though `μL. <nil: Unit, cons: {head: a, tail: L}>` now expresses it.

**Limitations.** No mutually recursive groups; encode them with one type and a tag per sort, as D4 does for
functions. No recursive types in native signatures in v1: a host package would need a generated `[Type ...]`
declaration.

## D16. Code fences are verbatim prose

**Decision.** The document scanner recognizes code fences (```` ``` ```` and `~~~` lines, as in CommonMark) and
keeps everything in one as prose, exactly as written: no regions, and `$$` is two dollars. Parsed prose turns a
fence into a code block. An unclosed fence is a diagnostic.

**Why.** Code samples are full of dollars (shell, LaTeX, Lamlet itself), so a fence whose `$name` and `${...}`
were regions made every sample an escaping exercise, and a document copied from Markdown changed meaning or
failed. Parsed prose used to refuse fences and ask for `${codeBlock "lang" "..."}`, which is clumsy for code you
write out yourself. Verbatim fences have to live in the scanner, because only the scanner decides what is a
region; a document library could only refuse fences or evaluate the regions in them. Putting the rule in the core
also makes it the same for every host, whatever it does with prose. `lamlet-doc` uses the core's
`source::fence_open` and `fence_closes`, so the two cannot disagree about where a fence is.

**Alternatives.** Interpolating fences (regions evaluated, `$$` for a dollar), like inline code spans: no core
change, but every literal dollar in a sample needs doubling. A marker for an interpolating fence (```` ```sh $ ````)
adds syntax for what `codeBlock` with a template already does.

**Cost.** The core learns one piece of Markdown syntax. A region inside a fence is now text, so documents that
computed values inside fences must move them to `codeBlock`. Inline code spans still hold regions, since a
single backtick is too common in prose to make it verbatim.

## D17. Tests are data, isolated by the host

**Decision.** A document's tests are a static list it binds to `_tests`, built by std's `!tests`, `!test`, and
`!testFails`: records holding a name and a thunk. A check (`expectEqual`, `expectTrue`) returns a `Check` value,
`#pass` or `#fail "message"`, instead of aborting. The host runs each thunk as its own call
(`embed::testing::run_test`, `lamlet test`), so an error or an exhausted budget fails one test.

**Why.** Errors abort the whole evaluation, and that stays: a `catch` would make every evaluation's outcome
depend on handlers, and it would let code observe failures that budgets and cancellation are meant to end. The
host already isolates calls (`Instance::call` reports a failure and the instance stays usable), so isolating
tests needs no language change. Tests are found by one binding, not by a naming pattern over all bindings, in
keeping with "one meaning per name". The binding is private so that two libraries with inline tests can both be
imported with `Import*`. Checks are values so that one test reports every failed check, not only the first.

**Alternatives.** A `catch` primitive (rejected above). A naming convention (`testFoo`): the runner would scan
names, and the tests would be exported. Assertions only (`!assert`): they are compile-time, and the first
failure stops the document. Procedural test discovery in the checker: a language change for a tooling need.

**Cost.** Tests may use only static names, since `!tests` builds the list during preparation. A check does not
know its source position (a macro cannot see one), so a failure is reported by its position in the test and the
values it compared; a runtime error still carries its location. That a document fails to check can be tested
only per document, by an `expect-error:` line, since checking stops at the first error.

## D18. A default case: `K::matchElse`

**Decision.** `K::matchElse v handlers default` calls the handler of v's alternative, or `default` with v itself
when there is none. Its handlers must each name an alternative of v, but need not cover them all. std's `!case`
accepts a last clause `{else body}`, which expands to it.

**Why.** Handling one or two alternatives of a large variant needed a clause for every other one, each with the
same body. `K::match` cannot express a default, since its handlers must cover the variant exactly (that is how a
`match` determines the variant type), so this is a primitive. Its typing is a weaker form of the same relation:
each handler adds `v has #l: τ`, the constraint a constructor `#l` adds, so a function using it stays
polymorphic over every variant with those alternatives. The default receives the whole value because that is
the only thing it can know about it; `!case`'s `else` ignores it.

**Alternatives.** A reserved `else` field in `match`'s handler record: a name-directed rule in the checker,
which §1 rules out, and it would forbid a variant with an alternative `#else`. A shape-based `{x body}` default
in `!case` without keywords: a two-part clause written by mistake would become a silent default.

**Cost.** A `!case` with `else` no longer reports a forgotten alternative, by design. A misspelled alternative
in its other clauses is still an error when the variant is known, but in a polymorphic function it widens the
accepted variants instead.

## D19. Host contracts are not `TypeDesc`s

**Decision.** A checked document derives a self-contained `TypeScheme` contract for its own top-level bindings.
The contract keeps explicit variables, constraints, resolved capability effects, and the source origins of field
requirements. A host can inspect it and validate candidate data; validation returns a path, expected and
received descriptions, and an optional source location. `TypeDesc` is unchanged and remains the ground type
representation.

**Why.** `TypeDesc` is deliberately finite and ground: equality, hashing, serialization, native conformance, and
computed `Type` values rely on that. Inference variables, constraint sets, and source locations cannot be added
without changing those operations and exposing checker state. Recursive definitions are shared between contract
uses instead of expanded, so contract extraction preserves the sharing the checker already had. A contract is
also different from a type: it answers "what does this binding need from this host value" for external data,
including open records, rather than describing a value inside the language. Keeping a separate scheme lets both
representations keep their
invariant. Field-requirement origins travel with inference variables so a failed validation can say where the
access came from; reconstructing that by scanning source afterwards would miss requirements propagated through
generic functions and packages.

**Limits.** Validation is structural. It checks required fields, alternatives, and primitive constraints, but it
does not reconstruct complete ground types from erased values or prove that every occurrence of a variable has
the same concrete type. Function-typed positions and handler records are checked only for callability. That
needs runtime type evidence for full signatures, a separate and much larger change. Contract validation is
therefore a host preflight, not a replacement for checking a document or for the typed native boundary. Effects
are snapshotted when a contract is extracted, not effect-polymorphic, and field provenance is kept for
requirements that remain on inferred variables rather than for closed record types or explicit ascription
positions.

## D20. Native declarations may be polymorphic, with ground results

**Decision.** A native declaration may bind unconstrained type parameters in its head:
`[Native {describe a} {Fn {' a} String} "host.poly/describe" Pure]`. A bare binding name keeps a monomorphic
declaration. Type parameters are local to the declaration, must be unique and used in its signature, and may
occur only in parameter positions; the result must be ground. A native binding's host contract is emitted like
any other top-level binding, printing variables with ASCII `forall` and `=>`. A backend registers only an
implementation by API id for a polymorphic declaration; full metadata entries remain monomorphic.

**Why.** Hosts need generic operations, such as a description of any value the boundary can carry, without one
hand-written declaration per host type. The declaration head is the smallest syntax that provides them without
making `Type` values polymorphic. It matches `[Type {T a} ...]` (§4.4), keeps `TypeDesc` and native conformance
ground, and needs neither a quantifier in the type expression nor a change to computed types. The result must be
ground because the VM checks the value a host returns against a ground descriptor; reconstructing a type
parameter at run time would require runtime type evidence the language does not carry. Parameter positions do
not need that evidence: the caller's types are known to the checker, so only ground positions are rechecked at
the boundary, and type-variable positions stay a compile-time obligation. Instantiation is limited to types
the host boundary can carry, matching the existing v1 native limits. Opaque type ids reached through
instantiations are recorded in the compiled program so a receiving host must register them at link time, just
as it must register opaque types named explicitly in native signatures.

**Alternatives considered.** *A `Forall` type former in the signature expression.* It would make computed Type
values include variables and quantifiers, changing `TypeDesc`, equality, hashing, and every type-consuming
operation for a capability only native declarations need. *Full result polymorphism.* It would allow `identity`,
`reverse`, and `first`, but the boundary would have to reconstruct or validate a value's type at run time, which
is a separate and much larger change. *Constraints on type parameters* (for example `Eq` or `Scalar`) would
enable more operations, but need their own design for how a host implementation proves the constraint; they are
deferred.

**Limits.** Type parameters are unconstrained and appear only in parameter positions, so result-polymorphic
declarations are rejected. A type parameter cannot instantiate to a function type, a recursive type, a handler
record, or an unregistered opaque type. Runtime checks cover ground parameter positions and the ground result,
not type-variable positions; host contract validation has the same structural limit (D19).

## Known limitations

- No mutual recursion (of functions or of recursive types), non-regular recursive types, polymorphic computed
  types, abstract types, or type classes.
- No higher-rank polymorphism: a lambda parameter used at two types must be let-bound instead.
- Native type parameters are unconstrained and may occur only in parameter positions; result-polymorphic
  declarations (`identity`, `reverse`, `first`) are rejected.
- Checking stops at the first diagnostic.
- No portable compiled artifacts: programs are in-memory only.
- Some `match` type errors report a structural record mismatch rather than naming the missing handler.
- Expression nesting is limited to 96 levels, including macro expansion.
