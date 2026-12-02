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
