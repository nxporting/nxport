// English names of systems and components whose own are not.

use crate::profile::given::Given;

/// By class (main + the place of its method table).
pub static ENGLISH: Given<&'static [(usize, &'static str)]> = Given::new();

/// The English name of the class `class`, where its own is not.
pub fn english(class: usize) -> Option<&'static str> {
    ENGLISH.get()?.iter().find(|e| e.0 == class).map(|e| e.1)
}
