//! Windowed client with input, action sending, replicated state and rendering callbacks.
use crate::connection::{ClientEvent, GameConnection};
use realm_render::{Frame, Game2d, Input, WindowConfig};
use std::time::Duration;

/// Window callbacks. Read authoritative or interpolated state and send typed actions through the connection.
pub trait ClientView {
    /// Handles one frame of input and any queued network events.
    fn update(
        &mut self,
        connection: &GameConnection,
        input: &Input,
        delta: Duration,
        events: &[ClientEvent],
    );
    /// Draws the current replica and application UI.
    fn draw(&mut self, connection: &GameConnection, frame: &mut Frame);
}

/// Configuration and callbacks for a native Realm client.
pub struct ClientApp<V> {
    /// Listener URL, such as `ws://127.0.0.1:7777`.
    pub url: String,
    /// Credential issued by the server's token endpoint.
    pub token: String,
    /// Window appearance and initial size.
    pub window: WindowConfig,
    /// Application-specific drawing and input handling.
    pub view: V,
}

/// Opens the connection and runs the window on the main thread, outside an async runtime.
pub fn run<V: ClientView>(app: ClientApp<V>) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Runtime::new()?;
    let connection = runtime.block_on(GameConnection::connect(&app.url, app.token))?;
    realm_render::run(
        app.window,
        Window {
            connection,
            view: app.view,
            disconnected: false,
        },
    )?;
    Ok(())
}
struct Window<V> {
    connection: GameConnection,
    view: V,
    disconnected: bool,
}
impl<V: ClientView> Game2d for Window<V> {
    fn update(&mut self, input: &Input, delta: Duration) {
        let mut events = Vec::new();
        while !self.disconnected {
            match self.connection.poll() {
                Ok(Some(event)) => events.push(event),
                Ok(None) => break,
                Err(error) => {
                    events.push(ClientEvent::Error(error.to_string()));
                    self.disconnected = true;
                }
            }
        }
        self.view.update(&self.connection, input, delta, &events);
    }
    fn draw(&mut self, frame: &mut Frame) {
        self.view.draw(&self.connection, frame);
    }
}
