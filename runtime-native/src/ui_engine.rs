//! Platform-neutral frame lifecycle core for the opt-in UI engine.
//!
//! Platform adapters request invalidations and forward vsync callbacks; the
//! scheduler coalesces work and requires each active frame to finish or fail.

use std::collections::{BTreeMap, HashMap};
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

/// Typed model fields owned by the UI event loop.
///
/// Handlers stage writes through [`ModelTransaction`] and publish all of them
/// with one version increment.
#[derive(Debug)]
pub struct ModelState {
    fields: Vec<UiValue>,
    field_slots: HashMap<String, usize>,
    version: StateVersion,
}

impl ModelState {
    pub fn new(fields: Vec<UiValue>) -> Self {
        Self {
            fields,
            field_slots: HashMap::new(),
            version: StateVersion(0),
        }
    }

    pub fn from_named_fields(fields: Vec<(String, UiValue)>) -> Result<Self, ModelSchemaError> {
        let mut values = Vec::with_capacity(fields.len());
        let mut field_slots = HashMap::with_capacity(fields.len());
        for (slot, (name, value)) in fields.into_iter().enumerate() {
            if name.is_empty() {
                return Err(ModelSchemaError::EmptyFieldName);
            }
            if field_slots.insert(name.clone(), slot).is_some() {
                return Err(ModelSchemaError::DuplicateField(name));
            }
            values.push(value);
        }
        Ok(Self {
            fields: values,
            field_slots,
            version: StateVersion(0),
        })
    }

    pub fn version(&self) -> StateVersion {
        self.version
    }

    pub fn read(&self, slot: usize) -> Result<UiValue, ModelAccessError> {
        self.fields
            .get(slot)
            .cloned()
            .ok_or(ModelAccessError::InvalidSlot(slot))
    }

    /// Runs one synchronous handler against a transaction-local write set.
    /// Handler errors and unwinds leave committed fields and version unchanged;
    /// effects performed outside this model store are not rolled back.
    pub fn transact<E>(
        &mut self,
        handler: impl FnOnce(&mut ModelTransaction<'_>) -> Result<(), E>,
    ) -> Result<StateVersion, TransactionFailure<E>> {
        let ((), writes, version) = self.stage(handler)?;
        self.commit(version, writes);
        Ok(version)
    }

    fn stage<E, R>(
        &self,
        handler: impl FnOnce(&mut ModelTransaction<'_>) -> Result<R, E>,
    ) -> Result<(R, BTreeMap<usize, UiValue>, StateVersion), TransactionFailure<E>> {
        let next_version = self
            .version
            .0
            .checked_add(1)
            .ok_or(TransactionFailure::VersionExhausted)?;
        let (result, writes) = {
            let mut transaction = ModelTransaction {
                fields: &self.fields,
                field_slots: &self.field_slots,
                writes: BTreeMap::new(),
            };
            let result = handler(&mut transaction).map_err(TransactionFailure::Handler)?;
            (result, transaction.writes)
        };
        Ok((result, writes, StateVersion(next_version)))
    }

    fn commit(&mut self, version: StateVersion, writes: BTreeMap<usize, UiValue>) {
        for (slot, value) in writes {
            self.fields[slot] = value;
        }
        self.version = version;
    }
}

/// A handler-local view of committed fields plus its staged writes.
pub struct ModelTransaction<'a> {
    fields: &'a [UiValue],
    field_slots: &'a HashMap<String, usize>,
    writes: BTreeMap<usize, UiValue>,
}

impl ModelTransaction<'_> {
    pub fn read(&self, slot: usize) -> Result<UiValue, ModelAccessError> {
        if let Some(value) = self.writes.get(&slot) {
            return Ok(value.clone());
        }
        self.fields
            .get(slot)
            .cloned()
            .ok_or(ModelAccessError::InvalidSlot(slot))
    }

    pub fn write(&mut self, slot: usize, value: UiValue) -> Result<(), ModelAccessError> {
        if slot >= self.fields.len() {
            return Err(ModelAccessError::InvalidSlot(slot));
        }
        self.writes.insert(slot, value);
        Ok(())
    }

