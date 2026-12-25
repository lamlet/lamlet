//! Python native callbacks and their call context.

use std::cell::RefCell;
use std::rc::Rc;

use lamlet::embed::Value;
use lamlet::host::{NativeCallback, NativeCtx};
use lamlet::Stage;
use pyo3::exceptions::{PyBaseException, PyException, PyKeyError};
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyFrozenSet, PyTuple};

use crate::value::{python_to_value, value_to_python, ConversionBudget};

thread_local! {
    /// Pending Python `BaseException`s, one per Python operation currently executing Lamlet. A callback cannot
    /// unwind through Lamlet, so it parks the exception in the operation's frame; that operation's boundary
    /// re-raises it. Nested operations have their own frames and cannot consume an outer interruption.
    static EXCEPTION_FRAMES: RefCell<Vec<Option<PyErr>>> = const { RefCell::new(Vec::new()) };
}

/// The exception frame of one Python operation that enters Lamlet.
pub(crate) struct ExceptionFrame {
    active: bool,
}

impl ExceptionFrame {
    pub(crate) fn enter() -> ExceptionFrame {
        EXCEPTION_FRAMES.with(|frames| frames.borrow_mut().push(None));
        ExceptionFrame { active: true }
    }

    /// Close the frame and take the `BaseException` raised during it, if any.
    pub(crate) fn finish(mut self) -> Option<PyErr> {
        let pending = EXCEPTION_FRAMES.with(|frames| frames.borrow_mut().pop().flatten());
        self.active = false;
        pending
    }
}

impl Drop for ExceptionFrame {
    fn drop(&mut self) {
        if self.active {
            EXCEPTION_FRAMES.with(|frames| {
                frames.borrow_mut().pop();
            });
        }
    }
}

fn store_base_exception(error: PyErr) {
    EXCEPTION_FRAMES.with(|frames| {
        let mut frames = frames.borrow_mut();
        if let Some(slot) = frames.last_mut() {
            if slot.is_none() {
                *slot = Some(error);
            }
        }
    });
}

/// The context passed as the first argument to every Python native callback.
#[pyclass(name = "NativeContext", module = "lamlet", frozen)]
pub(crate) struct PyNativeContext {
    stage: String,
    api_id: String,
    inputs: Py<PyDict>,
    capabilities: Py<PyFrozenSet>,
}

impl PyNativeContext {
    fn from_ctx(py: Python<'_>, ctx: &NativeCtx<'_>) -> PyResult<PyNativeContext> {
        let mut budget = ConversionBudget::new();
        let inputs = PyDict::new(py);
        for (key, value) in ctx.inputs {
            let value = value_to_python(py, value, &format!("host input `{key}`"), 1, &mut budget)?;
            inputs.set_item(key, value)?;
        }
        let capabilities = PyFrozenSet::new(py, ctx.capabilities.iter().map(|name| name.as_str()))?;
        Ok(PyNativeContext {
            stage: match ctx.stage {
                Stage::Static => "static",
                Stage::Runtime => "runtime",
            }
            .to_owned(),
            api_id: ctx.api_id.to_owned(),
            inputs: inputs.unbind(),
            capabilities: capabilities.unbind(),
        })
    }
}

#[pymethods]
impl PyNativeContext {
    /// The stage the native was called in.
    #[getter]
    fn stage(&self) -> &str {
        &self.stage
    }

    /// The API id from the `[Native ...]` declaration.
    #[getter]
    fn api_id(&self) -> &str {
        &self.api_id
    }

    /// The capabilities granted to this evaluation.
    #[getter]
    fn capabilities(&self, py: Python<'_>) -> Py<PyAny> {
        self.capabilities.clone_ref(py).into_any()
    }

    /// A host input converted to Python; a `Static` native sees preparation inputs and a `Runtime` native sees
    /// instance inputs.
    fn input(&self, py: Python<'_>, key: &str) -> PyResult<Py<PyAny>> {
        match self.inputs.bind(py).get_item(key)? {
            Some(value) => Ok(value.unbind()),
            None => Err(PyKeyError::new_err(format!(
                "host input {key:?} is not provided"
            ))),
        }
    }

    fn has_input(&self, py: Python<'_>, key: &str) -> PyResult<bool> {
        self.inputs.bind(py).contains(key)
    }
}

/// Turn a Python callable into a Lamlet native callback. The callable receives the context, then the declared
/// arguments, and its result is converted back to a Lamlet value.
pub(crate) fn callback(callable: Py<PyAny>) -> NativeCallback {
    Rc::new(move |ctx, args| Python::attach(|py| call_python(py, &callable, ctx, args)))
}

fn call_python(
    py: Python<'_>,
    callable: &Py<PyAny>,
    ctx: &mut NativeCtx<'_>,
    args: &[Value],
) -> Result<Value, String> {
    match call_python_inner(py, callable, ctx, args) {
        Ok(value) => Ok(value),
        Err(error) => {
            if error.is_instance_of::<PyBaseException>(py)
                && !error.is_instance_of::<PyException>(py)
            {
                store_base_exception(error);
                Err("a Python base exception was raised".into())
            } else {
                Err(format_python_error(&error))
            }
        }
    }
}

fn call_python_inner(
    py: Python<'_>,
    callable: &Py<PyAny>,
    ctx: &NativeCtx<'_>,
    args: &[Value],
) -> PyResult<Value> {
    let context = Py::new(py, PyNativeContext::from_ctx(py, ctx)?)?;
    let mut call_args = Vec::with_capacity(args.len() + 1);
    call_args.push(context.into_any());
    let mut budget = ConversionBudget::new();
    for (index, value) in args.iter().enumerate() {
        call_args.push(value_to_python(
            py,
            value,
            &format!("argument {} of native `{}`", index + 1, ctx.api_id),
            1,
            &mut budget,
        )?);
    }
    let result = callable.bind(py).call1(PyTuple::new(py, call_args)?)?;
    python_to_value(
        py,
        &result,
        &format!("result of native `{}`", ctx.api_id),
        &mut budget,
    )
}

fn format_python_error(error: &PyErr) -> String {
    format!("{error}")
}
