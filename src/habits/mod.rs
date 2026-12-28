//! Medication and habit reminders: recurring items with daily tracking.

pub mod schedule;
pub mod state;


#[derive(Clone, Debug, PartialEq)]
pub enum HabitsAction {
    FocusName,
    Add(state::HabitKind),
    Select(usize),
    MarkDone(usize),
    Snooze(usize),
    ToggleEnabled(usize),
    Delete(usize),
    AddTime(usize),
    RemoveTime(usize),
    CycleDays(usize),
}
