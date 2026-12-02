use jdbc_for_rust::*;
use std::{collections::BTreeMap, env, path::PathBuf, time::Duration};
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let runtime = RuntimeConfig {
        java_path: PathBuf::from(env::var("JDBC_TEST_JAVA")?),
        worker_jar: PathBuf::from(env::var("JDBC_TEST_WORKER")?),
        ..RuntimeConfig::default()
    };
    let driver = DriverConfig {
        jars: vec![env::var("JDBC_TEST_DRIVER_JAR")?.into()],
        class_name: "org.postgresql.Driver".into(),
    };
    let mut properties = BTreeMap::from([
        ("user".into(), env::var("JDBC_TEST_USER")?),
        ("password".into(), env::var("JDBC_TEST_PASSWORD")?),
    ]);
    if let Ok(ca) = env::var("JDBC_TEST_SSLROOTCERT") {
        properties.insert("sslmode".into(), "verify-full".into());
        properties.insert("sslrootcert".into(), ca);
    }
    let mut session = Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url: env::var("JDBC_TEST_URL")?,
            properties,
            connect_timeout: Duration::from_secs(10),
        },
    )?;
    match session.execute("SELECT 1", &[], ExecuteOptions::default())? {
        QueryResult::Rows { page, .. } => assert_eq!(page.rows, vec![vec![Value::Int32(1)]]),
        _ => panic!("SELECT did not return rows"),
    }
    session.close(ClosePolicy::RollbackPending)?;
    println!("JDBC smoke passed: SELECT 1 and session cleanup");
    Ok(())
}
