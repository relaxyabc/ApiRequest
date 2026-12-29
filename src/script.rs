use anyhow::{anyhow, Result};
use serde_json::{json, Map, Value};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct ScriptOutput {
    pub env: Map<String, Value>,
    pub logs: Vec<String>,
}

const SCRIPT_TIMEOUT: Duration = Duration::from_secs(15);

/// Sample scripts shown as placeholders and inserted by the language switch.
pub fn example(lang: &str, post: bool) -> String {
    let python = lang == "python";
    if !post {
        if python {
            "# 前置脚本：env 是字典，发送前生效\nenv['baseUrl'] = 'https://httpbin.org'\nenv['token'] = 'abc123'\nlog('前置脚本完成', env)".into()
        } else {
            "// 前置脚本：发送前设置/修改变量，在 URL/Header/Body 中用 {{变量名}} 引用\nenv.baseUrl = 'https://httpbin.org';\nenv.token = 'abc123';\nlog('前置脚本完成，token =', env.token);".into()
        }
    } else if python {
        "# 后置脚本：response 是字典（status / headers / body），env 的修改会写回绑定的环境\nlog('状态码:', response['status'])\nenv['savedStatus'] = str(response['status'])".into()
    } else {
        "// 后置脚本：response 含 status / headers / body，env 修改会写回绑定的环境\nlog('状态码:', response.status);\ntry {\n  const data = JSON.parse(response.body);\n  env.savedToken = data.token ?? '';\n} catch (e) {\n  log('解析失败:', e);\n}".into()
    }
}

/// Drop the bootstrap frames from a Python traceback so only the user's error remains.
fn clean_python_traceback(err: &str) -> String {
    let mut keep: Vec<&str> = Vec::new();
    for line in err.lines() {
        let t = line.trim();
        if t == "Traceback (most recent call last):" {
            continue;
        }
        if t.starts_with("File \"<string>\"") || t.starts_with("exec(compile(data") {
            continue;
        }
        keep.push(line);
    }
    keep.join("\n").trim().to_string()
}

pub fn run(lang: &str, code: &str, ctx: Value) -> Result<ScriptOutput> {
    if lang == "python" {
        run_python(code, ctx)
    } else {
        run_js(code, ctx)
    }
}

fn env_of(ctx: &Value) -> Map<String, Value> {
    ctx.get("env").and_then(Value::as_object).cloned().unwrap_or_default()
}

fn run_js(code: &str, ctx: Value) -> Result<ScriptOutput> {
    use rquickjs::{Context, Runtime};

    let rt = Runtime::new().map_err(|e| anyhow!("JS 引擎初始化失败: {}", e))?;
    let deadline = Instant::now() + SCRIPT_TIMEOUT;
    rt.set_interrupt_handler(Some(Box::new(move || Instant::now() >= deadline)));
    let js_ctx = Context::full(&rt).map_err(|e| anyhow!("JS 引擎初始化失败: {}", e))?;

    let logs: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let env_out: Result<Map<String, Value>> = js_ctx.with(|cx| {
        let globals = cx.globals();
        let env_value = rquickjs_serde::to_value(cx.clone(), ctx.get("env").unwrap_or(&Value::Null))
            .map_err(|e| anyhow!("env 初始化失败: {}", e))?;
        globals.set("env", env_value).map_err(|e| anyhow!("env 初始化失败: {}", e))?;
        if let Some(resp) = ctx.get("response") {
            if !resp.is_null() {
                let resp_value = rquickjs_serde::to_value(cx.clone(), &resp).map_err(|e| anyhow!("response 初始化失败: {}", e))?;
                globals.set("response", resp_value).map_err(|e| anyhow!("response 初始化失败: {}", e))?;
            }
        }
        {
            let logs2 = logs.clone();
            let log_fn = rquickjs::function::Func::from(move |args: rquickjs::function::Rest<rquickjs::Value>| {
                let parts: Vec<String> = args.iter().map(format_js_value).collect();
                if let Ok(mut l) = logs2.lock() {
                    l.push(parts.join(" "));
                }
            });
            globals.set("log", log_fn).map_err(|e| anyhow!("log 注册失败: {}", e))?;
            let console = rquickjs::Object::new(cx.clone()).map_err(|e| anyhow!("console 注册失败: {}", e))?;
            for name in ["log", "info", "warn", "error", "debug"] {
                let logs3 = logs.clone();
                let prefix = if name == "error" || name == "warn" { format!("[{}] ", name) } else { String::new() };
                let f = rquickjs::function::Func::from(move |args: rquickjs::function::Rest<rquickjs::Value>| {
                    let parts: Vec<String> = args.iter().map(format_js_value).collect();
                    if let Ok(mut l) = logs3.lock() {
                        l.push(format!("{}{}", prefix, parts.join(" ")));
                    }
                });
                console.set(name, f).map_err(|e| anyhow!("console 注册失败: {}", e))?;
            }
            globals.set("console", console).map_err(|e| anyhow!("console 注册失败: {}", e))?;
        }
        let _: () = cx.eval(code.as_bytes()).map_err(|e| anyhow!("脚本执行失败: {}", describe_js_error(&cx, e)))?;
        let back = globals.get::<_, rquickjs::Value>("env").map_err(|e| anyhow!("env 读取失败: {}", e))?;
        let env_json: Value = rquickjs_serde::from_value(back).map_err(|e| anyhow!("env 转换失败: {}", e))?;
        Ok(env_json.as_object().cloned().unwrap_or_default())
    });
    let env = env_out?;
    let out_logs = logs.lock().map(|l| l.clone()).unwrap_or_default();
    Ok(ScriptOutput { env, logs: out_logs })
}

