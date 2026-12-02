//! Standalone std-only fake Java executable, compiled natively by worker_failures.
//! This is test code, never a production worker or distributed binary.
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
    thread,
    time::Duration,
};
fn send(raw: &str) {
    let mut out = io::stdout().lock();
    out.write_all(&(raw.len() as u32).to_be_bytes()).unwrap();
    out.write_all(raw.as_bytes()).unwrap();
    out.flush().unwrap();
}
fn read_id() -> String {
    let mut input = io::stdin().lock();
    let mut header = [0; 4];
    if input.read_exact(&mut header).is_err() {
        std::process::exit(0);
    }
    let size = u32::from_be_bytes(header) as usize;
    assert!(size <= 8 * 1024 * 1024);
    let mut bytes = vec![0; size];
    input.read_exact(&mut bytes).unwrap();
    let body = String::from_utf8(bytes).unwrap();
    // The library emits its own string IDs; this fixture does not parse untrusted JSON.
    let rest = body.split_once("\"id\":\"").unwrap().1;
    rest.split('"').next().unwrap().to_owned()
}
fn response(id: &str, body: &str) {
    send(&format!(
        "{{\"version\":1,\"id\":\"{id}\",\"ok\":true,\"body\":{body},\"session_state\":{{\"connection\":\"ready\",\"transaction\":\"auto_commit\"}}}}"
    ));
}
fn hang() {
    thread::sleep(Duration::from_secs(30));
}
fn main() {
    let args: Vec<_> = std::env::args_os().collect();
    let pos = args.iter().position(|s| s == "-jar").unwrap();
    let config = PathBuf::from(&args[pos + 1]);
    let mode = fs::read_to_string(&config).unwrap();
    #[cfg(windows)]
    if mode == "consoleless" {
        #[link(name = "kernel32")]
        unsafe extern "system" { fn GetConsoleWindow() -> *mut std::ffi::c_void; }
        assert!(unsafe { GetConsoleWindow() }.is_null(), "worker unexpectedly owns a console");
    }
    fs::write(config.with_extension("pid"), std::process::id().to_string()).unwrap();
    if mode == "startup_fails" { std::process::exit(7); }
    if mode == "startup_truncated" { std::io::stdout().write_all(&[0, 0]).unwrap(); return; }
    if mode == "startup_malformed" { send("not json"); return; }
    if mode == "handshake_hang" {
        hang();
    }
    send(&format!(
        "{{\"version\":{},\"kind\":\"hello\",\"max_frame_bytes\":{}}}",
        if mode == "bad_version" { 2 } else { 1 },
        if mode == "bad_frame_limit" {
            16777216
        } else {
            8388608
        }
    ));
    let id = read_id();
    if mode == "connect_caps_invalid" {
        response(&id, r#"{"capabilities":{"transactions":"not-a-support-value"}}"#);
        hang();
        return;
    }
    if mode == "connect_error_ready" {
        send(&format!(r#"{{"version":1,"id":"{id}","ok":false,"error":{{"kind":"database","message":"fixture identity mismatch","operation_id":"{id}","sql_state":"99999","vendor_code":17999,"session_state":{{"connection":"ready","transaction":"auto_commit"}},"outcome_known":true}},"session_state":{{"connection":"ready","transaction":"auto_commit"}}}}"#));
        hang();
        return;
    }
    let keys = [
        "transactions",
        "cancellation",
        "query_timeout",
        "metadata_catalogs",
        "metadata_schemas",
        "metadata_tables",
        "metadata_columns",
        "metadata_primary_keys",
        "streaming",
        "tls_verified",
    ];
    let caps = keys
        .iter()
        .map(|k| format!("\"{k}\":\"unknown\""))
        .collect::<Vec<_>>()
        .join(",");
    response(&id, &format!("{{\"capabilities\":{{{caps}}}}}"));
    let id = read_id();
    fs::write(config.with_extension("request"), b"received").unwrap();
    match mode.as_str() {
        "execute_hang" | "force_close" | "oracle_execute_hang" => hang(),
        "oracle_late_reply" => {
            thread::sleep(Duration::from_millis(2200));
            response(&id, r#"{"kind":"update","affected":1}"#);
        },
        "oversize" => {
            io::stdout().write_all(&100000000u32.to_be_bytes()).unwrap();
            io::stdout().flush().unwrap();
        }
        "duplicate" => send(&format!("{{\"version\":1,\"id\":\"{id}\",\"id\":\"99\"}}")),
        "wrong_id" => response("999", "{}"),
        "missing_error" => send(&format!(
            r#"{{"version":1,"id":"{id}","ok":false,"session_state":{{"connection":"ready","transaction":"auto_commit"}}}}"#
        )),
        "malformed_error" => send(&format!(
            r#"{{"version":1,"id":"{id}","ok":false,"error":{{"kind":"not_an_error_kind"}},"session_state":{{"connection":"ready","transaction":"auto_commit"}}}}"#
        )),
        "bad_status" => send(&format!(
            r#"{{"version":1,"id":"{id}","ok":"false","session_state":{{"connection":"ready","transaction":"auto_commit"}}}}"#
        )),
        "bad_page" => response(
            &id,
            r#"{"kind":"rows","result_id":"1","columns":[],"page":{"rows":[[{"type":"i32","value":1}]],"has_more":false,"limit_reached":false,"rows_read":1}}"#,
        ),
        mode if mode.starts_with("bad_fetch") || mode == "oracle_fetch_hang" => {
            response(
                &id,
                r#"{"kind":"rows","result_id":"1","columns":[{"ordinal":1,"name":"value","label":"value","jdbc_type":4,"type_name":"int4","nullable":false,"precision":10,"scale":0}],"page":{"rows":[[{"type":"i32","value":1}]],"has_more":true,"limit_reached":false,"rows_read":1}}"#,
            );
            let id = read_id();
            if mode == "oracle_fetch_hang" { hang(); return; }
            let rows = match mode {
                "bad_fetch_width" => "[[]]",
                "bad_fetch_count" => r#"[[{"type":"i32","value":2}],[{"type":"i32","value":3}]]"#,
                _ => r#"[[{"type":"i32","value":2}]]"#,
            };
            response(
                &id,
                &format!(
                    "{{\"rows\":{rows},\"has_more\":false,\"limit_reached\":{},\"rows_read\":{}}}",
                    mode == "bad_fetch_limit",
                    match mode {
                        "bad_fetch_count" => 3,
                        "bad_fetch_progress" => 1,
                        _ => 2,
                    }
                ),
            );
        }
        _ => response(&id, r#"{"kind":"update","affected":0}"#),
    }
    hang();
}
