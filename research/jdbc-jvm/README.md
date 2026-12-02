# jdbc-jvm — JDBC 전용 Rust 런타임 기반

Java 17을 기준으로, 수정하지 않은 JDBC 드라이버 JAR 실행에 필요한 기능만
점진적으로 구현하는 Rust 라이브러리입니다. 기존 상위 Go PoC와 독립적으로 빌드합니다.

**현재는 초기 개발 기반입니다. JDBC 드라이버 인스턴스 생성, DB 연결, SQL 실행은
아직 지원하지 않습니다.** 설치된 JVM을 호출하거나 JNI로 감싸는 구현도 아닙니다.
Rust 실행 예제와 JAR 분석에는 Java 설치가 필요 없습니다.

## 시작하기

이 디렉터리에서 실행합니다. Rust 1.93.1로 검증했으며 최초 빌드는 crates.io 접근이 필요합니다.

```sh
cargo test
cargo run --example run_fixture
cargo run --example inspect -- ../drivers/postgresql-42.7.13.jar
cargo clippy --all-targets -- -D warnings
```

다른 Rust 프로젝트에서:

```toml
[dependencies]
jdbc-jvm = { path = "../jdbc.jvm/rust" }
```

```rust,no_run
use jdbc_jvm::jar::DriverJar;

fn main() -> jdbc_jvm::Result<()> {
    let jar = DriverJar::open("postgresql.jar")?;
    println!("providers: {:?}", jar.providers);
    let inventory = jar.inventory();
    for api in inventory.platform_members {
        println!("{}.{}{}", api.owner, api.name, api.descriptor);
    }
    Ok(())
}
```

## 구현된 범위

Rust 애플리케이션의 통신 경계는 `jdbc_jvm::sql`입니다. `java.sql`의 최소 흐름인
`Driver → Connection → PreparedStatement → ResultSet`을 Rust 타입으로 정의했습니다.
연결, 매개변수 바인딩, 조회/갱신, auto-commit·commit·rollback 및 savepoint, close를 포함합니다.
일반 SQL도 매개변수 없는 PreparedStatement로 실행하므로 별도 Statement는 두지 않습니다.
NULL과 스칼라는 `Value`, SQL 오류는 SQLState와 vendor code를 보존하는 `SqlError`로
전달합니다. 매개변수/열 번호는 JDBC와 같은 1부터 시작합니다.

현재 Connection/PreparedStatement/ResultSet은 **계약을 정의한 trait이며 실행 구현은
없습니다**. `Driver::load`는 구조만 확인하고 `connect`는 `UnsupportedFeature`를
반환합니다. 오버로드는 가장 많은 파라미터를 받는 JDBC 메서드를 기준으로 단일
Rust 시그니처를 노출합니다. 예를 들어 `prepare_statement`는 SQL·결과 타입·동시성·
holdability 네 인자를, `set_object`는 인덱스·값·SQL 타입·scale/length 네 인자를 받습니다.
전체 매핑과 동일 인자 수 오버로드 선택은 ARCHITECTURE.md에 설명합니다. 사용 예제는 `src/sql.rs`의 컴파일 검증되는 Rustdoc에 있습니다.
클래스/JAR/VM 모듈은 개발용 분석 API로 남겨 두지만 애플리케이션의 SQL 호출에는
Java 객체나 VM handle을 노출하지 않습니다.

- Java 17까지의 class-file 버전(major 45–61), preview 클래스 거부.
- 상수 풀 구조, 클래스명, 부모 클래스명, 메서드 및 `Code` 속성 파싱.
- Modified UTF-8을 UTF-16 코드 단위로 읽기.
- ZIP/JAR 읽기, 압축 해제 크기 제한, Java 17 이하 multi-release 클래스 선택.
- `META-INF/services/java.sql.Driver` 탐색, 중복 제거, 제공 클래스 존재 확인.
- 클래스 및 필드/메서드 참조를 수집하는 정적 API inventory.
- 제한된 static `()I` fixture 실행과 명령별 trace.
- 미지원 명령에 클래스·메서드·offset·opcode를 담은 오류 반환.

`inspect`는 서비스 제공 클래스의 존재만 확인합니다. `java.sql.Driver` 구현 여부,
생성자 호출 가능 여부, 초기화 성공 여부까지 검증하지 않습니다. 서비스 파일이 없는
JAR도 분석할 수 있으며 이때 `providers`는 빈 목록입니다.

## 최소 API를 정하는 방법

Java 17 전체 API 또는 `java.sql` 패키지만으로 최소 집합을 확정하지 않습니다.
드라이버 버전, 인증, TLS, 시간/문자 인코딩, 사용 JDBC 기능에 따라 요구가 달라집니다.

1. 드라이버 JAR의 정적 참조를 inventory로 수집합니다.
2. 드라이버 초기화 → 연결 → `SELECT 1` 순서로 실행 경로를 확장합니다.
3. 실제 호출한 Java API와 실패한 기능을 기록합니다.
4. 관찰된 기능만 Rust 기반 Java 호환 구현으로 추가합니다.
5. TLS·인증·트랜잭션별 회귀 테스트로 동작을 확인합니다.

정적 inventory는 실행 최소 집합도, 완전한 의존성 폐쇄도 아닙니다. 사용하지 않는
분기의 참조가 포함되고, reflection·동적 로딩·일부 속성 및 bootstrap metadata에
숨은 의존성은 빠질 수 있습니다. 플랫폼/외부 분류는 패키지 접두사 기반이며 실제
JDK 이미지에서 클래스 존재 여부를 확인하지 않습니다. `com.sun.jna` 등 외부
라이브러리를 Java API로 간주하지 않습니다. 내부 JDK API도 후보로 표시되며,
표시되었다고 구현되거나 사용 가능하다는 의미는 아닙니다.

## Java fixture 재생성

테스트용 `.class`를 함께 두므로 일반 테스트에는 JDK가 필요 없습니다.
JDK 17 이상이 있을 때 다음 명령으로 재생성하고 기준 결과를 확인합니다.

```sh
javac --release 17 -g:none tests/fixtures/Arithmetic.java
java -cp tests/fixtures Arithmetic
```

기대 출력은 `42`, `1073840127`입니다. 검증에 사용한 호스트 JDK는 Corretto 25이며
class-file 생성 대상은 `--release 17`입니다. Java 17 JVM 전체 적합성 검증은 아닙니다.

설계와 이후 작업은 [ARCHITECTURE.md](ARCHITECTURE.md), 현재 상태는
[IMPLEMENTATION_STATUS.md](IMPLEMENTATION_STATUS.md), 드라이버 검증 결과는
[COMPATIBILITY.md](COMPATIBILITY.md)를 참고하세요.

명세 기준: [JVMS 17 class-file 형식](https://docs.oracle.com/javase/specs/jvms/se17/html/jvms-4.html),
[Java 17 java.sql 모듈](https://docs.oracle.com/en/java/javase/17/docs/api/java.sql/module-summary.html).
