use crate::model::{Auth, FormEntry, Kind, Kv, Request};
use anyhow::{anyhow, bail, Result};

/// Split pasted text into individual `curl` commands (one per command line that starts with curl).
pub fn split_commands(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    for line in text.lines() {
        let trimmed = line.trim_start();
        let is_curl = trimmed.starts_with("curl ") || trimmed == "curl";
        if is_curl && !current.trim().is_empty() {
            out.push(std::mem::take(&mut current));
        }
        if !current.is_empty() || is_curl {
            current.push_str(line);
            current.push('\n');
        }
    }
    if !current.trim().is_empty() {
        out.push(current);
    }
    if out.is_empty() && text.trim().starts_with("curl") {
        out.push(text.to_string());
    }
    out
}

/// Shell-like tokenizer supporting single/double quotes and line continuations.
fn tokenize(cmd: &str) -> Vec<String> {
    let src = cmd.replace("\\\r\n", " ").replace("\\\n", " ");
    let src = src.replace("^\r\n", " ").replace("^\n", " ");
    let chars: Vec<char> = src.chars().collect();
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut has = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                has = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    cur.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                has = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' && i + 1 < chars.len() && (chars[i + 1] == '"' || chars[i + 1] == '\\') {
                        cur.push(chars[i + 1]);
                        i += 2;
                        continue;
                    }
                    cur.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            c if c.is_whitespace() => {
                if has {
                    tokens.push(std::mem::take(&mut cur));
                    has = false;
                }
                i += 1;
            }
            _ => {
                has = true;
                cur.push(c);
                i += 1;
            }
        }
    }
    if has {
        tokens.push(cur);
    }
    tokens
}

#[derive(Default, Debug)]
struct Parsed {
    method: Option<String>,
    url: Option<String>,
    headers: Vec<Kv>,
    params: Vec<Kv>,
    data: Vec<String>,
    data_is_json: bool,
    form: Vec<FormEntry>,
    urlencoded_pairs: Vec<Kv>,
    user: Option<String>,
    use_get: bool,
    name: Option<String>,
}

pub fn parse(cmd: &str) -> Result<Request> {
    let tokens = tokenize(cmd);
    if tokens.is_empty() || !tokens[0].eq_ignore_ascii_case("curl") {
        bail!("不是有效的 cURL 命令");
    }
    let mut p = Parsed::default();
    let mut i = 1;
    let mut only_urls = false;
    while i < tokens.len() {
        let t = tokens[i].clone();
        let next = |i: &mut usize| -> Option<String> {
            *i += 1;
            tokens.get(*i).cloned()
        };
        if only_urls {
            p.url = Some(t);
            i += 1;
            continue;
        }
        match t.as_str() {
            "--" => only_urls = true,
            "-X" | "--request" => p.method = next(&mut i),
            "-H" | "--header" => {
                if let Some(h) = next(&mut i) {
                    push_header(&mut p, &h);
                }
            }
            "-d" | "--data" | "--data-raw" | "--data-binary" | "--data-ascii" | "--data-raw-binary" => {
                if let Some(d) = next(&mut i) {
                    p.data.push(read_if_file(&d));
                }
            }
            "--json" => {
                if let Some(d) = next(&mut i) {
                    p.data.push(read_if_file(&d));
                    p.data_is_json = true;
                }
            }
            "--data-urlencode" => {
                if let Some(d) = next(&mut i) {
                    match d.split_once('=') {
                        Some((k, v)) => p.urlencoded_pairs.push(Kv::new(k, v)),
                        None => p.urlencoded_pairs.push(Kv::new("", &d)),
                    }
                }
            }
            "-F" | "--form" | "--form-string" => {
                if let Some(f) = next(&mut i) {
                    push_form(&mut p, &f);
                }
            }
            "-u" | "--user" => p.user = next(&mut i),
            "-A" | "--user-agent" => {
                if let Some(v) = next(&mut i) {
                    p.headers.push(Kv::new("User-Agent", &v));
                }
            }
            "-e" | "--referer" => {
                if let Some(v) = next(&mut i) {
                    p.headers.push(Kv::new("Referer", &v));
                }
            }
            "-b" | "--cookie" => {
                if let Some(v) = next(&mut i) {
                    p.headers.push(Kv::new("Cookie", &v));
                }
            }
            "--url" => p.url = next(&mut i),
            "-G" | "--get" => p.use_get = true,
            "-o" | "--output" | "-w" | "--write-out" | "--connect-timeout" | "--max-time" | "-m" | "--retry" | "--proxy" | "-x" | "--cacert"
            | "--cert" | "--key" | "--interface" | "--limit-rate" | "-Y" | "--ciphers" | "--tlsv1.2" => {
                next(&mut i);
            }
            "--upload-file" | "-T" => {
                if let Some(v) = next(&mut i) {
                    p.method = Some("PUT".into());
                    p.data.push(read_if_file(&v));
                }
            }
            "-s" | "--silent" | "-S" | "--show-error" | "-k" | "--insecure" | "-L" | "--location" | "--compressed" | "-i" | "--include" | "-v"
            | "--verbose" | "-N" | "--no-buffer" | "-g" | "--globoff" | "-f" | "--fail" | "--basic" | "--anyauth" | "--http1.1" | "--http2"
            | "-#" | "--progress-bar" | "-n" | "--netrc" | "--no-progress-meter" | "--fail-with-body" => {}
            _ => {
                if t.starts_with("--") && t.contains('=') {
                    continue;
                }
                if t.starts_with('-') && t.len() > 2 && !t.starts_with("--") {
                    // combined short flags like -sSL
                    continue;
                }
                if t.starts_with('-') {
                    // Unknown option: assume it takes no value.
                    continue;
                }
                if p.url.is_none() {
                    p.url = Some(t);
                } else {
                    if let Some(existing) = &p.url {
                        p.url = Some(format!("{}{}", existing, t));
                    }
                }
            }
        }
        i += 1;
    }

    let url = p.url.clone().ok_or_else(|| anyhow!("cURL 命令缺少 URL"))?;
    let mut method = p.method.unwrap_or_else(|| if p.data.is_empty() && p.form.is_empty() { "GET".into() } else { "POST".into() });
    if p.use_get {
        method = "GET".into();
    }
    let mut req = Request::new(Kind::Http);
    req.name = p.name.unwrap_or_else(|| format!("{} {}", method, host_and_path(&url)));
    req.method = method;
    req.url = url;
    req.headers = p.headers;

    if p.use_get {
        for d in &p.data {
            for pair in d.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    req.params.push(Kv::new(&urldecode(k), &urldecode(v)));
                } else if !pair.is_empty() {
                    req.params.push(Kv::new(&urldecode(pair), ""));
                }
            }
        }
    } else if !p.form.is_empty() {
        req.body.body_type = "form-data".into();
        req.body.form = p.form;
    } else if !p.urlencoded_pairs.is_empty() {
        req.body.body_type = "urlencoded".into();
        req.body.urlencoded = p.urlencoded_pairs;
    } else if !p.data.is_empty() {
        let joined = p.data.join("&");
        let trimmed = joined.trim_start();
        let is_json = p.data_is_json || trimmed.starts_with('{') || trimmed.starts_with('[');
        if is_json {
            req.body.body_type = "raw".into();
            req.body.raw_type = "json".into();
            req.body.raw = pretty_json(&joined);
        } else if joined.contains('=') && !joined.contains('\n') {
            req.body.body_type = "urlencoded".into();
            for pair in joined.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    req.body.urlencoded.push(Kv::new(&urldecode(k), &urldecode(v)));
                } else if !pair.is_empty() {
                    req.body.urlencoded.push(Kv::new(&urldecode(pair), ""));
                }
            }
        } else {
            req.body.body_type = "raw".into();
            req.body.raw_type = "text".into();
            req.body.raw = joined;
        }
    }

    if let Some(user) = p.user {
        let (u, pw) = user.split_once(':').unwrap_or((&user, ""));
        req.auth = Auth { auth_type: "basic".into(), username: u.into(), password: pw.into(), ..Default::default() };
    }
    Ok(req)
}

