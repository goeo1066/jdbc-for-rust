# Implementation status

## 완료

- `sql` 모듈에 최소 Rust JDBC 계약과 값·SQL 오류 타입 정의. 실행 bridge는 미구현이며
  `Driver::connect`는 명시적 UnsupportedFeature 오류를 반환합니다.
- 독립 Rust library crate와 고정 dependency lockfile.
- Java 17 class-file 구조 및 메서드 Code 파싱.
- bounded JAR 분석과 JDBC 서비스 provider 존재 확인.
- Java 17 multi-release 선택 및 symbolic API inventory.
- `javac --release 17` fixture 실행: 42 및 overflow 기준값 일치.
- 잘린/변형된 클래스, preview/newer 버전, archive 크기 제한, 서비스 및
  multi-release 선택, 실행 오류에 대한 테스트.
- 로컬 PostgreSQL JDBC 42.7.13 구조 분석 성공.

## 현재 막히는 기능

`org.postgresql.Driver`를 찾을 수 있으나 bootstrap `java.lang.Object` 등 Java API,
객체 모델, 클래스 초기화, 메서드 호출 기능이 없어 드라이버를 생성할 수 없습니다.
PG-1(드라이버 인스턴스 생성)은 아직 완료되지 않았습니다.

## 다음 마일스톤

1. 생성자/필드/static initializer fixture와 `java.lang.Object` 초기화 경로.
2. 드라이버 초기화를 시도하고 첫 미지원 Java API 호출에 대한 추적/진단 추가.
3. 실제 관찰된 의존성 구현 후 PostgreSQL 연결과 `SELECT 1` 검증.
4. prepared statement, 트랜잭션, TLS와 인증 회귀 테스트.
5. 안정된 실행 경로를 C ABI로 노출하고 Oracle 호환성 확장.

## 의도적으로 남긴 작업

완전한 verifier, Java heap/GC, 예외 전파, monitor/thread, dynamic invocation,
Java API facade, 클래스 lazy loading, 런타임 resource lookup, JDBC 호스트 API 실행 구현,
C ABI, DB 통합 테스트는 아직 없습니다. 단순 정적 목록을 최소 실행 API 집합으로
오인하지 않도록 실행 trace와 드라이버별 capability 검증을 이어가야 합니다.

## Rust 인터페이스 오버로드 정책

노출 메서드의 최대 인자 수 JDBC 시그니처를 반영했습니다. prepare_statement 4인자,
set_object 4인자, set_null 3인자, get_object 2인자, rollback 1인자를 사용합니다.
열 index/label, cursor 옵션, 반환 값 타입, savepoint 계약을 정의했으며 실행 구현은
여전히 미구현입니다. 매핑과 동률 선택 규칙은 ARCHITECTURE.md에 기록합니다.
