# JDBC for Rust — 1. 전체 기능·목표·검증 계획

## 다음 워크시트 개발판의 런타임 목표

별도 클라이언트의 수동 커밋과 셀 편집, Oracle 커서 결과에 필요한 계약이다. 세 항목 모두 `계획`이며 기존 호환성 표의 지원 판정은 그대로 적용한다. [런타임 설계와 인수 시험](WORKSHEET-JDBC-PLAN.ko.md)

| ID | 목표 | 인수 시험 |
|---|---|---|
| JDBC-TX | 소비자가 첫 사용자 SQL 이전에 요청한 트랜잭션 모드를 확인한다. | 설정·실제 상태 일치, 두 세션 가시성, 미지원·설정 오류·연결 단절 시 재전송 횟수를 검증한다. |
| JDBC-CELL | 같은 세션 안에서 타입 바인딩된 조건부 행 갱신과 배치 복구에 필요한 증거를 제공한다. | 복합키, SQL NULL, update count, savepoint와 기존 미커밋 DML 보존을 실DB에서 확인한다. |
| JDBC-REF | Oracle 호출로 생성된 결과의 수명과 페이지 처리를 보장한다. | Oracle 19c와 26ai에서 함수·OUT, 복수 결과·빈 결과·오류·취소·반복 종료, 호출 횟수와 자원 회수를 검증한다. |

> Planning/history document: later correction sections supersede initial proposals.
> Actual completion is tracked in VALIDATION, COMPATIBILITY and POSTGRES-VERSIONS;
> planned features and workflow definitions are not test passes.

- 작성일: 2026-12-03 (Asia/Seoul)
- 단계: 1 / 기획 기준선 0.1 / 구현 및 지원 완료를 선언하지 않음
- 제품: `jdbc-for-rust`, 독립 Rust 라이브러리와 Java JDBC worker
- 대상: macOS Apple Silicon (`aarch64-apple-darwin`), Windows x64 (`x86_64-pc-windows-msvc`)
- 연결 제품: 별도 저장소 `db-workbench`; 라이브러리에는 GUI 의존성 없음

## 1. 결정과 입력 자료의 구분

직접 요청은 두 독립 프로젝트, Gitflow, 공개 GitHub 저장소, DataGrip 중심 UX 및 단축키, DBeaver·Oracle SQL Developer·Postico 2 비교, 보안과 편의의 균형, 1→2→3→4→5 반복 검토다. 사용자는 실제 JDBC 완성을 위해 **번들 Java 런타임을 별도 프로세스로 사용하고 자체 Rust 런타임은 연구 경로로 보존**하는 방향을 선택했다. macOS ARM64와 Windows x64는 필수다. 최소 4시간의 장기 작업을 전제로 하며 문서나 시제품만으로 완료 처리하지 않는다.

`DB_CLIENT_REQUIREMENTS.md`는 검토할 요구사항 입력 자료다. 그 안의 GPUI, 최초 PostgreSQL, 초기 로컬 경로 의존성 등은 검증·구체화할 제안이며 자동으로 개발 명령이 되는 것은 아니다. 기존 `jdbc.jvm/rust`는 Java 17 클래스 분석과 제한된 fixture 실행, JDBC trait 계약이 있지만 실제 `Driver::connect`는 미지원이다. 분석 결과를 DB 지원 증거로 재사용하지 않는다. 기존 원본은 수정하지 않는다.

## 2. 제품 목표

1. 수정하지 않은 JDBC JAR을 사용하여 Rust 소비자가 실제 DB에 접속하고 조회·갱신·바인딩·트랜잭션·메타데이터를 처리한다.
2. 사용자는 별도 Java 설치 없이 패키지에 포함된 runtime으로 실행한다. 개발 모드는 명시적 Java 경로를 허용한다.
3. 중단 불가능한 드라이버 호출을 UI 프로세스에서 격리하고, 연결 하나의 장애가 다른 연결이나 앱을 종료시키지 않게 한다.
4. 작은 배치, 명시적 전체 행 한도, 프레임·셀 예산을 조합하고 측정 증거로 메모리 특성을 설명한다.
5. 모든 데이터와 오류는 소유권이 명확한 Rust 타입으로 전달하며 Java 객체를 외부 API로 내보내지 않는다.
6. 테스트 통과 범위를 DB·드라이버 SHA-256·JRE·OS·기능별로 기록한다. 미지원·미검증을 성공으로 표시하지 않는다.

## 3. 제외 범위와 확장 순서

