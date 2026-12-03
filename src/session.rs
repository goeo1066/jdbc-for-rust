use crate::*;
use serde_json::{Value as Json, json};
use std::{
    collections::HashMap,
    io::{Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};
static GENERATION: AtomicU64 = AtomicU64::new(1);

// Java NIO and the launcher do not share Rust's Windows verbatim spelling.
// Keep paths as native Command arguments, never concatenate a shell command.
fn java_file_path(path: &std::path::Path) -> Result<String> {
    let canonical = path.canonicalize().map_err(|_| {
        Error::new(
            ErrorKind::InvalidArgument,
            "Java file path cannot be resolved",
        )
    })?;
    let text = canonical.to_str().ok_or_else(|| {
        Error::new(
            ErrorKind::InvalidArgument,
            "Java file path must contain valid Unicode",
        )
    })?;
    #[cfg(windows)]
    {
        java_windows_path(text)
    }
    #[cfg(not(windows))]
    {
        Ok(text.to_owned())
    }
}

#[cfg(any(windows, test))]
fn java_windows_path(path: &str) -> Result<String> {
    let result = if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else if let Some(disk) = path.strip_prefix(r"\\?\") {
        let bytes = disk.as_bytes();
        if bytes.len() < 3
            || !bytes[0].is_ascii_alphabetic()
            || bytes[1] != b':'
            || bytes[2] != b'\\'
        {
            return Err(Error::new(
                ErrorKind::InvalidArgument,
                "Java supports drive-letter and UNC paths, not Windows device namespaces",
            ));
        }
        disk.to_owned()
    } else {
        path.to_owned()
    };
    // Removing verbatim semantics must not silently select a different file.
    if result.split('\\').any(|part| part.ends_with(['.', ' '])) {
        return Err(Error::new(
            ErrorKind::InvalidArgument,
            "Java paths cannot preserve trailing dots or spaces in Windows path components",
        ));
    }
    Ok(result)
}

type Reply = std::result::Result<Json, Error>;
struct Shared {
    child: Mutex<Child>,
    writer: Mutex<Option<SyncSender<Vec<u8>>>>,
    pending: Mutex<HashMap<String, SyncSender<Reply>>>,
    state: Mutex<SessionState>,
    next: AtomicU64,
    active: AtomicU64,
    max_frame: usize,
    timeout: Duration,
    shutdown_timeout: Duration,
    secrets: Vec<String>,
}
impl Shared {
    fn redact(&self, text: &str) -> String {
        self.secrets
            .iter()
            .filter(|s| !s.is_empty())
            .fold(text.to_owned(), |s, secret| s.replace(secret, "[REDACTED]"))
    }
    fn failure(&self, kind: ErrorKind, message: &str, known: bool) -> Error {
        if kind == ErrorKind::Protocol {
            let _ = self.force_close();
        }
        Error {
            kind,
            message: self.redact(message),
            operation_id: None,
            sql_state: None,
            vendor_code: None,
            session_state: *self.state.lock().unwrap(),
            outcome_known: known,
        }
    }
    fn fail_all(&self, error: Error) {
        for (_, tx) in self.pending.lock().unwrap().drain() {
            let _ = tx.send(Err(error.clone()));
        }
    }
    fn force_close(&self) -> Result<()> {
        {
            let mut state = self.state.lock().unwrap();
            if state.connection != ConnectionState::Closed {
                state.connection = ConnectionState::Broken;
                state.transaction = TransactionState::Unknown;
            }
        }
        self.writer.lock().unwrap().take();
        let mut child = self.child.lock().unwrap();
        if child
            .try_wait()
            .map_err(|_| {
                self.failure(ErrorKind::WorkerExited, "cannot inspect worker exit", false)
            })?
            .is_none()
        {
            child.kill().map_err(|_| {
                self.failure(
                    ErrorKind::WorkerExited,
                    "cannot terminate JDBC worker",
                    false,
                )
            })?;
            let until = Instant::now() + self.shutdown_timeout;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < until => thread::sleep(Duration::from_millis(10)),
                    _ => {
                        return Err(self.failure(
                            ErrorKind::Timeout,
                            "worker did not exit within shutdown deadline",
                            false,
                        ));
                    }
                }
            }
        }
        drop(child);
        self.fail_all(self.failure(
            ErrorKind::WorkerExited,
            "JDBC worker exited; operation outcome may be unknown",
            false,
        ));
        Ok(())
    }
    fn request(&self, op: &str, body: Json, timeout: Duration) -> Result<Json> {
        let state = *self.state.lock().unwrap();
        if matches!(
            state.connection,
            ConnectionState::Broken | ConnectionState::Closed
        ) {
            return Err(self.failure(ErrorKind::Closed, "JDBC session is not connected", true));
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let active = matches!(
            op,
            "execute" | "fetch" | "metadata" | "apply" | "call" | "call_fetch"
        );
        if active {
            self.active.store(id, Ordering::Release);
        }
        let key = id.to_string();
        let mut encoder = BudgetWriter::new(self.max_frame, true);
        if serde_json::to_writer(
            &mut encoder,
            &json!({"version":1,"id":key,"op":op,"body":body}),
        )
        .is_err()
        {
            self.active
                .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
                .ok();
            return Err(self.failure(
                ErrorKind::InvalidArgument,
                "request exceeds frame byte limit",
                true,
            ));
        }
        let payload = encoder.bytes;
        let (tx, rx) = mpsc::sync_channel(1);
        self.pending.lock().unwrap().insert(key.clone(), tx);
        if active {
            self.state.lock().unwrap().connection = ConnectionState::Busy;
        }
        let sent = self
            .writer
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|writer| writer.try_send(payload).is_ok());
        if !sent {
            *self.state.lock().unwrap() = state;
            self.pending.lock().unwrap().remove(&key);
            self.active
                .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
                .ok();
            return Err(self.failure(ErrorKind::Busy, "worker request queue unavailable", true));
        }
        let response = match rx.recv_timeout(timeout) {
            Ok(reply) => reply,
            Err(_) => {
                self.pending.lock().unwrap().remove(&key);
                let _ = self.force_close();
                Err(self.failure(
                    ErrorKind::Timeout,
                    "JDBC worker exceeded request deadline; reconnect required",
                    false,
                ))
            }
        };
        self.active
            .compare_exchange(id, 0, Ordering::AcqRel, Ordering::Acquire)
            .ok();
        let response = response?;
        let ok = match response.get("ok").and_then(Json::as_bool) {
            Some(value) => value,
            None => {
                let _ = self.force_close();
                return Err(self.failure(
                    ErrorKind::Protocol,
                    "invalid worker response status",
                    false,
                ));
            }
        };
        if !ok {
            let decoded = response
                .get("error")
                .cloned()
                .and_then(|wire| serde_json::from_value::<Error>(wire).ok());
            let mut error = match decoded {
                Some(error) => error,
                None => {
                    let _ = self.force_close();
                    return Err(self.failure(
                        ErrorKind::Protocol,
                        "invalid worker error schema",
                        false,
                    ));
                }
            };
            error.message = self.redact(&error.message);
            error.operation_id = Some(key);
            error.session_state = *self.state.lock().unwrap();
            return Err(error);
        }
        Ok(response.get("body").cloned().unwrap_or(json!({})))
    }
}
#[derive(Clone, Copy)]
struct ActiveResult {
    id: ResultId,
    page_rows: u32,
    columns: usize,
    rows_read: u64,
    row_limit: u64,
    max_page_bytes: usize,
    max_cell_bytes: usize,
    query_timeout: Duration,
}

