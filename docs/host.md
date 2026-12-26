# Host interface

Lamlet computes values. Hosts decide what values mean and when effects happen. This document is the general
contract between Lamlet and any host. For the Rust API that implements it, see [embedding.md](embedding.md).
Narrated presentations, which apply this contract to speech-timed content, are the extension
`lamlet-present` ([documents.md](documents.md), section 6).

## 1. Three layers

| Layer | Owner | Examples | Can it have effects? |
|---|---|---|---|
| Pure computation | Lamlet | Text with computed values, decisions, easing curves, timing arithmetic | No. It is deterministic given its inputs. |
| Description of effects | Lamlet values with host-defined types | `#set`, `#formula`, `#animate`, sentences to speak | No: they are data. |
| Execution | The host | Synthesizing speech, playing audio, blending channels, rendering frames, seeking | Yes |

Lamlet never calls the speech engine, the renderer, or a clock that the host did not pass in explicitly. A host
reads a computed value, and reading it never re-runs the source that produced it.

## 2. General host contract (any host)

These rules apply to every host:

- **Inputs** are explicit: function arguments, `HostContext` inputs read by runtime natives, or preparation
  inputs read by `Static`/`Pure` natives while checking. There are no ambient reads.
- **Capabilities** are granted per runtime evaluation (`HostContext::grant`) and checked on every native call.
  Preparation grants no capabilities.
- **Budgets** (`Limits`) apply to every evaluation and call. A failure is atomic: no partial outputs are
  returned.
- **Values** cross the boundary as `lamlet::Value`:
  - records have sorted fields and can be read with `Value::field`
  - variants are `(label, payload)`
  - functions are opaque, and the host calls them with `Instance::call`
- **Types** of static bindings are available as `TypeDesc` (`StaticBinding::ty_desc`), so a host can check that
  a document defines what it expects before calling it.
- **Native contracts.** A host supplies implementations for the API ids a document declares; the
  `[Native ...]` declaration is the contract. A declaration may be monomorphic (`[Native x T "id" A]`) or bind
  unconstrained type parameters in its head (`[Native {x a} T "id" A]`). Type parameters may occur only in
  parameter positions, so the result is ground, and they may instantiate only to types the native boundary can
  carry. For a polymorphic declaration a host registers only an implementation by API id; full metadata entries
  remain monomorphic. The boundary checks ground parameter positions and the ground result, not a position that
  mentions a type parameter. A host that calls a generic binding directly must satisfy its type-variable
  argument positions itself. See [spec.md](spec.md) §9.

## 3. Inferred host contracts

A checked document can describe the structural requirements of its own top-level bindings. These contracts are
derived from the same field, alternative, and primitive constraints the type checker infers for ordinary
bindings, and from the declaration for a native; they are not `TypeDesc`s and may contain constrained
variables. They let a host inspect what a template expects, validate a candidate value before invoking it, and
report the failing path and, for requirements carried by inferred variables, the source location of the
requirement.

A contract is a preflight for host-supplied data, not a replacement for the checker. It verifies required
fields, alternatives, and constraints; it does not reconstruct complete ground types from erased runtime
values or prove that two occurrences of one variable have the same concrete type. Values that pass a contract
still cross typed host/native boundaries as before. The Rust and Python APIs and the exact validation scope are
in [embedding.md](embedding.md) and [python.md](python.md).