초기 제품은 PostgreSQL 실연결을 기준선으로 삼는다. Oracle Thin은 연결부터 타입·트랜잭션·TCPS까지 별도 검증 후 지원한다. 임의 JDBC 드라이버, 모든 Java API, 일반 JVM 개발, XA/JNDI, SQL 재작성 최적화, 연결 풀, ORM, 분산 트랜잭션, GUI, SSH 터널, 자동 SQL 재실행은 초기 범위에서 제외한다. 저장 프로필·키체인·SQL 기록은 `db-workbench` 책임이며 runtime은 요청 수명 동안만 비밀을 보유한다.

기존 자체 런타임 연구 코드는 독립 `research/` 경로에서 상태와 원본 출처를 유지한다. 실사용 JDBC worker와 동일 기능·성숙도인 것처럼 이름을 혼용하지 않는다. 연구 경로 테스트가 production bridge 통합 테스트를 대신하지 않는다.

## 4. 기능 추적표

모든 R 항목은 단계 2의 설계 절, 단계 3의 검토, 단계 5의 증거/결함으로 추적한다. 상태 기본값은 **계획**이다.

| ID | 기능·목표 | 검증 ID | 합격 조건 |
|---|---|---|---|
| R01 | 독립 Rust API와 UI 없는 예제 | T01 | 새로운 소비자 crate에서 연결→조회→종료, UI dependency 없음 |
| R02 | macOS ARM64와 Windows x64 | T02 | 각 native host에서 build/test 및 bundle SELECT 1 실행 증거 |
| R03 | 번들 Java worker 시작 | T03 | PATH/JAVA_HOME 없이 실제 번들 java로 handshake 및 연결 |
| R04 | 명시 등록한 원본 JDBC JAR | T04 | SHA 기록, driver 생성·connect 증명; 잘못된 클래스/JAR 명시 오류 |
| R05 | 연결·인증·연결 timeout | T05 | 정상·오류 인증·접근 불가 호스트를 구분, timeout 후 worker 정리 |
| R06 | 단일 문장 prepared 실행·바인딩 | T06 | 조회/갱신 구분, SQL injection payload가 데이터로 처리됨 |
| R07 | 정확한 타입·NULL 보존 | T07 | 표의 타입 round-trip, 큰 정수·decimal에 부동소수 변환 없음 |
| R08 | bounded page·전체 행 제한 | T08 | 페이지 행/바이트 한도, EOF/한도 잘림 구별, 총 결과 무조건 적재 없음 |
| R09 | 큰 셀·비정상 프레임 대응 | T09 | 초과 시 명시 오류/제한 표시, 프로토콜 동기 유지 또는 세션 종료 |
| R10 | 결과 컬럼 metadata | T10 | 이름·label·JDBC type·vendor type·nullable·precision·scale 보존 |
| R11 | schema/table/view/column/PK metadata | T11 | 실제 생성 객체 대조, filter escaping, unsupported와 empty 구별 |
| R12 | JDBC 취소와 강제 종료 | T12 | 실행 중 제어 요청 수신, 요청/완료 구분, 제한시간 후 kill·wait |
| R13 | 쿼리 timeout과 연결 timeout 분리 | T13 | 각각 독립 설정·오류 종류, 후속 연결 상태 검증 |
| R14 | 세션 직렬화와 연결 간 격리 | T14 | 같은 세션 busy 거부, 다른 세션 독립 실행, stale handle 거부 |
| R15 | auto-commit·commit·rollback | T15 | 별도 관찰 세션 가시성 검증; bridge가 임의 commit하지 않음, vendor DDL 경계는 Unknown 정책 |
| R16 | 종료·Drop·장애 정리 | T16 | 정상/오류/취소/EOF/kill 뒤 자원 수 회복, child reap |
| R17 | SQLState/vendor code·안전한 오류 | T17 | 실제 SQL 오류 값 보존, 비밀번호·토큰·URL 비밀 유출 없음 |
| R18 | TLS 인증서·호스트 검증 | T18 | 신뢰된 연결 성공, 미신뢰/만료/호스트 불일치 실패 |
| R19 | capability 및 지원표 | T19 | supported/unsupported/unknown 구분, 증거 없는 기능 주장 없음 |
| R20 | 재연결·상태 불확실성 | T20 | 새 session generation, 이전 tx/cursor 재사용 거부, 쓰기 재실행 없음 |
| R21 | IPC 버전·경계 검증 | T21 | handshake mismatch/unknown op/중복 ID/oversize/invalid UTF-8 테스트 |
| R22 | 진단 로그와 보안 경계 | T22 | argv/env/stdout/stderr/disk에 secret canary 미검출 |
| R23 | 배포·의존성·라이선스 | T23 | JRE/JAR 버전·SHA·notice·출처 기록, target별 재현 명령 |
| R24 | Gitflow·리뷰·공개 준비 | T24 | main/develop/feature 분리, 검증 커밋·공개 전 secret/license 검토 |
| R25 | Oracle 확장 계약 | T25 | 실제 Oracle 증거가 생기기 전 미검증 상태 유지; PG 동작 불변 |
| R26 | 기존 자체 런타임 보존 | T26 | 원본 변경 없음, research 경로·상태·별도 test 및 출처 명확 |
| R27 | 설정 범위 검증 | T27 | 0/overflow/음수/예산 충돌·경로 오류를 DB 실행 전에 거부 |
| R28 | 세션 종료 정책 선택 | T28 | dirty manual close는 rollback 또는 reject; 커밋은 명시 API만 |
| R29 | API/문서 호환성과 사용 예제 | T29 | rustdoc/예제 compile, 프로토콜 version과 schema 일치 |
| R30 | 사용자 SQL 경계와 미지원 | T30 | 단순 세미콜론 분할 없음; 다중 결과 감지 시 명시 정책 |