fn query_request_budget(dialect: SqlDialect, request: Duration, query: Duration) -> Duration {
    if dialect == SqlDialect::Oracle && !query.is_zero() {
        request.min(query.saturating_add(Duration::from_secs(2)))
    } else {
        request
    }
}
/// A blocking JDBC session. Use on a background thread, not the UI event loop.
pub struct Session {
    shared: Arc<Shared>,
    generation: u64,
    capabilities: Capabilities,
    streaming_eligible: bool,
    active_result: Option<ActiveResult>,
    active_call: Option<CallId>,
    call_results: HashMap<u64, ActiveResult>,
    max_frame: usize,
    dialect: SqlDialect,
}
/// Independent control path; a cancellation request is not cancellation completion.
#[derive(Clone)]
pub struct CancelHandle {
    shared: Arc<Shared>,
}
impl CancelHandle {
    pub fn cancel(&self) -> Result<CancelReceipt> {
        let active = self.shared.active.load(Ordering::Acquire);
        if active == 0 {
            return Ok(CancelReceipt {
                operation_id: None,
                status: CancelStatus::AlreadyFinished,
            });
        }
        let result = self.shared.request(
            "cancel",
            json!({"target_id":active.to_string()}),
            self.shared.shutdown_timeout,
        )?;
        serde_json::from_value(result).map_err(|_| {
            self.shared
                .failure(ErrorKind::Protocol, "invalid cancellation response", false)
        })
    }
    /// Terminate and reap the worker without waiting for its JDBC executor.
    pub fn force_close(&self) -> Result<()> {
        self.shared.force_close()
    }
}
impl Session {
    pub fn connect(
        runtime: RuntimeConfig,
        driver: DriverConfig,
        options: ConnectOptions,
    ) -> Result<Self> {
        if runtime.max_frame_bytes < 4096
            || runtime.max_frame_bytes > 64 * 1024 * 1024
            || runtime.max_heap_mb < 32
            || runtime.max_heap_mb > 4096
            || runtime.startup_timeout.is_zero()
            || runtime.request_timeout.is_zero()
            || runtime.shutdown_timeout.is_zero()
            || options.connect_timeout.is_zero()
            || runtime.startup_timeout > Duration::from_secs(300)
            || runtime.request_timeout > Duration::from_secs(86400)
            || runtime.shutdown_timeout > Duration::from_secs(60)
            || options.connect_timeout > Duration::from_secs(300)
        {
            return Err(Error::new(
                ErrorKind::InvalidArgument,
                "invalid runtime memory or timeout settings",
            ));
        }
        if driver.jars.is_empty()
            || driver.class_name.is_empty()
            || driver.jars.iter().any(|p| !p.is_file())
            || !runtime.worker_jar.is_file()
        {
            return Err(Error::new(
                ErrorKind::InvalidArgument,
                "worker/driver JAR missing or driver class empty",
            ));
        }
        if !options.url.starts_with("jdbc:") {
            return Err(Error::new(
                ErrorKind::Unsupported,
                "connection URL must use the jdbc: scheme",
            ));
        }
        if driver.jars.len() > 64
            || driver.class_name.len() > 1024
            || options.properties.len() > 256
        {
            return Err(Error::new(
                ErrorKind::InvalidArgument,
                "driver or property count exceeds limit",
            ));
        }
        let mut counter = BudgetWriter::new(runtime.max_frame_bytes.saturating_sub(4096), false);
        serde_json::to_writer(
            &mut counter,
            &(&options.url, &options.properties, &driver.class_name),
        )
        .map_err(|_| {
            Error::new(
                ErrorKind::InvalidArgument,
                "connection properties exceed request budget",
            )
        })?;
        let jars: Vec<String> = driver
            .jars
            .iter()
            .map(|path| java_file_path(path))
            .collect::<Result<_>>()?;
        let worker_jar = java_file_path(&runtime.worker_jar)?;
        #[cfg(windows)]
        let java_executable = if runtime.java_path.is_absolute() {
            std::path::PathBuf::from(java_file_path(&runtime.java_path)?)
        } else {
            runtime.java_path.clone()
        };
        #[cfg(windows)]
        if !java_executable.as_os_str().as_encoded_bytes().is_ascii() {
            return Err(Error::new(
                ErrorKind::InvalidArgument,
                "This alpha's Java 17 launcher cannot reliably start from a non-ASCII installation folder on Windows. Move the extracted application folder to C:\\Apps\\DBWorkbench (spaces are supported). Database files, driver JARs, and your Windows account name do not need to change.",
            ));
        }
        #[cfg(windows)]
        let worker_cwd_needed = !worker_jar.is_ascii() || worker_jar.encode_utf16().count() >= 260;
        #[cfg(windows)]
        let worker_argument = {
            let file = std::path::Path::new(&worker_jar).file_name().unwrap();
            if !file.as_encoded_bytes().is_ascii() {
                return Err(Error::new(
                    ErrorKind::InvalidArgument,
                    "Java 17 on Windows requires an ASCII worker JAR filename; rename it to jdbc-worker.jar (parent folders and driver JAR names may contain Unicode)",
                ));
            }
            if worker_cwd_needed {
                file.to_owned()
            } else {
                std::ffi::OsString::from(&worker_jar)
            }
        };
        #[cfg(not(windows))]
        let java_executable = runtime.java_path.clone();
        #[cfg(windows)]
        let options = {
            let mut options = options;
            if worker_cwd_needed && let Some(location) = options.url.strip_prefix("jdbc:sqlite:") {
                if location.starts_with("file:")
                    && !location.starts_with("file:/")
                    && !location.starts_with("file::memory:")
                {
                    return Err(Error::new(
                        ErrorKind::InvalidArgument,
                        "When the Windows worker folder contains Unicode, SQLite file: URLs must use an absolute file:/ URI or file::memory:; plain relative filenames are resolved against the original working directory",
                    ));
                }
                if !location.is_empty()
                    && location != ":memory:"
                    && !location.starts_with("file:")
                    && !std::path::Path::new(location).is_absolute()
                {
                    let absolute = std::env::current_dir()
                        .map_err(|_| {
                            Error::new(
                                ErrorKind::InvalidArgument,
                                "Cannot resolve SQLite path against the original working directory",
                            )
                        })?
                        .join(location);
                    let absolute = absolute.to_str().ok_or_else(|| {
                        Error::new(
                            ErrorKind::InvalidArgument,
                            "SQLite path must contain valid Unicode",
                        )
                    })?;
                    options.url = format!("jdbc:sqlite:{}", java_windows_path(absolute)?);
                }
            }
            options
        };
        let mut command = Command::new(&java_executable);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // The GUI must not open a console for every Java worker. IPC handles
            // remain explicitly redirected below; no console is needed for cancel.
            command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
            // Java 17 decodes argv using the Windows ANSI code page. The OS
            // receives this working directory through CreateProcessW instead.
            if worker_cwd_needed {
                command.current_dir(std::path::Path::new(&worker_jar).parent().unwrap());
            }
        }
        command
            .arg(format!("-Xmx{}m", runtime.max_heap_mb))
            .arg("-Djava.awt.headless=true")
            .arg("-jar");
        #[cfg(windows)]
        command.arg(worker_argument);
        #[cfg(not(windows))]
        command.arg(worker_jar);
        command.arg(runtime.max_frame_bytes.to_string());
        // Inherited environment may contain test or application credentials.
        command.env_clear();
        for key in [
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "HOME",
            "USERPROFILE",
            "LANG",
            "LC_ALL",
        ] {
            if let Some(value) = std::env::var_os(key) {
                command.env(key, value);
            }
        }
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = command.spawn().map_err(|_| {
            Error::new(
                ErrorKind::WorkerExited,
                "cannot launch configured Java worker",
            )
        })?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (writer_tx, writer_rx) = mpsc::sync_channel::<Vec<u8>>(4);
        let mut secrets: Vec<String> = options
            .properties
            .values()
            .filter(|s| !s.is_empty())
            .cloned()
            .collect();
        secrets.push(options.url.clone());
        secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
        let shared = Arc::new(Shared {
            child: Mutex::new(child),
            writer: Mutex::new(Some(writer_tx)),
            pending: Mutex::new(HashMap::new()),
            state: Mutex::new(SessionState {
                connection: ConnectionState::Ready,
                transaction: TransactionState::Unknown,
            }),
            next: AtomicU64::new(1),
            active: AtomicU64::new(0),
            max_frame: runtime.max_frame_bytes,
            timeout: runtime.request_timeout,
            shutdown_timeout: runtime.shutdown_timeout,
            secrets,
        });
        let weak = Arc::downgrade(&shared);
        thread::spawn(move || {
            while let Ok(payload) = writer_rx.recv() {
                if stdin
                    .write_all(&(payload.len() as u32).to_be_bytes())
                    .and_then(|_| stdin.write_all(&payload))
                    .and_then(|_| stdin.flush())
                    .is_err()
                {
                    if let Some(shared) = weak.upgrade() {
                        let _ = shared.force_close();
                    }
                    break;
                }
            }
        });
        let (hello_tx, hello_rx) = mpsc::sync_channel(1);
        let reader = Arc::clone(&shared);
        thread::spawn(move || {
            let mut first = true;
            loop {
                let response = read_frame(&mut stdout, reader.max_frame);
                match response {
                    Ok(value) if first => {
                        first = false;
                        if hello_tx.send(Ok(value)).is_err() {
                            break;
                        }
                    }
                    Ok(value) => {
                        let id = value.get("id").and_then(Json::as_str).map(str::to_owned);
                        if value.get("version").and_then(Json::as_u64) != Some(1) || id.is_none() {
                            let _ = reader.force_close();
                            break;
                        }
                        if let Some(state) = value
                            .get("session_state")
                            .and_then(|v| serde_json::from_value::<SessionState>(v.clone()).ok())
                        {
                            let mut current = reader.state.lock().unwrap();
                            if current.connection != ConnectionState::Broken {
                                *current = state;
                            }
                        } else {
                            let _ = reader.force_close();
                            break;
                        }
                        let tx = reader.pending.lock().unwrap().remove(id.as_ref().unwrap());
                        if let Some(tx) = tx {
                            let _ = tx.send(Ok(value));
                        } else {
                            let _ = reader.force_close();
                            break;
                        }
                    }
                    Err(error) => {
                        if first {
                            let _ = hello_tx.send(Err(Error::new(
                                if error.kind() == std::io::ErrorKind::InvalidData {
                                    ErrorKind::Protocol
                                } else {
                                    ErrorKind::WorkerExited
                                },
                                "worker exited or sent an invalid startup handshake",
                            )));
                        }
                        let _ = reader.force_close();
                        break;
                    }
                }
            }
        });
        let hello = match hello_rx.recv_timeout(runtime.startup_timeout) {
            Ok(Ok(v)) => v,
            Ok(Err(error)) => {
                let _ = shared.force_close();
                return Err(shared.failure(error.kind, &error.message, true));
            }
            Err(error) => {
                let _ = shared.force_close();
                let (kind, message) = match error {
                    mpsc::RecvTimeoutError::Timeout => (
                        ErrorKind::Timeout,
                        "Java worker handshake deadline exceeded",
                    ),
                    mpsc::RecvTimeoutError::Disconnected => (
                        ErrorKind::WorkerExited,
                        "Java worker exited before its startup handshake",
                    ),
                };
                return Err(shared.failure(kind, message, true));
            }
        };
        if hello.get("version").and_then(Json::as_u64) != Some(1)
            || hello.get("kind").and_then(Json::as_str) != Some("hello")
            || hello.get("max_frame_bytes").and_then(Json::as_u64)
                != Some(runtime.max_frame_bytes as u64)
        {
            let _ = shared.force_close();
            return Err(shared.failure(
                ErrorKind::Protocol,
                "unsupported JDBC worker protocol",
                true,
            ));
        }
        let dialect = SqlDialect::from_jdbc_url(&options.url);
        let mut session = Self {
            shared,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
            capabilities: Capabilities::default(),
            streaming_eligible: false,
            active_result: None,
            active_call: None,
            call_results: HashMap::new(),
            max_frame: runtime.max_frame_bytes,
            dialect,
        };
        let response = match session.shared.request(
            "connect",
            json!({"driver_jars":jars,"driver_class":driver.class_name,"url":options.url,"properties":options.properties,"connect_timeout_ms":duration_ms(options.connect_timeout)?}),
            options.connect_timeout,
        ) {
            Ok(response) => response,
            Err(mut error) => {
                // No Session escapes a failed connect. Reflect the actual supervisor
                // teardown even when the driver uses a non-08 SQLState for TLS errors.
                let _ = session.shared.force_close();
                error.session_state = session.state();
                return Err(error);
            }
        };
        session.capabilities =
            serde_json::from_value(response.get("capabilities").cloned().unwrap_or(json!({})))
                .map_err(|_| {
                    let _ = session.shared.force_close();
                    session.shared.failure(
                        ErrorKind::Protocol,
                        "invalid connection capabilities",
                        false,
                    )
                })?;
        session.streaming_eligible = response
            .get("streaming_eligible")
            .and_then(Json::as_bool)
            .unwrap_or(false);
        Ok(session)
    }
    fn options(&self, options: &ExecuteOptions) -> Result<Json> {
        if options.page_rows == 0
            || options.page_rows > 1000
            || options.row_limit == 0
            || options.row_limit > i32::MAX as u64 - 1
            || options.fetch_size == 0
            || options.fetch_size > 10_000
            || options.max_cell_bytes == 0
            || options.max_cell_bytes > options.max_page_bytes
            || options.max_page_bytes > self.max_frame.saturating_sub(4096)
            || options.query_timeout > Duration::from_secs(86400)
        {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "invalid page, cell, row or frame budget",
                true,
            ));
        }
        Ok(
            json!({"page_rows":options.page_rows,"row_limit":options.row_limit,"fetch_size":options.fetch_size,"query_timeout_ms":duration_ms(options.query_timeout)?,"max_cell_bytes":options.max_cell_bytes,"max_page_bytes":options.max_page_bytes}),
        )
    }
    /// Connect and verify the requested mode before returning an executable session.
    pub fn connect_with_mode(
        runtime: RuntimeConfig,
        driver: DriverConfig,
        options: ConnectOptions,
        mode: TransactionMode,
    ) -> Result<Self> {
        let mut session = Self::connect(runtime, driver, options)?;
        let configured = (|| -> Result<()> {
            let transaction_support = if mode == TransactionMode::ManualWhenSupported
                && session.capabilities.transactions == Support::Unknown
            {
                let response = session.shared.request(
                    "transaction_support",
                    json!({}),
                    session.shared.timeout,
                )?;
                serde_json::from_value(response["transactions"].clone()).map_err(|_| {
                    session.shared.failure(
                        ErrorKind::Protocol,
                        "invalid transaction capability probe",
                        false,
                    )
                })?
            } else {
                session.capabilities.transactions
            };
            let auto = match mode {
                TransactionMode::AutoCommit => true,
                TransactionMode::Manual => false,
                TransactionMode::ManualWhenSupported => match transaction_support {
                    Support::Supported => false,
                    Support::Unsupported => true,
                    Support::Unknown => {
                        return Err(session.shared.failure(
                            ErrorKind::Unsupported,
                            "transaction support is unknown; requested mode cannot be verified",
                            true,
                        ));
                    }
                },
            };
            session.set_auto_commit(auto)?;
            let expected = if auto {
                TransactionState::AutoCommit
            } else {
                TransactionState::ManualIdle
            };
            if session.state().transaction != expected {
                return Err(session.shared.failure(
                    ErrorKind::UnknownOutcome,
                    "initial transaction mode could not be verified",
                    false,
                ));
            }
            Ok(())
        })();
        if let Err(mut error) = configured {
            let _ = session.shared.force_close();
            error.session_state = session.state();
            return Err(error);
        }
        Ok(session)
    }
    /// Driver-reported capability, not a claim of version-specific test coverage.
    pub fn worksheet_capabilities(&mut self) -> Result<WorksheetCapabilities> {
        let response =
            self.shared
                .request("worksheet_capabilities", json!({}), self.shared.timeout)?;
        serde_json::from_value(response).map_err(|_| {
            self.shared
                .failure(ErrorKind::Protocol, "invalid worksheet capabilities", false)
        })
    }
    /// Atomically apply typed updates within this manual transaction, without committing.
    /// A conflict is returned only after successful rollback to the internal savepoint.
    pub fn apply_updates(
        &mut self,
        updates: &[TypedUpdate],
        options: ExecuteOptions,
    ) -> Result<ApplyOutcome> {
        if self.active_result.is_some() || self.active_call.is_some() {
            return Err(self.shared.failure(
                ErrorKind::Busy,
                "close active results before Apply",
                true,
            ));
        }
        if !matches!(
            self.state().transaction,
            TransactionState::ManualIdle | TransactionState::ManualActive
        ) {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "Apply requires a healthy manual transaction",
                true,
            ));
        }
        if updates.is_empty() || updates.len() > 1000 {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "Apply requires 1..1000 updates",
                true,
            ));
        }
        let mut counter = BudgetWriter::new(self.max_frame.saturating_sub(4096), false);
        serde_json::to_writer(&mut counter, updates).map_err(|_| {
            self.shared.failure(
                ErrorKind::InvalidArgument,
                "Apply exceeds request budget",
                true,
            )
        })?;
        for update in updates {
            validate_update(&update.sql, self.dialect)?;
            for (i, p) in update.parameters.iter().enumerate() {
                if p.index != i as u32 + 1 {
                    return Err(self.shared.failure(
                        ErrorKind::InvalidArgument,
                        "parameters must be contiguous and 1-based",
                        true,
                    ));
                }
            }
        }
        let mut body = self.options(&options)?;
        body["updates"] = serde_json::to_value(updates).map_err(|_| {
            self.shared
                .failure(ErrorKind::InvalidArgument, "invalid Apply values", true)
        })?;
        let budget = query_request_budget(self.dialect, self.shared.timeout, options.query_timeout);
        let response = self.shared.request("apply", body, budget)?;
        serde_json::from_value(response).map_err(|_| {
            self.shared
                .failure(ErrorKind::Protocol, "invalid Apply outcome", false)
        })
    }
    /// Execute one explicitly described Oracle routine. Always close the returned call,
    /// including calls containing only scalars, NULL cursors, or exhausted cursors.
    pub fn call(&mut self, request: &CallRequest, options: ExecuteOptions) -> Result<CallResult> {
        if self.active_result.is_some() || self.active_call.is_some() {
            return Err(self.shared.failure(
                ErrorKind::Busy,
                "close active results before calling",
                true,
            ));
        }
        if self.dialect != SqlDialect::Oracle {
            return Err(self.shared.failure(
                ErrorKind::Unsupported,
                "callable OUT support is Oracle-only",
                true,
            ));
        }
        if request.name.is_empty()
            || request.name.len() > 3
            || request
                .name
                .iter()
                .any(|n| n.is_empty() || n.len() > 128 || n.chars().any(char::is_control))
            || request.parameters.len() > 64
            || (request.has_return && request.parameters.is_empty())
        {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "invalid callable identifiers or parameter count",
                true,
            ));
        }
        for (i, p) in request.parameters.iter().enumerate() {
            if p.index != i as u32 + 1
                || (request.has_return && i == 0 && p.direction != ParameterMode::Out)
                || (p.direction != ParameterMode::Out && p.value.is_none())
                || (p.sql_type == 2012 && p.direction != ParameterMode::Out)
            {
                return Err(self.shared.failure(
                    ErrorKind::InvalidArgument,
                    "invalid call parameter index, direction or input",
                    true,
                ));
            }
            if p.direction != ParameterMode::In
                && !matches!(
                    p.sql_type,
                    2012 | 2 | 3 | -5 | 4 | 5 | -6 | 16 | -7 | 12 | -9 | 1 | -15 | -3 | -2
                )
            {
                return Err(self.shared.failure(
                    ErrorKind::Unsupported,
                    "unsupported OUT scalar JDBC type",
                    true,
                ));
            }
        }
        let mut counter = BudgetWriter::new(self.max_frame.saturating_sub(4096), false);
        serde_json::to_writer(&mut counter, request).map_err(|_| {
            self.shared.failure(
                ErrorKind::InvalidArgument,
                "call exceeds request budget",
                true,
            )
        })?;
        let mut body = self.options(&options)?;
        body["request"] = serde_json::to_value(request).map_err(|_| {
            self.shared
                .failure(ErrorKind::InvalidArgument, "invalid call request", true)
        })?;
        let response = self.shared.request(
            "call",
            body,
            query_request_budget(self.dialect, self.shared.timeout, options.query_timeout),
        )?;
        let mut decoded = (|| -> Result<CallResult> {
            let protocol = || {
                self.shared
                    .failure(ErrorKind::Protocol, "invalid call response", false)
            };
            let token = response["call_id"]
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|n| *n > 0)
                .ok_or_else(protocol)?;
            let call_id = CallId {
                generation: self.generation,
                token,
            };
            let wire = response["outputs"].as_array().ok_or_else(protocol)?;
            let expected: Vec<_> = request
                .parameters
                .iter()
                .filter(|p| p.direction != ParameterMode::In)
                .collect();
            if wire.len() != expected.len() {
                return Err(protocol());
            }
            let mut outputs = Vec::new();
            let mut results = HashMap::new();
            for (entry, parameter) in wire.iter().zip(expected) {
                if entry["index"].as_u64() != Some(parameter.index as u64) {
                    return Err(protocol());
                }
                let value = match entry["kind"].as_str() {
                    Some("scalar") if parameter.sql_type != 2012 => {
                        let v: Value = serde_json::from_value(entry["value"].clone())
                            .map_err(|_| protocol())?;
                        if value_bytes(&v) > options.max_cell_bytes {
                            return Err(protocol());
                        }
                        CallValue::Scalar(v)
                    }
                    Some("null_cursor") if parameter.sql_type == 2012 => CallValue::NullCursor,
                    Some("cursor") if parameter.sql_type == 2012 => {
                        let token = entry["result_id"]
                            .as_str()
                            .and_then(|s| s.parse::<u64>().ok())
                            .filter(|n| *n > 0)
                            .ok_or_else(protocol)?;
                        let columns: Vec<Column> = serde_json::from_value(entry["columns"].clone())
                            .map_err(|_| protocol())?;
                        if columns.is_empty()
                            || columns.len() > 4096
                            || columns
                                .iter()
                                .enumerate()
                                .any(|(i, c)| c.ordinal != i as u32 + 1)
                        {
                            return Err(protocol());
                        }
                        let result_id = ResultId {
                            generation: self.generation,
                            token,
                        };
                        if results
                            .insert(
                                token,
                                ActiveResult {
                                    id: result_id,
                                    page_rows: options.page_rows,
                                    columns: columns.len(),
                                    rows_read: 0,
                                    row_limit: options.row_limit,
                                    max_page_bytes: options.max_page_bytes,
                                    max_cell_bytes: options.max_cell_bytes,
                                    query_timeout: options.query_timeout,
                                },
                            )
                            .is_some()
                        {
                            return Err(protocol());
                        }
                        CallValue::Cursor { result_id, columns }
                    }
                    _ => return Err(protocol()),
                };
                outputs.push(CallOutput {
                    index: parameter.index,
                    value,
                });
            }
            let mut counter = BudgetWriter::new(options.max_page_bytes, false);
            serde_json::to_writer(&mut counter, wire).map_err(|_| protocol())?;
            self.active_call = Some(call_id);
            self.call_results = results;
            Ok(CallResult { call_id, outputs })
        })();
        if let Err(error) = &mut decoded {
            let _ = self.shared.force_close();
            error.session_state = self.state();
        }
        decoded
    }
    fn call_request(&mut self, op: &str, body: Json, timeout: Duration) -> Result<Json> {
        let response = self.shared.request(op, body, timeout);
        if let Err(error) = &response {
            // A dispatched call failure closes the whole producer in the worker.
            // A local queue rejection did not dispatch and must retain its handles.
            if (error.operation_id.is_some() && error.kind != ErrorKind::Busy)
                || matches!(
                    self.state().connection,
                    ConnectionState::Broken | ConnectionState::Closed
                )
            {
                self.active_call = None;
                self.call_results.clear();
            }
        }
        response
    }
    pub fn fetch_call(&mut self, result: ResultId, page_rows: u32) -> Result<Page> {
        let mut active = self
            .call_results
            .get(&result.token)
            .copied()
            .filter(|r| r.id == result)
            .ok_or_else(|| {
                self.shared.failure(
                    ErrorKind::InvalidArgument,
                    "foreign, closed or exhausted call result",
                    true,
                )
            })?;
        if page_rows == 0 || page_rows > active.page_rows {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "invalid call page size",
                true,
            ));
        }
        let response = self.call_request(
            "call_fetch",
            json!({"result_id":result.token.to_string(),"page_rows":page_rows}),
            query_request_budget(self.dialect, self.shared.timeout, active.query_timeout),
        );
        let response = response?;
        let mut decoded = (|| -> Result<Page> {
            let page: Page = serde_json::from_value(response).map_err(|_| {
                self.shared
                    .failure(ErrorKind::Protocol, "invalid call page", false)
            })?;
            self.validate_page(&page, &active, page_rows)?;
            active.rows_read = page.rows_read;
            if page.has_more {
                self.call_results.insert(result.token, active);
            } else {
                self.call_results.remove(&result.token);
            }
            Ok(page)
        })();
        if let Err(error) = &mut decoded {
            let _ = self.shared.force_close();
            self.active_call = None;
            self.call_results.clear();
            error.session_state = self.state();
        }
        decoded
    }
    pub fn close_call_cursor(&mut self, result: ResultId) -> Result<()> {
        if !self
            .call_results
            .get(&result.token)
            .is_some_and(|r| r.id == result)
        {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "foreign, closed or exhausted call result",
                true,
            ));
        }
        self.call_request(
            "call_cursor_close",
            json!({"result_id":result.token.to_string()}),
            self.shared.timeout,
        )?;
        self.call_results.remove(&result.token);
        Ok(())
    }
    pub fn close_call(&mut self, call: CallId) -> Result<()> {
        if self.active_call != Some(call) {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "foreign or stale call",
                true,
            ));
        }
        self.call_request(
            "call_close",
            json!({"call_id":call.token.to_string()}),
            self.shared.timeout,
        )?;
        self.active_call = None;
        self.call_results.clear();
        Ok(())
    }
    pub fn execute(
        &mut self,
        sql: &str,
        parameters: &[Parameter],
        options: ExecuteOptions,
    ) -> Result<QueryResult> {
        if sql.len() > self.max_frame || parameters.len() > 65_535 {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "SQL or parameter count exceeds request budget",
                true,
            ));
        }
        for parameter in parameters {
            if value_bytes(&parameter.value) > self.max_frame
                || parameter
                    .type_name
                    .as_ref()
                    .is_some_and(|s| s.len() > self.max_frame)
            {
                return Err(self.shared.failure(
                    ErrorKind::InvalidArgument,
                    "parameter exceeds request budget",
                    true,
                ));
            }
        }
        let mut counter = BudgetWriter::new(self.max_frame.saturating_sub(4096), false);
        serde_json::to_writer(&mut counter, &(sql, parameters)).map_err(|_| {
            self.shared.failure(
                ErrorKind::InvalidArgument,
                "SQL and parameters exceed request budget",
                true,
            )
        })?;
        let implicit_commit_possible =
            validate_effect(sql, self.dialect).map_err(|mut error| {
                error.session_state = self.state();
                error
            })?;
        if self.active_result.is_some() || self.active_call.is_some() {
            return Err(self.shared.failure(
                ErrorKind::Busy,
                "close the active result before executing another operation",
                true,
            ));
        }
        for (i, p) in parameters.iter().enumerate() {
            if p.index != i as u32 + 1 {
                return Err(self.shared.failure(
                    ErrorKind::InvalidArgument,
                    "parameters must be contiguous and 1-based",
                    true,
                ));
            }
        }
        let mut body = self.options(&options)?;
        body["implicit_commit_possible"] = json!(implicit_commit_possible);
        body["sql"] = json!(sql);
        body["parameters"] = serde_json::to_value(parameters).map_err(|_| {
            self.shared
                .failure(ErrorKind::InvalidArgument, "invalid parameters", true)
        })?;
        let budget = query_request_budget(self.dialect, self.shared.timeout, options.query_timeout);
        let response = self.shared.request("execute", body, budget)?;
        self.query_result(response, &options)
    }
    fn query_result(&mut self, response: Json, options: &ExecuteOptions) -> Result<QueryResult> {
        match response.get("kind").and_then(Json::as_str) {
            Some("update") => Ok(QueryResult::Update {
                affected: response.get("affected").and_then(Json::as_u64),
            }),
            Some("rows") => {
                let token = response
                    .get("result_id")
                    .and_then(Json::as_str)
                    .and_then(|s| s.parse::<u64>().ok())
                    .ok_or_else(|| {
                        self.shared
                            .failure(ErrorKind::Protocol, "invalid result ID", false)
                    })?;
                let result_id = ResultId {
                    generation: self.generation,
                    token,
                };
                let columns: Vec<Column> = serde_json::from_value(response["columns"].clone())
                    .map_err(|_| {
                        self.shared
                            .failure(ErrorKind::Protocol, "invalid column metadata", false)
                    })?;
                let page: Page =
                    serde_json::from_value(response["page"].clone()).map_err(|_| {
                        self.shared
                            .failure(ErrorKind::Protocol, "invalid result page", false)
                    })?;
                if columns.is_empty()
                    || columns.len() > 4096
                    || columns
                        .iter()
                        .enumerate()
                        .any(|(i, c)| c.ordinal != i as u32 + 1)
                {
                    return Err(self.shared.failure(
                        ErrorKind::Protocol,
                        "invalid column ordinals or count",
                        false,
                    ));
                }
                let mut active = ActiveResult {
                    id: result_id,
                    page_rows: options.page_rows,
                    columns: columns.len(),
                    rows_read: 0,
                    row_limit: options.row_limit,
                    max_page_bytes: options.max_page_bytes,
                    max_cell_bytes: options.max_cell_bytes,
                    query_timeout: options.query_timeout,
                };
                self.validate_page(&page, &active, options.page_rows)?;
                active.rows_read = page.rows_read;
                if page.has_more {
                    self.active_result = Some(active);
                }
                Ok(QueryResult::Rows {
                    result_id,
                    columns,
                    page,
                })
            }
            _ => Err(self
                .shared
                .failure(ErrorKind::Protocol, "unknown query result kind", false)),
        }
    }
    pub fn fetch(&mut self, result: ResultId, page_rows: u32) -> Result<Page> {
        if result.generation != self.generation || self.active_result.map(|r| r.id) != Some(result)
        {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "result does not belong to this active session",
                true,
            ));
        }
        if page_rows == 0 || page_rows > self.active_result.unwrap().page_rows {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "fetch page exceeds initial page row budget",
                true,
            ));
        }
        let response = self.shared.request(
            "fetch",
            json!({"result_id":result.token.to_string(),"page_rows":page_rows}),
            query_request_budget(
                self.dialect,
                self.shared.timeout,
                self.active_result.unwrap().query_timeout,
            ),
        );
        match response {
            Ok(response) => {
                let page: Page = serde_json::from_value(response).map_err(|_| {
                    self.shared
                        .failure(ErrorKind::Protocol, "invalid fetched page", false)
                })?;
                let mut active = self.active_result.unwrap();
                self.validate_page(&page, &active, page_rows)?;
                active.rows_read = page.rows_read;
                self.active_result = if page.has_more { Some(active) } else { None };
                Ok(page)
            }
            Err(error) => {
                self.active_result = None;
                Err(error)
            }
        }
    }
    fn validate_page(&self, page: &Page, active: &ActiveResult, page_rows: u32) -> Result<()> {
        let mut counter = BudgetWriter::new(active.max_page_bytes, false);
        let bad_size = serde_json::to_writer(&mut counter, &page.rows).is_err();
        if bad_size
            || page.rows.len() > page_rows as usize
            || page.rows.iter().any(|row| {
                row.len() != active.columns
                    || row.iter().any(|v| value_bytes(v) > active.max_cell_bytes)
            })
            || active.rows_read.checked_add(page.rows.len() as u64) != Some(page.rows_read)
            || page.rows_read > active.row_limit
            || (page.has_more && (page.rows.is_empty() || page.rows_read >= active.row_limit))
            || (page.limit_reached && (page.has_more || page.rows_read != active.row_limit))
        {
            return Err(self.shared.failure(
                ErrorKind::Protocol,
                "result page violates row, byte, progress or limit contract",
                false,
            ));
        }
        Ok(())
    }
    pub fn close_result(&mut self, result: ResultId) -> Result<()> {
        if result.generation != self.generation {
            return Err(self.shared.failure(
                ErrorKind::InvalidArgument,
                "foreign result handle",
                true,
            ));
        }
        if let Some(active) = self.active_result {
            if active.id != result {
                return Err(self.shared.failure(
                    ErrorKind::InvalidArgument,
                    "stale result handle",
                    true,
                ));
            }
            self.shared.request(
                "close_result",
                json!({"result_id":result.token.to_string()}),
                self.shared.timeout,
            )?;
            self.active_result = None;
        }
        Ok(())
    }
    pub fn metadata(
        &mut self,
        request: MetadataRequest,
        options: ExecuteOptions,
    ) -> Result<QueryResult> {
        if self.active_result.is_some() || self.active_call.is_some() {
            return Err(self.shared.failure(
                ErrorKind::Busy,
                "close the active result before metadata",
                true,
            ));
        }
        let mut body = self.options(&options)?;
        body["request"] = serde_json::to_value(request).unwrap();
        // Metadata may block before a driver exposes its Statement. A requested budget
        // is therefore a supervisor deadline, with forced close and unknown outcome.
        let timeout = if options.query_timeout.is_zero() {
            self.shared.timeout
        } else {
            self.shared.timeout.min(options.query_timeout)
        };
        let response = self.shared.request("metadata", body, timeout)?;
        self.query_result(response, &options)
    }
    fn transaction(&mut self, op: &str, body: Json) -> Result<()> {
        if self.active_result.is_some() || self.active_call.is_some() {
            return Err(self.shared.failure(
                ErrorKind::Busy,
                "close the active result before changing transaction state",
                true,
            ));
        }
        self.shared.request(op, body, self.shared.timeout)?;
        Ok(())
    }
    pub fn set_auto_commit(&mut self, enabled: bool) -> Result<()> {
        if !enabled && self.capabilities.transactions == Support::Unsupported {
            let mut error = Error::new(
                ErrorKind::Unsupported,
                "This driver does not support manual transactions",
            );
            error.session_state = self.state();
            return Err(error);
        }
        self.transaction("set_auto_commit", json!({"enabled":enabled}))?;
        self.capabilities.streaming = if !enabled && self.streaming_eligible {
            Support::Supported
        } else {
            Support::Unknown
        };
        Ok(())
    }
    pub fn commit(&mut self) -> Result<()> {
        self.transaction("commit", json!({}))
    }
    pub fn rollback(&mut self) -> Result<()> {
        self.transaction("rollback", json!({}))
    }
    pub fn dialect(&self) -> SqlDialect {
        self.dialect
    }
    pub fn capabilities(&self) -> &Capabilities {
        &self.capabilities
    }
    pub fn state(&self) -> SessionState {
        *self.shared.state.lock().unwrap()
    }
    pub fn cancellation_handle(&self) -> CancelHandle {
        CancelHandle {
            shared: Arc::clone(&self.shared),
        }
    }
    pub fn close(&mut self, policy: ClosePolicy) -> Result<()> {
        if self.state().connection == ConnectionState::Closed {
            return Ok(());
        }
        if self.state().connection == ConnectionState::Broken {
            return self.shared.force_close();
        }
        if let Err(mut error)=self.shared.request("close",json!({"policy":match policy{ClosePolicy::RollbackPending=>"rollback_pending",ClosePolicy::RejectIfPending=>"reject_if_pending"}}),self.shared.shutdown_timeout) {
            if self.state().connection==ConnectionState::Broken {
                let _=self.shared.force_close();error.session_state=self.state();
            }
            return Err(error);
        }
        self.active_result = None;
        self.active_call = None;
        self.call_results.clear();
        self.shared.force_close()
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        if self.state().connection == ConnectionState::Ready {
            if self.close(ClosePolicy::RollbackPending).is_err() {
                let _ = self.shared.force_close();
            }
        } else {
            let _ = self.shared.force_close();
        }
    }
}
fn value_bytes(value: &Value) -> usize {
    match value {
        Value::Text(s)
        | Value::Decimal(s)
        | Value::Date(s)
        | Value::Time(s)
        | Value::Timestamp(s)
        | Value::TimestampTz(s) => s.len(),
        Value::Bytes(bytes) => bytes.len(),
        _ => 0,
    }
}
struct BudgetWriter {
    bytes: Vec<u8>,
    written: usize,
    limit: usize,
    retain: bool,
}
impl BudgetWriter {
    fn new(limit: usize, retain: bool) -> Self {
        Self {
            bytes: Vec::new(),
            written: 0,
            limit,
            retain,
        }
    }
}
impl Write for BudgetWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let size = self
            .written
            .checked_add(bytes.len())
            .filter(|n| *n <= self.limit)
            .ok_or_else(|| std::io::Error::other("JSON byte budget exceeded"))?;
        if self.retain {
            self.bytes.extend_from_slice(bytes);
        }
        self.written = size;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
