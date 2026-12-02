//! Opt-in Oracle 19c/26ai endpoint suite. Absence of endpoints is not a pass.
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    env,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
fn connect() -> Session {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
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
    Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url: env::var("JDBC_TEST_ORACLE_URL").unwrap(),
            properties,
            connect_timeout: Duration::from_secs(10),
        },
    )
    .unwrap()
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
