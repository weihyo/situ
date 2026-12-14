#![forbid(unsafe_code)]

//! Wire contract shared by native, Lua and JSON-over-stdio extensions.
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// A configuration value that retains the backing store's native type.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum TypedValue {
    /// Boolean flag.
    Bool(bool),
    /// Signed integer.
    Int(i64),
    /// Floating-point number.
    Float(f64),
    /// Unicode text.
    String(String),
    /// Ordered sequence of typed values.
    Array(Vec<Self>),
    /// Fields indexed by name.
    Object(BTreeMap<String, Self>),
    /// Explicit null, distinct from an absent key.
    Null,
    /// Raw byte array (e.g. macOS plist `<data>`).
    Data(Vec<u8>),
    /// RFC 3339 timestamp string (e.g. macOS plist `<date>`).
    Date(String),
    /// Windows registry 32-bit unsigned integer.
    RegDword(u32),
    /// Windows registry 64-bit unsigned integer.
    RegQword(u64),
    /// Registry string with unexpanded environment references.
    RegExpandSz(String),
    /// Registry list of strings.
    RegMultiSz(Vec<String>),
    /// Opaque registry bytes.
    RegBinary(Vec<u8>),
    /// `GLib` variant serialized as type and text.
    Gvariant {
        /// Variant type signature.
        signature: String,
        /// Text in the declared type's syntax.
        text: String,
    },
    /// Structured entry with a stable identity.
    Record {
        /// Field identifying the entry.
        primary_key: String,
        /// Values indexed by column name.
        fields: BTreeMap<String, Self>,
    },
}
/// Source location of a declaration.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Origin {
    /// Manifest path.
    pub file: String,
    /// Source line.
    pub line: usize,
    /// Position within the line.
    pub column: usize,
}
/// Non-fatal diagnostic from a plugin.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Warning {
    /// Machine-readable identifier.
    pub code: String,
    /// Explanation for the operator.
    pub message: String,
    /// Declaration responsible for the warning, when known.
    pub origin: Option<Origin>,
}
/// Coordination required to write a store safely.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Concurrency {
    /// The backend enforces the write precondition atomically.
    Atomic,
    /// Other writers must be idle during the operation.
    Quiescence,
    /// The backend cannot exclude concurrent modification.
    BestEffort,
}
/// Phase in which the host schedules the operation.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Materialize files.
    Files,
    /// Reconcile settings.
    Stores,
    /// Activate the prepared configuration.
    Activate,
}
/// Replay contract when a dispatch has no definitive outcome.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnknownRecovery {
    /// Require evidence before retrying.
    #[default]
    Block,
    /// The backend deduplicates repeated operation IDs.
    DedupOpId,
    /// A new attempt can overlap an earlier dispatch.
    OverlapSafe,
}
/// Independent operations and guarantees advertised by a store.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "Each protocol capability is an independently negotiated flag"
)]
pub struct Capabilities {
    /// Can observe a key.
    pub read: bool,
    /// Can write a value.
    pub apply: bool,
    /// Can remove a key.
    #[serde(default)]
    pub unset: bool,
    /// Can return local changes for import.
    #[serde(default)]
    pub pull: bool,
    /// When true, the host may group multiple keys into one `read_batch` / `apply_batch` call.
    #[serde(default)]
    pub batch: bool,
    /// When true, the host may call `discover` during pull to find undeclared local keys.
    #[serde(default)]
    pub discover: bool,
    /// Execution phase for writes.
    pub stage: Stage,
    /// Write coordination contract.
    pub concurrency: Concurrency,
}
/// Resource a plugin must own before dispatch.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Claim {
    /// Resource class used to check conflicts.
    pub kind: String,
    /// Parameter supplying the resource address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub param: Option<String>,
    /// Explicit address when not derived from a parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}
