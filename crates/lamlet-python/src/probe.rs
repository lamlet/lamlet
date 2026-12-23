//! Temporary thread-confinement probe used while the binding skeleton is de-risked.

use std::cell::Cell;
use std::rc::Rc;

use pyo3::prelude::*;

use crate::error::ThreadError;
use crate::thread::ThreadBound;

#[pyclass]
pub(crate) struct Probe {
    value: ThreadBound<Rc<Cell<i64>>>,
}

impl Probe {
    fn check<T>(value: Result<T, crate::thread::WrongThread>) -> PyResult<T> {
        value.map_err(|_| ThreadError::new_err("this handle belongs to another thread"))
    }
}

#[pymethods]
impl Probe {
    #[new]
    fn new(value: i64) -> Self {
        Probe { value: ThreadBound::new(Rc::new(Cell::new(value))) }
    }

    fn get(&self) -> PyResult<i64> {
        Ok(Self::check(self.value.borrow())?.get())
    }

    fn set(&self, value: i64) -> PyResult<()> {
        Self::check(self.value.borrow_mut())?.set(value);
        Ok(())
    }

    fn child(&self) -> PyResult<Probe> {
        let shared = Self::check(self.value.borrow())?.clone();
        Ok(Probe { value: ThreadBound::new(shared) })
    }
}
