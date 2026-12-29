//! Two programs of one user prove to each other that they know the same secret, before any other byte.
//!
//! A socket of Unix has a folder with rights, and the system tells who is at the other end. Windows has
//! neither for a program without `unsafe`, so [`super::socket`] uses a port of `127.0.0.1` there. Each
//! program of the computer can open that port, or take it after the server is gone. So both ends show
//! that they can read the private file with the secret `K`:
//!
//! 1. The client sends 32 random bytes, `C`.
//! 2. The server sends 32 random bytes, `S`, and `HMAC-SHA256(K, "server" C S)`.
//! 3. The client checks it, and sends `HMAC-SHA256(K, "client" C S)`.
//!
//! This is the protocol MAP1 of Bellare and Rogaway (Entity Authentication and Key Distribution, CRYPTO
//! 1993), with labels in the place of the names. When HMAC is a pseudorandom function, a program without
//! `K` passes only with the chance of a guess: an old answer has another `C` or `S`, and the labels keep
//! an answer of one side from being one of the other side. The secret itself never goes over the port.
//! After that, the system carries the bytes, and no other program can change them. They are not encrypted:
//! who may capture the traffic inside the computer can read them. On Windows, the driver Npcap can give
//! this right to all users.

use std::io;

use anyhow::{Context, Result, ensure};
use aws_lc_rs::hmac::{HMAC_SHA256, Key, sign, verify};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::token::random;

const SIZE: usize = 32;
const SERVER: &[u8] = b"honk-socket-1 server";
const CLIENT: &[u8] = b"honk-socket-1 client";

/// The secret of one start of a server.
pub struct Proof(Key);

impl Proof {
    pub fn new(secret: &[u8; SIZE]) -> Self {
        Self(Key::new(HMAC_SHA256, secret))
    }

    fn text(side: &[u8], client: &[u8; SIZE], server: &[u8; SIZE]) -> Vec<u8> {
        [side, client, server].concat()
    }

    /// The side of the server. It answers nobody who does not know the secret.
    pub async fn serve(&self, stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> Result<()> {
        let mut client = [0; SIZE];
        stream.read_exact(&mut client).await?;
        let server = random::<SIZE>()?;
        let mut answer = server.to_vec();
        answer.extend(sign(&self.0, &Self::text(SERVER, &client, &server)).as_ref());
        stream.write_all(&answer).await?;
        let mut shown = [0; SIZE];
        stream.read_exact(&mut shown).await?;
        let is_good = verify(&self.0, &Self::text(CLIENT, &client, &server), &shown).is_ok();
        ensure!(is_good, "the other program does not know the secret of this socket");
        Ok(())
    }

    /// The side of the client. After an error, the other program got nothing but random bytes.
    pub async fn connect(&self, stream: &mut (impl AsyncRead + AsyncWrite + Unpin)) -> Result<()> {
        let client = random::<SIZE>()?;
        stream.write_all(&client).await?;
        let (mut server, mut shown) = ([0; SIZE], [0; SIZE]);
        let read = async {
            stream.read_exact(&mut server).await?;
            stream.read_exact(&mut shown).await?;
            io::Result::Ok(())
        };
        read.await.context("the program at the socket did not prove who it is")?;
        let is_good = verify(&self.0, &Self::text(SERVER, &client, &server), &shown).is_ok();
        ensure!(is_good, "another program answers in the place of honk");
        let own = sign(&self.0, &Self::text(CLIENT, &client, &server));
        Ok(stream.write_all(own.as_ref()).await?)
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::duplex;

    use super::*;

    const SECRET: [u8; SIZE] = [7; SIZE];

    #[tokio::test]
    async fn both_sides_need_the_same_secret() {
        for (other, is_good) in [(SECRET, true), ([8; SIZE], false)] {
            let (mut here, mut there) = duplex(256);
            let server = tokio::spawn(async move {
                let result = Proof::new(&SECRET).serve(&mut here).await;
                (result.is_ok(), here)
            });
            let client = Proof::new(&other).connect(&mut there).await.is_ok();
            // The client ends the connection when the server is wrong.
            drop(there);
            assert_eq!((server.await.unwrap().0, client), (is_good, is_good));
        }
    }

    /// The bytes after the proof belong to the connection.
    #[tokio::test]
    async fn no_byte_of_the_connection_gets_lost() {
        let (mut here, mut there) = duplex(4096);
        let client = tokio::spawn(async move {
            Proof::new(&SECRET).connect(&mut there).await.unwrap();
            there.write_all(b"GET /").await.unwrap();
        });
        Proof::new(&SECRET).serve(&mut here).await.unwrap();
        let mut text = String::new();
        here.read_to_string(&mut text).await.unwrap();
        client.await.unwrap();
        assert_eq!(text, "GET /");
    }

    #[tokio::test]
    async fn an_old_or_a_mirrored_answer_proves_nothing() {
        type Answer = Box<dyn Fn(&[u8]) -> Vec<u8> + Send>;
        let run = async |answer: Answer| {
            let (mut here, mut there) = duplex(256);
            let server =
                tokio::spawn(async move { Proof::new(&SECRET).serve(&mut here).await.is_ok() });
            there.write_all(&[1; SIZE]).await.unwrap();
            let mut told = [0; 2 * SIZE];
            there.read_exact(&mut told).await.unwrap();
            there.write_all(&answer(&told)).await.unwrap();
            (server.await.unwrap(), told)
        };
        // The proof of the server goes back to it.
        let (is_good, _) = run(Box::new(|told| told[SIZE..].to_vec())).await;
        assert!(!is_good);
        // A good answer from an earlier connection with the same first bytes.
        let good = |told: &[u8]| {
            let server = told[..SIZE].try_into().unwrap();
            let text = Proof::text(CLIENT, &[1; SIZE], server);
            sign(&Proof::new(&SECRET).0, &text).as_ref().to_vec()
        };
        let (is_good, told) = run(Box::new(good)).await;
        assert!(is_good);
        let old = good(&told);
        let (is_good, again) = run(Box::new(move |_| old.clone())).await;
        assert!(!is_good && again != told);
        // The same for a client: a false server knows an old answer for other bytes.
        let (mut here, mut there) = duplex(256);
        let server = tokio::spawn(async move {
            let mut client = [0; SIZE];
            here.read_exact(&mut client).await.unwrap();
            here.write_all(&told).await.unwrap();
            let mut rest = Vec::new();
            here.read_to_end(&mut rest).await.unwrap();
            rest
        });
        assert!(Proof::new(&SECRET).connect(&mut there).await.is_err());
        drop(there);
        assert!(server.await.unwrap().is_empty());
    }
}