    pub fn read_field(&self, name: &str) -> Result<UiValue, ModelAccessError> {
        let slot = self
            .field_slots
            .get(name)
            .copied()
            .ok_or_else(|| ModelAccessError::UnknownField(name.to_string()))?;
        self.read(slot)
    }

    pub fn write_field(&mut self, name: &str, value: UiValue) -> Result<(), ModelAccessError> {
        let slot = self
            .field_slots
            .get(name)
            .copied()
            .ok_or_else(|| ModelAccessError::UnknownField(name.to_string()))?;
        self.write(slot, value)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModelSchemaError {
    EmptyFieldName,
    DuplicateField(String),
}

impl fmt::Display for ModelSchemaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyFieldName => f.write_str("UI model field names must not be empty"),
            Self::DuplicateField(name) => write!(f, "UI model field `{name}` is duplicated"),
        }
    }
}

impl std::error::Error for ModelSchemaError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ModelAccessError {
    InvalidSlot(usize),
    UnknownField(String),
}

impl fmt::Display for ModelAccessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidSlot(slot) => write!(f, "UI model has no field slot {slot}"),
            Self::UnknownField(name) => write!(f, "UI model has no field `{name}`"),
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

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum NodeKey {
    Int(i64),
    String(String),
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct UiFloat(u64);

impl UiFloat {
    pub fn new(value: f64) -> Result<Self, UiFloatError> {
        if !value.is_finite() {
            return Err(UiFloatError::NonFinite);
        }
        Ok(Self(if value == 0.0 { 0 } else { value.to_bits() }))
    }

    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiFloatError {
    NonFinite,
}

impl fmt::Display for UiFloatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFinite => f.write_str("UI numeric values must be finite"),
        }
    }
}

impl std::error::Error for UiFloatError {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UiValue {
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(UiFloat),
    String(String),
    List(Vec<UiValue>),
    Record(BTreeMap<String, UiValue>),
    Token { family: String, name: String },
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct NodeId {
    value: u64,
    generation: u64,
}

impl NodeId {
    pub fn value(self) -> u64 {
        self.value
    }

    pub fn generation(self) -> u64 {
        self.generation
    }
}

/// One immutable component description passed into reconciliation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NodeDescription {
    pub component: String,
    pub key: Option<NodeKey>,
    pub properties: BTreeMap<String, UiValue>,
    pub children: Vec<NodeDescription>,
}

/// Retained identity and latest description for one component instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RetainedNode {
    id: NodeId,
    component: String,
    key: Option<NodeKey>,
    properties: BTreeMap<String, UiValue>,
    children: Vec<RetainedNode>,
}

impl RetainedNode {
    pub fn id(&self) -> NodeId {
        self.id
    }

    pub fn component(&self) -> &str {
        &self.component
    }

    pub fn key(&self) -> Option<&NodeKey> {
        self.key.as_ref()
    }

    pub fn properties(&self) -> &BTreeMap<String, UiValue> {
        &self.properties
    }

    pub fn children(&self) -> &[RetainedNode] {
        &self.children
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReconcileChanges {
    pub created: Vec<NodeId>,
    pub removed: Vec<NodeId>,
    pub updated: Vec<NodeId>,
    pub moved: Vec<NodeId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReconcileResult {
    pub tree: Vec<RetainedNode>,
    pub changes: ReconcileChanges,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReconcileError {
    DuplicateSiblingKey(NodeKey),
    NodeIdExhausted,
}

impl fmt::Display for ReconcileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateSiblingKey(key) => {
                write!(f, "duplicate UI sibling key {key:?}")
            }
            Self::NodeIdExhausted => f.write_str("UI node identity space is exhausted"),
        }
    }
}

impl std::error::Error for ReconcileError {}

/// Reconciles immutable descriptions into retained, stable component identities.
#[derive(Debug)]
pub struct Reconciler {
    next_node_id: Option<u64>,
}

impl Default for Reconciler {
    fn default() -> Self {
        Self {
            next_node_id: Some(1),
        }
    }
}

impl Reconciler {
    pub fn reconcile(
        &mut self,
        current: &[RetainedNode],
        next: &[NodeDescription],
    ) -> Result<Vec<RetainedNode>, ReconcileError> {
        Ok(self.reconcile_report(current, next)?.tree)
    }

