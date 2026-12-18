//! Deterministic, thread-local fault injection for P0 safety tests. Production builds compile
//! only the no-op checkpoint so behavior cannot be altered by environment variables.
#![cfg_attr(not(test), allow(dead_code))]

#[cfg(test)]
use std::cell::{Cell, RefCell};
#[cfg(test)]
use std::collections::{HashMap, VecDeque};

use crate::HistoryError;

#[cfg(test)]
pub(crate) enum Fault {
    Error(String),
    Cancel,
    Run(Box<dyn FnOnce()>),
}

#[cfg(test)]
thread_local! {
    static FAULTS: RefCell<HashMap<String, VecDeque<Fault>>> = RefCell::new(HashMap::new());
    static CROSS_VOLUME: Cell<bool> = const { Cell::new(false) };
    static FREE_SPACE_OVERRIDE: Cell<Option<u64>> = const { Cell::new(None) };
}

#[cfg(test)]
pub(crate) fn inject_error(name: impl Into<String>, message: impl Into<String>) {
    inject(name.into(), Fault::Error(message.into()));
}

#[cfg(test)]
pub(crate) fn inject_cancel(name: impl Into<String>) {
    inject(name.into(), Fault::Cancel);
}

#[cfg(test)]
pub(crate) fn inject_run(name: impl Into<String>, run: impl FnOnce() + 'static) {
    inject(name.into(), Fault::Run(Box::new(run)));
}

#[cfg(test)]
pub(crate) fn force_cross_volume(enabled: bool) {
    CROSS_VOLUME.with(|flag| flag.set(enabled));
}

#[cfg(test)]
pub(crate) fn cross_volume_forced() -> bool {
    CROSS_VOLUME.with(Cell::get)
}

#[cfg(test)]
pub(crate) fn set_free_space_override(bytes: Option<u64>) {
    FREE_SPACE_OVERRIDE.with(|value| value.set(bytes));
}

#[cfg(test)]
pub(crate) fn free_space_override() -> Option<u64> {
    FREE_SPACE_OVERRIDE.with(Cell::get)
}

#[cfg(test)]
fn inject(name: String, fault: Fault) {
    FAULTS.with(|cell| {
        cell.borrow_mut().entry(name).or_default().push_back(fault);
    });
}

#[cfg(test)]
pub(crate) fn checkpoint(name: &str) -> Result<(), HistoryError> {
    let fault = FAULTS.with(|cell| {
        cell.borrow_mut()
            .get_mut(name)
            .and_then(|queue| queue.pop_front())
    });
    match fault {
        Some(Fault::Error(message)) => Err(HistoryError::Io(std::io::Error::other(message))),
        Some(Fault::Cancel) => Err(HistoryError::Cancelled),
        Some(Fault::Run(run)) => {
            run();
            Ok(())
        }
        None => Ok(()),
    }
}

#[cfg(not(test))]
#[inline]
pub(crate) fn checkpoint(_name: &str) -> Result<(), HistoryError> {
    Ok(())
}

#[cfg(not(test))]
#[inline]
pub(crate) fn cross_volume_forced() -> bool {
    false
}

#[cfg(not(test))]
#[inline]
pub(crate) fn free_space_override() -> Option<u64> {
    None
}
