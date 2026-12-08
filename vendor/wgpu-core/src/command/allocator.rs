use alloc::{boxed::Box, vec::Vec};

use crate::lock::{rank, Mutex};

/// A pool of free [`wgpu_hal::CommandEncoder`]s, owned by a `Device`.
///
/// Each encoder in this list is in the "closed" state.
///
/// Since a raw [`CommandEncoder`][ce] is itself a pool for allocating
/// raw [`CommandBuffer`][cb]s, this is a pool of pools.
///
/// [`wgpu_hal::CommandEncoder`]: hal::CommandEncoder
/// [ce]: hal::CommandEncoder
/// [cb]: hal::Api::CommandBuffer
pub(crate) struct CommandAllocator {
    free_encoders: Mutex<FreeEncoders>,
}

/// glacier: the free list is a stack, so encoders below its low-water mark sat unused; every
/// `IDLE_WINDOW` acquisitions those are destroyed (each is a Vulkan command pool holding up to
/// 16 command buffers from the burst that made it).
struct FreeEncoders {
    list: Vec<Box<dyn hal::DynCommandEncoder>>,
    /// Fewest free encoders seen since the window began: the bottom `low` were never taken.
    low: usize,
    acquired: u32,
}

const IDLE_WINDOW: u32 = 512;

impl CommandAllocator {
    pub(crate) fn new() -> Self {
        Self {
            free_encoders: Mutex::new(
                rank::COMMAND_ALLOCATOR_FREE_ENCODERS,
                FreeEncoders {
                    list: Vec::new(),
                    low: 0,
                    acquired: 0,
                },
            ),
        }
    }

    /// Return a fresh [`wgpu_hal::CommandEncoder`] in the "closed" state.
    ///
    /// If we have free encoders in the pool, take one of those. Otherwise,
    /// create a new one on `device`.
    ///
    /// [`wgpu_hal::CommandEncoder`]: hal::CommandEncoder
    pub(crate) fn acquire_encoder(
        &self,
        device: &dyn hal::DynDevice,
        queue: &dyn hal::DynQueue,
    ) -> Result<Box<dyn hal::DynCommandEncoder>, hal::DeviceError> {
        let mut free = self.free_encoders.lock();
        let popped = free.list.pop();
        free.low = free.low.min(free.list.len());
        free.acquired += 1;
        if free.acquired >= IDLE_WINDOW {
            let idle = free.low;
            let idle: Vec<_> = free.list.drain(..idle).collect();
            free.low = free.list.len();
            free.acquired = 0;
            drop(free);
            // Dropping a hal encoder destroys its command pool.
            drop(idle);
        } else {
            drop(free);
        }
        match popped {
            Some(encoder) => Ok(encoder),
            None => unsafe {
                let hal_desc = hal::CommandEncoderDescriptor { label: None, queue };
                device.create_command_encoder(&hal_desc)
            },
        }
    }

    /// Add `encoder` back to the free pool, or destroy it once the pool holds `MAX_FREE`.
    ///
    /// glacier: unbounded, a burst of encoders (a room loading) stayed allocated for good,
    /// each a Vulkan command pool with its command buffers (radv keeps their memory).
    pub(crate) fn release_encoder(&self, encoder: Box<dyn hal::DynCommandEncoder>) {
        const MAX_FREE: usize = 8;
        let mut free = self.free_encoders.lock();
        if free.list.len() < MAX_FREE {
            free.list.push(encoder);
        } else {
            // Dropping a hal encoder destroys its command pool.
            drop(free);
            drop(encoder);
        }
    }
}
