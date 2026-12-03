//! Opt-in Oracle 19c/26ai endpoint suite. Absence of endpoints is not a pass.
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    env,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
fn connect() -> Session {
    connect_overrides(BTreeMap::new()).unwrap()
}
fn connect_overrides(overrides: BTreeMap<String, String>) -> Result<Session> {
    connect_at(env::var("JDBC_TEST_ORACLE_URL").unwrap(), overrides)
}
fn connect_at(url: String, overrides: BTreeMap<String, String>) -> Result<Session> {
    connect_with_budget(url, overrides, Duration::from_secs(60))
}
fn connect_with_budget(
    url: String,
    overrides: BTreeMap<String, String>,
    request_timeout: Duration,
) -> Result<Session> {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        request_timeout,
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_ORACLE_JAR").unwrap().into()],
        class_name: "oracle.jdbc.OracleDriver".into(),
    };
    let mut properties = BTreeMap::from([
        ("user".into(), env::var("JDBC_TEST_ORACLE_USER").unwrap()),
        (
            "password".into(),
            env::var("JDBC_TEST_ORACLE_PASSWORD").unwrap(),
        ),
    ]);
    if let Ok(store) = env::var("JDBC_TEST_ORACLE_TRUSTSTORE") {
        properties.insert("javax.net.ssl.trustStore".into(), store);
        properties.insert("javax.net.ssl.trustStoreType".into(), "PKCS12".into());
        properties.insert(
            "javax.net.ssl.trustStorePassword".into(),
            env::var("JDBC_TEST_ORACLE_TRUST_PASSWORD")
                .expect("private truststore password required"),
        );
        properties.insert("oracle.net.ssl_server_dn_match".into(), "true".into());
        if let Ok(dn) = env::var("JDBC_TEST_ORACLE_SERVER_DN") {
            properties.insert("oracle.net.ssl_server_cert_dn".into(), dn);
        }
    }
    if let Ok(pem_uri) = env::var("JDBC_TEST_ORACLE_PEM") {
        properties.insert("oracle.net.wallet_location".into(), pem_uri);
        properties.insert("oracle.net.ssl_server_dn_match".into(), "true".into());
    }
    if env::var("JDBC_TEST_ORACLE_DISABLE_OOB").as_deref() == Ok("true") {
        properties.insert("oracle.net.disableOob".into(), "true".into());
    }
    properties.extend(overrides);
    if properties
        .get("oracle.net.ssl_server_cert_dn")
        .is_some_and(String::is_empty)
    {
        properties.remove("oracle.net.ssl_server_cert_dn");
    }
    Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url,
            properties,
            connect_timeout: Duration::from_secs(10),
        },
    )
}
fn rows(s: &mut Session, sql: &str) -> Vec<Vec<Value>> {
    match s.execute(sql, &[], ExecuteOptions::default()).unwrap() {
        QueryResult::Rows { page, .. } => {
            assert!(!page.has_more);
            page.rows
        }
        _ => panic!("expected rows"),
    }
}
fn update(s: &mut Session, sql: &str) {
    assert!(matches!(
        s.execute(sql, &[], ExecuteOptions::default()).unwrap(),
        QueryResult::Update { .. }
    ));
}
#[test]
#[ignore = "requires actual Oracle19c or26ai endpoint and disposable CREATE TABLE privilege"]
fn oracle_exact_types_metadata_and_observer_transactions() {
    let mut a = connect();
    let mut b = connect();
    assert_eq!(a.dialect(), SqlDialect::Oracle);
    assert_eq!(
        rows(
            &mut a,
            "SELECT CAST(12345678901234567890.123456789 AS NUMBER(29,9)), CAST(NULL AS VARCHAR2(10)), TIMESTAMP '2024-02-29 12:34:56.123456' FROM dual"
        )[0],
        vec![
            Value::Decimal("12345678901234567890.123456789".into()),
            Value::Null,
            Value::Timestamp("2024-02-29T12:34:56.123456".into())
        ]
    );
    let table = format!(
        "JDBC_T_{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    // Identifier is generated only from a fixed prefix and hex digits, under 30 bytes.
    update(
        &mut a,
        &format!("CREATE TABLE {table} (ID NUMBER(10) PRIMARY KEY)"),
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        a.set_auto_commit(false).unwrap();
        update(&mut a, &format!("INSERT INTO {table} VALUES (1)"));
        assert_eq!(
            rows(&mut b, &format!("SELECT COUNT(*) FROM {table}"))[0][0],
            Value::Decimal("0".into())
        );
        a.commit().unwrap();
        assert_eq!(
            rows(&mut b, &format!("SELECT COUNT(*) FROM {table}"))[0][0],
            Value::Decimal("1".into())
        );
        update(&mut a, &format!("INSERT INTO {table} VALUES (2)"));
        a.rollback().unwrap();
        assert_eq!(
            rows(&mut b, &format!("SELECT COUNT(*) FROM {table}"))[0][0],
            Value::Decimal("1".into())
        );
        let metadata = a
            .metadata(
                MetadataRequest::Columns {
                    catalog: None,
                    schema_pattern: None,
                    table_pattern: Some(table.to_uppercase()),
                    column_pattern: None,
                },
                ExecuteOptions::default(),
            )
            .unwrap();
        assert!(matches!(metadata,QueryResult::Rows{ref page,..} if !page.rows.is_empty()));
    }));
    let _ = a.rollback();
    let _ = a.close(ClosePolicy::RollbackPending);
    update(&mut b, &format!("DROP TABLE {table} PURGE"));
    b.close(ClosePolicy::RollbackPending).unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
