use crate::model::Kv;
use std::collections::BTreeMap;

pub fn build_vars(vars: &[Kv]) -> BTreeMap<String, String> {
    vars.iter()
        .filter(|k| k.enabled && !k.key.trim().is_empty())
        .map(|k| (k.key.trim().to_string(), k.value.clone()))
        .collect()
}

/// Replace {{ name }} placeholders. Unknown variables are left untouched.
pub fn render(template: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = String::with_capacity(template.len());
    let bytes = template.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' && i + 1 < bytes.len() && bytes[i + 1] == b'{' {
            if let Some(end) = template[i + 2..].find("}}") {
                let name = template[i + 2..i + 2 + end].trim();
                if let Some(val) = lookup(name, vars) {
                    out.push_str(&val);
                    i = i + 2 + end + 2;
                    continue;
                }
            }
        }
        let ch = template[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn lookup(name: &str, vars: &BTreeMap<String, String>) -> Option<String> {
    if name == "$timestamp" || name == "$timeStamp" {
        use std::time::{SystemTime, UNIX_EPOCH};
        return Some(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs().to_string());
    }
    if name == "$datetime" || name == "$dateTime" {
        return Some(chrono_like_now());
    }
    if name == "$uuid" || name == "$randomUUID" {
        return Some(random_uuid());
    }
    if name == "$randomInt" {
        return Some(random_u32(0, 1000).to_string());
    }
    if let Some(rest) = name.strip_prefix("$randomIntMin") {
        return Some(random_u32(rest.trim().parse().unwrap_or(0), 1000).to_string());
    }
    vars.get(name).cloned()
}

pub fn random_uuid() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos() as u64
        ^ (std::process::id() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let a = next();
    let b = next();
    format!("{:08x}-{:04x}-4{:03x}-{:04x}-{:012x}", (a >> 32) as u32, (a >> 16) & 0xffff, a & 0xfff, ((b >> 48) & 0x3fff) | 0x8000, b & 0xffff_ffff_ffff)
}

fn random_u32(min: u32, max: u32) -> u32 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().subsec_nanos();
    if max <= min {
        return min;
    }
    min + nanos % (max - min)
}

/// Format the current local time like `YYYY-MM-DD HH:MM:SS`.
fn chrono_like_now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_vars() {
        let mut vars = BTreeMap::new();
        vars.insert("host".to_string(), "example.com".to_string());
        assert_eq!(render("https://{{host}}/x", &vars), "https://example.com/x");
        assert_eq!(render("{{ host }}/x", &vars), "example.com/x");
        assert_eq!(render("{{nope}}", &vars), "{{nope}}");
    }
}
