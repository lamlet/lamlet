//! Python exceptions raised by Lamlet's embedding boundary.

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::prelude::*;

create_exception!(lamlet, LamletError, PyException, "A Lamlet embedding error.");
create_exception!(lamlet, CheckError, LamletError, "A Lamlet check failed.");
create_exception!(lamlet, LinkError, LamletError, "A Lamlet program could not be linked.");
create_exception!(lamlet, EvalError, LamletError, "A Lamlet evaluation failed.");
create_exception!(lamlet, ValueMismatchError, LamletError, "A value did not match Lamlet's expectation.");
create_exception!(lamlet, RegistryError, LamletError, "A Lamlet native could not be registered.");
create_exception!(lamlet, InternalError, LamletError, "Lamlet caught an internal panic.");
create_exception!(lamlet, ThreadError, LamletError, "A Lamlet handle was used from another thread.");

pub(crate) fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    let py = module.py();
    module.add("LamletError", py.get_type::<LamletError>())?;
    module.add("CheckError", py.get_type::<CheckError>())?;
    module.add("LinkError", py.get_type::<LinkError>())?;
    module.add("EvalError", py.get_type::<EvalError>())?;
    module.add("ValueMismatchError", py.get_type::<ValueMismatchError>())?;
    module.add("RegistryError", py.get_type::<RegistryError>())?;
    module.add("InternalError", py.get_type::<InternalError>())?;
    module.add("ThreadError", py.get_type::<ThreadError>())?;
    Ok(())
}
