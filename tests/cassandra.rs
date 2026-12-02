//! Subset of scalar CQL executed by the ING Cassandra JDBC driver.
use jdbc_for_rust::*;
use std::{env, time::Duration};

#[test]
#[ignore = "requires the isolated Cassandra node and JDBC bundle"]
fn cassandra_scalar_values_keyspace_and_transaction_capability() {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        startup_timeout: Duration::from_secs(30),
        ..Default::default()
    };
    let mut session = Session::connect(
        runtime,
        DriverConfig {
            jars: vec![env::var("JDBC_TEST_CASSANDRA_JAR").unwrap().into()],
            class_name: "com.ing.data.cassandra.jdbc.CassandraDriver".into(),
        },
        ConnectOptions {
            url: env::var("JDBC_TEST_CASSANDRA_URL").unwrap(),
            properties: Default::default(),
            connect_timeout: Duration::from_secs(60),
        },
    )
    .unwrap();
    assert_eq!(session.capabilities().transactions, Support::Unsupported);
    assert_eq!(
        session.set_auto_commit(false).unwrap_err().kind,
        ErrorKind::Unsupported
    );
    assert_eq!(session.state().transaction, TransactionState::AutoCommit);
    let options = ExecuteOptions::default();
    let select = session
        .execute(
            "SELECT release_version FROM system.local",
            &[],
            options.clone(),
        )
        .unwrap();
    assert!(
        matches!(select, QueryResult::Rows { page, .. } if page.rows == vec![vec![Value::Text("5.0.9".into())]])
    );
    let params = [
        Parameter {
            index: 1,
            value: Value::Int32(7),
            sql_type: 4,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 2,
            value: Value::Text("워크시트 😀".into()),
            sql_type: 12,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 3,
            value: Value::Int64(i64::MAX),
            sql_type: -5,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 4,
            value: Value::Null,
            sql_type: 12,
            scale_or_length: 0,
            type_name: None,
        },
    ];
    session
        .execute(
            "INSERT INTO notes (id, label, amount, missing) VALUES (?, ?, ?, ?)",
            &params,
            options.clone(),
        )
        .unwrap();
    let select = session
        .execute(
            "SELECT label, amount, missing FROM notes WHERE id = ?",
            &params[..1],
            options.clone(),
        )
        .unwrap();
    assert!(
        matches!(select, QueryResult::Rows { page, .. } if page.rows == vec![vec![Value::Text("워크시트 😀".into()), Value::Int64(i64::MAX), Value::Null]])
    );
    let page = session
        .execute(
            "SELECT id FROM notes",
            &[],
            ExecuteOptions {
                row_limit: 1,
                page_rows: 1,
                ..options.clone()
            },
        )
        .unwrap();
    assert!(
        matches!(page, QueryResult::Rows { page, .. } if page.rows.len() == 1 && page.limit_reached && !page.has_more)
    );
    let paged = session
        .execute(
            "SELECT id FROM notes",
            &[],
            ExecuteOptions {
                page_rows: 1,
                row_limit: 10,
                ..options.clone()
            },
        )
        .unwrap();
    let QueryResult::Rows {
        result_id, page, ..
    } = paged
    else {
        panic!("expected rows")
    };
    assert_eq!(page.rows.len(), 1);
    assert!(page.has_more);
    let next = session.fetch(result_id, 1).unwrap();
    assert_eq!(next.rows.len(), 1);
    assert!(!next.has_more);
    assert!(!next.limit_reached);
    let oversized = session
        .execute(
            "SELECT label FROM notes WHERE id = ?",
            &params[..1],
            ExecuteOptions {
                max_cell_bytes: 8,
                ..options.clone()
            },
        )
        .unwrap_err();
    assert_eq!(oversized.kind, ErrorKind::ValueTooLarge);
    assert_eq!(session.state().connection, ConnectionState::Ready);
    let tables = session
        .metadata(
            MetadataRequest::Tables {
                catalog: None,
                schema_pattern: Some("workbench".into()),
                table_pattern: Some("notes".into()),
                types: vec![],
            },
            options,
        )
        .unwrap();
    assert!(
        matches!(tables, QueryResult::Rows { page, .. } if page.rows.iter().flatten().any(|value| value == &Value::Text("notes".into())))
    );
    session.close(ClosePolicy::RejectIfPending).unwrap();
}
