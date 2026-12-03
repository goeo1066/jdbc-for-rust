//! Transport-only fault fixtures. These do not count as JDBC support evidence.
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    process::Command,
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
// Compile a native std-only executable once, with no Java/Python/shell dependency.
// The normal RuntimeConfig executable path is used; production API is unchanged.
fn fixture_binary() -> &'static PathBuf {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("jdbc-native-fixture-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let executable = root.join(format!("fault-worker{}", std::env::consts::EXE_SUFFIX));
        let result = Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()))
            .arg("--edition=2024")
            .arg("--crate-name=jdbc_fault_worker")
            .arg(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fault_worker.rs"))
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "fixture compilation failed: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        executable
    })
}
#[cfg(unix)]
fn assert_process_exited(pid: u32) {
    let status = Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(!status.success(), "fixture worker was not reaped");
}
#[cfg(windows)]
fn assert_process_exited(pid: u32) {
    use std::ffi::c_void;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetLastError() -> u32;
    }
    // A signaled process handle proves termination; an absent PID also proves it.
    // Access denied or an unsignaled process is a failure, never treated as cleanup.
    unsafe {
        let handle = OpenProcess(0x00100000, 0, pid); // SYNCHRONIZE
        if handle.is_null() {
            assert_eq!(GetLastError(), 87, "cannot inspect fixture process");
            return;
        }
        let state = WaitForSingleObject(handle, 0);
        assert_ne!(CloseHandle(handle), 0);
        assert_eq!(state, 0, "fixture process is still alive"); // WAIT_OBJECT_0
    }
}
struct Fixture {
    dir: PathBuf,
    script: PathBuf,
}
impl Fixture {
    fn new(mode: &str) -> Self {
        fixture_binary();
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "jdbc worker fixture 한글-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        let script = dir.join("fixture.mode");
        fs::write(&script, mode).unwrap();
        Self { dir, script }
    }
    fn connect(&self) -> Result<Session> {
        let mode = fs::read_to_string(&self.script).unwrap();
        Session::connect(
            RuntimeConfig {
                java_path: fixture_binary().clone(),
                worker_jar: self.script.clone(),
                startup_timeout: Duration::from_secs(1),
                request_timeout: if mode == "force_close" {
                    Duration::from_secs(10)
                } else if mode.starts_with("oracle_") {
                    Duration::from_secs(5)
                } else {
                    Duration::from_millis(200)
                },
                shutdown_timeout: Duration::from_secs(1),
                ..RuntimeConfig::default()
            },
            DriverConfig {
                jars: vec![self.script.clone()],
                class_name: "Fixture".into(),
            },
            ConnectOptions {
                url: if mode.starts_with("oracle_") {
                    "jdbc:oracle:thin:@fixture/test"
                } else {
                    "jdbc:postgresql://fixture/test"
                }
                .into(),
                properties: BTreeMap::new(),
                connect_timeout: Duration::from_secs(1),
            },
        )
    }
    fn assert_reaped(&self) {
        let pid: u32 = fs::read_to_string(self.script.with_extension("pid"))
            .unwrap()
            .parse()
            .unwrap();
        assert_process_exited(pid);
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
#[test]
fn startup_deadline_and_version_reap_child() {
    for (mode, expected) in [
        ("handshake_hang", ErrorKind::Timeout),
        ("startup_fails", ErrorKind::WorkerExited),
        ("startup_truncated", ErrorKind::Protocol),
        ("startup_malformed", ErrorKind::Protocol),
        ("bad_version", ErrorKind::Protocol),
        ("bad_frame_limit", ErrorKind::Protocol),
    ] {
        let fixture = Fixture::new(mode);
        let start = Instant::now();
        let error = match fixture.connect() {
            Ok(_) => panic!("startup fault unexpectedly connected"),
            Err(error) => error,
        };
        assert_eq!(error.kind, expected, "mode: {mode}");
        assert!(start.elapsed() < Duration::from_secs(3));
        fixture.assert_reaped();
    }
}
#[test]
fn malformed_or_hung_worker_never_leaves_usable_session() {
    for mode in [
        "execute_hang",
        "oversize",
        "duplicate",
        "wrong_id",
        "bad_page",
        "missing_error",
        "malformed_error",
        "bad_status",
    ] {
        let fixture = Fixture::new(mode);
        let mut session = fixture.connect().unwrap();
        let start = Instant::now();
        let error = session
            .execute("SELECT 1", &[], ExecuteOptions::default())
            .unwrap_err();
        assert!(matches!(
            error.kind,
            ErrorKind::Timeout | ErrorKind::Protocol | ErrorKind::WorkerExited
        ));
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(session.state().connection, ConnectionState::Broken);
        drop(session);
        fixture.assert_reaped();
    }
}

#[test]
fn fetch_invariants_break_the_worker_session() {
    for mode in [
        "bad_fetch_width",
        "bad_fetch_count",
        "bad_fetch_progress",
        "bad_fetch_limit",
    ] {
        let fixture = Fixture::new(mode);
        let mut s = fixture.connect().unwrap();
        let id = match s
            .execute(
                "SELECT 1",
                &[],
                ExecuteOptions {
                    page_rows: 1,
                    row_limit: 3,
                    ..ExecuteOptions::default()
                },
            )
            .unwrap()
        {
            QueryResult::Rows { result_id, .. } => result_id,
            _ => panic!("rows expected"),
        };
        assert_eq!(s.fetch(id, 1).unwrap_err().kind, ErrorKind::Protocol);
        assert_eq!(s.state().connection, ConnectionState::Broken);
        drop(s);
        fixture.assert_reaped();
    }
}
#[test]
fn oversized_inputs_and_overflowing_options_do_not_change_state() {
    let fixture = Fixture::new("execute_hang");
    let mut s = fixture.connect().unwrap();
    let options = ExecuteOptions {
        max_page_bytes: usize::MAX,
        ..ExecuteOptions::default()
    };
    assert_eq!(
        s.execute("SELECT 1", &[], options).unwrap_err().kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(s.state().connection, ConnectionState::Ready);
    let sql = " ".repeat(8 * 1024 * 1024 + 1);
    assert_eq!(
        s.execute(&sql, &[], ExecuteOptions::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(s.state().connection, ConnectionState::Ready);
    let parameters = [Parameter {
        index: 1,
        value: Value::Bytes(vec![0; 9 * 1024 * 1024]),
        sql_type: -3,
        scale_or_length: 0,
        type_name: None,
    }];
    assert_eq!(
        s.execute("SELECT ?", &parameters, ExecuteOptions::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(s.state().connection, ConnectionState::Ready);
    s.cancellation_handle().force_close().unwrap();
    fixture.assert_reaped();
}

#[test]
fn force_close_interrupts_inflight_request_and_reaps_child() {
    let fixture = Fixture::new("force_close");
    let mut session = fixture.connect().unwrap();
    let cancel = session.cancellation_handle();
    let thread = std::thread::spawn(move || {
        let result = session.execute("SELECT 1", &[], ExecuteOptions::default());
        (session, result)
    });
    let waiting = Instant::now();
    while !fixture.script.with_extension("request").exists() {
        assert!(
            waiting.elapsed() < Duration::from_secs(3),
            "fixture did not receive execute"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let started = Instant::now();
    cancel.force_close().unwrap();
    let (session, result) = thread.join().unwrap();
    assert!(result.is_err());
    assert_eq!(session.state().connection, ConnectionState::Broken);
    assert!(started.elapsed() < Duration::from_secs(3));
    fixture.assert_reaped();
}

#[cfg(windows)]
#[test]
fn worker_has_no_console_and_retains_ipc() {
    let fixture = Fixture::new("consoleless");
    let mut session = fixture.connect().unwrap();
    assert!(matches!(
        session
            .execute("SELECT 1", &[], ExecuteOptions::default())
            .unwrap(),
        QueryResult::Update { .. }
    ));
    session.cancellation_handle().force_close().unwrap();
    fixture.assert_reaped();
}

#[test]
fn failed_connect_reports_reaped_state_with_original_sql_error() {
    let fixture = Fixture::new("connect_error_ready");
    let error = match fixture.connect() {
        Ok(_) => panic!("failed connect returned a Session"),
        Err(error) => error,
    };
    assert_eq!(error.kind, ErrorKind::Database);
    assert_eq!(error.sql_state.as_deref(), Some("99999"));
    assert_eq!(error.vendor_code, Some(17999));
    assert_eq!(error.session_state.connection, ConnectionState::Broken);
    assert_eq!(error.session_state.transaction, TransactionState::Unknown);
    fixture.assert_reaped();
}

#[test]
fn oracle_execute_fetch_and_late_reply_obey_query_grace() {
    for mode in [
        "oracle_execute_hang",
        "oracle_fetch_hang",
        "oracle_late_reply",
    ] {
        let fixture = Fixture::new(mode);
        let mut s = fixture.connect().unwrap();
        let started = Instant::now();
        let result = s.execute(
            "SELECT 1 FROM dual",
            &[],
            ExecuteOptions {
                query_timeout: Duration::from_millis(1),
                page_rows: 1,
                ..Default::default()
            },
        );
        let error = if mode == "oracle_fetch_hang" {
            let QueryResult::Rows { result_id, .. } = result.unwrap() else {
                panic!("rows expected")
            };
            s.fetch(result_id, 1).unwrap_err()
        } else {
            result.unwrap_err()
        };
        assert_eq!(error.kind, ErrorKind::Timeout);
        assert!(started.elapsed() >= Duration::from_millis(1800));
        assert!(started.elapsed() < Duration::from_millis(4500));
        assert_eq!(s.state().connection, ConnectionState::Broken);
        assert_eq!(s.state().transaction, TransactionState::Unknown);
        assert!(!error.outcome_known);
        fixture.assert_reaped();
    }
}

#[test]
fn invalid_connect_capabilities_are_reaped_before_error_return() {
    let fixture = Fixture::new("connect_caps_invalid");
    let error = match fixture.connect() {
        Ok(_) => panic!("malformed connect capabilities accepted"),
        Err(error) => error,
    };
    assert_eq!(error.kind, ErrorKind::Protocol);
    assert_eq!(error.session_state.connection, ConnectionState::Broken);
    fixture.assert_reaped();
}
