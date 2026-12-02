use jdbc_jvm::{
    Error,
    classfile::ClassFile,
    jar::{DriverJar, Limits},
    vm::execute_static_int,
};
use std::io::{Cursor, Write};

const FIXTURE: &[u8] = include_bytes!("fixtures/Arithmetic.class");
fn jar(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        writer
            .start_file(
                *name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
        writer.write_all(data).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

#[test]
fn java17_fixture_and_reference_inventory() {
    let class = ClassFile::parse(FIXTURE).unwrap();
    assert_eq!(class.major_version, 61);
    assert_eq!(class.name, "Arithmetic");
    assert!(
        class
            .member_refs
            .iter()
            .any(|m| m.owner == "java/lang/Math" && m.name == "abs" && m.descriptor == "(I)I")
    );
    assert!(class.referenced_classes.contains("java/lang/String"));
    let result = execute_static_int(&class, "answer").unwrap();
    assert_eq!(result.value, 42);
    assert_eq!(result.trace.last().unwrap().opcode, 0xac);
    // Oracle reference: javac --release 17; java Arithmetic prints 1073840127.
    assert_eq!(
        execute_static_int(&class, "overflow").unwrap().value,
        1_073_840_127
    );
}

#[test]
fn unsupported_invocation_has_context() {
    let class = ClassFile::parse(FIXTURE).unwrap();
    match execute_static_int(&class, "unsupported").unwrap_err() {
        Error::Unsupported {
            class,
            method,
            offset,
            feature,
        } => {
            assert_eq!(class, "Arithmetic");
            assert_eq!(method, "unsupported()I");
            assert_eq!(offset, 1);
            assert_eq!(feature, "opcode 0xb8");
        }
        other => panic!("unexpected error {other}"),
    }
}

#[test]
fn rejects_newer_and_preview_versions() {
    let mut bytes = FIXTURE.to_vec();
    bytes[7] = 62;
    assert!(matches!(
        ClassFile::parse(&bytes),
        Err(Error::Version { major: 62, .. })
    ));
    bytes[7] = 61;
    bytes[4] = 255;
    bytes[5] = 255;
    assert!(matches!(
        ClassFile::parse(&bytes),
        Err(Error::Version { minor: 65535, .. })
    ));
    // JVMS 17 permits any minor version for majors 45 through 55.
    bytes[7] = 55;
    assert!(ClassFile::parse(&bytes).is_ok());
}

#[test]
fn all_truncated_prefixes_and_trailing_bytes_fail() {
    for n in 0..FIXTURE.len() {
        assert!(ClassFile::parse(&FIXTURE[..n]).is_err(), "prefix {n}");
    }
    let mut bytes = FIXTURE.to_vec();
    bytes.push(0);
    assert!(ClassFile::parse(&bytes).is_err());
}

#[test]
fn mutated_inputs_never_panic() {
    for i in 0..FIXTURE.len() {
        let mut bytes = FIXTURE.to_vec();
        bytes[i] ^= 0xff;
        let _ = ClassFile::parse(&bytes);
    }
}

#[test]
fn discovers_deduplicated_providers_and_platform_members() {
    // Structural discovery checks presence only, not java.sql.Driver assignability.
    let bytes = jar(&[
        ("Arithmetic.class", FIXTURE),
        (
            "META-INF/services/java.sql.Driver",
            b"# comment\nArithmetic # provider\nArithmetic\n",
        ),
    ]);
    let loaded = DriverJar::read(Cursor::new(bytes), Limits::default()).unwrap();
    assert_eq!(loaded.providers, vec!["Arithmetic"]);
    assert!(
        loaded
            .inventory()
            .platform_classes
            .contains("java/lang/Object")
    );
    assert!(loaded.inventory().external_classes.is_empty());
}

#[test]
fn missing_provider_and_mismatched_path_fail() {
    let bytes = jar(&[("META-INF/services/java.sql.Driver", b"missing.Driver")]);
    assert!(
        DriverJar::read(Cursor::new(bytes), Limits::default())
            .unwrap_err()
            .to_string()
            .contains("missing JDBC provider")
    );
    let bytes = jar(&[("Wrong.class", FIXTURE)]);
    assert!(DriverJar::read(Cursor::new(bytes), Limits::default()).is_err());
}

#[test]
fn multi_release_selects_highest_eligible_version() {
    let mut base = FIXTURE.to_vec();
    base[7] = 52;
    let mut future = FIXTURE.to_vec();
    future[7] = 65;
    let bytes = jar(&[
        (
            "META-INF/MANIFEST.MF",
            b"Manifest-Version: 1.0\r\nMulti-Release: tr\r\n ue\r\n\r\n",
        ),
        ("Arithmetic.class", &base),
        ("META-INF/versions/17/Arithmetic.class", FIXTURE),
        ("META-INF/versions/21/Arithmetic.class", &future),
    ]);
    let loaded = DriverJar::read(Cursor::new(bytes), Limits::default()).unwrap();
    assert_eq!(loaded.classes["Arithmetic"].major_version, 61);
    let bytes = jar(&[
        ("Arithmetic.class", &base),
        ("META-INF/versions/17/Arithmetic.class", FIXTURE),
    ]);
    assert_eq!(
        DriverJar::read(Cursor::new(bytes), Limits::default())
            .unwrap()
            .classes["Arithmetic"]
            .major_version,
        52
    );
}

#[test]
fn enforces_archive_limits() {
    let bytes = jar(&[("Arithmetic.class", FIXTURE)]);
    for limits in [
        Limits {
            max_entries: 0,
            ..Limits::default()
        },
        Limits {
            max_entry_bytes: 10,
            ..Limits::default()
        },
        Limits {
            max_total_bytes: 10,
            ..Limits::default()
        },
    ] {
        assert!(DriverJar::read(Cursor::new(&bytes), limits).is_err());
    }
}

#[test]
fn interpreter_rejects_underflow_uninitialized_local_and_initializer() {
    let mut class = ClassFile::parse(FIXTURE).unwrap();
    let index = class
        .methods
        .iter()
        .position(|m| m.name == "answer")
        .unwrap();
    for bytes in [vec![0x60, 0xac], vec![0x1a, 0xac], vec![0x11], vec![0x00]] {
        class.methods[index].code.as_mut().unwrap().bytes = bytes;
        assert!(execute_static_int(&class, "answer").is_err());
    }
    class.methods[index].name = "<clinit>".into();
    assert!(matches!(
        execute_static_int(&class, "answer"),
        Err(Error::Unsupported { .. })
    ));
}
