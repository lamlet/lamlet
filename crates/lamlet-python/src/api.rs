//! The Python-facing Engine, Document, and Instance handles.

use std::cell::RefCell;
use std::rc::Rc;

use lamlet::embed::{self, SourceFile, Value};
use pyo3::prelude::*;
use pyo3::types::PyTuple;

use crate::error::{lamlet_error, thread_error};
use crate::thread::{ThreadBound, WrongThread};
use crate::value::{python_to_value, value_to_python};

const DEFAULT_FILENAME: &str = "<python>";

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
    snapshot: Option<Rc<embed::Engine>>,
}

impl EngineState {
    fn snapshot(&mut self) -> Rc<embed::Engine> {
        self.snapshot
            .get_or_insert_with(|| Rc::new(embed::Engine::new()))
            .clone()
    }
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
        .render_with(&mut instance, embed::text)
        .map_err(|error| lamlet_error(py, error))
}

/// Lamlet's Engine: package, options, and budget configuration shared by documents.
#[pyclass(name = "Engine", module = "lamlet", frozen)]
pub(crate) struct PyEngine {
    state: ThreadBound<EngineState>,
}

#[pymethods]
impl PyEngine {
    #[new]
    fn new() -> PyEngine {
        PyEngine {
            state: ThreadBound::new(EngineState::default()),
        }
    }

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
}

/// A checked Lamlet document.
#[pyclass(name = "Document", module = "lamlet", frozen)]
pub(crate) struct PyDocument {
    core: ThreadBound<Rc<DocumentCore>>,
}

#[pymethods]
impl PyDocument {
    fn render(&self, py: Python<'_>) -> PyResult<String> {
        let core = thread(py, self.core.borrow())?;
        render_document(py, &core)
    }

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
    #[pyo3(signature = (name, *args))]
    fn call(&self, py: Python<'_>, name: &str, args: Bound<'_, PyTuple>) -> PyResult<Py<PyAny>> {
        let mut core = thread(py, self.core.borrow_mut())?;
        let InstanceCore { doc, instance } = &mut *core;
        let binding = doc
            .doc
            .binding(name)
            .map_err(|error| lamlet_error(py, error))?;
        let values = args
            .iter()
            .enumerate()
            .map(|(index, arg)| python_to_value(&arg, &format!("argument {}", index + 1)))
            .collect::<PyResult<Vec<Value>>>()?;
        let value = instance
            .call(&binding, values)
            .map_err(|error| lamlet_error(py, error))?;
        value_to_python(py, &value, &format!("result of `{name}`"))
    }
}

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
