//! Mutable instructions never change the worker's launch authority.
use crate::{collaboration::text, field};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Profile {
    pub revision: u64,
    pub role: String,
    pub responsibility: String,
    pub timeout_seconds: u64,
}
impl Profile {
    pub fn new(role: &str) -> Self {
        Self {
            revision: 0,
            role: role.into(),
            responsibility: String::new(),
            timeout_seconds: 300,
        }
    }
    pub fn valid(&self) -> bool {
        self.role.len() <= 80
            && !self.role.trim().is_empty()
            && !self.role.chars().any(char::is_control)
            && (self.responsibility.is_empty() || text(&self.responsibility, 2000))
            && (1..=1800).contains(&self.timeout_seconds)
    }
    pub fn stage(&self, args: &Value) -> Result<Self, String> {
        if args.as_object().is_none_or(|o| {
            o.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "__rpi"
                        | "workerId"
                        | "expectedRevision"
                        | "role"
                        | "responsibility"
                        | "timeoutSeconds"
                )
            })
        }) {
            return Err("only role, responsibility and timeoutSeconds can change".into());
        }
        if args["expectedRevision"].as_u64() != Some(self.revision) {
            return Err("configuration changed".into());
        }
        let mut next = self.clone();
        if let Some(v) = args.get("role") {
            next.role = v.as_str().ok_or("invalid role")?.into();
        }
        if let Some(v) = args.get("responsibility") {
            next.responsibility = v.as_str().ok_or("invalid responsibility")?.into();
        }
        if let Some(v) = args.get("timeoutSeconds") {
            next.timeout_seconds = v.as_u64().ok_or("invalid timeoutSeconds")?;
        }
        if !next.valid()
            || (self.role == next.role
                && self.responsibility == next.responsibility
                && self.timeout_seconds == next.timeout_seconds)
        {
            return Err("invalid or unchanged profile".into());
        }
        next.revision = self.revision.checked_add(1).ok_or("revision exhausted")?;
        Ok(next)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CloseStatus {
    Requested,
    Settled,
    Closed,
    Uncertain,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Handoff {
    pub job_id: Uuid,
    pub turn: u64,
    pub status: CloseStatus,
    pub summary: Option<String>,
}
impl Handoff {
    pub fn request(turn: u64) -> Self {
        Self {
            job_id: Uuid::new_v4(),
            turn,
            status: CloseStatus::Requested,
            summary: None,
        }
    }
    pub fn prompt(&self) -> String {
        format!(
            r#"Stop doing project work. Write a public handoff covering current progress, outstanding risks and next steps, without secrets. Return only JSON {{"jobId":"{}","summary":"up to 2000 characters"}}."#,
            self.job_id
        )
    }
    pub fn settle(&mut self, answer: &str) -> Result<(), String> {
        let data: Value =
            serde_json::from_str(answer).map_err(|_| "missing handoff, review before recovery")?;
        let summary = field(&data, "summary", 8000)?;
        if self.status != CloseStatus::Requested
            || data["jobId"] != self.job_id.to_string()
            || data.as_object().is_none_or(|o| o.len() != 2)
            || !text(summary, 2000)
        {
            return Err("invalid handoff identity or summary".into());
        }
        self.summary = Some(summary.into());
        self.status = CloseStatus::Settled;
        Ok(())
    }
    pub fn valid(&self, turn: u64) -> bool {
        self.turn > 0
            && self.turn <= turn
            && !self.job_id.is_nil()
            && self.summary.as_ref().is_none_or(|s| text(s, 2000))
            && match self.status {
                CloseStatus::Requested => self.summary.is_none() && self.turn == turn,
                CloseStatus::Settled => self.summary.is_some() && self.turn == turn,
                CloseStatus::Closed => self.summary.is_some(),
                CloseStatus::Uncertain => true,
            }
    }
    pub fn recover(&mut self) {
        if matches!(self.status, CloseStatus::Requested | CloseStatus::Settled) {
            self.status = CloseStatus::Uncertain;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn configuration_is_versioned_and_cannot_escalate() {
        let old = Profile::new("author");
        let mut args = json!({"role":"reviewer","expectedRevision":0});
        let new = old.stage(&args).unwrap();
        assert_eq!(new.revision, 1);
        assert!(new.stage(&args).is_err());
        for key in [
            "writePaths",
            "read",
            "provider",
            "model",
            "collaborate",
            "persist",
        ] {
            args[key] = json!(true);
            assert!(old.stage(&args).is_err());
            args.as_object_mut().unwrap().remove(key);
        }
    }
    #[test]
    fn handoff_must_match_once_and_unconfirmed_close_is_uncertain() {
        let mut job = Handoff::request(1);
        assert!(job.settle("{}").is_err());
        assert!(job
            .settle(&json!({"jobId":Uuid::new_v4(),"summary":"ok"}).to_string())
            .is_err());
        let response = json!({"jobId":job.job_id,"summary":"done"}).to_string();
        job.settle(&response).unwrap();
        assert!(job.settle(&response).is_err());
        job.recover();
        assert_eq!(job.status, CloseStatus::Uncertain);
        assert_eq!(job.summary.as_deref(), Some("done"));
    }
}