#[ignore = "requires actual Oracle endpoint and disposable CREATE TABLE privilege"]
fn oracle_ddl_commit_boundaries_remain_unknown_until_explicit_resolution() {
    let mut a = connect();
    let mut b = connect();
    let stem = format!(
        "JDBC_D_{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let second = format!("{stem}X");
    update(&mut a, &format!("CREATE TABLE {stem} (ID NUMBER(10))"));
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        a.set_auto_commit(false).unwrap();
        update(&mut a, &format!("INSERT INTO {stem} VALUES(1)"));
        assert_eq!(a.state().transaction, TransactionState::ManualActive);
        assert_eq!(
            rows(&mut b, &format!("SELECT count(*) FROM {stem}"))[0][0],
            Value::Decimal("0".into())
        );
        update(&mut a, &format!("CREATE TABLE {second} (ID NUMBER(10))"));
        assert_eq!(a.state().transaction, TransactionState::Unknown);
        assert!(a.set_auto_commit(true).is_err());
        assert!(a.close(ClosePolicy::RejectIfPending).is_err());
        assert_eq!(
            rows(&mut b, &format!("SELECT count(*) FROM {stem}"))[0][0],
            Value::Decimal("1".into())
        );
        a.rollback().unwrap();
        assert_eq!(a.state().transaction, TransactionState::ManualIdle);
        assert_eq!(
            rows(&mut b, &format!("SELECT count(*) FROM {stem}"))[0][0],
            Value::Decimal("1".into())
        );
        update(&mut a, &format!("INSERT INTO {stem} VALUES(2)"));
        let error = a
            .execute(
                &format!("CREATE TABLE {second} (ID NUMBER(10))"),
                &[],
                ExecuteOptions::default(),
            )
            .unwrap_err();
        assert_eq!(a.state().connection, ConnectionState::Ready);
        assert_eq!(a.state().transaction, TransactionState::Unknown);
        assert!(!error.outcome_known);
        assert!(error.vendor_code.is_some());
        assert_eq!(
            rows(&mut b, &format!("SELECT count(*) FROM {stem}"))[0][0],
            Value::Decimal("2".into())
        );
        a.rollback().unwrap();
    }));
    let _ = a.rollback();
    let _ = a.close(ClosePolicy::RollbackPending);
    let _ = b.execute(
        &format!("DROP TABLE {second} PURGE"),
        &[],
        ExecuteOptions::default(),
    );
    update(&mut b, &format!("DROP TABLE {stem} PURGE"));
    b.close(ClosePolicy::RollbackPending).unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
