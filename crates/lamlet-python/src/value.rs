//! Conversions between Python values and the scalar Lamlet values.

use lamlet::embed::Value;
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyFloat, PyInt, PyString};
use pyo3::IntoPyObjectExt;

/// Convert one Python value to a scalar Lamlet value, naming it in conversion errors.
pub(crate) fn python_to_value(value: &Bound<'_, PyAny>, path: &str) -> PyResult<Value> {
    if value.is_none() {
        return Ok(Value::Unit);
    }
    if value.is_instance_of::<PyBool>() {
        let value = value
            .extract::<bool>()
            .map_err(|_| invalid(path, "expected a boolean"))?;
        return Ok(Value::Bool(value));
    }
    if value.is_instance_of::<PyInt>() {
        let value = value.extract::<i64>().map_err(|_| {
            PyOverflowError::new_err(format!(
                "{path}: integer does not fit in a signed 64-bit integer"
            ))
        })?;
        return Ok(Value::Int(value));
    }
    if value.is_instance_of::<PyFloat>() {
        let value = value
            .extract::<f64>()
            .map_err(|_| invalid(path, "expected a float"))?;
        if !value.is_finite() {
            return Err(invalid(path, "a float must be finite"));
        }
        return Ok(Value::Float(value));
    }
    if let Ok(value) = value.cast::<PyString>() {
        let value = value
            .to_str()
            .map_err(|_| invalid(path, "a string contains a lone surrogate"))?;
        return Ok(Value::str(value));
    }
    let ty = value
        .get_type()
        .name()
        .map_err(|_| invalid(path, "could not name the Python type"))?;
    Err(invalid(
        path,
        &format!("unsupported Python value of type {ty}"),
    ))
}

/// Convert one Lamlet value to a Python scalar, rejecting values this release does not expose.
pub(crate) fn value_to_python(py: Python<'_>, value: &Value, path: &str) -> PyResult<Py<PyAny>> {
    match value {
        Value::Unit => Ok(py.None()),
        Value::Bool(value) => value.into_py_any(py),
        Value::Int(value) => value.into_py_any(py),
        Value::Float(value) => value.into_py_any(py),
        Value::Str(value) => value.to_string().into_py_any(py),
        other => Err(value_error(path, other)),
    }
}

fn value_error(path: &str, value: &Value) -> PyErr {
    PyTypeError::new_err(format!(
        "{path}: Lamlet {} has no Python representation",
        value.type_name()
    ))
}

fn invalid(path: &str, message: &str) -> PyErr {
    PyTypeError::new_err(format!("{path}: {message}"))
}
