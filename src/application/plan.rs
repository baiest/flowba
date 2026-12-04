//! A session's step list, as Claude keeps it: so a card can show what is
//! done, what is going on and what is left without opening the session.
//!
//! Claude publishes it with different tools depending on where it runs:
//! `TodoWrite` (the whole list each time), `TaskCreate`/`TaskUpdate` (one
//! step at a time, by id) and, in Claude Desktop, `update_plan` (the whole
//! list, or "next step" / "these done, start that").

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepStatus {
    Done,
    Active,
    Pending,
}

impl StepStatus {
    fn parse(status: &str) -> Self {
        match status {
            "completed" | "done" => Self::Done,
            "in_progress" | "active" => Self::Active,
            _ => Self::Pending,
        }
    }

    pub fn as_ui(self) -> &'static str {
        match self {
            Self::Done => "done",
            Self::Active => "active",
            Self::Pending => "pending",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    /// `TaskCreate`'s id, to find it again on `TaskUpdate`.
    pub id: Option<String>,
    pub text: String,
    pub status: StepStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// Kept with Claude Desktop's `update_plan`, whose app checks off the
    /// step under way when the turn ends (no tool call says so).
    pub ends_with_turn: bool,
}

/// Whether a tool is one that keeps the step list.
pub fn is_plan_tool(tool: &str) -> bool {
    matches!(tool, "TodoWrite" | "TaskCreate" | "TaskUpdate") || is_update_plan(tool)
}

/// Claude Desktop's `mcp__ccd_turn__update_plan` (the server part may vary).
fn is_update_plan(tool: &str) -> bool {
    tool.starts_with("mcp__") && tool.ends_with("__update_plan")
}

impl Plan {
    pub fn done(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| s.status == StepStatus::Done)
            .count()
    }

    /// The session's turn ended. A Claude Desktop plan's step under way is
    /// done then; other tools say it themselves. Returns whether it changed.
    pub fn turn_ended(&mut self) -> bool {
        if !self.ends_with_turn {
            return false;
        }
        let mut changed = false;
        for step in &mut self.steps {
            if step.status == StepStatus::Active {
                step.status = StepStatus::Done;
                changed = true;
            }
        }
        changed
    }

    /// Applies one finished call of a plan tool. `response` is the tool's
    /// result (`TaskCreate` gives the new step's id there). Returns whether
    /// the plan changed.
    pub fn apply(&mut self, tool: &str, input: &Value, response: Option<&Value>) -> bool {
        let before = self.clone();
        match tool {
            "TodoWrite" => {
                if let Some(todos) = input.get("todos").and_then(Value::as_array) {
                    self.ends_with_turn = false;
                    self.steps = list(todos, "content");
                }
            }
            "TaskCreate" => {
                let text = str_field(input, "subject").or_else(|| str_field(input, "description"));
                if let Some(text) = text {
                    let id = response
                        .and_then(|r| r.get("task"))
                        .and_then(|t| t.get("id"))
                        .and_then(id_of);
                    self.steps.push(Step {
                        id,
                        text,
                        status: StepStatus::Pending,
                    });
                }
            }
            "TaskUpdate" => {
                let id = input.get("taskId").and_then(id_of);
                let at = id.and_then(|id| {
                    self.steps
                        .iter()
                        .position(|s| s.id.as_deref() == Some(id.as_str()))
                });
                if let Some(i) = at {
                    let status = str_field(input, "status");
                    if status.as_deref() == Some("deleted") {
                        self.steps.remove(i);
                    } else {
                        let step = &mut self.steps[i];
                        if let Some(status) = status {
                            step.status = StepStatus::parse(&status);
                        }
                        if let Some(text) = str_field(input, "subject") {
                            step.text = text;
                        }
                    }
                }
            }
            t if is_update_plan(t) => {
                self.ends_with_turn = true;
                self.update_plan(input);
            }
            _ => {}
        }
        *self != before
    }

    fn update_plan(&mut self, input: &Value) {
        if let Some(items) = input.get("items").and_then(Value::as_array) {
            self.steps = list(items, "content");
            return;
        }
        if input.get("advance").and_then(Value::as_bool) == Some(true) {
            if let Some(i) = self
                .steps
                .iter()
                .position(|s| s.status == StepStatus::Active)
            {
                self.steps[i].status = StepStatus::Done;
            }
            if let Some(next) = self
                .steps
                .iter_mut()
                .find(|s| s.status == StepStatus::Pending)
            {
                next.status = StepStatus::Active;
            }
        }
        // 1-based positions.
        let at = |n: &Value| {
            n.as_u64()
                .and_then(|n| usize::try_from(n).ok()?.checked_sub(1))
        };
        if let Some(done) = input.get("done").and_then(Value::as_array) {
            for i in done.iter().filter_map(at) {
                if let Some(step) = self.steps.get_mut(i) {
                    step.status = StepStatus::Done;
                }
            }
        }
        if let Some(i) = input.get("start").and_then(at) {
            for step in &mut self.steps {
                if step.status == StepStatus::Active {
                    step.status = StepStatus::Pending;
                }
            }
            if let Some(step) = self.steps.get_mut(i) {
                step.status = StepStatus::Active;
            }
        }
    }
}

fn list(items: &[Value], text_key: &str) -> Vec<Step> {
    items
        .iter()
        .filter_map(|item| {
            Some(Step {
                id: item.get("id").and_then(id_of),
                text: str_field(item, text_key)?,
                status: StepStatus::parse(item.get("status").and_then(Value::as_str).unwrap_or("")),
            })
        })
        .collect()
}

fn str_field(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Ids come as strings ("1") or numbers.
fn id_of(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::to_string)
        .or_else(|| v.as_u64().map(|n| n.to_string()))
}
