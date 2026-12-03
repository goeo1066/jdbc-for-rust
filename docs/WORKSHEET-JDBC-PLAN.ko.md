# 워크시트 JDBC 런타임 설계·검수 계획

**구현 전 설계** · 2026-12-03 · 소스 기준 `2c3221ab2e23d255dadc0ef82357840e92abda60`.
[1단계 목표](01-goals-and-tests.md)의 JDBC-TX/CELL/REF를 구체화한다. 이 문서는 기존 지원 판정이나 공개 API를 변경하지 않는다. 메인 검토 후 별도 구현·실DB 검증이 필요하다.

## 1. 현재 구현과 개발 경계

| 영역 | 실제 소스 | 현재 동작과 추가할 계약 |
|---|---|---|
| 연결 | `worker/src/JdbcWorker.java`, `connect` | 현재 auto-commit으로 초기화한다. 첫 사용자 SQL 이전 소비자의 요청 모드를 확인하는 bootstrap이 추가로 필요하다. |
| 상태 | `src/types.rs`, `SessionState` | Ready/Busy/Broken/Closed와 AutoCommit/ManualIdle/ManualActive/ManualFailed/Unknown을 분리한다. UI의 pending 편집 버퍼는 이 상태와 별개다. |
| 타입·DML | `Parameter`, `Value`, `QueryResult::Update` | SQL 타입·scale·type_name과 exact value를 바인딩하며 `affected: Option<u64>`이다. None을 0이나 성공 1행으로 해석할 수 없다. |
| 결과 | `session.rs::ActiveResult`, worker `Cursor` | 세션당 단일 활성 결과이며 producer Statement를 보유한다. REF 결과 묶음과 공유 producer 수명은 없다. |
| 호출 | `validate_effect`, worker `execute` | CALL은 명시 거부하고 PreparedStatement만 생성한다. function return/OUT 등록과 CallableStatement는 미구현이다. |
| 복수 결과 | worker `getMoreResults` 검사 | 추가 결과 발견 시 MultipleResultsUnsupported. 이미 부수효과가 생겼을 수 있다. 이를 성공으로 삼키면 안 된다. |
| 메타데이터 | `MetadataRequest` | tables/columns/primary keys를 조회할 수 있지만 Column에는 결과 열의 원본 table/catalog/schema 정보가 없다. 임의 SELECT의 편집 가능성을 추정할 근거가 부족하다. |
| 복구 | `set_auto_commit`, `commit`, `rollback` | 결과 종료가 선행돼야 한다. savepoint API/토큰/검증은 없다. 일반 ManualFailed는 명시 전체 rollback 전 sticky 상태다. |
| 기능 판정 | `Capabilities` | transactions 등만 존재한다. savepoints/callable OUT/REF 및 검증된 단일행 갱신을 구별할 추가 capability 설계가 필요하다. |

라이브러리는 결과·상태·증거를 제공한다. 편집 가능 쿼리 판정, 호출 UI, 충돌 설명과 사용자 의도는 클라이언트 책임이다. 기존 read-only 결과 경로와 단일 SQL 검증을 유지한다.

## 2. JDBC-TX · 최초 실행 전 모드 확정

새 연결에서 소비자가 선택한 Auto 또는 Manual을 명시적으로 적용하고 `getAutoCommit()`으로 실제 값을 확인한 뒤에만 실행 가능한 세션을 반환한다. 기존 `Session::connect`의 기본 Auto 동작은 호환을 위해 유지하고, 별도 옵션/생성 경로를 제안한다. 정확한 Rust 서명은 구현 전 소비자와 동결한다.

연결 → 요청 모드 설정 → 읽어 확인 → 상태 응답 → 첫 사용자 SQL 순서를 직렬화한다. metadata probe도 기한 안에서 수행하고, UI가 초기화 완료 전에 Execute를 큐에 넣어 실행하지 않도록 한다. 인증/초기화 오류, unsupported, 값 불일치면 새 세션을 정리하고 사용자 SQL 실행 횟수는 0이어야 한다. Manual을 요청했는데 자동으로 Auto로 내려가면 안 된다. 초기화 실패 뒤 재연결은 새 사용자 의도이며 SQL 자동 재전송이 아니다.

