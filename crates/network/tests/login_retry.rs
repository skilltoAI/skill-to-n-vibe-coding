use network::login::post;
use serde_json::json;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[tokio::test]
async fn retries_challenge_but_does_not_replay_a_write() {
    let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", server.local_addr().unwrap());
    let mock = tokio::spawn(async move {
        for (op, status) in [
            ("challenge", "503 Busy"),
            ("challenge", "200 OK"),
            ("start", "503 Busy"),
            ("login", "403 Forbidden"),
        ] {
            let (mut stream, _) = server.accept().await.unwrap();
            let mut data = [0; 4096];
            let n = stream.read(&mut data).await.unwrap();
            assert!(data[..n].starts_with(format!("POST /api/v1/{op} ").as_bytes()));
            let response =
                format!("HTTP/1.1 {status}\r\nConnection: close\r\nContent-Length: 2\r\n\r\n{{}}");
            stream.write_all(response.as_bytes()).await.unwrap();
        }
        assert!(
            tokio::time::timeout(std::time::Duration::from_secs(1), server.accept())
                .await
                .is_err()
        );
    });
    post(&base, "challenge", "", &json!({})).await.unwrap();
    let error = post(&base, "start", "", &json!({})).await.unwrap_err();
    assert!(error.to_string().contains("503"));
    let error = post(&base, "login", "isolated-fixture", &json!({}))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("控制服务拒绝设备登录 (403 Forbidden)"));
    mock.await.unwrap();
}