#[ignore = "requires actual Oracle fixture"]
fn oracle_unicode_raw_blob_bindings_pages_and_error_reuse() {
    let mut s = connect();
    let table = format!(
        "JDBC_B_{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    update(
        &mut s,
        &format!(
            "CREATE TABLE {table} (ID NUMBER(10), LABEL VARCHAR2(100 CHAR), R RAW(100), B BLOB)"
        ),
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let parameter = |index, value, sql_type| Parameter {
            index,
            value,
            sql_type,
            scale_or_length: 0,
            type_name: None,
        };
        for id in 1..=5 {
            let params = [
                parameter(1, Value::Int32(id), 4),
                parameter(2, Value::Text("한글 워크시트 😀".into()), 12),
                parameter(3, Value::Bytes(vec![0, 1, 127, 255]), -3),
                parameter(4, Value::Bytes(vec![0, 255, 3, 4, 5]), 2004),
            ];
            s.execute(
                &format!("INSERT INTO {table} VALUES (?, ?, ?, ?)"),
                &params,
                ExecuteOptions::default(),
            )
            .unwrap();
        }
        let result = s
            .execute(
                &format!("SELECT LABEL, R, B FROM {table} ORDER BY ID"),
                &[],
                ExecuteOptions {
                    page_rows: 2,
                    row_limit: 4,
                    ..Default::default()
                },
            )
            .unwrap();
        let QueryResult::Rows {
            result_id, page, ..
        } = result
        else {
            panic!("expected rows")
        };
        let expected = vec![
            Value::Text("한글 워크시트 😀".into()),
            Value::Bytes(vec![0, 1, 127, 255]),
            Value::Bytes(vec![0, 255, 3, 4, 5]),
        ];
        assert_eq!(page.rows, vec![expected.clone(), expected.clone()]);
        assert!(page.has_more);
        let page = s.fetch(result_id, 2).unwrap();
        assert_eq!(page.rows, vec![expected.clone(), expected]);
        assert!(page.limit_reached);
        assert!(!page.has_more);
        let error = s
            .execute(
                &format!("SELECT LABEL FROM {table}"),
                &[],
                ExecuteOptions {
                    max_cell_bytes: 8,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::ValueTooLarge);
        assert_eq!(s.state().connection, ConnectionState::Ready);
        let binary_error = s
            .execute(
                &format!("SELECT B FROM {table}"),
                &[],
                ExecuteOptions {
                    max_cell_bytes: 4,
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert_eq!(binary_error.kind, ErrorKind::ValueTooLarge);
        assert_eq!(s.state().connection, ConnectionState::Ready);
        assert_eq!(
            rows(&mut s, "SELECT 1 FROM dual")[0][0],
            Value::Decimal("1".into())
        );
        let error = s
            .execute(
                "SELECT JDBC_TEST_MISSING_COLUMN FROM dual",
                &[],
                ExecuteOptions::default(),
            )
            .unwrap_err();
        assert!(error.sql_state.is_some());
        assert_eq!(error.vendor_code, Some(904));
        assert_eq!(
            rows(&mut s, "SELECT 1 FROM dual")[0][0],
            Value::Decimal("1".into())
        );
    }));
    let _ = s.execute(
        &format!("DROP TABLE {table} PURGE"),
        &[],
        ExecuteOptions::default(),
    );
    let _ = s.close(ClosePolicy::RollbackPending);
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
#[ignore = "requires fixture JDBC_TEST_SLEEP function"]
fn oracle_cancel_and_reuse() {
    let mut s = connect();
    let cancel = s.cancellation_handle();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        cancel.cancel().unwrap()
    });
    let started = std::time::Instant::now();
    let outcome = s.execute(
        "SELECT JDBC_TEST_SLEEP(8) FROM dual",
        &[],
        ExecuteOptions {
            query_timeout: Duration::from_secs(20),
            ..Default::default()
        },
    );
    assert_eq!(handle.join().unwrap().status, CancelStatus::Requested);
    if env::var("JDBC_TEST_ORACLE_SLEEP_COOPERATIVE").as_deref() == Ok("false") {
        //19c ADB TCPS has demonstrated successful completion despite a cancel request.
        assert!(
            matches!(outcome.unwrap(), QueryResult::Rows { page, .. } if page.rows == vec![vec![Value::Decimal("1".into())]])
        );
        assert!(started.elapsed() >= Duration::from_secs(6));
        eprintln!("oracle sleep cancel: requested but completed; cooperative=false");
    } else {
        let error = outcome.unwrap_err();
        eprintln!(
            "oracle explicit cancel: kind={:?} state={:?} vendor={:?}",
            error.kind, error.sql_state, error.vendor_code
        );
        assert_eq!(error.kind, ErrorKind::Cancelled);
        assert_eq!(error.vendor_code, Some(1013));
        assert!(error.sql_state.is_some());
    }
    assert_eq!(s.state().connection, ConnectionState::Ready);
    assert_eq!(
        rows(&mut s, "SELECT 1 FROM dual")[0][0],
        Value::Decimal("1".into())
    );
    s.close(ClosePolicy::RollbackPending).unwrap();
}