    pub fn reconcile_report(
        &mut self,
        current: &[RetainedNode],
        next: &[NodeDescription],
    ) -> Result<ReconcileResult, ReconcileError> {
        let (result, next_node_id) = self.prepare(current, next)?;
        let changes = compare_trees(current, &result);
        self.next_node_id = next_node_id;
        Ok(ReconcileResult {
            tree: result,
            changes,
        })
    }

    fn prepare(
        &self,
        current: &[RetainedNode],
        next: &[NodeDescription],
    ) -> Result<(Vec<RetainedNode>, Option<u64>), ReconcileError> {
        validate_sibling_keys(next)?;
        let mut next_node_id = self.next_node_id;
        let result = reconcile_level(current, next, &mut next_node_id)?;
        Ok((result, next_node_id))
    }
}

fn compare_trees(current: &[RetainedNode], next: &[RetainedNode]) -> ReconcileChanges {
    type Location<'a> = (Option<NodeId>, usize, &'a RetainedNode);

    fn collect<'a>(
        nodes: &'a [RetainedNode],
        parent: Option<NodeId>,
        locations: &mut Vec<(Option<NodeId>, usize, &'a RetainedNode)>,
    ) {
        for (index, node) in nodes.iter().enumerate() {
            locations.push((parent, index, node));
            collect(&node.children, Some(node.id), locations);
        }
    }

    let mut previous = Vec::new();
    let mut current_locations = Vec::new();
    collect(current, None, &mut previous);
    collect(next, None, &mut current_locations);
    let previous_by_id: HashMap<NodeId, Location<'_>> = previous
        .iter()
        .map(|(parent, index, node)| (node.id, (*parent, *index, *node)))
        .collect();
    let current_by_id: HashMap<NodeId, Location<'_>> = current_locations
        .iter()
        .map(|(parent, index, node)| (node.id, (*parent, *index, *node)))
        .collect();
    let mut changes = ReconcileChanges::default();

    for (parent, index, node) in current_locations {
        let Some((old_parent, old_index, old_node)) = previous_by_id.get(&node.id) else {
            changes.created.push(node.id);
            continue;
        };
        if parent != *old_parent || index != *old_index {
            changes.moved.push(node.id);
        }
        let old_children = old_node.children.iter().map(|child| child.id);
        let new_children = node.children.iter().map(|child| child.id);
        if node.component != old_node.component
            || node.key != old_node.key
            || node.properties != old_node.properties
            || !old_children.eq(new_children)
        {
            changes.updated.push(node.id);
        }
    }
    for (_, _, node) in &previous {
        if !current_by_id.contains_key(&node.id) {
            changes.removed.push(node.id);
        }
    }
    changes
}

fn validate_sibling_keys(nodes: &[NodeDescription]) -> Result<(), ReconcileError> {
    let mut keys = std::collections::HashSet::new();
    for node in nodes {
        if let Some(key) = &node.key {
            if !keys.insert(key) {
                return Err(ReconcileError::DuplicateSiblingKey(key.clone()));
            }
        }
        validate_sibling_keys(&node.children)?;
    }
    Ok(())
}

