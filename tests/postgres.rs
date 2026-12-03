//! Real JDBC tests. Run explicitly with --ignored and JDBC_TEST_* configuration.
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    env, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
fn config() -> (RuntimeConfig, DriverConfig, ConnectOptions) {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA").expect("JDBC_TEST_JAVA").into(),
        worker_jar: env::var("JDBC_TEST_WORKER")
            .expect("JDBC_TEST_WORKER")
            .into(),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![
            env::var("JDBC_TEST_DRIVER_JAR")
                .expect("JDBC_TEST_DRIVER_JAR")
                .into(),
        ],
        class_name: "org.postgresql.Driver".into(),
    };
    let mut properties = BTreeMap::from([
        (
            "user".into(),
            env::var("JDBC_TEST_USER").expect("JDBC_TEST_USER"),
        ),
        (
            "password".into(),
            env::var("JDBC_TEST_PASSWORD").expect("JDBC_TEST_PASSWORD"),
        ),
    ]);
    if let Ok(ca) = env::var("JDBC_TEST_SSLROOTCERT") {
        properties.insert("sslmode".into(), "verify-full".into());
        properties.insert("sslrootcert".into(), ca);
    }
    (
        runtime,
        driver,
        ConnectOptions {
            url: env::var("JDBC_TEST_URL").expect("JDBC_TEST_URL"),
            properties,
            connect_timeout: Duration::from_secs(10),
        },
    )
}
fn session() -> Session {
    let (r, d, c) = config();
    Session::connect(r, d, c).unwrap()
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
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn real_types_parameters_and_metadata() {
    let mut s = session();
    let r = rows(
        &mut s,
        "SELECT NULL::text, ''::text, '한글😀'::text, 9223372036854775807::bigint, '-9223372036854775808'::bigint, 123456789012345678901234567890.12300::numeric, true, DATE '2026-12-03', TIME '12:34:56.123456', TIMESTAMP '2026-12-03 12:34:56.123456', TIMESTAMPTZ '2026-12-03 12:34:56.123456+09', decode('00ff','hex')",
    );
    assert_eq!(r[0][0], Value::Null);
    assert_eq!(r[0][1], Value::Text("".into()));
    assert_eq!(r[0][2], Value::Text("한글😀".into()));
    assert_eq!(r[0][3], Value::Int64(i64::MAX));
    assert_eq!(r[0][4], Value::Int64(i64::MIN));
    assert_eq!(
        r[0][5],
        Value::Decimal("123456789012345678901234567890.12300".into())
    );
    assert_eq!(r[0][6], Value::Boolean(true));
    assert_eq!(r[0][7], Value::Date("2026-12-03".into()));
    assert_eq!(r[0][8], Value::Time("12:34:56.123456".into()));
    assert_eq!(
        r[0][9],
        Value::Timestamp("2026-12-03T12:34:56.123456".into())
    );
    assert!(matches!(&r[0][10], Value::TimestampTz(_)));
    assert_eq!(r[0][11], Value::Bytes(vec![0, 255]));
    let params = vec![
        Parameter {
            index: 1,
            value: Value::Text("'; DROP TABLE x; -- 한글".into()),
            sql_type: 12,
            scale_or_length: 0,
            type_name: None,
        },
        Parameter {
            index: 2,
            value: Value::Decimal("12345678901234567890.12300".into()),
            sql_type: 3,
            scale_or_length: 5,
            type_name: None,
        },
        Parameter {
            index: 3,
            value: Value::Null,
            sql_type: 12,
            scale_or_length: 0,
            type_name: None,
        },
    ];
    match s
        .execute(
            "SELECT ?::text, ?::numeric, ?::text",
            &params,
            ExecuteOptions::default(),
        )
        .unwrap()
    {
        QueryResult::Rows { page, .. } => assert_eq!(
            page.rows[0],
            params.iter().map(|p| p.value.clone()).collect::<Vec<_>>()
        ),
        _ => panic!(),
    }
    update(
        &mut s,
        "CREATE TEMP TABLE \"test_%_한글\" (id bigint PRIMARY KEY, value numeric(30,5))",
    );
    let meta = s
        .metadata(
            MetadataRequest::Columns {
                catalog: None,
                schema_pattern: None,
                table_pattern: Some("test\\_\\%\\_한글".into()),
                column_pattern: None,
            },
            ExecuteOptions::default(),
        )
        .unwrap();
    match meta {
        QueryResult::Rows { page, .. } => assert_eq!(page.rows.len(), 2),
        _ => panic!(),
    }
    s.close(ClosePolicy::RollbackPending).unwrap();
    assert_eq!(s.state().connection, ConnectionState::Closed);
}
#[test]
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn paging_caps_large_cell_and_session_ownership() {
    let mut s = session();
    assert_eq!(s.capabilities().streaming, Support::Unknown);
    s.set_auto_commit(false).unwrap();
    let options = ExecuteOptions {
        page_rows: 37,
        row_limit: 101,
        fetch_size: 17,
        ..ExecuteOptions::default()
    };
    let (id, mut page) = match s
        .execute("SELECT generate_series(1,1000000)", &[], options)
        .unwrap()
    {
        QueryResult::Rows {
            result_id, page, ..
        } => (result_id, page),
        _ => panic!(),
    };
    let mut count = page.rows.len();
    assert!(page.has_more);
    assert_eq!(s.commit().unwrap_err().kind, ErrorKind::Busy);
    let mut other = session();
    assert!(other.fetch(id, 10).is_err());
    while page.has_more {
        page = s.fetch(id, 37).unwrap();
        assert!(page.rows.len() <= 37);
        count += page.rows.len();
    }
    assert_eq!(count, 101);
    assert!(page.limit_reached);
    s.close_result(id).unwrap();
    s.rollback().unwrap();
    let exact = ExecuteOptions {
        page_rows: 10,
        row_limit: 10,
        ..ExecuteOptions::default()
    };
    match s
        .execute("SELECT generate_series(1,10)", &[], exact)
        .unwrap()
    {
        QueryResult::Rows { page, .. } => {
            assert!(!page.has_more);
            assert!(!page.limit_reached);
        }
        _ => panic!(),
    };
    s.rollback().unwrap();
    let capped = ExecuteOptions {
        page_rows: 1,
        row_limit: 1,
        max_cell_bytes: 16,
        max_page_bytes: 1024,
        ..ExecuteOptions::default()
    };
    match s.execute("SELECT CASE WHEN i=1 THEN 'ok' ELSE repeat('x',1000000) END FROM generate_series(1,2) AS i",&[],capped).unwrap(){
        QueryResult::Rows{page,..}=>{assert_eq!(page.rows,vec![vec![Value::Text("ok".into())]]);assert!(page.limit_reached);},_=>panic!("rows expected")
    }
    s.rollback().unwrap();
    let tiny = ExecuteOptions {
        max_cell_bytes: 16,
        max_page_bytes: 1024,
        ..ExecuteOptions::default()
    };
    let error = s
        .execute("SELECT repeat('x',10000)", &[], tiny)
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::ValueTooLarge);
    s.rollback().unwrap();
    assert_eq!(rows(&mut s, "SELECT 1"), vec![vec![Value::Int32(1)]]);
}
#[test]
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn transaction_visibility_and_close_rollback() {
    let mut a = session();
    let mut observer = session();
    let name = format!(
        "jdbc_test_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    update(&mut a, &format!("CREATE TABLE {name} (id integer)"));
    a.set_auto_commit(false).unwrap();
    update(&mut a, &format!("INSERT INTO {name} VALUES (1)"));
    assert_eq!(
        rows(&mut observer, &format!("SELECT count(*) FROM {name}"))[0][0],
        Value::Int64(0)
    );
    assert!(a.set_auto_commit(true).is_err());
    assert!(a.close(ClosePolicy::RejectIfPending).is_err());
    a.commit().unwrap();
    assert_eq!(
        rows(&mut observer, &format!("SELECT count(*) FROM {name}"))[0][0],
        Value::Int64(1)
    );
    update(&mut a, &format!("INSERT INTO {name} VALUES (2)"));
    a.rollback().unwrap();
    assert_eq!(
        rows(&mut observer, &format!("SELECT count(*) FROM {name}"))[0][0],
        Value::Int64(1)
    );
    update(&mut a, &format!("INSERT INTO {name} VALUES (3)"));
    a.close(ClosePolicy::RollbackPending).unwrap();
    assert_eq!(
        rows(&mut observer, &format!("SELECT count(*) FROM {name}"))[0][0],
        Value::Int64(1)
    );
    update(&mut observer, &format!("DROP TABLE {name}"));
}
#[test]
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn cancellation_timeout_and_force_close() {
    let mut s = session();
    let cancel = s.cancellation_handle();
    let start = Instant::now();
    let worker = thread::spawn(move || {
        let error = s
            .execute("SELECT pg_sleep(30)", &[], ExecuteOptions::default())
            .unwrap_err();
        (s, error)
    });
    thread::sleep(Duration::from_millis(500));
    let receipt = cancel.cancel().unwrap();
    assert_eq!(receipt.status, CancelStatus::Requested);
    let (mut s, error) = worker.join().unwrap();
    assert_eq!(error.kind, ErrorKind::Cancelled);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(rows(&mut s, "SELECT 1")[0][0], Value::Int32(1));
    let error = s
        .execute(
            "SELECT pg_sleep(30)",
            &[],
            ExecuteOptions {
                query_timeout: Duration::from_secs(1),
                ..ExecuteOptions::default()
            },
        )
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert_eq!(error.sql_state.as_deref(), Some("57014"));
    let killer = s.cancellation_handle();
    let worker = thread::spawn(move || {
        let error = s
            .execute("SELECT pg_sleep(30)", &[], ExecuteOptions::default())
            .unwrap_err();
        (s, error)
    });
    thread::sleep(Duration::from_millis(300));
    killer.force_close().unwrap();
    let (s, error) = worker.join().unwrap();
    assert!(!error.outcome_known);
    assert_eq!(s.state().connection, ConnectionState::Broken);
}
#[test]
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn errors_redaction_and_repeated_cleanup() {
    let (r, d, mut c) = config();
    c.properties
        .insert("password".into(), "secret-canary-invalid-password".into());
    let error = match Session::connect(r, d, c) {
        Ok(_) => panic!("bad auth accepted"),
        Err(e) => e,
    };
    assert!(!format!("{error:?}").contains("secret-canary"));
    assert_eq!(error.sql_state.as_deref(), Some("28P01"));
    for _ in 0..10 {
        let mut s = session();
        assert_eq!(rows(&mut s, "SELECT 1")[0][0], Value::Int32(1));
        let e = s
            .execute(
                "SELECT definitely_missing_column",
                &[],
                ExecuteOptions::default(),
            )
            .unwrap_err();
        assert_eq!(e.sql_state.as_deref(), Some("42703"));
        s.close(ClosePolicy::RollbackPending).unwrap();
    }
}

#[test]
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn document_values_preserve_text_types_and_budgets() {
    let mut s = session();
    let doc = r#"{ "n":123456789012345678901234567890.123456789, "u":"한글😀", "d":1, "d":2 }"#;
    let sql = format!(
        "SELECT $doc${doc}$doc$::json AS j, $doc${doc}$doc$::jsonb AS jb, ($doc${doc}$doc$::jsonb)::text AS expected, 'A0EEBC99-9C0B-4EF8-BB6D-6BB9BD380A11'::uuid AS id, NULL::json AS absent, 'null'::json AS literal_null"
    );
    let (columns, page) = match s.execute(&sql, &[], ExecuteOptions::default()).unwrap() {
        QueryResult::Rows { columns, page, .. } => (columns, page),
        _ => panic!("rows expected"),
    };
    for (index, name) in [
        (0, "json"),
        (1, "jsonb"),
        (3, "uuid"),
        (4, "json"),
        (5, "json"),
    ] {
        assert_eq!(columns[index].jdbc_type, 1111);
        assert_eq!(columns[index].type_name, name);
    }
    assert_eq!(page.rows[0][0], Value::Text(doc.into()));
    assert_eq!(page.rows[0][1], page.rows[0][2]); // Server representation, not client JSON reserialization.
    assert!(
        matches!(&page.rows[0][1],Value::Text(text) if text.contains("123456789012345678901234567890.123456789"))
    );
    assert_eq!(
        page.rows[0][3],
        Value::Text("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11".into())
    );
    assert_eq!(page.rows[0][4], Value::Null);
    assert_eq!(page.rows[0][5], Value::Text("null".into()));
    for kind in ["json", "jsonb"] {
        let sql = format!(
            "SELECT json_build_object('payload',repeat('x',700))::{kind} FROM generate_series(1,3)"
        );
        let options = ExecuteOptions {
            page_rows: 10,
            max_cell_bytes: 1000,
            max_page_bytes: 1100,
            ..ExecuteOptions::default()
        };
        let (id, mut page) = match s.execute(&sql, &[], options).unwrap() {
            QueryResult::Rows {
                result_id, page, ..
            } => (result_id, page),
            _ => panic!("rows expected"),
        };
        let mut count = 0;
        loop {
            assert_eq!(page.rows.len(), 1);
            assert!(serde_json::to_vec(&page.rows).unwrap().len() <= 1100);
            count += page.rows.len();
            if !page.has_more {
                break;
            }
            page = s.fetch(id, 10).unwrap();
        }
        assert_eq!(count, 3);
        let error = s
            .execute(
                &sql,
                &[],
                ExecuteOptions {
                    max_cell_bytes: 128,
                    max_page_bytes: 1100,
                    ..ExecuteOptions::default()
                },
            )
            .unwrap_err();
        assert_eq!(error.kind, ErrorKind::ValueTooLarge);
        assert_eq!(rows(&mut s, "SELECT 1"), vec![vec![Value::Int32(1)]]);
    }
    // Unlisted vendor objects must never acquire an arbitrary toString fallback.
    assert_eq!(
        s.execute("SELECT point(1,2)", &[], ExecuteOptions::default())
            .unwrap_err()
            .kind,
        ErrorKind::Unsupported
    );
    assert_eq!(rows(&mut s, "SELECT 1"), vec![vec![Value::Int32(1)]]);
    s.close(ClosePolicy::RollbackPending).unwrap();
}

#[test]
#[ignore = "requires a real PostgreSQL JDBC test database"]
fn streaming_capability_tracks_explicit_manual_mode() {
    let mut s = session();
    assert_eq!(s.capabilities().streaming, Support::Unknown);
    s.set_auto_commit(false).unwrap();
    assert_eq!(s.capabilities().streaming, Support::Supported);
    s.set_auto_commit(true).unwrap();
    assert_eq!(s.capabilities().streaming, Support::Unknown);
    s.close(ClosePolicy::RollbackPending).unwrap();
}

#[test]
#[ignore = "requires real PostgreSQL JDBC test database"]
fn worksheet_bootstrap_and_apply_rollback_preserve_pending_work() {
    let name = format!(
        "jdbc_apply_{}_{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    let mut observer = session();
    update(
        &mut observer,
        &format!("CREATE TABLE {name}(a int,b int,v numeric,w text,PRIMARY KEY(a,b),CHECK(v>=0))"),
    );
    update(
        &mut observer,
        &format!("INSERT INTO {name} VALUES(1,2,10,NULL),(2,3,20,'base')"),
    );
    let (r, d, c) = config();
    let mut writer =
        Session::connect_with_mode(r, d, c, TransactionMode::ManualWhenSupported).unwrap();
    assert_eq!(writer.state().transaction, TransactionState::ManualIdle);
    assert_eq!(
        writer.worksheet_capabilities().unwrap().savepoints,
        Support::Supported
    );
    update(
        &mut writer,
        &format!("INSERT INTO {name} VALUES(9,9,99,'prior')"),
    );
    let item = |old: &str, new: &str| TypedUpdate {
        sql: format!("UPDATE {name} SET v=? WHERE a=? AND b=? AND v=? AND w IS NULL"),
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
        writer
            .apply_updates(
                &[item("10", "11"), item("missing", "12")],
                ExecuteOptions::default()
            )
            .unwrap_err()
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(
        rows(&mut writer, &format!("SELECT v FROM {name} WHERE a=1"))[0][0],
        Value::Decimal("10".into())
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
    assert_eq!(error.sql_state.as_deref(), Some("23514"));
    assert_eq!(writer.state().transaction, TransactionState::ManualActive);
    assert_eq!(
        rows(&mut writer, &format!("SELECT v FROM {name} WHERE a=1"))[0][0],
        Value::Decimal("10".into())
    );
    assert_eq!(
        rows(&mut writer, &format!("SELECT v FROM {name} WHERE a=9")).len(),
        1
    );
    assert!(rows(&mut observer, &format!("SELECT v FROM {name} WHERE a=9")).is_empty());
    assert_eq!(
        writer
            .apply_updates(&[item("10", "9007199254740993")], ExecuteOptions::default())
            .unwrap(),
        ApplyOutcome::Applied { rows: 1 }
    );
    assert_eq!(
        rows(&mut observer, &format!("SELECT v FROM {name} WHERE a=1"))[0][0],
        Value::Decimal("10".into())
    );
    writer.commit().unwrap();
    assert_eq!(
        rows(&mut observer, &format!("SELECT v FROM {name} WHERE a=1"))[0][0],
        Value::Decimal("9007199254740993".into())
    );
    writer.close(ClosePolicy::RollbackPending).unwrap();
    update(&mut observer, &format!("DROP TABLE {name}"));
}
