//! Actual Java/driver loading through Unicode, spaces and long Windows paths.
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    env, fs,
    path::PathBuf,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

#[test]
#[ignore = "requires the real native PostgreSQL TLS fixture"]
fn canonical_java_worker_and_long_unicode_driver_paths() {
    let root = env::temp_dir().join(format!(
        "jdbc 경로 with spaces-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let mut directory = root.clone();
    for _ in 0..5 {
        directory.push("long directory segment for native JDBC validation");
    }
    fs::create_dir_all(&directory).unwrap();
    let source_worker = PathBuf::from(env::var("JDBC_TEST_WORKER").unwrap());
    let worker = root.join("jdbc-worker.jar");
    fs::copy(&source_worker, &worker).unwrap();
    fs::create_dir(root.join("lib")).unwrap();
    for entry in fs::read_dir(source_worker.parent().unwrap().join("lib")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), root.join("lib").join(entry.file_name())).unwrap();
        }
    }
    let driver = directory.join("driver 한글.jar");
    fs::copy(env::var("JDBC_TEST_DRIVER_JAR").unwrap(), &driver).unwrap();
    assert!(driver.to_string_lossy().len() > 260);
    let properties = BTreeMap::from([
        ("user".into(), env::var("JDBC_TEST_USER").unwrap()),
        ("password".into(), env::var("JDBC_TEST_PASSWORD").unwrap()),
        ("sslmode".into(), "verify-full".into()),
        (
            "sslrootcert".into(),
            env::var("JDBC_TEST_SSLROOTCERT").unwrap(),
        ),
    ]);
    let outcome = (|| -> Result<()> {
        let mut session = Session::connect(
            RuntimeConfig {
                java_path: PathBuf::from(env::var("JDBC_TEST_JAVA").unwrap())
                    .canonicalize()
                    .unwrap(),
                worker_jar: worker.canonicalize().unwrap(),
                ..RuntimeConfig::default()
            },
            DriverConfig {
                jars: vec![driver.canonicalize().unwrap()],
                class_name: "org.postgresql.Driver".into(),
            },
            ConnectOptions {
                url: env::var("JDBC_TEST_URL").unwrap(),
                properties,
                connect_timeout: Duration::from_secs(15),
            },
        )?;
        match session.execute("SELECT 1", &[], ExecuteOptions::default())? {
            QueryResult::Rows { page, .. } => assert_eq!(page.rows, vec![vec![Value::Int32(1)]]),
            _ => panic!("Expected query rows"),
        }
        session.close(ClosePolicy::RollbackPending)?;
        #[cfg(windows)]
        {
            let filename = format!("jdbc-relative-{}.sqlite", std::process::id());
            let expected = env::current_dir().unwrap().join(&filename);
            assert!(!expected.exists());
            let mut sqlite = Session::connect(
                RuntimeConfig {
                    java_path: env::var("JDBC_TEST_JAVA").unwrap().into(),
                    worker_jar: worker.clone(),
                    ..RuntimeConfig::default()
                },
                DriverConfig {
                    jars: vec![env::var("JDBC_TEST_SQLITE_JAR").unwrap().into()],
                    class_name: "org.sqlite.JDBC".into(),
                },
                ConnectOptions {
                    url: format!("jdbc:sqlite:{filename}"),
                    properties: BTreeMap::new(),
                    connect_timeout: Duration::from_secs(15),
                },
            )?;
            sqlite.execute(
                "CREATE TABLE relative_path_check(id INTEGER)",
                &[],
                ExecuteOptions::default(),
            )?;
            sqlite.close(ClosePolicy::RollbackPending)?;
            assert!(
                expected.exists(),
                "relative SQLite file must use the original cwd"
            );
            assert!(!root.join(&filename).exists());
            fs::remove_file(expected).unwrap();
        }
        Ok(())
    })();
    fs::remove_dir_all(root).unwrap();
    outcome.unwrap();
}

#[cfg(windows)]
#[test]
fn unicode_worker_filename_has_an_explicit_prelaunch_error() {
    let root = env::temp_dir().join(format!(
        "jdbc-launch-boundary-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let directory = root
        .join("long-worker-path-segment".repeat(8))
        .join("another-long-worker-path-segment".repeat(3));
    fs::create_dir_all(&directory).unwrap();
    let worker = directory.join("worker 한글.jar");
    fs::write(&worker, b"not launched").unwrap();
    let outcome = Session::connect(
        RuntimeConfig {
            java_path: "this-executable-must-not-be-launched".into(),
            worker_jar: worker.clone(),
            ..RuntimeConfig::default()
        },
        DriverConfig {
            jars: vec![worker],
            class_name: "Fixture".into(),
        },
        ConnectOptions {
            url: "jdbc:postgresql://unused/test".into(),
            properties: BTreeMap::new(),
            connect_timeout: Duration::from_secs(1),
        },
    );
    fs::remove_dir_all(root).unwrap();
    let error = match outcome {
        Ok(_) => panic!("Unicode worker basename was accepted"),
        Err(error) => error,
    };
    assert_eq!(error.kind, ErrorKind::InvalidArgument);
    assert!(error.message.contains("ASCII worker JAR filename"));
}
