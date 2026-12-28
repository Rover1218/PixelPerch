//! Water reminder: periodic drink reminders, daily intake tracking.

pub mod schedule;
pub mod state;


#[derive(Clone, Debug, PartialEq)]
pub enum WaterAction {
    Drink,
    Undo,
}
