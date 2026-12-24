//! Conversions between Python values and Lamlet values.

use std::collections::{BTreeMap, HashSet};

use lamlet::embed::{Data, Value, MAX_TYPE_DEPTH};
use pyo3::class::{PyTraverseError, PyVisit};
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};
use pyo3::IntoPyObjectExt;

/// Bound the work and memory one boundary operation may allocate while converting values.
pub(crate) const MAX_CONVERSION_NODES: usize = 1_000_000;
pub(crate) const MAX_CONVERSION_BYTES: usize = 64 * 1024 * 1024;

pub(crate) struct ConversionBudget {
    nodes: usize,
    bytes: usize,
}

impl ConversionBudget {
    pub(crate) fn new() -> ConversionBudget {
        ConversionBudget {
            nodes: MAX_CONVERSION_NODES,
            bytes: MAX_CONVERSION_BYTES,
        }
    }

    fn node(&mut self, path: &str) -> PyResult<()> {
        if self.nodes == 0 {
            return Err(invalid(
                path,
                &format!("conversion exceeds the {MAX_CONVERSION_NODES}-node limit"),
            ));
        }
        self.nodes -= 1;
        Ok(())
    }

    fn bytes(&mut self, bytes: usize, path: &str) -> PyResult<()> {
        if bytes > self.bytes {
            return Err(invalid(
                path,
                &format!("conversion exceeds the {MAX_CONVERSION_BYTES}-byte limit"),
            ));
        }
        self.bytes -= bytes;
        Ok(())
    }
}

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

    /// Let Python's cyclic collector see the reference held by the payload.
    fn __traverse__(&self, visit: PyVisit<'_>) -> Result<(), PyTraverseError> {
        visit.call(&self.payload)
    }
}

/// Convert one Python value to a Lamlet value, naming it in conversion errors.
pub(crate) fn python_to_value(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    path: &str,
    budget: &mut ConversionBudget,
) -> PyResult<Value> {
    let mut ancestors = HashSet::new();
    let data = python_to_data(py, value, path, 1, &mut ancestors, budget)?;
    data.to_value().map_err(|message| invalid(path, &message))
}

/// Convert a saved value or a call result back to Python.
pub(crate) fn value_to_python(
    py: Python<'_>,
    value: &Value,
    path: &str,
    budget: &mut ConversionBudget,
) -> PyResult<Py<PyAny>> {
    budget.node(path)?;
    match value {
        Value::Unit => Ok(py.None()),
        Value::Bool(value) => value.into_py_any(py),
        Value::Int(value) => value.into_py_any(py),
        Value::Float(value) => value.into_py_any(py),
        Value::Str(value) => {
            budget.bytes(value.len(), path)?;
            value.to_string().into_py_any(py)
        }
        Value::List(values) => {
            let list = PyList::empty(py);
            for (index, value) in values.iter().enumerate() {
                let value = value_to_python(py, &value, &format!("{path}[{index}]"), budget)?;
                list.append(value)?;
            }
            Ok(list.into_any().unbind())
        }
        Value::Record(fields) => {
            let dict = PyDict::new(py);
            for (label, value) in fields.iter() {
                let label = label.as_ref();
                let field_path = format!("{path}[{label:?}]");
                budget.node(&field_path)?;
                budget.bytes(label.len(), &field_path)?;
                let value = value_to_python(py, value, &field_path, budget)?;
                dict.set_item(label, value)?;
            }
            Ok(dict.into_any().unbind())
        }
        Value::Variant(variant) => {
            let (tag, payload) = &**variant;
            let tag = tag.as_ref();
            let variant_path = format!("{path}#{tag}");
            budget.node(&variant_path)?;
            budget.bytes(tag.len(), &variant_path)?;
            let payload = value_to_python(py, payload, &variant_path, budget)?;
            Ok(Py::new(
                py,
                Variant {
                    tag: tag.to_owned(),
                    payload,
                },
            )?
            .into_any())
        }
        other => Err(invalid(
            path,
            &format!(
                "a Lamlet {} has no Python representation",
                other.type_name()
            ),
        )),
    }
}

fn python_to_data<'py>(
    py: Python<'py>,
    value: &Bound<'py, PyAny>,
    path: &str,
    depth: usize,
    ancestors: &mut HashSet<usize>,
    budget: &mut ConversionBudget,
) -> PyResult<Data> {
    if depth > MAX_TYPE_DEPTH {
        return Err(invalid(
            path,
            &format!("nesting exceeds the {MAX_TYPE_DEPTH}-level limit"),
        ));
    }
    budget.node(path)?;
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
        budget.bytes(value.len(), path)?;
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
                budget,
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
            let item_path = format!("{path}[{key:?}]");
            if !is_label(key) {
                return Err(invalid(
                    &item_path,
                    &format!("`{key}` is not a valid record field label"),
                ));
            }
            budget.node(&item_path)?;
            budget.bytes(key.len(), &item_path)?;
            let key = key.to_owned();
            fields.insert(
                key,
                python_to_data(py, &item, &item_path, depth + 1, ancestors, budget)?,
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
        if !is_label(&tag) {
            return Err(invalid(
                path,
                &format!("`{tag}` is not a valid variant alternative label"),
            ));
        }
        let payload_path = format!("{path}#{tag}");
        budget.node(&payload_path)?;
        budget.bytes(tag.len(), &payload_path)?;
        let payload = python_to_data(
            py,
            payload.bind(py),
            &payload_path,
            depth + 1,
            ancestors,
            budget,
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

fn is_label(label: &str) -> bool {
    let mut chars = label.chars();
    match chars.next() {
        Some(c) if c.is_alphabetic() || c == '_' => {}
        _ => return false,
    }
    let rest: Vec<char> = chars.collect();
    rest.iter().enumerate().all(|(index, c)| {
        c.is_alphanumeric()
            || *c == '_'
            || (*c == '-'
                && rest
                    .get(index + 1)
                    .is_some_and(|next| next.is_alphanumeric() || *next == '_'))
    })
}

fn invalid(path: &str, message: &str) -> PyErr {
    PyTypeError::new_err(format!("{path}: {message}"))
}
