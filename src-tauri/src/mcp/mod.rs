//! Ligma's own MCP server, which will take the place of Figwright's (see
//! mcp_bridge.rs). Being built: it only reads for now, and edits wait for
//! the user's approval to exist. Nothing sets it up in AI tools yet. By
//! hand: `claude mcp add ligma -- <path to Ligma> mcp`
//!
//! AI tools start Ligma's own executable as `ligma mcp` (`launcher.rs`), so
//! there's no Node.js to install and no version to match. It speaks MCP over
//! stdio (`protocol.rs`) and passes tool calls to the running Ligma over a
//! socket only the user can open (`socket.rs`), one JSON message per line.
//! It opens Ligma if need be, but only for a tool call: AI tools start
//! their servers in every session, used or not
//!
//! Every call names its file (`tools.rs`), so switching tabs never changes
//! where it goes, and AI tools can work in several at once. A file whose
//! tab is asleep or frozen is woken without being shown. `page.rs` runs the
//! call in the tab with `page.js`

pub mod launcher;
mod page;
mod protocol;
mod socket;
mod tools;

pub use socket::start;
