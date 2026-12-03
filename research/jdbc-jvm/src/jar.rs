//! Bounded in-memory JAR inspection. No archive entries are extracted to disk.
use crate::{
    Result,
    classfile::{ClassFile, MemberRef},
    invalid,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Read, Seek},
};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_entries: usize,
    pub max_entry_bytes: usize,
    pub max_total_bytes: usize,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entries: 20_000,
            max_entry_bytes: 16 * 1024 * 1024,
            max_total_bytes: 128 * 1024 * 1024,
        }
    }
}

#[derive(Debug)]
pub struct DriverJar {
    pub classes: BTreeMap<String, ClassFile>,
    pub providers: Vec<String>,
    pub resource_count: usize,
}

#[derive(Debug, Default)]
pub struct ApiInventory {
    /// Symbolic platform references, not proof of execution or a complete dependency closure.
    pub platform_classes: BTreeSet<String>,
    pub platform_members: BTreeSet<MemberRef>,
    /// Non-platform references absent from this JAR; other classpath JARs may supply them.
    pub external_classes: BTreeSet<String>,
}

fn platform(name: &str) -> bool {
    // Package-family classification, not resolution against a complete JDK image.
    // In particular, com.sun.jna and Java EE packages are external dependencies.
    [
        "java/",
        "jdk/",
        "sun/",
        "com/sun/security/auth/",
        "com/sun/net/httpserver/",
        "com/sun/management/",
        "javax/accessibility/",
        "javax/annotation/processing/",
        "javax/crypto/",
        "javax/imageio/",
        "javax/lang/model/",
        "javax/management/",
        "javax/naming/",
        "javax/net/",
        "javax/print/",
        "javax/rmi/ssl/",
        "javax/script/",
        "javax/security/",
        "javax/smartcardio/",
        "javax/sound/",
        "javax/sql/",
        "javax/swing/",
        "javax/tools/",
        "javax/transaction/xa/",
        "javax/xml/",
        "org/ietf/jgss/",
        "org/w3c/dom/",
        "org/xml/sax/",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

impl DriverJar {
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Self> {
        Self::read(std::fs::File::open(path)?, Limits::default())
    }
    pub fn read<R: Read + Seek>(reader: R, limits: Limits) -> Result<Self> {
        let mut zip = zip::ZipArchive::new(reader)?;
        if zip.len() > limits.max_entries {
            return Err(invalid("JAR entry limit exceeded"));
        }
        let resource_count = zip.len();
        let mut entries = BTreeMap::new();
        let mut total = 0usize;
        for i in 0..zip.len() {
            let entry = zip.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().to_owned();
            if entries.contains_key(&name) {
                return Err(invalid(format!("duplicate JAR entry {name}")));
            }
            if entry.size() > limits.max_entry_bytes as u64 {
                return Err(invalid(format!("JAR entry too large: {name}")));
            }
            let budget = limits
                .max_entry_bytes
                .min(limits.max_total_bytes.saturating_sub(total));
            let mut data = Vec::new();
            entry
                .take((budget as u64).saturating_add(1))
                .read_to_end(&mut data)?;
            if data.len() > budget {
                return Err(invalid("JAR decompression limit exceeded"));
            }
            total += data.len();
            entries.insert(name, data);
        }
        let multi_release = entries
            .get("META-INF/MANIFEST.MF")
            .map(|b| manifest_multi_release(b))
            .transpose()?
            .unwrap_or(false);
        let mut selected: BTreeMap<String, (u16, &[u8])> = BTreeMap::new();
        for (name, data) in &entries {
            if !name.ends_with(".class") {
                continue;
            }
            let (version, path) = if let Some(rest) = name.strip_prefix("META-INF/versions/") {
                if !multi_release {
                    continue;
                }
                let Some((v, p)) = rest.split_once('/') else {
                    continue;
                };
                let Ok(v) = v.parse::<u16>() else {
                    continue;
                };
                if !(9..=17).contains(&v) || p.starts_with("META-INF/") {
                    continue;
                }
                (v, p)
            } else {
                (0, name.as_str())
            };
            if path == "module-info.class" {
                continue;
            }
            if selected.get(path).is_none_or(|(old, _)| version > *old) {
                selected.insert(path.to_owned(), (version, data));
            }
        }
        let mut classes = BTreeMap::new();
        for (path, (_, bytes)) in selected {
            let class = ClassFile::parse(bytes).map_err(|e| invalid(format!("{path}: {e}")))?;
            if path != format!("{}.class", class.name) {
                return Err(invalid(format!("class name does not match entry {path}")));
            }
            classes.insert(class.name.clone(), class);
        }
        let mut providers = Vec::new();
        if let Some(data) = entries.get("META-INF/services/java.sql.Driver") {
            let text = std::str::from_utf8(data)
                .map_err(|_| invalid("JDBC service descriptor is not UTF-8"))?;
            for line in text.lines() {
                let provider = line.split('#').next().unwrap_or("").trim();
                if provider.is_empty() {
                    continue;
                }
                // A conservative service-name check, not the complete Java identifier grammar.
                if provider.split('.').any(|part| {
                    part.is_empty()
                        || !part.chars().enumerate().all(|(i, c)| {
                            c == '_'
                                || c == '$'
                                || if i == 0 {
                                    c.is_alphabetic()
                                } else {
                                    c.is_alphanumeric()
                                }
                        })
                }) {
                    return Err(invalid(format!("invalid JDBC provider name {provider}")));
                }
                if !classes.contains_key(&provider.replace('.', "/")) {
                    return Err(invalid(format!("missing JDBC provider class {provider}")));
                }
                if !providers.iter().any(|p| p == provider) {
                    providers.push(provider.to_owned());
                }
            }
        }
        Ok(Self {
            classes,
            providers,
            resource_count,
        })
    }
    pub fn inventory(&self) -> ApiInventory {
        let mut result = ApiInventory::default();
        for class in self.classes.values() {
            for name in &class.referenced_classes {
                if platform(name) {
                    result.platform_classes.insert(name.clone());
                } else if !self.classes.contains_key(name) {
                    result.external_classes.insert(name.clone());
                }
            }
            result.platform_members.extend(
                class
                    .member_refs
                    .iter()
                    .filter(|m| platform(&m.owner))
                    .cloned(),
            );
        }
        result
    }
}

fn manifest_multi_release(data: &[u8]) -> Result<bool> {
    let text = std::str::from_utf8(data).map_err(|_| invalid("manifest is not UTF-8"))?;
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.is_empty() {
            break;
        } // Only main attributes apply.
        if let Some(tail) = line.strip_prefix(' ') {
            lines
                .last_mut()
                .ok_or_else(|| invalid("manifest continuation without attribute"))?
                .push_str(tail);
        } else {
            lines.push(line.to_owned());
        }
    }
    Ok(lines.iter().any(|l| {
        l.split_once(':').is_some_and(|(k, v)| {
            k.eq_ignore_ascii_case("Multi-Release") && v.trim().eq_ignore_ascii_case("true")
        })
    }))
}

#[cfg(test)]
mod tests {
    use super::platform;

    #[test]
    fn separates_jdk_packages_from_optional_libraries() {
        assert!(platform("org/ietf/jgss/GSSContext"));
        assert!(platform("javax/sql/DataSource"));
        assert!(!platform("com/sun/jna/Native"));
        assert!(!platform("javax/servlet/Servlet"));
    }
}