#[test]
#[ignore = "requires fixture JDBC_TEST_SLEEP function"]
fn oracle_timeout_and_reuse() {
    let mut s = connect();
    let mut observer = connect();
    let table = format!(
        "JDBC_Q_{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    update(
        &mut observer,
        &format!("CREATE TABLE {table} (ID NUMBER(10))"),
    );
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.set_auto_commit(false).unwrap();
        update(&mut s, &format!("INSERT INTO {table} VALUES(1)"));
        let started = std::time::Instant::now();
        let error = s
            .execute(
                "SELECT JDBC_TEST_SLEEP(8) FROM dual",
                &[],
                ExecuteOptions {
                    query_timeout: Duration::from_secs(1),
                    ..Default::default()
                },
            )
            .unwrap_err();
        assert!(started.elapsed() < Duration::from_secs(6));
        assert_eq!(error.kind, ErrorKind::Timeout);
        eprintln!(
            "oracle query timeout: kind={:?} state={:?} vendor={:?} connection={:?}",
            error.kind,
            error.sql_state,
            error.vendor_code,
            s.state().connection
        );
        if s.state().connection == ConnectionState::Broken {
            assert_eq!(s.state().connection, ConnectionState::Broken);
            assert_eq!(s.state().transaction, TransactionState::Unknown);
            assert!(!error.outcome_known);
            assert!(error.sql_state.is_none());
            let mut fresh = connect();
            assert_eq!(
                rows(&mut fresh, "SELECT 1 FROM dual")[0][0],
                Value::Decimal("1".into())
            );
            fresh.close(ClosePolicy::RollbackPending).unwrap();
        } else {
            assert_eq!(s.state().connection, ConnectionState::Ready);
            assert_eq!(s.state().transaction, TransactionState::ManualFailed);
            assert_eq!(error.vendor_code, Some(1013));
            assert!(error.sql_state.is_some());
            s.rollback().unwrap();
            assert_eq!(
                rows(&mut s, "SELECT 1 FROM dual")[0][0],
                Value::Decimal("1".into())
            );
        }
        // This proves no committed visibility, not that an unknown transaction was rolled back.
        assert_eq!(
            rows(&mut observer, &format!("SELECT count(*) FROM {table}"))[0][0],
            Value::Decimal("0".into())
        );
    }));
    let _ = s.close(ClosePolicy::RollbackPending);
    // Disconnect does not prove that Oracle has already released the pending DML
    // lock. Only this randomly named fixture cleanup retries ORA-00054, at most10s.
    for attempt in 0..20 {
        match observer.execute(
            &format!("DROP TABLE {table} PURGE"),
            &[],
            ExecuteOptions::default(),
        ) {
            Ok(_) => break,
            Err(error) if error.vendor_code == Some(54) && attempt < 19 => {
                std::thread::sleep(Duration::from_millis(500))
            }
            Err(error) => panic!("fixture table cleanup failed: {:?}", error),
        }
    }
    observer.close(ClosePolicy::RollbackPending).unwrap();
    if let Err(error) = result {
        std::panic::resume_unwind(error);
    }
}

#[test]
#[ignore = "requires fixture JDBC_TEST_SLEEP function"]
fn oracle_forced_close_reports_uncertain_outcome() {
    let mut s = connect();
    let cancel = s.cancellation_handle();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        cancel.force_close().unwrap();
    });
    let error = s
        .execute(
            "SELECT JDBC_TEST_SLEEP(5) FROM dual",
            &[],
            ExecuteOptions::default(),
        )
        .unwrap_err();
    handle.join().unwrap();
    assert_eq!(s.state().connection, ConnectionState::Broken);
    assert_eq!(s.state().transaction, TransactionState::Unknown);
    assert!(!error.outcome_known);
}

#[test]
#[ignore = "requires Oracle19c TCPS plus wrong trust fixture"]
fn oracle_tcps_negative_trust_and_identity_are_rejected_and_redacted() {
    let wrong_store =
        env::var("JDBC_TEST_ORACLE_WRONG_TRUSTSTORE").expect("negative TLS fixture required");
    let url = env::var("JDBC_TEST_ORACLE_URL").unwrap();
    assert!(url.contains("tcps://localhost:"));
    for (target, overrides) in [
        (
            url.clone(),
            BTreeMap::from([("javax.net.ssl.trustStore".into(), wrong_store)]),
        ),
        (
            url.clone(),
            BTreeMap::from([(
                "oracle.net.ssl_server_cert_dn".into(),
                "CN=not-the-oracle-server.invalid".into(),
            )]),
        ),
        // The fixture certificate CN is localhost. Remove explicit full-DN matching
        // so this case checks the actual hostname against the trusted certificate.
        (
            url.replace("tcps://localhost:", "tcps://127.0.0.1:"),
            BTreeMap::from([("oracle.net.ssl_server_cert_dn".into(), String::new())]),
        ),
    ] {
        let error = match connect_at(target, overrides) {
            Ok(mut s) => {
                let _ = s.close(ClosePolicy::RollbackPending);
                panic!("invalid TLS identity accepted")
            }
            Err(e) => e,
        };
        assert!(
            error.sql_state.is_some(),
            "driver TLS SQLState must survive"
        );
        assert!(error.vendor_code.is_some());
        assert_eq!(error.session_state.connection, ConnectionState::Broken);
        let debug = format!("{error:?}");
        for key in [
            "JDBC_TEST_ORACLE_PASSWORD",
            "JDBC_TEST_ORACLE_TRUST_PASSWORD",
        ] {
            assert!(!debug.contains(&env::var(key).unwrap()));
        }
        eprintln!(
            "oracle TLS rejection: kind={:?} state={:?} vendor={:?}",
            error.kind, error.sql_state, error.vendor_code
        );
    }
    let mut s = connect();
    assert_eq!(
        rows(&mut s, "SELECT 1 FROM dual")[0][0],
        Value::Decimal("1".into())
    );
    s.close(ClosePolicy::RollbackPending).unwrap();
}

