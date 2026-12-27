//! A session with a coding agent spoken to as data. What it reports arrives as
//! [`Happened`](crate::domain::session::Happened); dropping the session ends the agent.

pub trait AgentSession: Send {
    /// Starts a turn. Never blocks.
    fn prompt(&self, text: &str);
    /// Whether it takes more for a turn under way.
    fn steers(&self) -> bool {
        false
    }
    /// Adds to the turn under way, read when the tool it runs answers. Only where
    /// [`Self::steers`].
    fn steer(&self, _text: &str) {}
    /// The user's answer to the permission `ask`. Nothing else ever answers one.
    fn answer(&self, ask: u64, choice: &str);
    /// Changes how permissions are asked, within the turn under way. An agent with no such
    /// thing ignores it.
    fn mode(&self, mode: &str);
    /// The user's answers to the question `ask`, one for each thing it asked.
    fn reply(&self, ask: u64, answers: &[String]);
    /// Change the next turn without interrupting this one. Keep omitted choices except
    /// for an effort incompatible with a new model. Nothing where not supported.
    fn tune(&self, model: Option<&str>, effort: Option<&str>);
    /// Leaves the command that runs going on by itself. Nothing where not supported.
    fn background(&self);
    /// Stops the turn; a permission still waiting is answered as cancelled.
    fn cancel(&self);
}
