use super::{
    append_send, hash, kind_value, member_columns, record_revision, tasks::state_column,
    uuid_column, validate_text, Error, Store,
};
use rpi_mess::wire::{Member, MemberKind, Send, TaskState, MAX_TEXT};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(crate) struct A2aScope {
    pub room: Uuid,
    pub agent: Uuid,
    pub sender: Uuid,
}

pub(crate) struct A2aTask {
    pub id: Uuid,
    pub state: TaskState,
    pub text: Option<String>,
}

impl A2aScope {
    fn member(self, conn: &Connection, id: Uuid, kind: MemberKind) -> Result<Member, Error> {
        conn.query_row(
            "SELECT id, name, kind FROM members WHERE id=?1 AND room=?2 AND kind=?3 AND revoked=0",
            params![id.to_string(), self.room.to_string(), kind_value(kind)],
            |row| member_columns(row, 0),
        )
        .optional()?
        .ok_or(Error::Missing)
    }

    fn members(self, conn: &Connection) -> Result<(Member, Member), Error> {
        let sender = self.member(conn, self.sender, MemberKind::Human)?;
        let agent = self.member(conn, self.agent, MemberKind::Agent)?;
        Ok((sender, agent))
    }

    fn task(self, conn: &Connection, task_id: Uuid) -> Result<A2aTask, Error> {
        conn.query_row(
            "SELECT t.state, CASE WHEN t.state IN ('completed', 'failed') THEN final.text END
             FROM a2a_tasks a
             JOIN room_tasks t ON t.room=a.room AND t.seq=a.task_seq AND t.assignee=a.assignee
             JOIN messages final ON final.room=t.room AND final.seq=t.last_event_seq
             WHERE a.task_id=?1 AND a.room=?2 AND a.assignee=?3 AND a.sender=?4",
            params![
                task_id.to_string(),
                self.room.to_string(),
                self.agent.to_string(),
                self.sender.to_string(),
            ],
            |row| {
                Ok(A2aTask {
                    id: task_id,
                    state: state_column(row, 0)?,
                    text: row.get(1)?,
                })
            },
        )
        .optional()?
        .ok_or(Error::Missing)
    }
}

impl Store {
    pub(crate) fn a2a_agent(&self, scope: A2aScope, token: &str) -> Result<Member, Error> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        if let Ok(token) = Uuid::parse_str(token) {
            let in_use: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM members WHERE token_hash=?1) OR EXISTS(SELECT 1 FROM invites WHERE token_hash=?1)",
                [hash(token)],
                |row| row.get(0),
            )?;
            if in_use {
                return Err(Error::Input(
                    "the A2A bearer must be distinct from room credentials",
                ));
            }
        }
        let (_, agent) = scope.members(&tx)?;
        Ok(agent)
    }

    pub(crate) fn a2a_submit(
        &self,
        scope: A2aScope,
        message_id: &str,
        text: String,
    ) -> Result<A2aTask, Error> {
        if message_id.trim().is_empty() || message_id.len() > MAX_TEXT {
            return Err(Error::Input("invalid A2A message ID"));
        }
        validate_text(&text)?;
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let (sender, agent) = scope.members(&tx)?;
        let room = scope.room.to_string();
        let sender_id = sender.id.to_string();
        let assignee = agent.id.to_string();
        let existing = tx
            .query_row(
                "SELECT a.task_id, m.text FROM a2a_tasks a
                 JOIN messages m ON m.room=a.room AND m.seq=a.task_seq
                 WHERE a.room=?1 AND a.assignee=?2 AND a.sender=?3 AND a.message_id=?4",
                params![room, assignee, sender_id, message_id],
                |row| Ok((uuid_column(row, 0)?, row.get::<_, String>(1)?)),
            )
            .optional()?;
        if let Some((task_id, original_text)) = existing {
            if original_text != text {
                return Err(Error::Conflict);
            }
            return scope.task(&tx, task_id);
        }

        // A2A identifiers are scoped separately from the room's native message IDs.
        let task_id = Uuid::new_v4();
        let message = append_send(
            &tx,
            &room,
            sender,
            Send {
                message_id: Uuid::new_v4(),
                text,
                mention: Some(agent.id),
                reply_to: None,
                task: true,
            },
        )?;
        tx.execute(
            "INSERT INTO a2a_tasks(task_id, room, task_seq, assignee, sender, message_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                task_id.to_string(),
                room,
                message.seq,
                assignee,
                sender_id,
                message_id
            ],
        )?;
        record_revision(&tx)?;
        tx.commit()?;
        Ok(A2aTask {
            id: task_id,
            state: TaskState::Queued,
            text: None,
        })
    }

    pub(crate) fn a2a_get(&self, scope: A2aScope, task_id: Uuid) -> Result<A2aTask, Error> {
        let mut conn = self.0.lock().unwrap();
        let tx = conn.transaction()?;
        scope.members(&tx)?;
        scope.task(&tx, task_id)
    }
}
