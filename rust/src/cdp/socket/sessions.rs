use serde_json::{Value, json};

use super::{Connection, field};
use crate::error::Result;

impl Connection {
    /// A page cannot observe that network events are on.
    pub(crate) fn attach(&mut self, target: &str) -> Result<String> {
        if let Some(session) = self.link.borrow().sessions.get(target) {
            return Ok(session.clone());
        }
        let params = json!({"targetId": target, "flatten": true});
        let attached = self.call("Target.attachToTarget", params, None);
        self.attached(target, attached)
    }

    fn attached(&mut self, target: &str, attached: Result<Value>) -> Result<String> {
        let session = field(&attached?, "/sessionId", "Target.attachToTarget")?;
        (self.link.borrow_mut().sessions).insert(target.to_owned(), session.clone());
        Ok(session)
    }
}
