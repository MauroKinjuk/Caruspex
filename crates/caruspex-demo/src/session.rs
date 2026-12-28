//! A pack run that survives the reconnect after a pack disconnect.
//!
//! All state of a pack run lives in its transport: the demo clock origin,
//! the request count, event state, fault memory changes, signal overrides,
//! reply sequences and the disconnect state. A new connection normally
//! starts a new run at time 0. When the previous connection ended because a
//! pack event disconnected it, and the same pack and seed are chosen again,
//! the new connection continues the saved run instead, so events later on
//! the timeline (a refuel after the disconnect) still happen. A manual
//! disconnect, a pulled cable, or another pack or seed starts a new run.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use crate::pack::{PackRuntime, VehiclePack};

#[derive(Clone, Debug)]
struct SavedRun {
    pack: Arc<VehiclePack>,
    seed: u64,
    runtime: PackRuntime,
    origin: Instant,
    /// The connection ended because of a pack disconnect.
    resumable: bool,
}

/// The saved pack run of a caller that opens the demo car more than once,
/// such as the app's connect worker. Clones share the same saved run.
#[derive(Clone, Debug, Default)]
pub struct PackSession {
    saved: Arc<Mutex<Option<SavedRun>>>,
}

impl PackSession {
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the saved run, so the next connection starts at time 0.
    pub fn reset(&self) {
        *self.saved.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    /// The saved run to continue for this pack and seed, if the previous
    /// connection ended because of a pack disconnect. Taking it ends the
    /// offer: a run is continued once.
    pub(crate) fn take_resumable(
        &self,
        pack: &Arc<VehiclePack>,
        seed: u64,
    ) -> Option<(PackRuntime, Instant)> {
        let mut saved = self.saved.lock().unwrap_or_else(|e| e.into_inner());
        let run = saved.as_ref()?;
        if run.resumable && run.seed == seed && same_pack(&run.pack, pack) {
            let mut run = saved.take()?;
            // The continued run is a new connection: the pack disconnect that
            // saved it is over, so a later manual disconnect ends the run, and
            // nothing of the old connection's transport is left over.
            run.runtime.ended_by_pack_disconnect = false;
            run.runtime.pending_raw.clear();
            run.runtime.bus_init_sent = false;
            Some((run.runtime, run.origin))
        } else {
            *saved = None;
            None
        }
    }

    /// Saves the run of a connection that ends.
    pub(crate) fn save(
        &self,
        pack: Arc<VehiclePack>,
        seed: u64,
        runtime: PackRuntime,
        origin: Instant,
        resumable: bool,
    ) {
        *self.saved.lock().unwrap_or_else(|e| e.into_inner()) = Some(SavedRun {
            pack,
            seed,
            runtime,
            origin,
            resumable,
        });
    }
}

/// The same pack: the same loaded pack, or a pack loaded again with the
/// same id and the same content.
fn same_pack(a: &Arc<VehiclePack>, b: &Arc<VehiclePack>) -> bool {
    Arc::ptr_eq(a, b) || (a.id == b.id && format!("{a:?}") == format!("{b:?}"))
}
