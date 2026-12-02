use jdbc_for_rust::*;
use std::{collections::BTreeMap, env, time::Duration};
pub fn connect() -> std::result::Result<Session, Box<dyn std::error::Error>> {
    let runtime = RuntimeConfig {
        java_path: env::var("JDBC_TEST_JAVA")?.into(),
        worker_jar: env::var("JDBC_TEST_WORKER")?.into(),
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
    Ok(Session::connect(
        runtime,
        driver,
        ConnectOptions {
            url: env::var("JDBC_TEST_URL")?,
            properties,
            connect_timeout: Duration::from_secs(10),
        },
    )?)
}
