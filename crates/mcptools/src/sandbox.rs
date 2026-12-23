use mcptools_core::sandbox::{check_size, Limits, LogBuffer, Run, SandboxError};
use mcptools_core::web_url;
use rquickjs::context::EvalOptions;
use rquickjs::function::{Async, Func, Opt};
use rquickjs::{
    AsyncContext, AsyncRuntime, Coerced, Ctx, Exception, FromJs, Function, Promise, Value,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

pub mod bindings;
pub mod trace;

pub struct Bindings {
    pub names: Vec<String>,
    pub global: crate::Global,
    pub flags: crate::mcp::ServeFlags,
    pub trace: trace::Recorder,
}

pub const WEB: &str = include_str!("sandbox/web.js");
pub const INTL: &str = include_str!("sandbox/intl.js");
pub const INTL_LAZY: &str = include_str!("sandbox/intl_lazy.js");
pub const PRESENT: &str = include_str!("sandbox/present.js");

pub const PRELUDE: &str = r#"
globalThis.console = {
    log: (...args) => __log(__fmt(args)),
    info: (...args) => __log(__fmt(args)),
    warn: (...args) => __log(__fmt(args)),
    error: (...args) => __log(__fmt(args)),
    debug: (...args) => __log(__fmt(args)),
};
function __fmt(args) {
    return args.map(a => {
        if (typeof a === 'string') return a;
        if (a instanceof Error) return String(a);
        return JSON.stringify(a);
    }).join(' ');
}
(() => {
    const sleep = globalThis.__sleep;
    delete globalThis.__sleep;
    const active = new Set();
    let nextId = 1;
    let failure;
    let idle = [];
    const delayOf = (ms) => { const n = Number(ms); return n > 0 ? n : 0; };
    const settle = () => { if (active.size === 0 || failure) idle.splice(0).forEach((w) => w()); };
    const run = (id, fn, args) => {
        try { fn(...args); } catch (e) { failure ??= { e }; }
        settle();
    };
    globalThis.setTimeout = (fn, ms, ...args) => {
        const id = nextId++;
        active.add(id);
        sleep(delayOf(ms)).then(() => {
            if (!active.delete(id)) return;
            run(id, fn, args);
        });
        return id;
    };
    globalThis.setInterval = (fn, ms, ...args) => {
        const id = nextId++;
        const delay = Math.max(1, delayOf(ms));
        active.add(id);
        const tick = () => sleep(delay).then(() => {
            if (!active.has(id)) return;
            run(id, fn, args);
            if (active.has(id)) tick();
        });
        tick();
        return id;
    };
    globalThis.clearTimeout = globalThis.clearInterval = (id) => { active.delete(id); settle(); };
    globalThis.__drainTimers = () => new Promise((resolve, reject) => {
        const check = () => failure ? reject(failure.e) : resolve();
        if (active.size === 0 || failure) return check();
        idle.push(check);
    });
})();
"#;

pub async fn run(code: &str, limits: Limits, bindings: Bindings) -> Run {
    let code = code.to_string();
    let (_cancel_on_drop, cancelled) = tokio::sync::oneshot::channel::<()>();
    let outcome = tokio::task::spawn_blocking(move || {
        tokio::runtime::Handle::current().block_on(async {
            tokio::select! {
                run = run_inner(code, limits, bindings) => run,
                _ = cancelled => Run {
                    logs: Vec::new(),
                    outcome: Err(message_error("Execute was cancelled".into())),
                },
            }
        })
    })
    .await;
    match outcome {
        Ok(run) => run,
        Err(err) => Run {
            logs: Vec::new(),
            outcome: Err(message_error(err.to_string())),
        },
    }
}

async fn run_inner(code: String, limits: Limits, mut bindings: Bindings) -> Run {
    let Some(deadline) = Instant::now().checked_add(limits.timeout) else {
        return Run {
            logs: Vec::new(),
            outcome: Err(message_error("Execute timeout is too large".into())),
        };
    };
    bindings.trace = bindings.trace.in_run(crate::gateway::CliRunContext::new(
        deadline.into(),
        limits.output_bytes,
    ));
    let logs = Rc::new(RefCell::new(LogBuffer::new(limits.output_bytes)));
    let stop: Rc<Cell<Option<StopReason>>> = Rc::new(Cell::new(None));
    let outcome: Result<serde_json::Value, SandboxError> = {
        match AsyncRuntime::new().map_err(js_error) {
            Err(err) => Err(err),
            Ok(runtime) => {
                runtime.set_memory_limit(limits.memory_bytes).await;
                let handler_stop = stop.clone();
                runtime
                    .set_interrupt_handler(Some(Box::new(move || {
                        if handler_stop.get().is_some() {
                            return true;
                        }
                        if Instant::now() >= deadline {
                            handler_stop.set(Some(StopReason::Timeout));
                            return true;
                        }
                        false
                    })))
                    .await;
                let drive = eval(&runtime, &logs, &stop, code, bindings);
                let timed = tokio::time::timeout_at(deadline.into(), drive).await;
                if let Some(reason) = stop.get() {
                    Err(reason.to_error(&limits))
                } else {
                    match timed {
                        Ok(Ok(value)) => Ok(value),
                        Ok(Err(err)) => Err(err),
                        Err(_) => Err(SandboxError::Timeout(limits.timeout)),
                    }
                }
            }
        }
    };
    let lines = Rc::try_unwrap(logs)
        .expect("context released")
        .into_inner()
        .into_lines();
    let outcome = match outcome {
        Ok(result) => match check_size(&lines, &result, limits.output_bytes) {
            Ok(()) => Ok(result),
            Err(limit) => Err(limit.into()),
        },
        Err(err) => Err(err),
    };
    Run {
        logs: lines,
        outcome,
    }
}

#[derive(Clone, Copy)]
enum StopReason {
    Timeout,
    OutputLimit,
}

impl StopReason {
    fn to_error(self, limits: &Limits) -> SandboxError {
        match self {
            Self::Timeout => SandboxError::Timeout(limits.timeout),
            Self::OutputLimit => SandboxError::OutputLimit(limits.output_bytes),
        }
    }
}

async fn eval(
    runtime: &AsyncRuntime,
    logs: &Rc<RefCell<LogBuffer>>,
    stop: &Rc<Cell<Option<StopReason>>>,
    code: String,
    bindings: Bindings,
) -> Result<serde_json::Value, SandboxError> {
    let context = AsyncContext::full(runtime).await.map_err(js_error)?;
    let buffer = logs.clone();
    let stop = stop.clone();
    let installed_for = code.clone();
    context
        .with(move |ctx| -> Result<(), SandboxError> {
            let log = Func::from(move |ctx: Ctx, line: String| -> rquickjs::Result<()> {
                let pushed = buffer.borrow_mut().push(line);
                if pushed.is_err() {
                    stop.set(Some(StopReason::OutputLimit));
                    return Err(Exception::throw_range(&ctx, "output limit exceeded"));
                }
                Ok(())
            });
            ctx.globals()
                .set("__log", log)
                .map_err(|err| eval_error(&ctx, err))?;
            let sleep = Func::from(Async(|ms: f64| async move {
                tokio::time::sleep(Duration::from_millis(ms as u64)).await;
            }));
            ctx.globals()
                .set("__sleep", sleep)
                .map_err(|err| eval_error(&ctx, err))?;
            install_fetch(&ctx, bindings.trace.clone()).map_err(|err| eval_error(&ctx, err))?;
            install_web(&ctx).map_err(|err| eval_error(&ctx, err))?;
            install_intl(&ctx).map_err(|err| eval_error(&ctx, err))?;
            install_present(&ctx).map_err(|err| eval_error(&ctx, err))?;
            install_present_image(&ctx).map_err(|err| eval_error(&ctx, err))?;
            ctx.eval::<(), _>(PRELUDE)
                .map_err(|err| eval_error(&ctx, err))?;
            ctx.eval::<(), _>(WEB)
                .map_err(|err| eval_error(&ctx, err))?;
            ctx.eval::<(), _>(INTL_LAZY)
                .map_err(|err| eval_error(&ctx, err))?;
            ctx.eval::<(), _>(PRESENT)
                .map_err(|err| eval_error(&ctx, err))?;
            bindings::install(&ctx, &bindings, &installed_for)
                .map_err(|err| eval_error(&ctx, err))?;
            Ok(())
        })
        .await?;
    context
        .async_with(async move |ctx| {
            let promise: Promise = match eval_script(&ctx, &code) {
                Ok(promise) => promise,
                Err(SandboxError::Js { name, message })
                    if name == "SyntaxError" && message == "return not in a function" =>
                {
                    eval_script(&ctx, &format!("(async () => {{ {code} }})()"))?
                }
                Err(err) => return Err(err),
            };
            let wrapper: Value = promise
                .into_future()
                .await
                .map_err(|err| eval_error(&ctx, err))?;
            let object = wrapper
                .into_object()
                .ok_or_else(|| message_error("completion value is not an object".to_string()))?;
            let value: Value = object.get("value").map_err(|err| eval_error(&ctx, err))?;
            let value = match value.clone().into_promise() {
                Some(promise) => promise
                    .into_future::<Value>()
                    .await
                    .map_err(|err| eval_error(&ctx, err))?,
                None => value,
            };
            let drain: rquickjs::Function = ctx
                .globals()
                .get("__drainTimers")
                .map_err(|err| eval_error(&ctx, err))?;
            drain
                .call::<_, Promise>(())
                .map_err(|err| eval_error(&ctx, err))?
                .into_future::<()>()
                .await
                .map_err(|err| eval_error(&ctx, err))?;
            let json = ctx
                .json_stringify(value)
                .map_err(|err| eval_error(&ctx, err))?;
            match json {
                None => Ok(serde_json::Value::Null),
                Some(text) => {
                    let text = text.to_string().map_err(js_error)?;
                    serde_json::from_str(&text).map_err(|err| message_error(err.to_string()))
                }
            }
        })
        .await
}

fn install_fetch<'js>(ctx: &Ctx<'js>, recorder: trace::Recorder) -> rquickjs::Result<()> {
    let fetch = Function::new(
        ctx.clone(),
        Async(
            move |ctx: Ctx<'js>, input: Opt<Value<'js>>, abort: Opt<Promise<'js>>| {
                let recorder = recorder.clone();
                async move {
                    let args = bindings::arguments(&ctx, input.0)?;
                    let abort = async move {
                        match abort.0 {
                            Some(signalled) => {
                                let _ = signalled.into_future::<Value>().await;
                            }
                            None => std::future::pending().await,
                        }
                    };
                    let dispatched = recorder.dispatch_fetch("execute", args, abort).await;
                    bindings::settle(&ctx, "fetch", dispatched)
                }
            },
        ),
    )?;
    ctx.globals().set("__fetch", fetch)
}

