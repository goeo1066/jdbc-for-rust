# Architecture

현재 Rust crate는 다음 경계를 둡니다.

| 모듈 | 현재 책임 |
| --- | --- |
| `sql` | Rust 소비자용 최소 JDBC 계약, opaque Driver, 값/SQL 오류 변환 경계 |
| `classfile` | 바이트 경계 검사, 클래스/메서드 구조 파싱, symbolic reference 추출 |
| `jar` | 크기 제한이 있는 ZIP 읽기, multi-release 선택, JDBC 서비스 탐색, API inventory |
| `vm` | 제한된 정수 fixture 해석, 명령 trace, 미지원 기능 오류 |

호출자는 `DriverJar`와 `ClassFile`을 소유합니다. 전역 상태나 외부 JVM 프로세스는
없으며 unsafe Rust를 금지합니다. ZIP은 `zip` crate를 사용합니다.

## 실행기의 경계

`execute_static_int`는 `()I` static 메서드의 일직선 정수 연산만 처리합니다.
`nop`, `iconst`, `bipush`, `sipush`, `iload`, `istore`, `iadd`, `isub`, `imul`,
`ineg`, `ireturn`을 지원하고 정수 overflow에는 wrapping 연산을 적용합니다.
지역 변수 초기화 여부, 스택 underflow, `max_stack`을 검사합니다.

클래스 초기화, 부모 클래스 초기화, linkage, 접근 제어, bytecode verification을
수행하지 않습니다. `<clinit>`가 있는 클래스, synchronized/native 메서드,
예외 처리 테이블은 명시적으로 거부합니다. 따라서 fixture 외의 메서드를 실행할
수 있는 일반 JVM 호출 API로 사용하면 안 됩니다. 미지원 opcode에서 반환되는
오류에는 해당 명령 위치가 포함되지만 실패 전 trace 전체는 아직 반환하지 않습니다.

클래스 파서는 모든 constant-pool tag의 크기를 읽지만, 실행에 필요한 모든 값이나
필드 정보, exception table, 속성을 보존하지 않습니다. 전체 형식/타입 검증기는
아닙니다. 클래스의 공개 구조를 수정할 수 있으므로 실행기는 입력 경계도 검사합니다.

## 다음 경계

드라이버 초기화 요구가 확인되는 순서로 bootstrap 클래스와 API method registry,
객체/배열 heap, method resolution, static initialization을 추가합니다. Java API는
owner/name/descriptor를 키로 해결하여 overload를 구분하고 실제 호출을 추적합니다.
`java.lang`, `java.util`, I/O, socket, TLS 등의 구현 순서는 관찰된 호출로 정합니다.
현재 이 API registry와 Java 표준 라이브러리 구현은 없습니다.

드라이버별 예외 처리는 VM opcode 처리에 넣지 않습니다. 이후 JDBC 객체 생명주기와
호출 계층을 만들고, 외부 언어에는 버전이 있는 C ABI와 opaque handle을 제공합니다.
현재는 Rust 라이브러리 API만 있으며 안정된 C ABI를 선언하지 않습니다.
Rust 소비자는 `sql` 인터페이스를 직접 사용하며 C ABI를 경유할 필요가 없습니다.
Connection·PreparedStatement·ResultSet은 아직 trait 계약만 존재합니다.
자식 객체가 부모를 가변 borrow하므로 현재 계약은 연결당 활성 statement 하나,
statement당 활성 cursor 하나로 제한됩니다. 명시적 close와 Drop 정리를 모두
구현해야 하며, Drop에서 자동 commit하지 않습니다. 다중 결과, batch, metadata,
LOB, 시간/정밀 decimal 타입은 실제 요구에 따라 추가합니다.

JAR 분석은 모든 선택된 클래스를 eager parse합니다. 실제 JVM처럼 필요한 클래스만
lazy load하는 방식은 아직 없으므로, 사용하지 않는 클래스의 오류로도 분석이 실패할
수 있습니다. 리소스는 분석 중 읽고 폐기하며 실행 중 resource lookup은 미구현입니다.
multi-release 선택은 지원하지만 JPMS 모듈 resolution 및 JAR 서명 검증은 미구현입니다.

## Rust 메서드와 JDBC 오버로드

노출할 메서드는 Java 17에서 호출 가능한 최대 인자 수 오버로드를 기준으로 합니다.
인자 수에는 Java 인스턴스 receiver와 Rust `self`를 포함하지 않습니다.
짧은 형태를 위한 별도 Rust 메서드는 추가하지 않습니다.

| Rust 메서드 | 선택한 JDBC 시그니처 |
| --- | --- |
| `prepare_statement(sql, type, concurrency, holdability)` | `prepareStatement(String, int, int, int)` |
| `set_object(index, value, sql_type, scale_or_length)` | `setObject(int, Object, int, int)` |
| `set_null(index, sql_type, type_name)` | `setNull(int, int, String)` |
| `get_object(column, target)` | `getObject(int/String, Class<T>)` |
| `rollback(savepoint)` | `rollback(Savepoint)`; None은 전체 rollback 명시 |
| `set_savepoint(name)` | `setSavepoint(String)`; None은 이름 없는 savepoint |

동일 인자 수의 index/label은 `Column` enum으로 합칩니다. `setObject`의 int/SQLType은
최소 API에서 `java.sql.Types` 정수 표현을 선택합니다. `getObject`의 Class/Map은
스칼라 대상 Class 표현을 선택하며 사용자 정의 SQLData type-map 오버로드는 보류합니다.
타입 선택은 `ValueType`으로 전달하며 Java Class 객체는 Rust에 노출하지 않습니다.

최대 인자 수가 다른 모든 오버로드의 기능을 포함하지는 않습니다. prepareStatement의
자동 생성 키/열 이름 지정은 선택한 네 인자 형태에 없으므로 여전히 보류합니다.
PreparedStatement에서 호출할 수 없는 상속된 Statement의 SQL 문자열 인자 실행
메서드는 후보에서 제외합니다. 따라서 execute_query/execute_update는 무인자입니다.

추가된 cursor 옵션과 savepoint도 계약만 정의되어 있으며 실행 지원을 의미하지
않습니다. 구현 단계에서 미지원 옵션은 오류를 반환하고 토큰의 연결/트랜잭션 소속과
유효성을 검사해야 합니다. 모든 NULL, 변환, 자원 생명주기 규칙은 JDBC 의미를 따릅니다.

기준: [Java 17 Connection](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/Connection.html),
[PreparedStatement](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/PreparedStatement.html),
[ResultSet](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/java/sql/ResultSet.html).
