# Compatibility

검증일: 2026-09-09. 아래 수치는 저장소에 이미 있던 로컬 JAR을 분석한 결과입니다.
벤더 드라이버를 Rust 프로젝트에 복제하거나 새로 포함하지 않았습니다.

| 기능 | PostgreSQL JDBC 42.7.13 | Oracle Thin |
| --- | --- | --- |
| JAR 읽기 / 클래스 구조 분석 | PASS: 489 classes, 560 ZIP entries | 미검증 |
| 서비스 탐색 / 클래스 존재 확인 | PASS: `org.postgresql.Driver` | 미검증 |
| 정적 플랫폼 API inventory | 423 클래스, 1,221 멤버 참조 | 미검증 |
| 외부 클래스 참조 | 19개, 선택적 의존성 포함 | 미검증 |
| Java API 구현 / 드라이버 초기화 | 미구현 | 미구현 |
| 연결 / SELECT / prepared statement | 미구현 | 미구현 |
| 트랜잭션 / metadata / TLS | 미구현 | 미구현 |

JAR SHA-256:
`6e0e4cc2d8cae902084f8a2b18728b073a6fd9d1f87c9d8bff8f298c18185b93`

```sh
cargo run --example inspect -- ../drivers/postgresql-42.7.13.jar
```

클래스 수는 Java 17까지 multi-release 선택 후 `module-info.class`를 제외한 수입니다.
리소스 수는 디렉터리를 포함한 원본 ZIP entry 수입니다. 따라서 상위 Go PoC의 이전
측정과 직접 비교하지 않습니다. 정적 참조는 코드 실행을 의미하지 않으며 실행 경로의
최소 API 요구량으로 해석하지 않습니다. 외부 참조는 Windows 인증, OSGi 등 현재
테스트하지 않은 선택적 기능의 라이브러리도 포함합니다.