const ORACLE_CPU_SQL: &str = "SELECT SUM(SQRT(a.n + b.n)) FROM (SELECT LEVEL n FROM dual CONNECT BY LEVEL <= 50000) a CROSS JOIN (SELECT LEVEL n FROM dual CONNECT BY LEVEL <= 50000) b";

#[test]
fn oracle_cpu_fixture_is_a_single_read_statement() {
    validate_statement(ORACLE_CPU_SQL, SqlDialect::Oracle).unwrap();
}

#[test]
#[ignore = "requires isolated Oracle fixture; CPU work is bounded by a five-second supervisor"]
fn oracle_cpu_cancellation_control() {
    let mut s = connect_with_budget(
        env::var("JDBC_TEST_ORACLE_URL").unwrap(),
        BTreeMap::new(),
        Duration::from_secs(5),
    )
    .unwrap();
    let cancel = s.cancellation_handle();
    let handle = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(700));
        cancel.cancel()
    });
    let error = s
        .execute(
            ORACLE_CPU_SQL,
            &[],
            ExecuteOptions {
                query_timeout: Duration::ZERO,
                ..Default::default()
            },
        )
        .unwrap_err();
    match handle.join().unwrap() {
        Ok(receipt) => assert_eq!(receipt.status, CancelStatus::Requested),
        Err(cancel_error) => {
            // A supervisor kill can win while the control request is still in flight.
            assert_eq!(s.state().connection, ConnectionState::Broken);
            assert!(matches!(
                cancel_error.kind,
                ErrorKind::WorkerExited | ErrorKind::Timeout | ErrorKind::Closed
            ));
        }
    }
    eprintln!(
        "oracle CPU cancel control: kind={:?} SQLState={:?} vendor={:?} connection={:?}",
        error.kind,
        error.sql_state,
        error.vendor_code,
        s.state().connection
    );
    match error.kind {
        ErrorKind::Cancelled => {
            assert_eq!(error.vendor_code, Some(1013));
            assert_eq!(s.state().connection, ConnectionState::Ready);
            assert_eq!(
                rows(&mut s, "SELECT 1 FROM dual")[0][0],
                Value::Decimal("1".into())
            );
        }
        ErrorKind::Timeout => {
            assert_eq!(s.state().connection, ConnectionState::Broken);
            assert_eq!(s.state().transaction, TransactionState::Unknown);
            assert!(!error.outcome_known);
        }
        _ => panic!("unexpected CPU control result: {:?}", error.kind),
    }
    let _ = s.close(ClosePolicy::RollbackPending);
}

