//! Python bindings for Lamlet's embedding surface.

mod api;
mod error;
mod limits;
mod native;
mod thread;
mod value;

use pyo3::prelude::*;

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    error::register(module)?;
    module.add_class::<api::PyEngine>()?;
    module.add_class::<api::PyDocument>()?;
    module.add_class::<api::PyContract>()?;
    module.add_class::<api::PyInstance>()?;
    module.add_class::<limits::PyLimits>()?;
    module.add_class::<native::PyNativeContext>()?;
    module.add_class::<value::Variant>()?;
    module.add_function(wrap_pyfunction!(api::py_compile, module)?)?;
    module.add_function(wrap_pyfunction!(api::py_render, module)?)?;
    Ok(())
}
