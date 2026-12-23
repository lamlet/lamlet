//! Python bindings for Lamlet's embedding surface.

mod error;
mod probe;
mod thread;

use pyo3::prelude::*;

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    error::register(module)?;
    module.add_class::<probe::Probe>()?;
    Ok(())
}
