//! Owner-thread confinement for handles that contain `!Send` Lamlet values.

use std::cell::{Ref, RefCell, RefMut};
use std::mem::ManuallyDrop;
use std::thread::{self, ThreadId};

/// The caller is not on the thread that created the handle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WrongThread;

/// A value that only its creating thread may touch.
///
/// Lamlet's `Engine`, `Document`, and `Instance` use `Rc` and `RefCell`, so they are `!Send`. A Python
/// object containing one can nevertheless be handed to another Python thread. Every method checks the owner
/// thread before borrowing the value; `Send` is implemented only for that checked access. Destruction is the
/// other path: if CPython drops the last reference on another thread, the inner value is leaked rather than
/// dropping `!Send` data on the wrong thread.
pub(crate) struct ThreadBound<T> {
    owner: ThreadId,
    value: ManuallyDrop<RefCell<T>>,
}

// SAFETY: the inner value is reachable only through `borrow` and `borrow_mut`, which both check `owner`
// before accessing it. The only other access is `Drop`, which drops the inner value only on the owner thread
// and otherwise leaves it untouched. No Python callback or GIL release happens while the inner value is held.
unsafe impl<T> Send for ThreadBound<T> {}

// SAFETY: a shared reference exposes only `borrow`, `borrow_mut`, and `Drop`, all of which check the owner
// thread before touching the inner value. The fields are private, so no other safe code can reach it.
unsafe impl<T> Sync for ThreadBound<T> {}

impl<T> ThreadBound<T> {
    pub(crate) fn new(value: T) -> Self {
        ThreadBound {
            owner: thread::current().id(),
            value: ManuallyDrop::new(RefCell::new(value)),
        }
    }

    pub(crate) fn borrow(&self) -> Result<Ref<'_, T>, WrongThread> {
        self.check()?;
        Ok(self.value.borrow())
    }

    pub(crate) fn borrow_mut(&self) -> Result<RefMut<'_, T>, WrongThread> {
        self.check()?;
        Ok(self.value.borrow_mut())
    }

    fn check(&self) -> Result<(), WrongThread> {
        if thread::current().id() == self.owner {
            Ok(())
        } else {
            Err(WrongThread)
        }
    }
}

impl<T> Drop for ThreadBound<T> {
    fn drop(&mut self) {
        if thread::current().id() == self.owner {
            // SAFETY: this is the owner thread, so dropping the inner value is on the right thread.
            unsafe { ManuallyDrop::drop(&mut self.value) };
        }
    }
}