## 5. 테스트 층위와 필수 fixture

### 5.1 단위·프로토콜 테스트

DB 없는 테스트는 입력 경계, tagged value codec, request/response ID, 상태 전이, error redaction, page budget, Drop 재진입 및 unsupported를 검증한다. 실제 드라이버 대신 fake worker를 사용하는 테스트는 프로세스 kill·EOF·malformed response·hang 등 전달 계층 검증에만 사용한다. fake 성공은 JDBC 지원을 의미하지 않는다.

`T21`은 길이 헤더의 0/최대/최대+1, truncated payload, JSON 깊이·unknown version, out-of-order completion, duplicate result/operation ID, non-UTF8 및 stdout 오염을 포함한다. payload를 읽기 전에 상한을 검사한다. timeout 후 뒤늦게 도착한 응답은 새 요청에 귀속시키지 않는다.

### 5.2 실제 PostgreSQL 통합 테스트

격리된 테스트 DB에 `jdbc_test_<run_id>` schema를 만든다. 운영 DB는 쓰지 않는다. 테스트 유저/암호는 일회성이며 stdout에 출력하지 않는다. localhost 전용 임시 DB 또는 CI service를 사용하고 테스트 종료 시 schema/cluster를 정리한다. OS별 DB 실행 방식 차이는 지원표에 기록한다.

| 검증 | 데이터·동작 | 관찰 방법 |
|---|---|---|
| T04/T05 | 원본 JAR + SELECT 1, 틀린 암호 | 드라이버/DB 버전, SQLState, 정상 종료 |
| T06 | INSERT/UPDATE/DELETE/SELECT ?, quoting payload | 별도 session에서 행·영향 건수 확인 |
| T07 | NULL, empty, 한글/emoji, i64 min/max, decimal 38자리·scale, boolean, date/time/timestamp/tz, bytea 00/FF | 기대 typed value와 정확 비교 |
| T08 | generate_series 1..1,000,000, page=200, cap=1,000 | 페이지 크기·순서·한도/EOF 구별, RSS sampling |
| T09 | 단일 셀 2MiB/8MiB, 매우 넓은 row | cell/frame 예산 초과 오류, 손실을 정상 값으로 반환하지 않음 |
| T11 | 따옴표/공백/%/_ 포함 schema/table/column, PK composite | JDBC metadata와 실제 DDL 비교 |
| T12/T13 | pg_sleep(30), cancel, 1초 timeout | 요청 수신 시간, 종료 시간, 후속 SELECT/tx 상태 |
| T14 | 세션 A sleep, 세션 B SELECT, 다른 세션 cursor ID | B 독립 성공, A handle 교차 사용 거부 |
| T15 | manual INSERT commit/rollback, observer connection | commit 전 안 보임/후 보임/rollback 후 없음 |
| T16 | 100회 연결·쿼리·close, 미완료 cursor drop | child pid/socket/DB backend 수가 기준선으로 복귀 |
| T17/T22 | secret canary를 properties 및 오류 유발 텍스트에 사용 | 결과 데이터 외 logs/argv/env/artifacts에 없음 |
| T18 | 테스트 CA와 정상·불일치·미신뢰 인증서 | verify-full 성공/실패 원인 구분 |
| T20 | DB backend 종료, worker kill, 재연결 | old session invalid, ambiguous write outcome 표시 |
| T28 | 미완료 tx 상태에서 정상/강제 종료 | 자동 commit 없음, observer에서 변경 없음 |
| T30 | 문자열·주석·dollar quote 안의 세미콜론 | 문장을 잘못 자르지 않음 |

