//! Tier-2 translators: lazy QuickJS runtime (Spec 05).
//!
//! The runtime is created on first `eval_*` call and dropped after 30 s
//! idle (configurable), so the daemon pays ~0 RSS when only native Tier-1
//! resolvers are used. Translators (Zotero `ZU` shim) evaluate JSON in and
//! JSON out through [`LazyJs::eval_json`].
//!
//! Not thread-safe by design (`JsRuntime` stays on its creating thread);
//! share across threads with an external mutex if ever needed.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use thiserror::Error;

/// JS errors.
#[derive(Debug, Error)]
pub enum JsError {
    /// QuickJS failure (message stringified; `rquickjs::Error` is not `Clone`).
    #[error("js: {0}")]
    Js(String),
    /// JSON decode of an eval result.
    #[error("json: {0}")]
    Json(#[from] serde_json::Error),
}

struct JsRuntime {
    _rt: rquickjs::Runtime,
    ctx: rquickjs::Context,
}

/// Lazy QuickJS runtime with idle reaping. Allocates nothing until first use.
pub struct LazyJs {
    state: Mutex<Option<JsRuntime>>,
    idle_after: Duration,
    last_used: Mutex<Option<Instant>>,
}

impl Default for LazyJs {
    fn default() -> Self {
        Self::new()
    }
}

impl LazyJs {
    /// 30 s idle timeout (production default).
    pub fn new() -> Self {
        Self::with_idle(30)
    }

    /// Custom idle timeout (tests use ~1 s).
    pub fn with_idle(secs: u64) -> Self {
        Self {
            state: Mutex::new(None),
            idle_after: Duration::from_secs(secs),
            last_used: Mutex::new(None),
        }
    }

    /// Whether a runtime is currently materialized.
    pub fn is_hot(&self) -> bool {
        self.state.lock().expect("js mutex poisoned").is_some()
    }

    fn eval_string(&self, src: &str) -> Result<String, JsError> {
        let mut guard = self.state.lock().expect("js mutex poisoned");
        if guard.is_none() {
            let rt = rquickjs::Runtime::new().map_err(|e| JsError::Js(e.to_string()))?;
            let ctx = rquickjs::Context::full(&rt).map_err(|e| JsError::Js(e.to_string()))?;
            *guard = Some(JsRuntime { _rt: rt, ctx });
        }
        let out: String = guard
            .as_ref()
            .expect("runtime just created")
            .ctx
            .with(|ctx| ctx.eval(src))
            .map_err(|e| JsError::Js(e.to_string()))?;
        *self.last_used.lock().expect("js mutex poisoned") = Some(Instant::now());
        Ok(out)
    }

    /// Evaluate an integer expression (smoke tests, counters).
    /// Coerced through `String(...)` because `FromJs` does not coerce numbers.
    pub fn eval_i32(&self, src: &str) -> Result<i32, JsError> {
        self.eval_string(&format!("String(({src}))")).and_then(|s| {
            s.trim()
                .parse()
                .map_err(|_| JsError::Js("not an integer".into()))
        })
    }

    /// Evaluate a JS expression and return it as JSON.
    /// `expr` must be expression-shaped (`{a: 1}`, `[1,2]`, `"x"`).
    pub fn eval_json(&self, expr: &str) -> Result<serde_json::Value, JsError> {
        let s = self.eval_string(&format!("JSON.stringify(({expr}))"))?;
        Ok(serde_json::from_str(&s)?)
    }

    /// Drop the runtime if idle longer than the timeout. Returns true when
    /// something was actually dropped. Call periodically from the daemon.
    pub fn reap_idle(&self) -> bool {
        let mut guard = self.state.lock().expect("js mutex poisoned");
        if guard.is_none() {
            return false;
        }
        let idle = self
            .last_used
            .lock()
            .expect("js mutex poisoned")
            .map(|t| t.elapsed())
            .unwrap_or(Duration::MAX);
        if idle >= self.idle_after {
            *guard = None;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_cold() {
        assert!(!LazyJs::new().is_hot());
        assert!(!LazyJs::new().reap_idle());
    }

    #[test]
    fn warms_on_use_and_reaps_when_idle() {
        let js = LazyJs::with_idle(1);
        assert_eq!(js.eval_i32("40 + 2").unwrap(), 42);
        assert!(js.is_hot());
        assert_eq!(js.eval_json("{a: 1}").unwrap(), serde_json::json!({"a": 1}));
        assert!(!js.reap_idle(), "freshly used runtime must survive");
        std::thread::sleep(std::time::Duration::from_millis(1100));
        assert!(js.reap_idle(), "idle runtime must drop");
        assert!(!js.is_hot());
        // Works again after a reap (lazy re-creation).
        assert_eq!(js.eval_i32("1 + 1").unwrap(), 2);
    }
}
