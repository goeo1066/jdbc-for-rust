# JDBC for Rust — 2. 상세 기획·런타임 설계

> Planning/history document: later correction sections supersede initial proposals.
> Actual completion is tracked in VALIDATION, COMPATIBILITY and POSTGRES-VERSIONS;
> planned features and workflow definitions are not test passes.

- 작성일: 2026-12-03 (Asia/Seoul)
- 기준: [1. 목표·테스트](01-goals-and-tests.md), 사용자 확정 별도 JVM 프로세스
- 상태: 구현 전 설계 기준선. 실제 제공 API는 `API-CONTRACT.md`와 구현 검토 후 고정한다.

## 1. 제품 경계와 구조

```text
Rust consumer (CLI / db-core / other application)
  └─ jdbc-for-rust crate
      ├─ public values / options / errors / capabilities
      ├─ session lifecycle + request correlation + deadlines
      ├─ bounded IPC codec + worker supervisor
      └─ one Java process per session
          ├─ input dispatcher + cancellation control
          ├─ single JDBC operation executor
          ├─ java.sql bridge + typed value encoder
          └─ user-registered unmodified JDBC JAR → database

research/jdbc-jvm/  ← preserved independent interpreter research; not production backend
```

Rust는 응용프로그램과 프로세스 수명·예산·오류 경계를 소유한다. Java worker는 JDBC 객체를 소유한다. DB 세션을 UI 스레드에서 실행하지 않으며 별도 HTTP 서버·포트·브라우저·전역 JVM은 필요 없다. 외부 JNI 메모리나 raw Java handle이 Rust API로 넘어가지 않는다.

저장소 권장 구성:

```text
Cargo.toml / Cargo.lock
src/{lib,session,protocol,value,error,options}.rs
worker/src/.../Main.java
worker/README.md
examples/{query,transactions,metadata}.rs
tests/{protocol,integration_postgres,lifecycle}.rs
scripts/{build-worker,package,verify-bundle}.*
.github/workflows/{ci,release}.yml
docs/{01-goals-and-tests,02-runtime-spec,03-reference-review,API-CONTRACT}.md
research/jdbc-jvm/...
```

최초 패키지는 Rust 단일 crate + worker JAR을 권장한다. build script가 매 build마다 네트워크로 JRE/JDBC를 내려받지 않는다. worker는 `javac --release 17`로 만든다. 소스 배포 사용자는 제공 build script로 worker를 빌드하고, 제품 bundle 사용자는 이미 빌드된 worker와 runtime을 사용한다.

## 2. API 설계 원칙 (R01, R06, R14, R29)

public surface는 연결과 작업을 하나의 `Session`에서 관리한다. `Session`을 소유한 호출 스레드/worker가 일반 DB 연산을 직렬 실행한다. 취소용 핸들만 별도 공유 가능하다. 모든 결과는 owned Rust 값이다. consumer는 page를 버리거나 저장할 수 있으며 lifetime이 Java 객체와 연결되지 않는다.

- 세션, 작업, 결과 ID는 서로 다른 타입이며 세션 generation에 귀속된다.
- `execute`는 조회/갱신을 자동 구별하고 SQL을 해석해 종류를 추측하지 않는다.
- 일반 SQL도 0개 바인딩의 PreparedStatement를 사용한다.
- 저수준 JDBC 호환 API를 노출할 경우 기존 Java 17 최대 인자 overload 정책을 지킨다. 고수준 `execute`는 새 제품 작업 API이며 기존 trait의 호환 구현인 것처럼 표시하지 않는다.
- `prepareStatement(sql, resultSetType, resultSetConcurrency, resultSetHoldability)`를 사용한다. 초기에는 forward-only/read-only/close-at-commit만 지원한다. 다른 옵션을 요청하면 명시 오류다.
- 바인딩은 `index`(1-based), 값, JDBC SQL type, scale/length를 포함한다. NULL은 SQL type 및 선택적 named type을 명시한다.
- `Result<T, Error>`는 InvalidArgument, Unsupported, Database, Timeout, Cancelled, Busy, Closed, WorkerExited, Protocol, ValueTooLarge, UnknownOutcome를 구분한다.
- 이미 닫힌 결과/세션 close는 idempotent지만 stale handle로 새 작업을 조작할 수 없다.
- 유효하지 않은 옵션은 Java 프로세스 시작 또는 DB SQL 실행 전에 거부한다.

## 3. Runtime discovery 및 실행 (R02–R05, R23)

`RuntimeConfig`는 명시적인 Java executable, worker JAR, driver JAR 목록, worker startup timeout, protocol frame budget, JVM heap 정책, shutdown grace period를 받는다. release 앱은 자신의 설치 resource 위치에서 설정을 만든다. cwd와 PATH만으로 runtime을 찾는 코드는 release 경로에 사용하지 않는다. 개발 편의를 위한 `JAVA_HOME`/PATH fallback은 명시 옵션이며 실제 선택 경로를 비밀 없는 진단에 표시한다.

`Command` 인자 배열로 실행하고 shell 문자열을 만들지 않는다. JAR 경로의 공백·한글·따옴표가 shell parsing을 거치지 않게 한다. classpath separator는 OS별로 처리한다. JDBC URL·사용자·비밀번호·토큰·SQL은 argv에 포함하지 않는다. JVM 옵션은 allowlist로 제한하며 연결 속성을 시스템 property로 옮기지 않는다.

Java worker는 시작 직후 protocol hello를 보낸다. version, worker build, Java version, PID, frame limit을 확인한 뒤 connect 요청을 보낸다. 불일치/시간 초과는 DB 연결 전에 종료한다. 한 worker는 하나의 연결만 소유한다. 연결 실패 후 worker를 재사용하지 않고 종료하여 부분 초기화 상태를 없앤다.

