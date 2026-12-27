//! `lobster mcp` on a disk that fails during a commit.

use std::pin::Pin;
use std::sync::mpsc;
use std::task::{Context, Poll};
use std::thread;

use tokio::io::{AsyncBufReadExt, BufReader, DuplexStream, ReadBuf, duplex};

use super::*;

/// The standard input has a thread that waits for the next line. It ends only with the input.
struct Input {
    lines: DuplexStream,
    thread: Option<mpsc::Receiver<()>>,
}

impl AsyncRead for Input {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if let Some(end) = self.thread.take() {
            tokio::task::spawn_blocking(move || end.recv());
        }
        Pin::new(&mut self.lines).poll_read(context, buf)
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_commit_with_an_unknown_outcome_ends_the_standard_input() {
    for (fault, flag) in UNKNOWN_FAULTS {
        let (dir, db, faults) = BadDisk::create(io::ErrorKind::Other);
        db.change(|writer| {
            let fields = json!([{ "name": "name", "type": "string" }]);
            writer.create_collection("items", serde_json::from_value(fields).unwrap())
        })
        .unwrap();
        let (mut client, lines) = duplex(1 << 16);
        let (output, answers) = duplex(1 << 16);
        // The client never ends its input.
        let (_end, thread) = mpsc::channel();
        let input = Input { lines, thread: Some(thread) };
        let path = dir.join("shop.lobster");
        let server = thread::spawn(move || {
            crate::mcp::run_on(db, path, true, lobster_core::Sight::ALL, None, input, output)
        });
        let mut answers = BufReader::new(answers).lines();
        let mut ask = async |line: String| {
            client.write_all(format!("{line}\n").as_bytes()).await.unwrap();
            let answer = timeout(Duration::from_secs(20), answers.next_line()).await;
            answer.unwrap().unwrap().unwrap()
        };
        let hello = json!({
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": { "name": "test", "version": "1" },
        });
        ask(rpc("initialize", &hello)).await;
        let write =
            |name| rpc("tools/call", &json!({ "name": "write", "arguments": insert(name) }));
        let ready = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
        let answer = ask(format!("{ready}\n{}", write("early"))).await;
        assert!(answer.contains("committed"), "{fault}: {answer}");

        flag(&faults).store(true, Ordering::SeqCst);
        let answer = ask(write("late")).await;
        for text in ["the outcome of this write is unknown", "after LobsterDB was started again"] {
            assert!(answer.contains(text), "{fault}: {answer}");
        }
        // A read would show the state from before the write, so it gets an error or no answer.
        let query = json!({ "name": "query", "arguments": { "query": "items" } });
        let query = format!("{}\n", rpc("tools/call", &query));
        let _ = client.write_all(query.as_bytes()).await;
        let rest = async {
            while let Some(answer) = answers.next_line().await.unwrap() {
                assert!(!answer.contains("early"), "{fault}: {answer}");
                assert!(answer.contains("the disk failed"), "{fault}: {answer}");
            }
        };
        timeout(Duration::from_secs(20), rest).await.unwrap();

        // The program ends, although a thread still waits for the client.
        let end = Instant::now() + Duration::from_secs(20);
        while !server.is_finished() {
            assert!(Instant::now() < end, "{fault}: it did not stop");
            sleep(Duration::from_millis(20)).await;
        }
        let error = server.join().unwrap().unwrap_err().to_string();
        assert!(error.contains("Start it again"), "{fault}: {error}");
    }
}
