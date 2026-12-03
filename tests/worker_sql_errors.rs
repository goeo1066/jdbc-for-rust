//! Test-only Java driver verifies real worker SQLException subclass mapping.
use jdbc_for_rust::*;
use std::{collections::BTreeMap, env, time::Duration};
#[test]
#[ignore = "build test fixture JAR with build-worker.py --with-test-fixtures"]
fn sql_exception_subclasses_preserve_state_and_vendor_code() {
    for (suffix, kind, state, code) in [
        ("timeout", ErrorKind::Timeout, "HYT00", 1234),
        ("unsupported", ErrorKind::Unsupported, "0A000", 5678),
    ] {
        let runtime = RuntimeConfig {
            java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
            worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
            ..RuntimeConfig::default()
        };
        let driver = DriverConfig {
            jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
            class_name: "FailingDriver".into(),
        };
        let options = ConnectOptions {
            url: format!("jdbc:fixture:{suffix}"),
            properties: BTreeMap::new(),
            connect_timeout: Duration::from_secs(5),
        };
        let error = match Session::connect(runtime, driver, options) {
            Ok(_) => panic!("fixture unexpectedly connected"),
            Err(error) => error,
        };
        assert_eq!(error.kind, kind);
        assert_eq!(error.sql_state.as_deref(), Some(state));
        assert_eq!(error.vendor_code, Some(code));
    }
}

#[test]
#[ignore = "build test fixture JAR with build-worker.py --with-test-fixtures"]
fn generic_driver_can_connect_with_unknown_optional_capabilities() {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
        class_name: "LimitedDriver".into(),
    };
    let options = ConnectOptions {
        url: "jdbc:limited:test".into(),
        properties: BTreeMap::new(),
        connect_timeout: Duration::from_secs(5),
    };
    let mut session = Session::connect(runtime, driver, options).unwrap();
    assert_eq!(session.dialect(), SqlDialect::Generic);
    assert_eq!(session.capabilities().transactions, Support::Unknown);
    assert_eq!(session.state().transaction, TransactionState::Unknown);
    let error = session
        .execute("SELECT 1", &[], ExecuteOptions::default())
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Unsupported);
    assert_eq!(error.sql_state.as_deref(), Some("0A000"));
    assert_eq!(error.vendor_code, Some(24));
    // This driver cannot report auto-commit, so an explicit rollback-on-close
    // cannot certify transaction cleanup even though its close method succeeds.
    let close_error = session.close(ClosePolicy::RollbackPending).unwrap_err();
    assert!(!close_error.outcome_known);
    assert_eq!(close_error.sql_state.as_deref(), Some("0A000"));
    assert_eq!(session.state().connection, ConnectionState::Broken);
}

#[test]
#[ignore = "build test fixture JAR with build-worker.py --with-test-fixtures"]
fn overlapping_and_url_encoded_credentials_are_redacted() {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
        class_name: "FailingDriver".into(),
    };
    let options = ConnectOptions {
        url: "jdbc:fixture:secrets".into(),
        properties: BTreeMap::from([
            ("user".into(), "short".into()),
            ("password".into(), "short-long-sensitive @ value".into()),
        ]),
        connect_timeout: Duration::from_secs(5),
    };
    let error = match Session::connect(runtime, driver, options) {
        Ok(_) => panic!("fixture unexpectedly connected"),
        Err(error) => error,
    };
    assert!(!error.message.contains("long-sensitive"));
    assert!(!error.message.contains("%40"));
    assert!(!error.message.contains("short"));
    assert!(error.message.contains("[REDACTED]"));
    assert_eq!(error.sql_state.as_deref(), Some("28000"));
}