fn call_parameter(
    index: u32,
    direction: ParameterMode,
    sql_type: i32,
    value: Option<Value>,
) -> CallParameter {
    CallParameter {
        index,
        direction,
        sql_type,
        value,
        scale_or_length: 0,
        type_name: None,
    }
}
fn call_name(name: &str) -> Vec<String> {
    vec!["JDBC_TEST_CALLS".into(), name.into()]
}
fn call_count(session: &mut Session) -> Value {
    let result = session
        .call(
            &CallRequest {
                name: call_name("EXECUTIONS"),
                has_return: true,
                parameters: vec![call_parameter(1, ParameterMode::Out, 2, None)],
            },
            ExecuteOptions::default(),
        )
        .unwrap();
    let CallValue::Scalar(value) = result.outputs[0].value.clone() else {
        panic!("scalar return")
    };
    session.close_call(result.call_id).unwrap();
    value
}
#[test]
#[ignore = "requires isolated Oracle fixture with JDBC_TEST_CALLS package"]
fn oracle_explicit_out_function_multiple_cursor_lifetimes_and_no_replay() {
    let mut session = connect();
    assert_eq!(call_count(&mut session), Value::Decimal("0".into()));
    let result = session
        .call(
            &CallRequest {
                name: call_name("OPEN_RESULTS"),
                has_return: false,
                parameters: vec![
                    call_parameter(1, ParameterMode::In, 2, Some(Value::Decimal("3".into()))),
                    call_parameter(2, ParameterMode::Out, 2012, None),
                    call_parameter(3, ParameterMode::Out, 2012, None),
                    call_parameter(4, ParameterMode::Out, 2012, None),
                    call_parameter(5, ParameterMode::Out, 2012, None),
                    call_parameter(6, ParameterMode::Out, 12, None),
                    call_parameter(7, ParameterMode::Out, 2, None),
                ],
            },
            ExecuteOptions {
                page_rows: 1,
                ..ExecuteOptions::default()
            },
        )
        .unwrap();
    assert_eq!(result.outputs.len(), 6);
    let cursor = |index: usize| match &result.outputs[index].value {
        CallValue::Cursor { result_id, .. } => *result_id,
        _ => panic!("cursor"),
    };
    let a = cursor(0);
    let b = cursor(1);
    let empty = cursor(3);
    assert!(matches!(result.outputs[2].value, CallValue::NullCursor));
    assert!(matches!(&result.outputs[4].value,CallValue::Scalar(Value::Text(t)) if t=="한글"));
    assert!(
        matches!(&result.outputs[5].value,CallValue::Scalar(Value::Decimal(t)) if t=="9007199254740993")
    );
    assert!(session.fetch_call(a, 1).unwrap().has_more);
    session.close_call_cursor(a).unwrap();
    assert!(session.fetch_call(a, 1).is_err());
    let page = session.fetch_call(b, 1).unwrap();
    assert_eq!(
        page.rows[0],
        vec![Value::Text("한글;cursor".into()), Value::Null]
    );
    assert!(!page.has_more);
    let page = session.fetch_call(empty, 1).unwrap();
    assert!(page.rows.is_empty());
    assert!(!page.has_more);
    assert_eq!(
        session
            .execute("SELECT 1 FROM dual", &[], ExecuteOptions::default())
            .unwrap_err()
            .kind,
        ErrorKind::Busy
    );
    session.close_call(result.call_id).unwrap();
    assert!(session.close_call(result.call_id).is_err());
    assert_eq!(call_count(&mut session), Value::Decimal("1".into()));
    let ambiguous = session
        .call(
            &CallRequest {
                name: call_name("OVERLOADED"),
                has_return: false,
                parameters: vec![call_parameter(
                    1,
                    ParameterMode::In,
                    2,
                    Some(Value::Decimal("1".into())),
                )],
            },
            ExecuteOptions::default(),
        )
        .unwrap_err();
    assert_eq!(ambiguous.kind, ErrorKind::Unsupported);
    assert_eq!(call_count(&mut session), Value::Decimal("1".into()));
    for _ in 0..100 {
        let result = session
            .call(
                &CallRequest {
                    name: call_name("OPEN_RETURN"),
                    has_return: true,
                    parameters: vec![
                        call_parameter(1, ParameterMode::Out, 2012, None),
                        call_parameter(2, ParameterMode::In, 2, Some(Value::Decimal("3".into()))),
                    ],
                },
                ExecuteOptions {
                    page_rows: 1,
                    ..ExecuteOptions::default()
                },
            )
            .unwrap();
        let CallValue::Cursor { result_id, .. } = result.outputs[0].value else {
            panic!("return cursor")
        };
        let mut count = 0;
        loop {
            let page = session.fetch_call(result_id, 1).unwrap();
            count += page.rows.len();
            if !page.has_more {
                break;
            }
        }
        assert_eq!(count, 3);
        session.close_call(result.call_id).unwrap();
    }
    assert_eq!(call_count(&mut session), Value::Decimal("101".into()));
    session.set_auto_commit(false).unwrap();
    let result = session
        .call(
            &CallRequest {
                name: call_name("EXECUTIONS"),
                has_return: true,
                parameters: vec![call_parameter(1, ParameterMode::Out, 2, None)],
            },
            ExecuteOptions::default(),
        )
        .unwrap();
    assert_eq!(session.state().transaction, TransactionState::Unknown);
    session.close_call(result.call_id).unwrap();
    session.rollback().unwrap();
    session.close(ClosePolicy::RollbackPending).unwrap();
}

