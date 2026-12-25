//! Takes the arguments of a call out of a message. The library makes several copies of all that it
//! reads, so over HTTP it gets only the rest, which is small. It also rounds numbers, so a tool gets the
//! text of its arguments too.

use std::any::Any;
use std::sync::{Arc, Mutex, PoisonError};

use hyper::body::Bytes;
use rmcp::model::JsonObject;
use serde_json::Value as Json;

use super::tools;
use crate::changes::exact;

/// The most bytes of one message. An agent writes less, and the API has more for a program.
pub const MAX_MESSAGE: usize = 1 << 20;
/// The most bytes of a message without the arguments of its call.
pub const MAX_REST: usize = 64 << 10;

/// The member of `_meta` with the text of the arguments, see [`pack`].
const TEXT: &str = "lobsterdb/arguments";

/// The arguments as the client sent them.
#[derive(Default)]
pub struct Sent {
    pub values: JsonObject,
    /// The same as JSON, with all digits of each number. It is empty when no tool needs it.
    pub text: Bytes,
}

/// The arguments on their way to the tool, next to the request.
#[derive(Clone)]
pub struct Arguments {
    values: Arc<Mutex<Option<Sent>>>,
    /// The call can wait for another writer, so it must not use a thread for queries.
    pub is_write: bool,
}

impl Arguments {
    /// Only the first call gets them.
    pub fn take(&self) -> Option<Sent> {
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
    let params = params_of_call(&mut message);
    let name = params.as_ref().and_then(|params| params.get("name")?.as_str()).unwrap_or_default();
    let (is_write, needs_text) = (tools::is_write(name), name == "write");
    let sent = params.and_then(take_arguments).map(|values| {
        let text = text_of_arguments(&body).filter(|_| needs_text);
        Sent { values, text: text.map(|text| body.slice_ref(text)).unwrap_or_default() }
    });
    drop(body);
    let rest = serde_json::to_vec(&message)?.into();
    Ok((rest, Arguments { values: Arc::new(Mutex::new(sent)), is_write }))
}

/// The same for a line on the standard input, where nothing can go around the library. The arguments
/// go as one text in `_meta`, which the library gives to the tool as it is. Returns `None` when the
/// line is not a call, and must stay as it is.
pub fn pack(line: &[u8]) -> Option<Vec<u8>> {
    if exact::text_of(exact::member(line, "method")?)? != "tools/call" {
        return None;
    }
    let mut message: Json = serde_json::from_slice(line).ok()?;
    let params = params_of_call(&mut message)?;
    let has_arguments = take_arguments(params).is_some();
    let meta = params.entry("_meta").or_insert(Json::Null);
    if meta.is_null() {
        *meta = Json::Object(JsonObject::new());
    }
    // With another type, the library refuses the message.
    if let Some(meta) = meta.as_object_mut() {
        // Only this function can write it. A text of the client did not pass `names::check`.
        meta.remove(TEXT);
        if has_arguments {
            let text = std::str::from_utf8(text_of_arguments(line)?).ok()?;
            meta.insert(TEXT.to_owned(), text.into());
        }
    }
    let mut packed = serde_json::to_vec(&message).ok()?;
    packed.push(b'\n');
    Some(packed)
}

/// Takes the arguments out of `_meta`, where [`pack`] put them.
pub fn unpack(meta: &mut JsonObject) -> Option<Sent> {
    let Json::String(text) = meta.remove(TEXT)? else { return None };
    Some(Sent { values: serde_json::from_str(&text).ok()?, text: text.into() })
}

fn params_of_call(message: &mut Json) -> Option<&mut JsonObject> {
    let is_call = message.get("method").is_some_and(|method| method == "tools/call");
    message.get_mut("params").and_then(Json::as_object_mut).filter(|_| is_call)
}

fn take_arguments(params: &mut JsonObject) -> Option<JsonObject> {
    params.get_mut("arguments").and_then(Json::as_object_mut).map(std::mem::take)
}

fn text_of_arguments(message: &[u8]) -> Option<&[u8]> {
    exact::member(exact::member(message, "params")?, "arguments")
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
        let sent = arguments.take().unwrap();
        assert_eq!(serde_json::to_string(&sent.values).unwrap(), args);
        assert!(sent.text.is_empty(), "a query does not need it");
        assert!(arguments.take().is_none() && !arguments.is_write);
        let write = call("tools/call", args).replace("query\",\"arg", "write\",\"arg");
        let (_, arguments) = split(write.clone().into()).unwrap();
        assert!(arguments.is_write);
        assert_eq!(arguments.take().unwrap().text, args);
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

    #[test]
    fn a_line_keeps_the_text_of_its_arguments() {
        let args = r#"{"a": 1.50, "b": [-0, "\"]}"], "n": 123456789012345678901}"#;
        let line = |method: &str, args: &str, more: &str| {
            let params = format!(r#"{{"name":"write","arguments":{args}{more}}}"#);
            format!(r#"{{"jsonrpc":"2.0","id":7,"method":"{method}","params":{params}}}"#)
        };
        let meta_of = |line: &str| -> (Json, JsonObject) {
            let packed = pack(line.as_bytes()).unwrap();
            assert_eq!(packed.iter().filter(|byte| **byte == b'\n').count(), 1);
            let mut message: Json = serde_json::from_slice(&packed).unwrap();
            let meta = message["params"]["_meta"].as_object_mut().unwrap();
            let meta = std::mem::take(meta);
            (message, meta)
        };
        for more in ["", r#","_meta":null"#, r#","_meta":{"progressToken":5}"#] {
            let (message, mut meta) = meta_of(&line("tools/call", args, more));
            assert_eq!(message["params"]["arguments"], serde_json::json!({}));
            let sent = unpack(&mut meta).unwrap();
            assert_eq!(sent.text, args);
            assert_eq!(
                sent.values,
                *serde_json::from_str::<Json>(args).unwrap().as_object().unwrap()
            );
            assert_eq!(meta.contains_key("progressToken"), more.contains("progressToken"));
            assert!(unpack(&mut meta).is_none());
        }
        // A client cannot give the text itself.
        let own = format!(r#","_meta":{{"{TEXT}":"{{\"a\":1,\"a\":2}}"}}"#);
        let (_, mut meta) = meta_of(&line("tools/call", args, &own));
        assert_eq!(unpack(&mut meta).unwrap().text, args);
        for wrong in ["null", "[1]"] {
            let (message, mut meta) = meta_of(&line("tools/call", wrong, &own));
            assert!(unpack(&mut meta).is_none());
            assert_eq!(message["params"]["arguments"].to_string(), wrong);
        }
        for same in [&line("tools/list", args, "")[..], "[1]", "1", "", r#"{"method":7}"#] {
            assert!(pack(same.as_bytes()).is_none(), "{same}");
        }
    }
}