JDBC JAR은 등록된 절대 경로와 SHA-256으로 추적한다. 클래스 이름이 있으면 해당 driver를 생성하고 `java.sql.Driver` 여부 및 URL 수용 여부를 확인한다. 없으면 service discovery를 수행하되 여러 후보가 맞으면 명시적으로 선택을 요구한다. JAR 구조를 분석했다는 사실과 driver 생성·connect 성공은 다른 상태다. 사용자 JAR은 신뢰 경계 밖 실행 코드이며 worker 격리는 crash/liveness 격리이지 파일·네트워크 sandbox가 아니다.

## 4. 프로세스·스레드 소유권 (R12, R14, R16)

Java main/input thread는 framed request를 계속 읽는다. 일반 JDBC 명령은 단일 operation executor에 전달하고, cancel/force-close 제어는 별도 control executor에서 처리한다. 실행 중인 JDBC call을 맡은 thread에서만 다음 stdin 요청을 읽는 구조는 금지한다. 그렇게 하면 `pg_sleep` 같은 실행 중 취소를 받을 수 없다.

일반 연산은 세션당 하나만 허용한다. 첫 버전은 backlog를 자동 축적하지 않고 `Busy`를 반환한다. 결과 cursor가 열려 있는 동안 다른 execute·transaction change·metadata는 `Busy` 또는 명시 close 요구를 반환한다. 세션별 metadata를 별도 JDBC connection에서 얻을 경우 그것이 다른 트랜잭션 snapshot임을 명시해야 하므로 초기에는 같은 session 직렬 경로로 제한한다.