fn duration_ms(duration: Duration) -> Result<u64> {
    u64::try_from(duration.as_millis())
        .map_err(|_| Error::new(ErrorKind::InvalidArgument, "timeout too large"))
}
fn truncated_frame(error: std::io::Error) -> std::io::Error {
    if error.kind() == std::io::ErrorKind::UnexpectedEof {
        std::io::Error::new(std::io::ErrorKind::InvalidData, "truncated worker frame")
    } else {
        error
    }
}
fn read_frame(reader: &mut impl Read, max: usize) -> std::io::Result<Json> {
    let mut header = [0u8; 4];
    reader.read_exact(&mut header[..1])?;
    reader
        .read_exact(&mut header[1..])
        .map_err(truncated_frame)?;
    let length = u32::from_be_bytes(header) as usize;
    if length == 0 || length > max {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid frame length",
        ));
    }
    let mut payload = vec![0; length];
    reader.read_exact(&mut payload).map_err(truncated_frame)?;
    crate::protocol::decode(&payload)
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid JSON frame"))
}
pub fn validate_single_statement(sql: &str) -> Result<()> {
    validate_statement(sql, SqlDialect::PostgreSql)
}
pub fn validate_statement(sql: &str, selected: SqlDialect) -> Result<()> {
    validate_effect(sql, selected).map(|_| ())
}
fn validate_effect(sql: &str, selected: SqlDialect) -> Result<bool> {
    validate_sql(sql, selected, false)
}
fn validate_update(sql: &str, selected: SqlDialect) -> Result<bool> {
    validate_sql(sql, selected, true)
}
fn validate_sql(sql: &str, selected: SqlDialect, update_only: bool) -> Result<bool> {
    use sqlparser::ast::Statement;
    if sql.len() > 8 * 1024 * 1024 {
        return Err(Error::new(
            ErrorKind::InvalidArgument,
            "SQL exceeds parser byte limit",
        ));
    }
    use sqlparser::tokenizer::{Token, Tokenizer};
    let dialect: Box<dyn sqlparser::dialect::Dialect> = match selected {
        SqlDialect::PostgreSql => Box::new(sqlparser::dialect::PostgreSqlDialect {}),
        SqlDialect::SQLite => Box::new(sqlparser::dialect::SQLiteDialect {}),
        SqlDialect::Oracle => Box::new(sqlparser::dialect::OracleDialect {}),
        SqlDialect::Generic => Box::new(sqlparser::dialect::GenericDialect {}),
    };
    let tokens = Tokenizer::new(dialect.as_ref(), sql)
        .tokenize()
        .map_err(|_| Error::new(ErrorKind::UnsupportedSqlSyntax, "SQL tokenization failed"))?;
    // JDBC uses ? binds and ?? to escape PostgreSQL question-mark operators.
    // Adapt validation tokens only; execute original SQL verbatim.
    let mut adapted = Vec::with_capacity(tokens.len());
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        if selected == SqlDialect::PostgreSql && token == Token::Question {
            if matches!(
                tokens.peek(),
                Some(Token::Question | Token::QuestionAnd | Token::QuestionPipe)
            ) {
                adapted.push(tokens.next().unwrap());
            } else {
                adapted.push(Token::Placeholder("?".into()));
            }
        } else {
            adapted.push(token);
        }
    }
    let statements = sqlparser::parser::Parser::new(dialect.as_ref())
        .with_tokens(adapted)
        .with_recursion_limit(64)
        .parse_statements()
        .map_err(|_| {
            Error::new(
                ErrorKind::UnsupportedSqlSyntax,
                "SQL is not supported by the selected dialect parser",
            )
        })?;
    if statements.len() != 1 {
        return Err(Error::new(
            ErrorKind::InvalidArgument,
            "exactly one SQL statement is required",
        ));
    }
    if update_only && !matches!(&statements[0], Statement::Update { .. }) {
        return Err(Error::new(
            ErrorKind::InvalidArgument,
            "Apply accepts exactly one UPDATE per item",
        ));
    }
    if matches!(
        &statements[0],
        Statement::Call(_)
            | Statement::Copy { .. }
            | Statement::StartTransaction { .. }
            | Statement::Commit { .. }
            | Statement::Rollback { .. }
            | Statement::Set(sqlparser::ast::Set::SetTransaction { .. })
    ) {
        return Err(Error::new(
            ErrorKind::Unsupported,
            "use transaction APIs; CALL and COPY are not supported",
        ));
    }
    Ok(selected == SqlDialect::Oracle
        && !matches!(
            &statements[0],
            Statement::Query(_)
                | Statement::Insert(_)
                | Statement::Update { .. }
                | Statement::Delete(_)
                | Statement::Merge { .. }
        ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn windows_java_path_boundary() {
        assert_eq!(
            java_windows_path(r"\\?\C:\한글 folder\driver.jar").unwrap(),
            r"C:\한글 folder\driver.jar"
        );
        assert_eq!(
            java_windows_path(r"\\?\UNC\server\share\한글 driver.jar").unwrap(),
            r"\\server\share\한글 driver.jar"
        );
        assert_eq!(
            java_windows_path(r"C:\ordinary.jar").unwrap(),
            r"C:\ordinary.jar"
        );
        assert!(java_windows_path(r"\\?\Volume{device}\driver.jar").is_err());
        assert!(java_windows_path(r"\\?\C:\folder.\driver.jar").is_err());
        let long = format!(r"\\?\C:\{}\driver.jar", "long-folder\\".repeat(30));
        assert!(java_windows_path(&long).unwrap().len() > 260);
    }
    #[test]
    fn oracle_ast_effect_distinguishes_dml_from_uncertain_boundaries() {
        for sql in [
            "SELECT 1 FROM dual",
            "INSERT INTO t VALUES(1)",
            "UPDATE t SET x=1",
            "DELETE FROM t",
        ] {
            assert!(!validate_effect(sql, SqlDialect::Oracle).unwrap());
        }
        for sql in ["CREATE TABLE t(x INT)", "DROP TABLE t", "TRUNCATE TABLE t"] {
            assert!(validate_effect(sql, SqlDialect::Oracle).unwrap());
            assert!(!validate_effect(sql, SqlDialect::PostgreSql).unwrap());
        }
    }
    #[test]
    fn sql_boundary() {
        assert!(validate_single_statement("SELECT ';' /* ; */").is_ok());
        assert!(validate_single_statement("SELECT $$a;b$$").is_ok());
        assert!(validate_single_statement("SELECT 1; SELECT 2").is_err());
        assert!(validate_single_statement("BEGIN").is_err());
        assert!(validate_single_statement("SELECT ?::text, ?::numeric").is_ok());
        assert!(validate_single_statement("SELECT '{}'::jsonb ?? 'key'").is_ok());
    }
    #[test]
    fn dialect_specific_single_statement_validation() {
        for (sql, dialect) in [
            ("SELECT ? FROM dual", SqlDialect::Oracle),
            ("SELECT ?", SqlDialect::SQLite),
            ("SELECT 1", SqlDialect::Generic),
            ("PRAGMA table_info('items')", SqlDialect::SQLite),
        ] {
            assert!(
                validate_statement(sql, dialect).is_ok(),
                "{dialect:?}: {sql}"
            );
            assert!(validate_statement(&format!("{sql}; SELECT 2"), dialect).is_err());
        }
    }
    #[test]
    fn invalid_frame() {
        assert!(read_frame(&mut &[0, 0, 0, 0][..], 10).is_err());
        assert!(read_frame(&mut &[0, 0, 0, 11][..], 10).is_err());
        assert!(read_frame(&mut &[0, 0, 0, 1, 0xff][..], 10).is_err());
    }
    #[test]
    fn lossless_codec() {
        let values = [
            Value::Int64(i64::MAX),
            Value::Decimal("123456789012345678901234567890.12300".into()),
            Value::Null,
            Value::Bytes(vec![0, 255]),
            Value::Text("한글😀".into()),
        ];
        for value in values {
            let bytes = serde_json::to_vec(&value).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), value);
        }
    }
    #[test]
    fn oracle_grace_is_bounded_without_changing_other_dialects() {
        let budget = |dialect, request, query| {
            query_request_budget(
                dialect,
                Duration::from_secs(request),
                Duration::from_secs(query),
            )
        };
        assert_eq!(budget(SqlDialect::Oracle, 60, 1), Duration::from_secs(3));
        assert_eq!(budget(SqlDialect::Oracle, 2, 1), Duration::from_secs(2));
        assert_eq!(budget(SqlDialect::Oracle, 60, 0), Duration::from_secs(60));
        assert_eq!(budget(SqlDialect::Oracle, 60, 30), Duration::from_secs(32));
        assert_eq!(
            query_request_budget(SqlDialect::Oracle, Duration::from_secs(60), Duration::MAX),
            Duration::from_secs(60)
        );
        for dialect in [
            SqlDialect::PostgreSql,
            SqlDialect::SQLite,
            SqlDialect::Generic,
        ] {
            assert_eq!(budget(dialect, 60, 1), Duration::from_secs(60));
        }
    }
}
