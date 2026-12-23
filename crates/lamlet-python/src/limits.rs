//! Budget limits exposed to Python.

use lamlet::embed;
use pyo3::prelude::*;

/// Lamlet evaluation budgets.
#[pyclass(name = "Limits", module = "lamlet", frozen)]
#[derive(Clone)]
pub(crate) struct PyLimits {
    max_instructions: u64,
    max_frames: usize,
    max_stack: usize,
    max_alloc_bytes: usize,
    max_string_bytes: usize,
    max_native_calls: u64,
}

impl PyLimits {
    fn from_embed(limits: embed::Limits) -> PyLimits {
        PyLimits {
            max_instructions: limits.max_instructions,
            max_frames: limits.max_frames,
            max_stack: limits.max_stack,
            max_alloc_bytes: limits.max_alloc_bytes,
            max_string_bytes: limits.max_string_bytes,
            max_native_calls: limits.max_native_calls,
        }
    }

    pub(crate) fn to_embed(&self) -> embed::Limits {
        embed::Limits {
            max_instructions: self.max_instructions,
            max_frames: self.max_frames,
            max_stack: self.max_stack,
            max_alloc_bytes: self.max_alloc_bytes,
            max_string_bytes: self.max_string_bytes,
            max_native_calls: self.max_native_calls,
        }
    }
}

#[pymethods]
impl PyLimits {
    /// Runtime defaults, with the given fields overridden.
    #[new]
    #[pyo3(signature = (
        max_instructions=None,
        max_frames=None,
        max_stack=None,
        max_alloc_bytes=None,
        max_string_bytes=None,
        max_native_calls=None
    ))]
    fn new(
        max_instructions: Option<u64>,
        max_frames: Option<usize>,
        max_stack: Option<usize>,
        max_alloc_bytes: Option<usize>,
        max_string_bytes: Option<usize>,
        max_native_calls: Option<u64>,
    ) -> PyLimits {
        let default = embed::Limits::default();
        PyLimits {
            max_instructions: max_instructions.unwrap_or(default.max_instructions),
            max_frames: max_frames.unwrap_or(default.max_frames),
            max_stack: max_stack.unwrap_or(default.max_stack),
            max_alloc_bytes: max_alloc_bytes.unwrap_or(default.max_alloc_bytes),
            max_string_bytes: max_string_bytes.unwrap_or(default.max_string_bytes),
            max_native_calls: max_native_calls.unwrap_or(default.max_native_calls),
        }
    }

    /// The default limits Lamlet uses to prepare a document.
    #[staticmethod]
    fn preparation() -> PyLimits {
        PyLimits::from_embed(embed::Limits::static_default())
    }

    #[getter]
    fn max_instructions(&self) -> u64 {
        self.max_instructions
    }

    #[getter]
    fn max_frames(&self) -> usize {
        self.max_frames
    }

    #[getter]
    fn max_stack(&self) -> usize {
        self.max_stack
    }

    #[getter]
    fn max_alloc_bytes(&self) -> usize {
        self.max_alloc_bytes
    }

    #[getter]
    fn max_string_bytes(&self) -> usize {
        self.max_string_bytes
    }

    #[getter]
    fn max_native_calls(&self) -> u64 {
        self.max_native_calls
    }
}
