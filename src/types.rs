use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, path::PathBuf, time::Duration};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Debug)]
pub struct RuntimeConfig {
    pub java_path: PathBuf,
    pub worker_jar: PathBuf,
    pub startup_timeout: Duration,
    pub request_timeout: Duration,
    pub shutdown_timeout: Duration,
    pub max_frame_bytes: usize,
    pub max_heap_mb: u32,
}
impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            java_path: "java".into(),
            worker_jar: "target/worker/jdbc-worker.jar".into(),
            startup_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(60),
            shutdown_timeout: Duration::from_secs(3),
            max_frame_bytes: 8 * 1024 * 1024,
            max_heap_mb: 256,
        }
    }
}
#[derive(Clone, Debug)]
pub struct DriverConfig {
    pub jars: Vec<PathBuf>,
    pub class_name: String,
}
#[derive(Clone)]
pub struct ConnectOptions {
    pub url: String,
    pub properties: BTreeMap<String, String>,
    pub connect_timeout: Duration,
}
impl fmt::Debug for ConnectOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectOptions")
            .field("url", &"[REDACTED]")
            .field("properties", &"[REDACTED]")
            .field("connect_timeout", &self.connect_timeout)
            .finish()
    }
}
#[derive(Clone, Debug)]
pub struct ExecuteOptions {
    pub page_rows: u32,
    pub row_limit: u64,
    pub fetch_size: u32,
    pub query_timeout: Duration,
    pub max_cell_bytes: usize,
    pub max_page_bytes: usize,
}
impl Default for ExecuteOptions {
    fn default() -> Self {
        Self {
            page_rows: 200,
            row_limit: 10_000,
            fetch_size: 200,
            query_timeout: Duration::from_secs(30),
            max_cell_bytes: 1024 * 1024,
            max_page_bytes: 4 * 1024 * 1024,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value")]
pub enum Value {
    #[serde(rename = "null")]
    Null,
    #[serde(rename = "bool")]
    Boolean(bool),
    #[serde(rename = "i32")]
    Int32(i32),
    #[serde(rename = "i64", with = "i64_string")]
    Int64(i64),
    #[serde(rename = "f64", with = "f64_string")]
    Float64(f64),
    #[serde(rename = "decimal")]
    Decimal(String),
    #[serde(rename = "text")]
    Text(String),
    #[serde(rename = "bytes", with = "base64_bytes")]
    Bytes(Vec<u8>),
    #[serde(rename = "date")]
    Date(String),
    #[serde(rename = "time")]
    Time(String),
    #[serde(rename = "timestamp")]
    Timestamp(String),
    #[serde(rename = "timestamp_tz")]
    TimestampTz(String),
}
mod i64_string {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &i64, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<i64, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
mod f64_string {
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &f64, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&v.to_string())
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<f64, D::Error> {
        String::deserialize(d)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}
mod base64_bytes {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};
    pub fn serialize<S: Serializer>(v: &[u8], s: S) -> std::result::Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(v))
    }
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(d)?)
            .map_err(serde::de::Error::custom)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Parameter {
    pub index: u32,
    pub value: Value,
    pub sql_type: i32,
    pub scale_or_length: i32,
    pub type_name: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Column {
    pub ordinal: u32,
    pub name: String,
    pub label: String,
    pub jdbc_type: i32,
    pub type_name: String,
    pub nullable: Option<bool>,
    pub precision: u32,
    pub scale: i32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResultId {
    pub(crate) generation: u64,
    pub(crate) token: u64,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Page {
    pub rows: Vec<Vec<Value>>,
    pub has_more: bool,
    pub limit_reached: bool,
    pub rows_read: u64,
}
#[derive(Clone, Debug)]
pub enum QueryResult {
    Rows {
        result_id: ResultId,
        columns: Vec<Column>,
        page: Page,
    },
    Update {
        affected: Option<u64>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum MetadataRequest {
    Catalogs,
    Schemas {
        catalog: Option<String>,
        pattern: Option<String>,
    },
    Tables {
        catalog: Option<String>,
        schema_pattern: Option<String>,
        table_pattern: Option<String>,
        types: Vec<String>,
    },
    Columns {
        catalog: Option<String>,
        schema_pattern: Option<String>,
        table_pattern: Option<String>,
        column_pattern: Option<String>,
    },
    PrimaryKeys {
        catalog: Option<String>,
        schema: String,
        table: String,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionState {
    Ready,
    Busy,
    Broken,
    Closed,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransactionState {
    AutoCommit,
    ManualIdle,
    ManualActive,
    ManualFailed,
    Unknown,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionState {
    pub connection: ConnectionState,
    pub transaction: TransactionState,
}
impl Default for SessionState {
    fn default() -> Self {
        Self {
            connection: ConnectionState::Closed,
            transaction: TransactionState::Unknown,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Support {
    Supported,
    Unsupported,
    Unknown,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Capabilities {
    pub transactions: Support,
    pub cancellation: Support,
    pub query_timeout: Support,
    pub metadata_catalogs: Support,
    pub metadata_schemas: Support,
    pub metadata_tables: Support,
    pub metadata_columns: Support,
    pub metadata_primary_keys: Support,
    pub streaming: Support,
    pub tls_verified: Support,
}
impl Default for Capabilities {
    fn default() -> Self {
        Self {
            transactions: Support::Unknown,
            cancellation: Support::Unknown,
            query_timeout: Support::Unknown,
            metadata_catalogs: Support::Unknown,
            metadata_schemas: Support::Unknown,
            metadata_tables: Support::Unknown,
            metadata_columns: Support::Unknown,
            metadata_primary_keys: Support::Unknown,
            streaming: Support::Unknown,
            tls_verified: Support::Unknown,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosePolicy {
    RollbackPending,
    RejectIfPending,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelReceipt {
    pub operation_id: Option<String>,
    pub status: CancelStatus,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CancelStatus {
    Requested,
    AlreadyFinished,
    Unsupported,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    InvalidArgument,
    Unsupported,
    UnsupportedSqlSyntax,
    Database,
    Timeout,
    Cancelled,
    Busy,
    Closed,
    WorkerExited,
    Protocol,
    ValueTooLarge,
    UnknownOutcome,
    MultipleResultsUnsupported,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Error {
    pub kind: ErrorKind,
    pub operation_id: Option<String>,
    pub message: String,
    pub sql_state: Option<String>,
    pub vendor_code: Option<i32>,
    pub session_state: SessionState,
    pub outcome_known: bool,
}
impl Error {
    pub(crate) fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            operation_id: None,
            message: message.into(),
            sql_state: None,
            vendor_code: None,
            session_state: SessionState::default(),
            outcome_known: true,
        }
    }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}
impl std::error::Error for Error {}

/// SQL grammar adapter, separate from the availability of the JDBC transport.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlDialect {
    PostgreSql,
    SQLite,
    Oracle,
    Generic,
}
impl SqlDialect {
    pub fn from_jdbc_url(url: &str) -> Self {
        if url.starts_with("jdbc:postgresql:") {
            Self::PostgreSql
        } else if url.starts_with("jdbc:sqlite:") {
            Self::SQLite
        } else if url.starts_with("jdbc:oracle:") {
            Self::Oracle
        } else {
            Self::Generic
        }
    }
}

#[cfg(test)]
mod dialect_tests {
    use super::*;
    #[test]
    fn jdbc_url_selects_only_grammar_not_support_claim() {
        assert_eq!(
            SqlDialect::from_jdbc_url("jdbc:postgresql://host/db"),
            SqlDialect::PostgreSql
        );
        assert_eq!(
            SqlDialect::from_jdbc_url("jdbc:sqlite:test.db"),
            SqlDialect::SQLite
        );
        assert_eq!(
            SqlDialect::from_jdbc_url("jdbc:oracle:thin:@host/service"),
            SqlDialect::Oracle
        );
        assert_eq!(
            SqlDialect::from_jdbc_url("jdbc:vendor:db"),
            SqlDialect::Generic
        );
    }
}

/// Initial mode verified before the first user statement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransactionMode {
    AutoCommit,
    Manual,
    ManualWhenSupported,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorksheetCapabilities {
    pub savepoints: Support,
    pub callable_ref_cursors: Support,
}
/// Exactly one UPDATE with contiguous, typed positional parameters.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TypedUpdate {
    pub sql: String,
    pub parameters: Vec<Parameter>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ApplyOutcome {
    Applied {
        rows: u32,
    },
    /// Zero-based index. All updates in this Apply have been rolled back.
    Conflict {
        index: u32,
        affected: Option<u64>,
    },
}

impl Default for WorksheetCapabilities {
    fn default() -> Self {
        Self {
            savepoints: Support::Unknown,
            callable_ref_cursors: Support::Unknown,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CallId {
    pub(crate) generation: u64,
    pub(crate) token: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParameterMode {
    In,
    Out,
    InOut,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallParameter {
    pub index: u32,
    pub direction: ParameterMode,
    pub value: Option<Value>,
    pub sql_type: i32,
    pub scale_or_length: i32,
    pub type_name: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CallRequest {
    /// Unescaped case-sensitive identifier components, quoted individually by the worker.
    pub name: Vec<String>,
    pub parameters: Vec<CallParameter>,
    pub has_return: bool,
}
#[derive(Clone, Debug)]
pub enum CallValue {
    Scalar(Value),
    NullCursor,
    Cursor {
        result_id: ResultId,
        columns: Vec<Column>,
    },
}
#[derive(Clone, Debug)]
pub struct CallOutput {
    pub index: u32,
    pub value: CallValue,
}
#[derive(Clone, Debug)]
pub struct CallResult {
    pub call_id: CallId,
    pub outputs: Vec<CallOutput>,
}
