/// A name that groups Tasks, and nothing else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// The name, which no other Project has.
    pub name: String,
}
