//! Drag-coalescing non-destructive undo/redo history stack.

use crate::recipe::EditRecipe;

/// Bounded undo/redo stack for `EditRecipe` states.
#[derive(Debug, Clone)]
pub struct UndoStack {
    past: Vec<EditRecipe>,
    future: Vec<EditRecipe>,
    pending_before: Option<EditRecipe>,
    max_entries: usize,
}

impl Default for UndoStack {
    fn default() -> Self {
        Self::new(200)
    }
}

impl UndoStack {
    pub fn new(max_entries: usize) -> Self {
        Self {
            past: Vec::new(),
            future: Vec::new(),
            pending_before: None,
            max_entries: max_entries.max(1),
        }
    }

    pub fn clear(&mut self) {
        self.past.clear();
        self.future.clear();
        self.pending_before = None;
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// Records a single discrete mutation (e.g., reset, rotate, preset apply).
    pub fn push_snapshot(&mut self, before: EditRecipe, after: &EditRecipe) {
        if before == *after {
            return;
        }
        self.push_past(before);
        self.future.clear();
    }

    /// Begins a continuous drag transaction (e.g., slider drag) so only one entry is recorded.
    pub fn begin_transaction(&mut self, current: &EditRecipe) {
        if self.pending_before.is_none() {
            self.pending_before = Some(current.clone());
        }
    }

    /// Commits a continuous drag transaction if the recipe actually changed.
    pub fn commit_transaction(&mut self, after: &EditRecipe) {
        if let Some(before) = self.pending_before.take()
            && before != *after
        {
            self.push_past(before);
            self.future.clear();
        }
    }

    /// Abandons the open transaction, restoring the state it started from.
    pub fn rollback(&mut self, current: &mut EditRecipe) -> bool {
        match self.pending_before.take() {
            Some(before) => {
                *current = before;
                true
            }
            None => false,
        }
    }

    pub fn has_pending(&self) -> bool {
        self.pending_before.is_some()
    }

    pub fn undo(&mut self, current: &mut EditRecipe) -> bool {
        self.pending_before = None;
        let Some(prev) = self.past.pop() else {
            return false;
        };
        self.future.push(current.clone());
        *current = prev;
        true
    }

    pub fn redo(&mut self, current: &mut EditRecipe) -> bool {
        self.pending_before = None;
        let Some(next) = self.future.pop() else {
            return false;
        };
        self.past.push(current.clone());
        *current = next;
        true
    }

    fn push_past(&mut self, state: EditRecipe) {
        if self.past.len() >= self.max_entries {
            self.past.remove(0);
        }
        self.past.push(state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drag_transaction_coalesces_into_single_undo_step() {
        let mut stack = UndoStack::default();
        let mut recipe = EditRecipe::default();

        stack.begin_transaction(&recipe);
        recipe.light.exposure = 0.25;
        recipe.light.exposure = 0.75;
        recipe.light.exposure = 1.10;
        stack.commit_transaction(&recipe);

        assert!(stack.can_undo());
        assert!(!stack.can_redo());

        assert!(stack.undo(&mut recipe));
        assert_eq!(recipe.light.exposure, 0.0);
        assert!(!stack.can_undo());
        assert!(stack.can_redo());

        assert!(stack.redo(&mut recipe));
        assert_eq!(recipe.light.exposure, 1.10);
    }
}
