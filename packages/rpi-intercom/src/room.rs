//! One explicitly connected Mess Agent membership per coordinator. Routing is
//! public room text. Never impersonate a human or use the mention/task API.
use crate::{action, field, lock, Notification, Owner};
use rpi_mess_client::{
    client::{self, Client, Membership, WatchError},
    wire::{Member, MemberKind, Message, Read, Send, MAX_TEXT},
};
use rpi_plugin_sdk::RuntimeActionId;
use serde_json::{json, Value};
use std::{
    collections::{BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

const PREFIX: &str = "[rpi-intercom/v1 to=";
const INBOX: usize = 16;
// The canonical UUID is 36 bytes and `] ` terminates the header.
pub const BODY_LIMIT: usize = MAX_TEXT - PREFIX.len() - 38;
struct Post {
    target: Uuid,
    message: Send,
    receipt: oneshot::Sender<Result<Value, String>>,
}

#[derive(Default)]
struct View {
    status: &'static str,
    agents: Vec<Member>,
    inbox: VecDeque<Value>,
    cursor: i64,
}

impl View {
    fn remember(&mut self, mut data: Value) {
        data["notification"] = json!("pending");
        if self.inbox.len() == INBOX {
            self.inbox.pop_front();
        }
        self.inbox.push_back(data);
    }
}

pub struct Room {
    pub id: Uuid,
    member: Uuid,
    allowed: BTreeSet<Uuid>,
    view: Mutex<View>,
    tx: mpsc::Sender<Post>,
}

fn parse_uuid(text: &str) -> Result<Uuid, String> {
    Uuid::parse_str(text).map_err(|_| "expected a UUID".into())
}

fn addressed(message: &Message, me: Uuid, allowed: &BTreeSet<Uuid>) -> Option<Value> {
    if message.sender.kind != MemberKind::Agent
        || message.sender.id == me
        || !allowed.contains(&message.sender.id)
        || message.mention.is_some()
        || message.reply_to.is_some()
        || message.task.is_some()
        || message.text.len() > MAX_TEXT
    {
        return None;
    }
    let text = message.text.strip_prefix(&format!("{PREFIX}{me}] "))?;
    if text.trim().is_empty() {
        return None;
    }
    Some(
        json!({"senderId":message.sender.id, "seq":message.seq, "messageId":message.message_id,"text":text}),
    )
}

impl Room {
    pub fn counts(&self) -> (&'static str, usize, usize) {
        let view = lock(&self.view);
        (view.status, view.agents.len(), view.inbox.len())
    }
    pub fn summary(&self) -> Value {
        let view = lock(&self.view);
        json!({"roomId":self.id,"memberId":self.member,"status":view.status,"after":view.cursor,
            "allowed":self.allowed,"agents":view.agents,"inboxCount":view.inbox.len()})
    }
    pub fn inbox(&self) -> Value {
        json!(lock(&self.view).inbox)
    }
    pub fn post(&self, args: &Value) -> Result<crate::Receipt, String> {
        let target = parse_uuid(field(args, "peerId", 64)?)?;
        let id = parse_uuid(field(args, "messageId", 64)?)?;
        if parse_uuid(field(args, "roomId", 64)?)? != self.id || !self.allowed.contains(&target) {
            return Err("room or peer is not authorized".into());
        }
        let text = field(args, "text", BODY_LIMIT)?;
        if text
            .chars()
            .any(|c| c.is_control() && !matches!(c, '\t' | '\n'))
        {
            return Err("invalid control character in room text".into());
        }
        if lock(&self.view).status != "live" {
            return Err("room subscription is not live".into());
        }
        let text = format!("{PREFIX}{target}] {text}");
        let (receipt, rx) = oneshot::channel();
        self.tx
            .try_send(Post {
                target,
                message: Send::new(id, text),
                receipt,
            })
            .map_err(|_| "room offline or outgoing queue full")?;
        Ok(rx)
    }

    async fn stream(
        self: &Arc<Self>,
        owner: &Arc<Owner>,
        client: &Client,
        member: &Membership,
    ) -> Result<(), &'static str> {
        let page = client
            .read(
                member,
                Read {
                    after: i64::MAX,
                    limit: Some(1),
                },
            )
            .await
            .map_err(|_| "connection failed")?;
        let mut after = page.latest.ok_or("missing room head")?;
        let mut anchor = page.latest_message_id;
        if after < 0 || (after > 0) != anchor.is_some() {
            return Err("invalid room head");
        }
        lock(&self.view).cursor = after;
        let mut delay = 1;
        loop {
            let result = client
                .watch_once(
                    member,
                    after,
                    anchor,
                    || lock(&self.view).status = "live",
                    |message| {
                        // watch_once verifies the contiguous sequence. Advance even over ignored traffic.
                        after = message.seq;
                        anchor = Some(message.message_id);
                        delay = 1;
                        let mut view = lock(&self.view);
                        view.cursor = after;
                        if let Some(mut data) = addressed(&message, self.member, &self.allowed) {
                            data["roomId"] = json!(self.id);
                            view.remember(data.clone());
                            drop(view);
                            owner.deliver(Notification::Peer(self.clone(), after), data);
                        }
                        Ok(())
                    },
                )
                .await;
            match result {
                Err(WatchError::Revoked) => return Err("revoked"),
                Err(WatchError::Diverged) => return Err("history diverged"),
                Err(WatchError::Terminal(_)) => return Err("stream failed"),
                Ok(()) | Err(WatchError::Retry(_)) => (),
            }
            lock(&self.view).status = "reconnecting";
            tokio::time::sleep(Duration::from_secs(delay)).await;
            delay = (delay * 2).min(16);
        }
    }

    pub fn notified(&self, seq: i64, status: &str) {
        if let Some(item) = lock(&self.view)
            .inbox
            .iter_mut()
            .find(|entry| entry["seq"] == seq)
        {
            item["notification"] = json!(status);
        }
    }

    async fn serve(
        self: &Arc<Self>,
        owner: &Arc<Owner>,
        member: Membership,
        mut rx: mpsc::Receiver<Post>,
        mut stop: oneshot::Receiver<()>,
    ) -> Result<(), &'static str> {
        let client = Client::new().map_err(|_| "client setup failed")?;
        let refresh = async {
            loop {
                if let Ok(agents) = client.agents(&member).await {
                    lock(&self.view).agents = agents
                        .into_iter()
                        .filter(|a| a.id != self.member && a.kind == MemberKind::Agent)
                        .take(50)
                        .collect();
                }
                tokio::time::sleep(Duration::from_secs(15)).await;
            }
        };
        let outgoing = async {
            while let Some(mut post) = rx.recv().await {
                let result = tokio::select! {
                    biased;
                    _ = post.receipt.closed() => continue,
                    result = send(&client, &member, post.target, post.message) => result,
                };
                let _ = post.receipt.send(result);
            }
        };
        tokio::select! {
            biased;
            _ = &mut stop => Ok(()),
            result = self.stream(owner, &client, &member) => result,
            _ = refresh => Ok(()),
            _ = outgoing => Ok(()),
        }
    }
}

