use jdbc_jvm::jar::DriverJar;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("usage: cargo run --example inspect -- <driver.jar>")?;
    let jar = DriverJar::open(path)?;
    let inventory = jar.inventory();
    println!(
        "Java 17 structural inspection: {} classes, {} resources",
        jar.classes.len(),
        jar.resource_count
    );
    println!("Providers (not instantiated): {:?}", jar.providers);
    println!(
        "Platform classes: {}; symbolic members: {}; external classes: {}",
        inventory.platform_classes.len(),
        inventory.platform_members.len(),
        inventory.external_classes.len()
    );
    for member in inventory.platform_members {
        println!(
            "{:?} {}.{}{}",
            member.kind, member.owner, member.name, member.descriptor
        );
    }
    for name in inventory.external_classes {
        println!("EXTERNAL {name}");
    }
    Ok(())
}
