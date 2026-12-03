# JDBC for Rust — API / IPC 계약 제안 v1

- 2026-12-03, 메인 에이전트 검토용 기준선. 구현 명칭을 바꿀 때 소비자인 db-core와 동시에 갱신한다.
- 관련: [목표](01-goals-and-tests.md), [상세설계](02-runtime-spec.md), [참고 검토](03-reference-review.md)
- 채택 권장: length-prefixed JSON, Rust serde + Java Gson strict mode, Java 17 classfile.

## 1. Rust public API 경계

아래는 구현을 동기화하기 위한 시그니처 제안이며 현재 컴파일되는 코드라는 뜻이 아니다. 일반 메서드는 blocking이므로 UI thread에서 호출하지 않는다. `CancelHandle`만 execute와 동시에 호출한다.

```rust
pub struct RuntimeConfig {
    pub java_path: PathBuf,
    pub worker_jar: PathBuf,
    pub startup_timeout: Duration,
    pub request_timeout: Duration,
    pub shutdown_timeout: Duration,
    pub max_frame_bytes: usize,
    pub max_heap_mb: u32,
}
pub struct DriverConfig {
    pub jars: Vec<PathBuf>,
    pub class_name: String,
}
pub struct ConnectOptions {
    pub url: String,
    pub properties: BTreeMap<String, String>, // Debug MUST redact values
    pub connect_timeout: Duration,
}
pub struct ExecuteOptions {
    pub page_rows: u32,
    pub row_limit: u64,
    pub fetch_size: u32,
    pub query_timeout: Duration,
    pub max_cell_bytes: usize,
    pub max_page_bytes: usize,
}
pub struct Parameter {
    pub index: u32, // JDBC 1-based
    pub value: Value,
    pub sql_type: i32,
    pub scale_or_length: i32,
    pub type_name: Option<String>, // named NULL type
}
pub enum QueryResult {
    Rows { result_id: ResultId, columns: Vec<Column>, page: Page },
    Update { affected: Option<u64> },
}
pub struct Page {
    pub rows: Vec<Vec<Value>>,
    pub has_more: bool,
    pub limit_reached: bool,
    pub rows_read: u64,
}
pub enum ClosePolicy { RollbackPending, RejectIfPending }

impl Session {
    pub fn connect(runtime: RuntimeConfig, driver: DriverConfig,
                   options: ConnectOptions) -> Result<Self>;
    pub fn execute(&mut self, sql: &str, parameters: &[Parameter],
                   options: ExecuteOptions) -> Result<QueryResult>;
    pub fn fetch(&mut self, result: ResultId, page_rows: u32) -> Result<Page>;
    pub fn close_result(&mut self, result: ResultId) -> Result<()>;
    pub fn metadata(&mut self, request: MetadataRequest,
                    options: ExecuteOptions) -> Result<QueryResult>;
    pub fn set_auto_commit(&mut self, enabled: bool) -> Result<()>;
    pub fn commit(&mut self) -> Result<()>;
    pub fn rollback(&mut self) -> Result<()>;
    pub fn capabilities(&self) -> &Capabilities;
    pub fn state(&self) -> SessionState;
    pub fn cancellation_handle(&self) -> CancelHandle;
    pub fn close(&mut self, policy: ClosePolicy) -> Result<()>;
}
impl CancelHandle {
    pub fn cancel(&self) -> Result<CancelReceipt>;
}
```

세션은 생산 구현에서 한 thread로 이동 가능해야 한다. 일반 API에 `Sync`를 약속하지 않는다. `CancelHandle: Clone + Send + Sync`는 내부의 현재 operation ID를 읽어 그 ID에 대해서만 취소를 요청한다. caller가 ID를 임의 생성하지 않는다. 반환 receipt는 `operation_id`, `requested/already_finished/unsupported` 상태다. 늦은 요청은 다음 operation에 적용하지 않는다. UI에서 cancel 중이라는 표시는 원래 execute의 종료 응답까지 유지한다.

`Session::metadata`도 cursor 및 page를 사용한다. 지원하지 않는 요청은 `Unsupported`, 지원 여부를 알 수 없으면 capabilities에 Unknown을 기록한다. fetch의 `page_rows`는 execute 설정의 maximum을 초과할 수 없다. `ResultId`는 session generation 검증이 가능한 opaque 타입이며 wire token만 보고 다른 세션에서 사용할 수 없다.