기존 API로 `connect` 후 `set_auto_commit(false)`하는 소비자도 첫 SQL 이전 같은 검증을 해야 한다. 모드 변경 자체가 commit을 유발할 수 있으므로 활성 작업을 모드 전환으로 정리하지 않는다. ManualFailed는 명시 rollback, Unknown은 결과 확인과 명시 경계 정리를 요구한다. 읽기 SQL 이후 ManualActive도 쓰기 존재를 확정하는 지표가 아니다. UI는 “마지막 명시적 트랜잭션 경계 이후 작업”으로 설명한다. Oracle DDL/호출 내부 commit·rollback/자율 트랜잭션은 별도 관찰 대상이며 앱 manual이 저장 프로시저의 내부 제어를 막아 주지는 않는다.

[Java 17 Connection 계약](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Connection.html)을 근거로 모드·commit·rollback은 SQL 문자열 대신 JDBC API를 사용한다.

트랜잭션 미지원이 확인된 드라이버는 워크시트의 별도 Auto-only 정책으로 초기화하고 Auto를 확인한다. 지원 여부 불명이나 수동 설정 실패는 이 경로로 전환하지 않는다. [워크시트 사용자 동작](https://github.com/goeo1066/db-workbench/blob/develop/docs/WORKSHEET-EDITING-PLAN.ko.md)

## 3. JDBC-CELL · 타입을 보존하는 조건부 갱신

### 3.1 편집 자격과 바인딩

편집은 **확인된 manual 세션에서만** 허용한다. Ready이면서 결과가 필요한 만큼 읽히고 서버 커서가 닫힌 뒤 Apply한다. Auto/ManualFailed/Unknown/Broken에서는 Apply를 금지한다. 기존 세션의 미커밋 작업을 다른 연결로 복사하거나 새 연결로 갱신하지 않는다.

v1은 단일 기본 테이블, 확인된 전체 복합 PK, 원본 값과 JDBC 타입, 수정 가능한 기본 열을 확보한 결과만 대상이다. join/집계/계산 열/중복 label/원본 매핑 불명/PK 누락은 읽기 전용이다. `getPrimaryKeys`의 KEY_SEQ와 정확한 schema/table/column 식별자를 사용하며 label만으로 SQL을 생성하지 않는다. 메타데이터는 권한 및 DDL 변경으로 낡을 수 있으므로 오류 시 재조회하고 자동 재적용하지 않는다. 키 변경, LOB/비교 불가 타입, DB별 비동등 비교는 v1에서 보수적으로 금지하고 검증 후 확대한다.

SET에는 각 열의 새 값을 원래 JDBC 타입으로 바인딩한다. WHERE에는 **원본 복합 PK 전체와 수정하는 모든 열의 원래 값**을 넣는다. 두 열을 고치면 두 열 모두 비교하므로 다른 세션이 어느 한쪽을 바꿔도 이를 덮어쓰지 않는다. NULL은 `IS NULL`로, 다른 값은 타입을 지정한 `= ?`로 비교한다. Oracle VARCHAR2 빈 문자열은 NULL로 저장될 수 있음을 안내하고 실제 값은 재조회한다. 정밀 십진수와 큰 정수는 부동소수점을 거치지 않는다. 앱은 DB별로 값과 원본을 정확히 비교할 수 있는 열에만 편집을 제공한다.

### 3.2 영향 행 수와 원자성

`Some(1)`만 그 행의 조건부 갱신 성공 후보이다. `Some(0)`은 삭제/동시수정/조건 불일치이며 충돌로 표시한다. `Some(n>1)`은 유일성/매핑 가정 실패다. `None`이나 JDBC SUCCESS_NO_INFO는 “행 수 불명”이며 1행 성공으로 바꾸지 않는다. 이 시점은 사용자 트랜잭션에 반영된 상태다. 현재 worker의 큰 update count 경로와 optional count 의미를 보존한다.

**다중 행 Apply는 실제 검증된 savepoint가 필수**다. 먼저 savepoint 생성 → 각 행을 순차 prepared DML로 실행·count 검사 → 전부 정확히 1행일 때 savepoint release 순서다. 중간 오류·충돌·취소·불명 count는 batch 시작 savepoint로 복귀하여 기존 사용자 DML을 보존한다. 실행 배치 전체 자동 commit/전체 rollback으로 대체하지 않는다. JDBC batch 최적화는 v1 필수가 아니며 순차 경로의 정확성을 먼저 검증한다.

단일 행 Apply도 동일한 savepoint 검증을 요구한다. 이 경계가 있어야 갱신 건수가 예상 범위를 벗어나도 사용자 DML을 보존할 수 있다. 생성·부분 복귀·정리 중 하나라도 해당 조합에서 검증되지 않으면 편집을 열기 전에 사유를 표시한다. 성공 후 트리거가 바꾼 값은 같은 세션에서 키로 다시 읽고 미커밋으로 표시한다. 재조회 실패 시 갱신 결과와 재조회 오류를 각각 보고한다.

savepoint는 세션 generation에 종속된 opaque token으로 제안한다. 생성/rollback-to/release의 실제 JDBC 성공을 확인하고 commit/전체 rollback/종료 후 stale token을 거부한다. 현재 ManualFailed의 일반 작업 차단을 그대로 우회해서는 안 된다. 새 Apply의 내부 savepoint 복구에만 제한된 오류 회복 경로를 설계하고, 실제 rollback-to 성공 및 모드 확인 후 이전 manual 상태로 돌아간다. 일반 사용자의 실패 SQL은 기존 전체 rollback 규칙을 유지한다. rollback-to 실패/접속 단절이면 결과 불확실 상태를 노출하고 편집을 막는다. release 실패도 UI에 숨기지 않는다. 임의 상태를 ManualIdle로 재설정하지 않는다.

[DatabaseMetaData](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/DatabaseMetaData.html)의 supportsSavepoints/PK 정보는 탐색 근거이며 실DB rollback 증명을 대체하지 않는다. [Statement](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Statement.html)의 update-count/배치 sentinel을 명시적으로 구별한다.

## 4. JDBC-REF · Oracle 명시적 호출 v1

### 4.1 범위와 호출 모델

v1은 Oracle 19c/26ai의 명시적 프로시저 OUT 및 함수 return 결과다. 클라이언트는 호출 이름, IN 값과 타입, OUT 타입, return 유무를 보여 주는 전용 호출 UI를 사용한다. 일반 Execute에서 CALL/PLSQL 임의 문자열을 우회 허용하지 않는다. 일반 SELECT의 중첩 CURSOR 열과 implicit results는 각각 별도 후속 기능이다. REF CURSOR IN/INOUT, 임의 object/collection도 이 단계의 지원 완료 대상이 아니다.

새 호출 요청은 qualified callable 이름의 식별자와 순서가 있는 인수 선언으로 제한한다. worker가 `{call ...}` 또는 `{? = call ...}`를 구성하며 인수 수·중복 index·타입·payload 한도를 실행 전에 검사한다. return은 index 1이고 다른 인수 offset을 명확히 한다. IN은 기존 typed binder, OUT은 execute 이전 등록한다. 출력 숫자/NULL은 기존 exact typed value를 사용한다. OUT 결과는 입력 위치/이름으로 구별하여 동일 column label에도 덮어쓰지 않는다.

[Java 17 CallableStatement](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/CallableStatement.html)의 호출 형식과 OUT 등록 순서를 따른다. 일반 결과/update count와 OUT 회수 순서는 driver별로 검증한다. v1에서 예기치 않은 implicit result가 나오면 묵살하지 않고 범위 밖 결과와 이미 발생 가능한 부수효과를 반환하며 회수한다. 호출을 다시 실행해서 결과를 얻지 않는다.

### 4.2 REF 타입 선택과 실행 횟수

표준 `Types.REF_CURSOR`(2012) 등록을 우선 검토하고, Oracle 식별 및 해당 driver 검증 아래 `OracleTypes.CURSOR` 수치(-10) 등록을 호환 경로로 허용할 수 있다. JDBC 표준만으로 컴파일하여 Oracle JAR을 제품 빌드 의존성으로 강제하지 않는다. 수치 상수는 [Java 17 상수](https://docs.oracle.com/en/java/javase/17/docs/api/constant-values.html#java.sql.Types.REF_CURSOR), [Oracle 19c 상수](https://docs.oracle.com/en/database/oracle/oracle-database/19/jajdb/constant-values.html#oracle.jdbc.OracleTypes.CURSOR)를 근거로 한다.

fallback은 execute 전 OUT 등록 단계에서 확정적으로 unsupported인 경우에만 새 statement로 전체 등록을 재구성한다. 임의 SQLException, execute/getObject 실패, timeout, 응답 소실 뒤에 -10으로 바꿔 재실행하지 않는다. 필요하면 격리 fixture의 사전 검증으로 전략을 고정한다. 등록 시도와 서버 실행 횟수를 따로 센다. 정상 호출은 1회, 등록 단계의 최종 실패는 0회다. 표준 타입 성공을 특정 Oracle driver 전체나 다른 DB에 일반화하지 않는다.

### 4.3 결과와 producer 수명

새 CallId가 CallableStatement와 OUT 결과들을 소유하고 각 결과가 독립 ResultId를 가진다. 현재 단일 ActiveResult를 그대로 여러 OUT에 재사용할 수 없으므로 명시적 결과 묶음이 필요하다. v1은 결과별 순차 paging을 기본으로 하고 동시 여러 fetch를 허용하지 않는다. OUT cursor 개수/총열/동시 열린 cursor 수와 aggregate page/frame/메모리 예산을 제한한다. 기존 page_rows/row_limit/max_cell_bytes/max_page_bytes 및 parser/요청 크기 상한을 유지하며 cursor 하나마다 무제한 합산하지 않는다.

NULL cursor는 “커서 없음”, 열린 빈 cursor는 columns가 있는 0행 결과로 구별한다. 둘 다 SQL NULL scalar나 오류와 섞지 않는다. 복수 OUT은 최소 2개를 각각 식별·읽기·개별 종료할 수 있어야 한다. 한 결과의 종료로 다른 OUT의 producer를 닫으면 안 된다. 모든 결과 소비/명시 call close/오류/연결 종료 때 ResultSet들을 정리하고 producer를 정확히 한 번 닫는다. producer close 실패는 별도 회수 실패로 드러내고 필요하면 세션을 폐기한다.

Oracle 문서가 설명하는 producer 수명 때문에 빈 결과·NULL 결과·부분 읽기에서도 Statement 종료를 누락하면 안 된다. [Oracle 19c REF CURSOR](https://docs.oracle.com/en/database/oracle/oracle-database/19/jjdbc/Oracle-extensions.html), [Oracle 26ai REF CURSOR](https://docs.oracle.com/en/database/oracle/oracle-database/26/jjdbc/Oracle-extensions.html)를 따른다. `ResultSet.close()`만으로 Oracle 서버 cursor가 모두 회수됐다고 가정하지 않는다. 페이지 완료 시 아직 살아 있는 sibling OUT이 있으면 producer를 유지한다. 명시 call close 이후 모든 자식 토큰은 stale이다.

### 4.4 취소·트랜잭션·불확실성

call execute와 fetch를 독립 control cancel/deadline 세대에 연결한다. 기존 Oracle의 min(request_timeout, query_timeout+2초 grace), 0/unset, overflow 방지, 첫 취소 원인·SQLState/vendor code 보존을 유지한다. cancel 요청 접수는 종료 확인이 아니다. forced close는 Broken/Unknown이며 결과/쓰기 자동 재전송은 없다. stale cancel이 다음 호출에 적용되지 않는지 확인한다.

호출 내부가 DB 상태를 변경할 수 있으므로 read-only 함수라고 이름만 보고 판정하지 않는다. manual 호출은 내부 트랜잭션 경계를 증명할 수 없으면 Unknown으로 표시한다. 사용자 의도가 명확해도 서버 내부 commit을 되돌렸다고 주장하지 않는다. 결과 묶음이 열려 있는 동안 commit/rollback/auto toggle/다른 execute를 차단하고 먼저 명시 close하게 한다. call close는 commit이 아니다. cancel 후 ready로 복귀하는 경우와 강제종료 후 새 세션이 필요한 경우를 독립 관찰자로 검증한다.

정상 호출에서 루틴 내부의 트랜잭션 경계를 알 수 없는 경우에도 살아 있는 결과의 읽기·닫기는 허용한다. 연결 상실로 핸들이 무효화된 경우에는 fetch를 거부하고 재호출하지 않는다.

## 5. 호환성과 인수 시험

기존 public `execute -> QueryResult`, ordinary 결과 ID, Value/Parameter와 기본 connect 동작은 보존한다. call/savepoint/bootstrap은 추가 API로 제안하며 enum variant나 public struct 필드 추가가 Rust 소비자 source compatibility를 깨는지 별도 검토한다. IPC는 capability 협상과 protocol 호환 검사를 거쳐 구 worker에서 새 연산을 Unsupported로 실행 전 거부한다. driver의 supports* true와 제품 검증됨을 같은 뜻으로 표시하지 않는다. legacy runtime에서도 일반 SELECT/타입/timeout가 회귀 없이 동작해야 한다.

| Gate | 필수 검증·관찰 | 통과 근거 |
|---|---|---|
| TX-1 | Auto/Manual 첫 DML 전에 실제 모드 확인, observer에서 commit 전/후 가시성 및 미지원/설정 실패/연결 소실 | 사용자 SQL 0 또는 정확히 1회, 자동 재연결/쓰기 재실행 0 |
| CELL-1 | 복합 PK, a+b 동시 변경의 각 원본 조건, NULL/Unicode/정확 decimal/bigint와 다른 세션의 a 또는 b 변경 | 1행만 pending 변경 또는 0행 충돌, 다른 행 변동 0 |
| CELL-2 | 기존 미커밋 DML 뒤 2행 Apply의 두 번째 충돌/제약 위반/timeout | savepoint 복구 후 기존 DML 유지, batch 변경 0, observer에는 commit 전 미노출 |
| CELL-3 | unknown/0/>1 count, savepoint unsupported/rollback-to/release 실패, stale token | 성공·commit 표시 금지, 필요한 복구 상태 보존 |
| REF-1 | return cursor, OUT cursor+scalar, 두 OUT, NULL cursor, 빈 cursor, nullable cells | 이름/index/metadata/값/페이지 정확, 호출 counter 정확히 1 |
| REF-2 | 1행 page로 후속 fetch, 큰 값/초과 예산, 한 OUT 조기 close와 sibling fetch | producer 조기 종료 0, cap 초과 정직한 오류, call close 후 토큰 거부 |
| REF-3 | 등록 fallback/실행 실패/timeout/응답 소실, execute 및 fetch cancel | 등록 실패 시 실행 0회, 서버에 도달한 요청의 중복 호출 0회, SQLState 보존, Ready 회복 또는 Broken/Unknown 정확 |
| REF-4 | 100회 호출·부분 읽기·NULL/빈 결과·오류·종료 반복 | worker/reap·서버 cursor 기준선 회복, RSS/connection 수와 측정 권한 기록 |
| COMPAT | 이전 consumer API, 구 worker, 일반 SQL/metadata/typed paging/tx/취소 | 새 기능 없을 때 기존 동작 보존, 미지원 기능 실행 전 차단 |

Oracle 19c와 26ai를 별도 서버 fixture로 실행하고 driver/DB patch·OS·source SHA·worker/JAR hash·JRE/modules·실행 명령·결과를 기록한다. 테스트 전용 schema에만 함수/프로시저/표를 설치하고 최소 권한을 준다. 테스트 counter나 관찰용 보조 함수를 사용한 경우 그 자체의 트랜잭션 효과를 명시한다. 서버 cursor 계측 권한이 없으면 해당 gate를 미검증으로 남기고 프로세스 종료만으로 누수 없음 판정을 내리지 않는다. 사용자의 업무 DB/자격증명은 쓰지 않는다.

TX/CELL은 우선 PG·SQLite·Oracle의 검증된 조합별로 판정한다. Neo4j/Cassandra/generic JDBC는 기존 subset을 유지하며 savepoint를 추정 지원하지 않는다. macOS aarch64와 Windows amd64 Java 17 축소 런타임이 포함된 실제 배포 환경에서 테스트하고, Oracle Linux endpoint 성공을 두 native OS 성공으로 치환하지 않는다. 현재 Windows Unicode runtime 경로 제약도 별도 유지한다. fixture 실패·서버 부재·문서 검토는 PASS가 아니다.

## 6. 기획 정합성과 최종 판정

JDBC-REF의 첫 범위에는 **명시적으로 선언한 OUT 커서 여러 개**가 포함된다. implicit results 및 SELECT 중첩 cursor는 후속으로 분리한다. 함수 return도 전용 호출 API이며 SELECT 함수 결과의 자동 cursor 확장과 다르다.

현재 API에는 savepoint/call/bootstrap 요청 모드가 없으므로 이 문서가 구현됐다고 표시하지 않는다. ManualFailed sticky와 batch rollback-to의 충돌은 제한된 새 내부 복구 계약 없이는 해소되지 않는다. 현재 단일 cursor와 producer 소유권은 복수 OUT 수명을 지원하지 않는다. 현재 Column metadata만으로 임의 SELECT 편집을 허용하면 식별 오류가 생긴다. 이 네 항목은 구현 전 설계 gate다.

검수는 1단계 ID → 본 설계 → 공식 근거 → 실제 변경 → 위 gate 증거 순으로 한다. 의도/계약이 모순되면 1–3단계를 고치고, 적절한 계약을 구현하지 못했으면 개발 결함으로 고친다. 미확인 항목을 기존 호환성 PASS로 덮지 않는다. UI/라이브러리 변경은 메인 에이전트가 API·출시 범위·증거를 조율한 뒤 진행한다.


## 구현 검수 진행 기록 — 워크시트 런타임

이 기록은 앞의 구현 전 계획을 삭제하지 않고 실제 진행 상태를 구분한다. `connect_with_mode`에 AutoCommit/Manual/ManualWhenSupported를 추가했고, 마지막 모드는 driver의 transactions가 Supported이면 manual, Unsupported이면 확인된 auto를 선택한다. Unknown과 설정 불일치는 세션을 회수하고 실패한다. 기존 connect 기본은 유지한다.

`apply_updates(&[TypedUpdate], ExecuteOptions)`는 내부 savepoint를 사용하는 순차 UPDATE다. `ApplyOutcome::Conflict { index, affected }`는 rollback-to 성공 후에만 반환하며 index는 0부터 시작한다. count 불명도 충돌이며 SQL 오류의 SQLState/vendor code는 보존한다. 이전 사용자 DML을 보존한 PostgreSQL18.7 및 SQLite 실제 시험이 통과했다. rollback 실패의 Unknown과 release 오류는 Java fault fixture로 별도 확인했다. savepoint를 외부 토큰 API로 노출하지 않고 Apply 내부로 제한한다.

Oracle call API는 `call`, `fetch_call`, `close_call_cursor`, `close_call`이다. OUT의 index와 Scalar/NullCursor/Cursor를 구별하고, 초기 응답에는 metadata만 전달한다. cursor를 다 읽어도 call의 명시 close가 필요하다. ALL_PROCEDURES의 제한된 탐색에서 직접 보이는 routine 하나만 허용하며, overloaded routine은 타입으로 해결할 수 있어 보여도 현재는 실행 전에 거부한다. synonym은 지원하지 않는다. quoted identifier의 실제 case는 소비자가 전달하며 worker가 각 구성요소를 다시 안전하게 quote한다.

scalar OUT은 NUMERIC/DECIMAL/BIGINT/INTEGER/SMALLINT/TINYINT/BOOLEAN/BIT/CHAR/VARCHAR/NCHAR/NVARCHAR/BINARY/VARBINARY로 한정한다. 다른 OUT 타입과 REF IN/INOUT은 실행 전에 거부한다. 표준 REF 등록이 SQLFeatureNotSupportedException으로 실패할 때만 -10 등록으로 statement를 재생성하며, execute 이후 재시도하지 않는다. 두 cursor의 sibling close·producer 생존·fallback 실행 횟수 1회는 test-only Java driver로 확인했다. 이것은 실제 Oracle 호환성 PASS를 대신하지 않는다.

실제 Oracle fixture의 `tests/fixtures/oracle_calls.sql`은 test schema에만 JDBC_TEST_CALLS package를 설치한다. 두 기존 fixture 스크립트가 이를 설치하고 함수 return·복수 OUT·NULL/빈 결과·100회 종료·정확 scalar·오버로드 거부·manual Unknown·기한/강제종료·Apply 관찰 시험을 실행한다. Oracle19c/26ai 실제 결과와 native 두 OS 결과는 각각 완료 후 기록한다.


Oracle 실DB 수정 근거: [26ai run47081789359](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47081789359), [19c run47080924262](https://github.com/goeo1066/jdbc-for-rust/actions/runs/47080924262)에서 ojdbc17의 `releaseSavepoint`가 ORA-17023으로 실패했다. 따라서 Oracle Apply는 세션 전용 무작위 이름 하나를 재사용하며 release API를 호출하지 않는다. rollback-to 성공 검증은 유지하고, 명시 commit/전체 rollback에서 mark가 제거된다. 같은 이름의 SAVEPOINT가 위치를 갱신하는 것은 [Oracle SAVEPOINT 공식 계약](https://docs.oracle.com/en/database/oracle/oracle-database/19/sqlrf/SAVEPOINT.html)에 따른다. PostgreSQL/SQLite는 기존 release 경로를 유지한다. SQLPlus fixture의 한글 리터럴은 클라이언트 locale와 독립적인 UNISTR로 작성하며 실제 JDBC의 한글 round-trip 검증은 그대로 유지한다. 두 서버 수정 후 PASS는 별도 기록한다.