#[test]
#[ignore = "requires isolated Oracle fixture"]
fn oracle_atomic_apply_preserves_prior_dml_and_exact_original_predicates() {
    let table = format!(
        "JDBC_A_{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut writer = connect();
    let mut observer = connect();
    update(
        &mut writer,
        &format!(
            "CREATE TABLE {table}(a NUMBER,b NUMBER,v NUMBER,w VARCHAR2(100),PRIMARY KEY(a,b),CHECK(v>=0))"
        ),
    );
    update(
        &mut writer,
        &format!("INSERT INTO {table} VALUES(1,2,10,NULL)"),
    );
    writer.set_auto_commit(false).unwrap();
    update(
        &mut writer,
        &format!("INSERT INTO {table} VALUES(9,9,99,'prior')"),
    );
    let item = |old: &str, new: &str| TypedUpdate {
        sql: format!("UPDATE {table} SET v=? WHERE a=? AND b=? AND v=? AND w IS NULL"),
        parameters: vec![
            Parameter {
                index: 1,
                value: Value::Decimal(new.into()),
                sql_type: 2,
                scale_or_length: 0,
                type_name: None,
            },
            Parameter {
                index: 2,
                value: Value::Int32(1),
                sql_type: 4,
                scale_or_length: 0,
                type_name: None,
            },
            Parameter {
                index: 3,
                value: Value::Int32(2),
                sql_type: 4,
                scale_or_length: 0,
                type_name: None,
            },
            Parameter {
                index: 4,
                value: Value::Decimal(old.into()),
                sql_type: 2,
                scale_or_length: 0,
                type_name: None,
            },
        ],
    };
    assert_eq!(
        writer.worksheet_capabilities().unwrap().savepoints,
        Support::Supported
    );
    assert_eq!(
        writer
            .apply_updates(
                &[item("10", "11"), item("10", "12")],
                ExecuteOptions::default()
            )
            .unwrap(),
        ApplyOutcome::Conflict {
            index: 1,
            affected: Some(0)
        }
    );
    let error = writer
        .apply_updates(
            &[item("10", "11"), item("11", "-1")],
            ExecuteOptions::default(),
        )
        .unwrap_err();
    assert!(error.vendor_code.is_some());
    assert_eq!(writer.state().transaction, TransactionState::ManualActive);
    assert_eq!(
        rows(&mut writer, &format!("SELECT v FROM {table} WHERE a=1"))[0][0],
        Value::Decimal("10".into())
    );
    assert_eq!(
        rows(&mut writer, &format!("SELECT v FROM {table} WHERE a=9")).len(),
        1
    );
    assert!(rows(&mut observer, &format!("SELECT v FROM {table} WHERE a=9")).is_empty());
    assert_eq!(
        writer
            .apply_updates(&[item("10", "9007199254740993")], ExecuteOptions::default())
            .unwrap(),
        ApplyOutcome::Applied { rows: 1 }
    );
    assert_eq!(
        rows(&mut observer, &format!("SELECT v FROM {table} WHERE a=1"))[0][0],
        Value::Decimal("10".into())
    );
    writer.commit().unwrap();
    assert_eq!(
        rows(&mut observer, &format!("SELECT v FROM {table} WHERE a=1"))[0][0],
        Value::Decimal("9007199254740993".into())
    );
    writer.close(ClosePolicy::RollbackPending).unwrap();
    update(&mut observer, &format!("DROP TABLE {table}"));
}

#[test]
#[ignore = "requires isolated Oracle fixture"]
fn oracle_callable_deadline_and_force_close_never_replay() {
    let request = CallRequest {
        name: vec!["JDBC_TEST_SLEEP".into()],
        has_return: true,
        parameters: vec![
            call_parameter(1, ParameterMode::Out, 2, None),
            call_parameter(2, ParameterMode::In, 2, Some(Value::Decimal("10".into()))),
        ],
    };
    let mut s = connect();
    let started = std::time::Instant::now();
    let error = s
        .call(
            &request,
            ExecuteOptions {
                query_timeout: Duration::from_millis(50),
                ..ExecuteOptions::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert!(started.elapsed() < Duration::from_secs(6));
    if s.state().connection == ConnectionState::Ready {
        // Cold Oracle metadata may wrap the cancellation as recursive SQL ORA-00604.
        // Preserve the actual driver code; the independent deadline establishes Timeout.
        eprintln!(
            "callable deadline: kind={:?} SQLState={:?} vendor={:?}",
            error.kind, error.sql_state, error.vendor_code
        );
        if error.vendor_code.is_none() {
            assert!(error.sql_state.is_none());
            assert!(error.outcome_known);
            assert_eq!(error.message, "call interrupted before execution");
        } else {
            assert!(matches!(error.vendor_code, Some(1013 | 604)));
            assert!(error.sql_state.is_some());
        }
        assert_eq!(rows(&mut s, "SELECT 1 FROM dual").len(), 1);
    } else {
        assert_eq!(s.state().connection, ConnectionState::Broken);
        assert_eq!(s.state().transaction, TransactionState::Unknown);
        assert!(!error.outcome_known);
    }
    let mut s = connect();
    s.set_auto_commit(false).unwrap();
    let cancel = s.cancellation_handle();
    let controller = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(150));
        let _ = cancel.cancel();
        std::thread::sleep(Duration::from_millis(300));
        cancel.force_close().unwrap();
    });
    let error = s.call(&request, ExecuteOptions::default()).unwrap_err();
    controller.join().unwrap();
    eprintln!("callable cancel/force: {:?}", error);
    assert!(matches!(
        error.kind,
        ErrorKind::Cancelled | ErrorKind::WorkerExited | ErrorKind::Closed
    ));
    assert_eq!(s.state().connection, ConnectionState::Broken);
    assert_eq!(s.state().transaction, TransactionState::Unknown);
    let mut fresh = connect();
    assert_eq!(rows(&mut fresh, "SELECT 1 FROM dual").len(), 1);
}

