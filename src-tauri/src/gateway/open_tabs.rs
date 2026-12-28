//! Only session identifiers belong here. The gateway owns the conversation.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

type Session = Option<String>;

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Layout {
    vm: String,
    pub open: Vec<Session>,
    pub active: Session,
}

impl Layout {
    pub fn capture(vm: &str, tabs: &[Session], selected: &Session, temp: &HashSet<String>) -> Self {
        let mut open = Vec::new();
        for tab in tabs {
            if tab.as_ref().is_some_and(|id| id.is_empty() || temp.contains(id)) || open.contains(tab) {
                continue;
            }
            open.push(tab.clone());
        }
        if open.is_empty() {
            open.push(None);
        }
        let active = if open.contains(selected) { selected.clone() } else { open[0].clone() };
        Self { vm: vm.to_owned(), open, active }
    }

    pub fn restore(&self, vm: &str, available: &HashSet<String>, temp: &HashSet<String>) -> Self {
        let open = if !vm.is_empty() && vm == self.vm {
            self.open.iter().filter(|s| s.as_ref().is_none_or(|id| available.contains(id))).cloned().collect()
        } else {
            Vec::new()
        };
        Self::capture(vm, &open, &self.active, temp)
    }

    pub fn vm(&self) -> &str {
        &self.vm
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_order_and_selection_only_for_live_chats_on_the_same_vm() {
        let side = Some("side".into());
        let saved = Layout::capture("a", &[Some("gone".into()), None, side.clone(), side.clone()], &side, &HashSet::new());
        let available = HashSet::from([String::from("side")]);
        let layout = saved.restore("a", &available, &HashSet::new());
        assert_eq!(layout.open, vec![None, side.clone()]);
        assert_eq!(layout.active, side);
        assert_eq!(saved.restore("b", &available, &HashSet::new()).open, vec![None]);
        assert_eq!(saved.restore("a", &HashSet::new(), &HashSet::new()).active, None);
    }

    #[test]
    fn stored_workspace_round_trips_without_temporary_ids() {
        let temp = HashSet::from([String::from("unsaved")]);
        let layout = Layout::capture("vm", &[None, Some("unsaved".into()), Some("kept".into())], &Some("kept".into()), &temp);
        let saved = serde_json::to_string(&layout).unwrap();
        assert!(!saved.contains("unsaved"));
        assert_eq!(serde_json::from_str::<Layout>(&saved).unwrap(), layout);
    }

    #[test]
    fn temporary_selection_never_leaks_or_reopens_main_over_a_side_chat() {
        let scratch = Some("scratch".into());
        let temp = HashSet::from([String::from("scratch")]);
        let layout = Layout::capture("a", &[Some("work".into()), scratch.clone()], &scratch, &temp);
        assert_eq!(layout.open, vec![Some("work".into())]);
        assert_eq!(layout.active.as_deref(), Some("work"));
        assert_eq!(Layout::capture("a", std::slice::from_ref(&scratch), &scratch, &temp).open, vec![None]);
    }
}
