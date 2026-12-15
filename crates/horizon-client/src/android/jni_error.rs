//! Captures full Java exception class, message and stack trace before clearing JNI exceptions.
use jni::{
    JNIEnv,
    objects::{JObject, JString, JValue},
};

/// Describes the current JNI error along with any pending Java Throwable stack trace,
/// then clears the pending Java exception so further JNI calls on the thread remain safe.
pub fn describe_and_clear(env: &mut JNIEnv<'_>, err: jni::errors::Error) -> String {
    let java_detail = take_exception_trace(env);
    match java_detail {
        Some(detail) if !detail.is_empty() => format!("{err}: {detail}"),
        _ => err.to_string(),
    }
}

fn take_exception_trace(env: &mut JNIEnv<'_>) -> Option<String> {
    let pending = env.exception_check().ok().unwrap_or(false);
    if !pending {
        return None;
    }
    let throwable = env.exception_occurred().ok()?;
    let _ = env.exception_clear();
    if throwable.is_null() {
        return None;
    }
    let throwable_obj = JObject::from(throwable);
    let trace = env
        .with_local_frame(8, |env| -> jni::errors::Result<Option<String>> {
            let trace_obj = env
                .call_static_method(
                    "android/util/Log",
                    "getStackTraceString",
                    "(Ljava/lang/Throwable;)Ljava/lang/String;",
                    &[JValue::Object(&throwable_obj)],
                )?
                .l()?;
            if !trace_obj.is_null() {
                let s: String = env.get_string(&JString::from(trace_obj))?.into();
                if !s.trim().is_empty() {
                    return Ok(Some(s.trim().to_owned()));
                }
            }
            let str_obj = env
                .call_method(
                    &throwable_obj,
                    "toString",
                    "()Ljava/lang/String;",
                    &[],
                )?
                .l()?;
            if str_obj.is_null() {
                Ok(None)
            } else {
                Ok(Some(env.get_string(&JString::from(str_obj))?.into()))
            }
        })
        .unwrap_or_else(|_| {
            let _ = env.exception_clear();
            None
        });
    let _ = env.delete_local_ref(throwable_obj);
    trace
}
