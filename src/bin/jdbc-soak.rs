//! Long-running real JDBC reliability workload, for a disposable test database.
mod support;
use jdbc_for_rust::*;
use serde_json::json;
use std::{
    error::Error as StdError,
    io, thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
type TestResult<T> = std::result::Result<T, Box<dyn StdError>>;
fn require(ok: bool, label: &str) -> TestResult<()> {
    if ok {
        Ok(())
    } else {
        Err(io::Error::other(label).into())
    }
}
fn update(s: &mut Session, sql: &str) -> TestResult<()> {
    require(
        matches!(
            s.execute(sql, &[], ExecuteOptions::default())?,
            QueryResult::Update { .. }
        ),
        "expected update result",
    )
}
fn single(s: &mut Session, sql: &str) -> TestResult<Vec<Value>> {
    match s.execute(sql, &[], ExecuteOptions::default())? {
        QueryResult::Rows { page, .. } if page.rows.len() == 1 && !page.has_more => {
            Ok(page.rows[0].clone())
        }
        _ => Err(io::Error::other("expected one result row").into()),
    }
}
fn main() {
    if let Err(error) = run() {
        eprintln!(
            "{}",
            json!({"event":"failed","unexpected_errors":1,"error":error.to_string()})
        );
        std::process::exit(1);
    }
}
fn run() -> TestResult<()> {
    let mut duration = 60u64;
    let mut max_iterations = u64::MAX;
    let args: Vec<_> = std::env::args().skip(1).collect();
    for pair in args.chunks(2) {
        if pair.len() != 2 {
            return Err(io::Error::other("arguments require values").into());
        }
        match pair[0].as_str() {
            "--duration-seconds" => duration = pair[1].parse()?,
            "--iterations" => max_iterations = pair[1].parse()?,
            _ => return Err(io::Error::other("unknown argument").into()),
        }
    }
    require(
        duration > 0 && max_iterations > 0,
        "duration and iterations must be positive",
    )?;
    let mut primary = support::connect()?;
    let mut observer = support::connect()?;
    let table = format!(
        "jdbc_soak_{}_{}",
        std::process::id(),
        SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()
    );
    update(
        &mut primary,
        &format!("CREATE TABLE {table} (id integer PRIMARY KEY, value bigint NOT NULL)"),
    )?;
    update(&mut primary, &format!("INSERT INTO {table} VALUES (1,0)"))?;
    let start = Instant::now();
    let mut report = start;
    let mut iterations = 0u64;
    let mut cancels = 0u64;
    let mut max_cancel_ms = 0u128;
    let mut recycles = 0u64;
    let mut committed = 0i64;
    println!(
        "{}",
        json!({"event":"started","pid":std::process::id(),"duration_seconds":duration,"unexpected_errors":0})
    );
    let result = (|| -> TestResult<()> {
        while start.elapsed() < Duration::from_secs(duration) && iterations < max_iterations {
            let cycle = Instant::now();
            iterations += 1;
            let values = single(
                &mut primary,
                "SELECT 9223372036854775807::bigint, 12345678901234567890.12300::numeric, NULL::text, '한글😀'::text",
            )?;
            require(
                values
                    == vec![
                        Value::Int64(i64::MAX),
                        Value::Decimal("12345678901234567890.12300".into()),
                        Value::Null,
                        Value::Text("한글😀".into()),
                    ],
                "typed result changed",
            )?;
            primary.set_auto_commit(false)?;
            let (mut page, id) = match primary.execute(
                "SELECT generate_series(1,10000)",
                &[],
                ExecuteOptions {
                    page_rows: 100,
                    row_limit: 250,
                    fetch_size: 100,
                    ..ExecuteOptions::default()
                },
            )? {
                QueryResult::Rows {
                    page, result_id, ..
                } => (page, result_id),
                _ => return Err(io::Error::other("paging returned update").into()),
            };
            let mut count = page.rows.len();
            while page.has_more {
                page = primary.fetch(id, 100)?;
                count += page.rows.len();
            }
            require(count == 250 && page.limit_reached, "paging/cap mismatch")?;
            primary.rollback()?;
            update(
                &mut primary,
                &format!("UPDATE {table} SET value={iterations} WHERE id=1"),
            )?;
            require(
                single(
                    &mut observer,
                    &format!("SELECT value FROM {table} WHERE id=1"),
                )?[0]
                    == Value::Int64(committed),
                "uncommitted value visible",
            )?;
            if iterations.is_multiple_of(2) {
                primary.commit()?;
                committed = iterations as i64;
            } else {
                primary.rollback()?;
            }
            require(
                single(
                    &mut observer,
                    &format!("SELECT value FROM {table} WHERE id=1"),
                )?[0]
                    == Value::Int64(committed),
                "transaction outcome mismatch",
            )?;
            primary.set_auto_commit(true)?;
            let expected = primary
                .execute(
                    "SELECT missing_column_for_expected_error",
                    &[],
                    ExecuteOptions::default(),
                )
                .expect_err("expected missing-column error");
            require(
                expected.sql_state.as_deref() == Some("42703"),
                "unexpected SQLState",
            )?;
            require(
                single(&mut primary, "SELECT 1")?[0] == Value::Int32(1),
                "session unusable after error",
            )?;
            if iterations.is_multiple_of(20) {
                let control = primary.cancellation_handle();
                let worker = thread::spawn(move || {
                    let outcome =
                        primary.execute("SELECT pg_sleep(30)", &[], ExecuteOptions::default());
                    (primary, outcome)
                });
                thread::sleep(Duration::from_millis(100));
                let cancel_start = Instant::now();
                let receipt = control.cancel()?;
                let (returned, outcome) = worker
                    .join()
                    .map_err(|_| io::Error::other("query thread panicked"))?;
                primary = returned;
                require(
                    receipt.status == CancelStatus::Requested,
                    "cancel not accepted",
                )?;
                require(
                    matches!(
                        outcome,
                        Err(Error {
                            kind: ErrorKind::Cancelled,
                            ..
                        })
                    ),
                    "cancel did not terminate query",
                )?;
                max_cancel_ms = max_cancel_ms.max(cancel_start.elapsed().as_millis());
                cancels += 1;
            }
            if iterations.is_multiple_of(200) {
                let control = primary.cancellation_handle();
                let worker = thread::spawn(move || {
                    let outcome =
                        primary.execute("SELECT pg_sleep(30)", &[], ExecuteOptions::default());
                    (primary, outcome)
                });
                thread::sleep(Duration::from_millis(100));
                control.force_close()?;
                let (returned, outcome) = worker
                    .join()
                    .map_err(|_| io::Error::other("force-close thread panicked"))?;
                require(
                    returned.state().connection == ConnectionState::Broken && outcome.is_err(),
                    "force close did not break session",
                )?;
                drop(returned);
                primary = support::connect()?;
                recycles += 1;
            } else if iterations.is_multiple_of(100) {
                primary.close(ClosePolicy::RollbackPending)?;
                primary = support::connect()?;
                recycles += 1;
            }
            if report.elapsed() >= Duration::from_secs(60) {
                println!(
                    "{}",
                    json!({"event":"progress","iterations":iterations,"elapsed_seconds":start.elapsed().as_secs(),"unexpected_errors":0,"cancellations":cancels,"max_cancel_ms":max_cancel_ms,"worker_recycles":recycles})
                );
                report = Instant::now();
            }
            if let Some(wait) = Duration::from_millis(100).checked_sub(cycle.elapsed()) {
                thread::sleep(wait);
            }
        }
        Ok(())
    })();
    // The observer is independent, so it can clean up after primary worker failures.
    let cleanup = update(&mut observer, &format!("DROP TABLE {table}"));
    result?;
    cleanup?;
    observer.close(ClosePolicy::RollbackPending)?;
    println!(
        "{}",
        json!({"event":"completed","iterations":iterations,"elapsed_seconds":start.elapsed().as_secs(),"unexpected_errors":0,"cancellations":cancels,"max_cancel_ms":max_cancel_ms,"worker_recycles":recycles})
    );
    Ok(())
}
