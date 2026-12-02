//! Transport-only fault fixtures. These do not count as JDBC support evidence.
#![cfg(unix)]
use jdbc_for_rust::*;
use std::{
    collections::BTreeMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
struct Fixture {
    dir: PathBuf,
    script: PathBuf,
}
impl Fixture {
    fn new(mode: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "jdbc-worker-fixture-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let script = dir.join("fake-java");
        let code=r#"#!/usr/bin/env python3
import json,sys,struct,time,os
from pathlib import Path
mode=MODE
Path(__file__).with_name('pid').write_text(str(os.getpid()))
def send(v):
 b=json.dumps(v).encode();sys.stdout.buffer.write(struct.pack('>I',len(b))+b);sys.stdout.buffer.flush()
def read():
 h=sys.stdin.buffer.read(4)
 if len(h)!=4:sys.exit(0)
 return json.loads(sys.stdin.buffer.read(struct.unpack('>I',h)[0]))
def response(r,body):
 send({'version':1,'id':r['id'],'ok':True,'body':body,'session_state':{'connection':'ready','transaction':'auto_commit'}})
if mode=='handshake_hang':time.sleep(10)
send({'version':2 if mode=='bad_version' else 1,'kind':'hello','max_frame_bytes':16777216 if mode=='bad_frame_limit' else 8388608})
r=read()
caps={k:'unknown' for k in ['transactions','cancellation','query_timeout','metadata_catalogs','metadata_schemas','metadata_tables','metadata_columns','metadata_primary_keys','streaming','tls_verified']}
response(r,{'capabilities':caps})
r=read()
if mode=='execute_hang':time.sleep(10)
elif mode=='oversize':sys.stdout.buffer.write(struct.pack('>I',100000000));sys.stdout.buffer.flush();time.sleep(10)
elif mode=='duplicate':
 b=('{"version":1,"id":"'+r['id']+'","id":"99"}').encode();sys.stdout.buffer.write(struct.pack('>I',len(b))+b);sys.stdout.buffer.flush();time.sleep(10)
elif mode=='wrong_id':r['id']='999';response(r,{})
elif mode.startswith('bad_fetch'):
 column={'ordinal':1,'name':'value','label':'value','jdbc_type':4,'type_name':'int4','nullable':False,'precision':10,'scale':0}
 response(r,{'kind':'rows','result_id':'1','columns':[column],'page':{'rows':[[{'type':'i32','value':1}]],'has_more':True,'limit_reached':False,'rows_read':1}})
 r=read();page={'rows':[[{'type':'i32','value':2}]],'has_more':False,'limit_reached':False,'rows_read':2}
 if mode=='bad_fetch_width':page['rows']=[[]]
 if mode=='bad_fetch_count':page['rows']*=2;page['rows_read']=3
 if mode=='bad_fetch_progress':page['rows_read']=1
 if mode=='bad_fetch_limit':page['limit_reached']=True
 response(r,page)
elif mode=='bad_page':response(r,{'kind':'rows','result_id':'1','columns':[],'page':{'rows':[[{'type':'i32','value':1}]],'has_more':False,'limit_reached':False,'rows_read':1}})
else:response(r,{'kind':'update','affected':0})
time.sleep(10)
"#.replace("MODE",&format!("{mode:?}"));
        fs::write(&script, code).unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
        Self { dir, script }
    }
    fn connect(&self) -> Result<Session> {
        Session::connect(
            RuntimeConfig {
                java_path: self.script.clone(),
                worker_jar: self.script.clone(),
                startup_timeout: Duration::from_secs(1),
                request_timeout: Duration::from_millis(200),
                shutdown_timeout: Duration::from_secs(1),
                ..RuntimeConfig::default()
            },
            DriverConfig {
                jars: vec![self.script.clone()],
                class_name: "Fixture".into(),
            },
            ConnectOptions {
                url: "jdbc:postgresql://fixture/test".into(),
                properties: BTreeMap::new(),
                connect_timeout: Duration::from_secs(1),
            },
        )
    }
    fn assert_reaped(&self) {
        let pid = fs::read_to_string(self.dir.join("pid")).unwrap();
        let status = Command::new("/bin/kill")
            .args(["-0", pid.trim()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(!status.success(), "fixture worker was not reaped");
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
#[test]
fn startup_deadline_and_version_reap_child() {
    for mode in ["handshake_hang", "bad_version", "bad_frame_limit"] {
        let fixture = Fixture::new(mode);
        let start = Instant::now();
        assert!(fixture.connect().is_err());
        assert!(start.elapsed() < Duration::from_secs(3));
        fixture.assert_reaped();
    }
}
#[test]
fn malformed_or_hung_worker_never_leaves_usable_session() {
    for mode in [
        "execute_hang",
        "oversize",
        "duplicate",
        "wrong_id",
        "bad_page",
    ] {
        let fixture = Fixture::new(mode);
        let mut session = fixture.connect().unwrap();
        let start = Instant::now();
        let error = session
            .execute("SELECT 1", &[], ExecuteOptions::default())
            .unwrap_err();
        assert!(matches!(
            error.kind,
            ErrorKind::Timeout | ErrorKind::Protocol | ErrorKind::WorkerExited
        ));
        assert!(start.elapsed() < Duration::from_secs(3));
        assert_eq!(session.state().connection, ConnectionState::Broken);
        drop(session);
        fixture.assert_reaped();
    }
}

#[test]
fn fetch_invariants_break_the_worker_session() {
    for mode in [
        "bad_fetch_width",
        "bad_fetch_count",
        "bad_fetch_progress",
        "bad_fetch_limit",
    ] {
        let fixture = Fixture::new(mode);
        let mut s = fixture.connect().unwrap();
        let id = match s
            .execute(
                "SELECT 1",
                &[],
                ExecuteOptions {
                    page_rows: 1,
                    row_limit: 3,
                    ..ExecuteOptions::default()
                },
            )
            .unwrap()
        {
            QueryResult::Rows { result_id, .. } => result_id,
            _ => panic!("rows expected"),
        };
        assert_eq!(s.fetch(id, 1).unwrap_err().kind, ErrorKind::Protocol);
        assert_eq!(s.state().connection, ConnectionState::Broken);
        drop(s);
        fixture.assert_reaped();
    }
}
#[test]
fn oversized_inputs_and_overflowing_options_do_not_change_state() {
    let fixture = Fixture::new("execute_hang");
    let mut s = fixture.connect().unwrap();
    let options = ExecuteOptions {
        max_page_bytes: usize::MAX,
        ..ExecuteOptions::default()
    };
    assert_eq!(
        s.execute("SELECT 1", &[], options).unwrap_err().kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(s.state().connection, ConnectionState::Ready);
    let sql = " ".repeat(8 * 1024 * 1024 + 1);
    assert_eq!(
        s.execute(&sql, &[], ExecuteOptions::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(s.state().connection, ConnectionState::Ready);
    let parameters = [Parameter {
        index: 1,
        value: Value::Bytes(vec![0; 9 * 1024 * 1024]),
        sql_type: -3,
        scale_or_length: 0,
        type_name: None,
    }];
    assert_eq!(
        s.execute("SELECT ?", &parameters, ExecuteOptions::default())
            .unwrap_err()
            .kind,
        ErrorKind::InvalidArgument
    );
    assert_eq!(s.state().connection, ConnectionState::Ready);
    s.cancellation_handle().force_close().unwrap();
    fixture.assert_reaped();
}