`Page.has_more`의 bool을 안정적으로 제공하려면 한 row lookahead를 사용한다. total cap에서 lookahead를 하지 않기로 정하면 `has_more: Option<bool>`로 API·wire·UI를 함께 바꾼다. false를 EOF와 제한 종료에 혼용하지 않도록 `limit_reached`는 항상 유지한다.

## 2. 값·컬럼·오류

`Value`는 Null, Boolean(bool), Int32(i32), Int64(i64), Float64(f64), Decimal(String), Text(String), Bytes(Vec<u8>), Date(String), Time(String), Timestamp(String), TimestampTz(String)를 최소 집합으로 한다. 정밀 decimal/temporal 값을 string으로 보관하더라도 tag를 잃지 않는다. UUID 등은 검증된 adapter 뒤 별도 VendorText를 추가한다. unknown Java object를 무조건 string 변환하지 않는다.

`Column`: ordinal u32, name String, label String, jdbc_type i32, type_name String, nullable Option<bool>, precision u32, scale i32. ordinal은 1-based다.

`Error`: category enum, operation_id Option<String>, message(redacted), sql_state Option<String>, vendor_code Option<i32>, session_state, outcome_known bool. Rust Display/Debug에서도 secret properties/SQL/결과를 자동 노출하지 않는다. SQLState를 message 문자열에만 넣지 않는다.

`Capabilities`는 transactions, cancellation, query_timeout, metadata_catalogs/schemas/tables/columns/primary_keys, streaming, tls_verified 각각 Supported/Unsupported/Unknown이다. TLS 검증 상태는 연결별 설정·시험 범위와 구분한다. driver가 반환한 metadata와 프로젝트가 실제 검증한 compatibility evidence는 별도 필드/문서다.

## 3. Frame

모든 메시지: unsigned 32-bit big-endian byte length 다음 UTF-8 JSON. 0 또는 negotiated limit 초과는 즉시 거부한다. 기본 limit은 8MiB, upper bound는 64MiB 제안. writer와 reader 양쪽에 검증한다. JSON은 strict parsing, 중복 key 거부 또는 schema-specific reader 검증, nesting depth 최대 32를 적용한다. 유효하지 않은 UTF-8은 replacement decoding하지 않는다.

Java는 `DataInputStream.readInt/readFully`, strict CharsetDecoder, Gson JsonReader strict mode를 사용할 수 있다. `readFully` 무한 대기는 process watchdog으로 제한한다. Rust는 `read_exact`와 bounded buffer, serde_json을 사용한다. stderr와 stdout을 합치지 않는다.

## 4. Envelope

Hello:

```json
{"version":1,"kind":"hello","worker_version":"0.1.0","java_version":"17.x","max_frame_bytes":8388608}
```

Request:

```json
{"version":1,"id":"1","op":"connect","body":{"driver_jars":["/absolute/driver.jar"],"driver_class":"org.postgresql.Driver","url":"jdbc:postgresql://localhost/test","properties":{"user":"example","password":"<runtime-only>"},"connect_timeout_ms":10000}}
```

Success:

```json
{"version":1,"id":"1","ok":true,"body":{"auto_commit":true,"capabilities":{}},"session_state":"ready"}
```

Failure:

```json
{"version":1,"id":"2","ok":false,"error":{"kind":"database","message":"redacted detail","sql_state":"42601","vendor_code":0,"outcome_known":true},"session_state":"ready"}
```

`id` is decimal string; JSON precision does not alter it. Exactly one terminal response per request. `cancel` has its own request ID and body target ID. Its acknowledgement does not complete the target request. pending maps and worker writers must be safe for response order interleaving. The protocol is private IPC, not a public network API.

## 5. Operations

| op | body | response body |
|---|---|---|
| connect | driver_jars, driver_class, url, properties, connect_timeout_ms | driver/db versions, auto_commit, capabilities |
| execute | sql, parameters, page_rows, row_limit, fetch_size, query_timeout_ms, max_cell_bytes, max_page_bytes | kind rows/update; result_id/columns/page or affected |
| fetch | result_id, page_rows | page |
| close_result | result_id | empty object |
| metadata | kind, catalog, schema, table, column, types, page options | same rows envelope |
| set_auto_commit | enabled | auto_commit, transaction_state |
| commit | empty | transaction_state |
| rollback | empty | transaction_state |
| cancel | target_id | requested/already_finished/unsupported |
| close | policy rollback_pending/reject_if_pending | closed |