fn install_intl(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let load = Func::from(|ctx: Ctx| -> rquickjs::Result<()> { ctx.eval::<(), _>(INTL) });
    ctx.globals().set("__loadIntl", load)
}

fn install_present(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let present = Func::from(
        |ctx: Ctx, op: String, args: String| -> rquickjs::Result<String> {
            let args: Vec<serde_json::Value> = serde_json::from_str(&args)
                .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))?;
            mcptools_core::present::call(&op, &args)
                .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))
        },
    );
    ctx.globals().set("__present", present)
}

fn install_present_image<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let render = Function::new(
        ctx.clone(),
        Async(move |ctx: Ctx<'js>, op: String, args: String| async move {
            let args: Vec<serde_json::Value> = serde_json::from_str(&args)
                .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))?;
            tokio::task::spawn_blocking(move || crate::present_image::call(&op, &args))
                .await
                .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))?
                .map_err(|err| Exception::throw_type(&ctx, &err.to_string()))
        }),
    )?;
    ctx.globals().set("__presentImage", render)
}

fn install_web(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let url = Func::from(|op: String, args: String| -> Option<String> {
        let args: Vec<serde_json::Value> = serde_json::from_str(&args).ok()?;
        let text = |index: usize| args.get(index).and_then(serde_json::Value::as_str);
        match op.as_str() {
            "parse" => {
                let parts = web_url::parse_url(text(0)?, text(1))?;
                serde_json::to_string(&parts).ok()
            }
            "set" => {
                let parts = web_url::set_url_part(text(0)?, text(1)?, text(2)?)?;
                serde_json::to_string(&parts).ok()
            }
            "parseQuery" => serde_json::to_string(&web_url::parse_query(text(0)?)).ok(),
            "serializeQuery" => {
                let pairs: Vec<(String, String)> =
                    serde_json::from_value(args.first()?.clone()).ok()?;
                serde_json::to_string(&web_url::serialize_query(&pairs)).ok()
            }
            _ => None,
        }
    });
    ctx.globals().set("__url", url)?;
    let encode = Func::from(|text: String| text.into_bytes());
    ctx.globals().set("__encode", encode)?;
    let decode = Func::from(|bytes: Vec<u8>, fatal: bool| web_url::decode_utf8(&bytes, fatal));
    ctx.globals().set("__decode", decode)
}

