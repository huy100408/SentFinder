use sentfinder_core::llm::{LlmConfig, Message, Role};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

#[test]
fn posts_openai_request_and_removes_thinking() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut request_line = String::new();
        reader.read_line(&mut request_line).unwrap();
        assert_eq!(request_line.trim(), "POST /v1/chat/completions HTTP/1.1");
        let mut headers = std::collections::HashMap::new();
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let (key, value) = line.split_once(':').unwrap();
            headers.insert(key.to_ascii_lowercase(), value.trim().to_string());
        }
        assert_eq!(headers["user-agent"], "SentFinder/0.2");
        assert_eq!(headers["authorization"], "Bearer fixture-key");
        assert_eq!(headers["content-type"], "application/json");
        let mut body = vec![0; headers["content-length"].parse().unwrap()];
        reader.read_exact(&mut body).unwrap();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(
            body,
            serde_json::json!({"model":"example-model","messages":[{"role":"user","content":"Hello"}],"stream":false})
        );
        let body = r#"{"choices":[{"message":{"role":"assistant","content":"<think>private</think>Hi there!"}}]}"#;
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
    });
    let config = LlmConfig {
        base_url: format!("http://{addr}/v1/"),
        api_key: "fixture-key".into(),
        model: "example-model".into(),
    };
    assert_eq!(
        config
            .complete(&[Message::new(Role::User, "Hello")])
            .unwrap(),
        "Hi there!"
    );
    server.join().unwrap();
}
