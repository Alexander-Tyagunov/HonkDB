//! Takes the arguments of a call out of a message over HTTP. The library makes several copies of all
//! that it reads, so it gets only the rest, which is small.

use std::any::Any;
use std::sync::{Arc, Mutex, PoisonError};

use hyper::body::Bytes;
use rmcp::model::JsonObject;
use serde_json::Value as Json;

/// The most bytes of one message. An agent writes less, and the API has more for a program.
pub const MAX_MESSAGE: usize = 1 << 20;
/// The most bytes of a message without the arguments of its call.
pub const MAX_REST: usize = 64 << 10;

/// The arguments on their way to the tool, next to the request.
#[derive(Clone)]
pub struct Arguments {
    values: Arc<Mutex<Option<JsonObject>>>,
    /// The call can wait for another writer, so it must not use a thread for queries.
    pub is_write: bool,
}

impl Arguments {
    /// Only the first call gets them.
    pub fn take(&self) -> Option<JsonObject> {
        self.values.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// The places of a call. They go with its work, which can take longer than the client waits.
#[derive(Clone)]
pub struct Held(Arc<Mutex<Option<Box<dyn Any + Send>>>>);

impl Held {
    pub fn new(places: impl Send + 'static) -> Self {
        Self(Arc::new(Mutex::new(Some(Box::new(places)))))
    }

    pub fn take(&self) -> Option<Box<dyn Any + Send>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).take()
    }
}

/// Returns the message without the arguments, and the arguments. They stay in the message when they
/// are not an object, so the library answers with its usual error.
pub fn split(body: Bytes) -> serde_json::Result<(Bytes, Arguments)> {
    let mut message: Json = serde_json::from_slice(&body)?;
    drop(body);
    let is_call = message.get("method").is_some_and(|method| method == "tools/call");
    let params = message.get_mut("params").and_then(Json::as_object_mut).filter(|_| is_call);
    let is_write =
        params.as_ref().and_then(|params| params.get("name")).is_some_and(|name| name == "write");
    let arguments = params.and_then(|params| match params.get_mut("arguments") {
        Some(Json::Object(arguments)) => Some(std::mem::take(arguments)),
        _ => None,
    });
    let rest = serde_json::to_vec(&message)?.into();
    Ok((rest, Arguments { values: Arc::new(Mutex::new(arguments)), is_write }))
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[test]
    fn only_the_arguments_of_a_call_leave_the_message() {
        let args = r#"{"query":"a","params":{"n":9007199254740993,"arguments":{"b":1}}}"#;
        let call = |method: &str, args: &str| {
            let params = format!(r#"{{"name":"query","arguments":{args},"_meta":{{"x":1}}}}"#);
            format!(r#"{{"jsonrpc":"2.0","id":"7","method":"{method}","params":{params}}}"#)
        };
        let (rest, arguments) = split(call("tools/call", args).into()).unwrap();
        assert_eq!(rest, call("tools/call", "{}"));
        assert_eq!(serde_json::to_string(&arguments.take().unwrap()).unwrap(), args);
        assert!(arguments.take().is_none() && !arguments.is_write);
        let write = call("tools/call", args).replace("query\",\"arg", "write\",\"arg");
        assert!(split(write.clone().into()).unwrap().1.is_write);
        assert!(!split(write.replace("tools/call", "tools/list").into()).unwrap().1.is_write);
        for same in [
            call("tools/list", args),
            call("tools/call", "[1]"),
            r#"{"method":"tools/call","params":[{"arguments":{}}]}"#.to_owned(),
            r#"[{"method":"tools/call","params":{"arguments":{}}}]"#.to_owned(),
            "1".to_owned(),
        ] {
            let (rest, arguments) = split(same.clone().into()).unwrap();
            assert_eq!(rest, same);
            assert!(arguments.take().is_none());
        }
    }
}