async fn send(
    client: &Client,
    member: &Membership,
    target: Uuid,
    request: Send,
) -> Result<Value, String> {
    let agents = client
        .agents(member)
        .await
        .map_err(|_| "could not verify room agents")?;
    if !agents
        .iter()
        .any(|a| a.id == target && a.kind == MemberKind::Agent)
    {
        return Err("peer is not in the current Agent directory".into());
    }
    let id = request.message_id;
    let sent = client
        .send(member, request)
        .await
        .map_err(|_| format!("post unconfirmed, retry only the same text and messageId {id}"))?;
    if sent.message_id != id || sent.sender.id != member.member.id {
        return Err("room acknowledgement mismatch".into());
    }
    Ok(
        json!({"status":"posted","roomId":member.room.id,"peerId":target,"seq":sent.seq,"messageId":id}),
    )
}

pub struct Binding {
    pub room: Arc<Room>,
    // Closing the binding cancels the stream and any in-flight requests.
    _stop: oneshot::Sender<()>,
}

impl Owner {
    pub fn connect(self: &Arc<Self>, room: &str, peers: &[&str]) -> Result<String, String> {
        let id = parse_uuid(room)?;
        if peers.len() > 16 {
            return Err("at most 16 peer IDs".into());
        }
        let allowed = peers
            .iter()
            .map(|s| parse_uuid(s))
            .collect::<Result<BTreeSet<_>, _>>()?;
        let context = action(self.api, RuntimeActionId::GetExecutionContext, json!({}))?;
        let session = field(&context, "sessionId", 512)?;
        let member = client::load(&client::state_dir()?, id, MemberKind::Agent)
            .map_err(|_| "join this room as an Agent using rpi-mess first")?;
        if allowed.contains(&member.member.id) {
            return Err("cannot address your own membership".into());
        }
        let mut team = lock(&self.team);
        team.reap();
        if team.closing || team.session.as_deref().is_some_and(|s| s != session) {
            return Err("session is closing or changed".into());
        }
        if team.room.is_some() || team.room_thread.is_some() {
            return Err("disconnect the current room and wait for cleanup".into());
        }
        let (tx, rx) = mpsc::channel(8);
        let (stop, done) = oneshot::channel();
        let room = Arc::new(Room {
            id,
            member: member.member.id,
            allowed,
            view: Mutex::new(View {
                status: "connecting",
                ..View::default()
            }),
            tx,
        });
        let owner = self.clone();
        let task = room.clone();
        let handle = thread::Builder::new()
            .name("intercom-mess".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|_| "runtime failed")
                    .and_then(|rt| rt.block_on(task.serve(&owner, member, rx, done)));
                lock(&task.view).status = result.err().unwrap_or("disconnected");
            })
            .map_err(|_| "could not start room thread")?;
        team.session = Some(session.into());
        team.room_thread = Some(handle);
        team.room = Some(Binding { room, _stop: stop });
        Ok(format!("Connecting to {id}. Posts are visible to all room members. Use /intercom peers to check status."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn route_only_plain_messages_for_this_agent_from_an_allowed_peer() {
        let me = Uuid::new_v4();
        let peer = Uuid::new_v4();
        let allowed = BTreeSet::from([peer, me]);
        let mut msg = Message {
            seq: 5,
            message_id: Uuid::new_v4(),
            sent_at: 0,
            sender: Member {
                id: peer,
                name: "example".into(),
                kind: MemberKind::Agent,
            },
            text: format!("{PREFIX}{me}] hello"),
            mention: None,
            reply_to: None,
            task: None,
        };
        assert_eq!(addressed(&msg, me, &allowed).unwrap()["text"], "hello");
        assert!(addressed(&msg, me, &BTreeSet::new()).is_none());
        assert!(addressed(&msg, Uuid::new_v4(), &allowed).is_none());
        msg.mention = Some(me);
        assert!(addressed(&msg, me, &allowed).is_none());
        msg.mention = None;
        msg.reply_to = Some(3);
        assert!(addressed(&msg, me, &allowed).is_none());
        msg.reply_to = None;
        msg.sender.kind = MemberKind::Human;
        assert!(addressed(&msg, me, &allowed).is_none());
        msg.sender.kind = MemberKind::Agent;
        msg.sender.id = me;
        assert!(addressed(&msg, me, &allowed).is_none());
    }

    #[test]
    fn inbox_evicts_oldest_first() {
        let mut view = View::default();
        for seq in 0..INBOX + 3 {
            view.remember(json!({"seq":seq}));
        }
        assert_eq!(view.inbox.len(), INBOX);
        assert_eq!(view.inbox[0]["seq"], 3);
    }

    #[test]
    fn outbound_scope_and_wire_size_are_checked_before_sending() {
        let (tx, mut rx) = mpsc::channel(1);
        let peer = Uuid::new_v4();
        let room = Room {
            id: Uuid::new_v4(),
            member: Uuid::new_v4(),
            allowed: BTreeSet::from([peer]),
            view: Mutex::new(View {
                status: "live",
                ..View::default()
            }),
            tx,
        };
        let mut args = json!({"roomId":Uuid::new_v4(),"peerId":peer,"messageId":Uuid::new_v4(),"text":"hello"});
        assert!(room.post(&args).is_err());
        args["roomId"] = json!(room.id);
        args["text"] = json!("中".repeat(BODY_LIMIT / 3 + 1));
        assert!(room.post(&args).is_err());
        args["text"] = json!("x".repeat(BODY_LIMIT));
        let _receipt = room.post(&args).unwrap();
        let post = rx.try_recv().unwrap();
        assert_eq!(post.message.text.len(), MAX_TEXT);
        assert!(
            post.message.mention.is_none() && post.message.reply_to.is_none() && !post.message.task
        );
    }
}
