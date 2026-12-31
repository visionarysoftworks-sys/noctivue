//! Platform-neutral frame lifecycle core for the opt-in UI engine.
//!
//! Platform adapters request invalidations and forward vsync callbacks; the
//! scheduler coalesces work and requires each active frame to finish or fail.

use std::collections::BTreeMap;
use std::fmt;
use std::time::Instant;

/// Monotonic version of a committed model state.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct StateVersion(u64);

impl StateVersion {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// Fixed-layout model fields stored as native ABI machine-word values.
///
/// The UI event loop owns this store. Handlers stage writes through
/// [`ModelTransaction`] and publish all of them with one version increment.
pub struct ModelState {
    fields: Vec<u64>,
    version: StateVersion,
}

impl ModelState {
    pub fn new(fields: Vec<u64>) -> Self {
        Self {
            fields,
            version: StateVersion(0),
        }
    }

    pub fn version(&self) -> StateVersion {
        self.version
    }

    pub fn read(&self, slot: usize) -> Result<u64, ModelAccessError> {
        self.fields
            .get(slot)
            .copied()
            .ok_or(ModelAccessError::InvalidSlot(slot))
    }

    /// Runs one synchronous handler against a transaction-local write set.
    /// Handler errors and unwinds leave committed fields and version unchanged;
    /// effects performed outside this model store are not rolled back.
    pub fn transact<E>(
        &mut self,
        handler: impl FnOnce(&mut ModelTransaction<'_>) -> Result<(), E>,
    ) -> Result<StateVersion, TransactionFailure<E>> {
        let next_version = self
            .version
            .0
            .checked_add(1)
            .ok_or(TransactionFailure::VersionExhausted)?;
        let writes = {
            let mut transaction = ModelTransaction {
                fields: &self.fields,
                writes: BTreeMap::new(),
            };
            handler(&mut transaction).map_err(TransactionFailure::Handler)?;
            transaction.writes
        };
        for (slot, value) in writes {
            self.fields[slot] = value;
        }
        self.version = StateVersion(next_version);
        Ok(self.version)
    }
}

/// A handler-local view of committed fields plus its staged writes.
pub struct ModelTransaction<'a> {
    fields: &'a [u64],
    writes: BTreeMap<usize, u64>,
}

impl ModelTransaction<'_> {
    pub fn read(&self, slot: usize) -> Result<u64, ModelAccessError> {
        if let Some(value) = self.writes.get(&slot) {
            return Ok(*value);
        }
        self.fields
            .get(slot)
            .copied()
            .ok_or(ModelAccessError::InvalidSlot(slot))
    }

    pub fn write(&mut self, slot: usize, value: u64) -> Result<(), ModelAccessError> {
        if slot >= self.fields.len() {
            return Err(ModelAccessError::InvalidSlot(slot));
        }
        self.writes.insert(slot, value);
        Ok(())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModelAccessError {
    InvalidSlot(usize),
}

impl fmt::Display for ModelAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSlot(slot) => write!(f, "UI model has no field slot {slot}"),
        }
    }
}

impl std::error::Error for ModelAccessError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TransactionFailure<E> {
    Handler(E),
    VersionExhausted,
}