### 5.3 실제 번들·플랫폼 테스트

필수 matrix는 macOS ARM64 + Windows x64다. Linux CI를 추가할 수 있으나 Windows/macOS 증거를 대체하지 못한다. cross-compile 성공도 native 실행을 대체하지 못한다. 각 host에서 공백·한글이 있는 설치 경로, 사용자 홈 경로, JAVA_HOME 없는 환경, Java PATH 없는 환경, worker crash를 시험한다. runtime discovery는 cwd에 의존하지 않는다. 설치 폴더에 쓰기 권한이 없어도 정상 실행해야 한다.

Windows는 `.exe`, classpath separator, Unicode path, 실행 중 파일 잠금, child kill/reap을 별도 확인한다. macOS는 arm64 실행과 bundle 상대 경로를 확인한다. 서명·notarization이 없으면 배포 artifact에 그 사실을 명시하고 설치 가능성을 과장하지 않는다.

## 6. 성능·안정성 목표와 측정 방법

수치는 초기 가설이며 측정 전에 보장하지 않는다. 기준 장비, OS, JRE, DB, CPU/RAM, commit SHA를 report에 기록한다.

- 일반 query page: 기본 200행, 허용 1..1,000행; total cap 기본 10,000행, 무제한 값은 허용하지 않는다.
- serialized response frame: 기본 8MiB 이하; 개별 scalar payload 기본 1MiB 이하. 첫 버전은 초과 셀을 조용히 자르지 않고 `ValueTooLarge`로 실패한다.
- Rust 보관량: 라이브러리 내부는 현재 page 및 최대 1개 lookahead row. 소비자가 받은 page를 계속 저장하면 소비자 메모리가 늘 수 있음을 문서화한다.
- PostgreSQL streaming benchmark: manual tx/forward-only/fetchSize>0에서 10배 데이터 증가에 따라 worker+Rust RSS가 선형 증가하지 않는지 측정한다.
- auto-commit query는 driver buffering 가능성을 분리 보고한다. result cap을 두더라도 단일 셀/드라이버 내부 메모리의 절대 상한을 주장하지 않는다.
- cancel request 전달 목표 250ms 이내, cooperative cancel 종료 목표 3초 이내, 강제종료 fallback 5초 이내. native host별 실제 분포를 기록한다.
- 반복 100세션 이후 worker zombie 0, 테스트 DB backend 수 기준선 복귀. socket/TCP TIME_WAIT는 live backend 누수와 구별한다.
- 1회 worker cold start, 연결, 첫 page, 후속 page의 시간을 분리해 측정한다. JVM startup을 SQL 시간에 섞지 않는다.

## 7. 단계별 gate

| 단계 | 산출물 | 다음 단계 진입 조건 |
|---|---|---|
| 1 | 본 목표·테스트 표 | 원문/직접 요청이 R 항목에 추적됨 |
| 2 | 상세설계 및 API 제안 | lifecycle·IPC·타입·취소·저장 경계 구체화 |
| 3 | 공식자료/참고 제품 대조 및 정합성 검토 | 충돌 수정, API 기준선 메인 승인 |
| 4A | worker+Rust 최소 실연결 | 원본 PG JAR SELECT 1 + close 통과 |
| 4B | 타입·paging·tx·metadata·취소 | 실제 DB 기능별 테스트 통과 |
| 4C | bundle/플랫폼·보안·장애 | 두 native target evidence 확보 |
| 5 | R01..R30 전수 검토 report | 계획/개발 결함 분류, 수정 후 재검증 |
| 공개 | public GitHub source | 비밀/타사 artifact 검토, 상태 정확, Gitflow publish |
| release | 지원 release/tag | 필수 기능·플랫폼 gate 통과; 공개 source 자체는 출시 증거 아님 |

## 8. 결함 판정·재검토 규칙

