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
    session.close(ClosePolicy::RollbackPending).unwrap();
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
