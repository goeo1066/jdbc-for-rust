//! Real pgJDBC TLS validation. Separate fixture variables avoid silently skipping.
use jdbc_for_rust::*;
use std::{collections::BTreeMap, env, time::Duration};
fn options(ca: String, url: String) -> (RuntimeConfig, DriverConfig, ConnectOptions) {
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
        ("user".into(), env::var("JDBC_TEST_USER").unwrap()),
        ("password".into(), env::var("JDBC_TEST_PASSWORD").unwrap()),
        ("sslmode".into(), "verify-full".into()),
        ("sslrootcert".into(), ca),
    ]);
    (
        runtime,
        driver,
        ConnectOptions {
            url,
            properties,
            connect_timeout: Duration::from_secs(15),
        },
    )
}
#[test]
#[ignore = "requires TLS server fixture and JDBC_TEST_UNTRUSTED_CA/JDBC_TEST_MISMATCH_URL"]
fn verify_full_accepts_trusted_identity_and_rejects_wrong_ca_and_hostname() {
    let url = env::var("JDBC_TEST_URL").unwrap();
    let trusted = env::var("JDBC_TEST_SSLROOTCERT").unwrap();
    let (r, d, c) = options(trusted.clone(), url.clone());
    let mut session = Session::connect(r, d, c).unwrap();
    match session
        .execute(
            "SELECT ssl FROM pg_stat_ssl WHERE pid=pg_backend_pid()",
            &[],
            ExecuteOptions::default(),
        )
        .unwrap()
    {
        QueryResult::Rows { page, .. } => assert_eq!(page.rows, vec![vec![Value::Boolean(true)]]),
        _ => panic!("expected TLS status"),
    };
    session.close(ClosePolicy::RollbackPending).unwrap();
    for (ca, target) in [
        (env::var("JDBC_TEST_UNTRUSTED_CA").unwrap(), url),
        (trusted, env::var("JDBC_TEST_MISMATCH_URL").unwrap()),
    ] {
        let (r, d, c) = options(ca, target);
        let error = match Session::connect(r, d, c) {
            Ok(_) => panic!("invalid TLS identity accepted"),
            Err(error) => error,
        };
        assert!(matches!(
            error.kind,
            ErrorKind::Database | ErrorKind::Timeout
        ));
        assert!(
            error
                .sql_state
                .as_ref()
                .is_some_and(|state| state.starts_with("08")),
            "TLS failure must preserve connection SQLState"
        );
        assert!(!format!("{error:?}").contains(&env::var("JDBC_TEST_PASSWORD").unwrap()));
    }
}
