//! Python exceptions raised by Lamlet's embedding boundary.

use lamlet::embed::{self, ErrorKind, Location, ValidationError};
use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;
use pyo3::types::{PyList, PyType};

create_exception!(
    lamlet,
    LamletError,
    PyException,
    "A Lamlet embedding error."
);
create_exception!(lamlet, CheckError, LamletError, "A Lamlet check failed.");
create_exception!(
    lamlet,
    LinkError,
    LamletError,
    "A Lamlet program could not be linked."
);
create_exception!(
    lamlet,
    EvalError,
    LamletError,
    "A Lamlet evaluation failed."
);
create_exception!(
    lamlet,
    ValueMismatchError,
    LamletError,
    "A value did not match Lamlet's expectation."
);
create_exception!(
    lamlet,
    ContractError,
    ValueMismatchError,
    "A value did not satisfy an inferred host contract."
);
create_exception!(
    lamlet,
    RegistryError,
    LamletError,
    "A Lamlet native could not be registered."
);
create_exception!(
    lamlet,
    InternalError,
    LamletError,
    "Lamlet caught an internal panic."
);
create_exception!(
    lamlet,
    ThreadError,
    LamletError,
    "A Lamlet handle was used from another thread."
);

/// A source position carried by a diagnostic.
#[pyclass(name = "SourceLocation", module = "lamlet", frozen)]
#[derive(Clone)]
pub(crate) struct SourceLocation {
    file: String,
    line: usize,
    column: usize,
    end_line: usize,
    end_column: usize,
    start: u32,
    end: u32,
}

impl From<Location> for SourceLocation {
    fn from(location: Location) -> SourceLocation {
        SourceLocation {
            file: location.file,
            line: location.line,
            column: location.column,
            end_line: location.end_line,
            end_column: location.end_column,
            start: location.start,
            end: location.end,
        }
    }
}

#[pymethods]
impl SourceLocation {
    #[getter]
    fn file(&self) -> &str {
        &self.file
    }

    #[getter]
    fn line(&self) -> usize {
        self.line
    }

    #[getter]
    fn column(&self) -> usize {
        self.column
    }

    #[getter]
    fn end_line(&self) -> usize {
        self.end_line
    }

    #[getter]
    fn end_column(&self) -> usize {
        self.end_column
    }

    #[getter]
    fn start(&self) -> u32 {
        self.start
    }

    #[getter]
    fn end(&self) -> u32 {
        self.end
    }

    fn __str__(&self) -> String {
        format!("{}:{}:{}", self.file, self.line, self.column)
    }
}

/// One structured diagnostic of a Lamlet error.
#[pyclass(name = "Diagnostic", module = "lamlet", frozen)]
pub(crate) struct Diagnostic {
    message: String,
    kind: String,
    location: Option<Location>,
}

#[pymethods]
impl Diagnostic {
    #[getter]
    fn message(&self) -> &str {
        &self.message
    }

    #[getter]
    fn kind(&self) -> &str {
        &self.kind
    }

    #[getter]
    fn location(&self) -> Option<SourceLocation> {
        self.location.clone().map(SourceLocation::from)
    }
}

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add_class::<SourceLocation>()?;
    module.add_class::<Diagnostic>()?;
    module.add("LamletError", py.get_type::<LamletError>())?;
    module.add("CheckError", py.get_type::<CheckError>())?;
    module.add("LinkError", py.get_type::<LinkError>())?;
    module.add("EvalError", py.get_type::<EvalError>())?;
    module.add("ValueMismatchError", py.get_type::<ValueMismatchError>())?;
    module.add("ContractError", py.get_type::<ContractError>())?;
    module.add("RegistryError", py.get_type::<RegistryError>())?;
    module.add("InternalError", py.get_type::<InternalError>())?;
    module.add("ThreadError", py.get_type::<ThreadError>())?;
    Ok(())
}

/// The exception class for an embedding error kind.
fn error_type(py: Python<'_>, kind: ErrorKind) -> Bound<'_, PyType> {
    match kind {
        ErrorKind::Check => py.get_type::<CheckError>(),
        ErrorKind::Link => py.get_type::<LinkError>(),
        ErrorKind::Runtime => py.get_type::<EvalError>(),
        ErrorKind::Value => py.get_type::<ValueMismatchError>(),
        ErrorKind::Registry => py.get_type::<RegistryError>(),
        ErrorKind::Internal => py.get_type::<InternalError>(),
    }
}

fn kind_name(kind: ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Check => "check",
        ErrorKind::Link => "link",
        ErrorKind::Runtime => "runtime",
        ErrorKind::Value => "value",
        ErrorKind::Registry => "registry",
        ErrorKind::Internal => "internal",
    }
}