fn reconcile_level(
    current: &[RetainedNode],
    next: &[NodeDescription],
    next_node_id: &mut Option<u64>,
) -> Result<Vec<RetainedNode>, ReconcileError> {
    next.iter()
        .enumerate()
        .map(|(index, description)| {
            let previous = current.iter().find(|node| {
                description.key.is_some()
                    && node.key == description.key
                    && node.component == description.component
            });
            let previous = previous.or_else(|| {
                description
                    .key
                    .is_none()
                    .then(|| current.get(index))
                    .flatten()
                    .filter(|node| node.key.is_none() && node.component == description.component)
            });
            let id = match previous {
                Some(node) => node.id,
                None => {
                    let value = next_node_id.ok_or(ReconcileError::NodeIdExhausted)?;
                    *next_node_id = value.checked_add(1);
                    NodeId {
                        value,
                        generation: 1,
                    }
                }
            };
            let old_children = previous.map_or(&[][..], |node| node.children.as_slice());
            Ok(RetainedNode {
                id,
                component: description.component.clone(),
                key: description.key.clone(),
                properties: description.properties.clone(),
                children: reconcile_level(old_children, &description.children, next_node_id)?,
            })
        })
        .collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UiTransactionFailure<E> {
    Handler(E),
    Reconcile(ReconcileError),
    VersionExhausted,
}

impl<E: fmt::Display> fmt::Display for UiTransactionFailure<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Handler(error) => write!(f, "UI model handler failed: {error}"),
            Self::Reconcile(error) => write!(f, "UI tree reconciliation failed: {error}"),
            Self::VersionExhausted => f.write_str("UI state version is exhausted"),
        }
    }
}

impl<E: fmt::Debug + fmt::Display> std::error::Error for UiTransactionFailure<E> {}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UiCommit {
    pub version: StateVersion,
    pub changes: ReconcileChanges,
}

/// Coordinates a model write set and its next retained tree as one commit.
#[derive(Debug)]
pub struct UiRuntimeState {
    model: ModelState,
    reconciler: Reconciler,
    tree: Vec<RetainedNode>,
}

impl UiRuntimeState {
    pub fn new(model_fields: Vec<UiValue>) -> Self {
        Self {
            model: ModelState::new(model_fields),
            reconciler: Reconciler::default(),
            tree: Vec::new(),
        }
    }

    pub fn model(&self) -> &ModelState {
        &self.model
    }

    pub fn tree(&self) -> &[RetainedNode] {
        &self.tree
    }

    /// Commits staged model writes and the reconciled tree under one version.
    pub fn transact<E>(
        &mut self,
        handler: impl FnOnce(&mut ModelTransaction<'_>) -> Result<Vec<NodeDescription>, E>,
    ) -> Result<UiCommit, UiTransactionFailure<E>> {
        let (description, writes, version) =
            self.model.stage(handler).map_err(|error| match error {
                TransactionFailure::Handler(error) => UiTransactionFailure::Handler(error),
                TransactionFailure::VersionExhausted => UiTransactionFailure::VersionExhausted,
            })?;
        let (tree, next_node_id) = self
            .reconciler
            .prepare(&self.tree, &description)
            .map_err(UiTransactionFailure::Reconcile)?;
        let changes = compare_trees(&self.tree, &tree);

        self.model.commit(version, writes);
        self.tree = tree;
        self.reconciler.next_node_id = next_node_id;
        Ok(UiCommit { version, changes })
    }
}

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

    fn node(
        component: &str,
        key: Option<NodeKey>,
        properties: BTreeMap<String, UiValue>,
        children: Vec<NodeDescription>,
    ) -> NodeDescription {
        NodeDescription {
            component: component.to_string(),
            key,
            properties,
            children,
        }
    }

    fn keyed_row(key: i64, label: i64) -> NodeDescription {
        node(
            "row",
            Some(NodeKey::Int(key)),
            BTreeMap::from([("label".to_string(), UiValue::Int(label))]),
            vec![node("text", None, BTreeMap::new(), vec![])],
        )
    }

