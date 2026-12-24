//! Conversions between Python values and Lamlet values.

use std::collections::{BTreeMap, HashSet};

use lamlet::embed::{self, Data, Region, Value, MAX_TYPE_DEPTH};
use pyo3::class::{PyTraverseError, PyVisit};
use pyo3::exceptions::{PyOverflowError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};
use pyo3::IntoPyObjectExt;

/// Bound the work and memory one boundary operation may allocate while converting values.
pub(crate) const MAX_CONVERSION_NODES: usize = 1_000_000;
pub(crate) const MAX_CONVERSION_BYTES: usize = 64 * 1024 * 1024;

/// Bound the diagnostic path and label text carried by conversion errors.
const MAX_PATH_BYTES: usize = 512;
const MAX_LABEL_BYTES: usize = 128;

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

    fn node(&mut self, path: &Path) -> PyResult<()> {
        if self.nodes == 0 {
            return Err(invalid(
                path,
                &format!("conversion exceeds the {MAX_CONVERSION_NODES}-node limit"),
            ));
        }
        self.nodes -= 1;
        Ok(())
    }

    fn bytes(&mut self, bytes: usize, path: &Path) -> PyResult<()> {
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

/// A conversion path kept as components and formatted only for an error. Components and the
/// rendered path are bounded, so a long label never makes an error message unbounded.
struct Path {
    root: String,
    components: Vec<Component>,
}

enum Component {
    Index(usize),
    Field(String),
    Variant(String),
}

impl Path {
    fn new(root: &str) -> Path {
        Path {
            root: bounded(root, MAX_PATH_BYTES),
            components: Vec::new(),
        }
    }

    fn push_index(&mut self, index: usize) {
        self.components.push(Component::Index(index));
    }

    fn push_field(&mut self, label: &str) {
        self.components
            .push(Component::Field(bounded(label, MAX_LABEL_BYTES)));
    }

    fn push_variant(&mut self, tag: &str) {
        self.components
            .push(Component::Variant(bounded(tag, MAX_LABEL_BYTES)));
    }

    fn pop(&mut self) {
        self.components.pop();
    }

    fn render(&self) -> String {
        let mut out = String::new();
        let mut truncated = false;
        append_bounded(&mut out, &self.root, &mut truncated);
        for component in &self.components {
            if truncated {
                break;
            }
            match component {
                Component::Index(index) => {
                    append_bounded(&mut out, &format!("[{index}]"), &mut truncated)
                }
                Component::Field(label) => {
                    append_bounded(&mut out, &format!("[{label:?}]"), &mut truncated)
                }
                Component::Variant(tag) => {
                    append_bounded(&mut out, &format!("#{tag}"), &mut truncated)
                }
            }
        }
        if truncated {
            out.push_str("...");
        }
        out
    }
}

fn bounded(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.saturating_sub(3);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

fn append_bounded(out: &mut String, text: &str, truncated: &mut bool) {
    if *truncated {
        return;
    }
    let room = MAX_PATH_BYTES.saturating_sub(3).saturating_sub(out.len());
    if text.len() <= room {
        out.push_str(text);
        return;
    }
    let mut end = room;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    out.push_str(&text[..end]);
    *truncated = true;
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

/// The plain-text formatter for rendering: scalar values format as `embed::text` does, while a
/// value with no text form names its type instead of displaying the whole value.
pub(crate) fn plain_text(region: &Region, value: &Value) -> Result<String, String> {
    match value {
        Value::Unit | Value::Bool(_) | Value::Int(_) | Value::Float(_) | Value::Str(_) => {
            embed::text(region, value)
        }
        other => Err(format!("has no text form (a {})", other.type_name())),
    }
}

/// Convert one Python value to a Lamlet value, naming it in conversion errors.
pub(crate) fn python_to_value(
    py: Python<'_>,
    value: &Bound<'_, PyAny>,
    path: &str,
    budget: &mut ConversionBudget,
) -> PyResult<Value> {
    let mut path = Path::new(path);
    let mut ancestors = HashSet::new();
    let data = python_to_data(py, value, &mut path, 1, &mut ancestors, budget)?;
    data.to_value().map_err(|message| invalid(&path, &message))
}

/// Convert a saved value or a call result back to Python.
pub(crate) fn value_to_python(
    py: Python<'_>,
    value: &Value,
    path: &str,
    depth: usize,
    budget: &mut ConversionBudget,
) -> PyResult<Py<PyAny>> {
    let mut path = Path::new(path);
    value_to_python_at(py, value, &mut path, depth, budget)
}

fn value_to_python_at(
    py: Python<'_>,
    value: &Value,
    path: &mut Path,
    depth: usize,
    budget: &mut ConversionBudget,
) -> PyResult<Py<PyAny>> {
    if depth > MAX_TYPE_DEPTH {
        return Err(invalid(
            path,
            &format!("nesting exceeds the {MAX_TYPE_DEPTH}-level limit"),
        ));
    }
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
                path.push_index(index);
                let converted = value_to_python_at(py, &value, path, depth + 1, budget);
                path.pop();
                list.append(converted?)?;
            }
            Ok(list.into_any().unbind())
        }
        Value::Record(fields) => {
            let dict = PyDict::new(py);
            for (label, value) in fields.iter() {
                let label = label.as_ref();
                path.push_field(label);
                let converted = (|| -> PyResult<Py<PyAny>> {
                    budget.node(path)?;
                    budget.bytes(label.len(), path)?;
                    value_to_python_at(py, value, path, depth + 1, budget)
                })();
                path.pop();
                let value = converted?;
                dict.set_item(label, value)?;
            }
            Ok(dict.into_any().unbind())
        }
        Value::Variant(variant) => {
            let (tag, payload) = &**variant;
            let tag = tag.as_ref();
            path.push_variant(tag);
            let converted = (|| -> PyResult<Py<PyAny>> {
                budget.node(path)?;
                budget.bytes(tag.len(), path)?;
                let payload = value_to_python_at(py, payload, path, depth + 1, budget)?;
                Ok(Py::new(
                    py,
                    Variant {
                        tag: tag.to_owned(),
                        payload,
                    },
                )?
                .into_any())
            })();
            path.pop();
            converted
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
    path: &mut Path,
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
                "{}: integer does not fit in a signed 64-bit integer",
                path.render()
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
        let mut items = Vec::new();
        for (index, item) in list.iter().enumerate() {
            path.push_index(index);
            let converted = python_to_data(py, &item, path, depth + 1, ancestors, budget);
            path.pop();
            items.push(converted?);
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
            path.push_field(key);
            let converted = (|| -> PyResult<Data> {
                budget.node(path)?;
                budget.bytes(key.len(), path)?;
                if !is_label(key) {
                    return Err(invalid(
                        path,
                        &format!(
                            "`{}` is not a valid record field label",
                            bounded(key, MAX_LABEL_BYTES)
                        ),
                    ));
                }
                python_to_data(py, &item, path, depth + 1, ancestors, budget)
            })();
            path.pop();
            let value = converted?;
            fields.insert(key.to_owned(), value);
        }
        ancestors.remove(&slot);
        return Ok(Data::Record(fields));
    }
    if let Ok(variant) = value.cast::<Variant>() {
        let slot = value.as_ptr() as usize;
        if !ancestors.insert(slot) {
            return Err(invalid(path, "a variant contains itself"));
        }
        let variant = variant.borrow();
        let tag = variant.tag.as_str();
        path.push_variant(tag);
        let converted = (|| -> PyResult<Data> {
            budget.node(path)?;
            budget.bytes(tag.len(), path)?;
            if !is_label(tag) {
                return Err(invalid(
                    path,
                    &format!(
                        "`{}` is not a valid variant alternative label",
                        bounded(tag, MAX_LABEL_BYTES)
                    ),
                ));
            }
            let payload = variant.payload.clone_ref(py);
            let payload = python_to_data(py, payload.bind(py), path, depth + 1, ancestors, budget)?;
            Ok(Data::Variant(tag.to_owned(), Box::new(payload)))
        })();
        path.pop();
        drop(variant);
        let converted = converted?;
        ancestors.remove(&slot);
        return Ok(converted);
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
    let mut chars = chars.peekable();
    while let Some(c) = chars.next() {
        if c.is_alphanumeric() || c == '_' {
            continue;
        }
        if c == '-'
            && chars
                .peek()
                .is_some_and(|next| next.is_alphanumeric() || *next == '_')
        {
            continue;
        }
        return false;
    }
    true
}

fn invalid(path: &Path, message: &str) -> PyErr {
    PyTypeError::new_err(format!("{}: {message}", path.render()))
}