Metadata kind is catalogs/schemas/tables/columns/primary_keys. Filter semantics are explicit (patterns versus exact names); Java chooses JDBC overloads. All numeric options have checked conversion to Java int/long. Result IDs are opaque decimal strings. A fetch or close_result belonging to an older generation is InvalidArgument/Closed; it never targets a new cursor.

Wire value examples:

```json
[{"type":"null"},{"type":"bool","value":true},{"type":"i32","value":1},{"type":"i64","value":"9223372036854775807"},{"type":"decimal","value":"123.4500"},{"type":"text","value":"한글"},{"type":"bytes","value":"AP8="},{"type":"timestamp_tz","value":"2026-12-02T15:30:00Z"}]
```

## 6. Build·distribution 계약

`cargo build` 자체는 JDK·Maven·네트워크 JRE 다운로드를 요구하지 않는다. worker 빌드는 별도 `scripts/build-worker.py`이며 `javac --release 17`와 `jar`를 사용한다. Gson은 공식 Maven artifact의 고정 version·SHA-256을 검증해 받는다. SHA를 다운로드한 파일에서 계산해 그대로 신뢰 기준으로 삼지 않는다. 공식 배포 metadata와 교차 검증하고 version lock 파일에 저장한다.

권장 배포 구조:

```text
runtime/bin/java[.exe]
worker/jdbc-worker.jar
worker/lib/gson-<pinned-version>.jar
worker/THIRD_PARTY_NOTICES
manifest.json
```

worker JAR Manifest의 Class-Path는 상대 `lib/gson-...jar`다. user driver는 connect body로 받아 URLClassLoader에서 로드한다. 따라서 launch command는 비밀이 없는 `java ... -jar jdbc-worker.jar`다. worker stdout protocol stream은 driver initialization 전에 확보한다.