fn diagnostics<'py>(py: Python<'py>, error: &embed::Error) -> PyResult<Bound<'py, PyList>> {
    let list = PyList::empty(py);
    for (diagnostic, location) in error.diagnostics().iter().zip(error.locations()) {
        let item = Diagnostic {
            message: diagnostic.message.clone(),
            kind: diagnostic.kind.as_str().to_owned(),
            location,
        };
        list.append(Py::new(py, item)?)?;
    }
    Ok(list)
}

/// Convert an embedding error into the corresponding Python exception, with its diagnostics attached.
pub(crate) fn lamlet_error(py: Python<'_>, error: embed::Error) -> PyErr {
    let kind = error.kind();
    let diagnostics = match diagnostics(py, &error) {
        Ok(list) => list,
        Err(error) => return error,
    };
    let ty = error_type(py, kind);
    let message = error.render();
    let exception = match ty.call1((message,)) {
        Ok(exception) => exception,
        Err(error) => return error,
    };
    if let Err(error) = exception.setattr("diagnostics", diagnostics) {
        return error;
    }
    if let Err(error) = exception.setattr("kind", kind_name(kind)) {
        return error;
    }
    PyErr::from_value(exception)
}

/// The exception for a handle used away from its owning thread.
pub(crate) fn thread_error(py: Python<'_>, message: impl Into<String>) -> PyErr {
    let exception = ThreadError::new_err(message.into());
    let value = exception.value(py);
    let _ = value.setattr("diagnostics", PyList::empty(py));
    let _ = value.setattr("kind", "thread");
    exception
}

/// A structural contract-validation failure. It uses the value-mismatch category and also carries the
/// failing path and expected/received descriptions as attributes.
pub(crate) fn contract_validation_error(py: Python<'_>, error: ValidationError) -> PyErr {
    let message = format!("contract validation failed: {error}");
    let exception = ContractError::new_err(message.clone());
    let value = exception.value(py);
    let diagnostics = PyList::empty(py);
    if let Ok(diagnostic) = Py::new(
        py,
        Diagnostic {
            message: message.clone(),
            kind: "value".into(),
            location: error.required_by.clone(),
        },
    ) {
        let _ = diagnostics.append(diagnostic);
    }
    let _ = value.setattr("diagnostics", diagnostics);
    let _ = value.setattr("kind", "value");
    let _ = value.setattr("path", error.path);
    let _ = value.setattr("expected", error.expected);
    let _ = value.setattr("received", error.received);
    match error.message {
        Some(message) => {
            let _ = value.setattr("message", message);
        }
        None => {
            let _ = value.setattr("message", py.None());
        }
    }
    match error.required_by {
        Some(location) => {
            if let Ok(location) = Py::new(py, SourceLocation::from(location)) {
                let _ = value.setattr("required_by", location);
            }
        }
        None => {
            let _ = value.setattr("required_by", py.None());
        }
    }
    exception
}

/// The exception for a native registration failure with no Lamlet diagnostics.
pub(crate) fn registry_error(py: Python<'_>, message: impl Into<String>) -> PyErr {
    let exception = RegistryError::new_err(message.into());
    let value = exception.value(py);
    let _ = value.setattr("diagnostics", PyList::empty(py));
    let _ = value.setattr("kind", "registry");
    exception
}

/// A check error with one static diagnostic, for a host-side checking restriction.
pub(crate) fn check_error(py: Python<'_>, message: impl Into<String>) -> PyErr {
    let message = message.into();
    let exception = CheckError::new_err(message.clone());
    let value = exception.value(py);
    let diagnostics = PyList::empty(py);
    if let Ok(diagnostic) = Py::new(
        py,
        Diagnostic {
            message: message.clone(),
            kind: "static".into(),
            location: None,
        },
    ) {
        let _ = diagnostics.append(diagnostic);
    }
    let _ = value.setattr("diagnostics", diagnostics);
    let _ = value.setattr("kind", "check");
    exception
}
