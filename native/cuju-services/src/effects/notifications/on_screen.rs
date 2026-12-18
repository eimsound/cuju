//! The notifications on the screen, as far as their services have told.

use std::collections::VecDeque;

/// Some services never tell that a notification closed.
pub(in crate::effects) const MAX_ON_SCREEN: usize = 256;

pub(in crate::effects) struct Entry {
    /// The bus name of the service that gave `id`; another one gives out the same ids.
    pub(in crate::effects) service: String,
    pub(in crate::effects) id: u32,
    pub(in crate::effects) notification_id: u64,
    pub(in crate::effects) tag: String,
    /// Lets the click that follows raise the window.
    pub(in crate::effects) activation_token: Option<String>,
}

#[derive(Default)]
pub(in crate::effects) struct OnScreen {
    oldest_first: VecDeque<Entry>,
}

impl OnScreen {
    /// Adds an entry in place of the ones that it replaces. Returns the one that became too old.
    pub(in crate::effects) fn add(&mut self, entry: Entry) -> Option<Entry> {
        self.oldest_first.retain(|old| {
            let same_place = old.service == entry.service && old.id == entry.id;
            let same_tag = !entry.tag.is_empty() && old.tag == entry.tag;
            !same_place && !same_tag && old.notification_id != entry.notification_id
        });
        self.oldest_first.push_back(entry);
        if self.oldest_first.len() > MAX_ON_SCREEN {
            self.oldest_first.pop_front()
        } else {
            None
        }
    }

    pub(in crate::effects) fn get_mut(&mut self, service: &str, id: u32) -> Option<&mut Entry> {
        self.oldest_first
            .iter_mut()
            .find(|entry| entry.id == id && entry.service == service)
    }

    pub(in crate::effects) fn remove(&mut self, service: &str, id: u32) -> Option<Entry> {
        self.remove_where(|entry| entry.id == id && entry.service == service)
    }

    pub(in crate::effects) fn remove_notification(
        &mut self,
        notification_id: u64,
    ) -> Option<Entry> {
        self.remove_where(|entry| entry.notification_id == notification_id)
    }

    pub(in crate::effects) fn notification(&self, notification_id: u64) -> Option<&Entry> {
        self.oldest_first
            .iter()
            .find(|entry| entry.notification_id == notification_id)
    }

    pub(in crate::effects) fn id_with_tag(&self, service: &str, tag: &str) -> Option<u32> {
        if tag.is_empty() {
            return None;
        }
        self.oldest_first
            .iter()
            .find_map(|entry| (entry.service == service && entry.tag == tag).then_some(entry.id))
    }

    /// Removes the notifications of one service, or of all of them.
    pub(in crate::effects) fn remove_all(&mut self, service: Option<&str>) -> Vec<Entry> {
        let (gone, kept) = std::mem::take(&mut self.oldest_first)
            .into_iter()
            .partition(|entry| service.is_none_or(|service| entry.service == service));
        self.oldest_first = kept;
        Vec::from(gone)
    }

    fn remove_where(&mut self, matches: impl Fn(&Entry) -> bool) -> Option<Entry> {
        let index = self.oldest_first.iter().position(matches)?;
        self.oldest_first.remove(index)
    }
}
