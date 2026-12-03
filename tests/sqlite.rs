//! Real SQLite file-based JDBC integration, separate from PostgreSQL evidence.
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    env, fs,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
fn connect(path: &Path) -> Session {
    connect_mode(path, TransactionMode::AutoCommit)
}
fn connect_mode(path: &Path, mode: TransactionMode) -> Session {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").expect("JDBC_TEST_JAVA").into(),
        worker_jar: env::var("JDBC_TEST_WORKER")
            .expect("JDBC_TEST_WORKER")
            .into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![
            env::var("JDBC_TEST_SQLITE_JAR")
                .expect("JDBC_TEST_SQLITE_JAR")
                .into(),
        ],
        class_name: "org.sqlite.JDBC".into(),
    };
    Session::connect_with_mode(
        runtime,
        driver,
        ConnectOptions {
            url: format!("jdbc:sqlite:{}", path.display()),
            properties: BTreeMap::new(),
            connect_timeout: Duration::from_secs(10),
        },
        mode,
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
#[ignore = "requires JDBC_TEST_SQLITE_JAR and built Java worker"]
fn sqlite_file_types_transactions_paging_metadata_and_cleanup() {
    let dir = env::temp_dir().join(format!(
        "jdbc-sqlite-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("데이터 with spaces.sqlite");
    let mut a = connect(&file);
    assert_eq!(a.dialect(), SqlDialect::SQLite);
    update(
        &mut a,
        "CREATE TABLE items (id INTEGER PRIMARY KEY, value TEXT, data BLOB)",
    );
    let params = [
        Parameter {
            index: 1,
            value: Value::Int64(i64::MAX),
            sql_type: -5,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 2,
            value: Value::Text("한글😀".into()),
            sql_type: 12,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 3,
            value: Value::Bytes(vec![0, 255, 1]),
            sql_type: -3,
            scale_or_length: 0,
            type_name: None,
        },
    ];
    assert!(matches!(
        a.execute(
            "INSERT INTO items VALUES (?, ?, ?)",
            &params,
            ExecuteOptions::default()
        )
        .unwrap(),
        QueryResult::Update { affected: Some(1) }
    ));
    assert_eq!(
        rows(&mut a, "SELECT id,value,data,NULL FROM items")[0],
        vec![
            Value::Int64(i64::MAX),
            Value::Text("한글😀".into()),
            Value::Bytes(vec![0, 255, 1]),
            Value::Null
        ]
    );
    let mut observer = connect(&file);
    a.set_auto_commit(false).unwrap();
    update(&mut a, "INSERT INTO items VALUES (1,'pending',NULL)");
    assert_eq!(
        rows(&mut observer, "SELECT count(*) FROM items")[0][0],
        Value::Int32(1)
    );
    a.rollback().unwrap();
    assert_eq!(
        rows(&mut observer, "SELECT count(*) FROM items")[0][0],
        Value::Int32(1)
    );
    update(&mut a, "INSERT INTO items VALUES (2,'committed',NULL)");
    a.commit().unwrap();
    assert_eq!(
        rows(&mut observer, "SELECT count(*) FROM items")[0][0],
        Value::Int32(2)
    );
    a.set_auto_commit(true).unwrap();
    let (id,mut page)=match a.execute("WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000) SELECT x FROM n",&[],ExecuteOptions{page_rows:17,row_limit:50,..ExecuteOptions::default()}).unwrap(){QueryResult::Rows{result_id,page,..}=>(result_id,page),_=>panic!()};
    let mut count = page.rows.len();
    while page.has_more {
        page = a.fetch(id, 17).unwrap();
        count += page.rows.len();
    }
    assert_eq!(count, 50);
    assert!(page.limit_reached);
    match a
        .metadata(
            MetadataRequest::Columns {
                catalog: None,
                schema_pattern: None,
                table_pattern: Some("items".into()),
                column_pattern: None,
            },
            ExecuteOptions::default(),
        )
        .unwrap()
    {
        QueryResult::Rows { page, .. } => assert_eq!(page.rows.len(), 3),
        _ => panic!(),
    }
    assert!(
        a.execute(
            "SELECT 1; DELETE FROM items",
            &[],
            ExecuteOptions::default()
        )
        .is_err()
    );
    for request in [
        MetadataRequest::Tables {
            catalog: None,
            schema_pattern: None,
            table_pattern: Some("items".into()),
            types: vec!["TABLE".into()],
        },
        MetadataRequest::PrimaryKeys {
            catalog: None,
            schema: "".into(),
            table: "items".into(),
        },
    ] {
        match a.metadata(request, ExecuteOptions::default()).unwrap() {
            QueryResult::Rows { page, .. } => assert_eq!(page.rows.len(), 1),
            _ => panic!("metadata rows expected"),
        }
    }
    a.close(ClosePolicy::RollbackPending).unwrap();
    observer.close(ClosePolicy::RollbackPending).unwrap();
    drop(a);
    drop(observer);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
#[ignore = "requires JDBC_TEST_SQLITE_JAR and built Java worker"]
fn sqlite_cancellation_deadline_and_session_reuse() {
    use std::{thread, time::Instant};
    let dir = env::temp_dir().join(format!(
        "jdbc-sqlite-cancel-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("cancel.sqlite");
    let mut s = connect(&file);
    let sql = "WITH RECURSIVE n(x) AS (VALUES(1) UNION ALL SELECT x+1 FROM n WHERE x<1000000000) SELECT sum(x) FROM n";
    let control = s.cancellation_handle();
    let start = Instant::now();
    let worker = thread::spawn(move || {
        let result = s.execute(sql, &[], ExecuteOptions::default());
        (s, result)
    });
    thread::sleep(Duration::from_millis(150));
    assert_eq!(control.cancel().unwrap().status, CancelStatus::Requested);
    let (mut s, result) = worker.join().unwrap();
    let error = result.unwrap_err();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert_eq!(error.vendor_code, Some(9));
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(rows(&mut s, "SELECT 1"), vec![vec![Value::Int32(1)]]);
    let start = Instant::now();
    let error = s
        .execute(
            sql,
            &[],
            ExecuteOptions {
                query_timeout: Duration::from_millis(300),
                ..ExecuteOptions::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert_eq!(error.vendor_code, Some(9));
    assert!(start.elapsed() < Duration::from_secs(3));
    assert_eq!(rows(&mut s, "SELECT 1"), vec![vec![Value::Int32(1)]]);
    // Exercise cancel during statement setup, before SQLite starts its VM. SQLite can
    // reset an earlier interrupt; the worker must retain intent until this operation ends.
    for _ in 0..12 {
        let control = s.cancellation_handle();
        let task = thread::spawn(move || {
            let result = s.execute(
                sql,
                &[],
                ExecuteOptions {
                    query_timeout: Duration::from_secs(2),
                    ..ExecuteOptions::default()
                },
            );
            (s, result)
        });
        let started = Instant::now();
        loop {
            if control.cancel().unwrap().status == CancelStatus::Requested {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(2));
            thread::yield_now();
        }
        let (returned, result) = task.join().unwrap();
        s = returned;
        assert_eq!(result.unwrap_err().kind, ErrorKind::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(rows(&mut s, "SELECT 2"), vec![vec![Value::Int32(2)]]);
    }
    for _ in 0..25 {
        let control = s.cancellation_handle();
        let worker = thread::spawn(move || {
            let result = s.execute("SELECT 1", &[], ExecuteOptions::default());
            (s, result)
        });
        let _ = control.cancel();
        let (returned, _) = worker.join().unwrap();
        s = returned;
        assert_eq!(rows(&mut s, "SELECT 2"), vec![vec![Value::Int32(2)]]);
    }
    s.close(ClosePolicy::RollbackPending).unwrap();
    drop(s);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "requires JDBC_TEST_SQLITE_JAR and built Java worker"]
fn sqlite_json_text_remains_lexical_and_bounded() {
    let file = env::temp_dir().join(format!(
        "jdbc-json-{}-{}.sqlite",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut s = connect(&file);
    update(&mut s, "CREATE TABLE documents (body TEXT)");
    let doc = r#"{ "n":123456789012345678901234567890.123456789, "u":"한글😀", "d":1, "d":2 }"#;
    let param = Parameter {
        index: 1,
        value: Value::Text(doc.into()),
        sql_type: 12,
        scale_or_length: 0,
        type_name: None,
    };
    s.execute(
        "INSERT INTO documents VALUES (?)",
        &[param],
        ExecuteOptions::default(),
    )
    .unwrap();
    let (columns, page) = match s
        .execute(
            "SELECT body, NULL, json('null') FROM documents",
            &[],
            ExecuteOptions::default(),
        )
        .unwrap()
    {
        QueryResult::Rows { columns, page, .. } => (columns, page),
        _ => panic!("rows expected"),
    };
    assert_eq!(columns[0].jdbc_type, 12);
    assert_eq!(columns[0].type_name.to_lowercase(), "text");
    assert_eq!(
        page.rows[0],
        vec![
            Value::Text(doc.into()),
            Value::Null,
            Value::Text("null".into())
        ]
    );
    let error = s
        .execute(
            "SELECT body FROM documents",
            &[],
            ExecuteOptions {
                max_cell_bytes: 32,
                max_page_bytes: 1024,
                ..ExecuteOptions::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ValueTooLarge);
    assert_eq!(rows(&mut s, "SELECT 1"), vec![vec![Value::Int32(1)]]);
    s.close(ClosePolicy::RollbackPending).unwrap();
    drop(s);
    fs::remove_file(file).unwrap();
}

#[test]
#[ignore = "requires JDBC_TEST_SQLITE_JAR and built Java worker"]
fn sqlite_failed_transaction_requires_explicit_rollback() {
    let mut s = connect(Path::new(":memory:"));
    update(&mut s, "CREATE TABLE failed_tx(id INTEGER)");
    s.set_auto_commit(false).unwrap();
    update(&mut s, "INSERT INTO failed_tx VALUES(1)");
    assert!(
        s.execute(
            "SELECT absent FROM failed_tx",
            &[],
            ExecuteOptions::default()
        )
        .is_err()
    );
    assert_eq!(s.state().transaction, TransactionState::ManualFailed);
    for sql in ["SELECT 1", "INSERT INTO failed_tx VALUES(2)"] {
        assert_eq!(
            s.execute(sql, &[], ExecuteOptions::default())
                .unwrap_err()
                .kind,
            ErrorKind::InvalidArgument
        );
        assert_eq!(s.state().transaction, TransactionState::ManualFailed);
    }
    assert!(
        s.metadata(MetadataRequest::Catalogs, ExecuteOptions::default())
            .is_err()
    );
    assert!(s.commit().is_err());
    assert!(s.set_auto_commit(false).is_err());
    assert!(s.set_auto_commit(true).is_err());
    assert!(s.close(ClosePolicy::RejectIfPending).is_err());
    assert_eq!(s.state().transaction, TransactionState::ManualFailed);
    s.rollback().unwrap();
    assert_eq!(s.state().transaction, TransactionState::ManualIdle);
    assert_eq!(
        rows(&mut s, "SELECT count(*) FROM failed_tx")[0][0],
        Value::Int32(0)
    );
    s.rollback().unwrap();
    s.close(ClosePolicy::RollbackPending).unwrap();
}

#[test]
#[ignore = "requires JDBC_TEST_SQLITE_JAR and built Java worker"]
fn sqlite_atomic_apply_preserves_prior_work_and_reports_conflicts() {
    let file = env::temp_dir().join(format!(
        "jdbc-apply-{}-{}.sqlite",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut a = connect(&file);
    update(
        &mut a,
        "CREATE TABLE edits (k1 INTEGER, k2 INTEGER, a TEXT, b TEXT, PRIMARY KEY(k1,k2), CHECK(a != 'bad'))",
    );
    update(
        &mut a,
        "INSERT INTO edits VALUES (1,2,'old',NULL),(2,3,'second','b')",
    );
    let mut observer = connect(&file);
    a.close(ClosePolicy::RollbackPending).unwrap();
    let mut a = connect_mode(&file, TransactionMode::ManualWhenSupported);
    assert_eq!(a.state().transaction, TransactionState::ManualIdle);
    assert_eq!(
        a.worksheet_capabilities().unwrap().savepoints,
        Support::Supported
    );
    update(&mut a, "INSERT INTO edits VALUES (9,9,'prior','pending')");
    let item = |id: i32, old: &str, new: &str| TypedUpdate {
        sql: "UPDATE edits SET a=? WHERE k1=? AND k2=? AND a=? AND b IS NULL".into(),
        parameters: vec![
            (Value::Text(new.into()), 12),
            (Value::Int32(id), 4),
            (Value::Int32(2), 4),
            (Value::Text(old.into()), 12),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (value, sql_type))| Parameter {
            index: i as u32 + 1,
            value,
            sql_type,
            scale_or_length: 0,
            type_name: None,
        })
        .collect(),
    };
    let outcome = a
        .apply_updates(
            &[item(1, "old", "first"), item(2, "missing", "second")],
            ExecuteOptions::default(),
        )
        .unwrap();
    assert_eq!(
        outcome,
        ApplyOutcome::Conflict {
            index: 1,
            affected: Some(0)
        }
    );
    assert_eq!(
        rows(&mut a, "SELECT a FROM edits WHERE k1=1")[0][0],
        Value::Text("old".into())
    );
    assert_eq!(rows(&mut a, "SELECT a FROM edits WHERE k1=9").len(), 1);
    assert!(rows(&mut observer, "SELECT a FROM edits WHERE k1=9").is_empty());
    let error = a
        .apply_updates(
            &[item(1, "old", "first"), item(1, "first", "bad")],
            ExecuteOptions::default(),
        )
        .unwrap_err();
    assert!(error.vendor_code.is_some());
    assert_eq!(a.state().transaction, TransactionState::ManualActive);
    assert_eq!(
        rows(&mut a, "SELECT a FROM edits WHERE k1=1")[0][0],
        Value::Text("old".into())
    );
    assert_eq!(
        a.apply_updates(&[item(1, "old", "한글")], ExecuteOptions::default())
            .unwrap(),
        ApplyOutcome::Applied { rows: 1 }
    );
    assert_eq!(
        rows(&mut observer, "SELECT a FROM edits WHERE k1=1")[0][0],
        Value::Text("old".into())
    );
    a.commit().unwrap();
    assert_eq!(
        rows(&mut observer, "SELECT a FROM edits WHERE k1=1")[0][0],
        Value::Text("한글".into())
    );
    a.close(ClosePolicy::RollbackPending).unwrap();
    observer.close(ClosePolicy::RollbackPending).unwrap();
    fs::remove_file(file).unwrap();
}
