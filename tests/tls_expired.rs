//! pgJDBC certificate-expiration check against a dedicated TLS negotiation fixture.
use jdbc_for_rust::*;
use std::{collections::BTreeMap, env, time::Duration};
#[test]
#[ignore = "requires the dedicated expired-certificate TLS fixture endpoint"]
fn expired_certificate_is_rejected_before_authentication() {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_DRIVER_JAR").unwrap().into()],
        class_name: "org.postgresql.Driver".into(),
    };
    let properties = BTreeMap::from([
        ("user".into(), "tls-test".into()),
        ("password".into(), "not-used-before-auth".into()),
        ("sslmode".into(), "verify-full".into()),
        (
            "sslrootcert".into(),
            env::var("JDBC_TEST_SSLROOTCERT").unwrap(),
        ),
    ]);
    let options = ConnectOptions {
        url: env::var("JDBC_TEST_EXPIRED_URL").unwrap(),
        properties,
        connect_timeout: Duration::from_secs(15),
    };
    let error = match Session::connect(runtime, driver, options) {
        Ok(_) => panic!("expired server certificate accepted"),
        Err(error) => error,
    };
    assert_eq!(error.sql_state.as_deref(), Some("08006"));
    let message = error.message.to_lowercase();
    assert!(
        message.contains("validity") || message.contains("expired") || message.contains("notafter"),
        "expected expiration diagnostic, got category {:?}",
        error.kind
    );
}
