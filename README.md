<p align="center">
  <img src="assets/lamlet.svg" width="100%" alt="${λ} Lamlet">
</p>

# Lamlet

> **Note:** This is a vibe-coded project. The design plans, interpreter, standard library, and tests were
> written largely with an AI coding assistant. Review it accordingly before relying on it.

A general-purpose typed functional language designed for rich text with inline computation and control flow.
Its name connects lambda, lexical bindings, and booklets. Static evaluation prepares computed content; a small
runtime supports interactive applications. Host packages define presentation, domain-specific values, and native APIs.

Lamlet can be embedded in a text document: only `$name`, `${...}`, and `$[...]` regions are active. Everything
else is a comment to the language, which a document host can preserve as prose. Typed native stubs let hosts
expose APIs implemented outside Lamlet without changing this source convention.

This repository contains a working Rust interpreter (`crates/lamlet`), documents built to other formats
(`crates/lamlet-doc`, [docs/documents.md](docs/documents.md)), a CLI (`crates/lamlet-cli`), and Python bindings
(`crates/lamlet-python`, [docs/python.md](docs/python.md)). Tools for one kind of document are extensions in their
own repositories, such as `lamlet-present` for narrated presentations.

## Documentation

- [Introduction to Programming Languages](docs/programming-languages-course.md): a guided theory course using Lamlet, with exercises and an executable companion.
- [Quick start](docs/quick-start.md): the language in ten minutes, for readers who know functional programming.
- [Language specification](docs/spec.md): syntax, core calculus, types, stages, errors, and the `K` boundary.
- [Embedding guide](docs/embedding.md): using Lamlet from a Rust program, with four example hosts.
- [Python bindings](docs/python.md): checking and rendering Lamlet documents, calling their functions, and implementing natives from Python.
- [Native backends](docs/native-backends.md): native contracts, Rust and Python implementations, and compile-time inputs.
- [Host interface](docs/host.md): pure descriptions, and the contract every host follows.
- [Naming conventions](docs/conventions.md): recommended names for code, packages, ids, files, and extensions.
- [Design rationale](docs/rationale.md): the decisions behind the language, and the alternatives considered.
- [Implementation notes](docs/implementation.md): modules, status, tests, limits.

```text
$[Import* std]
$[# {square x} {* x x}]
$f"{The square of 6 is ${square 6}.}"
```

The language is a small typed lambda calculus (call by value, exact arity, explicit staging) with structural
records (`{. x 1}`, `.x`, `.x=`), labeled variants (`#tag`, `match`), lists (`{' 1 2}`), recursive lambdas
(`{^ self {n} ...}`), and hygienic pattern macros (`{!if c a b}`). Every primitive in the built-in package `K`
is an ordinary value with an ordinary type, so wrapping or passing a primitive never changes its behavior.

## Building and running

```sh
cargo build --release
./target/release/lamlet examples/hello.lam           # run it: the text, with each region's value filled in
./target/release/lamlet build page.lam -o page.md    # compile to Markdown, HTML, or JSON (docs/documents.md)
./target/release/lamlet eval examples/hello.lam      # JSON results on stdout
./target/release/lamlet build examples/hello.lam --to ir --prepared   # the IR before evaluation: static values, runtime holes
./target/release/lamlet check examples/hello.lam     # types and stages without running runtime code
./target/release/lamlet test tests/                  # run documents' tests and expect: lines (docs/quick-start.md §10)
./target/release/lamlet fmt page.lam                 # lay out the code: one line when it fits, one part per line when not
cargo test                                           # unit, semantic, fixture, and CLI tests
```

The Python bindings are built locally with Maturin; the package is not published. See
[docs/python.md](docs/python.md) for installation and the API.

The language and `std` remain application-independent. Host libraries and consumer integration plans belong to
their own projects; this repository uses general contracts and synthetic fixtures.

## Logo

[Primary SVG](assets/lamlet.svg) · [Symbol SVG](assets/lamlet-mark.svg) · [Artwork notes](assets/README.md)