fn describe_js_error(cx: &rquickjs::Ctx, e: rquickjs::Error) -> String {
    if !matches!(e, rquickjs::Error::Exception) {
        return e.to_string();
    }
    let v = cx.catch();
    if let Some(exc) = v.clone().into_exception() {
        let msg = exc.message().unwrap_or_default();
        let stack = exc.stack().unwrap_or_default();
        let first = stack.lines().next().unwrap_or("").trim().to_string();
        return if first.is_empty() { msg } else { format!("{msg} ({first})") }.trim().to_string();
    }
    if let Ok(j) = rquickjs_serde::from_value::<Value>(v) {
        return match &j {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
    }
    "未知 JS 异常".into()
}

fn format_js_value(v: &rquickjs::Value) -> String {
    match v.type_name() {
        "string" => v.as_string().and_then(|s| s.to_string().ok()).unwrap_or_default(),
        "number" => v.as_number().map(|n| n.to_string()).unwrap_or_default(),
        "bool" => v.as_bool().map(|b| b.to_string()).unwrap_or_default(),
        "undefined" | "null" => String::new(),
        _ => {
            let s = rquickjs_serde::from_value::<Value>(v.clone())
                .ok()
                .and_then(|j| serde_json::to_string(&j).ok())
                .unwrap_or_else(|| format!("[{}]", v.type_name()));
            s
        }
    }
}

const PYTHON_BOOTSTRAP: &str = r#"
import sys, json
data = json.loads(sys.stdin.read())
ctx = data.get("ctx") or {}
env = dict(ctx.get("env") or {})
response = ctx.get("response")
logs = []
def log(*args):
    logs.append(" ".join(str(a) for a in args))
exec(compile(data["code"], "<pre-script>" if data.get("phase") == "pre" else "<post-script>", "exec"), {"env": env, "response": response, "log": log, "print": log})
sys.stdout.write(json.dumps({"env": env, "logs": logs}, ensure_ascii=False))
"#;

fn run_python(code: &str, ctx: Value) -> Result<ScriptOutput> {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let payload = json!({"code": code, "ctx": ctx});
    let mut child = Command::new("python")
        .arg("-c")
        .arg(PYTHON_BOOTSTRAP)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow!("无法启动 Python（请确认已安装并在 PATH 中）: {}", e))?;

    child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("无法写入脚本输入"))?
        .write_all(payload.to_string().as_bytes())?;

    let mut stdout_handle = child.stdout.take().unwrap();
    let mut stderr_handle = child.stderr.take().unwrap();
    let out_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        let _ = stdout_handle.read_to_string(&mut buf);
        buf
    });
    let err_reader = std::thread::spawn(move || {
        use std::io::Read;
        let mut buf = String::new();
        let _ = stderr_handle.read_to_string(&mut buf);
        buf
    });

    let deadline = Instant::now() + SCRIPT_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break Some(st),
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(anyhow!("Python 执行失败: {}", e)),
        }
    };

    let out = out_reader.join().unwrap_or_default();
    let err = err_reader.join().unwrap_or_default();

    let Some(status) = status else {
        return Err(anyhow!("脚本执行超时（{} 秒）", SCRIPT_TIMEOUT.as_secs()));
    };
    if !status.success() && out.trim().is_empty() {
        let tail = clean_python_traceback(&err);
        return Err(anyhow!("脚本执行失败: {}", if tail.is_empty() { "未知错误".into() } else { tail }));
    }

    let result: Value = serde_json::from_str(out.trim())
        .map_err(|e| anyhow!("脚本输出解析失败: {}；输出: {}", e, truncate(&out, 300)))?;
    let env = result.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
    let logs = result
        .get("logs")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    Ok(ScriptOutput { env, logs })
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let t: String = s.chars().take(n).collect();
        format!("{}…", t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn js_sets_env_and_logs() {
        let ctx = json!({"env": {"token": "a"}});
        let out = run("js", "env.token = env.token + 'b'; log('hello', 42);", ctx).unwrap();
        assert_eq!(out.env.get("token").and_then(Value::as_str), Some("ab"));
        assert_eq!(out.logs.join("|"), "hello 42");
    }

    #[test]
    fn js_reads_response_and_times_out() {
        let ctx = json!({"env": {}, "response": {"status": 200, "body": "{\"ok\":true}"}});
        let out = run("js", "env.code = response.status + ''; if (JSON.parse(response.body).ok) { env.ok = '1'; }", ctx).unwrap();
        assert_eq!(out.env.get("code").and_then(Value::as_str), Some("200"));
        assert_eq!(out.env.get("ok").and_then(Value::as_str), Some("1"));

        let start = Instant::now();
        let r = run("js", "while (true) {}", json!({"env": {}}));
        assert!(r.is_err());
        assert!(start.elapsed() >= Duration::from_millis(200));
    }

    #[test]
    fn python_sets_env_and_logs() {
        let ctx = json!({"env": {"a": "1"}});
        let out = run("python", "env['a'] = env['a'] + '2'\nlog('py', 7)\nprint('captured')", ctx).unwrap();
        assert_eq!(out.env.get("a").and_then(Value::as_str), Some("12"));
        assert!(out.logs.iter().any(|l| l.contains("py 7")));
        assert!(out.logs.iter().any(|l| l.contains("captured")));
    }

    #[test]
    fn python_reads_response() {
        let ctx = json!({"env": {}, "response": {"status": 201, "headers": {"x": "1"}, "body": "ok"}});
        let out = run("python", "env['s'] = str(response['status'])", ctx).unwrap();
        assert_eq!(out.env.get("s").and_then(Value::as_str), Some("201"));
    }

    #[test]
    fn examples_differ_by_lang() {
        assert_ne!(example("js", false), example("python", false));
        assert!(example("python", true).starts_with("#"));
        assert!(example("js", false).starts_with("//"));
    }

    #[test]
    fn python_traceback_is_cleaned() {
        let ctx = json!({"env": {}});
        let r = run("python", "env['x'] = response['missing']['deep']", ctx);
        let msg = format!("{}", r.err().unwrap());
        assert!(msg.contains("TypeError") || msg.contains("Error"), "got: {msg}");
        assert!(!msg.contains("exec(compile"), "bootstrap frame leaked: {msg}");
    }

    #[test]
    fn js_console_log_works() {
        let out = run("js", "console.log('a', 1); console.warn('warned'); console.error('bad');", json!({"env": {}})).unwrap();
        assert_eq!(out.logs.join("|"), "a 1|[warn] warned|[error] bad");
    }

    #[test]
    fn js_syntax_error_reports() {
        let r = run("js", "env. = ;;", json!({"env": {}}));
        assert!(r.is_err());
        let r = run("python", "raise RuntimeError('boom')", json!({"env": {}}));
        assert!(r.is_err());
    }
}