#[test]
#[ignore = "build test fixture JAR with build-worker.py --with-test-fixtures"]
fn metadata_budget_forces_unknown_outcome_and_preserves_sql_errors() {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        request_timeout: Duration::from_secs(20),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
        class_name: "SlowMetadataDriver".into(),
    };
    let mut s = Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url: "jdbc:slow-metadata:test".into(),
            properties: BTreeMap::new(),
            connect_timeout: Duration::from_secs(10),
        },
    )
    .unwrap();
    assert_eq!(s.capabilities().transactions, Support::Unknown);
    assert_eq!(s.capabilities().streaming, Support::Unknown);
    let error = s
        .metadata(
            MetadataRequest::Schemas {
                catalog: None,
                pattern: None,
            },
            ExecuteOptions::default(),
        )
        .unwrap_err();
    assert_eq!(error.sql_state.as_deref(), Some("42000"));
    assert_eq!(error.vendor_code, Some(62));
    assert_eq!(s.state().connection, ConnectionState::Ready);
    let started = std::time::Instant::now();
    let error = s
        .metadata(
            MetadataRequest::Catalogs,
            ExecuteOptions {
                query_timeout: Duration::from_millis(200),
                ..ExecuteOptions::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert!(!error.outcome_known);
    assert_eq!(
        s.state(),
        SessionState {
            connection: ConnectionState::Broken,
            transaction: TransactionState::Unknown
        }
    );
    assert!(started.elapsed() < Duration::from_secs(5));
}

#[test]
#[ignore = "build test fixture JAR with build-worker.py --with-test-fixtures"]
fn explicit_close_reports_rollback_failure_and_still_closes_driver() {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
        class_name: "RollbackFailDriver".into(),
    };
    let marker = env::temp_dir().join(format!("jdbc-close-marker-{}", std::process::id()));
    let _ = std::fs::remove_file(&marker);
    let mut s = Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url: "jdbc:rollback-fail:test".into(),
            properties: BTreeMap::from([("marker".into(), marker.to_str().unwrap().into())]),
            connect_timeout: Duration::from_secs(10),
        },
    )
    .unwrap();
    s.set_auto_commit(false).unwrap();
    let error = s.close(ClosePolicy::RollbackPending).unwrap_err();
    assert_eq!(error.sql_state.as_deref(), Some("40001"));
    assert_eq!(error.vendor_code, Some(71));
    assert!(!error.outcome_known);
    assert_eq!(error.session_state.transaction, TransactionState::Unknown);
    assert_eq!(s.state().connection, ConnectionState::Broken);
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "close-attempted");
    std::fs::remove_file(marker).unwrap();
}

fn worksheet_fixture(mode: &str, transaction: TransactionMode) -> Result<Session> {
    Session::connect_with_mode(
        RuntimeConfig {
            java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
            worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
            ..RuntimeConfig::default()
        },
        DriverConfig {
            jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
            class_name: "WorksheetDriver".into(),
        },
        ConnectOptions {
            url: format!("jdbc:worksheet:{mode}"),
            properties: BTreeMap::new(),
            connect_timeout: Duration::from_secs(5),
        },
        transaction,
    )
}
#[test]
#[ignore = "requires built Java fixture JAR"]
fn worksheet_unknown_counts_and_failed_recovery_are_never_success() {
    for (mode, count) in [("unknown", None), ("many", Some(2))] {
        let mut s = worksheet_fixture(mode, TransactionMode::Manual).unwrap();
        let result = s
            .apply_updates(
                &[TypedUpdate {
                    sql: "UPDATE t SET v=1 WHERE id=1".into(),
                    parameters: vec![],
                }],
                ExecuteOptions::default(),
            )
            .unwrap();
        assert_eq!(
            result,
            ApplyOutcome::Conflict {
                index: 0,
                affected: count
            }
        );
        assert_eq!(s.state().transaction, TransactionState::ManualIdle);
    }
    let mut s = worksheet_fixture("rollbackfail", TransactionMode::Manual).unwrap();
    let error = s
        .apply_updates(
            &[TypedUpdate {
                sql: "UPDATE t SET v=1 WHERE id=1".into(),
                parameters: vec![],
            }],
            ExecuteOptions::default(),
        )
        .unwrap_err();
    assert_eq!(s.state().transaction, TransactionState::Unknown);
    assert!(!error.outcome_known);
    assert_eq!(error.vendor_code, Some(31));
    let mut s = worksheet_fixture("releasefail", TransactionMode::Manual).unwrap();
    assert!(
        s.apply_updates(
            &[TypedUpdate {
                sql: "UPDATE t SET v=1 WHERE id=1".into(),
                parameters: vec![]
            }],
            ExecuteOptions::default()
        )
        .is_err()
    );
    assert_eq!(s.state().transaction, TransactionState::ManualIdle);
    assert!(worksheet_fixture("ignoremode", TransactionMode::Manual).is_err());
    assert!(worksheet_fixture("unknown", TransactionMode::ManualWhenSupported).is_err());
}

