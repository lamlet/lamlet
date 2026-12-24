//! The Python-facing Engine, Document, and Instance handles.

use std::cell::RefCell;
use std::rc::Rc;

use lamlet::embed::{self, SourceFile, Value};
use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyString, PyTuple};

use crate::error::{lamlet_error, thread_error};
use crate::limits::PyLimits;
use crate::thread::{ThreadBound, WrongThread};
use crate::value::{python_to_value, value_to_python, ConversionBudget};

const DEFAULT_FILENAME: &str = "<python>";
/// Bound the text one render operation may produce, including literal document text.
const MAX_RENDER_BYTES: usize = 64 * 1024 * 1024;

thread_local! {
    /// The default engine of this thread, shared by `lamlet.compile` and `lamlet.render`.
    static DEFAULT_ENGINE: RefCell<Option<Rc<embed::Engine>>> = const { RefCell::new(None) };
}

fn default_engine() -> Rc<embed::Engine> {
    DEFAULT_ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        engine
            .get_or_insert_with(|| Rc::new(embed::Engine::new()))
            .clone()
    })
}

#[derive(Default)]
struct EngineState {
    packages: Vec<embed::PackageSource>,
    static_limits: Option<embed::Limits>,
    default_limits: Option<embed::Limits>,
    snapshot: Option<Rc<embed::Engine>>,
}

impl EngineState {
    fn snapshot(&mut self) -> Rc<embed::Engine> {
        if self.snapshot.is_none() {
            let mut engine = embed::Engine::new();
            let mut resolver = embed::MemoryResolver::new();
            for package in &self.packages {
                resolver.add_package(package.clone());
            }
            engine.set_resolver(resolver);
            if let Some(limits) = &self.static_limits {
                engine.options_mut().static_limits = limits.clone();
            }
            if let Some(limits) = &self.default_limits {
                *engine.limits_mut() = limits.clone();
            }
            self.snapshot = Some(Rc::new(engine));
        }
        self.snapshot.clone().expect("snapshot was just set")
    }
}