fn push_header(p: &mut Parsed, raw: &str) {
    let (k, v) = raw.split_once(':').unwrap_or((raw, ""));
    let k = k.trim();
    if k.is_empty() {
        return;
    }
    let v = v.trim();
    p.headers.retain(|h| !h.key.eq_ignore_ascii_case(k));
    p.headers.push(Kv::new(k, v));
}

fn push_form(p: &mut Parsed, raw: &str) {
    let (k, v) = raw.split_once('=').unwrap_or((raw, ""));
    let k = k.trim();
    if k.is_empty() {
        return;
    }
    if let Some(path) = v.strip_prefix('@') {
        p.form.push(FormEntry { key: k.into(), value: path.into(), is_file: true, ..Default::default() });
    } else {
        p.form.push(FormEntry { key: k.into(), value: v.trim().into(), ..Default::default() });
    }
}

fn read_if_file(arg: &str) -> String {
    if let Some(path) = arg.strip_prefix('@') {
        return std::fs::read_to_string(path).unwrap_or_else(|_| arg.to_string());
    }
    arg.to_string()
}

fn pretty_json(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| serde_json::to_string_pretty(&v).ok())
        .unwrap_or_else(|| text.to_string())
}

fn urldecode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("");
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                } else {
                    out.push(b'%');
                    i += 1;
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

fn host_and_path(url: &str) -> String {
    let no_scheme = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let no_query = no_scheme.split('?').next().unwrap_or(no_scheme);
    no_query.trim_end_matches('/').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_basic_curl() {
        let r = parse(r#"curl -X POST "https://api.example.com/v1/users?x=1" -H "Content-Type: application/json" -H 'Authorization: Bearer abc' -d '{"name":"tom"}'"#).unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.url, "https://api.example.com/v1/users?x=1");
        assert_eq!(r.headers.len(), 2);
        assert_eq!(r.body.body_type, "raw");
        assert_eq!(r.body.raw_type, "json");
    }

    #[test]
    fn parses_multiline_curl() {
        let r = parse("curl 'https://ecloud.10086.cn:31015/api/x/status?AccessKey=1' \\\n  -H 'accept: */*' \\\n  -H 'SignatureMethod: HmacSHA' \\\n  --compressed").unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.headers.len(), 2);
    }

    #[test]
    fn parses_user_and_form() {
        let r = parse(r#"curl -u tom:secret -F "name=bob" -F "file=@C:/a.png" https://x.test/up -d ignored"#).unwrap();
        assert_eq!(r.auth.auth_type, "basic");
        assert_eq!(r.auth.username, "tom");
        assert_eq!(r.body.body_type, "form-data");
        assert_eq!(r.body.form.len(), 2);
    }
}
