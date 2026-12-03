//! Forgetting a session: removes what Flowba stored about it. Claude Code's
//! own transcript is not Flowba's and is never touched, so the session can
//! still be resumed with `claude --resume`.

use crate::application::ports::{AttentionStore, EventStore, SessionStore, StoreResult};
use crate::domain::SessionId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Forgotten {
    pub events: usize,
    pub attention: usize,
    pub session: bool,
}

/// Attention first, then events, then the session row: if something fails
/// halfway, what is left still shows up as a session that can be deleted
/// again.
pub fn forget_session(
    events: &dyn EventStore,
    sessions: &dyn SessionStore,
    attention: &dyn AttentionStore,
    id: &SessionId,
) -> StoreResult<Forgotten> {
    let attention = attention.delete_session(id)?;
    let events = events.delete_session(id)?;
    let session = sessions.delete(id)?;
    Ok(Forgotten {
        events,
        attention,
        session,
    })
}