    #[test]
    fn keyed_reconciliation_preserves_identity_on_insert_and_reorder() {
        let mut reconciler = Reconciler::default();
        let first = reconciler
            .reconcile(
                &[],
                &[node(
                    "column",
                    None,
                    BTreeMap::new(),
                    vec![keyed_row(1, 10), keyed_row(2, 20)],
                )],
            )
            .unwrap();
        let first_root = first[0].id();
        let first_row = first[0].children()[0].id();
        let second_row = first[0].children()[1].id();
        let second_row_text = first[0].children()[1].children()[0].id();

        let next = reconciler
            .reconcile(
                &first,
                &[node(
                    "column",
                    None,
                    BTreeMap::new(),
                    vec![keyed_row(2, 21), keyed_row(3, 30), keyed_row(1, 11)],
                )],
            )
            .unwrap();

        let children = next[0].children();
        assert_eq!(next[0].id(), first_root);
        assert_eq!(children[0].key(), Some(&NodeKey::Int(2)));
        assert_eq!(children[0].id(), second_row);
        assert_eq!(children[0].children()[0].id(), second_row_text);
        assert_eq!(children[0].properties()["label"], UiValue::Int(21));
        assert_ne!(children[1].id(), first_row);
        assert_eq!(children[2].id(), first_row);
    }

    #[test]
    fn reconciliation_reports_moved_updated_and_removed_nodes() {
        let mut reconciler = Reconciler::default();
        let first = reconciler
            .reconcile(
                &[],
                &[node(
                    "column",
                    None,
                    BTreeMap::new(),
                    vec![keyed_row(1, 10), keyed_row(2, 20)],
                )],
            )
            .unwrap();
        let removed_row = first[0].children()[0].id();
        let removed_text = first[0].children()[0].children()[0].id();
        let retained_row = first[0].children()[1].id();
        let root = first[0].id();

        let result = reconciler
            .reconcile_report(
                &first,
                &[node(
                    "column",
                    None,
                    BTreeMap::new(),
                    vec![keyed_row(2, 21)],
                )],
            )
            .unwrap();

        assert_eq!(result.changes.removed, vec![removed_row, removed_text]);
        assert_eq!(result.changes.moved, vec![retained_row]);
        assert_eq!(result.changes.updated, vec![root, retained_row]);
    }

    #[test]
    fn ui_values_preserve_nested_properties_and_reconcile_updates() {
        let value = UiValue::Record(BTreeMap::from([
            ("label".to_string(), UiValue::String("First".to_string())),
            (
                "spacing".to_string(),
                UiValue::Token {
                    family: "Space".to_string(),
                    name: "Large".to_string(),
                },
            ),
        ]));
        let first = node(
            "card",
            None,
            BTreeMap::from([("content".to_string(), value.clone())]),
            vec![],
        );
        let mut reconciler = Reconciler::default();
        let retained = reconciler.reconcile(&[], &[first.clone()]).unwrap();
        assert_eq!(retained[0].properties()["content"], value);

        let changed = node(
            "card",
            None,
            BTreeMap::from([(
                "content".to_string(),
                UiValue::Record(BTreeMap::from([(
                    "label".to_string(),
                    UiValue::String("Second".to_string()),
                )])),
            )]),
            vec![],
        );
        let result = reconciler.reconcile_report(&retained, &[changed]).unwrap();
        assert_eq!(result.changes.updated, vec![retained[0].id()]);
        assert_eq!(
            result.tree[0].properties()["content"],
            UiValue::Record(BTreeMap::from([(
                "label".to_string(),
                UiValue::String("Second".to_string()),
            )]))
        );
    }

    #[test]
    fn ui_float_rejects_non_finite_values_and_normalizes_zero() {
        assert_eq!(UiFloat::new(f64::NAN), Err(UiFloatError::NonFinite));
        assert_eq!(UiFloat::new(f64::INFINITY), Err(UiFloatError::NonFinite));
        assert_eq!(UiFloat::new(-0.0), UiFloat::new(0.0));
        assert_eq!(UiFloat::new(1.25).unwrap().get(), 1.25);
    }

    #[test]
    fn duplicate_keys_reject_nested_tree_without_consuming_identity() {
        let duplicate_rows = vec![keyed_row(7, 1), keyed_row(7, 2)];
        let description = [node("column", None, BTreeMap::new(), duplicate_rows)];
        let mut reconciler = Reconciler::default();

        assert_eq!(
            reconciler.reconcile(&[], &description),
            Err(ReconcileError::DuplicateSiblingKey(NodeKey::Int(7)))
        );
        let valid = reconciler
            .reconcile(&[], &[node("text", None, BTreeMap::new(), vec![])])
            .unwrap();
        assert_eq!(valid[0].id().value(), 1);
    }