fn eval_script<'js>(ctx: &Ctx<'js>, code: &str) -> Result<Promise<'js>, SandboxError> {
    let mut options = EvalOptions::default();
    options.promise = true;
    ctx.eval_with_options(code.as_bytes(), options)
        .map_err(|err| eval_error(ctx, err))
}

fn message_error(message: String) -> SandboxError {
    SandboxError::Js {
        name: "Error".to_string(),
        message,
    }
}

fn js_error(err: rquickjs::Error) -> SandboxError {
    message_error(err.to_string())
}

fn eval_error(ctx: &Ctx, err: rquickjs::Error) -> SandboxError {
    match err {
        rquickjs::Error::Exception => caught_error(ctx),
        other => js_error(other),
    }
}

fn caught_error(ctx: &Ctx) -> SandboxError {
    let value = ctx.catch();
    let object = value.clone().into_object();
    let name = object
        .as_ref()
        .and_then(|obj| obj.get::<_, String>("name").ok())
        .unwrap_or_else(|| "Error".to_string());
    let message = object
        .and_then(|obj| obj.get::<_, String>("message").ok())
        .unwrap_or_else(|| coerced_string(ctx, &value));
    SandboxError::Js { name, message }
}

fn coerced_string<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> String {
    Coerced::<String>::from_js(ctx, value.clone())
        .map(|coerced| coerced.0)
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    fn small_limits(timeout: Duration) -> Limits {
        Limits {
            timeout,
            memory_bytes: 1024 * 1024,
            output_bytes: 4096,
        }
    }

    fn default_global() -> crate::Global {
        use clap::Parser;
        #[derive(clap::Parser)]
        struct Args {
            #[command(flatten)]
            global: crate::Global,
        }
        Args::parse_from(["mcptools"]).global
    }

    fn empty_bindings() -> Bindings {
        Bindings {
            names: Vec::new(),
            global: default_global(),
            flags: crate::mcp::ServeFlags {
                discovery: false,
                code_mode: false,
            },
            trace: trace::Recorder::new(
                mcptools_core::trace::Origin::Execute,
                mcptools_core::trace::Grants::default(),
            ),
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn plain_expression_yields_its_value() {
        let run = run("1 + 1", Limits::default(), empty_bindings()).await;
        let outcome = run.outcome.unwrap();
        assert_eq!(outcome, serde_json::json!(2));
        assert!(run.logs.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn excessive_timeout_returns_error_without_panicking() {
        let limits = small_limits(Duration::from_secs(i64::MAX as u64));
        let run = run("1", limits, empty_bindings()).await;
        assert_eq!(
            run.outcome,
            Err(message_error("Execute timeout is too large".into()))
        );
        assert!(run.logs.is_empty());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn console_logs_are_captured() {
        let run = run("console.log('a'); 'b'", Limits::default(), empty_bindings()).await;
        let outcome = run.outcome.unwrap();
        assert_eq!(run.logs, vec!["a".to_string()]);
        assert_eq!(outcome, serde_json::json!("b"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn top_level_await_resolves() {
        let run = run(
            "await Promise.resolve(3)",
            Limits::default(),
            empty_bindings(),
        )
        .await;
        assert_eq!(run.outcome.unwrap(), serde_json::json!(3));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn thrown_type_error_is_mapped() {
        let run = run(
            "throw new TypeError('x')",
            Limits::default(),
            empty_bindings(),
        )
        .await;
        let error = run.outcome.unwrap_err();
        assert_eq!(
            error,
            SandboxError::Js {
                name: "TypeError".to_string(),
                message: "x".to_string(),
            }
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn thrown_error_keeps_prior_logs() {
        let run = run(
            "console.log('a'); throw new Error('b')",
            Limits::default(),
            empty_bindings(),
        )
        .await;
        assert_eq!(run.logs, vec!["a".to_string()]);
        assert_eq!(
            run.outcome,
            Err(SandboxError::Js {
                name: "Error".to_string(),
                message: "b".to_string(),
            })
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn host_apis_are_unavailable() {
        for code in [
            "fetch('http://example.com')",
            "require('fs')",
            "process.env",
            "import('fs')",
            "import('std')",
        ] {
            let error = run(code, Limits::default(), empty_bindings())
                .await
                .outcome
                .unwrap_err();
            assert!(
                matches!(error, SandboxError::Js { .. }),
                "{code} => {error:?}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn fresh_runtime_per_call() {
        let first = run("globalThis.x = 1", Limits::default(), empty_bindings()).await;
        assert_eq!(first.outcome.unwrap(), serde_json::json!(1));
        let second = run("typeof x", Limits::default(), empty_bindings()).await;
        assert_eq!(second.outcome.unwrap(), serde_json::json!("undefined"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn tight_loop_stops_at_the_deadline() {
        let started = Instant::now();
        let limits = small_limits(Duration::from_millis(100));
        let error = run("while(true){}", limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(100)));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn try_catch_cannot_swallow_the_deadline() {
        let limits = small_limits(Duration::from_millis(100));
        let error = run(
            "try { while(true){} } catch(e) {} 'x'",
            limits,
            empty_bindings(),
        )
        .await
        .outcome
        .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(100)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn yielding_loop_stops_at_the_deadline() {
        let limits = small_limits(Duration::from_millis(100));
        let error = run(
            "while(true){ await Promise.resolve() }",
            limits,
            empty_bindings(),
        )
        .await
        .outcome
        .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(100)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn never_resolving_promise_stops_at_the_deadline() {
        let limits = small_limits(Duration::from_millis(100));
        let error = run("await new Promise(()=>{})", limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(100)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn catastrophic_backtracking_stops_at_the_deadline() {
        let limits = small_limits(Duration::from_millis(100));
        let error = run(
            "/(a+)+$/.test('a'.repeat(40)+'!')",
            limits,
            empty_bindings(),
        )
        .await
        .outcome
        .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(100)));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn log_flood_hits_output_limit_despite_try_catch() {
        let limits = small_limits(Duration::from_millis(100));
        let code = "try { for(;;) console.log('x'.repeat(1000)) } catch(e) {} 'x'";
        let error = run(code, limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert_eq!(error, SandboxError::OutputLimit(4096));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn oversized_result_hits_output_limit() {
        let limits = small_limits(Duration::from_millis(100));
        let error = run("'x'.repeat(5000)", limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert_eq!(error, SandboxError::OutputLimit(4096));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn log_at_cap_with_empty_result_succeeds() {
        let limits = small_limits(Duration::from_millis(100));
        let run = run(
            "console.log('x'.repeat(4094)); ''",
            limits,
            empty_bindings(),
        )
        .await;
        let outcome = run.outcome.unwrap();
        assert_eq!(run.logs, vec!["x".repeat(4094)]);
        assert_eq!(outcome, serde_json::json!(""));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn memory_exhaustion_is_recoverable() {
        let limits = small_limits(Duration::from_millis(100));
        let code = "const a=[]; while(true) a.push('x'.repeat(1<<20))";
        let error = run(code, limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert!(
            matches!(&error, SandboxError::Js { name, .. } if name == "InternalError"),
            "{error:?}"
        );
        let second = run(
            "1+1",
            small_limits(Duration::from_millis(100)),
            empty_bindings(),
        )
        .await;
        assert_eq!(second.outcome.unwrap(), serde_json::json!(2));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn busy_loop_does_not_stop_the_ticker() {
        let ticks = Arc::new(AtomicUsize::new(0));
        let ticker = {
            let ticks = ticks.clone();
            tokio::spawn(async move {
                for _ in 0..20 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                    ticks.fetch_add(1, Ordering::SeqCst);
                }
            })
        };
        let limits = small_limits(Duration::from_millis(300));
        let error = run("while(true){}", limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(300)));
        let count = ticks.load(Ordering::SeqCst);
        assert!(count >= 15, "ticks = {count}");
        ticker.await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn timers_fire_in_delay_order() {
        let code = "const out = []; setTimeout(() => out.push('b'), 40); setTimeout(() => out.push('a'), 10); await new Promise(r => setTimeout(r, 80)); out.join('')";
        let run = run(code, Limits::default(), empty_bindings()).await;
        assert_eq!(run.outcome.unwrap(), serde_json::json!("ab"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn clear_timeout_cancels() {
        let code = "const out = []; const id = setTimeout(() => out.push('x'), 10); clearTimeout(id); await new Promise(r => setTimeout(r, 50)); out.length";
        let run = run(code, Limits::default(), empty_bindings()).await;
        assert_eq!(run.outcome.unwrap(), serde_json::json!(0));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn set_interval_repeats_until_cleared() {
        let code = "let n = 0; await new Promise(r => { const id = setInterval(() => { n++; if (n === 3) { clearInterval(id); r(); } }, 10); }); await new Promise(r => setTimeout(r, 50)); n";
        let run = run(code, Limits::default(), empty_bindings()).await;
        assert_eq!(run.outcome.unwrap(), serde_json::json!(3));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn awaited_timer_promise_works() {
        let run = run(
            "await new Promise(r => setTimeout(r, 20)); 'done'",
            Limits::default(),
            empty_bindings(),
        )
        .await;
        assert_eq!(run.outcome.unwrap(), serde_json::json!("done"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pending_timers_finish_before_the_run_ends() {
        let run = run(
            "setTimeout(() => console.log('late'), 30); 1",
            Limits::default(),
            empty_bindings(),
        )
        .await;
        assert_eq!(run.logs, vec!["late".to_string()]);
        assert_eq!(run.outcome.unwrap(), serde_json::json!(1));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn uncleared_interval_hits_the_timeout() {
        let limits = small_limits(Duration::from_millis(150));
        let error = run("setInterval(() => {}, 10); 1", limits, empty_bindings())
            .await
            .outcome
            .unwrap_err();
        assert_eq!(error, SandboxError::Timeout(Duration::from_millis(150)));
    }
}
