//! Conversions between Python values and Lamlet values.

use std::collections::{BTreeMap, HashSet};

use lamlet::embed::{Data, Value, MAX_TYPE_DEPTH};
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};
use pyo3::IntoPyObjectExt;

/// A Lamlet variant, distinct from a record dictionary.
#[pyclass(name = "Variant", module = "lamlet", frozen)]
pub(crate) struct Variant {
    tag: String,
    payload: Py<PyAny>,
}

#[pymethods]
impl Variant {
    /// Create a variant from its tag and payload.
    #[new]
    fn new(tag: String, payload: Bound<'_, PyAny>) -> Variant {
        Variant {
            tag,
            payload: payload.unbind(),
        }
    }

    /// The variant's alternative label.
    #[getter]
    fn tag(&self) -> &str {
        &self.tag
    }

    /// The variant's payload, converted recursively.
    #[getter]
    fn payload(&self, py: Python<'_>) -> Py<PyAny> {
        self.payload.clone_ref(py)
    }
}

/// Convert one Python value to a Lamlet value, naming it in conversion errors.
pub(crate) fn python_to_value(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    path: &str,
) -> PyResult<Value> {
    let mut ancestors = HashSet::new();
    let data = python_to_data(py, value, path, 1, &mut ancestors)?;
    data.to_value().map_err(|message| invalid(path, &message))
}

/// Convert a saved value or a call result back to Python.
pub(crate) fn value_to_python(py: Python<'_>, value: &Value, path: &str) -> PyResult<Py<PyAny>> {
    let data = Data::from_value(value).map_err(|message| invalid(path, &message))?;
    data_to_python(py, &data, path)
}

fn python_to_data<'py>(
    py: Python<'py>,
    value: &Bound<'py, PyAny>,
    path: &str,
    depth: usize,
    ancestors: &mut HashSet<usize>,
) -> PyResult<Data> {
    if depth > MAX_TYPE_DEPTH {
        return Err(invalid(
            path,
            &format!("nesting exceeds the {MAX_TYPE_DEPTH}-level limit"),
        ));
    }
    if value.is_none() {
        return Ok(Data::Unit);
    }
    if value.is_instance_of::<PyBool>() {
        let value = value
            .extract::<bool>()
            .map_err(|_| invalid(path, "expected a boolean"))?;
        return Ok(Data::Bool(value));
    }
    if value.is_instance_of::<PyInt>() {
        let value = value.extract::<i64>().map_err(|_| {
            PyOverflowError::new_err(format!(
                "{path}: integer does not fit in a signed 64-bit integer"
            ))
        })?;
        return Ok(Data::Int(value));
    }
    if value.is_instance_of::<PyFloat>() {
        let value = value
            .extract::<f64>()
            .map_err(|_| invalid(path, "expected a float"))?;
        if !value.is_finite() {
            return Err(invalid(path, "a float must be finite"));
        }
        return Ok(Data::Float(value));
    }
    if let Ok(value) = value.cast::<PyString>() {
        let value = value
            .to_str()
            .map_err(|_| invalid(path, "a string contains a lone surrogate"))?;
        return Ok(Data::String(value.to_owned()));
    }
    if let Ok(list) = value.cast::<PyList>() {
        let slot = value.as_ptr() as usize;
        if !ancestors.insert(slot) {
            return Err(invalid(path, "a list contains itself"));
        }
        let mut items = Vec::with_capacity(list.len());
        for (index, item) in list.iter().enumerate() {
            items.push(python_to_data(
                py,
                &item,
                &format!("{path}[{index}]"),
                depth + 1,
                ancestors,
            )?);
        }
        ancestors.remove(&slot);
        return Ok(Data::List(items));
    }
    if let Ok(dict) = value.cast::<PyDict>() {
        let slot = value.as_ptr() as usize;
        if !ancestors.insert(slot) {
            return Err(invalid(path, "a dictionary contains itself"));
        }
        let mut fields = BTreeMap::new();
        for (key, item) in dict.iter() {
            let key = key
                .cast::<PyString>()
                .map_err(|_| invalid(path, "dictionary keys must be strings"))?;
            let key = key
                .to_str()
                .map_err(|_| invalid(path, "a dictionary key contains a lone surrogate"))?;
            let key = key.to_owned();
            let item_path = format!("{path}[{key:?}]");
            fields.insert(
                key,
                python_to_data(py, &item, &item_path, depth + 1, ancestors)?,
            );
        }
        ancestors.remove(&slot);
        return Ok(Data::Record(fields));
    }
    if let Ok(variant) = value.cast::<Variant>() {
        let slot = value.as_ptr() as usize;
        if !ancestors.insert(slot) {
            return Err(invalid(path, "a variant contains itself"));
        }
        let (tag, payload) = {
            let variant = variant.borrow();
            (variant.tag.clone(), variant.payload.clone_ref(py))
        };
        let payload = python_to_data(
            py,
            payload.bind(py),
            &format!("{path}#{tag}"),
            depth + 1,
            ancestors,
        )?;
        ancestors.remove(&slot);
        return Ok(Data::Variant(tag, Box::new(payload)));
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

fn data_to_python(py: Python<'_>, data: &Data, path: &str) -> PyResult<Py<PyAny>> {
    match data {
        Data::Unit => Ok(py.None()),
        Data::Bool(value) => value.into_py_any(py),
        Data::Int(value) => value.into_py_any(py),
        Data::Float(value) => value.into_py_any(py),
        Data::String(value) => value.clone().into_py_any(py),
        Data::List(items) => {
            let list = PyList::empty(py);
            for (index, item) in items.iter().enumerate() {
                list.append(data_to_python(py, item, &format!("{path}[{index}]"))?)?;
            }
            Ok(list.into_any().unbind())
        }
        Data::Record(fields) => {
            let dict = PyDict::new(py);
            for (label, item) in fields {
                dict.set_item(label, data_to_python(py, item, &format!("{path}.{label}"))?)?;
            }
            Ok(dict.into_any().unbind())
        }
        Data::Variant(tag, payload) => {
            let payload = data_to_python(py, payload, &format!("{path}#{tag}"))?;
            Ok(Py::new(
                py,
                Variant {
                    tag: tag.clone(),
                    payload,
                },
            )?
            .into_any())
        }
        Data::Type(_) => Err(invalid(path, "a Lamlet Type has no Python representation")),
    }
}

fn invalid(path: &str, message: &str) -> PyErr {
    PyTypeError::new_err(format!("{path}: {message}"))
}