    #[test]
    fn keyed_component_kind_change_replaces_identity() {
        let mut reconciler = Reconciler::default();
        let key = Some(NodeKey::String("control".to_string()));
        let first = reconciler
            .reconcile(&[], &[node("button", key.clone(), BTreeMap::new(), vec![])])
            .unwrap();
        let next = reconciler
            .reconcile(&first, &[node("text_input", key, BTreeMap::new(), vec![])])
            .unwrap();

        assert_ne!(next[0].id(), first[0].id());
        assert_eq!(next[0].id().generation(), 1);
    }

    #[test]
    fn runtime_transaction_commits_model_and_tree_under_one_version() {
        let mut runtime = UiRuntimeState::new(vec![UiValue::UInt(4)]);
        let commit = runtime
            .transact(|transaction| {
                transaction.write(0, UiValue::UInt(9))?;
                let value = transaction.read(0)?;
                Ok::<_, ModelAccessError>(vec![node(
                    "text",
                    None,
                    BTreeMap::from([("value".to_string(), value)]),
                    vec![],
                )])
            })
            .unwrap();

        assert_eq!(commit.version.get(), 1);
        assert_eq!(runtime.model().version(), commit.version);
        assert_eq!(runtime.model().read(0), Ok(UiValue::UInt(9)));
        assert_eq!(runtime.tree()[0].properties()["value"], UiValue::UInt(9));
        assert_eq!(commit.changes.created.len(), 1);
    }

    #[test]
    fn runtime_tree_failure_rolls_back_model_and_does_not_consume_node_ids() {
        let mut runtime = UiRuntimeState::new(vec![UiValue::UInt(4)]);
        let duplicate_keys = vec![keyed_row(3, 1), keyed_row(3, 2)];
        let failed = runtime.transact(|transaction| {
            transaction.write(0, UiValue::UInt(9))?;
            Ok::<_, ModelAccessError>(vec![node("column", None, BTreeMap::new(), duplicate_keys)])
        });

        assert_eq!(
            failed,
            Err(UiTransactionFailure::Reconcile(
                ReconcileError::DuplicateSiblingKey(NodeKey::Int(3))
            ))
        );
        assert_eq!(runtime.model().version().get(), 0);
        assert_eq!(runtime.model().read(0), Ok(UiValue::UInt(4)));
        assert!(runtime.tree().is_empty());

        runtime
            .transact(|_| Ok::<_, ()>(vec![node("text", None, BTreeMap::new(), vec![])]))
            .unwrap();
        assert_eq!(runtime.model().version().get(), 1);
        assert_eq!(runtime.tree()[0].id().value(), 1);
    }

    #[test]
    fn model_transactions_stage_reads_and_commit_together() {
        let mut model = ModelState::new(vec![
            UiValue::UInt(10),
            UiValue::String("before".to_string()),
            UiValue::Bool(true),
        ]);
        let version = model
            .transact(|transaction| {
                transaction.write(0, UiValue::UInt(21))?;
                transaction.write(1, UiValue::String("after".to_string()))?;
                transaction.write(2, UiValue::Bool(false))?;
                assert_eq!(transaction.read(0)?, UiValue::UInt(21));
                assert_eq!(transaction.read(1)?, UiValue::String("after".to_string()));
                assert_eq!(transaction.read(2)?, UiValue::Bool(false));
                Ok::<_, ModelAccessError>(())
            })
            .unwrap();

        assert_eq!(version.get(), 1);
        assert_eq!(model.version(), version);
        assert_eq!(model.read(0), Ok(UiValue::UInt(21)));
        assert_eq!(model.read(1), Ok(UiValue::String("after".to_string())));
        assert_eq!(model.read(2), Ok(UiValue::Bool(false)));
    }

