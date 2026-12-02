//! Minimal Rust-facing JDBC contract. No Java objects or VM handles cross this API.
//!
//! The traits describe the future execution bridge; loading a [`Driver`] currently
//! performs structural inspection only. [`Driver::connect`] returns an explicit
//! unsupported-feature error until driver initialization is implemented.
//!
//! ```no_run
//! use jdbc_jvm::sql::{Driver, Properties, SqlResult, Value, ValueType, Column,
//!     ResultSetType, Concurrency, Holdability};
//!
//! fn query() -> SqlResult<()> {
//!     let driver = Driver::load("postgresql.jar", "org.postgresql.Driver")?;
//!     let mut properties = Properties::new();
//!     properties.insert("user".into(), "postgres".into());
//!     let mut connection = driver.connect("jdbc:postgresql://localhost/test", &properties)?;
//!     let mut statement = connection.prepare_statement(
//!         "SELECT ?", ResultSetType::ForwardOnly, Concurrency::ReadOnly,
//!         Holdability::CloseCursorsAtCommit)?;
//!     statement.set_object(1, Value::Int(42), 4, 0)?;
//!     let mut rows = statement.execute_query()?;
//!     while rows.next()? {
//!         println!("{:?}", rows.get_object(Column::Index(1), ValueType::Int)?);
//!     }
//!     rows.close()?;
//!     drop(rows);
//!     statement.close()?;
//!     drop(statement);
//!     connection.close()
//! }
//! ```

use std::{collections::BTreeMap, fmt, path::Path};

use crate::jar::DriverJar;

/// Driver-specific connection properties, including user/password if required.
pub type Properties = BTreeMap<String, String>;
pub type SqlResult<T> = Result<T, SqlError>;

/// Owned values; Java strings and byte arrays are copied across the boundary.
/// Exact decimal, temporal, LOB and vendor-specific values are deferred.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Boolean(bool),
    Int(i32),
    Long(i64),
    Double(f64),
    String(String),
    Bytes(Vec<u8>),
}

#[derive(Debug)]
pub enum SqlError {
    /// A real SQLException from the driver, once execution is available.
    Database {
        message: String,
        sql_state: Option<String>,
        vendor_code: i32,
    },
    UnsupportedFeature {
        operation: &'static str,
    },
    InvalidArgument(String),
    Closed,
    /// Structural load failure. Kept separate from driver SQL errors.
    Load(crate::Error),
}

impl fmt::Display for SqlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Database {
                message,
                sql_state,
                vendor_code,
            } => write!(f, "{message} (SQLState={sql_state:?}, code={vendor_code})"),
            Self::UnsupportedFeature { operation } => {
                write!(f, "JDBC operation not implemented: {operation}")
            }
            Self::InvalidArgument(message) => write!(f, "invalid JDBC argument: {message}"),
            Self::Closed => f.write_str("JDBC resource is closed"),
            Self::Load(error) => write!(f, "JDBC driver load failed: {error}"),
        }
    }
}
impl std::error::Error for SqlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Load(error) => Some(error),
            _ => None,
        }
    }
}

/// Opaque, structurally inspected driver JAR. Not an instantiated Java Driver.
pub struct Driver {
    _jar: DriverJar,
    class_name: String,
}

impl Driver {
    /// Explicit binary class name permits JARs without a service descriptor.
    /// Existence is checked; java.sql.Driver assignability is not yet verified.
    pub fn load(path: impl AsRef<Path>, class_name: &str) -> SqlResult<Self> {
        if class_name.is_empty() || class_name.contains('/') {
            return Err(SqlError::InvalidArgument(
                "expected dotted driver class name".into(),
            ));
        }
        let jar = DriverJar::open(path).map_err(SqlError::Load)?;
        if !jar.classes.contains_key(&class_name.replace('.', "/")) {
            return Err(SqlError::InvalidArgument(format!(
                "driver class not found: {class_name}"
            )));
        }
        Ok(Self {
            _jar: jar,
            class_name: class_name.to_owned(),
        })
    }

    pub fn class_name(&self) -> &str {
        &self.class_name
    }

    /// Future bridge to java.sql.Driver.connect. Currently always fails explicitly.
    /// The URL and properties are neither logged nor retained on this path.
    pub fn connect(
        &self,
        _url: &str,
        _properties: &Properties,
    ) -> SqlResult<Box<dyn Connection + '_>> {
        Err(SqlError::UnsupportedFeature {
            operation: "java.sql.Driver.connect (driver initialization)",
        })
    }
}

