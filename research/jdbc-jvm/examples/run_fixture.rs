use jdbc_jvm::{classfile::ClassFile, vm::execute_static_int};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let class = ClassFile::parse(include_bytes!("../tests/fixtures/Arithmetic.class"))?;
    let result = execute_static_int(&class, "answer")?;
    println!(
        "{}.answer()I = {} ({} instructions)",
        class.name,
        result.value,
        result.trace.len()
    );
    Ok(())
}