공식 Gson releases에서 2.15.0이 확인되지만 실제 채택 version은 dependency security/Java17 smoke와 checksum 확인 후 lock한다. [Gson releases](https://github.com/google/gson/releases)

## 7. SQL guard 계약

Rust library는 PostgreSQL `sqlparser` dialect로 parse하고 정확히 한 statement인지 검증한다. 원문 SQL 그대로 실행하며 AST에서 SQL을 재생성하지 않는다. parser 오류와 미지원 문법은 redacted InvalidArgument/UnsupportedSqlSyntax다. CALL/batch/multiple results는 초기 미지원이다. client가 이미 검증했어도 runtime consumer 안전을 위해 library가 다시 검증한다. statement boundary guard는 sandbox나 SQL 권한 검사가 아니다. [sqlparser API](https://docs.rs/sqlparser/latest/sqlparser/)

이 정책으로 지원 가능한 SQL 문법이 parser 버전에 제한됨을 README와 capability에 기록한다. 이후 Oracle 도입은 dialect별 guard와 실제 결과 처리 테스트를 추가한 뒤 활성화한다. `';'` split 또는 SQL keyword 접두어 기반 statement count는 금지한다.

## 8. 동결 전 확인 목록

1. Rust/Java 양쪽의 이름·tag·필드·frame 숫자가 동일하다.
2. consumer(db-core)의 blocking worker 및 CancelHandle 연결이 가능하다.
3. query result가 EOF인지 cap인지 숨기지 않는다.
4. commit/close/cancel의 unknown outcome을 표시할 공간이 있다.
5. 자격증명은 IPC 요청 외 argv/env/disk/debug에 노출되지 않는다.
6. 의도적으로 지원하지 않는 JDBC overload·SQL 문법·Oracle 상태를 문서화한다.
7. 모든 변경은 메인 에이전트가 양쪽 구현 및 docs를 함께 갱신하도록 중재한다.

## 9. Main review and frozen clarifications (2026-12-03)

Steps 1 → 2 → 3 reviewed by the root agent before implementation. Adopt **4-byte
big-endian length-prefixed strict JSON** (not NDJSON). Public crate name is
`jdbc-for-rust`, Rust import `jdbc_for_rust`; version 0.1.0, MIT.

`SessionState` is a cloneable snapshot with `connection: ConnectionState` and
`transaction: TransactionState`. ConnectionState: Ready/Busy/Broken/Closed.
TransactionState: AutoCommit/ManualIdle/ManualActive/ManualFailed/Unknown.
Every terminal response supplies the real conservative transaction state; the
client must not infer successful rollback from a generic error.

Add `CancelHandle::force_close() -> Result<()>` for bounded process termination
from a different thread; it must kill and reap without waiting for the operation
executor. The session becomes broken and outstanding outcome uncertain. UI calls
both control methods on a background thread. They are never GUI-thread waits.

`ResultId` is Clone + Copy + Eq + Debug with a private session generation/token.
`RuntimeConfig`, `DriverConfig`, `ExecuteOptions` implement Clone; useful defaults
must be documented. `ConnectOptions` can move between threads but Debug redacts
URL/properties. `Value`, Column, Page, QueryResult, MetadataRequest, states and
safe Error implement Clone + Debug; Value/Column/Page are serde-compatible.
All raw error strings pass redaction before creating public Error objects.

Row limit is finite. `query_timeout == Duration::ZERO` is not the default and may
only disable the JDBC query timer explicitly; the independent request watchdog
still bounds hung calls. Page and frame size options must remain consistent.

The Rust library owns SQL single-statement validation, so UI and db-core may use
the exported `validate_single_statement(sql)` helper but never bypass it.
Unexpected additional results are errors; they must not be reported as rollback
or absence of side effects. Version pins and exact artifact hashes are completed
by implementation and tests, never invented in planning documents.

## 10. 다중 JDBC adapter additive 계약 (기준선 0.2)

기존 public struct 필드를 변경하지 않는다. 다음 API를 추가한다.

```rust
pub enum SqlDialect { PostgreSql, SQLite, Oracle, Generic }
impl SqlDialect { pub fn from_jdbc_url(url: &str) -> Self; }
pub fn validate_statement(sql: &str, dialect: SqlDialect) -> Result<()>;
impl Session { pub fn dialect(&self) -> SqlDialect; }
```

`validate_single_statement(sql)`은 기존 PostgreSQL 의미를 유지한다. Session::execute는 자신의 URL에서 선택한 dialect로 내부 검증한다. `jdbc:` URL은 driver가 acceptsURL/connect로 최종 검증하며 Generic URL도 연결 시도 가능하다. Generic은 실검증 지원 선언이 아니며 generic SQL parser에 없는 query language는 명시 미지원이다. Oracle19c/26ai, PostgreSQL10..최신 전체 지원은 각 서버·JAR·OS evidence를 갖춘 후만 선언한다.

## 11. 단계5 보완 (public signature 불변)

Capabilities는adapter+driver의조건부기능이며version/OS실증행렬이나connectionhealth가아니다. PostgreSQL streaming은명시manual모드에서만Supported이며AutoCommit및unknownadapter에서는Unknown이다. ManualFailed는명시rollback전execute/metadata/commit/autocommittoggle로복구되지않는다. metadata의query_timeout은요청전체forcedsupervisor기한이며만료시Broken/Unknown/outcome_known=false이다. Oracle AST의DML과DDL/불확실효과를내부적으로구별한다. 후자는manual에서시도시점부터Unknown이고명시commit/rollback후에만정리한다. 성공rollback이이미발생한OracleDDLcommit을되돌렸다는주장이아니다. privateconnect응답streaming_eligible 및execute요청implicit_commit_possible는선택필드(defaultfalse)이며protocolversion/publicRuststruct는변경하지않는다.

### Oracle deadline and failed-connect outcome refinement

The public structs/signatures remain unchanged. For Oracle execute/fetch only,
nonzero ExecuteOptions.query_timeout bounds the supervisor request to
min(RuntimeConfig.request_timeout, query_timeout +2seconds cancellation grace),
with saturating addition. Zero preserves the runtime request limit; omitted
options retain their existing30second query default. Other dialects and initial
metadata deadlines retain their prior semantics. Expiry kills/reaps the worker
and returns Timeout with Broken/Unknown and outcome_known=false. A late response
cannot revive a broken session, and no operation is automatically retried.

CancelHandle.cancel still reports an attempted cooperative request, not confirmed
termination. force_close remains explicit. Oracle1013 preserves SQLState/vendor
fields; recorded user intent classifies Cancelled and recorded timer intent
classifies Timeout. A provider can ignore cancellation, so capabilities are not
strengthened from a single endpoint. If connect fails (including malformed
capabilities), no Session escapes; the returned error reflects supervisor teardown
while retaining any original driver SQLState/vendor code.

## Worksheet additions (source-compatible existing entry points)

Existing `Session::connect`, `execute`, `QueryResult`, `Capabilities` and typed
values keep their signatures. The additive worksheet API is:

```rust,ignore
Session::connect_with_mode(RuntimeConfig, DriverConfig, ConnectOptions, TransactionMode) -> Result<Session>
Session::worksheet_capabilities(&mut self) -> Result<WorksheetCapabilities>
Session::apply_updates(&mut self, &[TypedUpdate], ExecuteOptions) -> Result<ApplyOutcome>
Session::call(&mut self, &CallRequest, ExecuteOptions) -> Result<CallResult>
Session::fetch_call(&mut self, ResultId, u32) -> Result<Page>
Session::close_call_cursor(&mut self, ResultId) -> Result<()>
Session::close_call(&mut self, CallId) -> Result<()>
```

- `TransactionMode`: AutoCommit, Manual, ManualWhenSupported. The last mode probes
  unknown adapters explicitly using JDBC metadata: supported → verified manual,
  unsupported → verified auto, unknown/error → failed bootstrap and reaped child.
  This probe does not promote the old public vendor-certification capabilities.
- `WorksheetCapabilities { savepoints, callable_ref_cursors }`: both are Support;
  Default is Unknown. These describe implemented/driver-reported operations,
  not evidence that every version/platform has passed its tests.
- `TypedUpdate { sql, parameters }`: exactly one parsed UPDATE, contiguous typed
  binds. Caller owns identifier provenance and original-value/complete-PK predicates.
  At most1,000 updates; the serialized request must fit the existing frame budget.
- `ApplyOutcome::Applied { rows }` means every UPDATE reported exactly1 affected
  row within the current manual transaction, **not committed**.
  `Conflict { index, affected }` uses a zero-based index and is emitted only after
  confirmed rollback-to-savepoint. None means unknown count, never zero or success.
  SQL errors retain their driver fields. Failed rollback leaves Unknown. No writes
  are replayed; no whole-transaction rollback or commit is substituted.
- Oracle uses one private random named savepoint per session because actual
  ojdbc17 rejects releaseSavepoint. Reusing the name replaces the mark; explicit
  commit/full rollback clears it. Other drivers use normal savepoint release.
- `CallRequest { name: Vec<String>, parameters: Vec<CallParameter>, has_return }`:
 1–3 raw case-sensitive identifier components, individually quoted by the worker;
  at most64 contiguous parameters and16 OUT cursors. Each CallParameter contains
  index, direction (In/Out/InOut), optional input Value, sql_type, scale_or_length,
  optional type_name. A function return occupies index1 and must be Out.
- `CallResult { call_id, outputs }`; each output has index and CallValue:
  Scalar(Value), NullCursor, or Cursor{result_id, columns}. Initial response has no
  row pages. Explicit close_call is required even after all child cursors finish.
  close_call_cursor closes one still-active cursor without its sibling's producer.
  Exhausted, closed, or foreign cursor handles cannot be fetched. Calls block
  ordinary execution and transaction boundaries until closed. A manual call is
  conservatively Unknown because internal procedure commits cannot be ruled out.
- Oracle v1 supports direct uniquely visible routines. ALL_PROCEDURES resolves
  at most2 rows and rejects missing/ambiguous/overloaded targets before execution;
  synonyms, implicit results, SELECT-nested cursors and REF IN/INOUT remain out of
  scope. Scalar OUT types and registration fallback limits are in the
  [detailed design](WORKSHEET-JDBC-PLAN.ko.md). Fallback never repeats execute.
- Call execution/fetch and Apply retain bounded request deadlines, cancel intent,
  typed values and per-cell/page/frame limits. Oracle recursive cancellation can
  preserve vendor604/SQLState60000 instead of direct1013; Timeout comes from the
  independent deadline. Forced recovery remains Broken/Unknown.

Older workers reject the new operation names before executing their payload.
Consumers must handle Unsupported rather than silently using an unsafe SQL path.
See [version-specific evidence](WORKSHEET-VALIDATION.md).