    #[test]
    fn named_model_fields_resolve_to_transactional_slots() {
        let mut model = ModelState::from_named_fields(vec![
            ("count".to_string(), UiValue::UInt(1)),
            ("title".to_string(), UiValue::String("Before".to_string())),
        ])
        .unwrap();
        let version = model
            .transact(|transaction| {
                assert_eq!(transaction.read_field("count")?, UiValue::UInt(1));
                transaction.write_field("title", UiValue::String("After".to_string()))?;
                assert_eq!(
                    transaction.read_field("title")?,
                    UiValue::String("After".to_string())
                );
                Ok::<_, ModelAccessError>(())
            })
            .unwrap();

        assert_eq!(model.version(), version);
        assert_eq!(model.read(1), Ok(UiValue::String("After".to_string())));
    }

    #[test]
    fn invalid_named_model_schema_and_access_fail_explicitly() {
        assert!(matches!(
            ModelState::from_named_fields(vec![
                ("value".to_string(), UiValue::UInt(1)),
                ("value".to_string(), UiValue::UInt(2)),
            ]),
            Err(ModelSchemaError::DuplicateField(name)) if name == "value"
        ));
        assert!(matches!(
            ModelState::from_named_fields(vec![(String::new(), UiValue::Bool(false))]),
            Err(ModelSchemaError::EmptyFieldName)
        ));

        let mut model = ModelState::from_named_fields(vec![(
            "name".to_string(),
            UiValue::String("before".to_string()),
        )])
        .unwrap();
        let result = model.transact(|transaction| {
            transaction.write_field("name", UiValue::String("staged".to_string()))?;
            transaction.write_field("missing", UiValue::Bool(true))
        });
        assert_eq!(
            result,
            Err(TransactionFailure::Handler(ModelAccessError::UnknownField(
                "missing".to_string()
            )))
        );
        assert_eq!(model.read(0), Ok(UiValue::String("before".to_string())));
        assert_eq!(model.version().get(), 0);
    }

    #[test]
    fn failed_model_transaction_rolls_back_every_write() {
        let mut model = ModelState::new(vec![
            UiValue::UInt(10),
            UiValue::String("before".to_string()),
        ]);
        let result = model.transact(|transaction| {
            transaction.write(0, UiValue::UInt(30)).unwrap();
            transaction
                .write(1, UiValue::String("staged".to_string()))
                .unwrap();
            Err::<(), _>("rejected")
        });

        assert_eq!(result, Err(TransactionFailure::Handler("rejected")));
        assert_eq!(model.version().get(), 0);
        assert_eq!(model.read(0), Ok(UiValue::UInt(10)));
        assert_eq!(model.read(1), Ok(UiValue::String("before".to_string())));
    }

    #[test]
    fn invalid_model_slot_rolls_back_the_transaction() {
        let mut model = ModelState::new(vec![UiValue::UInt(10)]);
        let result = model.transact(|transaction| {
            transaction.write(0, UiValue::UInt(30))?;
            transaction.write(1, UiValue::UInt(40))
        });

        assert_eq!(
            result,
            Err(TransactionFailure::Handler(ModelAccessError::InvalidSlot(
                1
            )))
        );
        assert_eq!(model.version().get(), 0);
        assert_eq!(model.read(0), Ok(UiValue::UInt(10)));
    }

    #[test]
    fn panicking_model_transaction_does_not_publish_staged_writes() {
        let mut model = ModelState::new(vec![UiValue::UInt(10)]);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = model.transact::<()>(|transaction| {
                transaction.write(0, UiValue::UInt(30)).unwrap();
                panic!("handler panic");
            });
        }));

        assert!(result.is_err());
        assert_eq!(model.version().get(), 0);
        assert_eq!(model.read(0), Ok(UiValue::UInt(10)));
    }

    #[test]
    fn exhausted_model_version_rejects_handler_before_running_it() {
        let mut model = ModelState::new(vec![UiValue::UInt(10)]);
        model.version = StateVersion(u64::MAX);
        let mut ran = false;
        let result = model.transact(|_| {
            ran = true;
            Ok::<_, ()>(())
        });

        assert_eq!(result, Err(TransactionFailure::VersionExhausted));
        assert!(!ran);
        assert_eq!(model.read(0), Ok(UiValue::UInt(10)));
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
