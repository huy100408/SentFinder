use super::{FishVoice, VOICE_ID};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

#[test]
fn fish_payload_uses_requested_voice_and_returns_mp3() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1/tts", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(stream);
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            headers.push_str(&line);
        }
        assert!(headers.starts_with("POST /v1/tts "));
        assert!(headers.contains("authorization: Bearer fixture-key"));
        let len: usize = headers
            .lines()
            .find_map(|l| l.strip_prefix("content-length: "))
            .unwrap()
            .parse()
            .unwrap();
        let mut body = vec![0; len];
        reader.read_exact(&mut body).unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["reference_id"], VOICE_ID);
        assert_eq!(json["text"], "Hello from Lil Finder!");
        assert_eq!(json["format"], "mp3");
        reader.get_mut().write_all(b"HTTP/1.1 200 OK\r\nContent-Type: audio/mpeg\r\nContent-Length: 3\r\nConnection: close\r\n\r\nID3").unwrap();
    });
    assert_eq!(
        FishVoice::new("fixture-key")
            .speak_at(&endpoint, "Hello from Lil Finder!")
            .unwrap(),
        b"ID3"
    );
    server.join().unwrap();
}
