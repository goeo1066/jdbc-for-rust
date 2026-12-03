# JDBC for Rust — 3. 공식 자료·참고 제품·정합성 검토

> Planning/history document: later correction sections supersede initial proposals.
> Actual completion is tracked in VALIDATION, COMPATIBILITY and POSTGRES-VERSIONS;
> planned features and workflow definitions are not test passes.

- 검토일: 2026-12-03 (Asia/Seoul)
- 순서: 01 목표/테스트 작성 → 02 상세설계 작성 → 본 자료 대조 및 수정 → 메인 검토 → 개발 지시
- 상태: 설계 검토. 기능 구현/플랫폼 실행 성공을 뜻하지 않음.

## 1. 자료별 근거와 반영

이 프로젝트는 UI를 구현하지 않으므로 제품의 시각 디자인을 복제하지 않는다. DB Workbench의 요구를 수용할 수 있도록 값·작업·상태 계약을 마련한다. 공식 자료에서 확인한 사실과 아래 설계 판단을 구분한다.

| 자료 | 확인한 사실 | 설계 판단·반영 | 추적 |
|---|---|---|---|
| [Java 17 Connection](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Connection.html) | 연결에 transaction이 귀속되고 auto-commit 및 명시 commit/rollback API 제공 | 세션당 하나의 worker, auto-commit 변경 전 pending tx 처리, Drop commit 금지 | R14/R15/R28, 상세10 |
| [PreparedStatement](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/PreparedStatement.html) | typed parameter와 target SQL type 지정 지원 | parameter index/type/scale 계약, 원문 SQL과 값 분리 | R06/R07, 상세6–7 |
| [Statement](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Statement.html) | cancel은 DB·driver 지원에 의존하며 query timeout/close 제공 | cancel request와 completion 분리, 제어 thread·deadline·kill fallback | R12/R13/R16, 상세11 |
| [SQLException](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/SQLException.html) | message, SQLState, vendor code, chained exception 존재 | 구조화된 error와 bounded cause, secret redaction | R17/R22, 상세12 |
| [DatabaseMetaData](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/DatabaseMetaData.html) | driver+DB 조합의 정보, pattern filter, metadata ResultSet | metadata API·paging·unknown 지원 상태 및 exact name escaping | R11/R19, 상세9 |
| [pgJDBC query](https://jdbc.postgresql.org/documentation/query/) | 기본 buffering과 cursor 조건이 다름 | AutoCommit 제한 조회와 Manual streaming 분리, 메모리 실측 | R08/R15, 상세8 |
| [pgJDBC initialization](https://jdbc.postgresql.org/documentation/use/) | service loading과 URL/properties 연결 옵션 제공 | explicit driver class·JAR와 Properties 연결, URL secret 검토 | R04/R05/R22, 상세3/12 |
| [pgJDBC threading](https://jdbc.postgresql.org/documentation/thread/) | connection 동시 호출의 thread safety를 보장하지 않음 | 세션 직렬화, Statement.cancel만 좁은 동시 제어 경로 | R12/R14, 상세4 |
| [pgJDBC TLS](https://jdbc.postgresql.org/documentation/ssl/) | verify-full은 chain/hostname 검증, require는 동일한 보장이 아님 | 인증서/호스트 실패 시험, insecure와 verified 분리 | R18, 상세12 |
| [jlink](https://docs.oracle.com/en/java/javase/17/docs/specs/man/jlink.html) | 모듈과 의존성을 포함하는 runtime image 생성 | native target별 bundle, module 목록은 실제 드라이버 경로로 확정 | R02/R03/R23, 상세13 |
| [Temurin FAQ](https://adoptium.net/docs/faq/) | 배포 license 정보 제공 | pinned runtime + notices/source provenance release gate | R23, 상세13 |
| [pgJDBC license](https://jdbc.postgresql.org/license/) | BSD-2-Clause와 binary notice 조건 | user-provided JAR 기본; bundled 경우 notice 포함 | R23, 상세13 |
| [Gson releases](https://github.com/google/gson/releases) | 정식 versioned JSON library | 직접 만든 JSON parser를 피하고 version/checksum pin | R21/R23, API6 |
| [sqlparser](https://docs.rs/sqlparser/latest/sqlparser/) | dialect 기반 AST parsing API | library 자체 exactly-one guard, 원문 실행 유지 | R30, API7 |

## 2. 참고 DB 클라이언트와 library 계약 연결

| 참고 제품 | 참고점 | 라이브러리 적용 | 초기 제외/주의 |
|---|---|---|---|
| [DataGrip 연결 설정](https://www.jetbrains.com/help/datagrip/data-sources-and-drivers-dialog.html) | driver/connection 분리와 credential 저장 선택 | DriverConfig/ConnectOptions 분리, 비밀 저장은 소비자 책임 | 제품 자체 password storage를 그대로 재현하지 않음 |
| [DataGrip macOS keymap](https://www.jetbrains.com/help/datagrip/reference-keymap-mac-default.html), [Windows keymap](https://www.jetbrains.com/help/datagrip/reference-keymap-win-default.html) | 플랫폼별 action 중심 단축키 | execute/cancel/commit/rollback을 UI와 독립된 명령으로 제공 | 키 이벤트·focus는 library 범위 밖 |
| [DBeaver documentation](https://dbeaver.com/docs/dbeaver/) | 여러 DB와 driver 중심 도구의 비교 대상 | driver/DB별 capability, metadata lazy load에 필요한 API | 각 DB를 무검증 supported로 광고하지 않음 |
| [Oracle SQL Developer 가이드](https://docs.oracle.com/en/database/oracle/sql-developer/19.4/rptug/sql-developer-concepts-usage.html) | worksheet와 연결·transaction 동작 참고 | session-bound tx, 명시 commit/rollback, Oracle adapter 분리 | Oracle 실환경 테스트 전 미검증 |
| [Postico 2](https://eggerapps.at/postico2/) | 연결 탐색, 여러 SQL 파일/탭, table·column 표시가 중심 | 빠른 metadata 요청, cancel 가능한 결과 page, 작은 public contract | 화면 미학·자동 저장은 db-workbench 책임; cell editing은 후속 |

DataGrip/DBeaver/SQL Developer/Postico는 기능 설계 참고이며 소스·아이콘·상표·디자인 asset을 복제하지 않는다. 본 라이브러리의 기술 근거는 위 Java/JDBC/driver 공식 자료다. 제품별 UI 비교의 상세 링크·키맵 검증은 db-workbench의 단계3 문서가 담당한다.

## 3. 발견한 불합치와 해결

### C01. 자체 Rust JVM 목표와 실제 연결 요구

기존 `jdbc.jvm/rust`는 JVM 없는 자체 runtime 연구이며 실제 JDBC 실행이 없다. 그것을 바로 소비하면 요구사항의 SELECT 1 선행 gate를 만족하지 못한다. 사용자 선택에 따라 production은 bundled JVM worker로 결정하고 연구 코드는 별도 보존한다. 01의 목표/제외, 02 구조/패키징, README 지원 상태에 동일 구분을 유지한다. **분류: 기획 결정 반영.**

### C02. fetchSize와 bounded memory의 혼동

page 단위 IPC만으로 driver 내부 전체 적재를 막지 못한다. PostgreSQL manual transaction cursor 조건을 반영하여 제한 조회와 streaming을 분리했다. native RSS benchmark는 Java+Rust를 합산한다. **분류: 계획 결함 예방, 01 T08/성능 및 02 상세8 수정.**

### C03. 실행 thread가 stdin까지 처리하는 취소 불가 구조

동기 request loop가 execute에 block되면 cancel을 읽을 수 없다. Java input dispatcher와 operation executor/control executor를 분리하고 Rust writer lock을 응답 대기 중 유지하지 않는다. **분류: 설계 검증 요구, T12/T21.**

### C04. auto-commit 토글/close의 암묵 commit

편의상 toggle/close가 commit을 유발하면 transaction 종료 선택 요구와 충돌한다. active manual tx에서 auto-commit 활성화는 사전 commit/rollback 요구, close는 rollback 또는 reject다. **분류: 안전한 의미 결정, R15/R28.**

### C05. SQLState만 남기고 원본 오류·비밀을 처리하지 않음

오류 message 보존과 credential 보호를 함께 만족해야 한다. 구조화 code/state + redacted message + 제한된 cause chain으로 정했다. raw stderr/stack trace는 기본 노출하지 않는다. **분류: 설계 구체화, R17/R22.**

### C06. JSON number에 정밀 값을 넣는 문제

i64/decimal은 wire string tag로 보존한다. timestamp와 timestamp-with-timezone을 분리한다. float NaN/Infinity도 string payload다. **분류: 타입 계약 수정, R07.**

### C07. metadata empty와 unsupported 판정의 한계

JDBC 자체가 일부 정보 부재에 empty result를 제공할 수 있다. 모든 empty를 unsupported로 또는 supported로 확정하지 않으며 검증 capability와 explicit exception을 조합한다. **분류: 목표 표현 정정, R11/R19.**

### C08. target CI 파일만으로 Windows 지원 선언

native Windows 실행 증거와 bundle smoke가 필요하다. macOS build, Linux service integration, cross compile은 각각 다른 evidence다. **분류: 검증 기준 강화, R02.**

### C09. 단일 SQL 요청과 저수준 다중문장 부작용

UI만 단일 문장 검증하면 다른 Rust 소비자는 다중문장을 보낼 수 있다. library에서도 PostgreSQL dialect parser로 exactly one을 검증한다. parser가 모르는 문법은 명시 미지원이다. CALL/batch는 초기 거부하며 예기치 않은 multiple result는 감지·오류 처리한다. **분류: API/설계 변경, R30, 상세7/API7.**

### C10. Gitflow 명칭 불합치

프로젝트의 feature/release/hotfix branch prefix를 `codex/feature/`, `codex/release/`, `codex/hotfix/`로 통일한다. main/develop은 유지한다. 02 개발 분담과 실제 gitflow config를 대조한다. **분류: 문서 정합성 수정, R24.**

## 4. 목표에서 설계까지 전수 검토

| 요구 | 상세 절 | API/검증 연결 | 검토 |
|---|---|---|---|
| R01 | 1–2 | API1, T01 | GUI 독립 경계 있음 |
| R02 | 3/13/15 | native matrix T02 | 실제 두 플랫폼 실행은 개발 후 |
| R03 | 3/13 | API6, T03 | no PATH Java bundle 시험 명시 |
| R04 | 3 | DriverConfig, T04 | 구조 분석과 connect 구별 |
| R05 | 3/11 | connect options, T05 | timeout/잘못된 인증 구별 |
| R06 | 2/6/7 | Parameter, T06 | parameter binding 및 결과 종류 분리 |
| R07 | 6 | Value, T07 | 정밀도·NULL·time semantics 명시 |
| R08 | 8 | Page, T08 | driver와 IPC memory 구별 |
| R09 | 5/8 | frame/cell budget, T09 | oversized 정책 있음 |
| R10 | 6 | Column, T10 | nullable unknown 포함 |
| R11 | 9 | MetadataRequest, T11 | pattern/exact name 및 PK 처리 |
| R12 | 4/11 | CancelHandle, T12 | 별도 control·late cancel 방지 |
| R13 | 11 | options/deadline, T13 | connect/query/startup 분리 |
| R14 | 2/4/10 | Session/result IDs, T14 | serial/busy 및 generation |
| R15 | 10 | set_auto_commit/commit/rollback, T15 | observer test 요구 |
| R16 | 4/11 | close/Drop, T16 | reap·EOF·kill 경로 |
| R17 | 12 | Error, T17 | code/state/message 구조화 |
| R18 | 12/13 | properties/capability, T18 | verify-full negative tests |
| R19 | 9/15 | Capabilities, T19 | supported/unsupported/unknown |
| R20 | 10/11 | generation/outcome_known, T20 | 자동 replay 없음 |
| R21 | 5 | API3–5, T21 | version/framing/correlation |
| R22 | 3/12 | redacted Debug, T22 | stdin-only secret transport |
| R23 | 13 | API6, T23 | version/SHA/license/native bundle |
| R24 | 14 | worktrees/review, T24 | codex Gitflow prefix 정합 |
| R25 | 1/9/15 | capability, T25 | Oracle 미검증 명시 |
| R26 | 1 | research separation, T26 | 원본 보존 |
| R27 | 2/5/8 | options validation, T27 | 범위와 overflow 검사 |
| R28 | 10 | ClosePolicy, T28 | auto commit 없는 close |
| R29 | 2/15 | API doc/examples, T29 | 명칭 변경 동기화 요구 |
| R30 | 7 | API7, T30 | parser exactly-one 및 multiple result 정책 |

## 5. 단계 4 진입 시 메인 결정 항목

- API 시그니처·wire tag·framing을 하나로 동결하고 Rust/Java/UI 코어에 동일 문서를 전달한다.
- library API를 최소화하기 위해 고수준 execute 계약을 먼저 구현한다. 기존 research trait의 완전한 호환 adapter는 별도 작업이다.
- runtime/Gson/pgJDBC 버전·checksum을 실제 artifact로 확인하고 lock한다. 현재 로컬 JRE/driver가 존재하는 사실은 release bundle 검증이 아니다.
- 두 native CI runner와 실제 PostgreSQL 테스트 전략을 확정한다. 테스트 DB credential은 외부 비공개 state에 두고 공개 git에 넣지 않는다.
- `docs/VALIDATION.md`에서 미구현·실패·미검증을 추적한다. 계획만으로 PASS로 변경하지 않는다.

문서 단계 1→2→3의 범위·정합성 검토는 완료했다. 메인 리뷰 후 개발을 지시하며, 실제 요구사항 달성 여부는 단계 4 구현·단계 5 증거 검토에서 결정한다.

## 6. 범위 확장 0.2 재검토 (1→2→3)

1단계 R31..R35를 추가하고 2단계16절과 API additive 변경에 연결했다. 기존 PG-only URL 거부는 재사용 JDBC 목표와 불합치하므로 제거한다. PostgreSQL에만 필요한 timeout property와 물음표 token 해석은 vendor adapter로 이동한다. R01..R30의 resource·secret·framing·transaction 검증은 DB확장 때문에 완화하지 않는다.

- [Xerial SQLite JDBC](https://github.com/xerial/sqlite-jdbc): 여러 OS native를 포함하는 JDBC driver이며 실제 target 조합을 별도로 시험한다.
- [Xerial JDBC4Connection 3.54.1.0](https://github.com/xerial/sqlite-jdbc/blob/3.54.1.0/src/main/java/org/sqlite/jdbc4/JDBC4Connection.java): four-argument prepared statement 경로를 유지할 수 있다.
- [SQLite datatype 문서](https://sqlite.org/datatype3.html): affinity·storage class 차이에 따라 exact decimal 및 temporal 표현을 별도 검증한다.
- [sqlparser dialect API](https://docs.rs/sqlparser/latest/sqlparser/dialect/index.html): PostgreSQL/SQLite/Oracle/Generic parser 선택을 transport와 분리한다.

새로운 위험: SQLite64-bit값을 JDBC INTEGER 코드만 보고 i32로 읽는 손실, PostgreSQL property를 다른 driver에 주입하는 오류, Oracle dialect 존재를 실제19c/26ai 호환성으로 오인, GenericJDBC를 모든NoSQL쿼리언어지원으로 오인. 각각 T32/T31/T33/T35와 compatibility 상태로 방지한다. 이 기준선 검토 후 SQLite 구현·실연결 검증을 수행한다.

## 7. GraphDB 0.3 공식 참고·정합성 재검토

- [Neo4j JDBC manual](https://neo4j.com/docs/jdbc-manual/current/): client JDK17, server Neo4j5.5+ 요구와 JDBC metadata/SQL translator 경계를 확인한다.
- [공식 배포 구성](https://neo4j.com/docs/jdbc-manual/current/distribution/): full-bundle와 translator 없는 bundle을 구별한다.
- [연결 설정](https://neo4j.com/docs/jdbc-manual/current/configuration/): enableSQLTranslation은 기본 false이며 opt-in으로만 활성화한다.
- [Neo4j5 서버 요구사항](https://neo4j.com/docs/operations-manual/5/installation/requirements/): Java17과 서버 배포 조합을 확인한다.

R36→2단계17절→실제 opt-in test, R37→별도 안전 grammar/API 승인, R38→실제 Oracle endpoint test로 연결한다. GraphDB 제품명만으로 기존 R07 precision/R08 bounds/R15 tx/R22 secrets 보장을 완화하지 않는다. scalar 지원과 graph 시각화는 별도 상태다. 0.2의 Generic native non-SQL 미지원 계약은 새 API 승인 전까지 그대로 유지한다.

Oracle endpoint 시험은 [Oracle26 JDBC 호환성 표](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/JDBC-getting-started.html)와 [Oracle 데이터 매핑](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/accessing-and-manipulating-Oracle-data.html)을 참고한다. 공식 certification과 이 라이브러리 실제 검증은 구분한다. Java17에서 적합한 ojdbc artifact를 지정하며 NUMBER는 BigDecimal 경로를 사용한다.

## 8. Windows IPC 종료 증거 재검토

R02/R16/R21→2단계18절→native fault fixture로 연결한다. [OpenProcess](https://learn.microsoft.com/en-us/windows/win32/api/processthreadsapi/nf-processthreadsapi-openprocess)로 SYNCHRONIZE 권한 handle을 열고 [WaitForSingleObject](https://learn.microsoft.com/en-us/windows/win32/api/synchapi/nf-synchapi-waitforsingleobject)의 zero-time WAIT_OBJECT_0을 검사한다. CloseHandle로 검사 handle도 반환한다. access denied를 process 종료로 간주하지 않는다. 새 테스트는 production API 변경이나 fake JDBC 성공 주장이 아니라 실제 native process/IPC lifecycle 증거이며 Windows CI 실행 전 Pending을 유지한다.

## 9. JSON/UUID 읽기 정합성

R39→2단계19절→실제 PG/SQLite tests를 연결한다. [PostgreSQL JSON](https://www.postgresql.org/docs/current/datatype-json.html)은 json이 입력 텍스트를 보존하고 jsonb가 정규화됨을 설명한다. [UUID](https://www.postgresql.org/docs/current/datatype-uuid.html)는 canonical 출력 표현을 기준으로 검증한다. [SQLite JSON](https://www.sqlite.org/json1.html)은 TEXT와 SQLite JSONB BLOB을 구분하므로 TEXT 확인 결과를 JSONB decoder 지원으로 일반화하지 않는다. metadata와text표현은 별도 계약이며 arbitrary vendor object.toString fallback은 금지한다.

## 10. 단계5 교정 재검토

R15/R28 SQLite 실제실패후INSERT→commit 재현으로 rollback-required상태가덮어써지는개발결함을확인했다. 상태sticky회귀를추가한다. R19는드라이버보고와검증인증의혼합을수정하여adapter조건/compatibility증거를분리한다. R11/R13은metadata쿼리옵션이기존globalwatchdog에묻혀있던결함을요청별기한으로수정한다. OracleDDL의implicitcommit은[Oracle SQL COMMIT](https://docs.oracle.com/en/database/oracle/oracle-database/26/sqlrf/COMMIT.html)경계이며단일SQL검사로차단됐다고주장하지않는다. 새Oracleobserver회귀는성공DDL및실패DDL시도전DML가시성을구분하고기존DML상태를보존한다. 공개API변경없이privatewire필드만추가하며기존PG/SQLite회귀를유지한다.


## Wide-column database review

The [ING Cassandra JDBC driver](https://github.com/ing-bank/cassandra-jdbc-wrapper) documents Java 17 and its CQL connection URL. The [DBeaver Cassandra documentation](https://github.com/dbeaver/dbeaver/wiki/Cassandra) distinguishes schema browsing and CQL execution. The compatibility target uses these two functions and the existing JDBC API. Use a local disposable node from the [Apache project](https://cassandra.apache.org/doc/latest/cassandra/installing/installing.html) for acceptance. General CQL batches, collections, TLS and multi-node operation each need a separate test.

The pinned 5.0.5 [CassandraResultSet source](https://github.com/ing-bank/cassandra-jdbc-wrapper/blob/v5.0.5/src/main/java/com/ing/data/cassandra/jdbc/CassandraResultSet.java)
implements character streams through the binary getter. Actual run
[46935116099](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935116099)
confirmed the TEXT/ByteBuffer codec mismatch after successful reduced-JRE
connection. The narrow scalar-text adapter retains returned-cell byte budgets;
its acceptance includes an oversized UTF-8 text error followed by metadata reuse.

## Windows alpha 경로 기획 재검토

1단계 R02/T02→2단계 경로 경계→실제 native 결과를 순서대로 재대조했다.
Command의 wide API 사용만으로 Java17 내부 ANSI argument/DLL lookup까지
Unicode-safe하다고 본 초기 가정은 기획상의 오류였다.
[실측 실패46934935944](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46934935944)와
[범위 보정 후 양 OS 성공46935225583](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46935225583)를
분리한다. Windows runtime Unicode 실패는 계속 실패/제약으로 기록하며,
ASCII+공백 설치 성공과 Unicode DB/JAR 성공을 합쳐 전체 Unicode 설치 성공으로
표기하지 않는다. macOS 전체 Unicode 이동 gate는 유지했다.

[Microsoft short-path 문서](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-getshortpathnamew)는
NTFS에서도 short-name이 없을 수 있음을 명시하므로 한국어 계정 지원을 8.3
별칭에 의존시키지 않는다. 후속 wide-aware launcher는 동적 heap/frame 인자,
DB별 상대경로 및 resource 발견 계약을 다시 설계/검증한 뒤 범위를 확대한다.
서명·clean-host·IME는 이 보정으로 통과 처리하지 않는다.
## Oracle operational gate references

[Oracle JDBC troubleshooting](https://docs.oracle.com/en/database/oracle/oracle-database/21/jjdbc/JDBC-troubleshooting.html)
explains that Statement.cancel and setQueryTimeout may be delayed and cannot
guarantee a responsive network peer. Therefore actual short test-schema sleeps
check clean cancellation, while the supervisor remains a separate safety bound.
[OracleConnection TLS properties](https://docs.oracle.com/en/database/oracle/oracle-database/26/jajdb/oracle/jdbc/OracleConnection.html)
define server-DN matching independently of trust anchors. Test each negative
condition separately; a trusted connection alone proves neither negative case.
This extension retains phase1 goals and phase2 resource/security boundaries.

Actual19c TCPS runs46938925823 and46940124119 completed the sleep despite
cancellation, while26ai TCP cancellation succeeded. An explicit19c fixture comparison used
the documented `oracle.net.disableOob=true` option; it did not interrupt the sleep.
This was an endpoint-profile experiment, not a global product default.
[OracleConnection network properties](https://docs.oracle.com/en/database/oracle/oracle-database/26/jajdb/oracle/jdbc/OracleConnection.html).
Cancellation, timeout and forced-close checks are independent tests so a failure
in one cannot hide evidence for the other two.

The19c sleep fixture remained non-interruptible with both default and in-band cancellation, although26ai interrupted it. Treating every successful cancel request as confirmed cancellation would contradict the measured behavior. Keep requested-versus-completed distinction, test an independent bounded CPU SELECT, and bound query deadlines with the supervisor rather than silently treating a late driver success as timely completion. Recheck the phase1 outcome/observer requirements and phase2 zero/default/grace/race rules in both vendor suites.

Actual26ai run46946400236 confirmed that the new3second supervisor wins over delayed cancellation of a sleep inside a pending manual transaction. The bridge correctly returned Timeout/Broken/Unknown; the test incorrectly expected Ready by version. Revise that acceptance assumption (phase1), retain the deadline contract (phase2), and independently observe committed visibility. ORA-00054 during immediate fixture DROP additionally proves worker exit is not synonymous with immediate server lock release.

The CPU control in actual19c run46946400313 and26ai run46946400236 returned
Cancelled/72000/vendor1013 with Ready and successful reuse. The19c sleep limitation
therefore cannot be generalized to all19c TCPS statements or attributed solely to
TLS transport. It remains necessary to bound uncooperative statement paths.

The prior Oracle runs used full JAVA_HOME/bin/java and therefore did not prove reduced-JRE compatibility. Repeating the same tests with the product jlink module list closes that packaging gap without expanding claimed DB functionality. [Java17 jlink reference](https://docs.oracle.com/en/java/javase/17/docs/specs/man/jlink.html) explains module dependency resolution; test success rather than loading alone remains the acceptance criterion.


## 워크시트 공식 근거·정합성 검토

[한국어 설계·검수 계획](WORKSHEET-JDBC-PLAN.ko.md)은 Java17 JDBC 및 Oracle19c/26ai 공식 문서를 대조한다. v1 복수 결과는 명시적 복수 OUT이며 implicit results와 SELECT 중첩 cursor는 후속이다. ManualFailed/savepoint와 단일 cursor/공유 producer 충돌은 구현 전 해결 gate다.