pgJDBC는 connection 호출의 thread safety를 보장하지 않는다. 따라서 cancel은 `Statement.cancel`의 JDBC 계약으로 허용된 좁은 예외 경로이며 일반 connection mutation을 동시 실행하지 않는다. worker가 보유한 `active_statement`는 lock/atomic reference로 안전하게 게시하고, job generation을 함께 확인한다. cancel이 늦게 도착해 다음 statement를 취소하지 않게 한다. [pgJDBC threading](https://jdbc.postgresql.org/documentation/thread/)

Rust는 stdout reader가 response를 요청 ID로 라우팅하고 caller waiter에 전달하게 한다. stdin writer lock을 일반 응답 대기 동안 잡고 있지 않는다. pending 요청은 bounded다. worker 사망/EOF는 모든 waiter를 단 한 번 완료시키며 child는 `wait`로 회수한다. Drop은 일반 요청의 잠금이 풀리기를 무한정 기다리지 않는다.

## 5. IPC framing과 version (R09, R21, R22)

프로토콜 제안은 `4-byte unsigned big-endian length + UTF-8 JSON payload`다. JSON은 타입·로그 가독성이 좋고 양 언어 codec을 쉽게 검증할 수 있지만, stdout 덤프를 진단으로 보관하지 않는다. newline JSON을 채택하면 newline escaping과 size-limited reader를 별도로 명시하고 동일한 경계 테스트를 통과시켜야 한다. 메인 리뷰에서 하나만 확정한다.

- 모든 요청은 `version`, `id`(u64 decimal string), `op`, `body`를 가진다.
- 응답은 같은 `id`, `ok` 또는 `error`, `session_state`를 가진다.
- hello는 ID 없는 단일 최초 메시지다. 그 외 unsolicited 일반 응답은 protocol 오류다.
- 요청 ID와 session generation을 함께 검사한다. 완료된 ID를 재사용하지 않는다.
- 최대 frame 크기는 8MiB 제안. 헤더 값 검증 후 제한된 allocation을 한다.
- 요청 SQL·property 합계도 frame 예산에 포함한다. 과도한 JSON nesting/collection count를 거부한다.
- stdout은 프로토콜 전용이다. driver의 System.out 출력이 프레임을 오염시키지 않게 protocol output stream을 별도로 확보하고 System.out을 제한된 진단 sink로 대체한다.
- stderr는 기본 폐기 또는 제한된 redacted ring buffer다. 원본 driver stderr를 파일에 무조건 저장하지 않는다.
- malformed response는 복구 추측을 하지 않고 세션을 `Broken`으로 끝낸다. 중간 payload를 검색해 다음 JSON을 찾지 않는다.

## 6. 값 계약 (R07, R10)

SQL NULL은 `Null`, 빈 문자열은 `Text("")`로 구별한다. 모든 값은 명시 tag를 갖는다. JSON number만으로 i64/decimal을 표현하지 않는다. Rust 내부 i64는 정수로 사용할 수 있지만 wire는 decimal string이다. 부동소수의 NaN/±Infinity는 표준 JSON 숫자가 아니므로 string payload와 float tag를 사용한다.

| Rust 의미 | wire 표현 예시 | Java 접근·검증 |
|---|---|---|
| Null | `{type:"null"}` | getObject null / wasNull |
| Boolean | `{type:"bool",value:true}` | Boolean |
| Int32 | `{type:"i32",value:123}` | Integer, range 확인 |
| Int64 | `{type:"i64",value:"9223372036854775807"}` | Long, 정밀도 손실 없음 |
| Float64 | `{type:"f64",value:"1.5"}` | Double; NaN/Infinity 문자열 허용 |
| Decimal | `{type:"decimal",value:"123.4500"}` | BigDecimal.toPlainString, scale metadata |
| Text | `{type:"text",value:"한글"}` | UTF-8, NUL 및 emoji round-trip |
| Bytes | `{type:"bytes",value:"AP8="}` | base64, decoded byte budget |
| Date | `{type:"date",value:"2026-12-03"}` | LocalDate, timezone 변환 없음 |
| Time | `{type:"time",value:"00:30:00.123456"}` | LocalTime, precision 보존 |
| Timestamp | `{type:"timestamp",value:"2026-12-03T00:30:00.123456"}` | LocalDateTime, timezone 추정 금지 |
| TimestampTz | `{type:"timestamp_tz",value:"2026-12-02T15:30:00Z"}` | OffsetDateTime, instant 보존; DB가 원래 zone name을 보존한다고 주장하지 않음 |
| VendorText | `{type:"vendor_text",db_type:"uuid",value:"..."}` | 검증된 type adapter만 허용; 미검증 arbitrary object.toString 금지 |

날짜 무한대·BC·time with time zone·Oracle 특수타입은 초기 capability 표에서 개별 지원/미지원으로 기록한다. 불가능한 값은 string으로 슬쩍 변환하지 않는다. PostgreSQL timestamptz는 원래 입력 timezone 이름을 돌려주지 않을 수 있으므로 ISO offset string과 DB type 정보를 함께 유지한다.

컬럼은 ordinal, label, name, JDBC type code, vendor type name, nullable(yes/no/unknown), precision, scale을 포함한다. 두 컬럼 label이 같아도 ordinal은 유지한다. row의 컬럼 수와 metadata 길이가 다르면 protocol 오류다.

바인딩은 Java 타입 객체를 만든 뒤 target JDBC type과 함께 setter를 호출한다. scale을 적용해 값이 반올림될 수 있는 요청은 caller가 명시해야 하며 기본적으로 원래 scale을 유지한다. unsupported conversion은 DB 오류/InvalidArgument로 반환한다. [PreparedStatement API](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/PreparedStatement.html)

## 7. SQL 실행·다중 결과 정책 (R06, R30)

`execute`는 원본 SQL과 typed parameters를 전달한다. SQL을 대문자 변환하거나 SELECT 접두어로 조회 여부를 정하지 않는다. PreparedStatement.execute의 결과에 따라 row cursor 또는 update count를 반환한다. 영향 건수는 64-bit 경로를 우선하며 정확한 값 또는 unknown을 구분한다.

초기 SQL editor는 선택한 단일 문장 또는 전체 탭의 단일 문장을 보낸다. 라이브러리 자체도 PostgreSQL dialect parser로 AST 문장 수가 정확히 1인지 DB 실행 전에 검증한다. 파싱 실패·0개·2개 이상은 InvalidArgument/UnsupportedSqlSyntax다. 라이브러리는 세미콜론으로 나누지 않으며 client 검증만 신뢰하지 않는다. 문자열/주석/dollar quoting 내부 세미콜론은 정상이다. parser가 이해하지 못하는 벤더 문법을 조용히 우회하지 않는다. 이 guard는 SQL 문장 경계 검증이며 읽기 전용 또는 SQL 안전성을 보장하지 않는다. PostgreSQL extended query mode에만 의존해 다중문장 차단을 주장하지 않는다.

stored procedure와 batch는 초기 capability에서 미지원이고 CALL 등 다중 결과 가능 문장은 초기 parser 정책에서 실행 전에 거부한다. 단일 문장 guard를 통과해도 예상 밖 다중 JDBC 결과가 나타나면 getMoreResults(CLOSE_CURRENT_RESULT)로 감지하고 MultipleResultsUnsupported와 unknown side-effect 상태를 명시한다. 첫 결과만 읽고 성공으로 종료하지 않는다. 이미 발생한 DB side effect를 rollback했다고 추정하지 않는다. 이러한 오류는 자동 재실행 대상이 아니다.

## 8. Paging·메모리·cursor (R08, R09)

실행 옵션은 `page_rows`, `row_limit`, `fetch_size`, `query_timeout`, `max_cell_bytes`, `max_page_bytes`를 명시한다. 범위는 1단계 성능 기준을 따른다. 0을 무제한 의미로 해석하지 않는다. page는 row 배열과 `has_more`, `limit_reached`, `rows_read`를 반환한다. 실제 EOF와 row cap 때문에 멈춘 상태는 다르다.

최대 한 row의 lookahead로 `has_more`를 판정할 수 있다. lookahead 때문에 사용자 total cap을 초과해서 표시하지 않는다. row cap에 도달했는데 더 존재하는지 확인이 불가능하면 `limit_reached=true`, `has_more=unknown`을 허용하는 명시 상태를 쓴다. 처음부터 정확한 전체 행 수를 얻기 위한 COUNT 쿼리를 자동 실행하지 않는다.

PostgreSQL에서 `fetchSize`만 설정해서는 driver 내부 전체 buffering을 막는다고 말할 수 없다. 공식 제한을 반영해 두 정책을 분리한다. [pgJDBC cursor](https://jdbc.postgresql.org/documentation/query/)

1. **제한 조회**: auto-commit 유지. row cap과 JDBC maxRows를 사용하고 실제 memory를 측정한다. consumer에 넘기는 page는 bounded지만 driver 내부 메모리 절대 상한은 보장하지 않는다.
2. **명시적 스트리밍**: caller가 manual transaction을 선택하고 forward-only·positive fetch size·single statement 조건을 만족할 때만 capability를 제공한다. cursor가 열려 있는 동안 transaction이 유지됨을 앱에 알린다. EOF/close 후에도 manual transaction commit/rollback은 caller 책임이다.

자동 커밋인 세션을 대량 조회 때문에 몰래 manual로 바꾸지 않는다. 별도 read-only streaming connection을 향후 제공할 경우 다른 snapshot·session임을 public API와 UI에 나타낸다. 임의 SQL을 read-only라고 추측하여 내부 tx commit하는 구현은 금지한다.

scalar 읽기 전에 가능한 length 정보를 검사하고 text/binary stream을 제한된 buffer로 읽는다. driver 자체가 큰 값을 미리 materialize할 수 있다는 한계를 남긴다. 현재 page byte budget에 다음 row가 들어가지 않으면 다음 page로 넘기되, row 자체가 한도보다 크면 `ValueTooLarge`로 cursor를 닫는다. 손실된 값을 정상 value로 반환하지 않는다. worker `-Xmx`는 heap 방어선이며 전체 process RSS cap이나 안전한 cancellation을 보장하지 않는다.

## 9. 메타데이터 API (R11, R19)

지원 요청은 Catalogs, Schemas(catalog, pattern), Tables(catalog,schema_pattern,table_pattern,types), Columns(catalog,schema_pattern,table_pattern,column_pattern), PrimaryKeys(catalog,schema,table), Capabilities다. Java DatabaseMetaData를 호출하며 UI가 system catalog SQL을 조립하지 않는다.

pattern과 exact identifier를 구분한다. exact 이름의 `%`와 `_`는 metadata search escape로 처리한다. nullable/unknown 구분과 compound PK sequence를 유지한다. schema와 table 이름을 dot으로 단순 분할하지 않는다. metadata 결과도 페이지·행 한도를 적용하고 모든 내부 ResultSet을 닫는다.

JDBC는 일부 미제공 metadata에 빈 ResultSet을 반환할 수 있다. 따라서 실제 empty와 driver unknown을 항상 완벽히 분별할 수 있다고 주장하지 않는다. driver가 명시 unsupported 예외를 던지면 Unsupported, 검증된 지원 조합의 빈 결과는 Empty, 지원 근거가 없으면 Unknown으로 표기한다. [DatabaseMetaData API](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/DatabaseMetaData.html)

테이블 조회 SQL 생성은 DB dialect 계층에서 identifier quoting·schema qualification·row limit 문법을 적용한다. 초기 PostgreSQL은 `"`를 두 번 escape한다. Oracle 제한 구문은 Oracle gate 이후 활성화한다. 생성 SQL도 사용자 실행과 같은 작업 경로를 거친다.

## 10. 트랜잭션과 state machine (R15, R20, R28)

연결 상태는 Starting → Connecting → Ready → Executing/Fetching → Ready, Closing → Closed이며 어디서든 Broken으로 전이할 수 있다. 취소는 job state이며 connection state와 분리한다. 재연결은 기존 Session을 부활시키지 않고 새 generation을 만든다.

트랜잭션 상태는 AutoCommit, ManualIdle, ManualActive, ManualFailed, Unknown이다. JDBC 일반 API만으로 모든 driver의 active/failed 상태를 정확히 알 수 없으므로 adapter가 확인하지 못하면 Unknown을 사용한다. 수동 모드에서 SQL 실행 후 conservative active로 표시할 수 있으나 읽기/쓰기 여부를 문자열 분석으로 확정하지 않는다.

JDBC Connection의 auto-commit 변경은 transaction에 영향을 줄 수 있으므로 active manual 상태에서 단순 toggle로 commit하지 않는다. caller는 먼저 commit 또는 rollback을 명시하거나 RejectIfPending 오류를 받는다. SQL로 BEGIN/COMMIT/ROLLBACK을 직접 실행하면 상태 관찰이 불확실해질 수 있어 explicit API 사용을 권장하고, 신뢰할 수 없는 경우 Unknown으로 표시한다. [Connection API](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Connection.html)

`commit`/`rollback`은 cursor를 먼저 닫거나 OpenResult 오류를 반환하는 정책을 일관되게 적용한다. 초기에는 OpenResult를 권장한다. commit 성공 응답을 받기 전에 pipe가 끊기면 결과는 UnknownOutcome이다. 자동으로 commit을 다시 보내거나 원래 SQL을 재실행하지 않는다. DB 측 확인 절차를 안내한다.

정상 close의 기본 정책은 RollbackPending이다. UI에서 사용자가 종료 취소를 선택할 수 있도록 RejectIfPending도 제공한다. commit을 의미하는 close 옵션은 제공하지 않고 명시적 commit 호출을 사용한다. Drop과 강제종료는 어떤 경로에서도 commit을 보내지 않는다. rollback 자체 실패시 close를 이어서 수행하되 실패를 잃지 않는다.

## 11. 취소·timeout·종료 (R12, R13, R16)

job state: Queued/Running → CancelRequested → Succeeded/Failed/Cancelled/UnknownOutcome. CancelRequested는 최종 성공이 아니다. 작업이 이미 완료된 경우 `AlreadyFinished`를 반환하고 완료 결과를 보존한다. cancel acknowledgement는 제어 요청 수신 또는 Statement.cancel 반환을 뜻하며 SQL 종료 응답과 별개다.

`Statement.cancel`은 DB/driver 지원에 달려 있고 별도 thread에서 호출 가능하도록 설계한다. 일반 execute lock에 가로막히지 않는다. driver가 unsupported를 반환하면 능력 상태와 오류를 전달한다. cancel 후 SQLState와 driver 결과에 따라 작업이 취소되었는지 판정한다. 취소 요청 뒤 DML이 성공할 수 있으므로 무조건 Cancelled로 덮어쓰지 않는다. [Statement API](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Statement.html)

시간 제한은 startup, connect, query, request/IPC, shutdown으로 분리한다. query timeout은 JDBC setQueryTimeout과 외부 watchdog을 함께 사용할 수 있으나 단위 반올림과 0 의미를 명시한다. 외부 request deadline 도달 시 worker kill→wait로 강제 회수한다. 사용자 cancel은 별도 제어 경로이며 watchdog이 graceful cancel을 시도했다고 표시하지 않는다. worker 강제 종료 후 세션은 Broken이며 자동 복구하지 않는다. close/cancel timeout 중에도 UI 이벤트 루프는 block하지 않는다.

강제 종료는 DB transaction이 반드시 즉시 rollback됐다는 증거가 아니다. DB가 연결 종료를 인식하기 전까지 지연될 수 있고, auto-commit DML은 이미 반영됐을 수 있다. UnknownOutcome/RequiresReconnect를 명시하고 사용자가 별도 세션에서 확인하도록 한다.

부모 stdin EOF 시 worker는 active statement cancel, result/statement close, pending tx rollback, connection close를 best effort 수행하고 종료한다. Java 비협조 thread 때문에 끝나지 않으면 supervisor deadline으로 회수한다. 앱 crash시 orphan 프로세스 방지 범위는 플랫폼별 테스트로 기록하며 OS 전체 sandbox처럼 과장하지 않는다.

## 12. 비밀·오류·로그 (R17, R18, R22)

credential은 Rust의 secret wrapper에서 가능한 짧게 보유하고 IPC stdin으로만 전달한다. `Debug`에서 property 전체를 출력하지 않는다. Java Properties/String과 IPC serialization 과정에는 메모리 복사가 존재하므로 완전 zeroization을 보장하지 않는다. OS 키체인 접근은 앱 코어가 맡는다.

연결 URL에 password/token/userinfo 등 secret이 포함되면 저장·진단에서 마스킹하고, 가능하면 sensitive property로 분리하도록 validation 오류를 제공한다. arbitrary driver property 전체를 공개 설정이라고 가정하지 않는다. known secret key와 사용자가 secret으로 분류한 값을 redaction list로 전달한다. 오류 안에 해당 원문이 있으면 치환한다. 짧거나 빈 secret 처리·URL encoding variant·case-insensitive key를 시험한다.

SQLException의 SQLState, vendor code, redacted message, bounded cause chain을 보존한다. stack trace·전체 SQL·parameter·결과 행은 기본 로그에서 제외한다. 원본 오류 메시지 보존 요구는 비밀 마스킹 후 의미를 유지하는 것으로 해석하며 비밀번호 노출보다 우선하지 않는다. [SQLException API](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/SQLException.html)

진단 이벤트는 연결 시작/종료, driver version, operation ID, duration, row count, error category, lifecycle transition만 포함한다. 로그 파일을 사용하는 소비자는 path/rotation/retention을 별도 결정한다. 라이브러리 기본은 disk log 없음이다. worker stderr 원문을 error.toString에 붙이지 않는다.

TLS는 PG verify-full 설정을 검증 기준으로 삼는다. require/prefer를 인증서 검증 완료와 동일시하지 않는다. CA 경로와 hostname을 전달하고 오류를 원인별 구분한다. 전역 trust-all factory를 제공하지 않는다. 사용자 선택으로 검증을 끄는 경우 앱이 위험 상태를 표시하며 해당 모드는 별도 capability evidence다. [pgJDBC TLS](https://jdbc.postgresql.org/documentation/ssl/)

## 13. 패키징·라이선스·업데이트 (R02, R03, R23)

Java 17 bytecode를 baseline으로 하며 bundled runtime의 정확한 vendor/build/SHA를 manifest에 고정한다. 후보는 Temurin 등 재배포 가능한 OpenJDK 배포본이다. 플랫폼마다 해당 CPU용 runtime을 패키징한다. macOS aarch64에 x64 runtime을 넣어 Rosetta 의존성을 숨기지 않는다.

jlink는 필요한 Java 모듈과 의존성을 묶는 도구다. 개발자는 생성 runtime 업데이트를 책임진다. 최소 모듈 가설은 java.sql, java.logging, java.naming, java.management, jdk.crypto.ec와 요구 시 jdk.charsets/java.security.jgss이며, 실제 드라이버·TLS·인증 경로 테스트로 확정한다. 모듈 수를 줄이는 최적화보다 호환성 증거를 우선한다. [jlink](https://docs.oracle.com/en/java/javase/17/docs/specs/man/jlink.html)

Temurin의 배포 조건은 포함된 license/notice를 검토하고 bundle에 보존한다. 공식 FAQ는 GPLv2 with Classpath Exception을 명시한다. 라이브러리 자체 license와 JRE license를 혼동하지 않는다. binary source 제공 의무 등 필요한 distribution 기록을 release checklist에 남긴다. [Temurin FAQ](https://adoptium.net/docs/faq/)

pgJDBC를 bundle에 포함할 경우 BSD-2-Clause notice를 포함한다. 기본은 사용자가 JAR을 등록하며 CI download는 검증된 버전·checksum을 사용한다. Oracle JAR은 검증되지 않은 재배포를 하지 않는다. artifact download URL과 checksum을 버전 manifest에 기록하고 네트워크 다운로드 실패를 build 성공으로 숨기지 않는다. [pgJDBC license](https://jdbc.postgresql.org/license/)

release archive는 crate examples, worker JAR, runtime, THIRD_PARTY_NOTICES, manifest, smoke script를 포함한다. SDK와 desktop bundle의 소유 경로를 구분한다. 보안 업데이트는 runtime 버전을 올리고 전체 native smoke/TLS/type tests를 다시 실행한다. 자동 updater는 별도 서명·rollback 설계 없이 추가하지 않는다.

## 14. Gitflow·작업 분담·통합 (R24)

독립 저장소의 `main`은 검증된 release 기준, `develop`은 통합 기준이다. 작업 branch는 `codex/feature/<topic>`, release는 `codex/release/<version>`, hotfix는 `codex/hotfix/<topic>`를 사용한다. 사용자 gitflow 의도와 앱의 기본 codex prefix를 함께 충족하기 위해 feature prefix를 저장소 gitflow 설정에 반영한다. 원격 GitHub는 public source 저장소다.

작업 분담은 (A) Rust transport/API, (B) Java worker, (C) integration/packaging/docs처럼 소유 파일을 분리한다. 메인은 frozen wire/API 계약을 전달하고 agent별 worktree를 만든다. agent는 자기 변경만 commit하고 테스트 명령·결과·잔여 결함을 보고한다. 메인은 diff, secret scan, 계약 일치, 실제 DB 시험을 확인한 뒤 no-ff merge 또는 명시 cherry-pick으로 develop에 통합한다. 실패한 gate를 통과로 변경하기 위한 문서 수정은 금지한다.

release branch는 feature freeze 후 전체 matrix를 통과하고 main에 merge/tag한 뒤 develop에도 반영한다. hotfix는 main에서 시작해 main/develop 모두 반영한다. main/develop 직접 강제 push 금지. 공개 게시 전에 모든 신규 파일의 범위와 third-party artifact를 검토한다. 기존 사용자 home/상위 repository는 add/push 대상이 아니다.

## 15. 완료 검토의 구체 산출물

`docs/VALIDATION.md`는 R01..R30 각각 구현 상태, test ID, 실행 명령, host, 날짜, commit, evidence, 결함/다음 조치를 기록한다. `docs/COMPATIBILITY.md`는 DB/JAR/JRE/OS/capability 행을 가진다. PASS는 실제 실행된 검증에만 쓴다. CI workflow가 존재하지만 실행되지 않았으면 Pending이다. Windows runner 없이 macOS에서 cross compile만 했다면 Windows 동작은 미검증이다.

기획과 코드가 다르면 먼저 어느 쪽이 잘못됐는지 판정한다. 예를 들어 auto-commit에서 fetch size만 설정하고 bounded memory라 주장한 경우 기획·개발 둘 다 수정해야 한다. 드라이버가 cancel을 지원하지 않는데 UI가 완료로 바꾸면 개발 결함이다. 테스트용 fake worker만 성공한 경우 실제 JDBC gate 미달이다. 각 결함은 목표→설계→공식 참고 순서로 재검토 후 새 개발 지시를 낸다.

## 16. 여러 DB adapter 설계 — 기준선 0.2

`Session::connect`는 정상 `jdbc:` URL과 사용자가 지정한 driver class/JAR를 허용한다. JDBC URL prefix에서 PostgreSql/SQLite/Oracle/Generic dialect를 판별한다. transport protocol과 기존 ConnectOptions/ExecuteOptions/Value는 유지한다. `SqlDialect`, `SqlDialect::from_jdbc_url`, `validate_statement(sql,dialect)`, `Session::dialect()`는 additive API다. 기존 `validate_single_statement(sql)`은 PostgreSQL helper로 남겨 consumer 호환성을 지킨다.

실행 시 해당 dialect parser로 exactly-one을 검증한다. JDBC `?` bind와 PostgreSQL `??` operator escaping은 PostgreSQL validation token stream에만 적용하며 실제 SQL을 재작성하지 않는다. Oracle parser는 Oracle SQL을 대상으로 하고 PL/SQL block·CALL은 초기 미지원이다. Generic은 다른 JDBC driver의 연결을 허용하지만 SQL parser가 지원하는 단일 SQL만 실행한다. Cypher·Gremlin·Mongo query language는 generic SQL과 같다고 취급하지 않는다. 실제 검증된 query-language adapter가 생길 때 별도 정책을 추가한다.

worker는 DB product name을 확인한 후 vendor별 옵션을 적용한다. PostgreSQL connectTimeout/loginTimeout property를 Oracle/SQLite에 강제로 넣지 않는다. 외부 process watchdog은 모든 vendor에 적용된다. Oracle 전용 timeout property는 공식 JDBC 기준과 테스트 후 매핑한다. 미지원 setFetchSize/setQueryTimeout이 나오면 조용히 무시하지 않고 capability 및 오류로 알려준다.

SQLite Xerial driver는 native library를 JAR에서 추출하므로 두 target의 native 포함 여부와 writable temporary directory를 검증한다. 프로세스 격리는 네이티브 driver crash에도 UI가 종료되지 않는 경계다. driver가 보고하는 JDBC INTEGER와 실제 64-bit SQLite integer 값의 차이를 처리하여 i64가 i32로 잘리지 않게 한다. BLOB/CLOB은 제한된 stream으로 읽는다. 저장된 REAL과 TEXT를 동일 Decimal로 위장하지 않는다.

Oracle/Generic metadata capability는 driver metadata 결과와 실제 테스트를 구분한다. driver가 connection을 열 수 있다는 사실만으로 해당 DB의 모든 기능을 Supported로 바꾸지 않는다. 지원표는 product·server major·JAR SHA·JRE·OS·기능의 교차 조합이며 PostgreSQL10..최신도 각 major 행으로 관리한다.

## 17. Neo4j JDBC 검증 설계 — 기준선 0.3

첫 경로는 기존 Generic SQL grammar와 `org.neo4j.jdbc.Neo4jDriver`를 그대로 사용하고 연결 property `enableSQLTranslation=true`를 사용자가 명시한다. 공식 full-bundle만 SQL translator를 포함하므로 bundle 종류를 구별한다. URL `jdbc:neo4j://localhost:<port>/neo4j`와 credential stdin 전달, 기존 worker framing/page/cell/deadline/transaction 경계를 보존한다. JDBC driver의 setMaxRows/fetchSize/queryTimeout/metadata 구현 차이는 실제 결과로 판단한다. scalar JDBC 타입만 기존 Value에 매핑하며 복합 graph object를 문자열로 몰래 축소하지 않는다.

native Cypher는 기존 execute의 single-SQL 정책을 약화하지 않는다. 구현 전 별도 query-language API 및 conservative grammar 범위를 메인에 제안한다. Cypher procedure·subquery·write keyword 차단을 단순 세미콜론 split이나 문자열 regex로 대신하지 않는다. 실제 안전한 subset을 증명하지 못하면 SQL translation 경로만 공개한다.

Oracle 검증은 JDBC_TEST_ORACLE_* 환경을 사용하는 ignored test로 분리한다. SELECT FROM dual, 정확한 NUMBER 문자열·NULL·timestamp, metadata, 사용자 소유 disposable table과 두 연결의 commit/rollback 관찰이 목표다. DDL implicit commit은 테스트 setup/teardown에만 사용하며 제품 transaction guard 의미와 혼합하지 않는다.

## 18. 두 플랫폼 IPC 장애 주입 검증

테스트 전용 std Rust executable을 해당 host rustc로 빌드하고 실제 child process로 실행한다. Unix script/shebang 의존 및 cfg(unix) gate를 제거한다. production protocol/API에 테스트 플래그를 추가하지 않는다. Windows process handle signaled 상태 또는 PID 부재를 확인하여 kill 요청 성공만으로 회수 완료라 주장하지 않는다. force-close는 execute 수신 marker 이후 실행하여 실제 inflight 요청 종료를 증명한다. 모든 native 결과는 R02/R16/R21 증거 표에 기록한다.

## 19. 문서형 scalar 표현

PG OTHER 중 json/jsonb/uuid만 명시적 allowlist로 bounded character stream을 읽는다. metadata jdbc_type=OTHER와 type_name을 그대로 노출하고 값은 Text이다. JSON 문자열을 decode/re-encode하지 않으므로 client 변환으로 숫자 정밀도가 변하지 않는다. JSONB는 DB가 반환한 canonical representation이며 입력 lexical 원문과 같다고 보장하지 않는다. SQLite JSON은 TEXT storage와 동일 bounded stream 경로를 사용하며 JSONB blob과 혼동하지 않는다. SQL NULL은 Null, JSON literal null은 Text("null")이다. 셀 초과는 ValueTooLarge, pagebytes 초과는 다음 page로 분할하거나 단일 row조차 넘으면 오류로 처리한다.

## 20. 단계5 상태·capability·metadata deadline 교정

ManualFailed에서 execute/metadata/fetch/commit/set_auto_commit는 거부되며 상태는 유지된다. close(RollbackPending) 또는 명시rollback만 정리할 수 있다. SQLite가 일부 SQL오류 후 DB transaction을 계속 허용하더라도 bridge는 rollback-required 정책을 일관되게 적용한다.

Oracle SQL은 기존 단일문장 AST를 재사용한다. Query/Insert/Update/Delete/Merge는 기존 수동active 상태를 유지한다. 그 외 Oracle statement는 private IPC implicit_commit_possible 플래그로 전달하여 JDBC prepare/execute 시도 전에 Unknown으로 바꾼다. 실패시도에도 앞선 DML이 commit됐을 수 있으므로 error.outcome_known=false로 표시한다. Unknown에서 autoCommit=true와 RejectIfPending close는 거부하며 명시commit/rollback 성공으로ManualIdle을 회복한다. rollback이 이전DDL의commit을 취소한다는 뜻은 아니다. 연결은 Ready일 수 있고 강제종료의Broken/Unknown과 구분한다. 서버 함수의 autonomous transaction 등 숨은 effect까지 정적SQL분류가 보증하지 않는다.

Supported capability는 명시 adapter+driver가 제공하는 기능이며 모든버전/OS 검증인증이나현재연결정상보장이 아니다. 미식별driver의 supportsTransactions=true만으로Supported로승격하지 않는다. 버전별실증은COMPATIBILITY 별도표이다. streaming은PostgreSQL product와org.postgresql.Driver가일치하고 명시manual모드에서만Supported로갱신되며 AutoCommit/SQLite/generic은Unknown이다. 실제사용에는Ready와ManualIdle/Active, forward-only/positivefetchsize/singleSQL조건이필요하다.

metadata query_timeout>0은 min(query_timeout,request_timeout)의 요청전체supervisor기한이다. JDBC metadata호출은ResultSet이반환될때까지 Statement를노출하지않을수있으므로 시간이초과되면kill/reap후Timeout, Broken, Unknown transaction, outcome_known=false를반환한다. query_timeout=0은request_timeout만적용한다. 이는 정상JDBC metadata예외의SQLState/vendorcode보존과별개다. row/cell/pagecaps는반환된결과에계속적용한다.

## 21. 단계5 오류 경계 교정

명시 close(RollbackPending)에서 rollback/getAutoCommit/close 실패를 성공으로 숨기지 않는다. 다른 cleanup을 계속 시도한 뒤 최초 SQLException의 SQLState/vendor code를 보존하고 Broken/Unknown/outcome_known=false를 반환하며 worker를 회수한다. Drop은 동일 cleanup을 best effort로 수행한다.

worker error envelope의 ok 타입, error 필드 및 Error schema가 잘못되면 Protocol 오류와 함께 worker를 kill/reap한다. 정상 JDBC 오류의 의미와 malformed protocol을 구분한다.

PostgreSQL native JDBC timer는 사용자취소와 같은 SQLState57014를 사용하므로 worker 독립 타이머가 최초원인을 기록한 뒤 Statement.cancel을 호출한다. 이 경로에서는 중복 native timer를 끈다. 사용자 cancel이 먼저면 Cancelled, timer가 먼저면 Timeout이며 원래 SQLState/vendor code는 유지한다. SQLite도 같은 세대별 의도 보존 원칙을 사용한다. 강제 supervisor timeout은 별도로 Broken/Unknown 결과이다.


## Cassandra JDBC profile

Use the existing per-session Java 17 worker, Generic single-statement parser and the unmodified ING JDBC bundle. Configure the driver class, local data center and keyspace on connection. Verify the driver reports Cassandra before advertising any adapter-specific capabilities. Attempting to enter an unsupported transaction mode must leave the session in auto-commit. Exercise startup with the reduced Java runtime used in distribution.

The ING 5.0.5 `getCharacterStream` implementation calls `getBytes`, requesting a
ByteBuffer codec for CQL TEXT and failing even on `system.local.release_version`.
Only the identified Cassandra product + ING driver uses `getString` for JDBC
character types. The UTF-8 cell budget and page/frame limits still apply before
IPC publication. The scalar may be materialized inside the driver first; the
worker heap ceiling is the isolation limit, not an individual-cell streaming
guarantee. No generic object-to-string fallback is introduced.

## Windows alpha 경로 경계 보정

1단계 R02/T02 alpha 예외를 세 경계로 구현한다. Java executable은 Windows
ASCII 설치 경로를 요구하고 비ASCII이면 연결 전에 relocation 오류를 반환한다.
worker는 ASCII basename `jdbc-worker.jar`를 사용한다. Unicode 또는 긴 부모
경로에서는 OS wide child cwd와 상대 basename으로 Java17 ANSI argv 변환을
피하고, 일반 ASCII 경로에서는 원래 cwd를 보존한다. driver JAR는 canonical
Windows prefix를 Java NIO 형태로 정규화한 뒤 UTF-8 JSON으로 전달하므로
Unicode basename과 긴 경로를 별도로 실제 검증한다.

child cwd를 바꿔야 하는 경우 plain relative SQLite 파일명은 원래 cwd 기준
절대화한다. `:memory:`는 유지하고 모호한 상대 `file:` URI는 명시적으로
거부한다. 드라이버 고유 파일 property는 절대 경로를 사용해야 한다. 프로세스
명령 인자에 비밀번호를 넣지 않으며, stderr 보호와 CREATE_NO_WINDOW를 유지한다.
8.3 short-name이나 unsafe FFI에 의존하지 않는다. UI가 설치 위치를 사전
안내하는 것과 SDK가 부적합 위치를 거부하는 것은 각각 별도 책임이다.
## Oracle operational gate mechanics

Use isolated Docker fixtures only. Fixture setup installs JDBC_TEST_SLEEP(seconds)
in the temporary test schema via SQLPlus; product execution remains one SELECT,
with no general PL/SQL bypass. Grant only CREATE SESSION/TABLE and quota for the
application role; create the sleep function from fixture administration and grant
its owner only the package access needed to compile. ADB tests move from ADMIN
to the same restricted application schema. Bounded cancellation tests cap waits
and accept no silent retries or automatic replay. Driver SQL failure must retain
its SQLState/vendor code; supervisor termination must be Broken/Unknown instead
of claiming a confirmed rollback. TLS failures are isolated failed connects.

Observed26ai ojdbc17 uses SQLTimeoutException/72000/1013 even for explicit cancel.
Oracle therefore joins the generation-checked independent deadline path: its
native timer is disabled and first intent distinguishes Timeout from Cancelled,
while SQLState/vendor codes survive. Bytes bound explicitly as BLOB use setBlob
with their exact length on Oracle; RAW remains the ordinary VARBINARY binding.
A supplied nonzero BLOB length must equal the actual bytes. These changes follow
actual failures in run46938925894 and require both Oracle version reruns.

For Oracle execute and each fetch request, the supervisor budget is min(runtime.request_timeout, query_timeout+2seconds), using saturating addition. query_timeout=0 disables the query-specific deadline but never disables request_timeout. Omitted options use the existing30second query default; no public API default changes. Metadata initial requests retain their existing stricter budget. Other dialects retain their existing request semantics. A response received before the receiver deadline can win; after watchdog expiry the worker is reaped and state remains Broken/Unknown even if a late reply races with teardown. No execution is automatically replayed. User cancel remains cooperative and force_close remains a separate explicit operation.

Test-only cleanup may retry DROP of its own random fixture table for ORA-00054 only, at most20attempts separated by500ms. This handles server DML-lock release after a killed client; it is not a retry of application writes or a Docker/test-suite retry. All other errors fail immediately and the container is removed in finally.

Oracle fixture scripts build an isolated jlink client runtime from the selected JDK17 and the product module list. Only javac/jlink/keytool tooling uses the full JDK; every JDBC test worker uses the reduced runtime. Success-only evidence contains public version/hash/module fields, never credentials or local connection addresses. Full-JDK runs remain separate historical evidence.


## 워크시트 런타임 추가 설계

JDBC-TX/CELL/REF의 bootstrap, typed conditional DML/savepoint, Oracle OUT/function return 수명은 [한국어 설계·검수 계획](WORKSHEET-JDBC-PLAN.ko.md)에 구체화했다. 구현 전 계획이며 기존 API/지원 판정을 확대하지 않는다.
