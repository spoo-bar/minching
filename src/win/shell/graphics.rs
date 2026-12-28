//! The graphics device that all windows draw with.

use std::cell::{Cell, RefCell};
use std::thread;
use std::thread::JoinHandle;
use windows::Win32::Foundation::E_FAIL;
use windows::core::Result;
use windows_canvas::GpuDevice;

/// The graphics device, made again after it was lost.
pub struct Graphics {
    /// The first one, which another thread makes while the window is set up.
    first: Cell<Option<JoinHandle<Handover>>>,
    device: RefCell<Option<GpuDevice>>,
}

pub struct Handover(Result<GpuDevice>);

// SAFETY: Direct3D devices are free-threaded, and Direct2D's
// single-threaded objects may change threads as long as only one uses them at a time.
unsafe impl Send for Handover {}

impl Graphics {
    pub fn start() -> Self {
        let first = thread::spawn(|| Handover(GpuDevice::new_or_warp()));
        Self {
            first: Cell::new(Some(first)),
            device: RefCell::default(),
        }
    }

    pub(super) fn get(&self) -> Result<GpuDevice> {
        let mut device = self.device.borrow_mut();
        if let Some(device) = &*device {
            return Ok(device.clone());
        }
        let new = match self.first.take() {
            Some(first) => first.join().map_or(Err(E_FAIL.into()), |first| first.0)?,
            None => GpuDevice::new_or_warp()?,
        };
        *device = Some(new.clone());
        Ok(new)
    }

    pub(super) fn forget(&self) {
        self.device.replace(None);
    }
}