/// Linux CI only: observe the isolated worker and this Oracle session, never global counts.
#[test]
#[ignore = "requires Linux isolated Oracle fixture; server statistics permission is reported explicitly"]
fn oracle_callable_resource_baseline_and_worker_reaping() {
    if !cfg!(target_os = "linux") {
        println!("ORACLE_RESOURCE_EVIDENCE unavailable: Linux /proc required");
        return;
    }
    use std::{collections::BTreeSet, fs, thread};
    fn children() -> BTreeSet<u32> {
        let mut children = BTreeSet::new();
        for task in fs::read_dir("/proc/self/task").unwrap() {
            let path = task.unwrap().path().join("children");
            if let Ok(value) = fs::read_to_string(path) {
                children.extend(
                    value
                        .split_whitespace()
                        .filter_map(|p| p.parse::<u32>().ok()),
                );
            }
        }
        children
    }
    fn rss(pid: u32) -> u64 {
        fs::read_to_string(format!("/proc/{pid}/status"))
            .unwrap()
            .lines()
            .find_map(|line| line.strip_prefix("VmRSS:"))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }
    fn cursors(session: &mut Session) -> Result<u64> {
        let query = "SELECT m.value FROM v$mystat m JOIN v$statname n ON n.statistic#=m.statistic# WHERE n.name='opened cursors current'";
        match session.execute(query, &[], ExecuteOptions::default())? {
            QueryResult::Rows { page, .. } => {
                assert!(!page.has_more);
                assert_eq!(page.rows.len(), 1);
                match &page.rows[0][0] {
                    Value::Decimal(v) => Ok(v.parse().unwrap()),
                    Value::Int64(v) => Ok((*v).try_into().unwrap()),
                    value => panic!("unexpected statistic type {value:?}"),
                }
            }
            _ => panic!("expected statistic row"),
        }
    }
    fn cycle(session: &mut Session) {
        let result = session
            .call(
                &CallRequest {
                    name: call_name("OPEN_RETURN"),
                    has_return: true,
                    parameters: vec![
                        call_parameter(1, ParameterMode::Out, 2012, None),
                        call_parameter(2, ParameterMode::In, 2, Some(Value::Decimal("3".into()))),
                    ],
                },
                ExecuteOptions {
                    page_rows: 1,
                    ..ExecuteOptions::default()
                },
            )
            .unwrap();
        let CallValue::Cursor { result_id, .. } = result.outputs[0].value else {
            panic!("cursor expected")
        };
        assert_eq!(session.fetch_call(result_id, 1).unwrap().rows.len(), 1);
        // Explicitly close a partially consumed cursor; producer close follows.
        session.close_call_cursor(result_id).unwrap();
        session.close_call(result.call_id).unwrap();
    }
    let before_children = children();
    let mut session = connect();
    let added: Vec<_> = children().difference(&before_children).copied().collect();
    assert_eq!(added.len(), 1, "run this fixture with --test-threads=1");
    let pid = added[0];
    for _ in 0..10 {
        cycle(&mut session);
    }
    let baseline = match cursors(&mut session) {
        Ok(value) => Some(value),
        Err(error) if matches!(error.vendor_code, Some(942 | 1031)) => {
            println!(
                "ORACLE_RESOURCE_STATS_UNAVAILABLE sql_state={:?} vendor_code={:?}; required session statistic views: V_$MYSTAT and V_$STATNAME",
                error.sql_state, error.vendor_code
            );
            None
        }
        Err(error) => panic!("unexpected statistic query failure: {error:?}"),
    };
    let rss_before = rss(pid);
    for _ in 0..100 {
        cycle(&mut session);
    }
    let after = baseline.map(|_| cursors(&mut session).unwrap());
    let rss_after = rss(pid);
    if let (Some(before), Some(after)) = (baseline, after) {
        // Permit bounded driver/server cache effects, but reject one leaked cursor per call.
        assert!(
            after <= before + 8,
            "opened cursors grew: {before} -> {after}"
        );
    }
    drop(session);
    for _ in 0..50 {
        if !std::path::Path::new(&format!("/proc/{pid}")).exists() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !std::path::Path::new(&format!("/proc/{pid}")).exists(),
        "worker not reaped"
    );
    let evidence = serde_json::json!({
        "warmup_cycles":10,"measured_cycles":100,"opened_cursors_before":baseline,
        "opened_cursors_after":after,"cursor_growth_allowance":8,
        "worker_rss_kib_before":rss_before,"worker_rss_kib_after":rss_after,
        "rss_policy":"observation only; no deterministic JVM RSS bound claimed",
        "worker_reaped":true,"server_statistics_measured":baseline.is_some()
    });
    println!("ORACLE_RESOURCE_EVIDENCE {evidence}");
    fs::create_dir_all("target/platform-evidence").unwrap();
    fs::write(
        "target/platform-evidence/oracle-resource.json",
        evidence.to_string(),
    )
    .unwrap();
}
