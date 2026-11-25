//! Wire-format conformance between `harpe-client` and `harpe-server`.

use harpe_client::protocol as client_protocol;
use harpe_server::protocol as server_protocol;

#[test]
fn server_reexports_client_protocol() {
    assert_eq!(client_protocol::DEFAULT_PIPE, server_protocol::DEFAULT_PIPE);
    assert_eq!(
        client_protocol::b64_encode(b"harpe"),
        server_protocol::b64_encode(b"harpe")
    );
    assert_eq!(
        client_protocol::b64_encode(b"harpe"),
        harpe_pty::recording::b64_encode(b"harpe")
    );
    assert_eq!(client_protocol::b64_decode("eA==").unwrap(), b"x");
    assert_eq!(server_protocol::b64_decode("eA==").unwrap(), b"x");

    let request = serde_json::json!({
        "method": "session.create",
        "params": { "cols": 80 },
    });
    assert_eq!(
        client_protocol::kind(&request),
        server_protocol::kind(&request)
    );
    assert_eq!(
        client_protocol::params(&request),
        server_protocol::params(&request)
    );
    assert_eq!(
        client_protocol::parse_line(" \n").unwrap(),
        server_protocol::parse_line(" \n").unwrap()
    );
    assert_eq!(client_protocol::ok(), server_protocol::ok());
}