#[test]
#[ignore = "requires built Java fixture JAR"]
fn callable_producer_survives_sibling_close_and_registration_fallback_never_executes_twice() {
    for suffix in ["standard", "fallback", "closefail", "cancelwrapped"] {
        let mut s = Session::connect(
            RuntimeConfig {
                java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
                worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
                ..RuntimeConfig::default()
            },
            DriverConfig {
                jars: vec![env::var("JDBC_TEST_FIXTURE_JAR").unwrap().into()],
                class_name: "CallableDriver".into(),
            },
            ConnectOptions {
                url: format!("jdbc:oracle:thin:@//localhost:1521/{suffix}"),
                properties: BTreeMap::new(),
                connect_timeout: Duration::from_secs(5),
            },
        )
        .unwrap();
        let request = CallRequest {
            name: vec!["FIXTURE".into(), "READ_ROWS".into()],
            has_return: false,
            parameters: (1..=3)
                .map(|index| CallParameter {
                    index,
                    direction: ParameterMode::Out,
                    value: None,
                    sql_type: if index == 3 { 2 } else { 2012 },
                    scale_or_length: 0,
                    type_name: None,
                })
                .collect(),
        };
        if suffix == "cancelwrapped" {
            let handle = s.cancellation_handle();
            let controller = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(150));
                handle.cancel().unwrap();
            });
            let error = s.call(&request, ExecuteOptions::default()).unwrap_err();
            controller.join().unwrap();
            assert_eq!(error.kind, ErrorKind::Cancelled);
            assert_eq!(error.vendor_code, Some(604));
            assert_eq!(error.sql_state.as_deref(), Some("60000"));
            continue;
        }
        let call = s
            .call(
                &request,
                ExecuteOptions {
                    page_rows: 1,
                    ..ExecuteOptions::default()
                },
            )
            .unwrap();
        let CallValue::Cursor { result_id: a, .. } = call.outputs[0].value else {
            panic!("cursor")
        };
        let CallValue::Cursor { result_id: b, .. } = call.outputs[1].value else {
            panic!("cursor")
        };
        assert!(matches!(&call.outputs[2].value,CallValue::Scalar(Value::Decimal(v))if v=="1"));
        assert!(s.fetch_call(a, 1).unwrap().has_more);
        if suffix == "closefail" {
            let error = s.close_call_cursor(a).unwrap_err();
            assert_eq!(error.vendor_code, Some(80));
            let next = s.call(&request, ExecuteOptions::default()).unwrap();
            s.close_call(next.call_id).unwrap();
            continue;
        }
        s.close_call_cursor(a).unwrap();
        for n in 1..=3 {
            let page = s.fetch_call(b, 1).unwrap();
            assert_eq!(page.rows[0][0], Value::Int32(n));
            assert_eq!(page.has_more, n < 3);
        }
        s.close_call(call.call_id).unwrap();
        let call = s.call(&request, ExecuteOptions::default()).unwrap();
        assert!(matches!(&call.outputs[2].value,CallValue::Scalar(Value::Decimal(v))if v=="2"));
        s.close_call(call.call_id).unwrap();
    }
}

#[test]
#[ignore = "requires built Java fixture JAR"]
fn generic_driver_bootstrap_probes_without_claiming_vendor_certification() {
    for (mode, state) in [
        ("manualsupported", TransactionState::ManualIdle),
        ("autosupported", TransactionState::AutoCommit),
    ] {
        let s = worksheet_fixture(mode, TransactionMode::ManualWhenSupported).unwrap();
        assert_eq!(s.state().transaction, state);
        assert_eq!(s.capabilities().transactions, Support::Unknown);
    }
}
