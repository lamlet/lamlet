mod server;

use lsp_server::{Connection, Message};
use lsp_types::{InitializeResult, ServerInfo};
use server::Server;
use std::error::Error;

type Result<T, E = Box<dyn Error + Send + Sync>> = std::result::Result<T, E>;

fn main() -> Result<()> {
    let (connection, io) = Connection::stdio();
    // `run` drops the connection, which ends the writer thread that `join` waits for.
    run(connection)?;
    io.join()?;
    Ok(())
}

/// Serve one client, from its `initialize` request to its `exit` notification.
fn run(connection: Connection) -> Result<()> {
    let (id, _) = connection.initialize_start()?;
    let result = InitializeResult {
        capabilities: server::capabilities(),
        server_info: Some(ServerInfo {
            name: "lamlet-lsp".into(),
            version: Some(env!("CARGO_PKG_VERSION").into()),
        }),
    };
    connection.initialize_finish(id, serde_json::to_value(result)?)?;

    let mut server = Server::new(connection.sender.clone());
    for message in &connection.receiver {
        match message {
            Message::Request(request) => {
                if connection.handle_shutdown(&request)? {
                    return Ok(());
                }
                connection.sender.send(server.request(request).into())?;
            }
            Message::Notification(notification) => server.notification(notification),
            Message::Response(_) => {}
        }
    }
    Err("the client disconnected without a shutdown request".into())
}