/// Static contract used to plan and authorize a plugin invocation.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Description {
    /// Plugin class, when supplied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// JSON schema for accepted parameters.
    #[serde(default)]
    pub params_schema: Value,
    /// Required resource ownership.
    pub claims: Vec<Claim>,
    /// Supported store operations.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// Replay policy for unconfirmed effects.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unknown_recovery: Option<UnknownRecovery>,
    /// Version binding a plan to the action implementation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_version: Option<String>,
    /// Whether a health probe is available.
    #[serde(default)]
    pub health: bool,
    /// Additional paths required for read access.
    #[serde(default)]
    pub sandbox_read_paths: Vec<String>,
    /// Whether path dependencies vary at runtime.
    #[serde(default)]
    pub dynamic_paths: bool,
}
/// Visibility of a stored value to its consumers.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Activation {
    /// Already effective.
    #[default]
    Active,
    /// Written but not yet effective.
    PendingActivation,
}
/// Key to observe, optionally with a previous write to investigate.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ReadItem {
    /// Store-relative address.
    pub key: String,
    /// Operation whose outcome should be reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
}
/// Group of observations requested together.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ReadBatchRequest {
    /// Keys and pending operation IDs.
    pub items: Vec<ReadItem>,
}
/// Evidence about a prior operation obtained during a read.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObservationOutcome {
    /// The write took effect.
    Committed,
    /// The write did not occur.
    NotCommitted,
    /// The store cannot prove either outcome.
    #[default]
    Unknown,
}
/// Current state of one key and any requested operation evidence.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Observation {
    /// Observed address.
    pub key: String,
    /// Current value, or absence if unset.
    pub value: Option<TypedValue>,
    /// Whether the value is effective.
    #[serde(default)]
    pub activation: Activation,
    /// Prior write covered by the evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub op_id: Option<String>,
    /// Outcome of that write.
    #[serde(default)]
    pub outcome: ObservationOutcome,
}
/// Conditional write recorded before dispatch.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct WriteIntent {
    /// Stable operation identifier.
    pub op_id: String,
    /// Destination key.
    pub key: String,
    /// Required preimage, or absence for creation.
    pub expected: Option<TypedValue>,
    /// Desired value, or absence for deletion.
    pub value: Option<TypedValue>,
}
/// Conditional writes submitted together.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ApplyBatchRequest {
    /// Operations to attempt.
    pub items: Vec<WriteIntent>,
}
/// Scope of a store inventory query.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DiscoverRequest {
    /// Keys already known to the host.
    #[serde(default)]
    pub declared_keys: Vec<String>,
}
/// Entry reported during discovery.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct DiscoveredItem {
    /// Address in the store.
    pub key: String,
    /// Observed typed value.
    pub value: TypedValue,
    /// Whether the value is effective.
    #[serde(default)]
    pub activation: Activation,
}
/// Commit evidence returned for an individual write.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CommitOutcome {
    /// The store accepted the new value.
    Committed {
        /// Whether consumers already see the change.
        #[serde(default)]
        activation: Activation,
    },
    /// No write took place.
    NotCommitted,
    /// The caller must reconcile before assuming success or failure.
    Unknown,
}
/// Write reply correlated with its intent.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct WriteResult {
    /// Address of the attempted write.
    pub key: String,
    /// Identifier from the intent.
    pub op_id: String,
    /// Commit evidence for this key.
    #[serde(flatten)]
    pub outcome: CommitOutcome,
}
/// Results and non-fatal diagnostics for a group of operations.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Batch<T> {
    /// Per-key replies.
    pub items: Vec<T>,
    /// Diagnostics applying to the batch.
    #[serde(default)]
    pub warnings: Vec<Warning>,
}
/// Record of an effect sent to the backend.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct Dispatch {
    /// Identifier of this dispatch.
    pub attempt_id: String,
    /// Opaque backend evidence for later inspection.
    pub receipt: Value,
}
/// State of earlier unresolved dispatches.
#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PreviousAttempt {
    /// Earlier work has finished.
    Settled,
    /// The previous dispatch made no change.
    NotCommitted,
    /// Work may still complete asynchronously.
    InFlight,
    /// No definitive evidence is available.
    #[default]
    Unknown,
}
/// Observed state of an effect target.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TargetState {
    /// No further action needed.
    Ok,
    /// Action required.
    Pending,
    /// Waiting for activation to finish.
    Activating,
    /// Action postponed until a later inspection.
    Deferred,
    /// Not applicable in the current scope.
    Skipped,
    /// Cannot proceed without intervention.
    Blocked,
}
/// Inputs and outstanding attempts supplied to an effector.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct InspectRequest {
    /// Resolved plugin parameters.
    pub params: Value,
    /// Resolved watch targets.
    pub watch_resolved: Vec<String>,
    /// Digest of the current inputs.
    pub input_hash: String,
    /// Digest from the previous baseline.
    pub last_input_hash: Option<String>,
    /// Whether the inputs differ from the baseline.
    pub input_changed: bool,
    /// Whether an intent is outstanding.
    pub in_progress: bool,
    /// Digest associated with the pending attempt.
    pub attempt_hash: Option<String>,
    /// Attempts still requiring evidence.
    pub pending_dispatches: Vec<Dispatch>,
    /// Effective user home.
    pub home: String,
    /// Whether the host is using a disposable home.
    pub isolated_home: bool,
}
/// State and recovery evidence returned by inspection.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct InspectResponse {
    /// Current target state.
    pub status: TargetState,
    /// Evidence covering outstanding attempts.
    #[serde(default)]
    pub previous_attempt: PreviousAttempt,
    /// Explanation of the observed state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Plugin-provided follow-up hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// Additional evidence for reconciliation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<Value>,
    /// Non-fatal inspection diagnostics.
    #[serde(default)]
    pub warnings: Vec<Warning>,
}
/// Dispatch acknowledgement for apply or cleanup.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
pub struct ApplyResponse {
    /// Whether the action was committed.
    pub committed: bool,
    /// Whether the action has finished.
    #[serde(default)]
    pub settled: bool,
    /// Evidence to persist for later reconciliation.
    #[serde(default)]
    pub receipt: Value,
    /// Non-fatal dispatch diagnostics.
    #[serde(default)]
    pub warnings: Vec<Warning>,
}
/// Backend for observing and reconciling individual settings.
pub trait Store {
    /// Backend-specific failure.
    type Error;
    /// Report the store contract.
    /// # Errors
    /// Fails if the store cannot describe its capabilities.
    fn describe(&self) -> Result<Description, Self::Error>;
    /// Observe keys and prior operations.
    /// # Errors
    /// Fails if the backend cannot complete the read.
    fn read_batch(
        &self,
        params: &Value,
        items: &[ReadItem],
    ) -> Result<Batch<Observation>, Self::Error>;
    /// Attempt conditional writes.
    /// # Errors
    /// Fails if the backend cannot return per-key outcomes.
    fn apply_batch(
        &self,
        params: &Value,
        items: &[WriteIntent],
    ) -> Result<Batch<WriteResult>, Self::Error>;
    /// Resolve dependencies to monitor.
    /// # Errors
    /// Fails if the parameters cannot be resolved.
    fn watch_targets(&self, params: &Value) -> Result<Vec<Value>, Self::Error>;
    /// Enumerate keys available for import.
    /// # Errors
    /// Fails if the backend cannot enumerate the requested scope.
    fn discover(
        &self,
        params: &Value,
        declared_keys: &[String],
    ) -> Result<Batch<DiscoveredItem>, Self::Error>;
}
/// Backend for actions whose completion may require later inspection.
pub trait Effector {
    /// Backend-specific failure.
    type Error;
    /// Report the effect contract.
    /// # Errors
    /// Fails if the plugin cannot describe the action.
    fn describe(&self) -> Result<Description, Self::Error>;
    /// Inspect the target without dispatching an action.
    /// # Errors
    /// Fails if the target cannot be inspected.
    fn inspect(&self, req: &InspectRequest) -> Result<InspectResponse, Self::Error>;
    /// Dispatch an approved action.
    /// # Errors
    /// Fails if the backend cannot acknowledge the dispatch.
    fn apply(
        &self,
        req: &InspectRequest,
        attempt_id: &str,
        checkpoint: &mut dyn FnMut(Value) -> Result<(), Self::Error>,
    ) -> Result<ApplyResponse, Self::Error>;
    /// Release resources identified by a previous receipt.
    /// # Errors
    /// Fails if the backend cannot process the cleanup.
    fn cleanup(&self, params: &Value, receipt: &Value) -> Result<ApplyResponse, Self::Error>;
}
/// Build the JSON schema for the wire contract.
#[must_use]
pub fn schema() -> Value {
    serde_json::json!({
        "typed_value": schemars::schema_for!(TypedValue),
        "describe": schemars::schema_for!(Description),
        "read_batch_request": schemars::schema_for!(ReadBatchRequest),
        "read_response": schemars::schema_for!(Batch<Observation>),
        "apply_batch_request": schemars::schema_for!(ApplyBatchRequest),
        "apply_batch_response": schemars::schema_for!(Batch<WriteResult>),
        "discover_request": schemars::schema_for!(DiscoverRequest),
        "discover_response": schemars::schema_for!(Batch<DiscoveredItem>),
        "inspect_request": schemars::schema_for!(InspectRequest),
        "inspect_response": schemars::schema_for!(InspectResponse),
        "apply_response": schemars::schema_for!(ApplyResponse),
    })
}
