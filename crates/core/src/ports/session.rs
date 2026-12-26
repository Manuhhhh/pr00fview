//! A session with a coding agent spoken to as data. What it reports arrives as
//! [`Happened`](crate::domain::session::Happened); dropping the session ends the agent.

pub trait AgentSession: Send {
    /// Starts a turn. Never blocks.
    fn prompt(&self, text: &str);
    /// The user's answer to the permission `ask`. Nothing else ever answers one.
    fn answer(&self, ask: u64, choice: &str);
    /// Stops the turn; a permission still waiting is answered as cancelled.
    fn cancel(&self);
}
