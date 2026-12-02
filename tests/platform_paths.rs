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
    let worker = directory.join("worker 한글.jar");
    fs::copy(&source_worker, &worker).unwrap();
    fs::create_dir(directory.join("lib")).unwrap();
    for entry in fs::read_dir(source_worker.parent().unwrap().join("lib")).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_file() {
            fs::copy(entry.path(), directory.join("lib").join(entry.file_name())).unwrap();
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
        session.close(ClosePolicy::RollbackPending)
    })();
    fs::remove_dir_all(root).unwrap();
    outcome.unwrap();
}
