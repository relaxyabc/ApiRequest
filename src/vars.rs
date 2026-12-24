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

/// Format the current time like `YYYY-MM-DD HH:MM:SS` in UTC.
fn chrono_like_now() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let secs = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let (y, mo, d, h, mi, s) = civil_from_unix(secs);
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, d, h, mi, s)
}

fn civil_from_unix(secs: i64) -> (i64, u32, u32, u32, u32, u32) {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (z, era, doe) = (days + 719_468, (days + 719_468).div_euclid(146_097), (days + 719_468).rem_euclid(146_097));
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    let _ = z;
    (y, m as u32, d as u32, (rem / 3600) as u32, ((rem % 3600) / 60) as u32, (rem % 60) as u32)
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