/// Minimal synchronous, exclusive-borrow connection contract.
///
/// Implementations must start in auto-commit mode, follow JDBC transaction
/// semantics, and reject calls after close. close is idempotent; Drop should
/// perform best-effort cleanup without committing implicitly. Explicitly commit
/// or roll back an active transaction before closing. No Send/Sync is promised.
pub trait Connection {
    /// A zero-parameter prepared statement also covers ordinary SQL execution.
    /// Maps to prepareStatement(String, int, int, int), the largest overload.
    /// Unsupported cursor modes must be errors, never silently ignored.
    fn prepare_statement(
        &mut self,
        sql: &str,
        result_set_type: ResultSetType,
        concurrency: Concurrency,
        holdability: Holdability,
    ) -> SqlResult<Box<dyn PreparedStatement + '_>>;
    fn auto_commit(&mut self) -> SqlResult<bool>;
    fn set_auto_commit(&mut self, enabled: bool) -> SqlResult<()>;
    fn commit(&mut self) -> SqlResult<()>;
    /// Some maps to rollback(Savepoint); None explicitly means rollback().
    /// A savepoint must belong to this connection and the active transaction.
    fn rollback(&mut self, savepoint: Option<&dyn Savepoint>) -> SqlResult<()>;
    /// Some maps to setSavepoint(String); None requests an unnamed savepoint.
    /// Returned tokens do not borrow the connection, allowing subsequent rollback.
    fn set_savepoint(&mut self, name: Option<&str>) -> SqlResult<Box<dyn Savepoint>>;
    fn release_savepoint(&mut self, savepoint: &dyn Savepoint) -> SqlResult<()>;
    fn close(&mut self) -> SqlResult<()>;
}

/// Parameters use JDBC's **1-based** indexing. Implementations must reject zero
/// and out-of-range indices. Bindings persist until changed or cleared.
pub trait PreparedStatement {
    /// Maps to setObject(int, Object, int, int). sql_type uses java.sql.Types.
    /// scale_or_length is the JDBC scale/length argument; for integer values use 0.
    /// Conversion and unsupported value/type combinations must be reported as errors.
    fn set_object(
        &mut self,
        parameter: usize,
        value: Value,
        sql_type: i32,
        scale_or_length: i32,
    ) -> SqlResult<()>;
    /// Maps to setNull(int, int, String); type_name is a fully qualified SQL type
    /// name for named types, or None for types not requiring a name.
    fn set_null(
        &mut self,
        parameter: usize,
        sql_type: i32,
        type_name: Option<&str>,
    ) -> SqlResult<()>;
    fn clear_parameters(&mut self) -> SqlResult<()>;
    /// Query only; return an error if the SQL does not produce a result set.
    fn execute_query(&mut self) -> SqlResult<Box<dyn ResultSet + '_>>;
    /// DML affected-row count, or zero for statements that produce no count.
    /// Result-set-producing statements must return an error.
    fn execute_update(&mut self) -> SqlResult<u64>;
    /// Idempotent; implementations also perform best-effort cleanup on Drop.
    fn close(&mut self) -> SqlResult<()>;
}

/// Cursor starts before the first row. This minimal API exposes forward traversal
/// and value reads even when prepare_statement requests other cursor modes.
/// An outstanding cursor exclusively borrows its statement, which exclusively
/// borrows its connection. This deliberately permits one active statement per
/// connection and one active result per statement in the initial Rust API.
pub trait ResultSet {
    /// Advance; false means exhausted. Further calls after exhaustion return false.
    fn next(&mut self) -> SqlResult<bool>;
    /// Fetch an owned value by **1-based** column index. Before first/after last
    /// row, invalid index, closed state, or unsupported SQL type must be errors.
    /// SQL NULL returns Value::Null, so no separate wasNull call is necessary.
    /// Maps to getObject(int/String, Class<T>), using an enum instead of exposing
    /// Java Class objects or a generic method that would prevent dyn ResultSet.
    /// Labels follow JDBC lookup rules; the first matching column wins.
    /// Non-null output must match target, or report a conversion error.
    fn get_object(&mut self, column: Column<'_>, target: ValueType) -> SqlResult<Value>;
    /// Idempotent; implementations also perform best-effort cleanup on Drop.
    fn close(&mut self) -> SqlResult<()>;
}

/// JDBC cursor constants passed to the four-argument prepareStatement overload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ResultSetType {
    ForwardOnly = 1003,
    ScrollInsensitive = 1004,
    ScrollSensitive = 1005,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Concurrency {
    ReadOnly = 1007,
    Updatable = 1008,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum Holdability {
    HoldCursorsOverCommit = 1,
    CloseCursorsAtCommit = 2,
}

/// Selects the index or label overload without duplicating Rust method names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Column<'a> {
    Index(usize),
    Label(&'a str),
}

/// Java boxed scalar/array target for getObject(..., Class<T>).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    Boolean,
    Int,
    Long,
    Double,
    String,
    Bytes,
}

/// Opaque backend token, not a Java object exposed to the caller.
/// Implementations must validate token provenance and lifetime on rollback/release;
/// foreign, released, or invalidated tokens must never be accepted.
/// Any permits the eventual backend to downcast and validate its own token type.
pub trait Savepoint: std::any::Any {}