실패마다 requirement ID, 재현 명령, expected/actual, 증거 파일, 원인 분류, 담당, 재시험을 기록한다. 설계가 모순되거나 목표를 증명할 수 없으면 **계획 결함**으로 분류하고 1→2→3을 수정한 다음 코드 지시를 낸다. 설계와 검증법이 적절한데 코드가 따르지 않으면 **개발 결함**으로 4를 반복한다. 환경 부재는 **검증 대기**로 기록하며 완료로 바꾸지 않는다. 목표를 못 맞춘다는 이유만으로 기준을 조용히 낮추지 않는다.

검토자는 메인 에이전트다. 하위 에이전트 간 API·코드 충돌은 메인이 중재한다. 기능별 agent가 worktree에서 작업하고 테스트 결과·commit·미해결점을 전달한다. 메인은 실제 diff와 테스트를 검토한 뒤 develop로 통합한다.

## 9. 범위 확장 기준선 0.2 — 여러 JDBC 드라이버 재사용

2026-12-03 추가 사용자 요구: PostgreSQL 10부터 최신 버전, Oracle 19c/26ai, SQLite, 가능한 NoSQL/GraphDB를 대상으로 한다. 이는 기존 PostgreSQL 우선 구현 순서는 유지하되 PostgreSQL만 연결 가능한 제품 제한을 제거하는 요청이다. transport/JVM/값/수명은 공통으로 유지하고 SQL dialect·vendor capability·검증 조합을 분리한다. 0.1 문서의 “초기 PostgreSQL 한정”은 최초 검증 기준이라는 뜻으로 갱신하며 전체 제품 범위 제한으로 적용하지 않는다.

| ID | 목표 | 테스트 | 합격 조건 |
|---|---|---|---|
| R31 | 공통 JDBC transport와 dialect 분리 | T31 | PG/SQLite/Oracle/generic JDBC URL별 dialect, 단일문장 guard, 기존 PG 회귀 통과 |
| R32 | SQLite 파일 DB 실제 실행 | T32 | Xerial 고정 JAR로 macOS/Windows 연결·조회·64-bit정수·TEXT·BLOB·NULL·paging·tx·metadata·close 검증 |
| R33 | Oracle 19c/26ai 지원 준비 | T33 | Thin URL과 Oracle dialect, 라이선스·JAR·DB버전 matrix; 실제 서버 부재는 Pending이며 지원 PASS 금지 |
| R34 | PostgreSQL 10..최신 버전 matrix | T34 | DB major별 연결/타입/tx/cancel/metadata/TLS evidence, 한 버전 성공을 전체로 일반화하지 않음 |
| R35 | NoSQL/GraphDB JDBC 확장 | T35 | JAR+class+URL 등록 허용, capability Unknown과 SQL/query-language 범위 명시; 실제 driver/DB 없으면 Experimental |

SQLite는 동적 타입·NUMERIC affinity·날짜 storage 규칙이 PostgreSQL과 다르다. DB 자체가 REAL로 저장한 값을 원래 arbitrary-precision decimal이라고 주장하지 않는다. 정확한 decimal 원문이 필요한 경우 TEXT storage와 명시적인 앱 타입 계약을 사용한다. Oracle 특수타입·PL/SQL·Graph query language는 개별 adapter 검증 전 지원 완료로 표시하지 않는다.

## 10. GraphDB 증거 확장 — 기준선 0.3

R36/T36: 공식 Neo4j JDBC full-bundle와 Neo4j 5.x/Java17 실제 로컬 서버로 opt-in SQL→Cypher 번역, scalar·NULL·정수 정밀도, JDBC metadata, commit/rollback 관찰을 검증한다. 서버는 독립 임시 데이터 경로와 loopback listener만 사용한다. driver/server/runtime SHA와 라이선스 출처를 기록하고 제품에 서버를 번들하지 않는다.

R37/T37: native Cypher는 SQL parser 우회를 일반 제공하지 않는다. 안전한 단일 read subset을 구조적으로 검증할 수 있는 경우에만 명시적 별도 API로 제안한다. 그래프 node/relationship/path 시각화와 임의 procedure 실행은 후속 기능이며 scalar projection을 우선한다.

R38/T38: Oracle19c/26ai는 사용자가 제공한 실제 endpoint와 Thin JDBC로 실행하는 opt-in 통합 테스트를 작성한다. 환경 부재는 Pending을 유지하고 driver 로딩/문법 테스트를 서버 검증으로 대체하지 않는다.

## 11. 문서형 scalar 읽기 검증 R39/T39