impl<E: fmt::Display> fmt::Display for TransactionFailure<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Handler(error) => write!(f, "UI model handler failed: {error}"),
            Self::VersionExhausted => f.write_str("UI model state version is exhausted"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for TransactionFailure<E> {}

/// Supplies monotonic timestamps in nanoseconds for request-to-vsync tracing.
pub trait FrameClock {
    fn now_ns(&self) -> u64;
}

/// Default process-local monotonic clock used by the new engine.
pub struct MonotonicClock {
    epoch: Instant,
}

impl Default for MonotonicClock {
    fn default() -> Self {
        Self {
            epoch: Instant::now(),
        }
    }
}

impl FrameClock for MonotonicClock {
    fn now_ns(&self) -> u64 {
        self.epoch.elapsed().as_nanos().min(u64::MAX as u128) as u64
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct WindowId(u64);

impl WindowId {
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FrameToken {
    window_id: WindowId,
    frame_id: u64,
    size_generation: u64,
    width: u32,
    height: u32,
    requested_at_ns: u64,
    vsync_at_ns: u64,
}

impl FrameToken {
    pub fn window_id(self) -> WindowId {
        self.window_id
    }

    pub fn frame_id(self) -> u64 {
        self.frame_id
    }

    pub fn size_generation(self) -> u64 {
        self.size_generation
    }

    pub fn size(self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn requested_at_ns(self) -> u64 {
        self.requested_at_ns
    }

    pub fn vsync_at_ns(self) -> u64 {
        self.vsync_at_ns
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FramePhase {
    EventDrain,
    StateTransaction,
    Reconcile,
    Layout,
    Semantics,
    Paint,
    NativeOperations,
    Submit,
    Present,
}

impl FramePhase {
    fn next(self) -> Option<Self> {
        match self {
            Self::EventDrain => Some(Self::StateTransaction),
            Self::StateTransaction => Some(Self::Reconcile),
            Self::Reconcile => Some(Self::Layout),
            Self::Layout => Some(Self::Semantics),
            Self::Semantics => Some(Self::Paint),
            Self::Paint => Some(Self::NativeOperations),
            Self::NativeOperations => Some(Self::Submit),
            Self::Submit => Some(Self::Present),
            Self::Present => None,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FrameOutcome {
    Presented {
        frame: FrameToken,
    },
    Failed {
        frame: FrameToken,
        phase: FramePhase,
        reason: String,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SchedulerError {
    UnknownWindow(WindowId),
    NoFrameInFlight(WindowId),
    NoFrameRequested(WindowId),
    WrongFrame {
        expected: u64,
        actual: u64,
    },
    WrongPhase {
        expected: FramePhase,
        actual: FramePhase,
    },
    CannotAdvancePastPresent,
    IdExhausted,
    SizeGenerationExhausted(WindowId),
}

impl fmt::Display for SchedulerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownWindow(id) => write!(f, "unknown UI window {}", id.get()),
            Self::NoFrameInFlight(id) => {
                write!(f, "UI window {} has no frame in flight", id.get())
            }
            Self::NoFrameRequested(id) => {
                write!(f, "UI window {} has no frame requested", id.get())
            }
            Self::WrongFrame { expected, actual } => {
                write!(f, "frame {actual} is stale; frame {expected} is in flight")
            }
            Self::WrongPhase { expected, actual } => {
                write!(f, "frame phase {actual:?} arrived; expected {expected:?}")
            }
            Self::CannotAdvancePastPresent => {
                f.write_str("Present is terminal; complete the frame as presented")
            }
            Self::IdExhausted => f.write_str("UI frame or window ID space is exhausted"),
            Self::SizeGenerationExhausted(id) => {
                write!(f, "UI window {} size generation is exhausted", id.get())
            }
        }
    }
}

impl std::error::Error for SchedulerError {}

struct InFlightFrame {
    token: FrameToken,
    expected_phase: FramePhase,
}

struct WindowState {
    width: u32,
    height: u32,
    size_generation: u64,
    next_frame_id: u64,
    pending: bool,
    pending_since_ns: Option<u64>,
    in_flight: Option<InFlightFrame>,
}

/// Coalesces invalidations and enforces a per-window frame phase sequence.
///
/// The scheduler is platform-independent and deliberately does not own an
/// event loop; adapters drive it using their native vsync callbacks.
pub struct FrameScheduler<C = MonotonicClock> {
    windows: BTreeMap<WindowId, WindowState>,
    next_window_id: u64,
    clock: C,
}

impl Default for FrameScheduler<MonotonicClock> {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameScheduler<MonotonicClock> {
    pub fn new() -> Self {
        Self::with_clock(MonotonicClock::default())
    }
}

impl<C: FrameClock> FrameScheduler<C> {
    pub fn with_clock(clock: C) -> Self {
        Self {
            windows: BTreeMap::new(),
            next_window_id: 1,
            clock,
        }
    }

    pub fn open_window(&mut self, width: u32, height: u32) -> Result<WindowId, SchedulerError> {
        let id = WindowId(self.next_window_id);
        self.next_window_id = self
            .next_window_id
            .checked_add(1)
            .ok_or(SchedulerError::IdExhausted)?;
        self.windows.insert(
            id,
            WindowState {
                width,
                height,
                size_generation: 0,
                next_frame_id: 1,
                pending: false,
                pending_since_ns: None,
                in_flight: None,
            },
        );
        Ok(id)
    }

    /// Marks a window dirty. Repeated requests before the next vsync coalesce.
    /// Requests during a frame queue at most one subsequent frame.
    pub fn request_frame(&mut self, window_id: WindowId) -> Result<bool, SchedulerError> {
        let now_ns = self.clock.now_ns();
        let window = self.window_mut(window_id)?;
        let newly_pending = !window.pending;
        if newly_pending {
            window.pending_since_ns = Some(now_ns);
        }
        window.pending = true;
        Ok(newly_pending)
    }

    /// Starts at most one requested frame for this window on a vsync callback.
    pub fn on_vsync(&mut self, window_id: WindowId) -> Result<Option<FrameToken>, SchedulerError> {
        let vsync_at_ns = self.clock.now_ns();
        let window = self.window_mut(window_id)?;
        if window.in_flight.is_some() {
            return Ok(None);
        }
        if !window.pending {
            return Ok(None);
        }

        let frame_id = window.next_frame_id;
        window.next_frame_id = frame_id.checked_add(1).ok_or(SchedulerError::IdExhausted)?;
        let token = FrameToken {
            window_id,
            frame_id,
            size_generation: window.size_generation,
            width: window.width,
            height: window.height,
            requested_at_ns: window
                .pending_since_ns
                .take()
                .ok_or(SchedulerError::NoFrameRequested(window_id))?,
            vsync_at_ns,
        };
        window.pending = false;
        window.in_flight = Some(InFlightFrame {
            token,
            expected_phase: FramePhase::EventDrain,
        });
        Ok(Some(token))
    }

    /// Updates the window's committed logical size and requests a frame if it changed.
    pub fn resize_window(
        &mut self,
        window_id: WindowId,
        width: u32,
        height: u32,
    ) -> Result<bool, SchedulerError> {
        let now_ns = self.clock.now_ns();
        let window = self.window_mut(window_id)?;
        if (window.width, window.height) == (width, height) {
            return Ok(false);
        }
        window.size_generation = window
            .size_generation
            .checked_add(1)
            .ok_or(SchedulerError::SizeGenerationExhausted(window_id))?;
        window.width = width;
        window.height = height;
        if !window.pending {
            window.pending_since_ns = Some(now_ns);
        }
        window.pending = true;
        Ok(true)
    }

    /// Acknowledges completion of a lifecycle phase in strict order.
    pub fn advance(
        &mut self,
        token: FrameToken,
        completed_phase: FramePhase,
    ) -> Result<(), SchedulerError> {
        let in_flight = self.in_flight_mut(token)?;
        if in_flight.expected_phase != completed_phase {
            return Err(SchedulerError::WrongPhase {
                expected: in_flight.expected_phase,
                actual: completed_phase,
            });
        }
        in_flight.expected_phase = completed_phase
            .next()
            .ok_or(SchedulerError::CannotAdvancePastPresent)?;
        Ok(())
    }

    /// Completes a frame only after its Present phase has been reached.
    pub fn presented(&mut self, token: FrameToken) -> Result<FrameOutcome, SchedulerError> {
        let window = self.window_mut(token.window_id)?;
        let in_flight = Self::validate_frame(window, token)?;
        if in_flight.expected_phase != FramePhase::Present {
            return Err(SchedulerError::WrongPhase {
                expected: in_flight.expected_phase,
                actual: FramePhase::Present,
            });
        }
        window.in_flight = None;
        Ok(FrameOutcome::Presented { frame: token })
    }

    /// Records a failure at the current phase; it is never reported as a present.
    pub fn failed(
        &mut self,
        token: FrameToken,
        reason: impl Into<String>,
    ) -> Result<FrameOutcome, SchedulerError> {
        let window = self.window_mut(token.window_id)?;
        let in_flight = Self::validate_frame(window, token)?;
        let phase = in_flight.expected_phase;
        window.in_flight = None;
        Ok(FrameOutcome::Failed {
            frame: token,
            phase,
            reason: reason.into(),
        })
    }

    /// Closes a window and returns an explicit failure for any unfinished frame.
    pub fn close_window(
        &mut self,
        window_id: WindowId,
    ) -> Result<Option<FrameOutcome>, SchedulerError> {
        let mut window = self
            .windows
            .remove(&window_id)
            .ok_or(SchedulerError::UnknownWindow(window_id))?;
        Ok(window
            .in_flight
            .take()
            .map(|in_flight| FrameOutcome::Failed {
                frame: in_flight.token,
                phase: in_flight.expected_phase,
                reason: "window closed before frame completion".to_string(),
            }))
    }

    fn window_mut(&mut self, window_id: WindowId) -> Result<&mut WindowState, SchedulerError> {
        self.windows
            .get_mut(&window_id)
            .ok_or(SchedulerError::UnknownWindow(window_id))
    }

    fn in_flight_mut(&mut self, token: FrameToken) -> Result<&mut InFlightFrame, SchedulerError> {
        let window = self.window_mut(token.window_id)?;
        Self::validate_frame(window, token)
    }

    fn validate_frame(
        window: &mut WindowState,
        token: FrameToken,
    ) -> Result<&mut InFlightFrame, SchedulerError> {
        let in_flight = window
            .in_flight
            .as_mut()
            .ok_or(SchedulerError::NoFrameInFlight(token.window_id))?;
        if in_flight.token.frame_id != token.frame_id {
            return Err(SchedulerError::WrongFrame {
                expected: in_flight.token.frame_id,
                actual: token.frame_id,
            });
        }
        Ok(in_flight)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_transactions_stage_reads_and_commit_together() {
        let mut model = ModelState::new(vec![10, 20]);
        let version = model
            .transact(|transaction| {
                transaction.write(0, transaction.read(1)? + 1)?;
                transaction.write(1, 99)?;
                assert_eq!(transaction.read(0)?, 21);
                assert_eq!(transaction.read(1)?, 99);
                Ok::<_, ModelAccessError>(())
            })
            .unwrap();

        assert_eq!(version.get(), 1);
        assert_eq!(model.version(), version);
        assert_eq!(model.read(0), Ok(21));
        assert_eq!(model.read(1), Ok(99));
    }

    #[test]
    fn failed_model_transaction_rolls_back_every_write() {
        let mut model = ModelState::new(vec![10, 20]);
        let result = model.transact(|transaction| {
            transaction.write(0, 30).unwrap();
            transaction.write(1, 40).unwrap();
            Err::<(), _>("rejected")
        });

        assert_eq!(result, Err(TransactionFailure::Handler("rejected")));
        assert_eq!(model.version().get(), 0);
        assert_eq!(model.read(0), Ok(10));
        assert_eq!(model.read(1), Ok(20));
    }

    #[test]
    fn invalid_model_slot_rolls_back_the_transaction() {
        let mut model = ModelState::new(vec![10]);
        let result = model.transact(|transaction| {
            transaction.write(0, 30)?;
            transaction.write(1, 40)
        });

        assert_eq!(
            result,
            Err(TransactionFailure::Handler(ModelAccessError::InvalidSlot(
                1
            )))
        );
        assert_eq!(model.version().get(), 0);
        assert_eq!(model.read(0), Ok(10));
    }

    #[test]
    fn panicking_model_transaction_does_not_publish_staged_writes() {
        let mut model = ModelState::new(vec![10]);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = model.transact::<()>(|transaction| {
                transaction.write(0, 30).unwrap();
                panic!("handler panic");
            });
        }));

        assert!(result.is_err());
        assert_eq!(model.version().get(), 0);
        assert_eq!(model.read(0), Ok(10));
    }

    #[test]
    fn exhausted_model_version_rejects_handler_before_running_it() {
        let mut model = ModelState::new(vec![10]);
        model.version = StateVersion(u64::MAX);
        let mut ran = false;
        let result = model.transact(|_| {
            ran = true;
            Ok::<_, ()>(())
        });

        assert_eq!(result, Err(TransactionFailure::VersionExhausted));
        assert!(!ran);
        assert_eq!(model.read(0), Ok(10));
    }

    fn finish_frame(scheduler: &mut FrameScheduler, token: FrameToken) -> FrameOutcome {
        for phase in [
            FramePhase::EventDrain,
            FramePhase::StateTransaction,
            FramePhase::Reconcile,
            FramePhase::Layout,
            FramePhase::Semantics,
            FramePhase::Paint,
            FramePhase::NativeOperations,
            FramePhase::Submit,
        ] {
            scheduler.advance(token, phase).unwrap();
        }
        scheduler.presented(token).unwrap()
    }

    #[test]
    fn requests_coalesce_and_idle_windows_do_not_redraw() {
        let mut scheduler = FrameScheduler::new();
        let window = scheduler.open_window(800, 600).unwrap();

        assert_eq!(scheduler.on_vsync(window).unwrap(), None);
        assert!(scheduler.request_frame(window).unwrap());
        assert!(!scheduler.request_frame(window).unwrap());
        let frame = scheduler.on_vsync(window).unwrap().unwrap();
        assert_eq!(frame.frame_id(), 1);
        assert_eq!(
            finish_frame(&mut scheduler, frame),
            FrameOutcome::Presented { frame }
        );
        assert_eq!(scheduler.on_vsync(window).unwrap(), None);
    }

    #[test]
    fn windows_advance_independently() {
        let mut scheduler = FrameScheduler::new();
        let first_window = scheduler.open_window(800, 600).unwrap();
        let second_window = scheduler.open_window(400, 300).unwrap();
        scheduler.request_frame(first_window).unwrap();
        scheduler.request_frame(second_window).unwrap();

        let first = scheduler.on_vsync(first_window).unwrap().unwrap();
        let second = scheduler.on_vsync(second_window).unwrap().unwrap();
        assert_eq!(first.frame_id(), 1);
        assert_eq!(second.frame_id(), 1);
        assert_eq!(first.window_id(), first_window);
        assert_eq!(second.window_id(), second_window);

        assert_eq!(
            finish_frame(&mut scheduler, first),
            FrameOutcome::Presented { frame: first }
        );
        assert_eq!(
            finish_frame(&mut scheduler, second),
            FrameOutcome::Presented { frame: second }
        );
    }

    #[test]
    fn frame_token_records_request_and_vsync_times_from_an_injected_clock() {
        use std::cell::Cell;
        use std::rc::Rc;

        #[derive(Clone)]
        struct FakeClock(Rc<Cell<u64>>);

        impl FrameClock for FakeClock {
            fn now_ns(&self) -> u64 {
                self.0.get()
            }
        }

        let clock = FakeClock(Rc::new(Cell::new(100)));
        let mut scheduler = FrameScheduler::with_clock(clock.clone());
        let window = scheduler.open_window(200, 150).unwrap();
        scheduler.request_frame(window).unwrap();
        clock.0.set(116);
        let frame = scheduler.on_vsync(window).unwrap().unwrap();

        assert_eq!(frame.requested_at_ns(), 100);
        assert_eq!(frame.vsync_at_ns(), 116);
    }

    #[test]
    fn invalidations_during_a_frame_queue_one_follow_up() {
        let mut scheduler = FrameScheduler::new();
        let window = scheduler.open_window(400, 300).unwrap();
        scheduler.request_frame(window).unwrap();
        let first = scheduler.on_vsync(window).unwrap().unwrap();

        scheduler.request_frame(window).unwrap();
        scheduler.request_frame(window).unwrap();
        assert_eq!(scheduler.on_vsync(window).unwrap(), None);
        finish_frame(&mut scheduler, first);

        let second = scheduler.on_vsync(window).unwrap().unwrap();
        assert_eq!(second.frame_id(), first.frame_id() + 1);
        assert_eq!(
            finish_frame(&mut scheduler, second),
            FrameOutcome::Presented { frame: second }
        );
        assert_eq!(scheduler.on_vsync(window).unwrap(), None);
    }

    #[test]
    fn resize_invalidates_once_and_frames_capture_their_size_generation() {
        let mut scheduler = FrameScheduler::new();
        let window = scheduler.open_window(320, 240).unwrap();
        scheduler.request_frame(window).unwrap();
        let first = scheduler.on_vsync(window).unwrap().unwrap();

        assert!(scheduler.resize_window(window, 640, 480).unwrap());
        assert!(!scheduler.resize_window(window, 640, 480).unwrap());
        assert_eq!(first.size(), (320, 240));
        finish_frame(&mut scheduler, first);

        let resized = scheduler.on_vsync(window).unwrap().unwrap();
        assert_eq!(resized.size(), (640, 480));
        assert_eq!(resized.size_generation(), first.size_generation() + 1);
    }

    #[test]
    fn failed_frames_report_the_failing_phase_and_allow_new_requests() {
        let mut scheduler = FrameScheduler::new();
        let window = scheduler.open_window(100, 100).unwrap();
        scheduler.request_frame(window).unwrap();
        let frame = scheduler.on_vsync(window).unwrap().unwrap();
        scheduler.advance(frame, FramePhase::EventDrain).unwrap();

        assert_eq!(
            scheduler
                .failed(frame, "state transaction rejected")
                .unwrap(),
            FrameOutcome::Failed {
                frame,
                phase: FramePhase::StateTransaction,
                reason: "state transaction rejected".to_string(),
            }
        );
        assert!(scheduler.request_frame(window).unwrap());
        assert!(scheduler.on_vsync(window).unwrap().is_some());
    }

    #[test]
    fn closing_a_window_fails_its_in_flight_frame_and_drops_window_state() {
        let mut scheduler = FrameScheduler::new();
        let window = scheduler.open_window(100, 100).unwrap();
        scheduler.request_frame(window).unwrap();
        let frame = scheduler.on_vsync(window).unwrap().unwrap();
        scheduler.request_frame(window).unwrap();

        assert_eq!(
            scheduler.close_window(window).unwrap(),
            Some(FrameOutcome::Failed {
                frame,
                phase: FramePhase::EventDrain,
                reason: "window closed before frame completion".to_string(),
            })
        );
        assert_eq!(
            scheduler.on_vsync(window),
            Err(SchedulerError::UnknownWindow(window))
        );
        assert_eq!(
            scheduler.request_frame(window),
            Err(SchedulerError::UnknownWindow(window))
        );
    }

    #[test]
    fn phase_order_errors_are_explicit() {
        let mut scheduler = FrameScheduler::new();
        let window = scheduler.open_window(100, 100).unwrap();
        scheduler.request_frame(window).unwrap();
        let frame = scheduler.on_vsync(window).unwrap().unwrap();

        assert_eq!(
            scheduler.advance(frame, FramePhase::Layout),
            Err(SchedulerError::WrongPhase {
                expected: FramePhase::EventDrain,
                actual: FramePhase::Layout,
            })
        );
        assert_eq!(
            scheduler.presented(frame),
            Err(SchedulerError::WrongPhase {
                expected: FramePhase::EventDrain,
                actual: FramePhase::Present,
            })
        );
    }
}
