//! How much one person can do at one time, so that nobody can take the places of the others.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

type Counts = Arc<Mutex<HashMap<String, usize>>>;

/// The people with work that is not done yet.
pub struct People {
    /// For each person.
    most: usize,
    counts: Counts,
}

/// One work of a person. It ends with this value.
pub struct Work {
    name: String,
    counts: Counts,
}

impl People {
    pub fn new(most: usize) -> Self {
        Self { most, counts: Counts::default() }
    }

    /// Returns `None` when this person has too much work already.
    pub fn enter(&self, name: &str) -> Option<Work> {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        let count = counts.entry(name.to_owned()).or_default();
        if *count >= self.most {
            return None;
        }
        *count += 1;
        Some(Work { name: name.to_owned(), counts: Arc::clone(&self.counts) })
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let mut counts = self.counts.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(count) = counts.get_mut(&self.name) {
            *count -= 1;
            if *count == 0 {
                counts.remove(&self.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_person_cannot_take_the_places_of_another() {
        let people = People::new(2);
        let first = people.enter("anna");
        let second = people.enter("anna");
        assert!(first.is_some() && second.is_some() && people.enter("anna").is_none());
        assert!(people.enter("bo").is_some());
        drop(first);
        assert!(people.enter("anna").is_some());
        drop(second);
        assert!(people.counts.lock().unwrap_or_else(PoisonError::into_inner).is_empty());
    }
}