fn valid_package_name(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_alphabetic() || c == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

fn parse_exports(exports: Option<&Bound<'_, PyAny>>) -> PyResult<embed::Exports> {
    let Some(exports) = exports else {
        return Ok(embed::Exports::All);
    };
    if exports.cast::<PyString>().is_ok() {
        return Err(PyTypeError::new_err(
            "exports must be an iterable of names, not a string",
        ));
    }
    let mut names = Vec::new();
    for item in exports.try_iter()? {
        let item = item?;
        let name = item
            .extract::<String>()
            .map_err(|_| PyTypeError::new_err("export names must be strings"))?;
        names.push(name);
    }
    Ok(embed::Exports::Names(names))
}

pub(crate) struct DocumentCore {
    engine: Rc<embed::Engine>,
    doc: embed::Document,
}

struct InstanceCore {
    doc: Rc<DocumentCore>,
    instance: embed::Instance,
}

fn thread<T>(py: Python<'_>, result: Result<T, WrongThread>) -> PyResult<T> {
    result.map_err(|_| thread_error(py, "this handle belongs to another thread"))
}

fn compile_document(
    py: Python<'_>,
    engine: Rc<embed::Engine>,
    source: &str,
    filename: &str,
) -> PyResult<PyDocument> {
    let doc = engine
        .check(SourceFile::new(filename, source))
        .map_err(|error| lamlet_error(py, error))?;
    Ok(PyDocument {
        core: ThreadBound::new(Rc::new(DocumentCore { engine, doc })),
    })
}

fn render_document(py: Python<'_>, core: &DocumentCore) -> PyResult<String> {
    let mut instance = core
        .engine
        .instance(&core.doc)
        .map_err(|error| lamlet_error(py, error))?;
    core.doc
        .render_with_text(&mut instance, MAX_RENDER_BYTES)
        .map_err(|error| lamlet_error(py, error))
}

/// Lamlet's Engine: package, options, and budget configuration shared by documents.
#[pyclass(name = "Engine", module = "lamlet", frozen)]
pub(crate) struct PyEngine {
    state: ThreadBound<EngineState>,
}

#[pymethods]
impl PyEngine {
    /// Create an engine with the default package set and budgets.
    #[new]
    fn new() -> PyEngine {
        PyEngine {
            state: ThreadBound::new(EngineState::default()),
        }
    }

    /// Check a document, using this engine's current configuration snapshot.
    #[pyo3(signature = (source, *, filename=None))]
    fn compile(
        &self,
        py: Python<'_>,
        source: &str,
        filename: Option<&str>,
    ) -> PyResult<PyDocument> {
        let snapshot = thread(py, self.state.borrow_mut())?.snapshot();
        compile_document(py, snapshot, source, filename.unwrap_or(DEFAULT_FILENAME))
    }

    /// Add an in-memory package; later compilations see it, earlier documents keep their snapshot.
    #[pyo3(signature = (name, source, *, exports=None))]
    fn add_package(
        &self,
        py: Python<'_>,
        name: &str,
        source: &str,
        exports: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        // Check the owner before running the arbitrary `exports` iterable, then release the borrow.
        thread(py, self.state.borrow())?;
        if !valid_package_name(name) {
            return Err(PyTypeError::new_err(format!(
                "package name {name:?} is not a Lamlet identifier"
            )));
        }
        let exports = parse_exports(exports)?;
        let package = embed::PackageSource {
            name: name.to_owned(),
            version: "0".into(),
            file_name: format!("<{name}>"),
            source: source.to_owned(),
            exports,
        };
        let mut state = thread(py, self.state.borrow_mut())?;
        if let Some(existing) = state
            .packages
            .iter_mut()
            .find(|package| package.name == name)
        {
            *existing = package;
        } else {
            state.packages.push(package);
        }
        state.snapshot = None;
        Ok(())
    }

    /// Set the budgets used to prepare documents checked later.
    #[pyo3(signature = (limits,))]
    fn set_static_limits(&self, py: Python<'_>, limits: PyRef<'_, PyLimits>) -> PyResult<()> {
        let mut state = thread(py, self.state.borrow_mut())?;
        state.static_limits = Some(limits.to_embed());
        state.snapshot = None;
        Ok(())
    }

    /// Set the default runtime limits of instances created from documents checked later.
    #[pyo3(signature = (limits,))]
    fn set_default_limits(&self, py: Python<'_>, limits: PyRef<'_, PyLimits>) -> PyResult<()> {
        let mut state = thread(py, self.state.borrow_mut())?;
        state.default_limits = Some(limits.to_embed());
        state.snapshot = None;
        Ok(())
    }
}

/// A checked Lamlet document.
#[pyclass(name = "Document", module = "lamlet", frozen)]
pub(crate) struct PyDocument {
    core: ThreadBound<Rc<DocumentCore>>,
}

#[pymethods]
impl PyDocument {
    /// Render with a fresh instance; runtime inputs are not set.
    fn render(&self, py: Python<'_>) -> PyResult<String> {
        let core = thread(py, self.core.borrow())?;
        render_document(py, &core)
    }

    /// Create a new reusable instance of this document.
    fn instance(&self, py: Python<'_>) -> PyResult<PyInstance> {
        let core = thread(py, self.core.borrow())?;
        let instance = core
            .engine
            .instance(&core.doc)
            .map_err(|error| lamlet_error(py, error))?;
        Ok(PyInstance {
            core: ThreadBound::new(InstanceCore {
                doc: Rc::clone(&core),
                instance,
            }),
        })
    }
}

/// A runtime instance of a checked Lamlet document.
#[pyclass(name = "Instance", module = "lamlet", frozen)]
pub(crate) struct PyInstance {
    core: ThreadBound<InstanceCore>,
}

#[pymethods]
impl PyInstance {
    /// Call a static top-level binding with converted arguments.
    #[pyo3(signature = (name, *args))]
    fn call(&self, py: Python<'_>, name: &str, args: Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
        let mut core = thread(py, self.core.borrow_mut())?;
        let InstanceCore { doc, instance } = &mut *core;
        let binding = doc
            .doc
            .binding(name)
            .map_err(|error| lamlet_error(py, error))?;
        let mut budget = ConversionBudget::new();
        let values = args
            .iter()
            .enumerate()
            .map(|(index, arg)| {
                python_to_value(py, &arg, &format!("argument {}", index + 1), &mut budget)
            })
            .collect::<PyResult<Vec<Value>>>()?;
        let value = instance
            .call(&binding, values)
            .map_err(|error| lamlet_error(py, error))?;
        value_to_python(py, &value, &format!("result of `{name}`"), 1, &mut budget)
    }

    /// Evaluate and render this instance's document with the plain-text formatter.
    fn render(&self, py: Python<'_>) -> PyResult<String> {
        let mut core = thread(py, self.core.borrow_mut())?;
        let InstanceCore { doc, instance } = &mut *core;
        doc.doc
            .render_with_text(instance, MAX_RENDER_BYTES)
            .map_err(|error| lamlet_error(py, error))
    }

    /// Set a host input; it persists until removed.
    #[pyo3(signature = (key, value))]
    fn set_input(&self, py: Python<'_>, key: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut core = thread(py, self.core.borrow_mut())?;
        let value = python_to_value(
            py,
            value,
            &format!("input `{key}`"),
            &mut ConversionBudget::new(),
        )?;
        core.instance
            .set_input(key, value)
            .map_err(|error| lamlet_error(py, error))?;
        Ok(())
    }

    /// Remove a host input.
    #[pyo3(signature = (key,))]
    fn remove_input(&self, py: Python<'_>, key: &str) -> PyResult<()> {
        let mut core = thread(py, self.core.borrow_mut())?;
        core.instance.remove_input(key);
        Ok(())
    }

    /// Set the `std.time` input.
    #[pyo3(signature = (unix_seconds,))]
    fn set_time(&self, py: Python<'_>, unix_seconds: i64) -> PyResult<()> {
        let mut core = thread(py, self.core.borrow_mut())?;
        core.instance.set_time(unix_seconds);
        Ok(())
    }

    /// Release package and execution state; inputs, time, and limits remain.
    fn reset(&self, py: Python<'_>) -> PyResult<()> {
        let mut core = thread(py, self.core.borrow_mut())?;
        core.instance.reset();
        Ok(())
    }

    /// Evaluate every expression region and return its `(index, value)` pairs.
    fn evaluate(&self, py: Python<'_>) -> PyResult<Vec<(u32, Py<PyAny>)>> {
        let values = {
            let mut core = thread(py, self.core.borrow_mut())?;
            core.instance
                .evaluate()
                .map_err(|error| lamlet_error(py, error))?
        };
        let mut budget = ConversionBudget::new();
        let mut converted = Vec::with_capacity(values.len());
        for (index, value) in values {
            let value = value_to_python(py, &value, &format!("region {index}"), 1, &mut budget)?;
            converted.push((index, value));
        }
        Ok(converted)
    }

    /// Set this instance's runtime limits.
    #[pyo3(signature = (limits,))]
    fn set_limits(&self, py: Python<'_>, limits: PyRef<'_, PyLimits>) -> PyResult<()> {
        let mut core = thread(py, self.core.borrow_mut())?;
        core.instance.set_limits(limits.to_embed());
        Ok(())
    }
}

/// Check a document with the current thread's default engine.
#[pyfunction(name = "compile")]
#[pyo3(signature = (source, *, filename=None))]
pub(crate) fn py_compile(
    py: Python<'_>,
    source: &str,
    filename: Option<&str>,
) -> PyResult<PyDocument> {
    compile_document(
        py,
        default_engine(),
        source,
        filename.unwrap_or(DEFAULT_FILENAME),
    )
}

/// Check and render a document with the current thread's default engine.
#[pyfunction(name = "render")]
#[pyo3(signature = (source, *, filename=None))]
pub(crate) fn py_render(py: Python<'_>, source: &str, filename: Option<&str>) -> PyResult<String> {
    let document = compile_document(
        py,
        default_engine(),
        source,
        filename.unwrap_or(DEFAULT_FILENAME),
    )?;
    let core = thread(py, document.core.borrow())?;
    render_document(py, &core)
}
