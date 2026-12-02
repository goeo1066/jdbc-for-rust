//! Actual Neo4j via the official SQL-to-Cypher translator, explicitly opted in.
use jdbc_for_rust::*;
use std::{collections::BTreeMap, env, time::Duration};
fn connect() -> Session {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
        worker_jar: env::var("JDBC_TEST_WORKER").unwrap().into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_NEO4J_JAR").unwrap().into()],
        class_name: "org.neo4j.jdbc.Neo4jDriver".into(),
    };
    let mut properties = BTreeMap::from([("enableSQLTranslation".into(), "true".into())]);
    for (key, name) in [
        ("user", "JDBC_TEST_NEO4J_USER"),
        ("password", "JDBC_TEST_NEO4J_PASSWORD"),
    ] {
        if let Ok(value) = env::var(name) {
            properties.insert(key.into(), value);
        }
    }
    Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url: env::var("JDBC_TEST_NEO4J_URL").unwrap(),
            properties,
            connect_timeout: Duration::from_secs(60),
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
#[test]
#[ignore = "requires actual Neo4j 5.5+ and official JDBC full-bundle"]
fn neo4j_translated_scalar_metadata_and_transactions() {
    let mut a = connect();
    assert_eq!(a.dialect(), SqlDialect::Generic);
    assert_eq!(rows(&mut a, "SELECT 1 AS value")[0], vec![Value::Int64(1)]);
    assert_eq!(
        rows(
            &mut a,
            "SELECT 9223372036854775807 AS big, '한글' AS text, NULL AS empty"
        )[0],
        vec![
            Value::Int64(i64::MAX),
            Value::Text("한글".into()),
            Value::Null
        ]
    );
    let mut b = connect();
    let label = format!(
        "JdbcTest{:x}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    a.set_auto_commit(false).unwrap();
    a.execute(
        &format!("INSERT INTO {label} (id, name) VALUES (1, 'first')"),
        &[],
        ExecuteOptions::default(),
    )
    .unwrap();
    assert_eq!(
        rows(&mut b, &format!("SELECT count(*) AS n FROM {label}"))[0],
        vec![Value::Int64(0)]
    );
    a.commit().unwrap();
    assert_eq!(
        rows(&mut b, &format!("SELECT count(*) AS n FROM {label}"))[0],
        vec![Value::Int64(1)]
    );
    a.execute(
        &format!("INSERT INTO {label} (id, name) VALUES (2, 'rollback')"),
        &[],
        ExecuteOptions::default(),
    )
    .unwrap();
    a.rollback().unwrap();
    assert_eq!(
        rows(&mut b, &format!("SELECT count(*) AS n FROM {label}"))[0],
        vec![Value::Int64(1)]
    );
    let bound = [
        Parameter {
            index: 1,
            value: Value::Int64(3),
            sql_type: -5,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 2,
            value: Value::Text("한글 ' bound".into()),
            sql_type: 12,
            scale_or_length: 0,
            type_name: None,
        },
    ];
    a.execute(
        &format!("INSERT INTO {label} (id,name) VALUES (?,?)"),
        &bound,
        ExecuteOptions::default(),
    )
    .unwrap();
    a.commit().unwrap();
    assert_eq!(
        rows(&mut b, &format!("SELECT name FROM {label} WHERE id=3"))[0],
        vec![Value::Text("한글 ' bound".into())]
    );
    let capped = b
        .execute(
            &format!("SELECT id FROM {label} ORDER BY id"),
            &[],
            ExecuteOptions {
                page_rows: 1,
                row_limit: 1,
                ..ExecuteOptions::default()
            },
        )
        .unwrap();
    assert!(
        matches!(capped,QueryResult::Rows{ref page,..} if page.rows.len()==1 && page.limit_reached && !page.has_more)
    );
    let metadata = a
        .metadata(
            MetadataRequest::Tables {
                catalog: None,
                schema_pattern: None,
                table_pattern: Some(label.clone()),
                types: vec![],
            },
            ExecuteOptions::default(),
        )
        .unwrap();
    assert!(matches!(metadata,QueryResult::Rows{ref page,..} if !page.rows.is_empty()));
    a.rollback().unwrap();
    a.close(ClosePolicy::RollbackPending).unwrap();
    b.execute(
        &format!("DELETE FROM {label}"),
        &[],
        ExecuteOptions::default(),
    )
    .unwrap();
    b.close(ClosePolicy::RollbackPending).unwrap();
}