PostgreSQL JSON/JSONB/UUID 및 SQLite JSON TEXT는 text Value로 전달하되 JDBC code/type_name을 원래 column metadata에 보존한다. JSON 내부 큰 정수/소수는 Rust f64나 Java double로 파싱하지 않는다. JSONB의 서버 정규화 결과와 JSON 원문 보존 차이를 명시한다. SQL NULL과 JSON null을 구별하고 Unicode/공백/중복 key/숫자 정밀도, cell/page cap, 오류 후 재사용을 실제 DB로 검증한다. 허용되지 않은 vendor OTHER에 일반 toString fallback을 추가하지 않는다.

## 12. 단계5 교정 기준선 — 기존 R08/R11/R13/R15/R19/R28

ManualFailed는 명시 rollback 전 일반execute/metadata/commit/auto-commit설정으로 해제되지 않는다. Oracle DML은 기존 수동 상태를 유지하되 AST에서 DDL/불확실 경계로 분류한 문장은 성공·실패 시도 모두 Unknown으로 남긴다. 이는 ConnectionState::Broken 강제종료와 다르며, ready 연결에서 결과를 별도관찰하고 명시commit/rollback으로 상태를 정리한다. metadata query_timeout은 JDBC 호출이 Statement를 노출하기 전부터 supervisor 기한으로 적용하고, 만료시 강제종료/Unknown outcome을 검증한다. capability는 adapter/driver의 조건부 기능이며 버전별실행PASS와 구분한다.


## Optional wide-column compatibility

Exercise a user-registered Cassandra JDBC full bundle against one disposable Apache Cassandra 5.0 node. Read a known keyspace and real server version. Verify prepared scalar values, null, exact BIGINT, a bounded page, metadata and the lack of manual transaction support. Record the client OS, JDK and versions. A passing result qualifies only this subset of CQL.

Acceptance explicitly binds SQL NULL, checks a second page, distinguishes row-limit exhaustion, and verifies oversized UTF-8 text rejection followed by metadata reuse. Driver streaming is not inferred from these paging checks.

## 플랫폼 alpha 범위 보정 — Windows Java17 설치 경로

R02/T02의 두 native OS 실행 의무는 유지한다. 다만 실제
[실패46934935944](https://github.com/goeo1066/jdbc-for-rust/actions/runs/46934935944)에서
Windows Java17 자체가 한글 runtime 설치 경로의 java.dll을 찾지 못했다.
따라서 이 alpha는 ASCII 애플리케이션/runtime 설치 폴더(공백 허용)를
필수 성공 gate로 삼고, 한글 runtime 경로는 독립된 예상 제약 시험에서
`unsupported_observed_failure`로 기록한다. 이는 Unicode 설치 성공이 아니다.
계정명, DB파일, driver JAR, 상태파일의 Unicode 이름은 변경하지 않으며
각각 별도 실제 시험을 유지한다. 제품은 DB 연결 전에 설치 폴더만 옮기라는
안내를 표시한다. macOS 전체 Unicode 설치 시험은 계속 필수다.
이 예외는 alpha 한정 기획 수정이며 wide-aware launcher 설계가 후속 목표다.
## Oracle operational acceptance extension

For each actual19c/26ai fixture, verify bounded pages plus fetch, Unicode VARCHAR2,
RAW/BLOB prepared binding, cell-limit failure and connection reuse. Exercise a
test-schema sleep function through SELECT to distinguish explicit cancellation,
query timeout and forced-close uncertainty. On19c TCPS reject an unrelated trust
anchor and incorrect certificate identity, preserve SQLState/vendor evidence and
mask credential values. Existing exact-decimal, NULL, timestamp, observer/DML/DDL
and PEM-positive tests remain required. No capability is upgraded before evidence.

Oracle acceptance now distinguishes cooperative interruption from forced supervisor recovery. Verify a query deadline plus2second cancellation grace, no extension of request_timeout, zero/default limits, bounded arithmetic and boundary races. Forced recovery must be Broken/Unknown, retain uncommitted-write uncertainty, never replay writes, and allow a fresh session plus independent observer verification.

A2second grace does not promise cooperative completion on26ai: the actual manual-transaction sleep reached the supervisor first. Acceptance therefore validates either confirmed cooperative Timeout/ManualFailed with explicit rollback and same-session reuse, or forced Timeout/Broken/Unknown with a fresh session and observer. Neither is selected solely by server version.

Oracle endpoint acceptance must distinguish full-JDK results from the distributed reduced JRE. Build the client runtime with the exact package_runtime.MODULES list and repeat both real endpoint suites. Record source, worker/driver SHA256, Java version and actual modules; do not add a module without a demonstrated missing dependency.
