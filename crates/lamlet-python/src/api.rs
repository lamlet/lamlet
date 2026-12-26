//! The Python-facing Engine, Document, and Instance handles.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use lamlet::embed::{self, ContractType, HostContract, SourceFile, Value};
use pyo3::exceptions::{PyRuntimeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyString, PyTuple};

use crate::error::{check_error, contract_validation_error, lamlet_error, registry_error, thread_error};
use crate::limits::PyLimits;
use crate::native::ExceptionFrame;
use crate::thread::{AccessError, ThreadBound, WrongThread};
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

struct PythonNative {
    api_id: String,
    version: String,
    capabilities: Vec<String>,
    callable: Py<PyAny>,
}

#[derive(Default)]
struct EngineState {
    packages: Vec<embed::PackageSource>,
    natives: Vec<PythonNative>,
    require_linked: bool,
    static_limits: Option<embed::Limits>,
    default_limits: Option<embed::Limits>,
    snapshot: Option<Rc<embed::Engine>>,
    checking: Rc<Cell<bool>>,
}

struct CompileGuard(Rc<Cell<bool>>);

impl Drop for CompileGuard {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

impl EngineState {
    fn snapshot(&mut self, py: Python<'_>) -> PyResult<Rc<embed::Engine>> {
        if self.snapshot.is_none() {
            let mut engine = embed::Engine::new();
            let mut resolver = embed::MemoryResolver::new();
            for package in &self.packages {
                resolver.add_package(package.clone());
            }
            engine.set_resolver(resolver);
            engine.options_mut().require_linked = self.require_linked;
            for native in &self.natives {
                let implementation = embed::NativeImplementation {
                    api_id: native.api_id.clone(),
                    version: native.version.clone(),
                    capabilities: native.capabilities.clone(),
                    callback: crate::native::callback(native.callable.clone_ref(py)),
                };
                engine
                    .natives_mut()
                    .set_implementation(implementation)
                    .map_err(|message| registry_error(py, message))?;
            }
            if let Some(limits) = &self.static_limits {
                engine.options_mut().static_limits = limits.clone();
            }
            if let Some(limits) = &self.default_limits {
                *engine.limits_mut() = limits.clone();
            }
            self.snapshot = Some(Rc::new(engine));
        }
        Ok(self.snapshot.clone().expect("snapshot was just set"))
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

fn begin_check(py: Python<'_>, state: &ThreadBound<EngineState>) -> PyResult<CompileGuard> {
    let checking = {
        let state = thread(py, state.borrow())?;
        state.checking.clone()
    };
    if checking.replace(true) {
        return Err(check_error(
            py,
            "cannot check with this engine while it is already checking a document",
        ));
    }
    Ok(CompileGuard(checking))
}

fn instance_access<T>(py: Python<'_>, result: Result<T, AccessError>) -> PyResult<T> {
    result.map_err(|error| match error {
        AccessError::WrongThread => thread_error(py, "this handle belongs to another thread"),
        AccessError::Busy => PyRuntimeError::new_err("this instance is already being evaluated"),
    })
}

fn parse_capabilities(capabilities: Option<&Bound<'_, PyAny>>) -> PyResult<Vec<String>> {
    let Some(capabilities) = capabilities else {
        return Ok(Vec::new());
    };
    if capabilities.cast::<PyString>().is_ok() {
        return Err(PyTypeError::new_err(
            "capabilities must be an iterable of names, not a string",
        ));
    }
    let mut names = Vec::new();
    for item in capabilities.try_iter()? {
        let item = item?;
        names.push(
            item.extract::<String>()
                .map_err(|_| PyTypeError::new_err("capability names must be strings"))?,
        );
    }
    Ok(names)
}

fn parse_compile_inputs(
    py: Python<'_>,
    inputs: Option<&Bound<'_, PyDict>>,
) -> PyResult<embed::CompileInputs> {
    let Some(inputs) = inputs else {
        return Ok(embed::CompileInputs::new());
    };
    let mut budget = ConversionBudget::new();
    let mut pairs = Vec::new();
    for (key, value) in inputs.iter() {
        let key = key
            .extract::<String>()
            .map_err(|_| PyTypeError::new_err("compile input keys must be strings"))?;
        let value = python_to_value(py, &value, &format!("compile input `{key}`"), &mut budget)?;
        pairs.push((key, value));
    }
    embed::CompileInputs::from_inputs(pairs).map_err(PyTypeError::new_err)
}

fn checked<T>(py: Python<'_>, run: impl FnOnce() -> Result<T, embed::Error>) -> PyResult<T> {
    let frame = ExceptionFrame::enter();
    let result = run();
    if let Some(error) = frame.finish() {
        return Err(error);
    }
    result.map_err(|error| lamlet_error(py, error))
}

fn compile_document(
    py: Python<'_>,
    engine: Rc<embed::Engine>,
    source: &str,
    filename: &str,
    inputs: &embed::CompileInputs,
) -> PyResult<PyDocument> {
    let doc = checked(py, || {
        engine.check_with(SourceFile::new(filename, source), inputs)
    })?;
    Ok(PyDocument {
        core: ThreadBound::new(Rc::new(DocumentCore { engine, doc })),
    })
}

fn render_document(py: Python<'_>, core: &DocumentCore) -> PyResult<String> {
    let mut instance = core
        .engine
        .instance(&core.doc)
        .map_err(|error| lamlet_error(py, error))?;
    checked(py, || {
        core.doc.render_with_text(&mut instance, MAX_RENDER_BYTES)
    })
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
    #[pyo3(signature = (source, *, filename=None, compile_inputs=None))]
    fn compile(
        &self,
        py: Python<'_>,
        source: &str,
        filename: Option<&str>,
        compile_inputs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<PyDocument> {
        let _guard = begin_check(py, &self.state)?;
        let snapshot = {
            let mut state = thread(py, self.state.borrow_mut())?;
            state.snapshot(py)?
        };
        let inputs = parse_compile_inputs(py, compile_inputs)?;
        compile_document(
            py,
            snapshot,
            source,
            filename.unwrap_or(DEFAULT_FILENAME),
            &inputs,
        )
    }

    /// Check a document against native declarations only, without requiring or calling implementations.
    #[pyo3(signature = (source, *, filename=None))]
    fn compile_interface(
        &self,
        py: Python<'_>,
        source: &str,
        filename: Option<&str>,
    ) -> PyResult<PyDocument> {
        let _guard = begin_check(py, &self.state)?;
        let snapshot = {
            let mut state = thread(py, self.state.borrow_mut())?;
            state.snapshot(py)?
        };
        let doc = checked(py, || {
            snapshot.check_interface(SourceFile::new(
                filename.unwrap_or(DEFAULT_FILENAME),
                source,
            ))
        })?;
        Ok(PyDocument {
            core: ThreadBound::new(Rc::new(DocumentCore {
                engine: snapshot,
                doc,
            })),
        })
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
        let old_snapshot;
        {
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
            old_snapshot = state.snapshot.take();
        }
        drop(old_snapshot);
        Ok(())
    }

    /// Add or replace a Python implementation for a native API id declared in Lamlet source.
    #[pyo3(signature = (api_id, function, *, version="1", capabilities=None))]
    fn add_native(
        &self,
        py: Python<'_>,
        api_id: &str,
        function: Py<PyAny>,
        version: &str,
        capabilities: Option<&Bound<'_, PyAny>>,
    ) -> PyResult<()> {
        thread(py, self.state.borrow())?;
        if api_id.is_empty() {
            return Err(PyTypeError::new_err("native API id must not be empty"));
        }
        if !function.bind(py).is_callable() {
            return Err(PyTypeError::new_err(
                "native implementation must be callable",
            ));
        }
        let capabilities = parse_capabilities(capabilities)?;
        let old_native;
        let old_snapshot;
        {
            let mut state = thread(py, self.state.borrow_mut())?;
            let index = state
                .natives
                .iter()
                .position(|native| native.api_id == api_id);
            old_native = index.map(|index| state.natives.remove(index));
            state.natives.push(PythonNative {
                api_id: api_id.to_owned(),
                version: version.to_owned(),
                capabilities,
                callable: function,
            });
            old_snapshot = state.snapshot.take();
        }
        drop(old_native);
        drop(old_snapshot);
        Ok(())
    }

    /// Require every declared native to have an implementation while checking.
    #[pyo3(signature = (require_linked,))]
    fn set_require_linked(&self, py: Python<'_>, require_linked: bool) -> PyResult<()> {
        let old_snapshot;
        {
            let mut state = thread(py, self.state.borrow_mut())?;
            state.require_linked = require_linked;
            old_snapshot = state.snapshot.take();
        }
        drop(old_snapshot);
        Ok(())
    }

    /// Set the budgets used to prepare documents checked later.
    #[pyo3(signature = (limits,))]
    fn set_static_limits(&self, py: Python<'_>, limits: PyRef<'_, PyLimits>) -> PyResult<()> {
        let old_snapshot;
        {
            let mut state = thread(py, self.state.borrow_mut())?;
            state.static_limits = Some(limits.to_embed());
            old_snapshot = state.snapshot.take();
        }
        drop(old_snapshot);
        Ok(())
    }

    /// Set the default runtime limits of instances created from documents checked later.
    #[pyo3(signature = (limits,))]
    fn set_default_limits(&self, py: Python<'_>, limits: PyRef<'_, PyLimits>) -> PyResult<()> {
        let old_snapshot;
        {
            let mut state = thread(py, self.state.borrow_mut())?;
            state.default_limits = Some(limits.to_embed());
            old_snapshot = state.snapshot.take();
        }
        drop(old_snapshot);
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

    /// The inferred contract of one of the document's own top-level bindings.
    fn contract(&self, py: Python<'_>, name: &str) -> PyResult<PyContract> {
        let core = thread(py, self.core.borrow())?;
        let contract = core
            .doc
            .contract(name)
            .map_err(|error| lamlet_error(py, error))?;
        Ok(PyContract { contract })
    }

    /// The inferred contracts of the document's own top-level bindings, sorted by name.
    fn contracts(&self, py: Python<'_>) -> PyResult<Vec<PyContract>> {
        let core = thread(py, self.core.borrow())?;
        Ok(core
            .doc
            .contracts()
            .into_iter()
            .map(|contract| PyContract { contract })
            .collect())
    }
}

/// An inferred, inspectable host contract for a document binding.
#[pyclass(name = "Contract", module = "lamlet", frozen)]
pub(crate) struct PyContract {
    contract: HostContract,
}

#[pymethods]
impl PyContract {
    #[getter]
    fn name(&self) -> &str {
        self.contract.name()
    }

    #[getter]
    fn doc(&self) -> Option<&str> {
        self.contract.doc()
    }

    /// The contract's type without the binding name.
    #[getter]
    fn signature(&self) -> String {
        self.contract.scheme().to_string()
    }

    fn __str__(&self) -> String {
        self.contract.to_string()
    }

    /// Validate a call's arguments, or one value for a non-function contract.
    #[pyo3(signature = (*args))]
    fn validate(&self, py: Python<'_>, args: Bound<'_, PyTuple>) -> PyResult<()> {
        let mut budget = ConversionBudget::new();
        let values = args
            .iter()
            .enumerate()
            .map(|(index, arg)| {
                python_to_value(py, &arg, &format!("argument {}", index + 1), &mut budget)
            })
            .collect::<PyResult<Vec<Value>>>()?;
        let result = if matches!(self.contract.scheme().ty(), ContractType::Fn { .. }) {
            self.contract.validate_args(&values)
        } else {
            if values.len() != 1 {
                return Err(PyTypeError::new_err(
                    "a non-function contract validates exactly one value",
                ));
            }
            self.contract.validate_value(&values[0])
        };
        result.map_err(|error| contract_validation_error(py, error))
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
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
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
        let value = checked(py, || instance.call(&binding, values))?;
        value_to_python(py, &value, &format!("result of `{name}`"), 1, &mut budget)
    }

    /// Evaluate and render this instance's document with the plain-text formatter.
    fn render(&self, py: Python<'_>) -> PyResult<String> {
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
        let InstanceCore { doc, instance } = &mut *core;
        checked(py, || doc.doc.render_with_text(instance, MAX_RENDER_BYTES))
    }

    /// Set a host input; it persists until removed.
    #[pyo3(signature = (key, value))]
    fn set_input(&self, py: Python<'_>, key: &str, value: &Bound<'_, PyAny>) -> PyResult<()> {
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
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
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
        core.instance.remove_input(key);
        Ok(())
    }

    /// Set the `std.time` input.
    #[pyo3(signature = (unix_seconds,))]
    fn set_time(&self, py: Python<'_>, unix_seconds: i64) -> PyResult<()> {
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
        core.instance.set_time(unix_seconds);
        Ok(())
    }

    /// Grant a capability to this instance for native implementations that require it.
    #[pyo3(signature = (capability,))]
    fn grant(&self, py: Python<'_>, capability: &str) -> PyResult<()> {
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
        core.instance.grant(capability);
        Ok(())
    }

    /// Release package and execution state; inputs, time, and limits remain.
    fn reset(&self, py: Python<'_>) -> PyResult<()> {
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
        core.instance.reset();
        Ok(())
    }

    /// Evaluate every expression region and return its `(index, value)` pairs.
    fn evaluate(&self, py: Python<'_>) -> PyResult<Vec<(u32, Py<PyAny>)>> {
        let values = {
            let mut core = instance_access(py, self.core.try_borrow_mut())?;
            checked(py, || core.instance.evaluate())?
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
        let mut core = instance_access(py, self.core.try_borrow_mut())?;
        core.instance.set_limits(limits.to_embed());
        Ok(())
    }
}

/// Check a document with the current thread's default engine.
#[pyfunction(name = "compile")]
#[pyo3(signature = (source, *, filename=None, compile_inputs=None))]
pub(crate) fn py_compile(
    py: Python<'_>,
    source: &str,
    filename: Option<&str>,
    compile_inputs: Option<&Bound<'_, PyDict>>,
) -> PyResult<PyDocument> {
    let inputs = parse_compile_inputs(py, compile_inputs)?;
    compile_document(
        py,
        default_engine(),
        source,
        filename.unwrap_or(DEFAULT_FILENAME),
        &inputs,
    )
}

/// Check and render a document with the current thread's default engine.
#[pyfunction(name = "render")]
#[pyo3(signature = (source, *, filename=None, compile_inputs=None))]
pub(crate) fn py_render(
    py: Python<'_>,
    source: &str,
    filename: Option<&str>,
    compile_inputs: Option<&Bound<'_, PyDict>>,
) -> PyResult<String> {
    let inputs = parse_compile_inputs(py, compile_inputs)?;
    let document = compile_document(
        py,
        default_engine(),
        source,
        filename.unwrap_or(DEFAULT_FILENAME),
        &inputs,
    )?;
    let core = thread(py, document.core.borrow())?;
    render_document(py, &core)
}
