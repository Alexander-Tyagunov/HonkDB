//! Standard input and output for `lobster mcp`. Each line is one message. A line with too many
//! values, or with a name two times in an object, gets an error before the library reads it.

use serde::Deserialize;
use serde_json::{Value as Json, json};
use tokio::io::{
    AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader, DuplexStream,
    duplex,
};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::names;

/// `/mcp` has the same limits.
const MAX_LINE: usize = crate::mcp::MAX_MESSAGE;
const BUFFER: usize = 64 << 10;

/// The two ends for the library, and the task that writes. Wait for it after the library stops, so
/// that the client gets each answer.
pub fn checked(
    input: impl AsyncRead + Send + Unpin + 'static,
    output: impl AsyncWrite + Send + Unpin + 'static,
) -> (DuplexStream, DuplexStream, JoinHandle<()>) {
    let (to_library, from_client) = duplex(BUFFER);
    let (to_client, from_library) = duplex(BUFFER);
    let (send, errors) = mpsc::channel(16);
    tokio::spawn(read(BufReader::new(input), to_library, send));
    let writer = tokio::spawn(write(BufReader::new(from_library), errors, output));
    (from_client, to_client, writer)
}

async fn read(
    mut input: BufReader<impl AsyncRead + Unpin>,
    mut to_library: DuplexStream,
    errors: mpsc::Sender<String>,
) {
    let mut line = Vec::new();
    loop {
        line.clear();
        line.shrink_to(BUFFER);
        // One byte more tells that the line is too long.
        let mut part = (&mut input).take(MAX_LINE as u64 + 1);
        match part.read_until(b'\n', &mut line).await {
            Ok(1..) => {}
            Ok(0) | Err(_) => return,
        }
        let is_too_long = line.len() > MAX_LINE;
        if is_too_long && !line.ends_with(b"\n") && !skip_line(&mut input).await {
            return;
        }
        let refused = if is_too_long {
            let why = format!(
                "it can have at most {} MiB. Write fewer records in one call, and save a larger \
                 file with `lobster file put`",
                MAX_LINE >> 20
            );
            Some(refusal(&[], &why))
        } else if line.trim_ascii().is_empty() {
            None
        } else {
            match names::check(&line) {
                Ok(..=names::MAX_AGENT_VALUES) => None,
                Ok(_) => {
                    let max = names::MAX_AGENT_VALUES;
                    Some(refusal(&line, &format!("too many values: one message can have {max}")))
                }
                Err(error) => Some(refusal(&line, &error.to_string())),
            }
        };
        let is_open = match refused {
            Some(error) => errors.send(error).await.is_ok(),
            None => {
                let packed = crate::mcp::pack(&line);
                to_library.write_all(packed.as_deref().unwrap_or(&line)).await.is_ok()
            }
        };
        if !is_open {
            return;
        }
    }
}

/// Reads the rest of a line and keeps nothing of it. Returns `false` at the end of the input.
async fn skip_line(input: &mut BufReader<impl AsyncRead + Unpin>) -> bool {
    loop {
        let Ok(part) = input.fill_buf().await else { return false };
        if part.is_empty() {
            return false;
        }
        let end = part.iter().position(|byte| *byte == b'\n');
        let used = end.map_or(part.len(), |end| end + 1);
        input.consume(used);
        if end.is_some() {
            return true;
        }
    }
}

/// An error with the id of the message, when it has one, so the client does not wait for an answer.
fn refusal(line: &[u8], why: &str) -> String {
    #[derive(Deserialize)]
    struct Message {
        id: Json,
    }
    // This keeps only the id. A list or an object is not one.
    let id = serde_json::from_slice(line).map_or(Json::Null, |message: Message| message.id);
    let id = if id.is_string() || id.is_number() { id } else { Json::Null };
    let error = json!({ "code": -32600, "message": format!("the message is refused: {why}") });
    json!({ "jsonrpc": "2.0", "id": id, "error": error }).to_string() + "\n"
}

/// Writes complete lines, so an error never lands inside an answer of the library.
async fn write(
    mut from_library: BufReader<DuplexStream>,
    mut errors: mpsc::Receiver<String>,
    mut output: impl AsyncWrite + Unpin,
) {
    let mut line = Vec::new();
    let mut has_errors = true;
    loop {
        tokio::select! {
            // A dropped read keeps its part in `line`.
            read = from_library.read_until(b'\n', &mut line) => {
                if !matches!(read, Ok(1..)) {
                    break;
                }
                if output.write_all(&line).await.is_err() || output.flush().await.is_err() {
                    return;
                }
                line.clear();
                line.shrink_to(BUFFER);
            }
            error = errors.recv(), if has_errors => match error {
                Some(error) => {
                    let is_open = output.write_all(error.as_bytes()).await.is_ok();
                    if !is_open || output.flush().await.is_err() {
                        return;
                    }
                }
                None => has_errors = false,
            },
        }
    }
    while let Ok(error) = errors.try_recv() {
        if output.write_all(error.as_bytes()).await.is_err() {
            return;
        }
    }
    let _ = output.flush().await;
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    #[tokio::test]
    async fn a_refused_line_gets_an_error_and_the_next_one_goes_on() {
        let list = |n: usize| format!("[{}1]", "1,".repeat(n - 1));
        let good = r#"{"jsonrpc":"2.0","id":9,"method":"ping"}"#;
        let input = [
            format!(r#"{{"id":1,"params":{}}}"#, list(names::MAX_LIST + 1)),
            format!(r#"{{"params":{}1{},"id":"two"}}"#, "[".repeat(5000), "]".repeat(5000)),
            r#"{"id":3,"params":{"a":1,"a":2}}"#.to_owned(),
            r#"{"id":4,"id":5}"#.to_owned(),
            "not JSON".to_owned(),
            "x".repeat(MAX_LINE + 1),
            String::new(),
            good.to_owned(),
        ]
        .join("\n");
        let (mut client, server) = duplex(BUFFER);
        let (output, answers) = duplex(1 << 20);
        let (from_client, mut to_client, writer) = checked(server, output);
        let send = tokio::spawn(async move { client.write_all(input.as_bytes()).await.unwrap() });
        let mut seen = String::new();
        BufReader::new(from_client).read_to_string(&mut seen).await.unwrap();
        assert_eq!(seen.trim(), good);
        send.await.unwrap();
        to_client.write_all(b"{\"answer\":1}\n").await.unwrap();
        drop(to_client);
        writer.await.unwrap();

        let mut text = String::new();
        BufReader::new(answers).read_to_string(&mut text).await.unwrap();
        let lines: Vec<Json> =
            text.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
        assert_eq!(lines.iter().filter(|line| line["answer"] == 1).count(), 1);
        let errors: Vec<_> = lines.iter().filter(|line| line["error"]["code"] == -32600).collect();
        let ids: Vec<_> = errors.iter().map(|line| line["id"].clone()).collect();
        assert_eq!(ids, [json!(1), json!("two"), json!(3), Json::Null, Json::Null, Json::Null]);
        for (error, why) in errors.iter().zip(["100000", "64", "", "", "", "1 MiB"]) {
            assert!(error["error"]["message"].as_str().unwrap().contains(why), "{error}");
        }
    }
}
